//! Welds: a body (canister, sentry) fixed onto an asteroid with a `FixedJoint`.
//!
//! The [`Weld`] is part of the body's state, so it replicates with it. The joint entity
//! is derived from it on every instance ([`sync_weld_joints`]), which gives network
//! clients the same weld as the server: towing the rock carries the body along, and a
//! weld pulled too hard breaks in prediction too.

use avian2d::prelude::*;
use bevy::{ecs::entity::MapEntities, prelude::*};
use serde::{Deserialize, Serialize};

use crate::SimSet;
use crate::canister::Canister;
use crate::sentry::Sentry;

/// The asteroid a body is welded onto, and the weld frame in the asteroid's space.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Weld {
    pub asteroid: Entity,
    /// The body's position in the asteroid's space.
    pub anchor: Vec2,
    /// The body's rotation (rad) relative to the asteroid.
    pub angle: f32,
}

impl Weld {
    /// A weld onto `asteroid` that holds the body in its current pose.
    pub fn new(asteroid: Entity, rock: Isometry2d, body: Isometry2d) -> Self {
        let frame = rock.inverse() * body;
        Self { asteroid, anchor: frame.translation, angle: frame.rotation.as_radians() }
    }

    fn frame(&self) -> Isometry2d {
        Isometry2d::new(self.anchor, Rot2::radians(self.angle))
    }
}

impl MapEntities for Weld {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        self.asteroid = mapper.get_mapped(self.asteroid);
    }
}

/// On a weld's joint entity: the welded body. Local to each instance, never replicated.
#[derive(Component, Debug)]
#[relationship(relationship_target = WeldJoint)]
pub struct WeldJointOf(pub Entity);

/// On a welded body: its joint entity, despawned with the body.
#[derive(Component, Debug)]
#[relationship_target(relationship = WeldJointOf, linked_spawn)]
pub struct WeldJoint(Entity);

impl WeldJoint {
    pub fn joint(&self) -> Entity {
        self.0
    }
}

/// A body whose state says whether (and where) it is welded.
pub trait Welded: Component {
    fn weld(&self) -> Option<&Weld>;
}

pub(crate) fn plugin(app: &mut App) {
    // After gameplay decided this tick's welds and breaks, before physics steps.
    app.add_systems(
        FixedUpdate,
        (sync_weld_joints::<Canister>, sync_weld_joints::<Sentry>).after(SimSet::Gameplay),
    );
}

/// Spawns the joint of each welded body and despawns the joint of each released one.
/// Waits for both bodies to have physics, which on a network client arrive with
/// replication.
fn sync_weld_joints<T: Welded>(
    mut commands: Commands,
    bodies: Query<(Entity, &T, Option<&WeldJoint>), With<RigidBody>>,
    rigid_bodies: Query<(), With<RigidBody>>,
) {
    for (body, welded, joint) in &bodies {
        match (welded.weld(), joint) {
            (Some(weld), None) if rigid_bodies.contains(weld.asteroid) => {
                commands.spawn((
                    Name::new("Weld"),
                    WeldJointOf(body),
                    FixedJoint::new(weld.asteroid, body).with_local_frame1(weld.frame()),
                    JointForces::new(),
                    JointCollisionDisabled,
                ));
            }
            (None, Some(joint)) => commands.entity(joint.joint()).despawn(),
            (Some(_), _) | (None, None) => {}
        }
    }
}
