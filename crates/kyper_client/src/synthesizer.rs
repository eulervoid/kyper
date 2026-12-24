//! Synthesizers on the client (`docs/PLAN.md` §6.4): the station and its lights, and why a press
//! set none. What it holds and lacks the HUD says to its owner (`hud::synthesizer_readout`).
//!
//! Everyone can read it from its looks: the windows of its two tanks fill (`models`), the
//! canisters it finishes lie on its right flank, and while its core works, the core's glass glows
//! and lights the surroundings far around, brighter the further it is with a unit, the rotor over
//! it turns and the running lamps chase into it. With an idle core only the small lamps at the
//! cradles burn.

use avian2d::prelude::Position;
use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::GameState;
use crate::depot::shown_if;
use crate::hud::HudNotice;
use crate::input::{ItemUsed, WriteShipInput};
use crate::lighting::{LightPool, SYNTHESIZER_LIGHT_COLOR};
use crate::models::{Model, ModelLamp, Models, SYNTHESIZER_CORE_AT};
use crate::ui::colors;

/// The core's light: how far it reaches (m), and how bright it is as a unit starts and is done.
const CORE_LIGHT_RADIUS: f32 = 30.0;
const CORE_LIGHT_BRIGHTNESS: (f32, f32) = (0.5, 1.3);
/// How bright it flashes as a unit is done, and for how long (s).
const FLASH_BRIGHTNESS: f32 = 4.0;
const FLASH_SECS: f32 = 0.6;
/// How fast the rotor turns (rad/s) while the core works, and how fast (1/s) it gets there.
const ROTOR_SPIN: f32 = 4.0;
const ROTOR_RATE: f32 = 1.2;

pub fn plugin(app: &mut App) {
    app.add_message::<SubstanceFused>()
        .add_observer(add_synthesizer_visuals)
        .add_systems(
            PreUpdate,
            // Before the fixed update takes it out of the hold.
            explain_refused_synthesizers
                .after(WriteShipInput)
                .run_if(in_state(GameState::Match)),
        )
        .add_systems(Update, run_synthesizer_looks);
}

/// A synthesizer's core has finished a unit of substance: its sound (`audio`).
#[derive(Message, Clone, Copy)]
pub struct SubstanceFused {
    pub synthesizer: Entity,
    pub at: Vec2,
}

/// How a synthesizer's core is drawn now.
#[derive(Component, Default)]
struct CoreLook {
    /// When the unit it was making when last drawn is done.
    done_tick: Option<u64>,
    /// Seconds since it last finished one, if it has lately.
    fused_secs: Option<f32>,
    /// rad/s.
    rotor_spin: f32,
}

#[derive(Component)]
struct SynthesizerRotor;

#[derive(Component)]
struct CoreLight;

fn add_synthesizer_visuals(
    add: On<Add<Machine>>,
    machines: Query<&Machine>,
    models: Res<Models>,
    mut commands: Commands,
) {
    if !machines
        .get(add.entity)
        .is_ok_and(|machine| machine.kind == MachineKind::Synthesizer)
    {
        return;
    }
    let mut synthesizer = commands.entity(add.entity);
    synthesizer.insert(CoreLook::default());
    models.insert_visuals(Model::Synthesizer, &mut synthesizer, None);
    synthesizer.with_children(|parent| {
        let mut rotor = parent.spawn((
            SynthesizerRotor,
            Transform::from_translation(SYNTHESIZER_CORE_AT),
            Visibility::default(),
        ));
        models.insert_visuals(Model::SynthesizerRotor, &mut rotor, None);
        parent.spawn((
            CoreLight,
            LightPool {
                radius: CORE_LIGHT_RADIUS,
                brightness: 0.0,
                color: SYNTHESIZER_LIGHT_COLOR,
            },
            Transform::from_translation(SYNTHESIZER_CORE_AT.with_z(0.0)),
        ));
    });
}

impl CoreLook {
    /// Follows a core that makes a unit until `done_tick`, or none, for `secs`. Returns whether it
    /// has just finished one.
    fn advance(&mut self, done_tick: Option<u64>, secs: f32) -> bool {
        let has_finished = self.done_tick.is_some() && self.done_tick != done_tick;
        self.done_tick = done_tick;
        self.fused_secs = if has_finished {
            Some(0.0)
        } else {
            self.fused_secs
                .map(|fused_secs| fused_secs + secs)
                .filter(|fused_secs| *fused_secs < FLASH_SECS)
        };
        let wanted = if done_tick.is_some() { ROTOR_SPIN } else { 0.0 };
        self.rotor_spin += (wanted - self.rotor_spin) * (1.0 - (-ROTOR_RATE * secs).exp());
        has_finished
    }

    /// How bright the core's light is, `progress` (0..1) into a unit, if it makes one.
    fn brightness(&self, progress: Option<f32>) -> f32 {
        let (start, done) = CORE_LIGHT_BRIGHTNESS;
        let steady = progress.map_or(0.0, |progress| start.lerp(done, progress));
        let flash_left = self
            .fused_secs
            .map_or(0.0, |fused_secs| 1.0 - fused_secs / FLASH_SECS);
        steady + FLASH_BRIGHTNESS * flash_left.powi(2)
    }
}

/// How far (0..1) `synthesizer` is with a unit at `tick`, if it makes one.
pub fn unit_progress(synthesizer: &Synthesizer, tick: SimTick) -> Option<f32> {
    match synthesizer.core {
        SynthesisCore::Making { recipe, done_tick } => {
            let left = done_tick.saturating_sub(tick.0) as f32 / recipe.ticks.max(1) as f32;
            Some(1.0 - left.clamp(0.0, 1.0))
        }
        SynthesisCore::Idle(_) => None,
    }
}

fn run_synthesizer_looks(
    time: Res<Time>,
    tick: Res<SimTick>,
    mut synthesizers: Query<(
        Entity,
        &Synthesizer,
        &GlobalTransform,
        &mut CoreLook,
        &Children,
    )>,
    mut lamps: Query<(&ModelLamp, &mut Visibility)>,
    mut rotors: Query<&mut Transform, With<SynthesizerRotor>>,
    mut lights: Query<&mut LightPool, With<CoreLight>>,
    mut fused: MessageWriter<SubstanceFused>,
) {
    for (entity, synthesizer, transform, mut look, children) in &mut synthesizers {
        let done_tick = match synthesizer.core {
            SynthesisCore::Making { done_tick, .. } => Some(done_tick),
            SynthesisCore::Idle(_) => None,
        };
        if look.advance(done_tick, time.delta_secs()) {
            fused.write(SubstanceFused {
                synthesizer: entity,
                at: transform.translation().truncate(),
            });
        }
        let brightness = look.brightness(unit_progress(synthesizer, *tick));
        for &child in children {
            if let Ok((lamp, mut visibility)) = lamps.get_mut(child) {
                let only_at_work = lamp.is_core() || lamp.is_running_lamp();
                visibility.set_if_neq(shown_if(synthesizer.is_making() || !only_at_work));
            }
            if let Ok(mut rotor) = rotors.get_mut(child) {
                rotor.rotate_z(look.rotor_spin * time.delta_secs());
            }
            if let Ok(mut light) = lights.get_mut(child) {
                light.brightness = brightness;
            }
        }
    }
}

/// Using a synthesizer that sets none says why in the HUD, by the sim's own rule
/// ([`SynthesizerGround::site`]).
fn explain_refused_synthesizers(
    mut uses: MessageReader<ItemUsed>,
    mut notices: MessageWriter<HudNotice>,
    ground: SynthesizerGround,
    ships: Query<(&Position, &Turret, &Hold), Without<ShipInactive>>,
) {
    for used in uses.read() {
        if used.kind != ItemKind::Synthesizer {
            continue;
        }
        let Ok((position, turret, hold)) = ships.get(used.ship) else {
            continue;
        };
        let text = match ground.site(used.ship, position.0, turret, hold) {
            Ok(_) => continue,
            Err(SynthesizerRefusal::NoSynthesizer) => "NO SYNTHESIZER IN THE HOLD",
            Err(SynthesizerRefusal::NoRoom) => {
                "NO ROOM FOR THE SYNTHESIZER THERE: AIM AT OPEN SPACE OR A FLATTER SPOT"
            }
        };
        notices.write(HudNotice {
            ship: used.ship,
            text: text.to_string(),
            color: colors::REFUSAL,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The core flashes once per unit, also when the next one starts at once.
    #[test]
    fn a_core_flashes_as_a_unit_is_done() {
        let mut look = CoreLook::default();
        assert!(!look.advance(None, 0.1));
        assert!(!look.advance(Some(100), 0.1));
        assert!(!look.advance(Some(100), 0.1));
        assert!(look.advance(Some(612), 0.1), "one done, the next begun");
        assert!(look.brightness(Some(0.0)) > CORE_LIGHT_BRIGHTNESS.1);
        assert!(!look.advance(Some(612), FLASH_SECS + 0.1));
        assert!(look.advance(None, 0.1));
        assert!(!look.advance(None, FLASH_SECS + 0.1));
        assert_eq!(look.brightness(None), 0.0);
    }
}
