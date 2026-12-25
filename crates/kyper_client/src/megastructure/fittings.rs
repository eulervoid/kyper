//! What a megastructure segment is made of up close: the relief of its slabs' faces, all of
//! it shape, in shades of the slab's own coat, so it shows through light and shadow.
//!
//! It has an order. The large shapes are the bays between the ribs and the trench along the
//! deck. Each bay holds one or two fields, and each field one [`Fitting`]: about a third are
//! calm, a few big armour plates at different heights, the others hold one group of
//! something. Small things come in a cluster, beside calm plates. Up to three fields per
//! segment are points of interest, which glow or carry paint.
//!
//! None of it changes what the sim knows: it stays inside its face's edges and at most
//! [`FITTING_HEIGHT`] above it, and the faces stay whole where they cross the plane. None of
//! it does anything, so none of it may look like loot, a salvage hatch (small, with an orange
//! frame and a wheel) or an extraction zone.

use std::ops::Range;

use bevy::prelude::*;
use kyper_sim::prelude::*;
use rand::{RngExt, seq::IndexedRandom, seq::SliceRandom};
use rand_chacha::ChaCha8Rng;

use super::relief::{Face, Fitter, SlabSide, circle};
use super::{Coat, FlatMesh, HAZARD_BAND, covers};
use crate::lighting::Finish;
use crate::render::rect_corners;

/// Girders at least this wide (m) are decks; narrower ones are the strips torn off at a
/// break.
const DECK_WIDTH: f32 = 10.0;
/// How far (m) fields keep from a deck's edges, inside the hazard stripes, and from its ribs.
const DECK_MARGIN: f32 = HAZARD_BAND + 0.45;
const RIB_MARGIN: f32 = 0.35;
/// A stretch between ribs longer than this (m) lost one: half of those are two bays, with the
/// scar of the rib between them, the others one large bay.
const LONG_STRETCH: f32 = 12.0;
/// A side of a bay longer than this (m) is two fields.
const LONG_FIELD: f32 = 10.0;
/// The trench along a deck: its width and depth (m).
const TRENCH_WIDTH: f32 = 2.6;
const TRENCH_DEPTH: f32 = 0.9;
/// The most points of interest per segment, how far (m) they keep from each other, and the
/// side (m) of the square one takes, at least and at most.
const MAX_POINTS_OF_INTEREST: usize = 3;
const POINT_OF_INTEREST_SPACING: f32 = 12.0;
const POINT_OF_INTEREST_SIZE: Range<f32> = 3.2..7.0;
/// How far (m) an upright face stays whole above and below the plane, so what blocks ships
/// reads as a wall.
const WHOLE_AT_PLANE: f32 = 0.5;

/// How deep (m) a torn end is open: less than its top keeps whole along its edge.
const TORN_END_DEPTH: f32 = 0.6;

const COPPER: Coat = Coat::new(Vec3::new(0.24, 0.085, 0.035), Finish::COPPER);
const STEEL: Coat = Coat::new(Vec3::new(0.21, 0.22, 0.24), Finish::STEEL);
const VOID: Coat = Coat::new(Vec3::new(0.012, 0.013, 0.016), Finish::BURNT);
/// Old paint, faded into the plating.
const FADED_WHITE: Coat = Coat::new(Vec3::new(0.40, 0.40, 0.38), Finish::PAINT);
const FADED_ORANGE: Coat = Coat::new(Vec3::new(0.36, 0.125, 0.035), Finish::PAINT);
/// Light from inside, at its brightest: well below the lamps' and the pickups'.
const WINDOW_LIGHT: Vec3 = Vec3::new(0.85, 0.46, 0.16);
const EMBER_LIGHT: Vec3 = Vec3::new(0.52, 0.13, 0.018);

/// What relief a side of a slab carries, in place of plain panels.
#[derive(Clone, Copy)]
pub(super) enum Relief {
    /// A deck's top, fitted out as a [`DeckPlan`] says.
    Deck,
    TornStrip,
    /// A wall of the girder: frames with recesses between them.
    Wall,
    /// The girder broken open: its inside, storey by storey.
    TornEnd,
    RibTop,
    /// The broad sides of a plate torn loose.
    Shard,
    ArchSpanTop,
    ArchSpanSide,
}

impl Relief {
    /// `None` for what is small, buried or deep in the haze: it stays plain.
    pub(super) fn of(slab: &Slab, side: SlabSide) -> Option<Self> {
        match (slab.kind, side) {
            (SlabKind::Girder, SlabSide::Top) if is_deck(slab) => Some(Self::Deck),
            (SlabKind::Girder, SlabSide::Top) => Some(Self::TornStrip),
            (SlabKind::Girder, SlabSide::Left | SlabSide::Right) if is_deck(slab) => {
                Some(Self::Wall)
            }
            (SlabKind::Girder, SlabSide::Start | SlabSide::End) => Some(Self::TornEnd),
            (SlabKind::Rib, SlabSide::Top) => Some(Self::RibTop),
            (SlabKind::Shard, SlabSide::Left | SlabSide::Right) => Some(Self::Shard),
            (SlabKind::ArchSpan, SlabSide::Top) => Some(Self::ArchSpanTop),
            (SlabKind::ArchSpan, SlabSide::Left | SlabSide::Right) => Some(Self::ArchSpanSide),
            (
                SlabKind::Girder
                | SlabKind::Rib
                | SlabKind::Shard
                | SlabKind::Truss
                | SlabKind::Keel
                | SlabKind::ArchSpan
                | SlabKind::ArchLeg,
                _,
            ) => None,
        }
    }
}

fn is_deck(slab: &Slab) -> bool {
    slab.kind == SlabKind::Girder && slab.half_size.y * 2.0 >= DECK_WIDTH
}

/// The parts of a segment that glow, unlit (their coats' colours are light).
#[derive(Default)]
pub(super) struct SegmentGlows {
    pub windows: FlatMesh,
    pub embers: FlatMesh,
}

/// What a field of a deck holds.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fitting {
    /// A few big armour plates at different heights: calm.
    Plates,
    /// Plates, with small housings and conduits crowded into one part of them.
    Cluster,
    /// The skin is gone, the framework bare.
    Framework,
    Radiator,
    Tanks,
    Pipes,
    /// Deep shafts under slats.
    Vents,
    PointOfInterest(PointOfInterest),
}

/// Something worth a look on a deck.
#[derive(Clone, Copy, Debug, PartialEq)]
enum PointOfInterest {
    /// A hole torn into the deck, the framework bare over a glow from inside.
    Breach,
    /// A low deckhouse with a few lit windows.
    Deckhouse,
    /// A large round hatch, shut, with its number.
    Hatch,
    /// A large painted number.
    Numeral,
    /// A large faded emblem.
    Emblem,
}

/// What a segment's busy fields mostly hold, so segments differ.
#[derive(Clone, Copy)]
enum Character {
    /// Closed: mostly plates and clusters.
    Armoured,
    /// Tanks, pipes and radiators.
    Works,
    /// Its skin taken off, the framework bare.
    Stripped,
}

impl Character {
    const ALL: [Self; 3] = [Self::Armoured, Self::Works, Self::Stripped];

    fn busy_fittings(self) -> &'static [Fitting] {
        match self {
            Self::Armoured => &[
                Fitting::Cluster,
                Fitting::Cluster,
                Fitting::Vents,
                Fitting::Framework,
                Fitting::Radiator,
            ],
            Self::Works => &[
                Fitting::Tanks,
                Fitting::Pipes,
                Fitting::Radiator,
                Fitting::Cluster,
                Fitting::Tanks,
                Fitting::Vents,
            ],
            Self::Stripped => &[
                Fitting::Framework,
                Fitting::Framework,
                Fitting::Pipes,
                Fitting::Cluster,
                Fitting::Framework,
            ],
        }
    }
}

/// A rectangle of a deck and what it holds.
struct Field {
    area: Rect,
    fitting: Fitting,
}

/// How a deck is laid out. Apart from its parts the deck is plain.
struct DeckPlan {
    /// The slab, by its index in the segment.
    deck: usize,
    fields: Vec<Field>,
    /// The trench's stretches, one per bay, and whether plates cover it there.
    trench: Vec<(Rect, TrenchCover)>,
    /// Where ribs were torn off.
    scars: Vec<Rect>,
}

#[derive(Clone, Copy)]
enum TrenchCover {
    Open,
    Plated,
}

/// The layouts of the decks of `segment`.
pub(super) struct DeckPlans(Vec<DeckPlan>);

impl DeckPlans {
    pub(super) fn of(segment: &MegastructureSegment, rng: &mut ChaCha8Rng) -> Self {
        let character = *Character::ALL.choose(rng).expect("not empty");
        // Where across the decks the trench runs, as a share of their half width.
        let trench_at = *[-0.4, 0.0, 0.0, 0.4].choose(rng).expect("not empty");
        let mut plans: Vec<DeckPlan> = (0..segment.slabs.len())
            .filter(|&index| is_deck(&segment.slabs[index]))
            .map(|deck| DeckPlan::of(segment, deck, character, trench_at, rng))
            .collect();
        choose_points_of_interest(segment, &mut plans, rng);
        Self(plans)
    }
}

impl DeckPlan {
    fn of(
        segment: &MegastructureSegment,
        deck: usize,
        character: Character,
        trench_at: f32,
        rng: &mut ChaCha8Rng,
    ) -> Self {
        let slab = &segment.slabs[deck];
        let half = slab.half_size.truncate();
        let mut plan = Self {
            deck,
            fields: Vec::new(),
            trench: Vec::new(),
            scars: Vec::new(),
        };
        let trench = Rect::from_center_size(
            Vec2::new(0.0, trench_at * half.y),
            Vec2::new(half.x * 2.0, TRENCH_WIDTH),
        );
        let standing = standing_on(segment, slab);
        for bay in bays(segment, slab, &mut plan.scars, rng) {
            let cover = if rng.random_bool(0.2) {
                TrenchCover::Plated
            } else {
                TrenchCover::Open
            };
            let stretch = Rect::new(bay.start, trench.min.y, bay.end, trench.max.y);
            plan.trench.push((stretch, cover));
            for (low, high) in [
                (DECK_MARGIN - half.y, trench.min.y - RIB_MARGIN),
                (trench.max.y + RIB_MARGIN, half.y - DECK_MARGIN),
            ] {
                let side = Rect::new(bay.start, low, bay.end, high);
                // A bay without the rib in its middle has two fields on a side.
                let fields = if side.width() > LONG_FIELD {
                    cut(side, rng.random_range(0.4..0.6)).to_vec()
                } else {
                    vec![side]
                };
                for area in fields {
                    let is_free = standing
                        .iter()
                        .all(|obstacle| obstacle.intersect(area).is_empty());
                    // Never the same busy fitting twice in a row.
                    let last = plan.fields.last().map(|field: &Field| field.fitting);
                    let fitting = if !is_free || rng.random_bool(0.32) {
                        Fitting::Plates
                    } else {
                        let choices: Vec<Fitting> = character
                            .busy_fittings()
                            .iter()
                            .copied()
                            .filter(|&fitting| Some(fitting) != last)
                            .collect();
                        *choices.choose(rng).expect("more than one kind")
                    };
                    plan.fields.push(Field { area, fitting });
                }
            }
        }
        plan
    }
}

/// The stretches between the ribs of `deck` (along its x); adds the scars of torn off ribs to
/// `scars`.
fn bays(
    segment: &MegastructureSegment,
    deck: &Slab,
    scars: &mut Vec<Rect>,
    rng: &mut ChaCha8Rng,
) -> Vec<Range<f32>> {
    let half = deck.half_size.truncate();
    let mut ribs: Vec<Range<f32>> = segment
        .slabs
        .iter()
        .filter(|slab| slab.kind == SlabKind::Rib)
        .filter_map(|rib| {
            let at = (deck.rotation.inverse() * (rib.center - deck.center)).x;
            (at.abs() < half.x).then_some(at - rib.half_size.x..at + rib.half_size.x)
        })
        .collect();
    ribs.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut bays = Vec::new();
    let mut start = DECK_MARGIN - half.x;
    let far_edge = half.x - DECK_MARGIN + RIB_MARGIN;
    for rib in ribs.into_iter().chain(std::iter::once(far_edge..half.x)) {
        let stretch = start..rib.start - RIB_MARGIN;
        let length = stretch.end - stretch.start;
        if length > LONG_STRETCH && rng.random_bool(0.5) {
            let middle = (stretch.start + stretch.end) / 2.0;
            let scar = Vec2::new(0.5, half.y - DECK_MARGIN);
            scars.push(Rect::from_center_half_size(Vec2::new(middle, 0.0), scar));
            let beside = 0.5 + RIB_MARGIN;
            bays.extend([stretch.start..middle - beside, middle + beside..stretch.end]);
        } else if length > 1.5 {
            bays.push(stretch);
        }
        start = rib.end + RIB_MARGIN;
    }
    bays
}

/// Seen from above, in the frame of `deck`, what is fixed to its top besides the ribs: plates
/// bent up and an arch's legs.
fn standing_on(segment: &MegastructureSegment, deck: &Slab) -> Vec<Rect> {
    segment
        .slabs
        .iter()
        .filter(|slab| match slab.kind {
            SlabKind::Shard | SlabKind::ArchLeg => true,
            SlabKind::Girder
            | SlabKind::Rib
            | SlabKind::Truss
            | SlabKind::Keel
            | SlabKind::ArchSpan => false,
        })
        .filter_map(|slab| footprint_above(slab, deck))
        .collect()
}

/// What `slab` covers of `deck`, seen from above, in the deck's frame, if it rises above it.
fn footprint_above(slab: &Slab, deck: &Slab) -> Option<Rect> {
    let corners = slab
        .corners()
        .map(|corner| deck.rotation.inverse() * (corner - deck.center));
    corners
        .iter()
        .any(|corner| corner.z > deck.half_size.z)
        .then(|| {
            corners.iter().fold(Rect::EMPTY, |bounds, corner| {
                bounds.union_point(corner.truncate())
            })
        })
}

/// Turns up to three fields of a segment into points of interest, far apart, where nothing
/// stands on them or hangs over them: one that glows and others that don't, no two alike.
fn choose_points_of_interest(
    segment: &MegastructureSegment,
    plans: &mut [DeckPlan],
    rng: &mut ChaCha8Rng,
) {
    // Every free field, by plan and index, and where it is.
    let mut free = Vec::new();
    for (plan_index, plan) in plans.iter().enumerate() {
        let deck = &segment.slabs[plan.deck];
        let mut above = standing_on(segment, deck);
        above.extend(
            segment
                .slabs
                .iter()
                .filter(|slab| slab.kind == SlabKind::ArchSpan)
                .filter_map(|span| footprint_above(span, deck)),
        );
        for (index, field) in plan.fields.iter().enumerate() {
            let square = point_of_interest_square(field.area);
            let is_free = above
                .iter()
                .all(|obstacle| obstacle.intersect(square).is_empty());
            if is_free && square.width() >= POINT_OF_INTEREST_SIZE.start {
                let centre = Face::of(deck, SlabSide::Top).at(square.center(), 0.0);
                free.push((plan_index, index, centre));
            }
        }
    }
    let mut glowing = [PointOfInterest::Breach, PointOfInterest::Deckhouse];
    let mut plain = [
        PointOfInterest::Hatch,
        PointOfInterest::Numeral,
        PointOfInterest::Emblem,
    ];
    glowing.shuffle(rng);
    plain.shuffle(rng);
    let count = rng.random_range(2..=MAX_POINTS_OF_INTEREST);
    for point_of_interest in glowing.into_iter().take(1).chain(plain).take(count) {
        let Some(&(plan, field, centre)) = free.choose(rng) else {
            break;
        };
        free.retain(|(_, _, other)| other.distance(centre) >= POINT_OF_INTEREST_SPACING);
        plans[plan].fields[field].fitting = Fitting::PointOfInterest(point_of_interest);
    }
}

/// The square in the middle of a field that a point of interest there takes.
fn point_of_interest_square(field: Rect) -> Rect {
    let size = field.size().min_element().min(POINT_OF_INTEREST_SIZE.end);
    Rect::from_center_size(field.center(), Vec2::splat(size))
}

/// Builds the `relief` on `side` of the `index`th slab of `segment`, in shades of its `coat`.
pub(super) fn build(
    relief: Relief,
    mesh: &mut FlatMesh,
    glows: &mut SegmentGlows,
    segment: &MegastructureSegment,
    (index, side): (usize, SlabSide),
    plans: &DeckPlans,
    coat: Coat,
    rng: &mut ChaCha8Rng,
) {
    let slab = &segment.slabs[index];
    let face = Face::of(slab, side);
    let mut fitter = Fitter { mesh, face };
    match relief {
        Relief::Deck => {
            for plan in plans.0.iter().filter(|plan| plan.deck == index) {
                deck(&mut fitter, glows, plan, coat, rng);
            }
        }
        Relief::TornStrip => torn_strip(&mut fitter, coat, rng),
        Relief::Wall => wall(&mut fitter, coat, rng),
        Relief::TornEnd => {
            // An end inside another girder can't be seen.
            let is_buried = segment
                .slabs
                .iter()
                .enumerate()
                .any(|(other_index, other)| {
                    other_index != index
                        && is_deck(other)
                        && covers(other, face.at(Vec2::ZERO, 0.0))
                });
            if !is_buried {
                // Not out at the back of a thin strip.
                let depth = (slab.half_size.x * 2.0 - 0.1).min(TORN_END_DEPTH);
                torn_end(&mut fitter, depth, coat, rng);
            }
        }
        Relief::RibTop => rib_top(&mut fitter, coat),
        Relief::Shard => shard(&mut fitter, coat),
        Relief::ArchSpanTop => arch_span_top(&mut fitter, coat),
        Relief::ArchSpanSide => {
            let half = face.half_size;
            wall_recesses(&mut fitter, coat, 0.35, 4.0, rng, |_| {
                vec![0.35 - half.y..half.y - 0.35]
            });
        }
    }
}

fn deck(
    fitter: &mut Fitter,
    glows: &mut SegmentGlows,
    plan: &DeckPlan,
    coat: Coat,
    rng: &mut ChaCha8Rng,
) {
    let openings: Vec<Rect> = plan
        .fields
        .iter()
        .map(|field| field.area)
        .chain(plan.trench.iter().map(|&(stretch, _)| stretch))
        .chain(plan.scars.iter().copied())
        .collect();
    fitter.floor_around(fitter.face.area(), &openings, 0.0, coat);
    for &(stretch, cover) in &plan.trench {
        trench(fitter, stretch, cover, coat);
    }
    for &scar in &plan.scars {
        rib_scar(fitter, scar, coat, rng);
    }
    for field in &plan.fields {
        // Barely lighter or darker from field to field.
        let coat = coat * rng.random_range(0.95..1.05);
        let area = field.area;
        match field.fitting {
            Fitting::Plates => plates(fitter, area, coat, rng),
            Fitting::Cluster => cluster(fitter, area, coat, rng),
            Fitting::Framework => framework(fitter, area, coat, rng),
            Fitting::Radiator => radiator(fitter, area, coat),
            Fitting::Tanks => tanks(fitter, area, coat),
            Fitting::Pipes => pipes(fitter, area, coat, rng),
            Fitting::Vents => vents(fitter, area, coat, rng),
            Fitting::PointOfInterest(point_of_interest) => {
                let square = point_of_interest_square(area);
                for rest in beside(area, square) {
                    // Too narrow for plates.
                    if rest.size().min_element() < 0.8 {
                        fitter.floor(rest, 0.0, coat);
                    } else {
                        plates(fitter, rest, coat, rng);
                    }
                }
                build_point_of_interest(fitter, glows, point_of_interest, square, coat, rng);
            }
        }
    }
}

fn build_point_of_interest(
    fitter: &mut Fitter,
    glows: &mut SegmentGlows,
    point_of_interest: PointOfInterest,
    area: Rect,
    coat: Coat,
    rng: &mut ChaCha8Rng,
) {
    let face = fitter.face;
    match point_of_interest {
        PointOfInterest::Breach => {
            let embers = Fitter {
                mesh: &mut glows.embers,
                face,
            };
            breach(fitter, embers, area, coat, rng);
        }
        PointOfInterest::Deckhouse => {
            let windows = Fitter {
                mesh: &mut glows.windows,
                face,
            };
            deckhouse(fitter, windows, area, coat, rng);
        }
        PointOfInterest::Hatch => hatch(fitter, area, coat, rng.random_range(1..100)),
        PointOfInterest::Numeral => {
            fitter.floor(area, 0.0, coat);
            let size = area.width() * 0.78;
            let corner = area.center() - Vec2::new(0.625, 0.5) * size;
            number(fitter, rng.random_range(1..100), corner, size, 0.0);
        }
        PointOfInterest::Emblem => {
            fitter.floor(area, 0.0, coat);
            emblem(fitter, area);
        }
    }
}

/// Cuts `area` in two across its longer side, again and again, until no piece is longer than
/// `largest`.
fn split(area: Rect, largest: f32, rng: &mut ChaCha8Rng) -> Vec<Rect> {
    let size = area.size();
    if size.max_element() <= largest {
        return vec![area];
    }
    let [one, other] = cut(area, rng.random_range(0.36..0.64));
    let mut pieces = split(one, largest, rng);
    pieces.extend(split(other, largest, rng));
    pieces
}

/// `area` cut in two across its longer side, at `share` of it.
fn cut(area: Rect, share: f32) -> [Rect; 2] {
    let (min, max) = (area.min, area.max);
    if area.width() >= area.height() {
        let x = min.x + area.width() * share;
        [
            Rect::new(min.x, min.y, x, max.y),
            Rect::new(x, min.y, max.x, max.y),
        ]
    } else {
        let y = min.y + area.height() * share;
        [
            Rect::new(min.x, min.y, max.x, y),
            Rect::new(min.x, y, max.x, max.y),
        ]
    }
}

/// What is left of `area` at both ends of, and beside, the `middle` cut out of it.
fn beside(area: Rect, middle: Rect) -> Vec<Rect> {
    let (min, max) = (area.min, area.max);
    [
        Rect::new(min.x, min.y, middle.min.x, max.y),
        Rect::new(middle.max.x, min.y, max.x, max.y),
        Rect::new(middle.min.x, min.y, middle.max.x, middle.min.y),
        Rect::new(middle.min.x, middle.max.y, middle.max.x, max.y),
    ]
    .into_iter()
    .filter(|rest| rest.size().min_element() > 1e-3)
    .collect()
}

/// Two points along the middle of `area`'s longer side, `across` (-1..1) of the way to its
/// edges.
fn line_along(area: Rect, across: f32) -> [Vec2; 2] {
    let (centre, half) = (area.center(), area.half_size());
    if area.width() >= area.height() {
        [-1.0, 1.0].map(|end| centre + half * Vec2::new(end, across))
    } else {
        [-1.0, 1.0].map(|end| centre + half * Vec2::new(across, end))
    }
}

/// Like [`line_along`], but across `area`, `along` (-1..1) of the way to its ends.
fn line_across(area: Rect, along: f32) -> [Vec2; 2] {
    let (centre, half) = (area.center(), area.half_size());
    if area.width() >= area.height() {
        [-1.0, 1.0].map(|end| centre + half * Vec2::new(along, end))
    } else {
        [-1.0, 1.0].map(|end| centre + half * Vec2::new(end, along))
    }
}

/// `count` even steps over -1..1, each in the middle of its share.
fn steps(count: usize) -> impl Iterator<Item = f32> {
    (0..count).map(move |step| (step as f32 + 0.5) / count as f32 * 2.0 - 1.0)
}

/// How many things about `spacing` apart fit along `length`, at least one.
fn count_along(length: f32, spacing: f32) -> usize {
    (length / spacing).round().max(1.0) as usize
}

const PLATE_GAP: f32 = 0.05;
const PLATE_GROOVE: f32 = 0.14;

/// Big plates at different heights, with grooves between them. Most are plain; now and then
/// one has a panel let into it or a strake along it, or is gone.
fn plates(fitter: &mut Fitter, area: Rect, coat: Coat, rng: &mut ChaCha8Rng) {
    fitter.walls(&rect_corners(area), 0.0, -PLATE_GROOVE, coat * 0.7);
    for cell in split(area, 4.6, rng) {
        let plate = cell.inflate(-PLATE_GAP);
        let coat = coat * rng.random_range(0.96..1.05);
        let is_large = plate.size().min_element() > 1.6;
        if is_large && rng.random_bool(0.16) {
            fitter.floor_around(cell, &[plate], -PLATE_GROOVE, coat * 0.7);
            missing_plate(fitter, plate, coat);
            continue;
        }
        fitter.floor(cell, -PLATE_GROOVE, coat * 0.7);
        let top = *[0.0, 0.08, 0.16, 0.24, 0.32]
            .choose(rng)
            .expect("not empty");
        fitter.block(plate, -PLATE_GROOVE, top, 0.07, coat);
        if !is_large || top > 0.25 {
            continue;
        }
        match rng.random_range(0..5) {
            0 => {
                let panel = plate.inflate(-plate.size().min_element() * 0.22);
                fitter.block(panel, top, top + 0.07, 0.05, coat);
            }
            1 => {
                for across in [-0.62, 0.62] {
                    let strake = line_along(plate.inflate(-0.2), across);
                    fitter.beam(strake, 0.22, 0.14, top + 0.14, coat);
                }
            }
            _ => {}
        }
    }
}

/// The stringers a plate was fixed to, over the dark it left.
fn missing_plate(fitter: &mut Fitter, area: Rect, coat: Coat) {
    fitter.walls(&rect_corners(area), -PLATE_GROOVE, -0.7, coat);
    fitter.floor(area, -0.7, coat);
    for step in steps(count_along(area.size().max_element(), 0.8)) {
        fitter.beam(line_across(area, step), 0.16, 0.3, 0.02, coat);
    }
    fitter.beam(line_along(area, 0.3), 0.24, 0.2, -0.28, coat);
}

/// Small housings crowded into the smaller part of the field, conduits leading out of them
/// over the plates of the larger.
fn cluster(fitter: &mut Fitter, area: Rect, coat: Coat, rng: &mut ChaCha8Rng) {
    let is_first = rng.random_bool(0.5);
    let [one, other] = cut(area, if is_first { 0.42 } else { 0.58 });
    let (crowded, calm) = if is_first { (one, other) } else { (other, one) };
    fitter.recess(calm, PLATE_GROOVE, coat * 0.7);
    fitter.block(calm.inflate(-PLATE_GAP), -PLATE_GROOVE, 0.06, 0.06, coat);
    // From the middle of the crowd to the far edge of the plate.
    let direction = (calm.center() - crowded.center()).normalize_or_zero();
    let reach = direction.abs().dot(calm.half_size());
    let start = direction.abs().dot(crowded.half_size());
    for offset in [-0.35, -0.2, 0.45] {
        let aside = direction.perp() * offset * direction.perp().abs().dot(area.size());
        let from = crowded.center() + direction * start + aside;
        let to = calm.center() + direction * (reach - 0.4) + aside;
        fitter.pipe([from, to], 0.05, 0.11, STEEL);
        let junction = Rect::from_center_half_size(to, Vec2::splat(0.32));
        fitter.block(junction, 0.0, 0.3, 0.06, coat);
    }
    fitter.recess(crowded, 0.45, coat);
    for housing in split(crowded.inflate(-0.12), 1.7, rng) {
        let housing = housing.inflate(-0.09);
        let shade = rng.random_range(0.94..1.08);
        match rng.random_range(0..8) {
            // A gap in the crowd.
            0 => {}
            1 => {
                let radius = housing.half_size().min_element();
                let outline: [Vec2; 10] = circle(housing.center(), radius);
                fitter.solid(&outline, -0.45, 0.22, 0.08, STEEL);
            }
            2 => {
                fitter.block(housing, -0.45, 0.02, 0.04, coat * shade);
                for step in steps(3) {
                    let slat = line_across(housing.inflate(-0.12), step);
                    fitter.beam(slat, 0.12, 0.12, 0.12, coat * shade);
                }
            }
            _ => {
                let top = rng.random_range(-0.25..0.38);
                fitter.block(housing, -0.45, top, 0.06, coat * shade);
            }
        }
    }
}

/// Frames across a deep hole, braced below, with a scrap of the skin left in one corner.
fn framework(fitter: &mut Fitter, area: Rect, coat: Coat, rng: &mut ChaCha8Rng) {
    fitter.recess(area, 2.1, coat * 0.8);
    let long = area.size().max_element();
    // Girders along the hole, deep down.
    for step in [-0.55, 0.55] {
        fitter.beam(line_along(area, step), 0.45, 0.4, -1.3, coat);
    }
    let frames = count_along(long, 2.0);
    let bracing: Vec<[Vec2; 2]> = steps(frames).map(|step| line_across(area, step)).collect();
    for (index, pair) in bracing.windows(2).enumerate() {
        let diagonal = if index % 2 == 0 {
            [pair[0][0], pair[1][1]]
        } else {
            [pair[0][1], pair[1][0]]
        };
        fitter.beam(diagonal, 0.2, 0.2, -0.25, coat);
    }
    for frame in bracing {
        fitter.beam(frame, 0.16, 0.7, 0.06, coat);
        fitter.beam(frame, 0.36, 0.08, 0.12, coat);
    }
    let corner = Vec2::new(
        if rng.random_bool(0.5) { 1.0 } else { -1.0 },
        if rng.random_bool(0.5) { 1.0 } else { -1.0 },
    );
    let scrap = Vec2::new(rng.random_range(0.35..0.65), rng.random_range(0.35..0.55)) * area.size();
    let at = |x: f32, y: f32| area.center() + corner * (area.half_size() - scrap * Vec2::new(x, y));
    let mut torn = [
        at(0.0, 0.0),
        at(1.0, 0.0),
        at(0.78, 0.45),
        at(0.42, 0.7),
        at(0.0, 1.0),
    ];
    // Its corners run the other way round where it is mirrored once.
    if corner.x * corner.y < 0.0 {
        torn.reverse();
    }
    fitter.solid(&torn, 0.12, 0.2, 0.04, coat);
}

/// Fins between two headers of coolant, sunk into the deck.
fn radiator(fitter: &mut Fitter, area: Rect, coat: Coat) {
    fitter.recess(area, 0.45, coat * 0.7);
    let inner = area.inflate(-0.45);
    for step in steps(count_along(inner.size().max_element(), 0.62)) {
        fitter.beam(line_across(inner, step), 0.16, 0.7, 0.24, STEEL);
    }
    for across in [-1.0, 1.0] {
        fitter.pipe(line_along(inner, across), -0.2, 0.26, COPPER * 0.5);
    }
}

/// A few tanks lying side by side in a hollow, on cradles.
fn tanks(fitter: &mut Fitter, area: Rect, coat: Coat) {
    fitter.recess(area, 1.2, coat);
    let inner = area.inflate(-0.3);
    let (long, short) = (inner.size().max_element(), inner.size().min_element());
    let count = count_along(short, 2.1);
    let radius = (short / count as f32 / 2.0 - 0.1).min(1.1);
    let domed = [(0.0, 0.35), (0.12, 0.7), (0.35, 0.92), (0.65, 1.0)];
    let mut profile: Vec<(f32, f32)> = domed
        .iter()
        .map(|&(along, thick)| (along * radius, thick * radius))
        .collect();
    let mirrored: Vec<(f32, f32)> = profile
        .iter()
        .rev()
        .map(|&(along, thick)| (long - along, thick))
        .collect();
    profile.extend(mirrored);
    for cradle in [-0.5, 0.5] {
        fitter.beam(line_across(area, cradle), 0.5, 0.9, -0.3, coat);
    }
    for step in steps(count) {
        fitter.round(line_along(inner, step), 0.3 - radius, &profile, STEEL);
    }
}

/// Pipes side by side in a hollow, under straps, one of them through a valve.
fn pipes(fitter: &mut Fitter, area: Rect, coat: Coat, rng: &mut ChaCha8Rng) {
    fitter.recess(area, 0.75, coat);
    let mut across = -1.0 + 0.55 / (area.size().min_element() / 2.0);
    let half = area.size().min_element() / 2.0;
    let mut lines = Vec::new();
    loop {
        let radius = *[0.18, 0.28, 0.42].choose(rng).expect("not empty");
        across += radius / half;
        if across + (radius + 0.3) / half > 1.0 {
            break;
        }
        let line = line_along(area, across);
        fitter.pipe(line, -0.45, radius, STEEL * rng.random_range(0.9..1.05));
        lines.push(line);
        across += (radius + rng.random_range(0.15..0.5)) / half;
    }
    for step in [-0.62, 0.62] {
        fitter.beam(line_across(area, step), 0.4, 0.14, 0.12, coat);
    }
    if let Some(&[from, to]) = lines.choose(rng) {
        let middle = from.lerp(to, rng.random_range(0.4..0.6));
        let valve = Rect::from_center_half_size(middle, Vec2::splat(0.62));
        fitter.block(valve, -0.75, 0.1, 0.1, coat);
        let cap: [Vec2; 10] = circle(middle, 0.42);
        fitter.solid(&cap, 0.1, 0.3, 0.06, STEEL);
    }
}

/// Two or three shafts under slats, in a plate of their own.
fn vents(fitter: &mut Fitter, area: Rect, coat: Coat, rng: &mut ChaCha8Rng) {
    let [shafts, calm] = cut(area, 0.62);
    plates(fitter, calm, coat, rng);
    let row = shafts.size().max_element();
    let count = count_along(row, 2.6);
    let is_wide = shafts.width() >= shafts.height();
    let openings: Vec<Rect> = steps(count)
        .map(|step| {
            let [low, high] = line_across(shafts.inflate(-0.4), step);
            let half_width = row / count as f32 / 2.0 - 0.3;
            let aside = if is_wide { Vec2::X } else { Vec2::Y } * half_width;
            Rect::from_corners(low - aside, high + aside)
        })
        .collect();
    fitter.floor_around(shafts, &openings, 0.0, coat);
    for shaft in openings {
        fitter.recess(shaft, 1.6, coat * 0.6);
        let slats = count_along(shaft.size().max_element(), 0.55);
        for step in steps(slats) {
            fitter.beam(line_across(shaft, step), 0.2, 0.3, -0.06, coat);
        }
    }
}

/// The trench: two pipes beside a cable tray, under brackets; or closed by plates.
fn trench(fitter: &mut Fitter, area: Rect, cover: TrenchCover, coat: Coat) {
    let length = area.width();
    match cover {
        TrenchCover::Plated => {
            fitter.recess(area, PLATE_GROOVE, coat * 0.7);
            let plates = count_along(length, 4.0);
            for step in steps(plates) {
                let centre = area.center() + Vec2::X * step * length / 2.0;
                let size = Vec2::new(length / plates as f32, area.height());
                let plate = Rect::from_center_size(centre, size).inflate(-PLATE_GAP);
                fitter.block(plate, -PLATE_GROOVE, 0.12, 0.1, coat);
            }
        }
        TrenchCover::Open => {
            fitter.recess(area, TRENCH_DEPTH, coat);
            // Brackets across it carry the pipes, whose backs reach the light: the star shines
            // almost level, so what lies lower is in the dark.
            for step in steps(count_along(length, 3.4)) {
                let x = area.center().x + step * length / 2.0;
                let bracket = [area.min.y, area.max.y].map(|y| Vec2::new(x, y));
                fitter.beam(bracket, 0.4, 0.3, -0.4, coat);
            }
            fitter.pipe(line_at(area, -0.52), -0.5, 0.36, STEEL);
            fitter.pipe(line_at(area, 0.78), -0.4, 0.2, STEEL);
            fitter.pipe(line_at(area, 0.4), -0.4, 0.14, STEEL);
            fitter.beam(line_at(area, 0.06), 0.44, 0.2, -0.1, coat);
        }
    }
}

/// A line along x through `area`, `across` (-1..1) of the way to its edges.
fn line_at(area: Rect, across: f32) -> [Vec2; 2] {
    let y = area.center().y + across * area.half_size().y;
    [Vec2::new(area.min.x, y), Vec2::new(area.max.x, y)]
}

/// The slot a torn off rib stood in, with stubs of it left.
fn rib_scar(fitter: &mut Fitter, area: Rect, coat: Coat, rng: &mut ChaCha8Rng) {
    fitter.recess(area, 0.5, coat * 0.7);
    for stub in split(area, 1.6, rng) {
        if rng.random_bool(0.6) {
            let stub = Rect::from_center_size(
                stub.center(),
                Vec2::new(0.3, stub.height() * rng.random_range(0.4..0.9)),
            );
            fitter.block(stub, -0.5, rng.random_range(-0.2..0.35), 0.03, rusty(coat));
        }
    }
}

/// Where it broke, the metal has a little rust to it.
fn rusty(coat: Coat) -> Coat {
    Coat {
        color: coat.color * 0.75 + COPPER.color * 0.2,
        ..coat
    }
}

/// A ragged hole through the skin, plates bent up around it, beams across it at different
/// depths, and a glow at its bottom.
fn breach(fitter: &mut Fitter, mut embers: Fitter, area: Rect, coat: Coat, rng: &mut ChaCha8Rng) {
    const DEPTH: f32 = 2.2;
    let (centre, radius) = (area.center(), area.half_size().min_element());
    // Longer one way. Its corners include the directions of the square's own, so the skin
    // around it is a band between the two outlines.
    let stretch = Vec2::from_angle(rng.random_range(0.0..std::f32::consts::PI));
    let directions: [Vec2; 16] = std::array::from_fn(|corner| {
        Vec2::from_angle(corner as f32 * std::f32::consts::TAU / 16.0)
    });
    let edge =
        directions.map(|direction| centre + direction * radius / direction.abs().max_element());
    let hole = directions.map(|direction| {
        let reach = 0.28 * direction.dot(stretch).abs() + rng.random_range(0.44..0.68);
        centre + direction * radius * reach
    });
    fitter.band(&hole, &edge, 0.0, coat);
    let scorched = coat * 0.4;
    fitter.walls(&hole, 0.0, -DEPTH, scorched);
    fitter.level(&edge, -DEPTH, VOID);
    // The glow is bright only round its source.
    let source = centre + stretch * radius * 0.15;
    let around = |share: f32| hole.map(|point| source + (point - source) * share);
    let ember = |share: f32| Coat::new(EMBER_LIGHT * share, Finish::BURNT);
    embers.glow(
        source,
        &around(0.95),
        0.02 - DEPTH,
        [ember(0.4), ember(0.0)],
    );
    embers.glow(
        source,
        &around(0.5),
        0.05 - DEPTH,
        [ember(1.0), ember(0.18)],
    );
    // The beams run on under the skin, knocked out of line.
    for (along, angle, width, top) in [
        (-0.38, 0.12, 0.2, -0.3),
        (0.25, -0.3, 0.28, -0.35),
        (0.1, 1.5, 0.5, -0.8),
        (-0.4, 1.9, 0.18, -0.6),
    ] {
        let direction = stretch.perp().rotate(Vec2::from_angle(angle));
        let middle = centre + direction.perp() * along * radius;
        let line = [-0.7, 0.7].map(|end| middle + direction * end * radius);
        fitter.beam(line, width, 0.35, top, rusty(coat));
    }
    // Bits of the skin bent up, standing on the rim.
    for corner in (0..directions.len()).step_by(3) {
        let next = (corner + 1) % directions.len();
        let outwards = |point: Vec2, share: f32| centre + (point - centre) * share;
        let rim = [hole[corner], hole[next]].map(|point| outwards(point, 1.02));
        let tip = outwards(hole[corner].midpoint(hole[next]), 1.28);
        let height = rng.random_range(0.2..0.38);
        fitter.solid(&[rim[1], rim[0], tip], 0.0, height, 0.05, rusty(coat));
    }
}

/// A house in two steps, standing in a hollow, a strip of narrow windows along either side of
/// the lower one's roof, some of them lit.
fn deckhouse(
    fitter: &mut Fitter,
    mut windows: Fitter,
    area: Rect,
    coat: Coat,
    rng: &mut ChaCha8Rng,
) {
    let (roof, top, hollow) = (0.14, 0.39, 0.6);
    fitter.recess(area, hollow, coat);
    let size = area.size() * Vec2::new(0.9, 0.66);
    let house = Rect::from_center_size(area.center(), size);
    fitter.block(house, -hollow, roof, 0.12, coat);
    let upper = Rect::from_center_size(area.center(), size * Vec2::new(0.84, 0.4));
    fitter.block(upper, roof, top, 0.1, coat * 1.06);
    for step in [-0.7, 0.1] {
        let centre = upper.center() + Vec2::X * step * upper.half_size().x;
        let unit = Rect::from_center_half_size(centre, Vec2::new(0.35, 0.3));
        fitter.block(unit, top - 0.05, 0.4, 0.0, STEEL);
    }
    let columns = count_along(size.x, 0.75);
    let pitch = size.x * 0.88 / columns as f32;
    for side in [-1.0, 1.0] {
        for step in steps(columns) {
            let offset = Vec2::new(step * size.x * 0.44, side * size.y * 0.33);
            let window =
                Rect::from_center_size(area.center() + offset, Vec2::new(pitch * 0.78, 0.3));
            if rng.random_bool(0.45) {
                let light = Coat::new(WINDOW_LIGHT, Finish::PAINT) * rng.random_range(0.5..1.0);
                windows.paint(&rect_corners(window), roof, light);
            } else {
                fitter.paint(&rect_corners(window), roof, VOID);
            }
        }
    }
    // Pipes from the house into the wall of the hollow.
    for step in [-0.6, 0.35] {
        let x = area.center().x + step * area.half_size().x;
        fitter.pipe(
            [Vec2::new(x, area.min.y), Vec2::new(x, area.max.y)],
            -hollow,
            0.16,
            STEEL,
        );
    }
}

/// A round hatch of two leaves in a sunk frame, its number in the corner.
fn hatch(fitter: &mut Fitter, area: Rect, coat: Coat, hatch_number: u32) {
    let (centre, radius) = (area.center(), area.half_size().min_element());
    fitter.recess(area, PLATE_GROOVE, coat * 0.7);
    fitter.block(area.inflate(-PLATE_GAP), -PLATE_GROOVE, 0.05, 0.05, coat);
    let ring: [Vec2; 24] = circle(centre, radius * 0.93);
    fitter.solid(&ring, 0.0, 0.3, 0.1, coat * 1.06);
    let groove: [Vec2; 24] = circle(centre, radius * 0.8);
    fitter.level(&groove, 0.31, coat * 0.25);
    let leaves: [Vec2; 24] = circle(centre, radius * 0.74);
    fitter.solid(&leaves, 0.3, 0.39, 0.06, coat);
    let gap = Vec2::X * radius * 0.7;
    fitter.level(
        &rect_corners(Rect::from_center_half_size(centre, Vec2::new(gap.x, 0.07))),
        0.395,
        VOID,
    );
    // Lugs around the ring.
    for lug in 0..8 {
        let outwards = Vec2::from_angle((lug as f32 + 0.5) * std::f32::consts::FRAC_PI_4);
        let line = [0.84, 0.97].map(|reach| centre + outwards * radius * reach);
        fitter.beam(line, radius * 0.12, 0.35, 0.36, coat);
    }
    let corner = area.min + Vec2::splat(radius * 0.09);
    number(fitter, hatch_number, corner, radius * 0.25, 0.05);
}

/// A ring round two chevrons, in old orange paint.
fn emblem(fitter: &mut Fitter, area: Rect) {
    let (centre, radius) = (area.center(), area.half_size().min_element());
    let inner: [Vec2; 28] = circle(centre, radius * 0.80);
    let outer: [Vec2; 28] = circle(centre, radius * 0.97);
    fitter.band(&inner, &outer, super::relief::PAINT_LIFT, FADED_ORANGE);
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
            fitter.paint(&arm, 0.0, FADED_WHITE);
        }
    }
}

/// A stencilled `number` (two digits), read along x, `size` high, from its lower left corner.
fn number(fitter: &mut Fitter, number: u32, corner: Vec2, size: f32, height: f32) {
    for (place, digit) in [number / 10 % 10, number % 10].into_iter().enumerate() {
        let origin = corner + Vec2::X * place as f32 * size * 0.75;
        for (index, (from, to)) in SEGMENTS.into_iter().enumerate() {
            if DIGITS[digit as usize] & (1 << index) != 0 {
                // Gaps at the corners, as a stencil has.
                let (from, to) = (origin + from * size, origin + to * size);
                let gap = (to - from).normalize() * size * 0.08;
                fitter.paint_line([from + gap, to - gap], size * 0.14, height, FADED_WHITE);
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

/// A strip torn off at a break: its skin gone, beams along it over the storey below.
fn torn_strip(fitter: &mut Fitter, coat: Coat, rng: &mut ChaCha8Rng) {
    let area = fitter.face.area().inflate(-(HAZARD_BAND + 0.1));
    if area.is_empty() || area.size().min_element() < 0.4 {
        fitter.floor(fitter.face.area(), 0.0, coat);
        return;
    }
    fitter.floor_around(fitter.face.area(), &[area], 0.0, coat);
    fitter.recess(area, 1.3, coat * 0.7);
    let rusty = rusty(coat);
    let middle = Vec2::new(area.center().x, 0.0);
    let cross = [area.min.y, area.max.y].map(|y| Vec2::new(middle.x, y));
    fitter.beam(cross, 0.35, 0.4, -0.55, coat);
    for step in steps(count_along(area.height(), 0.95)) {
        let [from, to] = line_at(area, step);
        // Some broke off on the way.
        let to = from.lerp(to, *[1.0, 1.0, 0.55].choose(rng).expect("not empty"));
        fitter.beam([from, to], 0.24, 0.35, rng.random_range(-0.2..0.05), rusty);
    }
}

/// The recesses of a wall or a torn end: along x every `spacing`, `depth` deep, one above the
/// other as `storeys` says for a stretch. Between them the face stays whole.
fn wall_recesses(
    fitter: &mut Fitter,
    coat: Coat,
    depth: f32,
    spacing: f32,
    rng: &mut ChaCha8Rng,
    storeys: impl Fn(Range<f32>) -> Vec<Range<f32>>,
) {
    let area = fitter.face.area();
    let count = count_along(area.width(), spacing);
    let width = area.width() / count as f32;
    for step in steps(count) {
        let centre = step * area.half_size().x;
        let stretch = centre - width / 2.0..centre + width / 2.0;
        let bay = Rect::new(stretch.start, area.min.y, stretch.end, area.max.y);
        let recesses: Vec<Rect> = storeys(stretch.clone())
            .into_iter()
            .filter(|storey| storey.end - storey.start > 0.6)
            .map(|storey| {
                Rect::new(
                    stretch.start + 0.3,
                    storey.start,
                    stretch.end - 0.3,
                    storey.end,
                )
            })
            .collect();
        fitter.floor_around(bay, &recesses, 0.0, coat);
        for recess in recesses {
            match rng.random_range(0..4) {
                // Closed by a plate, a little back.
                0 => {
                    fitter.recess(recess, 0.12, coat);
                }
                1 => {
                    fitter.recess(recess, depth, coat);
                    let [low, high] = [recess.min, recess.max];
                    fitter.beam([low, high], 0.22, 0.2, -depth * 0.3, coat);
                    let [low, high] = [
                        Vec2::new(recess.min.x, recess.max.y),
                        Vec2::new(recess.max.x, recess.min.y),
                    ];
                    fitter.beam([low, high], 0.22, 0.2, -depth * 0.4, coat);
                }
                2 => {
                    fitter.recess(recess, depth, coat);
                    let radius = (recess.height() / 5.0).min(depth * 0.4);
                    for across in [-0.5, 0.4] {
                        fitter.pipe(line_at(recess, across), -depth, radius, STEEL);
                    }
                }
                _ => {
                    fitter.recess(recess, depth, coat);
                    for step in steps(count_along(recess.width(), 1.3)) {
                        let x = recess.center().x + step * recess.half_size().x;
                        let post = [recess.min.y, recess.max.y].map(|y| Vec2::new(x, y));
                        fitter.beam(post, 0.18, 0.3, -0.08, coat);
                    }
                }
            }
        }
    }
}

/// The storeys of an upright face over `stretch`: one above the plane, one below it, the face
/// whole between them.
fn storeys_beside_plane(face: &Face, stretch: Range<f32>, margin: f32) -> Vec<Range<f32>> {
    let plane = [face.plane_at(stretch.start), face.plane_at(stretch.end)];
    let low = plane[0].min(plane[1]) - WHOLE_AT_PLANE;
    let high = plane[0].max(plane[1]) + WHOLE_AT_PLANE;
    let (bottom, top) = (margin - face.half_size.y, face.half_size.y - margin);
    vec![bottom..low.min(top), high.max(bottom)..top]
}

fn wall(fitter: &mut Fitter, coat: Coat, rng: &mut ChaCha8Rng) {
    let face = fitter.face;
    wall_recesses(fitter, coat, 0.6, 4.5, rng, |stretch| {
        storeys_beside_plane(&face, stretch, 0.6)
    });
}

fn torn_end(fitter: &mut Fitter, depth: f32, coat: Coat, rng: &mut ChaCha8Rng) {
    let face = fitter.face;
    let coat = rusty(coat);
    wall_recesses(fitter, coat, depth, 3.2, rng, |stretch| {
        storeys_beside_plane(&face, stretch, 0.35)
    });
}

/// Pockets along the top of a rib, between webs.
fn rib_top(fitter: &mut Fitter, coat: Coat) {
    let area = fitter.face.area();
    let row = Rect::from_center_half_size(Vec2::ZERO, area.half_size() - Vec2::new(0.25, 1.1));
    let count = count_along(row.height(), 2.0);
    let pockets: Vec<Rect> = steps(count)
        .map(|step| {
            let centre = Vec2::new(0.0, step * row.half_size().y);
            let size = Vec2::new(row.width(), row.height() / count as f32 - 0.35);
            Rect::from_center_size(centre, size)
        })
        .collect();
    fitter.floor_around(area, &pockets, 0.0, coat);
    for pocket in pockets {
        fitter.recess(pocket, 0.45, coat);
    }
    for side in [-1.0, 1.0] {
        let centre = Vec2::new(0.0, side * (area.half_size().y - 0.55));
        let cap = Rect::from_center_half_size(centre, Vec2::new(area.half_size().x - 0.05, 0.45));
        fitter.block(cap, 0.0, 0.14, 0.08, coat * 1.1);
    }
}

/// The stiffeners of a plate torn loose.
fn shard(fitter: &mut Fitter, coat: Coat) {
    let area = fitter.face.area();
    fitter.floor(area, 0.0, coat);
    let inner = Rect::from_center_half_size(Vec2::ZERO, area.half_size() * 0.92);
    for step in steps(count_along(inner.width(), 1.1)) {
        let x = step * inner.half_size().x;
        let stiffener = [inner.min.y, inner.max.y].map(|y| Vec2::new(x, y));
        fitter.beam(stiffener, 0.12, 0.14, 0.14, coat);
    }
}

/// An arch's span as a bridge: solid edges, cross-braced bays over its hollow inside, two
/// pipes along it, and its number on painted plates at both ends (its piers seldom have room
/// for a point of interest).
fn arch_span_top(fitter: &mut Fitter, coat: Coat) {
    let half = fitter.face.half_size;
    let bearing = 3.0;
    let web = Rect::from_center_half_size(Vec2::ZERO, half - Vec2::new(bearing, 0.7));
    fitter.floor_around(fitter.face.area(), &[web], 0.0, coat);
    fitter.recess(web, 1.7, coat * 0.8);
    fitter.pipe(line_at(web, -0.55), -1.6, 0.3, STEEL);
    fitter.pipe(line_at(web, 0.62), -1.6, 0.2, STEEL);
    let bays = count_along(web.width(), 4.2);
    let step = web.width() / bays as f32;
    for bay in 0..bays {
        let left = web.min.x + bay as f32 * step;
        let right = left + step;
        let (low, high) = (web.min.y, web.max.y);
        let diagonals = [
            [Vec2::new(left, low), Vec2::new(right, high)],
            [Vec2::new(left, high), Vec2::new(right, low)],
        ];
        for (diagonal, top) in diagonals.into_iter().zip([0.08, 0.02]) {
            fitter.beam(diagonal, 0.26, 0.3, top, coat);
        }
        if bay > 0 {
            let frame = [Vec2::new(left, low), Vec2::new(left, high)];
            fitter.beam(frame, 0.46, 0.7, 0.18, coat);
        }
    }
    for side in [-1.0, 1.0] {
        let lip = [-1.0, 1.0].map(|end| Vec2::new(end * web.max.x, side * (half.y - 0.3)));
        fitter.beam(lip, 0.24, 0.22, 0.22, coat);
        let centre = Vec2::new(side * (half.x - bearing / 2.0), 0.0);
        let plate = Rect::from_center_size(centre, Vec2::new(2.2, 3.4));
        fitter.block(plate, 0.0, 0.12, 0.08, FADED_ORANGE);
        let size = 1.5;
        let arch_number = half.x.to_bits() % 99 + 1;
        let corner = centre - Vec2::new(0.625, 0.5) * size;
        number(fitter, arch_number, corner, size, 0.12);
    }
}

#[cfg(test)]
mod tests {
    use rand::SeedableRng;

    use super::super::relief::FITTING_HEIGHT;
    use super::super::{SegmentMeshes, segment_meshes};
    use super::*;

    fn slab(center: Vec3, half_size: Vec3, kind: SlabKind) -> Slab {
        let tilt = Quat::from_rotation_y(0.05) * Quat::from_rotation_x(0.012);
        Slab {
            center,
            half_size,
            rotation: tilt,
            kind,
        }
    }

    /// A deck, `grow` (0..1) of the way from the smallest to the largest, with a rib, and what
    /// else a segment has.
    fn slabs(grow: f32) -> Vec<Slab> {
        let width = 7.5 + 2.5 * grow;
        vec![
            slab(
                Vec3::new(0.0, 0.0, -0.7),
                Vec3::new(2.0 + 22.0 * grow, width, 4.5),
                SlabKind::Girder,
            ),
            slab(
                Vec3::new(2.0 * grow, 0.0, 4.0),
                Vec3::new(0.6, width - 0.1, 1.05),
                SlabKind::Rib,
            ),
            slab(
                Vec3::new(60.0, 0.0, -0.7),
                Vec3::new(0.3 + 2.0 * grow, width / 3.0, 4.5),
                SlabKind::Girder,
            ),
            slab(
                Vec3::new(80.0, 0.0, 9.0),
                Vec3::new(1.2 + 3.0 * grow, 0.2, 1.0 + 4.0 * grow),
                SlabKind::Shard,
            ),
            slab(
                Vec3::new(0.0, 0.0, 10.0),
                Vec3::new(14.0 + 14.0 * grow, 2.75, 1.1),
                SlabKind::ArchSpan,
            ),
        ]
    }

    fn build_all(slabs: Vec<Slab>) -> SegmentMeshes {
        segment_meshes(&MegastructureSegment { slabs })
    }

    /// Fittings keep the sim's outline: inside their slab, or at most `FITTING_HEIGHT` above
    /// its top (a loose plate's: off its broad sides), whatever the slab's size and tilt.
    #[test]
    fn fittings_stay_on_their_slabs() {
        for size in 0..12 {
            for slab in slabs(size as f32 / 11.0) {
                let above = match slab.kind {
                    SlabKind::Shard => Vec3::Y,
                    _ => Vec3::Z,
                };
                let room = slab.half_size + above * FITTING_HEIGHT + Vec3::splat(1e-3);
                let meshes = build_all(vec![slab]);
                let glows = &meshes.glows;
                for mesh in [
                    &meshes.body,
                    &meshes.overhang,
                    &glows.windows,
                    &glows.embers,
                ] {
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

    /// What blocks ships is a whole wall where it crosses the plane: no recess reaches it.
    #[test]
    fn walls_are_whole_at_the_plane() {
        for size in 0..12 {
            for slab in slabs(size as f32 / 11.0) {
                for triangle in build_all(vec![slab]).body.triangles() {
                    let heights = triangle.map(|corner| corner.z);
                    let lowest = heights.into_iter().fold(f32::INFINITY, f32::min);
                    let highest = heights.into_iter().fold(f32::NEG_INFINITY, f32::max);
                    if lowest > 0.0 || highest < 0.0 {
                        continue;
                    }
                    let local =
                        triangle.map(|corner| slab.rotation.inverse() * (corner - slab.center));
                    let is_on_a_side = (0..3).any(|axis| {
                        local
                            .iter()
                            .all(|corner| corner[axis].abs() >= slab.half_size[axis] - 1e-3)
                    });
                    assert!(is_on_a_side, "{:?}: {local:?}", slab.kind);
                }
            }
        }
    }

    /// A deck large enough has a point of interest, unless an arch's span leaves no room; no
    /// segment has more than the most.
    #[test]
    fn segments_have_points_of_interest() {
        for size in 3..12 {
            for has_span in [false, true] {
                let mut slabs = slabs(size as f32 / 11.0);
                slabs.truncate(if has_span { 5 } else { 2 });
                let segment = MegastructureSegment { slabs };
                let mut rng = ChaCha8Rng::seed_from_u64(size);
                let plans = DeckPlans::of(&segment, &mut rng);
                let count = plans
                    .0
                    .iter()
                    .flat_map(|plan| &plan.fields)
                    .filter(|field| matches!(field.fitting, Fitting::PointOfInterest(_)))
                    .count();
                let expected = if has_span { 0 } else { 1 };
                assert!(count >= expected, "none on deck {size}");
                assert!(count <= MAX_POINTS_OF_INTEREST);
            }
        }
    }
}
