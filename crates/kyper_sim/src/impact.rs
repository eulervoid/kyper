//! Impact damage: hard contacts hurt everything with `Health` (PLAN §3.3).
//!
//! A game rule on top of the physics: damage grows with the closing speed and with the
//! mass of the *other* body, whatever the target weighs. Physically a light ship takes the
//! same velocity change from any rock heavier than itself, so pebbles and boulders would
//! hurt alike; here a thrown boulder hits much harder than a pebble, and flying into a
//! still rock hurts exactly as much as being hit by it at the same speed.
//!
//! A ship's bow changes the hits that land on it, head on: a ram bow takes a share of the
//! damage and deals more to what it hits ([`BowImpact`]).

use avian2d::prelude::*;
use bevy::{ecs::query::QueryData, prelude::*};

use crate::SimTick;
use crate::beam::ThrownBy;
use crate::fitting::Bow;
use crate::health::{ClosedIn, Damage, DamageKind, Health, HitArea};
use crate::pickup::Pickup;
use crate::ship_stats::ShipStats;

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct ImpactConfig {
    /// Closing speed (m/s) that contacts absorb without damage: slow bumps, resting
    /// contact and drifting rocks.
    pub threshold: f32,
    /// Damage per m/s of closing speed above the threshold, when hit by a body of
    /// `reference_mass`.
    pub damage: f32,
    /// Mass (kg) at which the mass factor is 1. Damage scales with the square root of the
    /// other body's mass relative to this.
    pub reference_mass: f32,
    /// Cap on the mass factor; also used for kinematic bodies, which have no finite mass.
    pub max_mass_factor: f32,
    /// A hit lands on a ship's bow, head on, when its contact point lies in the bow and the
    /// contact normal (out of the ship) is at least this close to the ship's forward (the
    /// cosine of the widest angle between them). Others count as hits on its sides.
    pub head_on: f32,
    pub ram_bow: BowImpact,
}

/// How a bow changes the hits that land on it head on.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct BowImpact {
    /// Factor on the damage the ship takes.
    pub taken: f32,
    /// Factor on the damage what it hits takes.
    pub dealt: f32,
}

impl BowImpact {
    /// A hit like any other.
    pub const PLAIN: BowImpact = BowImpact {
        taken: 1.0,
        dealt: 1.0,
    };
}

impl Default for ImpactConfig {
    fn default() -> Self {
        Self {
            threshold: 10.0,
            damage: 22.0,
            reference_mass: 10_000.0,
            max_mass_factor: 4.0,
            head_on: 0.5,
            // Ramming a still medium ship at 20 m/s deals it about 110 (more than a full
            // shield, which the breaking hit can't carry over to the parts) and costs the
            // rammer about 14.
            ram_bow: BowImpact {
                taken: 0.25,
                dealt: 2.0,
            },
        }
    }
}

impl ImpactConfig {
    /// Damage dealt by a body of `other_mass` (kg, infinite for kinematic bodies)
    /// approaching at `closing_speed` (m/s).
    pub fn damage(&self, closing_speed: f32, other_mass: f32) -> f32 {
        let mass_factor = (other_mass / self.reference_mass)
            .sqrt()
            .min(self.max_mass_factor);
        (closing_speed - self.threshold).max(0.0) * self.damage * mass_factor
    }

    pub fn bow_impact(&self, bow: Bow) -> BowImpact {
        match bow {
            Bow::Basic | Bow::Scanner | Bow::Salvage => BowImpact::PLAIN,
            Bow::Ram => self.ram_bow,
        }
    }
}

/// A ship's ram bow hit something head on, hard enough to hurt: what the client shows
/// and plays a ram's hit by.
#[derive(Message, Clone, Copy, Debug)]
pub struct Rammed {
    pub rammer: Entity,
    pub target: Entity,
    /// World space.
    pub point: Vec2,
    /// Into the target.
    pub direction: Vec2,
    /// m/s.
    pub closing_speed: f32,
}

/// A body's velocity right before the current physics step. Only valid within the tick
/// (written and read around the step), so it is neither networked nor rolled back.
/// Required by every [`RigidBody`].
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct PreStepVelocity {
    pub linear: Vec2,
    pub angular: f32,
}

impl PreStepVelocity {
    /// Velocity of the point at `offset` from the centre of mass.
    fn at(&self, offset: Vec2) -> Vec2 {
        self.linear + self.angular * offset.perp()
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<ImpactConfig>()
        .init_resource::<ImpactConfig>()
        .add_message::<Rammed>()
        .register_required_components::<RigidBody, PreStepVelocity>()
        .add_systems(
            FixedPostUpdate,
            record_pre_step_velocity.in_set(PhysicsSystems::First),
        )
        .add_systems(FixedPostUpdate, impact_damage.in_set(PhysicsSystems::Last));
}

fn record_pre_step_velocity(
    mut bodies: Query<(&LinearVelocity, &AngularVelocity, &mut PreStepVelocity)>,
) {
    for (linear, angular, mut before) in &mut bodies {
        *before = PreStepVelocity {
            linear: linear.0,
            angular: angular.0,
        };
    }
}

/// Every contact the solver pushed apart in the step that just ran damages the bodies
/// with `Health` on both sides, by [`ImpactConfig::damage`].
///
/// The closing speed comes from the velocities before the step, at the contact point and
/// along its normal. Avian's contact impulses aren't used for the amount: they overstate
/// the real impulse about twofold. Its `ContactPoint::normal_speed` isn't used either:
/// contact recycling keeps it from the step the manifold was computed in, so a resting
/// contact right after a hit would keep reporting the hit's speed. A non-zero impulse
/// only tells that the contact really touched, as opposed to a speculative contact the
/// bodies don't reach this step.
///
/// A body and the beam holder towing it (or that just threw it) don't hurt each other: the
/// beam yanks light catches into the holder, and reeling in is no attack.
///
/// Pickups neither deal nor take impact damage: spilled substances fly off fast, and every
/// hit near a substance knocks more loose, which would feed itself.
///
/// A hit on a ship's bow, head on, is scaled by the bow's [`BowImpact`] on both sides: what
/// the ship takes, and what it deals to the other body. A ram bow's sends [`Rammed`].
fn impact_damage(
    config: Res<ImpactConfig>,
    tick: Res<SimTick>,
    collisions: Collisions,
    bodies: Query<ImpactBody, Without<Pickup>>,
    mut damage: MessageWriter<Damage>,
    mut rammed: MessageWriter<Rammed>,
) {
    for pair in collisions.iter() {
        let (Some(entity1), Some(entity2)) = (pair.body1, pair.body2) else {
            continue;
        };
        let Ok([body1, body2]) = bodies.get_many([entity1, entity2]) else {
            continue;
        };
        if !body1.health && !body2.health {
            continue;
        }
        if body1.is_thrown_by(&body2, *tick) || body2.is_thrown_by(&body1, *tick) {
            continue;
        }
        // The hardest point of contact. Normals point from the first body to the second.
        let hardest = pair
            .manifolds
            .iter()
            .flat_map(|manifold| {
                manifold
                    .points
                    .iter()
                    .map(move |point| (manifold.normal, point))
            })
            .filter(|(_, point)| point.normal_impulse > 0.0)
            .map(|(normal, point)| {
                let closing = (body1.velocity.at(point.anchor1) - body2.velocity.at(point.anchor2))
                    .dot(normal);
                (closing, normal, point)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0));
        let Some((closing_speed, normal, contact)) = hardest else {
            continue;
        };
        if closing_speed <= config.threshold {
            continue;
        }
        // Each side is hit from the other's side of the contact, and its bow faces the
        // other's way.
        let bows = [
            body1.bow_hit(contact.anchor1, normal, &config),
            body2.bow_hit(contact.anchor2, -normal, &config),
        ];
        let closed_in_by = [
            body1.velocity.at(contact.anchor1).dot(normal),
            body2.velocity.at(contact.anchor2).dot(-normal),
        ];
        for (side, (target, other, direction)) in
            [(&body1, &body2, -normal), (&body2, &body1, normal)]
                .into_iter()
                .enumerate()
        {
            let other_bow = bows[1 - side];
            if other_bow == Some(Bow::Ram) {
                rammed.write(Rammed {
                    rammer: other.entity,
                    target: target.entity,
                    point: contact.point,
                    direction,
                    closing_speed,
                });
            }
            if !target.health {
                continue;
            }
            let [taken, dealt] = [bows[side], other_bow]
                .map(|bow| bow.map_or(BowImpact::PLAIN, |bow| config.bow_impact(bow)));
            let closed_in = if closed_in_by[1 - side] >= closed_in_by[side] {
                ClosedIn::Source
            } else {
                ClosedIn::Target
            };
            damage.write(Damage {
                target: target.entity,
                amount: config.damage(closing_speed, other.mass()) * taken.taken * dealt.dealt,
                kind: DamageKind::Collision { closed_in },
                point: contact.point,
                direction,
                area: HitArea::Point,
                source: Some(other.credited(*tick)),
            });
        }
    }
}

#[derive(QueryData)]
struct ImpactBody {
    entity: Entity,
    body: &'static RigidBody,
    mass: &'static ComputedMass,
    velocity: &'static PreStepVelocity,
    health: Has<Health>,
    thrown_by: Option<&'static ThrownBy>,
    ship: Option<(&'static ShipStats, &'static Rotation)>,
}

impl ImpactBodyItem<'_, '_> {
    /// Kinematic bodies don't yield to anything: infinitely heavy.
    fn mass(&self) -> f32 {
        if self.body.is_dynamic() {
            self.mass.value()
        } else {
            f32::INFINITY
        }
    }

    /// The bow a contact lands on head on, if this is a ship and it does: `anchor` is the
    /// contact point from the centre of mass, `outward` the contact normal out of the
    /// body, both in world space.
    fn bow_hit(&self, anchor: Vec2, outward: Vec2, config: &ImpactConfig) -> Option<Bow> {
        let (stats, rotation) = self.ship?;
        let (bow, placed) = stats.bow()?;
        let local_point = stats.center_of_mass + rotation.inverse() * anchor;
        let local_outward = rotation.inverse() * outward;
        let in_bow = local_point.y >= placed.centre.y - placed.size.y / 2.0;
        (in_bow && local_outward.y >= config.head_on).then_some(bow)
    }

    fn is_thrown_by(&self, holder: &Self, tick: SimTick) -> bool {
        self.thrown_by
            .is_some_and(|thrown_by| thrown_by.is_active(tick) && thrown_by.holder == holder.entity)
    }

    /// Who a hit by this body is credited to: the beam holder that towed or just threw it.
    fn credited(&self, tick: SimTick) -> Entity {
        self.thrown_by
            .filter(|thrown_by| thrown_by.is_active(tick))
            .map_or(self.entity, |thrown_by| thrown_by.holder)
    }
}
