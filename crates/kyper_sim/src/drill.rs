//! Drilling (`docs/PLAN.md` §6.2): a ship clamped onto a rock ([`crate::clamp`]) mines it with
//! its own drill.
//!
//! Once the arms grip a rock with substances and the hold has room, the bit runs out and bites
//! in, then drills units into the hold until it is full. Then the bit pulls back and the ship
//! stays clamped on.
//!
//! How fast it drills goes by the kind of substance ([`DrillConfig::rate`]); a rig
//! ([`crate::rig`]) is slower by a factor. Together they get no more out of a rock than it
//! yields ([`SubstanceDeposit::richness`]): past that, each gets its share ([`drill_deposits`]).
//!
//! Drilling is loud ([`crate::noise`]) and exposes the ship, so it is the moment rivals and
//! hazards come for it.

use bevy::{ecs::entity::EntityHashMap, prelude::*};
use serde::{Deserialize, Serialize};

use crate::clamp::Clamp;
use crate::hold::{Hold, HoldConfig};
use crate::machine::{Machine, MachineKind};
use crate::rig::{Rig, RigConfig};
use crate::ship::{Ship, ShipInactive};
use crate::substance::{DepositKind, HiddenVein, SubstanceDeposit, Substances};
use crate::tally::Tally;
use crate::{SimSet, SimTick, TICK_HZ, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct DrillConfig {
    /// How long (ticks) the bit takes to run out and bite in, before the first unit.
    pub spin_up_ticks: u32,
    /// Units a second a ship drills out of a rock with substances of each kind that yields enough.
    pub brack_rate: f32,
    pub halcene_rate: f32,
    pub morvane_rate: f32,
    /// How long (ticks) the bit takes to pull back.
    pub retract_ticks: u32,
}

impl Default for DrillConfig {
    fn default() -> Self {
        Self {
            spin_up_ticks: 64,
            brack_rate: 1.1,
            halcene_rate: 0.3,
            morvane_rate: 0.12,
            retract_ticks: 24,
        }
    }
}

impl DrillConfig {
    /// Units a second a ship drills of `kind`.
    pub fn rate(&self, kind: DepositKind) -> f32 {
        match kind {
            DepositKind::Brack => self.brack_rate,
            DepositKind::Halcene => self.halcene_rate,
            DepositKind::Morvane => self.morvane_rate,
        }
    }
}

/// How much of the next unit (0..1) a ship or a rig has drilled. Only the authority
/// drills, so only it keeps this.
#[derive(Component, Reflect, Debug, Default, Clone, Copy, PartialEq)]
#[reflect(Component)]
pub struct UnitProgress(f32);

impl UnitProgress {
    /// Drills `units` more; returns the whole ones that are out.
    fn advance(&mut self, units: f32) -> u32 {
        self.0 += units;
        let whole = self.0.floor();
        self.0 -= whole;
        whole as u32
    }
}

/// What the drill of a clamped ship does.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Drill {
    /// The bit is in the nose: the ship is just clamped on.
    Idle,
    /// The bit runs out since `since_tick`, bites in for `spin_up_ticks`, then drills.
    Drilling { since_tick: u64 },
    /// The bit pulls back until `until_tick`.
    Retracting {
        until_tick: u64,
        then: AfterRetracting,
    },
}

/// What a clamped ship does once its bit is back in the nose.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AfterRetracting {
    /// The hold is full: the pilot decides when to let go.
    StayClamped,
    /// The pilot pressed the button.
    LetGo,
}

impl Drill {
    /// Whether it drills at `tick`: running and spun up. That is when it is loud and gives
    /// the ship away.
    pub fn bites(&self, tick: u64, config: &DrillConfig) -> bool {
        match *self {
            Drill::Drilling { since_tick } => {
                tick.saturating_sub(since_tick) >= config.spin_up_ticks as u64
            }
            Drill::Idle | Drill::Retracting { .. } => false,
        }
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<DrillConfig>()
        .register_type::<UnitProgress>()
        .init_resource::<DrillConfig>()
        .add_systems(
            FixedUpdate,
            // Before the clamps run on, so a drill stops in the tick that fills the hold.
            (open_drilled_veins, drill_deposits)
                .chain()
                .in_set(SimSet::Control)
                .after(crate::clamp::press_clamps)
                .before(crate::clamp::run_clamps)
                .run_if(is_authoritative),
        );
}

/// Whether a drill has anything to do: substances in the rock, and room for them (or a hold
/// that isn't known).
pub(crate) fn can_drill(
    deposit: Option<&SubstanceDeposit>,
    hold: Option<&Hold>,
    hold_config: &HoldConfig,
) -> bool {
    deposit.is_some() && hold.is_none_or(|hold| hold.room_for_substances(hold_config) > 0)
}

/// A drill that bites into a rock lays its hidden vein bare. (A ship's only starts in one its
/// prospectors found: to any other the rock is bare.)
fn open_drilled_veins(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<DrillConfig>,
    clamps: Query<&Clamp, Without<ShipInactive>>,
    rigs: Query<&Machine, With<Rig>>,
    veins: Query<&HiddenVein>,
) {
    let drilled = clamps
        .iter()
        .filter(|clamp| clamp.drill().bites(tick.0, &config))
        .filter_map(Clamp::rock)
        .chain(rigs.iter().filter_map(Machine::rock));
    for rock in drilled {
        if let Ok(vein) = veins.get(rock) {
            vein.open(&mut commands.entity(rock));
        }
    }
}

/// Ships and rigs that drill a rock share what it yields and put the units they finish into
/// their hold or store.
fn drill_deposits(
    tick: Res<SimTick>,
    config: Res<DrillConfig>,
    rig_config: Res<RigConfig>,
    hold_config: Res<HoldConfig>,
    deposits: Query<&SubstanceDeposit>,
    mut ships: Query<
        (&Clamp, &mut Hold, &mut Tally, &mut UnitProgress),
        (With<Ship>, Without<ShipInactive>),
    >,
    mut rigs: Query<(&Machine, &mut Rig, &mut UnitProgress), Without<Ship>>,
) {
    let ship_drills = |clamp: &Clamp| {
        clamp
            .rock()
            .filter(|_| clamp.drill().bites(tick.0, &config))
    };
    let rig_speed = |machine: &Machine| match machine.kind {
        MachineKind::Rig(kind) => rig_config.of(kind).speed,
        MachineKind::CanisterDepot | MachineKind::Synthesizer | MachineKind::Sentry => 0.0,
    };
    let mut total_rates: EntityHashMap<f32> = EntityHashMap::default();
    let ships_rocks = ships
        .iter()
        .filter_map(|(clamp, ..)| Some((ship_drills(clamp)?, 1.0)));
    let rigs_rocks = rigs
        .iter()
        .filter_map(|(machine, ..)| Some((machine.rock()?, rig_speed(machine))));
    for (rock, speed) in ships_rocks.chain(rigs_rocks) {
        if let Ok(deposit) = deposits.get(rock) {
            *total_rates.entry(rock).or_default() += speed * config.rate(deposit.kind);
        }
    }

    // The kind and the units that go to a drill of `speed` on `rock` this tick.
    let drilled = |rock: Entity, speed: f32| {
        let deposit = deposits.get(rock).ok()?;
        let rate = speed * config.rate(deposit.kind);
        let units = deposit.yield_to(rate, *total_rates.get(&rock)?) / TICK_HZ as f32;
        Some((deposit.kind, units))
    };
    for (clamp, mut hold, mut tally, mut progress) in &mut ships {
        let Some((kind, units)) = ship_drills(clamp).and_then(|rock| drilled(rock, 1.0)) else {
            progress.set_if_neq(UnitProgress::default());
            continue;
        };
        let whole = progress.advance(units);
        if whole > 0 {
            let substances = Substances::of(kind.substance(), whole);
            tally
                .drilled
                .add(hold.add_substances(substances, &hold_config));
        }
    }
    for (machine, mut rig, mut progress) in &mut rigs {
        let Some((kind, units)) = machine
            .rock()
            .and_then(|rock| drilled(rock, rig_speed(machine)))
        else {
            continue;
        };
        let whole = progress.advance(units);
        if whole > 0 {
            rig.store.add(Substances::of(kind.substance(), whole));
        }
    }
}
