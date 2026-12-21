//! The HUD's icons: line drawings like the parts of a technical drawing (hairline outlines,
//! dashed construction lines, hatched surfaces), drawn with tiny-skia at the scale of the
//! view they show on, so they stay smooth at any window scale. The pixel font stays for
//! the numbers; the icons are vector.
//!
//! Icons are drawn white and tinted by their [`ImageNode`]'s colour, so a state's colour
//! (quiet, highlighted, an item's) is a tint, not a separate image. An icon is drawn once
//! per state and scale ([`IconImages`]).

use std::f32::consts::{PI, TAU};

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use kyper_sim::prelude::*;
use tiny_skia::{
    FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, StrokeDash, Transform,
};

use crate::button_labels::FaceShape;

/// How many steps a ring gauge (the evac's) moves in; each is an image of its own.
pub const RING_STEPS: u8 = 32;

/// What an [`IconNode`] shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Icon {
    Shield,
    Hull,
    Weapon(WeaponKind),
    Item(ItemKind),
    /// No item is ready: an empty slot.
    NoItem,
    Drill(DrillStage),
    Signal(SignalIcon),
    Banked,
    Evac(EvacIcon),
    /// A PlayStation face button, in a keycap.
    FaceButton(FaceShape),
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
    /// The lane was blocked: the arrow struck through.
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
    /// Size (logical px).
    pub fn size(self) -> Vec2 {
        match self {
            Icon::Shield | Icon::Hull | Icon::Banked => Vec2::splat(12.0),
            Icon::Weapon(_) | Icon::Item(_) | Icon::NoItem => Vec2::splat(14.0),
            Icon::Drill(_) => Vec2::splat(18.0),
            Icon::Signal(_) => Vec2::new(20.0, 12.0),
            Icon::Evac(_) => Vec2::splat(20.0),
            Icon::FaceButton(_) => Vec2::splat(9.0),
        }
    }

    fn draw(self, sketch: &mut Sketch) {
        match self {
            Icon::Shield => shield(sketch),
            Icon::Hull => hull(sketch),
            Icon::Weapon(kind) => weapon(sketch, kind),
            Icon::Item(kind) => item(sketch, kind),
            Icon::NoItem => {
                sketch.dash = Some(2.0);
                sketch.ink = 0.6;
                sketch.polygon(&[(2.5, 2.5), (11.5, 2.5), (11.5, 11.5), (2.5, 11.5)]);
            }
            Icon::Drill(stage) => drill(sketch, stage),
            Icon::Signal(signal) => eye(sketch, signal),
            Icon::Banked => banked(sketch),
            Icon::Evac(beacon) => evac(sketch, beacon),
            Icon::FaceButton(shape) => face_button(sketch, shape),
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

/// The images drawn so far, by icon and scale (in hundredths).
#[derive(Resource, Default)]
pub struct IconImages(Vec<(Icon, u32, Handle<Image>)>);

/// Gives each icon node the image of its icon at its view's scale, drawing it the first
/// time.
pub fn draw_icons(
    mut images: ResMut<Assets<Image>>,
    mut drawn: ResMut<IconImages>,
    mut icons: Query<(&IconNode, &ComputedNode, &mut ImageNode)>,
) {
    for (&IconNode(icon), computed, mut image_node) in &mut icons {
        let scale = 1.0 / computed.inverse_scale_factor.max(f32::EPSILON);
        let scale_key = (scale * 100.0).round() as u32;
        let handle =
            match drawn.0.iter().find(|(drawn_icon, drawn_scale, _)| {
                *drawn_icon == icon && *drawn_scale == scale_key
            }) {
                Some((.., handle)) => handle.clone(),
                None => {
                    let handle = images.add(rasterize(icon, scale_key as f32 / 100.0));
                    drawn.0.push((icon, scale_key, handle.clone()));
                    handle
                }
            };
        if image_node.image != handle {
            image_node.image = handle;
        }
    }
}

fn rasterize(icon: Icon, scale: f32) -> Image {
    let size = (icon.size() * scale).round().max(Vec2::ONE);
    let mut sketch = Sketch {
        pixmap: Pixmap::new(size.x as u32, size.y as u32).expect("an icon is never empty"),
        scale,
        ink: 1.0,
        width: 1.0,
        dash: None,
    };
    icon.draw(&mut sketch);
    // tiny-skia stores premultiplied alpha; the UI blends straight alpha.
    let data = sketch
        .pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        })
        .collect();
    Image::new(
        Extent3d {
            width: size.x as u32,
            height: size.y as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    )
}

/// A pen on an icon's pixmap, in logical px from its top left corner. Draws white at
/// `ink` opacity, `width` px wide, dashed when `dash` (dash and gap length) is set.
struct Sketch {
    pixmap: Pixmap,
    scale: f32,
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
            width: self.width,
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

    fn line(&mut self, from: Point, to: Point) {
        self.polyline(&[from, to]);
    }

    fn polyline(&mut self, points: &[Point]) {
        self.stroke_path(|path| trace(path, points, false));
    }

    fn polygon(&mut self, points: &[Point]) {
        self.stroke_path(|path| trace(path, points, true));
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

/// A turret from above, barrel up: its round base and what it fires through.
fn weapon(sketch: &mut Sketch, kind: WeaponKind) {
    let base = (7.0, 9.5);
    sketch.circle(base, 3.5);
    match kind {
        WeaponKind::Cannon => {
            sketch.polygon(&[(6.0, 0.5), (8.0, 0.5), (8.0, 6.0), (6.0, 6.0)]);
        }
        WeaponKind::ChargeCannon => {
            sketch.line((5.0, 0.5), (5.0, 6.5));
            sketch.line((9.0, 0.5), (9.0, 6.5));
            sketch.ink = 0.6;
            for y in [2.0, 4.0] {
                sketch.line((5.0, y), (9.0, y));
            }
        }
        WeaponKind::GrenadeLauncher => {
            sketch.polygon(&[(4.5, 1.5), (9.5, 1.5), (9.5, 6.0), (4.5, 6.0)]);
            sketch.ink = 0.6;
            sketch.line((4.5, 3.0), (9.5, 3.0));
        }
        WeaponKind::MiningLaser => {
            sketch.polygon(&[(6.0, 4.0), (8.0, 4.0), (8.0, 6.0), (6.0, 6.0)]);
            sketch.ink = 0.7;
            sketch.dash = Some(1.0);
            sketch.line((7.0, 0.0), (7.0, 4.0));
        }
    }
    sketch.ink = 0.5;
    sketch.dash = None;
    sketch.fill_circle(base, 1.0);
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
        ItemKind::Rocket => {
            sketch.polygon(&[(7.0, 0.5), (9.0, 3.5), (9.0, 10.0), (5.0, 10.0), (5.0, 3.5)]);
            sketch.polyline(&[(5.0, 7.5), (2.5, 11.0), (5.0, 11.0)]);
            sketch.polyline(&[(9.0, 7.5), (11.5, 11.0), (9.0, 11.0)]);
            sketch.ink = 0.6;
            sketch.dash = Some(1.0);
            sketch.line((7.0, 11.0), (7.0, 14.0));
        }
        ItemKind::Mine => {
            sketch.circle((7.0, 7.0), 3.5);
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
        ItemKind::MiningRig => {
            sketch.polyline(&[(2.0, 12.5), (7.0, 5.0), (12.0, 12.5)]);
            sketch.line((7.0, 5.0), (7.0, 12.5));
            sketch.polyline(&[(5.5, 1.0), (8.5, 2.5), (5.5, 4.0)]);
            sketch.ink = 0.6;
            sketch.line((1.0, 13.0), (13.0, 13.0));
        }
    }
}

/// The drill from the side: the ship's bow at the bottom, nose up, the rock along the top
/// (a hatched line, as a surface is drawn), and the clamp arms (hinged, with a claw) and
/// the bit between.
fn drill(sketch: &mut Sketch, stage: DrillStage) {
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
        DrillStage::Idle => {
            sketch.ink = 0.6;
            arms(sketch, (3.2, 17.5), (3.2, 12.0));
        }
        DrillStage::Approaching => {
            rock(sketch, false);
            chevrons(sketch, true);
            sketch.ink = 0.6;
            arms(sketch, (2.6, 17.0), (2.0, 11.5));
        }
        DrillStage::Clamping => {
            rock(sketch, true);
            arms(sketch, (1.5, 12.0), (3.0, 7.0));
        }
        DrillStage::Biting => {
            rock(sketch, true);
            arms(sketch, (1.5, 10.0), (4.5, ROCK_Y + 1.2));
            bit(sketch, 6.0);
        }
        DrillStage::Drilling => {
            rock(sketch, true);
            arms(sketch, (1.5, 10.0), (4.5, ROCK_Y + 1.2));
            bit(sketch, 1.0);
        }
        DrillStage::Releasing => {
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

fn face_button(sketch: &mut Sketch, shape: FaceShape) {
    match shape {
        FaceShape::Cross => {
            sketch.line((1.5, 1.5), (7.5, 7.5));
            sketch.line((7.5, 1.5), (1.5, 7.5));
        }
        FaceShape::Circle => sketch.circle((4.5, 4.5), 3.2),
        FaceShape::Square => sketch.polygon(&[(1.5, 1.5), (7.5, 1.5), (7.5, 7.5), (1.5, 7.5)]),
        FaceShape::Triangle => sketch.polygon(&[(4.5, 1.0), (8.0, 7.5), (1.0, 7.5)]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every icon in every state, in rows by subject.
    fn every_icon() -> Vec<Vec<Icon>> {
        vec![
            vec![Icon::Shield, Icon::Hull, Icon::Banked],
            WeaponKind::ALL.map(Icon::Weapon).to_vec(),
            ItemKind::ALL
                .map(Icon::Item)
                .into_iter()
                .chain([Icon::NoItem])
                .collect(),
            [
                DrillStage::Idle,
                DrillStage::Approaching,
                DrillStage::Clamping,
                DrillStage::Biting,
                DrillStage::Drilling,
                DrillStage::Releasing,
            ]
            .map(Icon::Drill)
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
            [
                FaceShape::Cross,
                FaceShape::Circle,
                FaceShape::Square,
                FaceShape::Triangle,
            ]
            .map(Icon::FaceButton)
            .to_vec(),
        ]
    }

    #[test]
    fn every_icon_draws_something() {
        for icon in every_icon().into_iter().flatten() {
            let image = rasterize(icon, 2.0);
            let data = image.data.expect("drawn on the CPU");
            assert!(
                data.chunks(4).any(|pixel| pixel[3] > 0),
                "{icon:?} is blank"
            );
        }
    }

    /// `KYPER_ICON_SHEET=<file.rgba>`: writes every icon at 4× to a raw RGBA file (its size
    /// is printed), to look at them all at once, e.g. with
    /// `magick -size <w>x<h> -depth 8 rgba:<file.rgba> sheet.png`.
    #[test]
    fn icon_sheet() {
        let Some(path) = std::env::var_os("KYPER_ICON_SHEET") else {
            return;
        };
        const SCALE: f32 = 4.0;
        const CELL: u32 = 24 * SCALE as u32;
        let rows = every_icon();
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0) as u32;
        let (width, height) = (columns * CELL, rows.len() as u32 * CELL);
        let mut sheet = vec![0u8; (width * height * 4) as usize];
        for (row, icons) in rows.iter().enumerate() {
            for (column, &icon) in icons.iter().enumerate() {
                let image = rasterize(icon, SCALE);
                let size = image.size();
                let data = image.data.expect("drawn on the CPU");
                for y in 0..size.y {
                    for x in 0..size.x {
                        let from = ((y * size.x + x) * 4) as usize;
                        let to = (((row as u32 * CELL + y) * width + column as u32 * CELL + x) * 4)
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
