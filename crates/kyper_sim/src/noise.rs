//! Noise (PLAN §7.5): loud actions leave a short-lived [`Noise`] where they happen, which
//! AI ships and hunting hazards hear and investigate. Shots, thrust above the exposure
//! threshold, working tractor beams and mining lasers, drills and mining rigs biting into
//! rock, canister depots, synthesizers, warp beacons, explosions and breaking shields make noise, as far as players hear the same
//! sounds ([`NoiseKind::hearing_range`]).
//!
//! Hearing ignores rocks, like the players' ears, but a listener only reacts to a noise
//! whose source it can't see: a heard ship is neither revealed nor drawn, it just draws a
//! search. Only the authoritative instance makes and hears noise; the client plays its
//! sounds from its own state.

use avian2d::prelude::*;
use bevy::prelude::*;

use crate::beam::TractorBeam;
use crate::breakup::{Breakable, Breakup};
use crate::clamp::Clamp;
use crate::drill::DrillConfig;
use crate::explosion::Explosion;
use crate::health::ShieldBroken;
use crate::input::ShipInput;
use crate::item::ItemUse;
use crate::light::{LightConfig, Sight};
use crate::machine::Machine;
use crate::match_loop::MatchState;
use crate::ship::{Propulsion, Ship, ShipInactive};
use crate::ship_end::ShipEnd;
use crate::synthesizer::Synthesizer;
use crate::weapon::{Projectile, Weapons};
use crate::{SimRole, SimSet, SimTick, TICK_HZ, is_authoritative};

/// How long (ticks) a noise stays around to be heard. Longer than an AI pilot takes to
/// think again, so every pilot gets to hear every noise.
pub const NOISE_TICKS: u64 = TICK_HZ as u64;

/// What made a noise. Players hear the same sounds just as far.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoiseKind {
    /// Thrust above [`LightConfig::exposure_thrust`].
    Engine,
    TractorBeam,
    MiningLaser,
    /// A ship's drill or a mining rig at work: the sound that gives a mining operation away.
    Drill,
    /// A canister depot at work.
    Winches,
    /// A synthesizer making substance: the loudest machine there is.
    Synthesis,
    Shot,
    ShieldBreak,
    Explosion,
    /// A ship going dead ([`ShipEnd::Derelict`]).
    ShipBreakdown,
    /// A Guard scout signalling a ship it sees (PLAN §9.4).
    GuardSignal,
    /// Space gathering for a warp: round a ship that uses a warp beacon.
    GatheringSpace,
}

impl NoiseKind {
    /// Distance (m) at which it fades to silence.
    pub const fn hearing_range(self) -> f32 {
        match self {
            NoiseKind::Engine => 40.0,
            NoiseKind::TractorBeam => 30.0,
            NoiseKind::MiningLaser => 35.0,
            NoiseKind::Drill => 55.0,
            NoiseKind::Winches => 40.0,
            NoiseKind::Synthesis => 80.0,
            NoiseKind::Shot => 60.0,
            NoiseKind::ShieldBreak => 50.0,
            NoiseKind::Explosion => 120.0,
            NoiseKind::ShipBreakdown => 60.0,
            // As far as a scout sees, so the ship it signals about hears it.
            NoiseKind::GuardSignal => 60.0,
            NoiseKind::GatheringSpace => 80.0,
        }
    }
}

/// Something loud happened at `position` in tick `tick`.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Noise {
    /// What made it: a ship, a hazard, an explosion. Listeners that see it ignore the noise.
    pub source: Entity,
    pub position: Vec2,
    /// It is heard this far (m).
    pub hearing_range: f32,
    pub tick: u64,
}

/// The noises of the last [`NOISE_TICKS`], oldest first.
#[derive(Resource, Reflect, Debug, Default, Clone)]
#[reflect(Resource)]
pub struct Noises(Vec<Noise>);

impl Noises {
    pub fn make(&mut self, kind: NoiseKind, source: Entity, position: Vec2, tick: SimTick) {
        self.0.push(Noise {
            source,
            position,
            hearing_range: kind.hearing_range(),
            tick: tick.0,
        });
    }

    /// The nearest noise made in `ticks` that `listener` at `position` hears and can't see
    /// the source of.
    pub fn heard(
        &self,
        listener: Entity,
        position: Vec2,
        sight: &Sight,
        ticks: std::ops::Range<u64>,
    ) -> Option<&Noise> {
        self.heard_where(listener, position, sight, ticks, |_| true)
    }

    /// Like [`Noises::heard`], of the noises whose source `listens_to` accepts.
    pub fn heard_where(
        &self,
        listener: Entity,
        position: Vec2,
        sight: &Sight,
        ticks: std::ops::Range<u64>,
        listens_to: impl Fn(Entity) -> bool,
    ) -> Option<&Noise> {
        self.0
            .iter()
            .filter(|noise| {
                ticks.contains(&noise.tick)
                    && noise.source != listener
                    && listens_to(noise.source)
                    && noise.position.distance(position) <= noise.hearing_range
                    && !sight.visible.contains(&noise.source)
            })
            .min_by(|a, b| {
                a.position
                    .distance(position)
                    .total_cmp(&b.position.distance(position))
            })
    }

    /// What a listener that listens every tick hears in tick `tick`: the noises of the
    /// tick before, which are all made by then.
    pub fn heard_last_tick(
        &self,
        listener: Entity,
        position: Vec2,
        sight: &Sight,
        tick: SimTick,
    ) -> Option<&Noise> {
        self.heard(listener, position, sight, tick.0.saturating_sub(1)..tick.0)
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<Noises>()
        .init_resource::<Noises>()
        // After the transports moved their passengers, so noises are made where things ended up.
        .add_systems(
            FixedUpdate,
            make_noises
                .in_set(SimSet::Gameplay)
                .after(crate::docking::carry_callers)
                .run_if(is_authoritative),
        )
        // Ticks restart with every match.
        .add_systems(OnExit(MatchState::Running), |mut noises: ResMut<Noises>| {
            noises.0.clear()
        })
        .add_observer(shot_noise)
        .add_observer(explosion_noise)
        .add_observer(transport_end_noise)
        .add_observer(ship_end_noise);
}

/// Noises of ongoing actions (hard thrust, beams) and breaking shields; drops old ones.
pub(crate) fn make_noises(
    tick: Res<SimTick>,
    light_config: Res<LightConfig>,
    drill_config: Res<DrillConfig>,
    mut noises: ResMut<Noises>,
    mut broken: MessageReader<ShieldBroken>,
    ships: Query<
        (
            Entity,
            &Position,
            &Propulsion,
            &ShipInput,
            &Weapons,
            &Clamp,
            &ItemUse,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
    machines: Query<(Entity, &Position, &Machine, Option<&Synthesizer>)>,
    beams: Query<(Entity, &Position, &TractorBeam), Without<ShipInactive>>,
    positions: Query<&Position>,
) {
    noises.0.retain(|noise| tick.0 < noise.tick + NOISE_TICKS);
    for (ship, position, propulsion, input, weapons, clamp, item_use) in &ships {
        if propulsion.linear.length() > light_config.exposure_thrust {
            noises.make(NoiseKind::Engine, ship, position.0, *tick);
        }
        if weapons.fires_mining_laser(input) {
            noises.make(NoiseKind::MiningLaser, ship, position.0, *tick);
        }
        if clamp.drill().bites(tick.0, &drill_config) {
            noises.make(NoiseKind::Drill, ship, position.0, *tick);
        }
        if item_use.gathers_space() {
            noises.make(NoiseKind::GatheringSpace, ship, position.0, *tick);
        }
    }
    for (entity, position, machine, synthesizer) in &machines {
        if let Some(noise) = machine.noise(synthesizer) {
            noises.make(noise, entity, position.0, *tick);
        }
    }
    for (holder, position, beam) in &beams {
        match beam {
            TractorBeam::Searching { .. } | TractorBeam::Attached { .. } => {
                noises.make(NoiseKind::TractorBeam, holder, position.0, *tick);
            }
            TractorBeam::Idle | TractorBeam::Broken => {}
        }
    }
    for event in broken.read() {
        if let Ok(position) = positions.get(event.entity) {
            noises.make(NoiseKind::ShieldBreak, event.entity, position.0, *tick);
        }
    }
}

/// An observer, so shots that hit on their first tick, and are gone by `make_noises`, are
/// heard too.
fn shot_noise(
    add: On<Add<Projectile>>,
    role: Res<SimRole>,
    tick: Res<SimTick>,
    mut noises: ResMut<Noises>,
    projectiles: Query<(&Projectile, &Position)>,
) {
    if let (true, Ok((projectile, position))) =
        (role.is_authoritative(), projectiles.get(add.entity))
    {
        noises.make(NoiseKind::Shot, projectile.shooter, position.0, *tick);
    }
}

fn explosion_noise(
    add: On<Add<Explosion>>,
    role: Res<SimRole>,
    tick: Res<SimTick>,
    mut noises: ResMut<Noises>,
    explosions: Query<&Position>,
) {
    if let (true, Ok(position)) = (role.is_authoritative(), explosions.get(add.entity)) {
        noises.make(NoiseKind::Explosion, add.entity, position.0, *tick);
    }
}

/// A transport shot down explodes; other break-ups are only heard by players.
fn transport_end_noise(
    add: On<Add<Breakup>>,
    role: Res<SimRole>,
    tick: Res<SimTick>,
    mut noises: ResMut<Noises>,
    breakups: Query<(&Breakup, &Position)>,
) {
    if let (true, Ok((breakup, position))) = (role.is_authoritative(), breakups.get(add.entity))
        && breakup.of == Breakable::Transport
    {
        noises.make(NoiseKind::Explosion, add.entity, position.0, *tick);
    }
}

/// On every insert, not just the first: a ship aboard a transport can still be shot down.
fn ship_end_noise(
    add: On<Insert<ShipInactive>>,
    role: Res<SimRole>,
    tick: Res<SimTick>,
    mut noises: ResMut<Noises>,
    ships: Query<&ShipInactive>,
) {
    let (true, Ok(&inactive)) = (role.is_authoritative(), ships.get(add.entity)) else {
        return;
    };
    match inactive {
        ShipInactive::Destroyed { at, end, .. } => {
            let kind = match end {
                ShipEnd::Explosion => NoiseKind::Explosion,
                ShipEnd::Derelict => NoiseKind::ShipBreakdown,
            };
            noises.make(kind, add.entity, at, *tick);
        }
        ShipInactive::Aboard | ShipInactive::Extracted { .. } => {}
    }
}
