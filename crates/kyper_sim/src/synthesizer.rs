//! Synthesizers (`docs/PLAN.md` §6.4): stations that make fused substance out of what a ship's
//! rigs push out.
//!
//! A synthesizer is an item. Used, it is set up as a machine ([`crate::machine`]) on the rock the
//! turret points at, or in free space with none within reach, if there is room
//! ([`SynthesizerGround::site`]). It needs no rock: torn off one it floats and works on.
//!
//! - **In** come canisters, on its left flank: its collectors fetch those of its owner's machines
//!   ([`crate::mooring`]), but only with ingredients it has room for ([`Synthesizer::wants`]), and
//!   any ship can let one go beside a berth there. The ingredients go into its store, the emptied
//!   canister into its stock of empty ones. What it has no use for it lets go.
//! - **The core** makes one unit of a [`SynthesisRecipe`]'s product at a time. What it works on
//!   has left the store.
//! - **Out** goes the product, into canisters moored on the right flank. For each new one it takes
//!   an empty one from its stock.
//!
//! A ship with the synthesizer on its beam moves substances between its hold and the store by hand
//! ([`crate::canister::transfer_canisters`]). Meanwhile nothing else goes into the store or the
//! core, or nobody could ever empty it, and it can only be packed up empty.
//!
//! The authority runs it; only moving substances by hand is predicted.

use avian2d::prelude::*;
use bevy::{
    ecs::{entity::EntityHashSet, system::SystemParam},
    prelude::*,
};
use serde::{Deserialize, Serialize};

use crate::asteroid::Asteroid;
use crate::beam::TractorBeam;
use crate::breakup::Breakable;
use crate::canister::{Canister, CanisterConfig, Custody, canister_bundle};
use crate::health::Destroyed;
use crate::hold::Hold;
use crate::input::{PreviousShipInput, ShipInput};
use crate::item::{ItemKind, pressed_item};
use crate::machine::{
    Machine, MachineBody, MachineConfig, MachineKind, MachineSite, Owner, machine_bundle,
};
use crate::mooring::{
    Intake, MooringMachines, MooringRoom, Moorings, berths_taken, spawn_collectors,
};
use crate::pickup::PickupConfig;
use crate::rng::SimRng;
use crate::ship::{Ship, ShipInactive, Turret};
use crate::substance::{
    Spill, SubstanceConfig, SubstanceKind, Substances, spawn_substance_pickups,
};
use crate::transport::{Transport, TransportConfig, nearest_collecting_transport};
use crate::tug::{Tug, TugConfig};
use crate::weld::WeldStrength;
use crate::{SimSet, SimTick, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct SynthesizerConfig {
    pub body: MachineBody,
    pub moorings: Moorings,
    /// How far (m) from the ship's centre it is set up in free space.
    pub setting_distance: f32,
    /// What it can make. The core takes the first it has the ingredients for.
    pub recipes: Vec<SynthesisRecipe>,
    /// The store has room for the ingredients of this many units of each recipe.
    pub units_in_store: u32,
    /// Units of product in a finished canister.
    pub output_canister_units: u32,
    /// One unit goes from each moored canister into the store every this many ticks.
    pub unload_ticks: u32,
}

/// How to make one unit of `product`.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SynthesisRecipe {
    pub ingredients: Substances,
    pub product: SubstanceKind,
    pub ticks: u32,
}

impl Default for SynthesizerConfig {
    fn default() -> Self {
        let mut ingredients = Substances::of(SubstanceKind::Brack, 6);
        ingredients.add(Substances::of(SubstanceKind::Halcene, 2));
        Self {
            body: MachineBody {
                half_size: Vec2::new(1.6, 3.0),
                density: 900.0,
                max_health: 400.0,
                // The brightest machine there is, short of a flare's 20 m.
                light_radius: 18.0,
                strength: WeldStrength {
                    break_force: 40_000.0,
                    break_ticks: 8,
                },
            },
            moorings: Moorings {
                intake: Intake::LeftFlank,
                collectors: 3,
                collect_range: 60.0,
                // Half the body, half a canister lying across, and a gap.
                berth_offset: 2.4,
                first_berth: -1.7,
                berth_spacing: 1.15,
                first_perch: 3.8,
                draw_range: 5.0,
                draw_speed: 2.5,
                draw_acceleration: 8.0,
                draw_turn_rate: 2.0,
                draw_ticks: 64 * 12,
            },
            setting_distance: 9.0,
            // One in 8 s takes 0.75 Brack and 0.25 Halcene a second: what 1.4
            // mining rigs on Brack and 1.7 on Halcene drill.
            recipes: vec![SynthesisRecipe {
                ingredients,
                product: SubstanceKind::Fused,
                ticks: 64 * 8,
            }],
            // 96 Brack and 32 Halcene: more than two rig's canisters of each.
            units_in_store: 16,
            output_canister_units: 20,
            unload_ticks: 4,
        }
    }
}

impl SynthesizerConfig {
    /// Units of `kind` the store has room for: none of what no recipe takes.
    pub fn capacity(&self, kind: SubstanceKind) -> u32 {
        self.recipes
            .iter()
            .map(|recipe| recipe.ingredients.units_of(kind) * self.units_in_store)
            .max()
            .unwrap_or(0)
    }

    fn is_ingredient(&self, kind: SubstanceKind) -> bool {
        self.capacity(kind) > 0
    }
}

/// What makes a [`Machine`] a synthesizer.
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct Synthesizer {
    /// Ingredients, and finished substance there is no canister for.
    pub store: Substances,
    pub core: SynthesisCore,
    /// Emptied canisters, for the finished substance.
    pub empty_canisters: u32,
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SynthesisCore {
    Idle(IdleCore),
    /// Has the ingredients for a unit of the product, which is done at `done_tick`.
    Making {
        recipe: SynthesisRecipe,
        done_tick: u64,
    },
}

/// Why the core makes nothing.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IdleCore {
    LacksIngredients,
    /// There is finished substance in the store, but no empty canister for it.
    LacksCanister,
    /// There is finished substance in the store, but no berth free for another canister.
    BerthsFull,
    /// A ship has the synthesizer on its beam.
    OnBeam,
}

impl Default for SynthesisCore {
    fn default() -> Self {
        SynthesisCore::Idle(IdleCore::LacksIngredients)
    }
}

impl Synthesizer {
    pub fn is_making(&self) -> bool {
        match self.core {
            SynthesisCore::Making { .. } => true,
            SynthesisCore::Idle(_) => false,
        }
    }

    /// All the substances in it: the store's and what the core works on.
    pub fn contents(&self) -> Substances {
        let mut contents = self.store;
        match self.core {
            SynthesisCore::Making { recipe, .. } => contents.add(recipe.ingredients),
            SynthesisCore::Idle(_) => {}
        }
        contents
    }

    /// Units of `kind` that still go into the store.
    pub fn room_for(&self, kind: SubstanceKind, config: &SynthesizerConfig) -> u32 {
        config
            .capacity(kind)
            .saturating_sub(self.store.units_of(kind))
    }

    /// Whether it has a use for a canister with `substances`, with `incoming` in others on their
    /// way: there is an ingredient in it that isn't already plenty.
    pub fn wants(
        &self,
        substances: &Substances,
        incoming: &Substances,
        config: &SynthesizerConfig,
    ) -> bool {
        substances
            .kinds()
            .any(|(kind, _)| self.room_for(kind, config) > incoming.units_of(kind))
    }

    /// The ingredients the first recipe lacks for another unit.
    pub fn lacking(&self, config: &SynthesizerConfig) -> Substances {
        let mut lacking = Substances::NONE;
        if let Some(recipe) = config.recipes.first() {
            for (kind, units) in recipe.ingredients.kinds() {
                let missing = units.saturating_sub(self.store.units_of(kind));
                lacking.add(Substances::of(kind, missing));
            }
        }
        lacking
    }

    fn has_ingredients(&self, recipe: &SynthesisRecipe) -> bool {
        recipe
            .ingredients
            .kinds()
            .all(|(kind, units)| self.store.units_of(kind) >= units)
    }

    /// The most valuable finished substance in the store, and how much of it there is.
    fn finished(&self, config: &SynthesizerConfig) -> Option<(SubstanceKind, u32)> {
        self.store
            .kinds()
            .find(|(kind, _)| !config.is_ingredient(*kind))
    }
}

/// Why using a synthesizer sets none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SynthesizerRefusal {
    /// The hold has no synthesizer.
    NoSynthesizer,
    /// Rocks, ships or machines are where it, its canisters or its collectors would be.
    NoRoom,
}

/// Finds where a ship can set a synthesizer.
#[derive(SystemParam)]
pub struct SynthesizerGround<'w, 's> {
    config: Res<'w, SynthesizerConfig>,
    machine_config: Res<'w, MachineConfig>,
    room: MooringRoom<'w, 's>,
    rocks: Query<'w, 's, (&'static Position, &'static Rotation), With<Asteroid>>,
}

impl SynthesizerGround<'_, '_> {
    /// Where `ship` would set a synthesizer now, or why it can't: on the rock its turret points
    /// at, or before it with none within reach, foot towards the ship. The authority sets it by
    /// this; a client tells its player why a press did nothing.
    pub fn site(
        &self,
        ship: Entity,
        position: Vec2,
        turret: &Turret,
        hold: &Hold,
    ) -> Result<MachineSite, SynthesizerRefusal> {
        if hold.count(ItemKind::Synthesizer) == 0 {
            return Err(SynthesizerRefusal::NoSynthesizer);
        }
        let on_rock = self
            .machine_config
            .rock_in_reach(&self.room.spatial, ship, position, turret, |hit| {
                self.rocks.contains(hit)
            })
            .and_then(|spot| {
                let (position, rotation) = self.rocks.get(spot.rock).ok()?;
                let rock_pose = Isometry2d::new(position.0, Rot2::from(*rotation));
                Some(MachineSite::OnRock { spot, rock_pose })
            });
        let site = on_rock.unwrap_or_else(|| {
            let ahead = turret.direction();
            MachineSite::InSpace(Isometry2d::new(
                position + ahead * self.config.setting_distance,
                Rot2::radians(Vec2::Y.angle_to(ahead)),
            ))
        });
        let body = &self.config.body;
        let pose = site.pose(body);
        let anything = SpatialQueryFilter::default();
        let foot_is_free = match site {
            MachineSite::OnRock { .. } => true,
            MachineSite::InSpace(_) => self.room.is_free_for_body(body, pose, &anything),
        };
        if foot_is_free && self.room.is_free(&self.config.moorings, pose, &anything) {
            Ok(site)
        } else {
            Err(SynthesizerRefusal::NoRoom)
        }
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<SynthesizerConfig>()
        .register_type::<Synthesizer>()
        .init_resource::<SynthesizerConfig>()
        .add_systems(
            FixedUpdate,
            (
                set_synthesizers
                    .in_set(SimSet::Control)
                    .after(crate::depot::set_depots)
                    .run_if(is_authoritative),
                (
                    draw_in_brought_canisters,
                    unload_canisters,
                    finish_units,
                    put_out_finished,
                    start_units,
                )
                    .chain()
                    .in_set(SimSet::Gameplay)
                    .after(crate::mooring::draw_canisters_in)
                    .before(crate::canister_mount::mount_reeled_canisters)
                    .before(crate::arena::soft_boundary)
                    .run_if(is_authoritative),
                spill_destroyed_synthesizers
                    .in_set(SimSet::Destruction)
                    .after(crate::rig::spill_destroyed_rigs)
                    .before(crate::canister::burst_destroyed_canisters)
                    .run_if(is_authoritative),
            ),
        );
}

/// A press of the item button with a synthesizer sets it where [`SynthesizerGround::site`] says,
/// and it leaves the hold.
#[expect(clippy::type_complexity)]
pub(crate) fn set_synthesizers(
    mut commands: Commands,
    tug_config: Res<TugConfig>,
    ground: SynthesizerGround,
    mut ships: Query<
        (
            Entity,
            &Name,
            &ShipInput,
            &PreviousShipInput,
            &Position,
            &Turret,
            &mut Hold,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
) {
    for (ship, name, input, previous, position, turret, mut hold) in &mut ships {
        if pressed_item(input, previous) != Some(ItemKind::Synthesizer) {
            continue;
        }
        let Ok(site) = ground.site(ship, position.0, turret, &hold) else {
            continue;
        };
        hold.remove_item(ItemKind::Synthesizer);
        spawn_synthesizer(
            &mut commands,
            &ground.config,
            &tug_config,
            name.clone(),
            site,
        );
    }
}

/// Sets an empty synthesizer of the ship named `owner` at `site`, with its collectors on their
/// perches.
pub fn spawn_synthesizer(
    commands: &mut Commands,
    config: &SynthesizerConfig,
    tug_config: &TugConfig,
    owner: Name,
    site: MachineSite,
) -> Entity {
    let pose = site.pose(&config.body);
    let synthesizer = commands
        .spawn((
            Name::new("Synthesizer"),
            Synthesizer::default(),
            Breakable::Synthesizer,
            machine_bundle(
                MachineKind::Synthesizer,
                Owner::Ship(owner),
                &config.body,
                site,
            ),
        ))
        .id();
    spawn_collectors(commands, tug_config, &config.moorings, synthesizer, pose);
    synthesizer
}

/// The beams of ships.
type ShipBeams<'w, 's> = Query<'w, 's, &'static TractorBeam, With<Ship>>;

fn is_on_beam(synthesizer: Entity, beams: &ShipBeams) -> bool {
    beams.iter().any(|beam| beam.target() == Some(synthesizer))
}

/// Draws canisters into the berths they were let go beside: its owner's and nobody's, with
/// ingredients it has room for, or empty ones if it has none.
#[expect(clippy::too_many_arguments)]
fn draw_in_brought_canisters(
    tick: Res<SimTick>,
    config: Res<SynthesizerConfig>,
    transport_config: Res<TransportConfig>,
    synthesizers: Query<(Entity, &Synthesizer, &Machine)>,
    machines: MooringMachines,
    beams: Query<&TractorBeam>,
    tugs: Query<&Tug>,
    transports: Query<(Entity, &Transport, &Position, &Rotation, &LinearVelocity)>,
    mut canisters: Query<(Entity, &mut Canister, &Position)>,
) {
    if synthesizers.is_empty() {
        return;
    }
    let mut claimed: EntityHashSet = beams.iter().filter_map(TractorBeam::target).collect();
    claimed.extend(tugs.iter().filter_map(|tug| tug.task.loot()));
    for (entity, synthesizer, machine) in &synthesizers {
        let (Some(mooring), Some(owner)) = (machines.get(entity), machine.owner.ship()) else {
            continue;
        };
        // A ship that takes the store out wants nothing to come in.
        if claimed.contains(&entity) {
            continue;
        }
        let incoming =
            substances_in_berths(entity, canisters.iter().map(|(_, canister, _)| canister));
        let brought = canisters
            .iter()
            .find_map(|(canister_entity, canister, at)| {
                let is_ours = match &canister.custody {
                    Custody::Unowned => true,
                    Custody::PushedOut { owner } => machine.owner.is(owner),
                    Custody::DrawnIn { .. } | Custody::Moored { .. } => false,
                };
                let is_useful = if canister.substances.is_empty() {
                    synthesizer.empty_canisters == 0
                } else {
                    synthesizer.wants(&canister.substances, &incoming, &config)
                };
                if !is_ours || !is_useful || claimed.contains(&canister_entity) {
                    return None;
                }
                let all = canisters.iter().map(|(_, canister, _)| canister);
                let berth = machines.free_berth(entity, at.0, all)?;
                let boards_transport = || {
                    nearest_collecting_transport(
                        transports.iter(),
                        &transport_config,
                        at.0,
                        transport_config.canister_pull_range,
                    )
                    .is_some()
                };
                let local = mooring.pose.inverse() * at.0;
                (mooring.moorings.can_draw_in(berth, local) && !boards_transport())
                    .then_some((canister_entity, berth))
            });
        if let Some((canister, berth)) = brought
            && let Ok((_, mut canister, _)) = canisters.get_mut(canister)
        {
            canister.custody = Custody::DrawnIn {
                owner: owner.clone(),
                machine: entity,
                berth,
                until_tick: tick.0 + mooring.moorings.draw_ticks as u64,
            };
        }
    }
}

/// What is in the canisters `machine` has, or is drawing in.
pub(crate) fn substances_in_berths<'a>(
    machine: Entity,
    canisters: impl IntoIterator<Item = &'a Canister>,
) -> Substances {
    let mut substances = Substances::NONE;
    for canister in canisters {
        if canister
            .custody
            .berth()
            .is_some_and(|(at, _)| at == machine)
        {
            substances.add(canister.substances);
        }
    }
    substances
}

/// The ingredients in moored canisters go into the store as far as there is room, unit by unit.
/// Emptied, a canister joins the stock; one with nothing but other substances is let go.
fn unload_canisters(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<SynthesizerConfig>,
    beams: ShipBeams,
    machines: MooringMachines,
    mut synthesizers: Query<&mut Synthesizer>,
    mut canisters: Query<(Entity, &mut Canister, &mut LinearVelocity)>,
) {
    /// How fast (m/s) a canister it has no use for drifts off.
    const PUSH_SPEED: f32 = 1.0;
    if !tick.0.is_multiple_of(config.unload_ticks.max(1) as u64) {
        return;
    }
    for (entity, mut canister, mut velocity) in &mut canisters {
        let Custody::Moored { machine, berth, .. } = canister.custody else {
            continue;
        };
        let (Ok(mut synthesizer), Some(mooring)) =
            (synthesizers.get_mut(machine), machines.get(machine))
        else {
            continue;
        };
        if !mooring.moorings.takes_in(berth) || is_on_beam(machine, &beams) {
            continue;
        }
        let ingredients = || {
            canister
                .substances
                .kinds()
                .filter(|(kind, _)| config.is_ingredient(*kind))
        };
        let next = ingredients().find(|(kind, _)| synthesizer.room_for(*kind, &config) > 0);
        if let Some((kind, _)) = next {
            let unit = canister.substances.take_of(kind, 1);
            synthesizer.store.add(unit);
        } else if canister.substances.is_empty() {
            commands.entity(entity).despawn();
            synthesizer.empty_canisters += 1;
        } else if ingredients().next().is_none() {
            canister.custody = canister.custody.cast_off();
            let outwards = mooring.moorings.berth_pose(berth).translation.x.signum() * Vec2::X;
            velocity.0 += mooring.pose.rotation * outwards * PUSH_SPEED;
        }
    }
}

/// Finished substance goes from the core into the store.
fn finish_units(tick: Res<SimTick>, mut synthesizers: Query<&mut Synthesizer>) {
    for mut synthesizer in &mut synthesizers {
        if let SynthesisCore::Making { recipe, done_tick } = synthesizer.core
            && tick.0 >= done_tick
        {
            synthesizer.store.add(Substances::of(recipe.product, 1));
            synthesizer.core = SynthesisCore::default();
        }
    }
}

/// Finished substance goes from the store into the moored canister that has begun to fill with it,
/// or an empty one out of the stock, which is moored in a free berth.
fn put_out_finished(
    mut commands: Commands,
    config: Res<SynthesizerConfig>,
    canister_config: Res<CanisterConfig>,
    machines: MooringMachines,
    carriers: Query<(&Position, &Rotation), Without<Canister>>,
    mut synthesizers: Query<(Entity, &Machine, &mut Synthesizer)>,
    mut canisters: Query<&mut Canister>,
) {
    for (entity, machine, mut synthesizer) in &mut synthesizers {
        let (Some((kind, units)), Some(mooring), Some(owner)) = (
            synthesizer.finished(&config),
            machines.get(entity),
            machine.owner.ship(),
        ) else {
            continue;
        };
        let started = canisters.iter_mut().find(|canister| {
            matches!(canister.custody, Custody::Moored { machine, berth, .. }
                if machine == entity && !mooring.moorings.takes_in(berth))
                && canister.substances.units() < config.output_canister_units
                && canister.substances.best_kind() == Some(kind)
        });
        if let Some(mut canister) = started {
            let room = config.output_canister_units - canister.substances.units();
            let finished = synthesizer.store.take_of(kind, units.min(room));
            canister.substances.add(finished);
            continue;
        }
        let taken = berths_taken(entity, &canisters);
        let free_berth = mooring
            .moorings
            .output_berths()
            .find(|berth| !taken.contains(berth));
        let (Some(berth), true) = (free_berth, synthesizer.empty_canisters > 0) else {
            continue;
        };
        let Ok((position, rotation)) = carriers.get(mooring.carrier) else {
            continue;
        };
        let carrier_pose = Isometry2d::new(position.0, Rot2::from(*rotation));
        let (custody, at) = mooring.moored(entity, owner.clone(), berth, carrier_pose);
        synthesizer.empty_canisters -= 1;
        let substances = synthesizer
            .store
            .take_of(kind, units.min(config.output_canister_units));
        commands.spawn(canister_bundle(
            &canister_config,
            Canister {
                substances,
                custody,
            },
            at.translation,
            at.rotation,
        ));
    }
}

/// An idle core starts on the first recipe there is all of in the store. It goes on while finished
/// substance waits for a canister, as only that empties those at the berths, but not beyond a
/// canister's worth.
fn start_units(
    tick: Res<SimTick>,
    config: Res<SynthesizerConfig>,
    beams: ShipBeams,
    canisters: Query<&Canister>,
    mut synthesizers: Query<(Entity, &Machine, &mut Synthesizer)>,
) {
    for (entity, machine, mut synthesizer) in &mut synthesizers {
        if synthesizer.is_making() || !machine.is_working() {
            continue;
        }
        let is_on_beam = is_on_beam(entity, &beams);
        let waiting_units = synthesizer.finished(&config).map_or(0, |(_, units)| units);
        let next = config
            .recipes
            .iter()
            .find(|recipe| synthesizer.has_ingredients(recipe))
            .filter(|_| !is_on_beam && waiting_units < config.output_canister_units);
        if let Some(&recipe) = next {
            for (kind, units) in recipe.ingredients.kinds() {
                synthesizer.store.take_of(kind, units);
            }
            synthesizer.core = SynthesisCore::Making {
                recipe,
                done_tick: tick.0 + recipe.ticks as u64,
            };
            continue;
        }
        let idle = if is_on_beam {
            IdleCore::OnBeam
        } else if waiting_units == 0 {
            IdleCore::LacksIngredients
        } else {
            let taken = berths_taken(entity, canisters);
            if config
                .moorings
                .output_berths()
                .any(|berth| !taken.contains(&berth))
            {
                IdleCore::LacksCanister
            } else {
                IdleCore::BerthsFull
            }
        };
        // Marked changed, and so sent, only when it is.
        if synthesizer.core != SynthesisCore::Idle(idle) {
            synthesizer.core = SynthesisCore::Idle(idle);
        }
    }
}

/// A synthesizer shot apart spills all that is in it. Its canisters come off
/// (`mooring::let_canisters_go`) and its collectors break up with it (`tug::destroy_tugs`).
pub(crate) fn spill_destroyed_synthesizers(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    pickup_config: Res<PickupConfig>,
    substance_config: Res<SubstanceConfig>,
    mut destroyed: MessageReader<Destroyed>,
    synthesizers: Query<(&Synthesizer, &Position, &LinearVelocity)>,
) {
    for event in destroyed.read() {
        let Ok((synthesizer, position, velocity)) = synthesizers.get(event.entity) else {
            continue;
        };
        spawn_substance_pickups(
            &mut commands,
            &mut rng,
            &pickup_config,
            &substance_config,
            Spill {
                substances: synthesizer.contents(),
                origin: position.0,
                velocity: velocity.0,
                direction: Vec2::ZERO,
            },
        );
        commands.entity(event.entity).despawn();
    }
}
