//! What an ion shot does past a ship's shield (`docs/PLAN.md` §4): its engines and jets push
//! with a share of their thrust for a moment. A ship that is slowed isn't slowed for longer by
//! further hits, and afterwards its engines are immune for a while, so whoever is hit always
//! gets to fly in full: something to fly against, no stun lock. The gyros turn it as before.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::health::EnginesStruck;
use crate::ship::{Ship, ShipInactive};
use crate::{SimSet, SimTick};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct IonizationConfig {
    /// The share (0..=1) of their thrust that slowed engines and jets push with.
    pub slowed_thrust: f32,
    pub slowed_ticks: u32,
    /// How long (ticks) the engines can't be slowed again afterwards: longer than they
    /// were slowed, so a ship under fire flies in full most of the time.
    pub immune_ticks: u32,
}

impl Default for IonizationConfig {
    fn default() -> Self {
        Self {
            slowed_thrust: 0.45,
            slowed_ticks: 96,
            immune_ticks: 160,
        }
    }
}

/// What ion shots have done to a ship's engines.
#[derive(
    Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize,
)]
#[reflect(Component)]
pub enum Ionization {
    #[default]
    Clear,
    /// The engines are weaker until `until_tick`; no hit makes that longer.
    Slowed { until_tick: u64 },
    /// The engines push in full again, and can't be slowed before `until_tick`.
    Immune { until_tick: u64 },
}

impl Ionization {
    /// The share (0..=1) of their thrust the engines push with.
    pub fn thrust_share(self, config: &IonizationConfig) -> f32 {
        match self {
            Ionization::Slowed { .. } => config.slowed_thrust.clamp(0.0, 1.0),
            Ionization::Clear | Ionization::Immune { .. } => 1.0,
        }
    }

    /// What is left of it at `tick`.
    fn at(self, tick: u64, config: &IonizationConfig) -> Self {
        match self {
            Ionization::Slowed { until_tick } if tick >= until_tick => Ionization::Immune {
                until_tick: until_tick + config.immune_ticks as u64,
            },
            Ionization::Immune { until_tick } if tick >= until_tick => Ionization::Clear,
            Ionization::Clear | Ionization::Slowed { .. } | Ionization::Immune { .. } => self,
        }
    }

    /// After an ion shot reached the hull at `tick`.
    fn struck(self, tick: u64, config: &IonizationConfig) -> Self {
        match self {
            Ionization::Clear => Ionization::Slowed {
                until_tick: tick + config.slowed_ticks as u64,
            },
            Ionization::Slowed { .. } | Ionization::Immune { .. } => self,
        }
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<IonizationConfig>()
        .register_type::<Ionization>()
        .init_resource::<IonizationConfig>()
        .add_systems(
            FixedUpdate,
            wear_off
                .in_set(SimSet::Control)
                .before(crate::part_damage::follow_part_conditions),
        )
        .add_systems(
            FixedUpdate,
            slow_engines
                .in_set(SimSet::Damage)
                .after(crate::health::apply_damage),
        );
}

/// A ship out of play starts its next run clear of it.
fn wear_off(
    tick: Res<SimTick>,
    config: Res<IonizationConfig>,
    mut ships: Query<(&mut Ionization, Has<ShipInactive>), With<Ship>>,
) {
    for (mut ionization, inactive) in &mut ships {
        let left = match inactive {
            true => Ionization::Clear,
            false => ionization.at(tick.0, &config),
        };
        ionization.set_if_neq(left);
    }
}

fn slow_engines(
    tick: Res<SimTick>,
    config: Res<IonizationConfig>,
    mut struck: MessageReader<EnginesStruck>,
    mut ships: Query<&mut Ionization, With<Ship>>,
) {
    for event in struck.read() {
        if let Ok(mut ionization) = ships.get_mut(event.ship) {
            let slowed = ionization.struck(tick.0, &config);
            ionization.set_if_neq(slowed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hit in every single tick, a ship still flies in full most of the time.
    #[test]
    fn constant_fire_does_not_lock_a_ship() {
        let config = IonizationConfig::default();
        let mut ionization = Ionization::Clear;
        let mut slowed = 0;
        const TICKS: u64 = 2560;
        for tick in 0..TICKS {
            ionization = ionization.at(tick, &config).struck(tick, &config);
            slowed += u64::from(ionization.thrust_share(&config) < 1.0);
        }
        assert!(slowed > 0);
        assert!(slowed * 2 < TICKS, "slowed for {slowed} of {TICKS} ticks");
    }
}
