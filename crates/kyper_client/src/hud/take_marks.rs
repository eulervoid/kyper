//! Marks in the world for what the take button takes (PLAN §6.9), drawn as hairlines like
//! the rest of a technical drawing, each view its own player's only:
//!
//! - **The offered pickup**, the one the next press takes, in a bright double ring with
//!   ticks. The ring closes in on it whenever the choice moves to another one.
//! - **Other pickups** the ship could take now, in a faint ring.
//! - **The reach**, a dim dotted circle at `take_radius`, while an item, weapon or module
//!   is close by.
//!
//! What they mark comes from [`InventoryWorld`], as does what the press does. While a
//! keyboard player's beam tows something, the key reels in, so nothing is marked.

use std::f32::consts::TAU;

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::GameState;
use crate::bindings::ShipBindings;
use crate::camera::PlayerView;
use crate::input::{ControlledShip, InventoryWorld};
use crate::render::{BEAM_Z, PlaneMarkGizmos};
use crate::ui::colors;

/// The reach shows fully while a thing is this close (m) past it, and fades out with the
/// thing's distance up to the second.
const NEAR_REACH: [f32; 2] = [2.0, 5.0];
/// It also takes this long (s) to fade in or out, for things that come into or drop out of
/// sight, or are taken.
const REACH_FADE_SECS: f32 = 0.35;
const REACH_ALPHA: f32 = 0.4;
/// The circle is this many dots, each this long (m).
const REACH_DOTS: usize = 72;
const REACH_DOT_LENGTH: f32 = 0.09;

/// The radii (m) of the offered pickup's double ring, just clear of a pickup's bracket, and
/// how far its ticks reach out from it.
const OFFER_RINGS: [f32; 2] = [0.95, 1.02];
const OFFER_TICK_LENGTH: f32 = 0.3;
/// In multiples of [`colors::HUD_HIGHLIGHT`]: it stands out over lit rocks too.
const OFFER_BRIGHTNESS: f32 = 3.0;
/// The ring starts this many times as big and closes in over this time (s).
const CLOSE_IN_SCALE: f32 = 2.2;
const CLOSE_IN_SECS: f32 = 0.18;

const TAKEABLE_RING: f32 = 0.85;
const TAKEABLE_ALPHA: f32 = 0.35;

pub(super) fn plugin(app: &mut App) {
    // After the camera has followed its ship, so the marks stay put on the world as it moves.
    app.add_systems(
        PostUpdate,
        (draw_take_marks::<0>, draw_take_marks::<1>)
            .after(crate::camera::follow_target)
            .run_if(in_state(GameState::Match)),
    );
}

/// The pickup a view marks as the next to be taken, and since when (s, elapsed).
#[derive(Clone, Copy)]
struct Offered {
    pickup: Entity,
    since_secs: f32,
}

/// What a view's marks carry over from frame to frame.
#[derive(Default)]
struct TakeMarks {
    /// How strongly the reach shows (0..1), eased.
    reach_shown: f32,
    offered: Option<Offered>,
}

/// How strongly the reach shows for a thing `past_reach` (m) beyond it.
fn reach_strength(past_reach: f32) -> f32 {
    let [full, none] = NEAR_REACH;
    ((none - past_reach) / (none - full)).clamp(0.0, 1.0)
}

/// How many times its size the offered pickup's ring is, `secs` after the choice fell on it.
fn close_in_scale(secs: f32) -> f32 {
    let left = 1.0 - (secs / CLOSE_IN_SECS).clamp(0.0, 1.0);
    1.0 + (CLOSE_IN_SCALE - 1.0) * left * left
}

fn draw_take_marks<const VIEW: usize>(
    mut gizmos: Gizmos<PlaneMarkGizmos<VIEW>>,
    mut marks: Local<TakeMarks>,
    time: Res<Time>,
    inventory: InventoryWorld,
    views: Query<&PlayerView>,
    controllers: Query<(&ShipBindings, &ControlledShip)>,
    ships: Query<(&GlobalTransform, &Hold, &TractorBeam, &Clamp), Without<ShipInactive>>,
) {
    let player = views
        .iter()
        .find(|view| view.index == VIEW)
        .and_then(|view| {
            let (bindings, _) = controllers
                .iter()
                .find(|(_, controlled)| controlled.0 == view.ship)?;
            Some((bindings.take_button(), ships.get(view.ship).ok()?))
        });
    let Some((take_button, (ship_transform, hold, beam, clamp))) = player else {
        *marks = TakeMarks::default();
        return;
    };
    let ship = ship_transform.translation().truncate();
    let radius = inventory.take_radius();
    let button_takes = inventory.take_button_takes(take_button, ship, beam, hold, clamp);

    let reach_wanted = if button_takes {
        inventory
            .things_in_sight(ship, radius + NEAR_REACH[1])
            .map(|thing| reach_strength(thing.distance(ship) - radius))
            .fold(0.0, f32::max)
    } else {
        0.0
    };
    let fade_step = time.delta_secs() / REACH_FADE_SECS;
    marks.reach_shown += (reach_wanted - marks.reach_shown).clamp(-fade_step, fade_step);
    if marks.reach_shown > 0.0 {
        let color = colors::HUD_HIGHLIGHT.with_alpha(REACH_ALPHA * marks.reach_shown);
        for dot in 0..REACH_DOTS {
            let outwards = Vec2::from_angle(dot as f32 / REACH_DOTS as f32 * TAU);
            let centre = ship + outwards * radius;
            let half = outwards.perp() * REACH_DOT_LENGTH * 0.5;
            gizmos.line(
                (centre - half).extend(BEAM_Z),
                (centre + half).extend(BEAM_Z),
                color,
            );
        }
    }

    let offer = inventory.take_offer(take_button, ship, beam, hold, clamp);
    let now = time.elapsed_secs();
    marks.offered = offer.map(|pickup| match marks.offered {
        Some(offered) if offered.pickup == pickup => offered,
        Some(_) | None => Offered {
            pickup,
            since_secs: now,
        },
    });
    let Some(offered) = marks.offered else {
        return;
    };
    for (pickup, _, position) in inventory.takeable(ship, beam, hold) {
        let centre = Isometry3d::from_translation(position.extend(BEAM_Z));
        if pickup != offered.pickup {
            let color = colors::HUD_HIGHLIGHT.with_alpha(TAKEABLE_ALPHA);
            gizmos.circle(centre, TAKEABLE_RING, color);
            continue;
        }
        let color = colors::HUD_HIGHLIGHT.to_linear() * OFFER_BRIGHTNESS;
        let color = color.with_alpha(1.0);
        let scale = close_in_scale(now - offered.since_secs);
        for ring in OFFER_RINGS {
            gizmos.circle(centre, ring * scale, color).resolution(48);
        }
        for outwards in [Vec2::X, Vec2::Y, Vec2::NEG_X, Vec2::NEG_Y] {
            let start = position + outwards * OFFER_RINGS[1] * scale;
            let end = start + outwards * OFFER_TICK_LENGTH;
            gizmos.line(start.extend(BEAM_Z), end.extend(BEAM_Z), color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reach_fades_with_the_distance_of_the_nearest_thing() {
        assert_eq!(reach_strength(-3.0), 1.0, "in reach");
        assert_eq!(reach_strength(NEAR_REACH[0]), 1.0);
        assert!((0.4..0.6).contains(&reach_strength(3.5)));
        assert_eq!(reach_strength(NEAR_REACH[1]), 0.0);
    }

    #[test]
    fn the_ring_closes_in_on_a_new_offer() {
        assert_eq!(close_in_scale(0.0), CLOSE_IN_SCALE);
        assert!(close_in_scale(CLOSE_IN_SECS * 0.5) < CLOSE_IN_SCALE);
        assert_eq!(close_in_scale(CLOSE_IN_SECS * 2.0), 1.0);
    }
}
