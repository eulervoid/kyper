//! Steering shared by the AI pilots and the Guards: seek a point, round the rocks ahead and
//! clear of mines.

use avian2d::prelude::*;
use bevy::prelude::*;

/// `thrust` adjusted to steer a ship at `here` round the first rock (`is_rock`) ahead on
/// its course: sideways, harder the closer it is.
pub(crate) fn steer_around_rocks(
    spatial: &SpatialQuery,
    ship: Entity,
    here: Vec2,
    velocity: Vec2,
    thrust: Vec2,
    is_rock: impl Fn(Entity) -> bool,
) -> Vec2 {
    let Ok(direction) = Dir2::new(velocity) else {
        return thrust;
    };
    let look_ahead = 5.0 + velocity.length() * 1.2;
    let filter = SpatialQueryFilter::from_excluded_entities([ship]);
    let Some(hit) =
        spatial.cast_ray_predicate(here, direction, look_ahead, true, &filter, &is_rock)
    else {
        return thrust;
    };
    let urgency = 1.0 - hit.distance / look_ahead;
    let side = if direction.perp().dot(hit.normal) >= 0.0 {
        1.0
    } else {
        -1.0
    };
    (thrust + direction.perp() * side * urgency * 1.5 + hit.normal * urgency).clamp_length_max(1.0)
}

/// `thrust` adjusted to keep a ship at `here` out of the `keep_out` radius around a mine:
/// straight away from it once inside, sideways if the course leads too close.
pub(crate) fn avoid_mine(
    here: Vec2,
    velocity: Vec2,
    thrust: Vec2,
    mine: Vec2,
    keep_out: f32,
) -> Vec2 {
    let from_mine = here - mine;
    if from_mine.length() < keep_out {
        return from_mine.normalize_or(Vec2::X);
    }
    let Ok(direction) = Dir2::new(velocity) else {
        return thrust;
    };
    let look_ahead = 5.0 + velocity.length() * 1.2;
    let ahead = (mine - here).dot(*direction);
    if ahead <= 0.0 || ahead > look_ahead {
        return thrust;
    }
    // Where the course passes the mine, seen from the mine.
    let miss = here + *direction * ahead - mine;
    if miss.length() >= keep_out {
        return thrust;
    }
    let side = Dir2::new(miss).map_or(direction.perp(), |side| *side);
    let urgency = 1.0 - ahead / look_ahead;
    (thrust + side * urgency * 2.0 - *direction * urgency).clamp_length_max(1.0)
}

/// Thrust (length <= 1) towards `target`, aiming for `speed` and slowing down within
/// `arrival_radius`.
pub(crate) fn seek(
    here: Vec2,
    velocity: Vec2,
    target: Vec2,
    speed: f32,
    arrival_radius: f32,
) -> Vec2 {
    let offset = target - here;
    let distance = offset.length();
    let desired_speed = if arrival_radius > 0.0 {
        speed * (distance / arrival_radius).min(1.0)
    } else {
        speed
    };
    let desired = offset.normalize_or_zero() * desired_speed;
    ((desired - velocity) * 0.25).clamp_length_max(1.0)
}
