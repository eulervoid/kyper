//! Sentries on the client (`docs/PLAN.md` §6.6): whose side one is on shows by its searchlight,
//! its lens and its beacon ([`SentryStance`]), and why a sentry kit set none.
//! Presentation only: the sim's `Machine`, `Sentry` and `HostileTo` say what happens.

use avian2d::prelude::{Position, SpatialQuery};
use bevy::prelude::*;
use kyper_sim::prelude::*;
use kyper_sim::sentry::endangers;

use crate::hud::HudNotice;
use crate::input::{ItemUsed, WriteShipInput};
use crate::lighting::{
    HOSTILE_SEARCHLIGHT_COLOR, PEACEFUL_SEARCHLIGHT_COLOR, SEARCHLIGHT_COLOR, SceneMaterial,
};
use crate::models::{Model, ModelLamp, Models};
use crate::render::SentryHead;
use crate::ui::colors;
use crate::units;
use crate::{GameState, LocalShip};

pub fn plugin(app: &mut App) {
    app.register_required_components::<Sentry, SentryStance>()
        .add_systems(
            PreUpdate,
            // Before the fixed update takes the kit out of the hold and counts the sentry.
            explain_refused_sentries
                .after(WriteShipInput)
                .run_if(in_state(GameState::Match)),
        )
        .add_systems(Update, (take_stances, colour_lamps).chain());
}

/// What a sentry is to the players of this client. In split screen they share its light, so it
/// warns both of what is hostile to one.
#[derive(Component, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum SentryStance {
    /// The arena's: fires at every ship.
    #[default]
    Arena,
    /// A ship's that leaves them alone, or their own.
    Peaceful,
    /// A ship's that fires at them.
    Hostile,
}

impl SentryStance {
    pub const ALL: [SentryStance; 3] = [
        SentryStance::Arena,
        SentryStance::Peaceful,
        SentryStance::Hostile,
    ];

    fn of<'a>(
        sentry: &Machine,
        hostile_to: &HostileTo,
        mut local_ships: impl Iterator<Item = &'a Name>,
    ) -> Self {
        match sentry.owner {
            Owner::Arena => SentryStance::Arena,
            Owner::Ship(_) if local_ships.any(|ship| endangers(sentry, hostile_to, ship)) => {
                SentryStance::Hostile
            }
            Owner::Ship(_) => SentryStance::Peaceful,
        }
    }

    pub fn light_color(self) -> LinearRgba {
        match self {
            SentryStance::Arena => SEARCHLIGHT_COLOR,
            SentryStance::Peaceful => PEACEFUL_SEARCHLIGHT_COLOR,
            SentryStance::Hostile => HOSTILE_SEARCHLIGHT_COLOR,
        }
    }
}

fn take_stances(
    local_ships: Query<&Name, With<LocalShip>>,
    mut sentries: Query<(&Machine, &HostileTo, &mut SentryStance)>,
) {
    for (machine, hostile_to, mut stance) in &mut sentries {
        stance.set_if_neq(SentryStance::of(machine, hostile_to, local_ships.iter()));
    }
}

/// Gives the beacon on the base and the lens on the head the stance's look.
fn colour_lamps(
    models: Res<Models>,
    sentries: Query<(&SentryStance, &Children)>,
    heads: Query<&Children, With<SentryHead>>,
    mut lamps: Query<(&ModelLamp, &mut MeshMaterial3d<SceneMaterial>)>,
) {
    let mut colour = |model: Model, stance: SentryStance, children: &Children| {
        for &child in children {
            if let Ok((lamp, mut material)) = lamps.get_mut(child)
                && let Some(wanted) = models.sentry_lamp(model, lamp, stance)
                && material.0 != *wanted
            {
                material.0 = wanted.clone();
            }
        }
    };
    for (&stance, children) in &sentries {
        colour(Model::SentryBase, stance, children);
        for &child in children {
            if let Ok(head_children) = heads.get(child) {
                colour(Model::SentryHead, stance, head_children);
            }
        }
    }
}

/// Using a sentry kit that sets none says why in the HUD, by the sim's own rule
/// ([`sentry_spot`]).
#[allow(clippy::too_many_arguments)]
fn explain_refused_sentries(
    mut uses: MessageReader<ItemUsed>,
    mut notices: MessageWriter<HudNotice>,
    config: Res<SentryConfig>,
    machine_config: Res<MachineConfig>,
    spatial: SpatialQuery,
    rocks: Query<(), With<Asteroid>>,
    zones: Query<&ExtractionZone>,
    ships: Query<(&Position, &Turret, &Hold, &SentriesAtWork), Without<ShipInactive>>,
) {
    for used in uses.read() {
        if used.kind != ItemKind::SentryKit {
            continue;
        }
        let Ok((position, turret, hold, at_work)) = ships.get(used.ship) else {
            continue;
        };
        let refusal = sentry_spot(
            &config,
            &machine_config,
            &spatial,
            |entity| rocks.contains(entity),
            &zones,
            used.ship,
            position.0,
            turret,
            hold,
            *at_work,
        )
        .err();
        let text = match refusal {
            None => continue,
            Some(SentryRefusal::NoKit) => "NO SENTRY KIT IN THE HOLD".to_string(),
            Some(SentryRefusal::TooMany) => {
                format!(
                    "ONLY {} SENTRIES AT A TIME: PACK ONE UP FIRST",
                    config.kit_limit
                )
            }
            Some(SentryRefusal::NoRockInReach) => format!(
                "AIM AT A ROCK WITHIN {} TO SET THE SENTRY",
                units::length(machine_config.reach)
            ),
            Some(SentryRefusal::InExtractionZone) => {
                "NO SENTRIES IN AN EXTRACTION ZONE".to_string()
            }
            Some(SentryRefusal::ReachesExtractionZone) => format!(
                "TOO CLOSE TO AN EXTRACTION ZONE: ITS GUN REACHES {}",
                units::length(config.range)
            ),
        };
        notices.write(HudNotice {
            ship: used.ship,
            text,
            color: colors::REFUSAL,
        });
    }
}
