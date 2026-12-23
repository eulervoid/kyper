//! What a megastructure segment carries besides plain plating: a few points of interest on
//! its decks, far apart so the eye finds them, the bare framework of the strips torn off
//! at its ends, and the bracing of an arch's span.
//!
//! All of it is low relief on a face the sim knows: it stays inside the face's edges and
//! below [`FITTING_HEIGHT`], lower than the ribs, so the outline that blocks ships and the
//! shadow it throws stay the sim's. None of it does anything, so none of it may look like
//! loot, a salvage hatch (small, with an orange frame and a wheel) or an extraction zone.

use bevy::prelude::*;
use kyper_sim::prelude::*;
use rand::{RngExt, SeedableRng, seq::IndexedRandom, seq::SliceRandom};
use rand_chacha::ChaCha8Rng;

use super::{Coat, FlatMesh, HAZARD_BAND};
use crate::lighting::Finish;

/// How far (m) a fitting may rise off its face.
const FITTING_HEIGHT: f32 = 0.4;
/// Paint lies this far (m) above what it is on, so they don't fight.
const PAINT_LIFT: f32 = 0.02;
/// Girders at least this wide (m) are decks; narrower ones are the strips torn off at a
/// break.
const DECK_WIDTH: f32 = 10.0;
/// How far (m) points of interest keep from a deck's edges, inside the hazard stripes, and
/// from what stands on it or hangs over it.
const DECK_MARGIN: f32 = HAZARD_BAND + 0.45;
const OBSTACLE_MARGIN: f32 = 0.3;
/// The square (m) a point of interest takes: between two ribs, or where that has no room
/// (beside an arch's span) the smaller one.
const SITE_SIZES: [f32; 2] = [6.6, 3.3];
/// At most this many points of interest per segment, at least this far apart (m).
const MAX_POINTS_OF_INTEREST: usize = 3;
const SITE_SPACING: f32 = 12.0;

const COPPER: Coat = Coat::new(Vec3::new(0.24, 0.085, 0.035), Finish::COPPER);
const STEEL: Coat = Coat::new(Vec3::new(0.27, 0.28, 0.30), Finish::STEEL);
const VOID: Coat = Coat::new(Vec3::new(0.012, 0.013, 0.016), Finish::BURNT);
/// Old paint, faded into the plating.
const FADED_WHITE: Coat = Coat::new(Vec3::new(0.34, 0.34, 0.32), Finish::PAINT);
const FADED_ORANGE: Coat = Coat::new(Vec3::new(0.30, 0.11, 0.035), Finish::PAINT);
/// Light from inside, at its brightest: well below the lamps' and the pickups'.
const WINDOW_LIGHT: Vec3 = Vec3::new(0.62, 0.33, 0.11);
const EMBER_LIGHT: Vec3 = Vec3::new(0.60, 0.16, 0.022);

/// The parts of a segment that glow, unlit (their coats' colours are light).
#[derive(Default)]
pub(super) struct SegmentGlows {
    pub windows: FlatMesh,
    pub embers: FlatMesh,
}

/// A flat face things are fitted on: `x` and `y` along it (m, from its middle), heights
/// off it.
#[derive(Clone, Copy)]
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

    fn at(&self, point: Vec2, height: f32) -> Vec3 {
        self.centre + self.x_axis * point.x + self.y_axis * point.y + self.normal * height
    }
}

/// Fits things out on one face of a slab.
struct Fitter<'a> {
    mesh: &'a mut FlatMesh,
    face: Face,
}

impl Fitter<'_> {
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

    /// Paint between two outlines with as many points each.
    fn paint_between(&mut self, inner: &[Vec2], outer: &[Vec2], height: f32, coat: Coat) {
        for index in 0..inner.len() {
            let next = (index + 1) % inner.len();
            let band = [inner[index], outer[index], outer[next], inner[next]];
            self.paint(band, height, coat);
        }
    }

    /// Paint over `outline` (seen whole from `middle`), blending from `middle_coat` there to
    /// `rim_coat`.
    fn paint_blend(
        &mut self,
        middle: Vec2,
        outline: &[Vec2],
        height: f32,
        middle_coat: Coat,
        rim_coat: Coat,
    ) {
        let at = |point: Vec2| self.face.at(point, height + PAINT_LIFT);
        for index in 0..outline.len() {
            let next = (index + 1) % outline.len();
            self.mesh.triangle(
                [
                    (at(middle), middle_coat),
                    (at(outline[index]), rim_coat),
                    (at(outline[next]), rim_coat),
                ],
                self.face.normal,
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
                    self.paint_line(from + gap, to - gap, size * 0.13, height, FADED_WHITE);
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

fn circle<const CORNERS: usize>(centre: Vec2, radius: f32) -> [Vec2; CORNERS] {
    std::array::from_fn(|corner| {
        let turn = (corner as f32 + 0.5) / CORNERS as f32;
        centre + Vec2::from_angle(turn * std::f32::consts::TAU) * radius
    })
}

/// Fits out `slab` in shades of its own `coat`: only what was torn open, and the arches.
pub(super) fn fit_out(mesh: &mut FlatMesh, slab: &Slab, coat: Coat) {
    let mut fitter = Fitter {
        mesh,
        face: Face::top(slab),
    };
    match slab.kind {
        SlabKind::Girder if !is_deck(slab) => torn_strip(&mut fitter, coat),
        SlabKind::ArchSpan => arch_span(&mut fitter, coat),
        SlabKind::Girder
        | SlabKind::Rib
        | SlabKind::Shard
        | SlabKind::Truss
        | SlabKind::Keel
        | SlabKind::ArchLeg => {}
    }
}

fn is_deck(slab: &Slab) -> bool {
    slab.kind == SlabKind::Girder && slab.half_size.y * 2.0 >= DECK_WIDTH
}

/// Something worth a look on a deck.
#[derive(Clone, Copy)]
enum PointOfInterest {
    /// A hole torn into the deck, the framework bare over a glow from inside.
    Breach,
    /// A low deckhouse with a few lit windows.
    Deckhouse,
    /// A large round hatch, shut, with its number.
    Hatch,
    Radiator,
    Tanks,
    /// A large painted number.
    Numeral,
    /// A large faded emblem.
    Emblem,
}

/// A free square on a deck.
#[derive(Clone, Copy)]
struct Site {
    face: Face,
    area: Rect,
    coat: Coat,
}

impl Site {
    fn centre(&self) -> Vec3 {
        self.face.at(self.area.center(), 0.0)
    }
}

/// Puts one to three points of interest on the decks of `segment` (`coat` says a slab's
/// coat), where there is room: one that glows and others that don't, no two alike. They
/// follow from the segment alone, so every client sees the same.
pub(super) fn points_of_interest(
    mesh: &mut FlatMesh,
    segment: &MegastructureSegment,
    coat: impl Fn(usize) -> Coat,
) -> SegmentGlows {
    let mut glows = SegmentGlows::default();
    let seed = segment.slabs.iter().fold(0u64, |seed, slab| {
        seed.rotate_left(5) ^ u64::from(slab.half_size.x.to_bits())
    });
    let mut rng = ChaCha8Rng::seed_from_u64(seed);
    let mut sites = SITE_SIZES
        .into_iter()
        .map(|size| free_sites(segment, size, &coat))
        .find(|sites| !sites.is_empty())
        .unwrap_or_default();

    let mut glowing = [PointOfInterest::Breach, PointOfInterest::Deckhouse];
    let mut plain = [
        PointOfInterest::Hatch,
        PointOfInterest::Radiator,
        PointOfInterest::Tanks,
        PointOfInterest::Numeral,
        PointOfInterest::Emblem,
    ];
    glowing.shuffle(&mut rng);
    plain.shuffle(&mut rng);
    let count = rng.random_range(2..=MAX_POINTS_OF_INTEREST);
    for point_of_interest in glowing.into_iter().take(1).chain(plain).take(count) {
        let Some(&site) = sites.choose(&mut rng) else {
            break;
        };
        sites.retain(|other| other.centre().distance(site.centre()) >= SITE_SPACING);
        let mut fitter = Fitter {
            mesh: &mut *mesh,
            face: site.face,
        };
        let Site { face, area, coat } = site;
        match point_of_interest {
            PointOfInterest::Breach => {
                let embers = Fitter {
                    mesh: &mut glows.embers,
                    face,
                };
                breach(&mut fitter, embers, area, coat, &mut rng);
            }
            PointOfInterest::Deckhouse => {
                let windows = Fitter {
                    mesh: &mut glows.windows,
                    face,
                };
                deckhouse(&mut fitter, windows, area, coat, &mut rng);
            }
            PointOfInterest::Hatch => hatch(&mut fitter, area, coat, rng.random_range(1..100)),
            PointOfInterest::Radiator => radiator(&mut fitter, area, coat),
            PointOfInterest::Tanks => tanks(&mut fitter, area, coat),
            PointOfInterest::Numeral => {
                let size = area.width() * 0.72;
                let corner = area.center() - Vec2::new(0.625, 0.5) * size;
                fitter.number(rng.random_range(1..100), corner, size, 0.0);
            }
            PointOfInterest::Emblem => emblem(&mut fitter, area),
        }
    }
    glows
}

/// The squares of `size` on the decks of `segment` with nothing standing on them or hanging
/// over them (ribs, plates bent up, an arch's span): along both sides of a deck and its
/// middle.
fn free_sites(
    segment: &MegastructureSegment,
    size: f32,
    coat: &impl Fn(usize) -> Coat,
) -> Vec<Site> {
    let mut sites = Vec::new();
    for (index, deck) in segment.slabs.iter().enumerate() {
        if !is_deck(deck) {
            continue;
        }
        let face = Face::top(deck);
        let obstacles: Vec<Rect> = segment
            .slabs
            .iter()
            .filter_map(|slab| {
                let corners = slab
                    .corners()
                    .map(|corner| deck.rotation.inverse() * (corner - face.centre));
                let above_deck = corners.iter().any(|corner| corner.z > PAINT_LIFT);
                above_deck.then(|| {
                    corners
                        .iter()
                        .map(|corner| Rect::from_center_size(corner.truncate(), Vec2::ZERO))
                        .fold(Rect::EMPTY, |bounds, corner| bounds.union(corner))
                        .inflate(OBSTACLE_MARGIN)
                })
            })
            .collect();
        let reach = face.half_size - Vec2::splat(DECK_MARGIN + size / 2.0);
        if reach.min_element() < 0.0 {
            continue;
        }
        for step in 0..=(reach.x * 2.0) as usize {
            for side in [-1.0, 0.0, 1.0] {
                let centre = Vec2::new(step as f32 - reach.x, side * reach.y);
                let area = Rect::from_center_size(centre, Vec2::splat(size));
                if obstacles
                    .iter()
                    .all(|obstacle| obstacle.intersect(area).is_empty())
                {
                    sites.push(Site {
                        face,
                        area,
                        coat: coat(index),
                    });
                }
            }
        }
    }
    sites
}

/// A jagged hole with a scorched rim, a glow in its depth and the framework across it.
fn breach(fitter: &mut Fitter, mut embers: Fitter, area: Rect, coat: Coat, rng: &mut ChaCha8Rng) {
    const CORNERS: usize = 17;
    let (centre, radius) = (area.center(), area.half_size().min_element());
    // Longer one way, and every other corner a tear reaching further into the skin.
    let stretch = Vec2::from_angle(rng.random_range(0.0..std::f32::consts::PI));
    let outline: [Vec2; CORNERS] = std::array::from_fn(|corner| {
        let direction = Vec2::from_angle(corner as f32 / CORNERS as f32 * std::f32::consts::TAU);
        let tear = if corner % 2 == 0 { 0.7 } else { 0.5 };
        let reach = tear + 0.15 * direction.dot(stretch).abs() + rng.random_range(-0.05..0.05);
        centre + direction * radius * reach
    });
    let grown = |share: f32| outline.map(|point| centre + (point - centre) * share);
    fitter.paint_between(&outline, &grown(1.1), 0.0, coat * 0.45);
    // The glow lies deep: bright only round its source, the rest of the hole dark.
    let source = centre + stretch * radius * 0.2;
    fitter.paint_blend(source, &outline, 0.0, VOID, VOID);
    let halo: [Vec2; CORNERS] =
        std::array::from_fn(|corner| source + (outline[corner] - source) * 0.85);
    let ember = |share: f32| Coat::new(EMBER_LIGHT * share, Finish::BURNT);
    embers.paint_blend(source, &halo, 0.03, ember(1.0), ember(0.0));
    // A frame one way, beams of the framework across it, wherever the hole bares them.
    for offset in [-0.36, 0.08, 0.4] {
        let y = centre.y + offset * radius;
        for (from, to) in stretches_inside(&outline, y) {
            fitter.beam(Vec2::new(from, y), Vec2::new(to, y), 0.3, 0.12, coat * 0.7);
        }
    }
    let turned = outline.map(|point| point.yx());
    let x = centre.x - 0.12 * radius;
    for (from, to) in stretches_inside(&turned, x) {
        fitter.beam(Vec2::new(x, from), Vec2::new(x, to), 0.55, 0.18, coat);
    }
}

/// The stretches along x that lie inside `outline` at `y`.
fn stretches_inside(outline: &[Vec2], y: f32) -> Vec<(f32, f32)> {
    let mut crossings: Vec<f32> = (0..outline.len())
        .filter_map(|index| {
            let (from, to) = (outline[index], outline[(index + 1) % outline.len()]);
            ((from.y < y) != (to.y < y))
                .then(|| from.x + (to.x - from.x) * (y - from.y) / (to.y - from.y))
        })
        .collect();
    crossings.sort_by(f32::total_cmp);
    crossings
        .chunks_exact(2)
        .map(|pair| (pair[0], pair[1]))
        .collect()
}

/// A low house in two steps, a strip of narrow windows along either side of the lower one's
/// roof, some of them lit.
fn deckhouse(
    fitter: &mut Fitter,
    mut windows: Fitter,
    area: Rect,
    coat: Coat,
    rng: &mut ChaCha8Rng,
) {
    let (roof, top) = (0.24, 0.39);
    let size = area.size() * Vec2::new(0.95, 0.62);
    let house = Rect::from_center_size(area.center(), size);
    fitter.block(house, 0.15, roof, coat);
    let upper = Rect::from_center_size(area.center(), size * Vec2::new(0.8, 0.42));
    fitter.block(upper, 0.12, top, coat * 1.12);
    let columns = (size.x / 0.75) as usize;
    let pitch = size.x * 0.86 / columns as f32;
    for side in [-1.0, 1.0] {
        for column in 0..columns {
            let x = (column as f32 + 0.5 - columns as f32 / 2.0) * pitch;
            let centre = area.center() + Vec2::new(x, side * size.y * 0.33);
            let window = Rect::from_center_size(centre, Vec2::new(pitch * 0.8, 0.26));
            if rng.random_bool(0.4) {
                let light = Coat::new(WINDOW_LIGHT, Finish::PAINT) * rng.random_range(0.5..1.0);
                windows.paint_rect(window, roof, light);
            } else {
                fitter.paint_rect(window, roof, VOID);
            }
        }
    }
}

/// A round hatch of two leaves on a square frame, its number in the corner.
fn hatch(fitter: &mut Fitter, area: Rect, coat: Coat, number: u32) {
    let (centre, radius) = (area.center(), area.half_size().min_element());
    fitter.block(area, 0.12, 0.1, coat * 0.9);
    let discs = [(0.92, 0.26, 1.35), (0.78, 0.27, 0.35), (0.74, 0.34, 1.05)];
    for (reach, height, shade) in discs {
        let outline: [Vec2; 20] = circle(centre, radius * reach);
        fitter.solid(&outline, 0.08, height, coat * shade);
    }
    let gap = Vec2::X * radius * 0.7;
    fitter.paint_line(centre - gap, centre + gap, 0.14, 0.34, VOID);
    let corner = area.min + Vec2::splat(radius * 0.08);
    fitter.number(number, corner, radius * 0.24, 0.1);
}

/// Broad fins between two pipes of coolant.
fn radiator(fitter: &mut Fitter, area: Rect, coat: Coat) {
    fitter.block(area, 0.12, 0.12, coat * 0.55);
    let inner = area.inflate(-0.4);
    let fins = (inner.width() / 0.75) as usize;
    for fin in 0..fins {
        let x = inner.min.x + (fin as f32 + 0.5) * inner.width() / fins as f32;
        let blade = Rect::new(x - 0.2, inner.min.y, x + 0.2, inner.max.y);
        fitter.block(blade, 0.05, 0.32, STEEL * 0.8);
    }
    for y in [inner.min.y, inner.max.y] {
        let pipe = Rect::new(inner.min.x, y - 0.2, inner.max.x, y + 0.2);
        fitter.block(pipe, 0.1, 0.38, COPPER);
    }
}

/// A group of tanks lying side by side, one with a painted band.
fn tanks(fitter: &mut Fitter, area: Rect, coat: Coat) {
    fitter.paint_rect(area, 0.0, coat * 0.4);
    let count = (area.height() / 2.0).round() as usize;
    let pitch = area.height() / count as f32;
    for tank in 0..count {
        let y = area.min.y + (tank as f32 + 0.5) * pitch;
        let middle = Vec2::new(area.center().x, y);
        let body = Vec2::new(area.half_size().x - 0.3, pitch / 2.0 - 0.15);
        let body = Rect::from_center_half_size(middle, body);
        fitter.block(body, 0.4, 0.34, STEEL * 0.8);
        if tank == 0 {
            let band = Vec2::new(0.3, body.half_size().y - 0.4);
            let band = Rect::from_center_half_size(middle, band);
            fitter.paint_rect(band, 0.34, FADED_ORANGE);
        }
    }
}

/// A ring round two chevrons, in old orange paint.
fn emblem(fitter: &mut Fitter, area: Rect) {
    let (centre, radius) = (area.center(), area.half_size().min_element());
    let inner: [Vec2; 28] = circle(centre, radius * 0.82);
    let outer: [Vec2; 28] = circle(centre, radius * 0.96);
    fitter.paint_between(&inner, &outer, 0.0, FADED_ORANGE);
    for tip in [0.5, 0.05] {
        for side in [-1.0, 1.0] {
            let point = |x: f32, y: f32| centre + Vec2::new(x, y * side) * radius;
            let mut arm = [
                point(tip, 0.0),
                point(tip - 0.45, 0.45),
                point(tip - 0.7, 0.45),
                point(tip - 0.25, 0.0),
            ];
            if side < 0.0 {
                arm.reverse();
            }
            fitter.paint(arm, 0.0, FADED_WHITE);
        }
    }
}

/// A strip torn off at a break: its skin gone, a few broad beams bare.
fn torn_strip(fitter: &mut Fitter, coat: Coat) {
    let area = Rect::from_center_half_size(Vec2::ZERO, fitter.face.half_size)
        .inflate(-(HAZARD_BAND + 0.1));
    if area.is_empty() {
        return;
    }
    fitter.paint_rect(area, 0.0, VOID * 1.5);
    let rusty = Coat {
        color: coat.color * 0.7 + COPPER.color * 0.25,
        ..coat
    };
    let beams = (area.height() / 1.7).round().max(1.0) as usize;
    for beam in 0..beams {
        let y = area.min.y + (beam as f32 + 0.5) * area.height() / beams as f32;
        let (from, to) = (Vec2::new(area.min.x, y), Vec2::new(area.max.x, y));
        fitter.beam(from, to, 0.4, 0.1, rusty);
    }
}

/// An arch's span as a bridge: solid edges, wide braced bays between them, and its number on
/// painted plates at both ends (its piers seldom have room for a point of interest).
fn arch_span(fitter: &mut Fitter, coat: Coat) {
    let half = fitter.face.half_size;
    let bearing = 3.0;
    let web = Rect::from_center_half_size(Vec2::ZERO, half - Vec2::new(bearing, 0.7));
    fitter.paint_rect(web, 0.0, VOID);
    let bays = (web.width() / 5.5).round().max(1.0) as usize;
    let step = web.width() / bays as f32;
    for bay in 0..bays {
        let left = web.min.x + bay as f32 * step;
        let right = left + step;
        if bay > 0 {
            let (low, high) = (Vec2::new(left, web.min.y), Vec2::new(left, web.max.y));
            fitter.beam(low, high, 0.5, 0.2, coat * 1.1);
        }
        // Zigzag from bay to bay.
        let (start, end) = if bay % 2 == 0 {
            (web.min.y, web.max.y)
        } else {
            (web.max.y, web.min.y)
        };
        let (from, to) = (Vec2::new(left, start), Vec2::new(right, end));
        fitter.beam(from, to, 0.4, 0.14, coat);
    }
    let number = half.x.to_bits() % 99 + 1;
    for side in [-1.0, 1.0] {
        let centre = Vec2::new(side * (half.x - bearing / 2.0), 0.0);
        let plate = Rect::from_center_size(centre, Vec2::new(2.2, 3.4));
        fitter.paint_rect(plate, 0.0, FADED_ORANGE * 0.8);
        let size = 1.4;
        fitter.number(number, centre - Vec2::new(0.625, 0.5) * size, size, 0.01);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether every vertex of `mesh` lies on `slab` or at most `FITTING_HEIGHT` above it.
    fn stays_on(mesh: &FlatMesh, slab: &Slab) -> bool {
        let room = slab.half_size + Vec3::Z * FITTING_HEIGHT + Vec3::splat(1e-3);
        mesh.positions.iter().all(|&position| {
            let local = slab.rotation.inverse() * (Vec3::from(position) - slab.center);
            local.abs().cmple(room).all()
        })
    }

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
        let coat = Coat::new(Vec3::splat(0.2), Finish::HULL);
        for size in 0..12 {
            let grow = size as f32 / 11.0;
            let width = 7.5 + 2.5 * grow;
            let deck = slab(
                Vec3::new(8.0 + 16.0 * grow, width, 4.5),
                0.0,
                SlabKind::Girder,
            );
            let strip = slab(
                Vec3::new(0.3 + 2.0 * grow, width / 3.0, 4.5),
                0.0,
                SlabKind::Girder,
            );
            let span = slab(
                Vec3::new(14.0 + 14.0 * grow, 2.75, 1.1),
                0.0,
                SlabKind::ArchSpan,
            );
            for slab in [&strip, &span] {
                let mut mesh = FlatMesh::default();
                fit_out(&mut mesh, slab, coat);
                assert!(stays_on(&mesh, slab), "on {slab:?}");
            }
            // A plain deck, and one with an arch over it.
            let over_deck = Slab {
                center: tilt * Vec3::Z * 10.0,
                ..span
            };
            for slabs in [vec![deck], vec![deck, over_deck]] {
                let mut mesh = FlatMesh::default();
                let segment = MegastructureSegment { slabs };
                let glows = points_of_interest(&mut mesh, &segment, |_| coat);
                assert!(!mesh.positions.is_empty(), "nothing on {deck:?}");
                for mesh in [&mesh, &glows.windows, &glows.embers] {
                    assert!(stays_on(mesh, &deck), "on {deck:?}");
                }
            }
        }
    }
}
