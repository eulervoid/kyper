//! The game's icons: line drawings like the parts of a technical drawing (hairline
//! outlines, dashed construction lines, hatched surfaces), drawn with tiny-skia at the size
//! they show at, so they stay sharp at any window scale and any size. The pixel font stays
//! for the numbers; the icons are vector. The HUD and the base station share them: every
//! [`Thing`] (item, weapon, module, substance) has one icon, wherever it shows.
//!
//! Icons are drawn white and tinted by their [`ImageNode`]'s colour, so a state's colour
//! (quiet, highlighted, a thing's [`accent_color`]) is a tint, not a separate image. An
//! icon is drawn once per size on screen ([`IconImages`]).

use std::f32::consts::{PI, TAU};

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::ui::UiSystems;
use kyper_profile::FabricatorKind;
use kyper_sim::fitting::{Bow, Core, Engine, Jets, Module};
use kyper_sim::prelude::*;
use tiny_skia::{
    ColorU8, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, StrokeDash, Transform,
};

use crate::button_labels::ButtonCap;
use crate::hud::item_color;
use crate::render::{
    CANNON_COLOR, CHARGE_CANNON_COLOR, DRONE_CORE_COLOR, ELECTRONICS_COLOR, GRENADE_LAUNCHER_COLOR,
    ION_CANNON_COLOR, MINING_LASER_COLOR, SCRAP_COLOR, substance_color,
};
use crate::ship_model::CORE_GLOW_COLOR;
use crate::ui::colors;

mod caps;
mod devices;

pub use caps::CAP_BASELINE;
pub use devices::{DRAWING_SIZE, DrawnDevice, DrawnPart, LEADER_LABEL_WIDTH, LeaderSide};

pub fn plugin(app: &mut App) {
    app.init_resource::<IconImages>()
        // After layout, so each icon is drawn at the size it shows at.
        .add_systems(PostUpdate, draw_icons.after(UiSystems::Layout));
}

/// How many steps a ring gauge (the evac's) moves in; each is an image of its own.
pub const RING_STEPS: u8 = 32;

/// What an [`IconNode`] shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Icon {
    Shield,
    Hull,
    /// An item, weapon, module or substances: each has its own shape, so
    /// they can be told apart without their colours.
    Thing(Thing),
    /// The filled outline of a thing the player can't make yet.
    Silhouette(Thing),
    Fabricator(FabricatorKind),
    /// No item is ready: an empty slot.
    NoItem,
    Clamp(ClampStage),
    Signal(SignalIcon),
    Banked,
    Evac(EvacIcon),
    /// A button, in a prompt ([`crate::prompt`]).
    Cap(ButtonCap),
}

/// How the view's ship is seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignalIcon {
    /// Nobody sees or glimpses it: a closed eye.
    Hidden,
    /// Someone glimpses it, but nobody sees it: a half-open eye.
    Glimpsed,
    /// Someone sees it: an open eye.
    Seen,
    /// The ship is out of play: a struck-out eye.
    Out,
}

/// The evac beacon and its transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvacIcon {
    /// An arrow lifting off a pad, in a ring lit `steps` of [`RING_STEPS`] round from the
    /// top.
    Ring { steps: u8 },
    /// No call can go out (the lane was blocked, or the ship is outside every extraction
    /// zone): the arrow struck through.
    Blocked,
}

impl EvacIcon {
    /// A ring lit `fraction` (0..1) round.
    pub fn ring(fraction: f32) -> Self {
        EvacIcon::Ring {
            steps: (fraction.clamp(0.0, 1.0) * RING_STEPS as f32).round() as u8,
        }
    }
}

impl Icon {
    /// Size (logical px) on the HUD, and the units it is drawn in: shown larger, it is
    /// drawn larger.
    pub fn size(self) -> Vec2 {
        match self {
            Icon::Shield | Icon::Hull | Icon::Banked => Vec2::splat(12.0),
            Icon::Thing(_) | Icon::Silhouette(_) | Icon::Fabricator(_) | Icon::NoItem => {
                Vec2::splat(14.0)
            }
            Icon::Clamp(_) => Vec2::splat(18.0),
            Icon::Signal(_) => Vec2::new(20.0, 12.0),
            Icon::Evac(_) => Vec2::splat(20.0),
            Icon::Cap(cap) => caps::size(cap),
        }
    }

    fn draw(self, sketch: &mut Sketch) {
        match self {
            Icon::Shield => shield(sketch),
            Icon::Hull => hull(sketch),
            Icon::Thing(Thing::Item(kind)) => item(sketch, kind),
            Icon::Thing(Thing::Weapon(kind)) => weapon(sketch, kind),
            Icon::Thing(Thing::Module(module) | Thing::DamagedPart(DamagedPart { module, .. })) => {
                module_icon(sketch, module)
            }
            Icon::Thing(Thing::Valuable(kind)) => valuable(sketch, kind),
            Icon::Thing(Thing::Material(kind)) => material(sketch, kind),
            Icon::Thing(Thing::Substance(kind)) => match kind {
                SubstanceKind::Brack => brack(sketch),
                SubstanceKind::Halcene => halcene(sketch),
                SubstanceKind::Morvane => morvane(sketch),
                SubstanceKind::Pressed => pressed_substance(sketch),
                SubstanceKind::Fused => fused_substance(sketch),
            },
            Icon::Silhouette(thing) => {
                Icon::Thing(thing).draw(sketch);
                sketch.fill_outline();
            }
            Icon::Fabricator(kind) => fabricator(sketch, kind),
            Icon::NoItem => {
                sketch.dash = Some(2.0);
                sketch.ink = 0.6;
                sketch.polygon(&[(2.5, 2.5), (11.5, 2.5), (11.5, 11.5), (2.5, 11.5)]);
            }
            Icon::Clamp(stage) => clamp(sketch, stage),
            Icon::Signal(signal) => eye(sketch, signal),
            Icon::Banked => banked(sketch),
            Icon::Evac(beacon) => evac(sketch, beacon),
            Icon::Cap(cap) => caps::draw(sketch, cap),
        }
    }
}

/// Shows an [`Icon`]; [`draw_icons`] gives it its image.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
#[require(ImageNode)]
pub struct IconNode(pub Icon);

impl IconNode {
    /// An icon node, sized to the icon.
    pub fn bundle(icon: Icon) -> impl Bundle {
        let size = icon.size();
        (
            IconNode(icon),
            Node {
                width: px(size.x),
                height: px(size.y),
                flex_shrink: 0.0,
                ..default()
            },
        )
    }
}

/// The images drawn so far, by icon and size on screen (physical px).
#[derive(Resource, Default)]
pub struct IconImages(Vec<(Icon, UVec2, Handle<Image>)>);

impl IconImages {
    /// The image of `icon` at `size` (physical px), on a screen of `ui_scale` physical px per
    /// logical px. Drawn the first time.
    pub fn image(
        &mut self,
        images: &mut Assets<Image>,
        icon: Icon,
        size: UVec2,
        ui_scale: f32,
    ) -> Handle<Image> {
        let drawn = self
            .0
            .iter()
            .find(|(drawn_icon, drawn_size, _)| *drawn_icon == icon && *drawn_size == size);
        if let Some((.., handle)) = drawn {
            return handle.clone();
        }
        let handle = images.add(rasterize(icon, size, ui_scale));
        self.0.push((icon, size, handle.clone()));
        handle
    }
}

/// Gives each icon node the image of its icon at the size it shows at, drawing it the
/// first time.
fn draw_icons(
    mut images: ResMut<Assets<Image>>,
    mut drawn: ResMut<IconImages>,
    mut icons: Query<(&IconNode, &ComputedNode, &mut ImageNode)>,
) {
    for (&IconNode(icon), computed, mut image_node) in &mut icons {
        let size = computed.size().round().as_uvec2();
        if size.min_element() == 0 {
            continue;
        }
        let ui_scale = 1.0 / computed.inverse_scale_factor.max(f32::EPSILON);
        let handle = drawn.image(&mut images, icon, size, ui_scale);
        if image_node.image != handle {
            image_node.image = handle;
        }
    }
}

/// `icon` drawn `size` physical px large, on a screen of `ui_scale` physical px per
/// logical px.
///
/// Lines are a logical px wide at the icon's own size and thicken slower than the icon
/// grows, so a large icon stays a fine drawing rather than a magnified one.
fn rasterize(icon: Icon, size: UVec2, ui_scale: f32) -> Image {
    let scale = size.x as f32 / icon.size().x;
    let magnification = (scale / ui_scale).max(1.0);
    let mut sketch = Sketch {
        pixmap: Pixmap::new(size.x, size.y).expect("an icon is never empty"),
        scale,
        line_scale: ui_scale * magnification.sqrt() / scale,
        ink: 1.0,
        width: 1.0,
        dash: None,
    };
    icon.draw(&mut sketch);
    let is_silhouette = matches!(icon, Icon::Silhouette(_));
    if magnification >= LARGE_MAGNIFICATION && !is_silhouette {
        corner_brackets(&mut sketch, icon.size());
    }
    ui_image(&sketch.pixmap)
}

/// `pixmap` as an image for an [`ImageNode`].
pub(crate) fn ui_image(pixmap: &Pixmap) -> Image {
    // tiny-skia stores premultiplied alpha; the UI blends straight alpha.
    let data = pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        })
        .collect();
    Image::new(
        Extent3d {
            width: pixmap.width(),
            height: pixmap.height(),
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    )
}

/// From how many times its own size on an icon stands in corner brackets: smaller, they would
/// only clutter it.
const LARGE_MAGNIFICATION: f32 = 2.5;

/// Faint brackets in the four corners round a large icon.
fn corner_brackets(sketch: &mut Sketch, size: Vec2) {
    const INSET: f32 = 0.2;
    const ARM: f32 = 1.2;
    sketch.width = 0.6;
    sketch.dash = None;
    sketch.ink = 0.5;
    for (x, right) in [(INSET, ARM), (size.x - INSET, -ARM)] {
        for (y, down) in [(INSET, ARM), (size.y - INSET, -ARM)] {
            sketch.polyline(&[(x, y + down), (x, y), (x + right, y)]);
        }
    }
}

/// A line of long dashes and dots, as an axis of symmetry is drawn, for the drawings of the
/// devices.
fn centre_line(sketch: &mut Sketch, from: Point, to: Point) {
    let [dash, dot, space] = [8.0, 1.5, 2.5];
    let (from, to) = (Vec2::from(from), Vec2::from(to));
    let length = from.distance(to);
    let at = |distance: f32| {
        let point = from.lerp(to, distance.min(length) / length);
        (point.x, point.y)
    };
    let mut distance = 0.0;
    while distance < length {
        sketch.line(at(distance), at(distance + dash));
        distance += dash + space;
        sketch.line(at(distance), at(distance + dot));
        distance += dot + space;
    }
}

/// A pen on an icon's pixmap, in the icon's units ([`Icon::size`]) from its top left
/// corner, `scale` physical px each. Draws white at `ink` opacity, `width` wide (times
/// `line_scale`, see [`rasterize`]), dashed when `dash` (dash and gap length) is set.
struct Sketch {
    pixmap: Pixmap,
    scale: f32,
    line_scale: f32,
    ink: f32,
    width: f32,
    dash: Option<f32>,
}

type Point = (f32, f32);

impl Sketch {
    fn paint(&self) -> Paint<'static> {
        let mut paint = Paint::default();
        paint.set_color_rgba8(255, 255, 255, (self.ink * 255.0) as u8);
        paint.anti_alias = true;
        paint
    }

    fn stroke_path(&mut self, build: impl FnOnce(&mut PathBuilder)) {
        let mut builder = PathBuilder::new();
        build(&mut builder);
        let Some(path) = builder.finish() else {
            return;
        };
        let stroke = Stroke {
            width: self.width * self.line_scale,
            line_cap: LineCap::Butt,
            line_join: LineJoin::Miter,
            dash: self
                .dash
                .and_then(|length| StrokeDash::new(vec![length, length], 0.0)),
            ..default()
        };
        let paint = self.paint();
        self.pixmap.stroke_path(
            &path,
            &paint,
            &stroke,
            Transform::from_scale(self.scale, self.scale),
            None,
        );
    }

    fn fill_path(&mut self, build: impl FnOnce(&mut PathBuilder)) {
        let mut builder = PathBuilder::new();
        build(&mut builder);
        let Some(path) = builder.finish() else {
            return;
        };
        let paint = self.paint();
        self.pixmap.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::from_scale(self.scale, self.scale),
            None,
        );
    }

    /// Fills everything that the lines drawn so far enclose.
    fn fill_outline(&mut self) {
        /// How opaque (of 255) a pixel has to be to hold the outside out.
        const LINE_ALPHA: u8 = 60;
        let (width, height) = (self.pixmap.width() as usize, self.pixmap.height() as usize);
        let pixels = self.pixmap.pixels_mut();
        let mut outside = vec![false; pixels.len()];
        let on_edge = |index: usize| {
            let (x, y) = (index % width, index / width);
            x == 0 || y == 0 || x == width - 1 || y == height - 1
        };
        let mut open: Vec<usize> = (0..pixels.len()).filter(|&index| on_edge(index)).collect();
        while let Some(index) = open.pop() {
            if outside[index] || pixels[index].alpha() >= LINE_ALPHA {
                continue;
            }
            outside[index] = true;
            let x = index % width;
            open.extend((x > 0).then(|| index - 1));
            open.extend((x + 1 < width).then_some(index + 1));
            open.extend(index.checked_sub(width));
            open.extend((index + width < outside.len()).then_some(index + width));
        }
        for (pixel, outside) in pixels.iter_mut().zip(outside) {
            if !outside {
                *pixel = ColorU8::from_rgba(255, 255, 255, 255).premultiply();
            }
        }
    }

    fn line(&mut self, from: Point, to: Point) {
        self.polyline(&[from, to]);
    }

    fn polyline(&mut self, points: &[Point]) {
        self.stroke_path(|path| trace(path, points, false));
    }

    fn polygon(&mut self, points: &[Point]) {
        self.stroke_path(|path| trace(path, points, true));
    }

    fn fill_polygon(&mut self, points: &[Point]) {
        self.fill_path(|path| trace(path, points, true));
    }

    fn circle(&mut self, center: Point, radius: f32) {
        self.stroke_path(|path| path.push_circle(center.0, center.1, radius));
    }

    fn fill_circle(&mut self, center: Point, radius: f32) {
        self.fill_path(|path| path.push_circle(center.0, center.1, radius));
    }

    /// An arc from `from` to `to` (radians, clockwise from the top).
    fn arc(&mut self, center: Point, radius: f32, from: f32, to: f32) {
        self.polyline(&arc_points(center, radius, from, to));
    }
}

fn trace(path: &mut PathBuilder, points: &[Point], closed: bool) {
    let Some((&(x, y), rest)) = points.split_first() else {
        return;
    };
    path.move_to(x, y);
    for &(x, y) in rest {
        path.line_to(x, y);
    }
    if closed {
        path.close();
    }
}

/// Points along an arc (radians, clockwise from the top), close enough to look round.
fn arc_points(center: Point, radius: f32, from: f32, to: f32) -> Vec<Point> {
    let segments = (((to - from).abs() / TAU) * 64.0).ceil().max(1.0) as usize;
    (0..=segments)
        .map(|step| {
            let angle = from + (to - from) * step as f32 / segments as f32;
            on_circle(center, radius, angle)
        })
        .collect()
}

/// The point at `angle` (radians, clockwise from the top) on a circle.
fn on_circle(center: Point, radius: f32, angle: f32) -> Point {
    (
        center.0 + radius * angle.sin(),
        center.1 - radius * angle.cos(),
    )
}

/// The ship's plan from above, nose up, filling a `size` box at `origin`.
fn ship_outline(origin: Point, size: f32) -> Vec<Point> {
    [
        (0.5, 0.0),
        (0.82, 0.72),
        (0.7, 0.96),
        (0.3, 0.96),
        (0.18, 0.72),
    ]
    .into_iter()
    .map(|(x, y)| (origin.0 + x * size, origin.1 + y * size))
    .collect()
}

/// The shield: an arc over a small ship.
fn shield(sketch: &mut Sketch) {
    sketch.arc((6.0, 7.0), 5.5, -0.42 * PI, 0.42 * PI);
    sketch.ink = 0.6;
    sketch.polygon(&ship_outline((3.5, 4.5), 5.0));
}

/// The hull: the ship's plan with a rib across it.
fn hull(sketch: &mut Sketch) {
    sketch.polygon(&ship_outline((0.5, 0.5), 11.0));
    sketch.ink = 0.5;
    sketch.line((2.8, 8.4), (9.2, 8.4));
    sketch.dash = Some(1.0);
    sketch.line((6.0, 2.5), (6.0, 11.0));
}

/// A turret from above, barrel up, as its model is built
/// (`tools/cad/kyper_cad/turrets.py`): its housing and what it fires through.
fn weapon(sketch: &mut Sketch, kind: WeaponKind) {
    match kind {
        // An armoured wedge, a slotted jacket and a broad muzzle brake.
        WeaponKind::Cannon => {
            sketch.polygon(&[
                (5.2, 6.8),
                (8.8, 6.8),
                (10.8, 9.0),
                (10.8, 11.5),
                (9.5, 13.4),
                (4.5, 13.4),
                (3.2, 11.5),
                (3.2, 9.0),
            ]);
            sketch.polyline(&[(5.9, 6.8), (5.9, 2.2), (8.1, 2.2), (8.1, 6.8)]);
            sketch.polygon(&[(4.5, 0.6), (9.5, 0.6), (9.5, 2.2), (4.5, 2.2)]);
            sketch.ink = 0.55;
            for y in [3.6, 5.0] {
                sketch.line((5.9, y), (8.1, y));
            }
            sketch.fill_circle((7.0, 10.4), 1.1);
        }
        // Twin rails with coils down their outsides, capacitors splayed at the back.
        WeaponKind::ChargeCannon => {
            sketch.polygon(&[
                (5.2, 7.5),
                (8.8, 7.5),
                (9.2, 10.0),
                (8.6, 13.4),
                (5.4, 13.4),
                (4.8, 10.0),
            ]);
            for side in [-1.0, 1.0] {
                let x = 7.0 + side * 1.4;
                sketch.line((x, 0.4), (x, 7.5));
                for y in [1.8, 3.6, 5.4] {
                    sketch.line((x, y), (x + side * 2.0, y));
                }
                sketch.line((7.0 + side * 2.2, 9.4), (7.0 + side * 5.0, 12.4));
                sketch.line((7.0 + side * 2.1, 11.2), (7.0 + side * 3.6, 13.4));
            }
            sketch.ink = 0.55;
            sketch.line((7.0, 9.0), (7.0, 12.0));
        }
        // A revolver drum behind a fat, short barrel.
        WeaponKind::GrenadeLauncher => {
            sketch.polygon(&[(4.6, 1.4), (9.4, 1.4), (9.4, 6.4), (4.6, 6.4)]);
            sketch.line((3.8, 1.4), (10.2, 1.4));
            sketch.polygon(&[(3.0, 6.4), (11.0, 6.4), (11.0, 12.4), (3.0, 12.4)]);
            sketch.line((5.0, 13.6), (9.0, 13.6));
            sketch.ink = 0.55;
            for x in [5.7, 8.3] {
                sketch.line((x, 6.4), (x, 12.4));
            }
            sketch.line((4.6, 3.6), (9.4, 3.6));
        }
        // A spindle through rings that shrink towards the ball at its tip.
        WeaponKind::IonCannon => {
            sketch.polygon(&[
                (4.4, 9.6),
                (9.6, 9.6),
                (10.8, 11.4),
                (9.6, 13.5),
                (4.4, 13.5),
                (3.2, 11.4),
            ]);
            sketch.line((7.0, 9.6), (7.0, 2.6));
            for (y, half) in [(8.0, 4.6), (5.9, 3.4), (3.9, 2.2)] {
                sketch.line((7.0 - half, y), (7.0 + half, y));
            }
            sketch.fill_circle((7.0, 1.6), 1.3);
        }
        // A round optics drum, a thin emitter and the wide focusing hoop on its rods.
        WeaponKind::MiningLaser => {
            let drum = (7.0, 10.2);
            sketch.circle(drum, 3.3);
            sketch.line((7.0, 6.9), (7.0, 2.6));
            sketch.line((3.8, 1.0), (10.2, 1.0));
            sketch.polyline(&[(4.4, 1.0), (7.0, 5.0), (9.6, 1.0)]);
            sketch.ink = 0.55;
            sketch.circle(drum, 1.7);
            for x in [2.4, 11.6] {
                sketch.line((x, 9.0), (x, 13.4));
            }
        }
    }
}

fn item(sketch: &mut Sketch, kind: ItemKind) {
    match kind {
        ItemKind::ShieldCharge => {
            sketch.arc((7.0, 8.5), 6.0, -0.4 * PI, 0.4 * PI);
            sketch.line((7.0, 5.0), (7.0, 11.0));
            sketch.line((4.0, 8.0), (10.0, 8.0));
        }
        ItemKind::RepairKit => {
            sketch.polygon(&[
                (5.0, 1.5),
                (9.0, 1.5),
                (9.0, 5.0),
                (12.5, 5.0),
                (12.5, 9.0),
                (9.0, 9.0),
                (9.0, 12.5),
                (5.0, 12.5),
                (5.0, 9.0),
                (1.5, 9.0),
                (1.5, 5.0),
                (5.0, 5.0),
            ]);
        }
        ItemKind::BasicProbe => {
            sketch.circle((7.0, 9.0), 3.5);
            sketch.line((7.0, 5.5), (7.0, 1.5));
            sketch.ink = 0.6;
            sketch.arc((7.0, 9.0), 6.0, -0.3 * PI, -0.1 * PI);
            sketch.arc((7.0, 9.0), 6.0, 0.1 * PI, 0.3 * PI);
        }
        ItemKind::DroneProbe => {
            let hexagon: Vec<Point> = (0..6)
                .map(|corner| on_circle((7.0, 7.0), 4.5, corner as f32 * TAU / 6.0 + PI / 6.0))
                .collect();
            sketch.polygon(&hexagon);
            for corner in 0..4 {
                let angle = corner as f32 * TAU / 4.0 + PI / 4.0;
                sketch.line(
                    on_circle((7.0, 7.0), 5.0, angle),
                    on_circle((7.0, 7.0), 6.8, angle),
                );
            }
            sketch.fill_circle((7.0, 7.0), 1.2);
        }
        // A detector hoop round the drone.
        ItemKind::Prospector => {
            sketch.circle((7.0, 7.0), 5.8);
            sketch.circle((7.0, 7.0), 1.9);
            for corner in 0..4 {
                let angle = (corner as f32 + 0.5) * TAU / 4.0;
                sketch.line(
                    on_circle((7.0, 7.0), 1.9, angle),
                    on_circle((7.0, 7.0), 5.8, angle),
                );
            }
        }
        // The drone, its arms open round what it fetches.
        ItemKind::CollectorDrone => {
            sketch.circle((7.0, 10.0), 3.0);
            sketch.polyline(&[(4.8, 8.0), (2.5, 5.0), (4.5, 1.5)]);
            sketch.polyline(&[(9.2, 8.0), (11.5, 5.0), (9.5, 1.5)]);
            sketch.fill_circle((7.0, 3.5), 1.4);
        }
        ItemKind::EmpRocket => {
            sketch.polyline(&[
                (3.0, 13.5),
                (3.0, 4.0),
                (4.75, 0.5),
                (6.5, 4.0),
                (6.5, 13.5),
            ]);
            sketch.line((3.0, 10.5), (6.5, 10.5));
            sketch.polyline(&[(12.0, 2.0), (9.0, 7.0), (12.5, 7.0), (9.5, 12.5)]);
        }
        ItemKind::EmpMine => {
            sketch.circle((7.0, 7.0), 4.2);
            for spike in 0..4 {
                let angle = (spike as f32 + 0.5) * TAU / 4.0;
                sketch.line(
                    on_circle((7.0, 7.0), 4.2, angle),
                    on_circle((7.0, 7.0), 6.8, angle),
                );
            }
            sketch.polyline(&[(8.0, 4.0), (5.8, 7.3), (8.3, 7.0), (6.2, 10.2)]);
        }
        ItemKind::Rocket => {
            sketch.polygon(&[(7.0, 0.5), (9.0, 3.5), (9.0, 10.0), (5.0, 10.0), (5.0, 3.5)]);
            sketch.polyline(&[(5.0, 7.5), (2.5, 11.0), (5.0, 11.0)]);
            sketch.polyline(&[(9.0, 7.5), (11.5, 11.0), (9.0, 11.0)]);
            sketch.ink = 0.6;
            sketch.dash = Some(1.0);
            sketch.line((7.0, 11.0), (7.0, 14.0));
        }
        ItemKind::Mine => {
            let casing: Vec<Point> = (0..8)
                .map(|corner| on_circle((7.0, 7.0), 3.9, (corner as f32 + 0.5) * TAU / 8.0))
                .collect();
            sketch.polygon(&casing);
            sketch.fill_circle((7.0, 7.0), 1.2);
            for spike in 0..8 {
                let angle = spike as f32 * TAU / 8.0;
                sketch.line(
                    on_circle((7.0, 7.0), 3.5, angle),
                    on_circle((7.0, 7.0), 6.0, angle),
                );
            }
        }
        ItemKind::Flare => {
            sketch.fill_circle((7.0, 7.0), 1.5);
            for ray in 0..8 {
                let angle = ray as f32 * TAU / 8.0;
                let reach = if ray % 2 == 0 { 6.5 } else { 4.5 };
                sketch.line(
                    on_circle((7.0, 7.0), 2.8, angle),
                    on_circle((7.0, 7.0), reach, angle),
                );
            }
        }
        ItemKind::Smoke => {
            sketch.circle((4.5, 8.5), 3.0);
            sketch.circle((9.5, 8.5), 3.0);
            sketch.circle((7.0, 5.0), 3.0);
        }
        ItemKind::Decoy => {
            sketch.dash = Some(1.5);
            sketch.polygon(&ship_outline((1.5, 1.0), 11.0));
            sketch.dash = None;
            sketch.fill_circle((7.0, 7.5), 1.2);
        }
        // The drill between the jaws of its press.
        ItemKind::CompressingRig => {
            sketch.polygon(&[(1.0, 1.5), (4.0, 1.5), (4.0, 7.5), (1.0, 7.5)]);
            sketch.polygon(&[(10.0, 1.5), (13.0, 1.5), (13.0, 7.5), (10.0, 7.5)]);
            sketch.fill_circle((7.0, 4.5), 1.4);
            sketch.polyline(&[(4.5, 9.0), (9.5, 9.0), (7.0, 12.5), (4.5, 9.0)]);
            sketch.ink = 0.6;
            sketch.line((1.0, 13.0), (13.0, 13.0));
        }
        ItemKind::MiningRig => {
            sketch.polyline(&[(2.0, 12.5), (7.0, 5.0), (12.0, 12.5)]);
            sketch.line((7.0, 5.0), (7.0, 12.5));
            sketch.polyline(&[(5.5, 1.0), (8.5, 2.5), (5.5, 4.0)]);
            sketch.ink = 0.6;
            sketch.line((1.0, 13.0), (13.0, 13.0));
        }
        // The pylon on its rock, with canisters on both flanks.
        ItemKind::CanisterDepot => {
            sketch.line((7.0, 1.0), (7.0, 13.0));
            for y in [3.0, 7.5] {
                sketch.polygon(&[(1.5, y), (5.5, y), (5.5, y + 2.5), (1.5, y + 2.5)]);
                sketch.polygon(&[(8.5, y), (12.5, y), (12.5, y + 2.5), (8.5, y + 2.5)]);
            }
            sketch.ink = 0.6;
            sketch.line((1.0, 13.0), (13.0, 13.0));
        }
        // What goes in on the left and comes out on the right of its core, a fused substance's hexagon.
        ItemKind::Synthesizer => {
            sketch.polygon(&[
                (7.0, 2.5),
                (10.9, 4.75),
                (10.9, 9.25),
                (7.0, 11.5),
                (3.1, 9.25),
                (3.1, 4.75),
            ]);
            sketch.fill_circle((7.0, 7.0), 1.8);
            for y in [4.0, 7.0, 10.0] {
                sketch.line((0.5, y), (2.0, y));
            }
            sketch.line((12.0, 7.0), (13.5, 7.0));
            sketch.ink = 0.6;
            sketch.line((3.0, 13.3), (11.0, 13.3));
        }
        // A gun on its base, on the rock.
        ItemKind::SentryKit => {
            sketch.polyline(&[(2.5, 12.5), (4.5, 8.0), (9.5, 8.0), (11.5, 12.5)]);
            sketch.fill_circle((7.0, 7.0), 1.8);
            sketch.line((7.0, 7.0), (12.0, 1.5));
            sketch.ink = 0.6;
            sketch.line((1.0, 13.0), (13.0, 13.0));
        }
        // Two half rings that don't meet round a core, as its model.
        ItemKind::WarpBeacon => {
            let center = (7.0, 7.0);
            sketch.arc(center, 5.8, 0.1 * PI, 0.9 * PI);
            sketch.arc(center, 5.8, 1.1 * PI, 1.9 * PI);
            sketch.fill_circle(center, 1.6);
            sketch.ink = 0.6;
            sketch.line((7.0, 0.5), (7.0, 3.6));
            sketch.line((7.0, 10.4), (7.0, 13.5));
        }
    }
}

/// A module from above, nose up, as it sits in a ship: engines and their flames point
/// down, out of the back.
fn module_icon(sketch: &mut Sketch, module: Module) {
    match module {
        Module::Bow(Bow::Basic) => {
            sketch.polygon(&[
                (7.0, 0.5),
                (10.5, 8.0),
                (10.5, 12.5),
                (3.5, 12.5),
                (3.5, 8.0),
            ]);
            jet_nozzles(sketch, 9.5, 1.5);
            sketch.ink = 0.5;
            sketch.dash = Some(1.0);
            sketch.line((7.0, 3.0), (7.0, 12.5));
        }
        Module::Bow(Bow::Ram) => {
            // A blunt armoured head on shock absorbers.
            sketch.polygon(&[(3.5, 1.0), (10.5, 1.0), (12.5, 4.5), (1.5, 4.5)]);
            sketch.polygon(&[(2.5, 7.0), (11.5, 7.0), (11.5, 12.5), (2.5, 12.5)]);
            for x in [4.5, 9.5] {
                sketch.line((x, 4.5), (x, 7.0));
            }
            // The head's hatching, as a section is drawn.
            sketch.ink = 0.55;
            for x in [3.0, 5.5, 8.0] {
                sketch.line((x, 4.5), (x + 2.3, 1.0));
            }
        }
        // A shallow dish across the nose, its feed in the middle.
        Module::Bow(Bow::Scanner) => {
            sketch.arc((7.0, 0.2), 5.6, 0.68 * PI, 1.32 * PI);
            sketch.line((2.2, 3.1), (11.8, 3.1));
            sketch.line((7.0, 3.1), (7.0, 1.2));
            sketch.fill_circle((7.0, 1.2), 0.8);
            sketch.polygon(&[(4.0, 7.4), (10.0, 7.4), (10.5, 12.5), (3.5, 12.5)]);
            jet_nozzles(sketch, 10.0, 1.5);
        }
        // Two open jaws, as wide as the ship.
        Module::Bow(Bow::Salvage) => {
            for side in [-1.0, 1.0] {
                let at = |x: f32, y: f32| (7.0 + side * x, y);
                sketch.polygon(&[
                    at(3.4, 7.2),
                    at(6.2, 5.0),
                    at(5.2, 1.0),
                    at(1.6, 0.6),
                    at(3.6, 2.6),
                    at(3.8, 4.6),
                    at(1.4, 7.2),
                ]);
            }
            sketch.polygon(&[(3.0, 7.2), (11.0, 7.2), (10.5, 12.5), (3.5, 12.5)]);
            jet_nozzles(sketch, 10.0, 1.5);
        }
        Module::Core(core) => {
            let center = (7.0, 7.0);
            let half = match core {
                Core::Basic => 4.0,
                Core::Large | Core::Fusion => 6.0,
            };
            // Chamfered, as the armour plates on its corners are.
            let cut = half * 0.4;
            sketch.polygon(&[
                (7.0 - half + cut, 7.0 - half),
                (7.0 + half - cut, 7.0 - half),
                (7.0 + half, 7.0 - half + cut),
                (7.0 + half, 7.0 + half - cut),
                (7.0 + half - cut, 7.0 + half),
                (7.0 - half + cut, 7.0 + half),
                (7.0 - half, 7.0 + half - cut),
                (7.0 - half, 7.0 - half + cut),
            ]);
            match core {
                Core::Basic => sketch.circle(center, 2.0),
                Core::Large | Core::Fusion => {
                    sketch.circle(center, 4.0);
                    sketch.ink = 0.55;
                    sketch.circle(center, 2.2);
                }
            }
            // The fusion core's field coils round its ring.
            if core == Core::Fusion {
                sketch.ink = 1.0;
                for coil in 0..8 {
                    let angle = coil as f32 * TAU / 8.0;
                    sketch.line(on_circle(center, 4.0, angle), on_circle(center, 5.6, angle));
                }
            }
            sketch.ink = 1.0;
            sketch.fill_circle(center, 1.0);
        }
        Module::Frame => {
            sketch.polygon(&[(3.5, 1.0), (10.5, 1.0), (10.5, 13.0), (3.5, 13.0)]);
            sketch.ink = 0.5;
            sketch.line((3.5, 1.0), (10.5, 13.0));
            sketch.line((10.5, 1.0), (3.5, 13.0));
            sketch.ink = 1.0;
            // An engine on each flank, its nozzle out of the back.
            for (inner, outer) in [(3.5, 0.5), (10.5, 13.5)] {
                sketch.polyline(&[(inner, 5.0), (outer, 5.0), (outer, 9.0), (inner, 9.0)]);
                sketch.fill_circle(((inner + outer) / 2.0, 7.0), 0.7);
            }
        }
        Module::CargoPod => {
            // Two banded drums either side of the keel, the fill gauge across them.
            for x in [0.8, 8.4] {
                sketch.polygon(&[(x, 3.0), (x + 4.8, 3.0), (x + 4.8, 11.0), (x, 11.0)]);
            }
            for y in [3.8, 10.2] {
                sketch.line((5.6, y), (8.4, y));
            }
            sketch.ink = 0.55;
            for x in [2.4, 4.0, 10.0, 11.6] {
                sketch.line((x, 3.0), (x, 11.0));
            }
            sketch.dash = Some(1.0);
            sketch.line((0.8, 7.0), (13.2, 7.0));
            sketch.dash = None;
        }
        Module::Stern => {
            sketch.polygon(&[(2.0, 1.0), (12.0, 1.0), (10.0, 8.5), (4.0, 8.5)]);
            jet_nozzles(sketch, 4.0, 1.8);
            nozzle(sketch, 7.0, 8.5, 2.0, 3.0);
            flame(sketch, &[7.0], 12.0);
        }
        Module::Engine(engine) => {
            let (half, length) = match engine {
                Engine::Small | Engine::Vectored => (2.0, 4.0),
                Engine::Large => (3.5, 5.0),
                Engine::Double => (5.0, 4.5),
            };
            let mount = 5.0 - length / 2.0;
            sketch.polygon(&[
                (7.0 - half, mount),
                (7.0 + half, mount),
                (7.0 + half, 5.0),
                (7.0 - half, 5.0),
            ]);
            match engine {
                Engine::Small | Engine::Large | Engine::Vectored => {
                    nozzle(sketch, 7.0, 5.0, half, length);
                }
                Engine::Double => {
                    for x in [3.8, 10.2] {
                        nozzle(sketch, x, 5.0, 1.5, length);
                    }
                }
            }
            let exit = 5.0 + length;
            match engine {
                Engine::Small => flame(sketch, &[7.0], exit + 1.0),
                Engine::Large => flame(sketch, &[5.0, 7.0, 9.0], exit + 1.0),
                Engine::Double => flame(sketch, &[3.8, 10.2], exit + 1.0),
                // The nozzle swivels on its gimbal: a hinge and its swing.
                Engine::Vectored => {
                    flame(sketch, &[7.0], exit + 1.0);
                    sketch.fill_circle((7.0, 5.0), 0.8);
                    sketch.ink = 0.8;
                    sketch.arc((7.0, 5.0), 7.5, 0.78 * PI, 1.22 * PI);
                    arrow_head(sketch, on_circle((7.0, 5.0), 7.5, 0.78 * PI), 0.28 * PI);
                    arrow_head(sketch, on_circle((7.0, 5.0), 7.5, 1.22 * PI), 1.72 * PI);
                    sketch.ink = 1.0;
                }
            }
        }
        Module::Jets(jets) => {
            sketch.polygon(&[(6.0, 1.0), (8.0, 1.0), (8.0, 13.0), (6.0, 13.0)]);
            let reach = match jets {
                Jets::Basic | Jets::Vectored => 2.5,
                Jets::Strong => 4.0,
            };
            for side in [-1.0, 1.0] {
                let root = 7.0 + side;
                let mouth = 7.0 + side * (1.0 + reach);
                let flare = reach / 2.5;
                sketch.polygon(&[
                    (root, 6.0),
                    (mouth, 7.0 - flare),
                    (mouth, 7.0 + flare),
                    (root, 8.0),
                ]);
                sketch.ink = 0.6;
                sketch.dash = Some(1.0);
                let puffs: &[f32] = match jets {
                    Jets::Basic | Jets::Vectored => &[7.0],
                    Jets::Strong => &[6.0, 8.0],
                };
                for &y in puffs {
                    sketch.line((mouth + side * 0.5, y), (side.mul_add(7.0, 7.0), y));
                }
                sketch.dash = None;
                // On gimbals: they push forwards and backwards too.
                if jets == Jets::Vectored {
                    sketch.ink = 0.7;
                    let x = 7.0 + side * 4.0;
                    sketch.line((x, 4.5), (x, 1.5));
                    sketch.line((x, 9.5), (x, 12.5));
                    arrow_head(sketch, (x, 1.5), 0.0);
                    arrow_head(sketch, (x, 12.5), PI);
                }
                sketch.ink = 1.0;
            }
        }
    }
}

/// A rocket nozzle's bell from above, out of the back from (`x`, `throat`): `half` wide at
/// the throat, flaring over `length`.
fn nozzle(sketch: &mut Sketch, x: f32, throat: f32, half: f32, length: f32) {
    let mouth = half + length * 0.3;
    sketch.polygon(&[
        (x - half, throat),
        (x + half, throat),
        (x + mouth, throat + length),
        (x - mouth, throat + length),
    ]);
}

/// Flames out of the back, dashed, from `top` to the icon's bottom edge.
fn flame(sketch: &mut Sketch, columns: &[f32], top: f32) {
    sketch.ink = 0.6;
    sketch.dash = Some(1.0);
    for &x in columns {
        sketch.line((x, top), (x, 14.0));
    }
    sketch.dash = None;
    sketch.ink = 1.0;
}

/// A pair of small manoeuvring jets on a hull's flanks at `y`, sticking out `reach` from
/// the 3.5–10.5 hull.
fn jet_nozzles(sketch: &mut Sketch, y: f32, reach: f32) {
    for (edge, side) in [(3.5, -1.0), (10.5, 1.0)] {
        let mouth = edge + side * reach;
        sketch.polygon(&[
            (edge, y - 0.7),
            (mouth, y - 1.2),
            (mouth, y + 1.2),
            (edge, y + 0.7),
        ]);
    }
}

/// An open arrow head at `tip`, pointing `angle` (radians, clockwise from the top).
fn arrow_head(sketch: &mut Sketch, tip: Point, angle: f32) {
    let back = |turn: f32| on_circle(tip, 1.5, angle + PI + turn);
    sketch.polyline(&[back(-0.6), tip, back(0.6)]);
}

/// The colour `thing`'s icon is tinted in, its point picked out: an item, weapon or substance in
/// the colour it's drawn in on the field, a module in the `livery` of the ship it is for
/// ([`livery::paint`](crate::livery::paint)), its glow or its flame.
pub fn accent_color(thing: Thing, livery: Color) -> Color {
    match thing {
        Thing::Item(kind) => item_color(kind),
        Thing::Weapon(WeaponKind::MiningLaser) => MINING_LASER_COLOR,
        Thing::Weapon(WeaponKind::Cannon) => CANNON_COLOR,
        Thing::Weapon(WeaponKind::ChargeCannon) => CHARGE_CANNON_COLOR,
        Thing::Weapon(WeaponKind::GrenadeLauncher) => GRENADE_LAUNCHER_COLOR,
        Thing::Weapon(WeaponKind::IonCannon) => ION_CANNON_COLOR,
        Thing::Module(Module::Core(_)) => CORE_GLOW_COLOR,
        Thing::Module(Module::Engine(_) | Module::Jets(_)) => FLAME_COLOR,
        Thing::Module(Module::Bow(_) | Module::Frame | Module::CargoPod | Module::Stern) => livery,
        Thing::DamagedPart(_) => accent_color(thing.whole(), livery),
        // They are of no use but for their class.
        Thing::Valuable(_) => colors::rarity(thing.rarity()),
        Thing::Material(kind) => material_color(kind),
        Thing::Substance(kind) => substance_color(kind),
    }
}

pub fn material_color(kind: MaterialKind) -> Color {
    match kind {
        MaterialKind::Scrap => SCRAP_COLOR,
        MaterialKind::Electronics => ELECTRONICS_COLOR,
        MaterialKind::DroneCore => DRONE_CORE_COLOR,
    }
}

/// The flames of engines, jets and rockets.
const FLAME_COLOR: Color = Color::srgb(1.0, 0.6, 0.25);

/// The clamp and drill from the side: the ship's bow at the bottom, nose up, the rock along the top
/// (a hatched line, as a surface is drawn), and the clamp arms (hinged, with a claw) and
/// the bit between.
fn clamp(sketch: &mut Sketch, stage: ClampStage) {
    const NOSE_Y: f32 = 10.0;
    const SHOULDER: Point = (5.0, 14.0);
    const ROCK_Y: f32 = 3.5;
    let mirror = |(x, y): Point| (18.0 - x, y);

    let rock = |sketch: &mut Sketch, solid: bool| {
        sketch.ink = if solid { 1.0 } else { 0.6 };
        sketch.dash = (!solid).then_some(1.5);
        sketch.line((1.0, ROCK_Y), (17.0, ROCK_Y));
        sketch.dash = None;
        sketch.ink = 0.45;
        for x in [2.0, 5.0, 8.0, 11.0, 14.0] {
            sketch.line((x, ROCK_Y - 0.5), (x + 2.5, ROCK_Y - 3.0));
        }
        sketch.ink = 1.0;
    };
    // The left arm from its shoulder through `elbow` to `hand`, a claw across the hand,
    // and its mirror image.
    let arms = |sketch: &mut Sketch, elbow: Point, hand: Point| {
        let forearm = Vec2::new(hand.0 - elbow.0, hand.1 - elbow.1).normalize_or_zero();
        let across = forearm.perp() * 1.2;
        let claw = [
            (hand.0 - across.x, hand.1 - across.y),
            (hand.0 + across.x, hand.1 + across.y),
        ];
        for side in [false, true] {
            let place = |point: Point| if side { mirror(point) } else { point };
            sketch.polyline(&[place(SHOULDER), place(elbow), place(hand)]);
            sketch.line(place(claw[0]), place(claw[1]));
            sketch.fill_circle(place(elbow), 0.9);
        }
    };
    // Chevrons between the nose and the rock, pointing `up` or down.
    let chevrons = |sketch: &mut Sketch, up: bool| {
        sketch.ink = 0.8;
        let rise = if up { 1.2 } else { -1.2 };
        for y in [6.0, 8.5] {
            sketch.polyline(&[
                (7.2, y + rise * 0.5),
                (9.0, y - rise * 0.5),
                (10.8, y + rise * 0.5),
            ]);
        }
        sketch.ink = 1.0;
    };
    // The bit out of the nose up to `tip`, its flutes hatched.
    let bit = |sketch: &mut Sketch, tip: f32| {
        sketch.polygon(&[
            (8.0, NOSE_Y),
            (8.0, tip + 1.5),
            (9.0, tip),
            (10.0, tip + 1.5),
            (10.0, NOSE_Y),
        ]);
        sketch.ink = 0.6;
        let mut y = NOSE_Y - 1.0;
        while y > tip + 2.0 {
            sketch.line((8.0, y), (10.0, y - 1.0));
            y -= 1.5;
        }
        sketch.ink = 1.0;
    };

    sketch.polyline(&[
        (5.0, 18.0),
        (5.0, 13.0),
        (7.0, NOSE_Y),
        (11.0, NOSE_Y),
        (13.0, 13.0),
        (13.0, 18.0),
    ]);
    match stage {
        ClampStage::Open => {
            sketch.ink = 0.6;
            arms(sketch, (3.2, 17.5), (3.2, 12.0));
        }
        ClampStage::Approaching => {
            rock(sketch, false);
            chevrons(sketch, true);
            sketch.ink = 0.6;
            arms(sketch, (2.6, 17.0), (2.0, 11.5));
        }
        ClampStage::Gripping => {
            rock(sketch, true);
            arms(sketch, (1.5, 12.0), (3.0, 7.0));
        }
        ClampStage::Clamped => {
            rock(sketch, true);
            arms(sketch, (1.5, 10.0), (4.5, ROCK_Y + 1.2));
        }
        // The bit on its way, out or back.
        ClampStage::Biting | ClampStage::Retracting => {
            rock(sketch, true);
            arms(sketch, (1.5, 10.0), (4.5, ROCK_Y + 1.2));
            bit(sketch, 6.0);
        }
        ClampStage::Drilling => {
            rock(sketch, true);
            arms(sketch, (1.5, 10.0), (4.5, ROCK_Y + 1.2));
            bit(sketch, 1.0);
        }
        ClampStage::Releasing => {
            rock(sketch, true);
            arms(sketch, (1.0, 13.0), (0.8, 8.0));
            chevrons(sketch, false);
        }
    }
}

/// An eye: closed, half open, open or struck out.
fn eye(sketch: &mut Sketch, signal: SignalIcon) {
    let (left, right, middle_y) = (1.5, 18.5, 6.0);
    let lid = |bulge: f32| -> Vec<Point> {
        (0..=16)
            .map(|step| {
                let t = step as f32 / 16.0;
                (
                    left + (right - left) * t,
                    middle_y - bulge * 4.0 * t * (1.0 - t),
                )
            })
            .collect()
    };
    match signal {
        SignalIcon::Hidden => {
            sketch.polyline(&lid(-3.5));
            sketch.ink = 0.7;
            for t in [0.25, 0.5, 0.75] {
                let x = left + (right - left) * t;
                let y = middle_y + 3.5 * 4.0 * t * (1.0 - t);
                sketch.line((x, y), (x + (t - 0.5) * 3.0, y + 2.5));
            }
        }
        SignalIcon::Glimpsed => {
            sketch.polyline(&lid(-4.0));
            sketch.ink = 0.7;
            sketch.dash = Some(1.5);
            sketch.polyline(&lid(2.5));
            sketch.dash = None;
            sketch.ink = 1.0;
            sketch.fill_circle((10.0, 7.0), 1.6);
        }
        SignalIcon::Seen => {
            sketch.polyline(&lid(-4.5));
            sketch.polyline(&lid(4.5));
            sketch.circle((10.0, middle_y), 3.0);
            sketch.fill_circle((10.0, middle_y), 1.4);
        }
        SignalIcon::Out => {
            sketch.ink = 0.5;
            sketch.polyline(&lid(-4.0));
            sketch.polyline(&lid(4.0));
            sketch.line((4.0, 11.0), (16.0, 1.0));
        }
    }
}

/// A relic: an orrery's rings, tilted into each other, round a globe. A data core: a hexagonal
/// block with tracks from its corners to the die in its middle.
fn valuable(sketch: &mut Sketch, kind: Valuable) {
    let centre = (7.0, 7.0);
    match kind {
        Valuable::Relic => {
            sketch.circle(centre, 5.8);
            sketch.fill_circle(centre, 1.7);
            sketch.ink = 0.7;
            for tilt in [-PI / 4.0, PI / 4.0] {
                sketch.polygon(&tilted_ring(centre, 5.8, 2.2, tilt));
            }
        }
        Valuable::DataCore(_) => {
            let hexagon = |radius: f32| -> Vec<Point> {
                (0..6)
                    .map(|corner| on_circle(centre, radius, corner as f32 * TAU / 6.0))
                    .collect()
            };
            sketch.polygon(&hexagon(6.2));
            sketch.fill_polygon(&hexagon(2.0));
            sketch.ink = 0.7;
            for corner in 0..6 {
                let angle = corner as f32 * TAU / 6.0;
                sketch.line(on_circle(centre, 3.0, angle), on_circle(centre, 5.0, angle));
            }
        }
    }
}

/// A gantry over a bed, its nozzle over what it makes: a hull's nose, a gun, a crate.
fn fabricator(sketch: &mut Sketch, kind: FabricatorKind) {
    sketch.polyline(&[(1.5, 11.5), (1.5, 1.8), (12.5, 1.8), (12.5, 11.5)]);
    sketch.line((0.5, 12.0), (13.5, 12.0));
    sketch.fill_polygon(&[(5.6, 1.8), (8.4, 1.8), (7.0, 4.6)]);
    sketch.ink = 0.8;
    match kind {
        FabricatorKind::ShipParts => {
            sketch.polygon(&[(7.0, 5.8), (9.8, 9.0), (9.8, 11.8), (4.2, 11.8), (4.2, 9.0)]);
        }
        FabricatorKind::Weapons => {
            sketch.polygon(&[(3.8, 8.2), (6.8, 8.2), (6.8, 11.8), (3.8, 11.8)]);
            sketch.line((6.8, 9.4), (10.8, 9.4));
        }
        FabricatorKind::Equipment => {
            sketch.polygon(&[(4.2, 7.0), (9.8, 7.0), (9.8, 11.8), (4.2, 11.8)]);
            sketch.line((4.2, 9.4), (9.8, 9.4));
        }
    }
}

/// Scrap: two torn plates, one over the other. Electronics: a chip with its legs. A drone core:
/// an eye in a belted ball, its cables cut off.
fn material(sketch: &mut Sketch, kind: MaterialKind) {
    match kind {
        MaterialKind::Scrap => {
            sketch.polygon(&[
                (1.0, 6.5),
                (6.0, 4.0),
                (9.0, 5.5),
                (12.5, 5.0),
                (11.0, 11.0),
                (6.5, 12.5),
                (4.5, 11.0),
                (2.0, 11.5),
            ]);
            sketch.ink = 0.7;
            sketch.polyline(&[(3.0, 5.0), (4.0, 1.5), (8.0, 2.5), (10.5, 1.5), (11.5, 4.5)]);
            sketch.line((4.0, 9.0), (9.0, 7.0));
        }
        MaterialKind::Electronics => {
            sketch.polygon(&[(3.0, 3.0), (11.0, 3.0), (11.0, 11.0), (3.0, 11.0)]);
            sketch.fill_polygon(&[(5.5, 5.5), (8.5, 5.5), (8.5, 8.5), (5.5, 8.5)]);
            sketch.ink = 0.7;
            for along in [4.5, 7.0, 9.5] {
                sketch.line((along, 0.8), (along, 3.0));
                sketch.line((along, 11.0), (along, 13.2));
                sketch.line((0.8, along), (3.0, along));
                sketch.line((11.0, along), (13.2, along));
            }
        }
        MaterialKind::DroneCore => {
            let centre = (7.0, 5.8);
            sketch.circle(centre, 4.8);
            sketch.fill_circle(centre, 1.9);
            sketch.ink = 0.7;
            sketch.line((0.8, 5.8), (3.6, 5.8));
            sketch.line((10.4, 5.8), (13.2, 5.8));
            for x in [5.0, 7.0, 9.0] {
                sketch.line((x, 11.0), (x, 13.4));
            }
        }
    }
}

/// A ring seen at a slant: an ellipse turned by `tilt` (radians, clockwise).
fn tilted_ring(center: Point, long: f32, short: f32, tilt: f32) -> Vec<Point> {
    (0..32)
        .map(|step| {
            let (sin, cos) = (step as f32 * TAU / 32.0).sin_cos();
            let (x, y) = (long * cos, short * sin);
            (
                center.0 + x * tilt.cos() - y * tilt.sin(),
                center.1 + x * tilt.sin() + y * tilt.cos(),
            )
        })
        .collect()
}

/// A lump of ore with two seams of metal across it.
fn brack(sketch: &mut Sketch) {
    sketch.polygon(&[
        (1.5, 8.0),
        (3.5, 3.0),
        (8.0, 1.5),
        (12.5, 5.0),
        (12.0, 10.0),
        (7.5, 12.5),
        (3.0, 11.5),
    ]);
    sketch.polyline(&[(2.6, 5.3), (6.0, 6.4), (8.0, 9.0), (11.9, 10.0)]);
    sketch.ink = 0.6;
    sketch.polyline(&[(5.8, 2.3), (8.6, 4.8), (12.4, 6.2)]);
}

/// Three shards out of one root, each with an edge down its face.
fn halcene(sketch: &mut Sketch) {
    sketch.polygon(&[(5.0, 12.5), (4.6, 4.0), (7.0, 1.0), (9.4, 4.0), (9.0, 12.5)]);
    sketch.polyline(&[(4.8, 8.6), (2.4, 5.8), (1.2, 7.4), (3.0, 12.5), (5.0, 12.5)]);
    sketch.polyline(&[
        (9.2, 7.4),
        (11.4, 4.8),
        (12.8, 6.6),
        (11.2, 12.5),
        (9.0, 12.5),
    ]);
    sketch.ink = 0.6;
    sketch.polyline(&[(4.6, 4.0), (7.0, 5.4), (9.4, 4.0)]);
    sketch.line((7.0, 5.4), (7.0, 12.5));
}

/// A floating blob with a droplet off it, and the light on its upper left.
fn morvane(sketch: &mut Sketch) {
    let center = (6.2, 7.8);
    let blob: Vec<Point> = (0..32)
        .map(|step| {
            let angle = step as f32 * TAU / 32.0;
            on_circle(center, 4.7 + 0.5 * (angle * 3.0).sin(), angle)
        })
        .collect();
    sketch.polygon(&blob);
    sketch.fill_circle((11.8, 2.6), 1.3);
    sketch.ink = 0.6;
    sketch.polyline(&[(3.6, 8.0), (4.1, 6.4), (5.4, 5.4)]);
}

/// A pressed block, seen from a corner.
fn pressed_substance(sketch: &mut Sketch) {
    let center = (7.0, 7.0);
    let corner = |index: usize| on_circle(center, 6.0, index as f32 * TAU / 6.0);
    sketch.polygon(&(0..6).map(corner).collect::<Vec<_>>());
    sketch.ink = 0.6;
    for index in [1, 3, 5] {
        sketch.line(center, corner(index));
    }
}

/// A shard of Halcene in a collar of Brack.
fn fused_substance(sketch: &mut Sketch) {
    let center = (7.0, 7.0);
    let collar: Vec<Point> = (0..6)
        .map(|index| on_circle(center, 6.0, index as f32 * TAU / 6.0))
        .collect();
    sketch.polygon(&collar);
    sketch.polygon(&[(7.0, 2.8), (9.2, 7.0), (7.0, 11.2), (4.8, 7.0)]);
    sketch.ink = 0.6;
    sketch.line((7.0, 2.8), (7.0, 11.2));
}

/// Banked: an arrow down into a tray.
fn banked(sketch: &mut Sketch) {
    sketch.polyline(&[(1.0, 6.5), (1.0, 11.5), (11.0, 11.5), (11.0, 6.5)]);
    sketch.line((6.0, 0.5), (6.0, 8.5));
    sketch.polyline(&[(3.5, 6.0), (6.0, 8.5), (8.5, 6.0)]);
}

/// The evac: an arrow lifting off a pad, in a ring with a tick at each quarter.
fn evac(sketch: &mut Sketch, evac: EvacIcon) {
    let center = (10.0, 10.0);
    let radius = 8.0;
    sketch.ink = 0.5;
    for quarter in 0..4 {
        let angle = quarter as f32 * TAU / 4.0;
        sketch.line(
            on_circle(center, radius + 0.8, angle),
            on_circle(center, radius + 2.0, angle),
        );
    }
    sketch.ink = 0.3;
    sketch.circle(center, radius);
    sketch.ink = 1.0;
    if let EvacIcon::Ring { steps } = evac
        && steps > 0
    {
        sketch.width = 2.0;
        sketch.arc(center, radius, 0.0, TAU * steps as f32 / RING_STEPS as f32);
        sketch.width = 1.0;
    }
    sketch.line((6.5, 14.0), (13.5, 14.0));
    sketch.line((10.0, 12.5), (10.0, 5.5));
    sketch.polyline(&[(7.5, 8.0), (10.0, 5.5), (12.5, 8.0)]);
    if evac == EvacIcon::Blocked {
        sketch.line((4.5, 15.5), (15.5, 4.5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::button_labels::{ButtonLayout, DPadCap, MouseCap, StickSide};

    /// Every icon in every state, in rows by subject.
    fn every_icon() -> Vec<Vec<Icon>> {
        vec![
            vec![
                Icon::Shield,
                Icon::Hull,
                Icon::Banked,
                Icon::Thing(Thing::Substance(SubstanceKind::Brack)),
                Icon::Thing(Thing::Substance(SubstanceKind::Pressed)),
                Icon::Thing(Thing::Substance(SubstanceKind::Fused)),
                Icon::Thing(Thing::Valuable(Valuable::Relic)),
                Icon::Thing(Thing::Valuable(Valuable::DataCore(Rarity::Rare))),
                Icon::Thing(Thing::Material(MaterialKind::Scrap)),
                Icon::Thing(Thing::Material(MaterialKind::Electronics)),
                Icon::Thing(Thing::Material(MaterialKind::DroneCore)),
            ],
            FabricatorKind::ALL
                .map(Icon::Fabricator)
                .into_iter()
                .chain(WeaponKind::ALL.map(|kind| Icon::Thing(Thing::Weapon(kind))))
                .collect(),
            WeaponKind::ALL
                .map(|kind| Icon::Silhouette(Thing::Weapon(kind)))
                .to_vec(),
            Module::ALL[..9]
                .iter()
                .map(|&module| Icon::Silhouette(Thing::Module(module)))
                .collect(),
            Module::ALL[9..]
                .iter()
                .map(|&module| Icon::Silhouette(Thing::Module(module)))
                .collect(),
            ItemKind::ALL
                .map(|kind| Icon::Silhouette(Thing::Item(kind)))
                .to_vec(),
            ItemKind::ALL
                .map(|kind| Icon::Thing(Thing::Item(kind)))
                .into_iter()
                .chain([Icon::NoItem])
                .collect(),
            Module::ALL[..9]
                .iter()
                .map(|&module| Icon::Thing(Thing::Module(module)))
                .collect(),
            Module::ALL[9..]
                .iter()
                .map(|&module| Icon::Thing(Thing::Module(module)))
                .collect(),
            [
                ClampStage::Open,
                ClampStage::Approaching,
                ClampStage::Gripping,
                ClampStage::Clamped,
                ClampStage::Biting,
                ClampStage::Drilling,
                ClampStage::Releasing,
            ]
            .map(Icon::Clamp)
            .to_vec(),
            [
                SignalIcon::Hidden,
                SignalIcon::Glimpsed,
                SignalIcon::Seen,
                SignalIcon::Out,
            ]
            .map(Icon::Signal)
            .to_vec(),
            [
                EvacIcon::ring(0.0),
                EvacIcon::ring(0.4),
                EvacIcon::ring(1.0),
                EvacIcon::Blocked,
            ]
            .map(Icon::Evac)
            .to_vec(),
        ]
    }

    /// Every cap: a row per kind of controller, the ones they share, keys and mouse.
    fn every_cap() -> Vec<Vec<Icon>> {
        let pad = |layout: ButtonLayout| {
            [
                GamepadButton::South,
                GamepadButton::East,
                GamepadButton::West,
                GamepadButton::North,
                GamepadButton::LeftTrigger,
                GamepadButton::RightTrigger,
                GamepadButton::LeftTrigger2,
                GamepadButton::RightTrigger2,
                GamepadButton::Select,
                GamepadButton::Start,
                GamepadButton::Mode,
            ]
            .map(|button| layout.cap(button))
            .to_vec()
        };
        let shared = vec![
            ButtonCap::DPad(DPadCap::Up),
            ButtonCap::DPad(DPadCap::Down),
            ButtonCap::DPad(DPadCap::Left),
            ButtonCap::DPad(DPadCap::Right),
            ButtonCap::Stick(StickSide::Left),
            ButtonCap::Stick(StickSide::Right),
            ButtonCap::StickClick(StickSide::Left),
            ButtonCap::StickClick(StickSide::Right),
            ButtonCap::Unbound,
        ];
        let mouse = [
            MouseCap::Move,
            MouseCap::Button(MouseButton::Left),
            MouseCap::Button(MouseButton::Middle),
            MouseCap::Button(MouseButton::Right),
            MouseCap::Button(MouseButton::Back),
            MouseCap::Button(MouseButton::Forward),
        ];
        let keys = [
            KeyCode::KeyE,
            KeyCode::Tab,
            KeyCode::Enter,
            KeyCode::ShiftLeft,
        ];
        [
            pad(ButtonLayout::Xbox),
            pad(ButtonLayout::PlayStation),
            pad(ButtonLayout::Nintendo),
            shared,
            mouse.map(ButtonCap::Mouse).to_vec(),
            keys.map(ButtonCap::Key).to_vec(),
        ]
        .map(|caps| caps.into_iter().map(Icon::Cap).collect())
        .to_vec()
    }

    #[test]
    fn every_icon_draws_something() {
        for icon in every_icon().into_iter().chain(every_cap()).flatten() {
            let image = rasterize(icon, (icon.size() * 2.0).as_uvec2(), 2.0);
            let data = image.data.expect("drawn on the CPU");
            assert!(
                data.chunks(4).any(|pixel| pixel[3] > 0),
                "{icon:?} is blank"
            );
        }
    }

    /// `KYPER_ICON_SHEET=<file.rgba>`: writes every icon (the buttons' caps with
    /// `KYPER_ICON_SHEET_OF=caps`) at 4× to a raw RGBA file (its size
    /// is printed), to look at them all at once, e.g. with
    /// `magick -size <w>x<h> -depth 8 rgba:<file.rgba> sheet.png`.
    #[test]
    fn icon_sheet() {
        let Some(path) = std::env::var_os("KYPER_ICON_SHEET") else {
            return;
        };
        const SCALE: f32 = 4.0;
        let (rows, cell) = match std::env::var("KYPER_ICON_SHEET_OF").as_deref() {
            Ok("caps") => (every_cap(), 48),
            _ => (every_icon(), 24),
        };
        let cell = cell * SCALE as u32;
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0) as u32;
        let (width, height) = (columns * cell, rows.len() as u32 * cell);
        let mut sheet = vec![0u8; (width * height * 4) as usize];
        for (row, icons) in rows.iter().enumerate() {
            for (column, &icon) in icons.iter().enumerate() {
                let image = rasterize(icon, (icon.size() * SCALE).as_uvec2(), SCALE);
                let size = image.size();
                let data = image.data.expect("drawn on the CPU");
                for y in 0..size.y {
                    for x in 0..size.x {
                        let from = ((y * size.x + x) * 4) as usize;
                        let to = (((row as u32 * cell + y) * width + column as u32 * cell + x) * 4)
                            as usize;
                        sheet[to..to + 4].copy_from_slice(&data[from..from + 4]);
                    }
                }
            }
        }
        std::fs::write(&path, sheet).expect("the sheet is written");
        println!("icon sheet: {width}x{height}");
    }
}
