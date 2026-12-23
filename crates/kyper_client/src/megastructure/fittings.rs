//! What a megastructure segment's slabs carry: armour plating, a trench of pipes down the
//! deck, machinery, stripped bays with the framework bare, bracing on the arches, stencils
//! and rulers.
//!
//! All of it is low relief on a face the sim knows: it stays inside the face's edges and
//! below [`FITTING_HEIGHT`], lower than the ribs, so the outline that blocks ships and the
//! shadow it throws stay the sim's.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use super::{Coat, FlatMesh, HAZARD_BAND};
use crate::lighting::Finish;

/// How far (m) a fitting may rise off its face.
const FITTING_HEIGHT: f32 = 0.4;
/// Paint lies this far (m) above what it is on, so they don't fight.
const PAINT_LIFT: f32 = 0.02;
/// Decks at least this wide (m) are fitted out in bays; narrower ones are the strips torn
/// off at a break.
const DECK_WIDTH: f32 = 10.0;
/// About how long (m) a bay is where no rib ends it, as far apart as the ribs.
const BAY_LENGTH: f32 = 9.0;
/// Half the width (m) of the trench down a deck's middle.
const TRENCH: f32 = 1.4;

const COPPER: Coat = Coat::new(Vec3::new(0.24, 0.085, 0.035), Finish::COPPER);
const STEEL: Coat = Coat::new(Vec3::new(0.27, 0.28, 0.30), Finish::STEEL);
const ORANGE: Coat = Coat::new(Vec3::new(0.34, 0.11, 0.025), Finish::PAINT);
const VOID: Coat = Coat::new(Vec3::new(0.012, 0.013, 0.016), Finish::BURNT);
const STENCIL: Coat = Coat::new(Vec3::new(0.42, 0.42, 0.40), Finish::PAINT);

/// A flat face things are fitted on: `x` and `y` along it (m, from its middle), heights
/// off it.
struct Face {
    centre: Vec3,
    x_axis: Vec3,
    y_axis: Vec3,
    normal: Vec3,
    half_size: Vec2,
}

impl Face {
    fn top(slab: &Slab) -> Self {
        let normal = slab.rotation * Vec3::Z;
        Self {
            centre: slab.center + normal * slab.half_size.z,
            x_axis: slab.rotation * Vec3::X,
            y_axis: slab.rotation * Vec3::Y,
            normal,
            half_size: slab.half_size.truncate(),
        }
    }

    /// A slab's broad side towards its own +y or -y (`side` 1 or -1), `y` up it.
    fn side(slab: &Slab, side: f32) -> Self {
        let normal = slab.rotation * (Vec3::Y * side);
        Self {
            centre: slab.center + normal * slab.half_size.y,
            x_axis: slab.rotation * (Vec3::X * -side),
            y_axis: slab.rotation * Vec3::Z,
            normal,
            half_size: Vec2::new(slab.half_size.x, slab.half_size.z),
        }
    }

    fn at(&self, point: Vec2, height: f32) -> Vec3 {
        self.centre + self.x_axis * point.x + self.y_axis * point.y + self.normal * height
    }
}

/// Fits things out on one face of a slab.
struct Fitter<'a> {
    mesh: &'a mut FlatMesh,
    face: Face,
    /// Of the slab, so two alike differ.
    seed: u32,
}

impl<'a> Fitter<'a> {
    fn new(mesh: &'a mut FlatMesh, face: Face, seed: u32) -> Self {
        Self { mesh, face, seed }
    }

    /// A fixed number in 0..1 for the `index`th choice on this face.
    fn pick(&self, index: u32) -> f32 {
        let mut hash = self
            .seed
            .wrapping_mul(0x9e37_79b9)
            .wrapping_add(index.wrapping_mul(0x85eb_ca6b));
        hash = (hash ^ (hash >> 15)).wrapping_mul(0x2c1b_3c6d);
        hash = (hash ^ (hash >> 13)).wrapping_mul(0x297a_2d39);
        ((hash ^ (hash >> 16)) & 0xffff) as f32 / 65536.0
    }

    /// Paint: a convex polygon of four points, counter-clockwise.
    fn paint(&mut self, points: [Vec2; 4], height: f32, coat: Coat) {
        let points = points.map(|point| self.face.at(point, height + PAINT_LIFT));
        self.mesh.quad(points, self.face.normal, coat);
    }

    fn paint_rect(&mut self, area: Rect, height: f32, coat: Coat) {
        self.paint(rect_corners(area), height, coat);
    }

    fn paint_line(&mut self, from: Vec2, to: Vec2, width: f32, height: f32, coat: Coat) {
        let across = (to - from).normalize_or_zero().perp() * width / 2.0;
        self.paint(
            [from - across, to - across, to + across, from + across],
            height,
            coat,
        );
    }

    /// A solid on the outline `base` (counter-clockwise), its top at `height` drawn in by
    /// `bevel`.
    fn solid(&mut self, base: &[Vec2], bevel: f32, height: f32, coat: Coat) {
        let height = height.min(FITTING_HEIGHT);
        let middle = base.iter().copied().sum::<Vec2>() / base.len() as f32;
        let count = base.len();
        // Each corner moves in along both its edges.
        let top: Vec<Vec2> = (0..count)
            .map(|index| {
                let (previous, here, next) = (
                    base[(index + count - 1) % count],
                    base[index],
                    base[(index + 1) % count],
                );
                let inward = |edge: Vec2| edge.normalize_or_zero().perp();
                let (one, other) = (inward(here - previous), inward(next - here));
                here + (one + other) * bevel / (1.0 + one.dot(other)).max(0.2)
            })
            .collect();
        for index in 0..count {
            let next = (index + 1) % count;
            let corners = [
                self.face.at(base[index], 0.0),
                self.face.at(base[next], 0.0),
                self.face.at(top[next], height),
                self.face.at(top[index], height),
            ];
            let normal = (corners[1] - corners[0])
                .cross(corners[2] - corners[0])
                .normalize_or_zero();
            self.mesh.quad(corners, normal, coat);
            // The top as a fan round its middle.
            let fan = [middle, top[index], top[next], top[next]];
            self.mesh.quad(
                fan.map(|point| self.face.at(point, height)),
                self.face.normal,
                coat,
            );
        }
    }

    fn block(&mut self, area: Rect, bevel: f32, height: f32, coat: Coat) {
        self.solid(&rect_corners(area), bevel, height, coat);
    }

    fn disc(&mut self, centre: Vec2, radius: f32, bevel: f32, height: f32, coat: Coat) {
        self.solid(&octagon(centre, radius), bevel, height, coat);
    }

    /// A beam from `from` to `to`.
    fn beam(&mut self, from: Vec2, to: Vec2, width: f32, height: f32, coat: Coat) {
        let across = (to - from).normalize_or_zero().perp() * width / 2.0;
        self.solid(
            &[from - across, to - across, to + across, from + across],
            width * 0.2,
            height,
            coat,
        );
    }

    /// A pipe along x, with a clamp every few metres.
    fn pipe(&mut self, from: f32, to: f32, y: f32, radius: f32, coat: Coat) {
        let half = Vec2::new((to - from) / 2.0, radius);
        let centre = Vec2::new((from + to) / 2.0, y);
        self.block(
            Rect::from_center_half_size(centre, half),
            radius * 0.6,
            radius * 1.5,
            coat,
        );
        let clamps = ((to - from) / 2.8).floor() as usize;
        for clamp in 0..clamps {
            let x = from + (clamp as f32 + 0.5) * (to - from) / clamps as f32;
            self.block(
                Rect::from_center_half_size(Vec2::new(x, y), Vec2::new(0.13, radius + 0.08)),
                0.04,
                radius * 1.5 + 0.05,
                VOID * 3.0,
            );
        }
    }

    /// A stencilled `number` (two digits), read along x, `size` high, from its lower left
    /// corner.
    fn number(&mut self, number: u32, corner: Vec2, size: f32, height: f32) {
        for (place, digit) in [number / 10 % 10, number % 10].into_iter().enumerate() {
            let origin = corner + Vec2::X * place as f32 * size * 0.75;
            for (index, (from, to)) in SEGMENTS.into_iter().enumerate() {
                if DIGITS[digit as usize] & (1 << index) != 0 {
                    // Gaps at the corners, as a stencil has.
                    let (from, to) = (origin + from * size, origin + to * size);
                    let gap = (to - from).normalize() * size * 0.08;
                    self.paint_line(from + gap, to - gap, size * 0.13, height, STENCIL);
                }
            }
        }
    }
}

/// The seven segments of a digit half as wide as high, and which of them each digit lights.
const SEGMENTS: [(Vec2, Vec2); 7] = [
    (Vec2::new(0.0, 1.0), Vec2::new(0.5, 1.0)),
    (Vec2::new(0.5, 0.5), Vec2::new(0.5, 1.0)),
    (Vec2::new(0.5, 0.0), Vec2::new(0.5, 0.5)),
    (Vec2::new(0.0, 0.0), Vec2::new(0.5, 0.0)),
    (Vec2::new(0.0, 0.0), Vec2::new(0.0, 0.5)),
    (Vec2::new(0.0, 0.5), Vec2::new(0.0, 1.0)),
    (Vec2::new(0.0, 0.5), Vec2::new(0.5, 0.5)),
];
const DIGITS: [u8; 10] = [
    0b011_1111, 0b000_0110, 0b101_1011, 0b100_1111, 0b110_0110, 0b110_1101, 0b111_1101, 0b000_0111,
    0b111_1111, 0b110_1111,
];

fn rect_corners(area: Rect) -> [Vec2; 4] {
    [
        area.min,
        Vec2::new(area.max.x, area.min.y),
        area.max,
        Vec2::new(area.min.x, area.max.y),
    ]
}

fn octagon(centre: Vec2, radius: f32) -> [Vec2; 8] {
    std::array::from_fn(|corner| {
        centre + Vec2::from_angle((corner as f32 + 0.5) * std::f32::consts::FRAC_PI_4) * radius
    })
}

/// Fits out `slab`, the `index`th of `segment`, in shades of its own `coat`.
pub(super) fn fit_out(
    mesh: &mut FlatMesh,
    segment: &MegastructureSegment,
    index: usize,
    coat: Coat,
) {
    let slab = &segment.slabs[index];
    let seed = index as u32 ^ (slab.half_size.x * 1000.0) as u32;
    match slab.kind {
        SlabKind::Girder if slab.half_size.y * 2.0 >= DECK_WIDTH => {
            let ribs = ribs_across(segment, slab);
            deck(&mut Fitter::new(mesh, Face::top(slab), seed), &ribs, coat);
        }
        SlabKind::Girder => torn_strip(&mut Fitter::new(mesh, Face::top(slab), seed), coat),
        SlabKind::Rib => rib(&mut Fitter::new(mesh, Face::top(slab), seed), coat),
        SlabKind::Shard => {
            for side in [-1.0, 1.0] {
                shard(&mut Fitter::new(mesh, Face::side(slab, side), seed), coat);
            }
        }
        SlabKind::ArchSpan => arch_span(&mut Fitter::new(mesh, Face::top(slab), seed), coat),
        // Under the girder, and deep in the haze.
        SlabKind::Truss | SlabKind::Keel | SlabKind::ArchLeg => {}
    }
}

/// The stretches of `deck` (along its x) its ribs take, in order.
fn ribs_across(segment: &MegastructureSegment, deck: &Slab) -> Vec<(f32, f32)> {
    let mut ribs: Vec<(f32, f32)> = segment
        .slabs
        .iter()
        .filter(|slab| slab.kind == SlabKind::Rib)
        .filter_map(|rib| {
            let at = deck.rotation.inverse() * (rib.center - deck.center);
            (at.x.abs() < deck.half_size.x)
                .then_some((at.x - rib.half_size.x, at.x + rib.half_size.x))
        })
        .collect();
    ribs.sort_by(|a, b| a.0.total_cmp(&b.0));
    ribs
}

/// What one side of a deck's bay holds.
#[derive(Clone, Copy)]
enum BayFitting {
    Armour,
    Radiator,
    Hatch,
    Tanks,
    /// The skin is gone, the framework bare.
    Stripped,
}

fn deck(fitter: &mut Fitter, ribs: &[(f32, f32)], coat: Coat) {
    let half = fitter.face.half_size;
    let edge = HAZARD_BAND + 0.45;
    // Between the ribs, and where one was torn off, its scar.
    let mut bays = Vec::new();
    let mut from = -half.x + edge;
    for &(rib_from, rib_to) in ribs.iter().chain([&(half.x - edge, half.x)]) {
        let stretch = rib_from - from;
        let count = (stretch / BAY_LENGTH).round().max(1.0) as usize;
        for bay in 0..count {
            let start = from + stretch * bay as f32 / count as f32;
            if bay > 0 {
                let scar = Vec2::new(0.6, half.y - edge);
                let centre = Vec2::new(start, 0.0);
                fitter.paint_rect(Rect::from_center_half_size(centre, scar), 0.0, VOID * 1.5);
                let stubs = (scar.y / 0.8) as i32;
                for stub in -stubs..=stubs {
                    let at = Vec2::new(start, stub as f32 * 0.8);
                    let stub = Rect::from_center_half_size(at, Vec2::new(0.35, 0.14));
                    fitter.block(stub, 0.05, 0.22, COPPER * 0.6);
                }
            }
            bays.push((start, start + stretch / count as f32));
        }
        from = rib_to;
    }
    for (index, &(from, to)) in bays.iter().enumerate() {
        let (from, to) = (from + 0.7, to - 0.7);
        if to - from < 1.5 {
            continue;
        }
        trench(fitter, from, to, coat);
        for (side_index, side) in [-1.0f32, 1.0].into_iter().enumerate() {
            let (near, far) = (TRENCH + 0.3, half.y - edge);
            let area = Rect::from_corners(Vec2::new(from, side * near), Vec2::new(to, side * far));
            let choice = (index * 2 + side_index) as u32 * 16;
            let fitting = match fitter.pick(choice) {
                pick if pick < 0.4 => BayFitting::Armour,
                pick if pick < 0.55 => BayFitting::Radiator,
                pick if pick < 0.7 => BayFitting::Hatch,
                pick if pick < 0.82 => BayFitting::Tanks,
                _ => BayFitting::Stripped,
            };
            bay(fitter, fitting, area, choice, coat);
        }
    }
    rulers(fitter);
}

/// The trench down the deck's middle: a pipe either side of a cable tray.
fn trench(fitter: &mut Fitter, from: f32, to: f32, coat: Coat) {
    let trench = Rect::new(from, -TRENCH, to, TRENCH);
    fitter.paint_rect(trench, 0.0, VOID);
    for side in [-1.0, 1.0] {
        let lip = Rect::from_center_half_size(
            Vec2::new((from + to) / 2.0, side * TRENCH),
            Vec2::new((to - from) / 2.0, 0.1),
        );
        fitter.block(lip, 0.04, 0.2, coat * 1.3);
    }
    fitter.pipe(from, to, -0.8, 0.22, COPPER);
    fitter.pipe(from, to, 0.8, 0.22, STEEL);
    let tray = Rect::new(from, -0.32, to, 0.32);
    fitter.block(tray, 0.05, 0.12, coat * 0.6);
    let rungs = ((to - from) / 0.6) as usize;
    for rung in 1..rungs {
        let x = from + rung as f32 * 0.6;
        fitter.paint_rect(Rect::new(x, -0.27, x + 0.12, 0.27), 0.12, coat * 1.4);
    }
}

fn bay(fitter: &mut Fitter, fitting: BayFitting, area: Rect, choice: u32, coat: Coat) {
    let size = area.size();
    let inner = area.inflate(-0.35);
    match fitting {
        BayFitting::Armour => {
            fitter.paint_rect(area, 0.0, coat * 0.3);
            // Plates in a grid with gaps, one now and then gone or marked.
            let columns = (size.x / 2.6).round().max(1.0) as u32;
            let rows = (size.y / 2.4).round().max(1.0) as u32;
            let cell = size / Vec2::new(columns as f32, rows as f32);
            for plate in 0..columns * rows {
                let corner =
                    area.min + cell * Vec2::new((plate % columns) as f32, (plate / columns) as f32);
                let plate_area = Rect::from_corners(corner, corner + cell).inflate(-0.07);
                let pick = fitter.pick(choice + 1 + plate);
                if pick < 0.1 {
                    stringers(fitter, plate_area, coat);
                    continue;
                }
                let shade = 1.0 + 0.45 * pick;
                fitter.block(plate_area, 0.1, 0.14, coat * shade);
                if pick > 0.92 {
                    let mark = plate_area.inflate(-0.35);
                    let stripe = Rect::new(mark.min.x, mark.min.y, mark.max.x, mark.min.y + 0.3);
                    fitter.paint_rect(stripe, 0.14, ORANGE);
                }
                for corner in rect_corners(plate_area.inflate(-0.25)) {
                    let bolt = Rect::from_center_half_size(corner, Vec2::splat(0.05));
                    fitter.paint_rect(bolt, 0.14, VOID);
                }
            }
        }
        BayFitting::Radiator => {
            fitter.block(area, 0.12, 0.12, coat * 0.55);
            let fins = (inner.width() / 0.42) as usize;
            for fin in 0..fins {
                let x = inner.min.x + (fin as f32 + 0.5) * inner.width() / fins as f32;
                let blade = Rect::new(x - 0.09, inner.min.y, x + 0.09, inner.max.y);
                fitter.block(blade, 0.03, 0.32, STEEL * 0.9);
            }
            // Headers the coolant runs through, at either end of the fins.
            for y in [inner.min.y, inner.max.y] {
                let header = Rect::new(inner.min.x, y - 0.16, inner.max.x, y + 0.16);
                fitter.block(header, 0.08, 0.38, COPPER);
            }
        }
        BayFitting::Hatch => {
            fitter.block(area, 0.12, 0.1, coat * 0.9);
            let centre = area.center();
            let radius = inner.half_size().min_element();
            for (reach, height, shade) in [(1.0, 0.24, 1.35), (0.82, 0.26, 0.35), (0.7, 0.34, 1.1)]
            {
                fitter.disc(centre, radius * reach, 0.08, height, coat * shade);
            }
            for angle in [0.0, std::f32::consts::FRAC_PI_2] {
                let arm = Vec2::from_angle(angle + 0.785) * radius * 0.6;
                fitter.paint_line(centre - arm, centre + arm, 0.14, 0.34, VOID * 2.0);
            }
            fitter.disc(centre, radius * 0.18, 0.05, 0.39, ORANGE);
            fitter.number(
                (fitter.pick(choice + 1) * 100.0) as u32,
                area.min + Vec2::splat(0.3),
                0.6,
                0.1,
            );
        }
        BayFitting::Tanks => {
            fitter.paint_rect(area, 0.0, coat * 0.3);
            let tanks = (size.y / 1.9).round().max(1.0) as usize;
            for tank in 0..tanks {
                let y = area.min.y + (tank as f32 + 0.5) * size.y / tanks as f32;
                let radius = size.y / tanks as f32 / 2.0 - 0.12;
                let body = Rect::new(inner.min.x, y - radius, inner.max.x, y + radius);
                fitter.block(body, 0.4, 0.34, STEEL * 0.8);
                for share in [0.2, 0.5, 0.8] {
                    let x = inner.min.x + inner.width() * share;
                    let band = Rect::new(x - 0.12, y - radius - 0.04, x + 0.12, y + radius + 0.04);
                    fitter.block(
                        band,
                        0.4,
                        0.38,
                        if share == 0.5 { ORANGE } else { coat * 0.4 },
                    );
                }
            }
        }
        BayFitting::Stripped => {
            fitter.paint_rect(area, 0.0, VOID);
            // The frames under the skin, cross-braced, and a scrap of plating left on.
            let frames = (size.x / 2.4).round().max(1.0) as usize;
            let step = size.x / frames as f32;
            for frame in 0..=frames {
                let x = area.min.x + frame as f32 * step;
                let x = x.clamp(area.min.x + 0.12, area.max.x - 0.12);
                fitter.beam(
                    Vec2::new(x, area.min.y),
                    Vec2::new(x, area.max.y),
                    0.24,
                    0.16,
                    coat,
                );
            }
            for frame in 0..frames {
                let x = area.min.x + frame as f32 * step + 0.12;
                let (low, high) = (area.min.y + 0.1, area.max.y - 0.1);
                let (left, right) = (x + 0.08, x + step - 0.32);
                let (start, end) = if frame % 2 == 0 {
                    (low, high)
                } else {
                    (high, low)
                };
                fitter.beam(
                    Vec2::new(left, start),
                    Vec2::new(right, end),
                    0.16,
                    0.12,
                    COPPER * 0.7,
                );
            }
            let share = 0.3 + 0.35 * fitter.pick(choice + 2);
            let left = Rect::new(
                area.min.x,
                area.min.y,
                area.min.x + size.x * share,
                area.min.y + size.y * 0.4,
            );
            let tear = left.width() * 0.3;
            let scrap = [
                left.min,
                Vec2::new(left.max.x, left.min.y),
                Vec2::new(left.max.x - tear, left.max.y),
                Vec2::new(left.min.x, left.max.y),
            ];
            fitter.solid(&scrap, 0.06, 0.24, coat * 1.15);
        }
    }
}

/// The dark under a missing plate, with the stringers it was fixed to.
fn stringers(fitter: &mut Fitter, area: Rect, coat: Coat) {
    fitter.paint_rect(area, 0.0, VOID);
    let count = (area.height() / 0.6).max(1.0) as usize;
    for index in 0..count {
        let y = area.min.y + (index as f32 + 0.5) * area.height() / count as f32;
        let (from, to) = (Vec2::new(area.min.x, y), Vec2::new(area.max.x, y));
        fitter.beam(from, to, 0.12, 0.08, coat * 0.7);
    }
}

/// A graduated scale just inside the hazard stripes, a tick every metre, a longer one every
/// five.
fn rulers(fitter: &mut Fitter) {
    let half = fitter.face.half_size;
    let metres = (half.x - 1.2) as i32;
    for side in [-1.0f32, 1.0] {
        let base = side * (half.y - HAZARD_BAND - 0.06);
        for metre in -metres..=metres {
            let length = if metre % 5 == 0 { 0.36 } else { 0.18 };
            let (x, tip) = (metre as f32, base - side * length);
            fitter.paint_line(Vec2::new(x, base), Vec2::new(x, tip), 0.07, 0.0, STENCIL);
        }
    }
}

/// A strip torn off at a break: skin gone, its stringers bare and scorched.
fn torn_strip(fitter: &mut Fitter, coat: Coat) {
    let area = Rect::from_center_half_size(Vec2::ZERO, fitter.face.half_size)
        .inflate(-(HAZARD_BAND + 0.1));
    if area.is_empty() {
        return;
    }
    fitter.paint_rect(area, 0.0, VOID * 1.5);
    let rusty = Coat {
        color: coat.color + COPPER.color * 0.35,
        ..coat
    };
    stringers(fitter, area, rusty);
}

/// Lightening holes along a rib, a cap at each end.
fn rib(fitter: &mut Fitter, coat: Coat) {
    let half = fitter.face.half_size;
    let holes = ((half.y - 1.2) * 2.0 / 1.5) as usize;
    for hole in 0..holes {
        let y = (hole as f32 + 0.5 - holes as f32 / 2.0) * 1.5;
        let slot = Rect::from_center_half_size(Vec2::new(0.0, y), Vec2::new(half.x * 0.5, 0.5));
        fitter.paint_rect(slot, 0.0, VOID);
    }
    for side in [-1.0, 1.0] {
        let centre = Vec2::new(0.0, side * (half.y - 0.55));
        let cap = Rect::from_center_half_size(centre, Vec2::new(half.x - 0.05, 0.45));
        fitter.block(cap, 0.1, 0.14, coat * 1.5);
    }
}

/// The stiffeners of a plate torn loose, and its bare edge.
fn shard(fitter: &mut Fitter, coat: Coat) {
    let area =
        Rect::from_center_half_size(Vec2::ZERO, fitter.face.half_size * Vec2::new(0.94, 0.92));
    let count = (area.width() / 0.9).max(1.0) as usize;
    for index in 0..=count {
        let x = area.min.x + 0.06 + index as f32 * (area.width() - 0.12) / count as f32;
        let (from, to) = (Vec2::new(x, area.min.y), Vec2::new(x, area.max.y));
        fitter.beam(from, to, 0.12, 0.1, coat * 1.4);
    }
}

/// An arch's span as a bridge: solid edges, cross-braced bays between them, a conduit
/// along the middle, and the bearings where its legs stand.
fn arch_span(fitter: &mut Fitter, coat: Coat) {
    let half = fitter.face.half_size;
    let bearing = 3.0;
    let web = Rect::new(
        -half.x + bearing,
        -half.y + 0.7,
        half.x - bearing,
        half.y - 0.7,
    );
    fitter.paint_rect(web, 0.0, VOID);
    let bays = (web.width() / 3.6).round().max(1.0) as usize;
    let step = web.width() / bays as f32;
    for bay in 0..=bays {
        let x = (web.min.x + bay as f32 * step).clamp(web.min.x + 0.18, web.max.x - 0.18);
        let (low, high) = (Vec2::new(x, web.min.y), Vec2::new(x, web.max.y));
        fitter.beam(low, high, 0.36, 0.2, coat * 1.2);
    }
    for bay in 0..bays {
        let left = web.min.x + bay as f32 * step + 0.3;
        let right = left + step - 0.6;
        let (low, high) = (web.min.y + 0.1, web.max.y - 0.1);
        fitter.beam(
            Vec2::new(left, low),
            Vec2::new(right, high),
            0.26,
            0.14,
            coat,
        );
        fitter.beam(
            Vec2::new(left, high),
            Vec2::new(right, low),
            0.26,
            0.15,
            coat * 0.9,
        );
        let middle = Vec2::new((left + right) / 2.0, 0.0);
        fitter.disc(middle, 0.5, 0.06, 0.2, coat * 1.4);
    }
    fitter.pipe(web.min.x, web.max.x, web.max.y + 0.32, 0.16, COPPER);
    let metres = web.max.x as i32;
    for metre in -metres..=metres {
        let length = if metre % 5 == 0 { 0.4 } else { 0.2 };
        let (x, base) = (metre as f32, -half.y + 0.1);
        let tick = (Vec2::new(x, base), Vec2::new(x, base + length));
        fitter.paint_line(tick.0, tick.1, 0.07, 0.0, STENCIL);
    }
    for side in [-1.0, 1.0] {
        let centre = Vec2::new(side * (half.x - bearing / 2.0), 0.0);
        let pad = Rect::from_center_half_size(centre, Vec2::new(bearing / 2.0 - 0.6, half.y - 1.1));
        fitter.block(pad, 0.12, 0.2, coat * 1.35);
        // Diagonal warning stripes on the bearing.
        let stripes = pad.inflate(-0.3);
        let count = 5;
        for stripe in 0..count {
            let height = stripes.height() / count as f32;
            let y = stripes.min.y + stripe as f32 * height;
            let slant = height * 0.5;
            let points = [
                Vec2::new(stripes.min.x, y),
                Vec2::new(stripes.max.x, y + slant),
                Vec2::new(stripes.max.x, y + slant + height * 0.5),
                Vec2::new(stripes.min.x, y + height * 0.5),
            ];
            fitter.paint(points, 0.2, ORANGE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fittings keep the sim's outline: inside their slab's faces, never higher than
    /// `FITTING_HEIGHT` above one, whatever the slab's size and tilt.
    #[test]
    fn fittings_stay_on_their_slabs() {
        let tilt = Quat::from_rotation_y(0.05) * Quat::from_rotation_x(0.012);
        let slab = |half_size: Vec3, x: f32, kind| Slab {
            center: tilt * Vec3::new(x, 0.0, 0.0),
            half_size,
            rotation: tilt,
            kind,
        };
        for size in 0..12 {
            let grow = size as f32 / 11.0;
            let width = 7.5 + 2.5 * grow;
            let segment = MegastructureSegment {
                slabs: vec![
                    slab(
                        Vec3::new(4.0 + 20.0 * grow, width, 4.5),
                        0.0,
                        SlabKind::Girder,
                    ),
                    slab(Vec3::new(0.6, width - 0.1, 1.0), 2.0 * grow, SlabKind::Rib),
                    slab(
                        Vec3::new(0.3 + 2.0 * grow, width / 3.0, 4.5),
                        0.0,
                        SlabKind::Girder,
                    ),
                    slab(
                        Vec3::new(1.2 + 3.0 * grow, 0.2, 1.0 + 4.0 * grow),
                        0.0,
                        SlabKind::Shard,
                    ),
                    slab(
                        Vec3::new(14.0 + 14.0 * grow, 2.75, 1.1),
                        0.0,
                        SlabKind::ArchSpan,
                    ),
                ],
            };
            for (index, slab) in segment.slabs.iter().enumerate() {
                let mut mesh = FlatMesh::default();
                let coat = Coat::new(Vec3::splat(0.2), Finish::HULL);
                fit_out(&mut mesh, &segment, index, coat);
                let room = slab.half_size
                    + match slab.kind {
                        SlabKind::Shard => Vec3::Y * FITTING_HEIGHT,
                        _ => Vec3::Z * FITTING_HEIGHT,
                    }
                    + Vec3::splat(1e-3);
                for &position in &mesh.positions {
                    let local = slab.rotation.inverse() * (Vec3::from(position) - slab.center);
                    assert!(
                        local.abs().cmple(room).all(),
                        "{:?} of {}: a fitting at {local}",
                        slab.kind,
                        slab.half_size
                    );
                }
            }
        }
    }
}
