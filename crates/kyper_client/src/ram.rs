//! A ram bow connecting (`kyper_sim::impact::Rammed`, PLAN §3.3): a heavy burst of hull
//! sparks thrown back off the nose and scraped off to both sides, a bright flash, and a
//! deep metal clang (`audio`). Presentation only.
//!
//! The sim sends `Rammed` from the physics step, so a rollback replay sends it again, and a
//! ram that grinds on sends it on several ticks: [`RamHit`] fires once per rammer and
//! target within [`RAM_HIT_TICKS`], and the effects follow it.

use avian2d::prelude::PhysicsSystems;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use kyper_sim::impact::Rammed;
use kyper_sim::weapon::HitSurface;
use kyper_sim::{TICK_HZ, prelude::*};

use crate::hit::{HIT_Z, HitAssets, spawn_hit, spawn_sparks};
use crate::render::LocalSight;

/// A ram connecting, once per hit.
#[derive(Message, Clone, Copy, Debug)]
pub struct RamHit {
    pub rammer: Entity,
    /// World space.
    pub at: Vec2,
    /// Into the target.
    pub direction: Vec2,
    /// 1 at [`FULL_RAM_SPEED`], more above.
    pub strength: f32,
}

/// Ticks within which `Rammed` between the same two bodies is the same hit: a ram's
/// contact and the rollbacks that replay it.
const RAM_HIT_TICKS: u64 = TICK_HZ as u64 / 2;
/// Closing speed (m/s) of a ram at strength 1: about cruise speed.
const FULL_RAM_SPEED: f32 = 20.0;
/// Strength of the sparks scraped off to the sides, of the hit's.
const SCRAPE_STRENGTH: f32 = 0.7;

/// The tick each rammer and target last hit at.
#[derive(Resource, Default)]
struct ShownRams(HashMap<(Entity, Entity), u64>);

pub fn plugin(app: &mut App) {
    app.init_resource::<ShownRams>()
        .add_message::<RamHit>()
        .add_systems(FixedPostUpdate, detect_ram_hits.after(PhysicsSystems::Last))
        .add_systems(Update, show_ram_hits);
}

fn detect_ram_hits(
    mut rammed: MessageReader<Rammed>,
    tick: Res<SimTick>,
    mut shown: ResMut<ShownRams>,
    mut hits: MessageWriter<RamHit>,
) {
    let now = tick.0;
    shown
        .0
        .retain(|_, &mut last| last.abs_diff(now) <= RAM_HIT_TICKS);
    for ram in rammed.read() {
        let pair = (ram.rammer, ram.target);
        if shown.0.contains_key(&pair) {
            continue;
        }
        shown.0.insert(pair, now);
        hits.write(RamHit {
            rammer: ram.rammer,
            at: ram.point,
            direction: ram.direction,
            strength: (ram.closing_speed / FULL_RAM_SPEED).clamp(0.5, 2.0),
        });
    }
}

/// In the views that see the rammer: a hull hit thrown back off the nose, at the ram's
/// strength, and a spray of sparks to either side.
fn show_ram_hits(
    mut hits: MessageReader<RamHit>,
    sight: LocalSight,
    assets: Res<HitAssets>,
    mut commands: Commands,
) {
    for hit in hits.read() {
        let seeing = sight.layers_drawing(hit.rammer);
        let at = hit.at.extend(HIT_Z);
        let seed = hit.rammer.to_bits() as u32 ^ hit.at.x.to_bits() ^ hit.at.y.to_bits();
        spawn_hit(
            &mut commands,
            &assets,
            HitSurface::Hull,
            at,
            -hit.direction,
            hit.strength,
            seed,
            seeing.clone(),
        );
        for (index, side) in [hit.direction.perp(), -hit.direction.perp()]
            .into_iter()
            .enumerate()
        {
            let sparks = spawn_sparks(
                &mut commands,
                &assets,
                HitSurface::Hull,
                at,
                (side - hit.direction * 0.3).normalize(),
                hit.strength * SCRAPE_STRENGTH,
                seed.rotate_left(7 * (index as u32 + 1)),
            );
            commands.entity(sparks).insert(seeing.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Resource, Default)]
    struct Heard(usize);

    fn rammed(rammer: Entity, target: Entity) -> Rammed {
        Rammed {
            rammer,
            target,
            point: Vec2::ZERO,
            direction: Vec2::Y,
            closing_speed: 20.0,
        }
    }

    /// A ram sent again (a rollback, a grinding contact) shows once; another pair, or the
    /// same one later, shows again.
    #[test]
    fn a_ram_shows_once_per_hit() {
        let mut app = App::new();
        app.init_resource::<SimTick>()
            .init_resource::<ShownRams>()
            .init_resource::<Heard>()
            .add_message::<Rammed>()
            .add_message::<RamHit>()
            .add_systems(
                Update,
                (
                    detect_ram_hits,
                    |mut hits: MessageReader<RamHit>, mut heard: ResMut<Heard>| {
                        heard.0 += hits.read().count();
                    },
                )
                    .chain(),
            );
        let [rammer, target, other] = [(); 3].map(|_| app.world_mut().spawn_empty().id());
        let send = |app: &mut App, ram: Rammed, tick: u64| {
            app.world_mut().resource_mut::<SimTick>().0 = tick;
            app.world_mut().write_message(ram);
            app.update();
            app.world().resource::<Heard>().0
        };
        assert_eq!(send(&mut app, rammed(rammer, target), 100), 1);
        assert_eq!(send(&mut app, rammed(rammer, target), 101), 1);
        assert_eq!(send(&mut app, rammed(rammer, target), 98), 1, "a rollback");
        assert_eq!(send(&mut app, rammed(rammer, other), 101), 2);
        assert_eq!(
            send(&mut app, rammed(rammer, target), 100 + 2 * RAM_HIT_TICKS),
            3
        );
    }
}
