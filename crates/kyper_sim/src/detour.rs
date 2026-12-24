//! Flying round what is in the way, for small drones: probes ([`crate::probe`]) and tugs
//! ([`crate::tug`]).

use avian2d::prelude::*;
use bevy::prelude::*;

/// Which way to fly to get `towards` a goal from `here`: straight if nothing solid is in the way
/// of `shape` for `lookahead` (m), or else at the smallest angle to either side that is clear, on
/// the side it is already moving towards (`velocity`). `None` with no way clear.
#[expect(clippy::too_many_arguments)]
pub(crate) fn clear_direction(
    spatial: &SpatialQuery,
    drone: Entity,
    shape: &Collider,
    here: Vec2,
    towards: Dir2,
    lookahead: f32,
    velocity: Vec2,
    is_solid: impl Fn(Entity) -> bool,
) -> Option<Dir2> {
    const ANGLES: [f32; 7] = [0.0, 0.35, 0.7, 1.05, 1.4, 1.75, 2.1];
    let filter = SpatialQueryFilter::from_excluded_entities([drone]);
    let cast = ShapeCastConfig {
        max_distance: lookahead,
        ignore_origin_penetration: true,
        ..default()
    };
    let clear = |direction: Dir2| {
        spatial
            .cast_shape_predicate(
                shape,
                here,
                Rotation::IDENTITY,
                direction,
                &cast,
                &filter,
                &is_solid,
            )
            .is_none()
    };
    ANGLES.iter().find_map(|&angle| {
        let sides = [angle, -angle].map(|angle| Rot2::radians(angle) * towards);
        // The side it already moves towards first, so it doesn't dither.
        let [first, second] = if sides[0].dot(velocity) >= sides[1].dot(velocity) {
            sides
        } else {
            [sides[1], sides[0]]
        };
        [first, second].into_iter().find(|&side| clear(side))
    })
}
