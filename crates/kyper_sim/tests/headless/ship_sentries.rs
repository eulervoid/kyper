//! Sentries that ships set.

use bevy::prelude::*;
use kyper_sim::health::DamageKind;
use kyper_sim::prelude::*;

use crate::common::*;

/// Where a machine stands on top of an unturned `rock`.
fn top_of(app: &App, rock: Entity) -> MachineSpot {
    let section = app.world().get::<CrossSection>(rock).unwrap();
    let (surface, normal) = section.nearest_surface(Vec2::Y * 10.0).unwrap();
    MachineSpot {
        rock,
        surface: app
            .world()
            .get::<avian2d::prelude::Position>(rock)
            .unwrap()
            .0
            + surface,
        normal,
    }
}

/// A sentry of "Owner", who set it on top of a rock at the origin and flew off, facing +Y,
/// where "Neighbour" floats in its reach. Its grudges last 2 s.
struct SentryScene {
    app: App,
    owner: Entity,
    neighbour: Entity,
    sentry: Entity,
}

fn ship_sentry_scene() -> SentryScene {
    let mut app = empty_app();
    app.world_mut().resource_mut::<SentryConfig>().grudge_ticks = 128;
    spawn_test_asteroid(&mut app, Vec2::ZERO, 4.0);
    let owner = spawn_named_ship(&mut app, "Owner", Vec2::new(0.0, 10.0));
    give_items(&mut app, owner, ItemKind::SentryKit, 1);
    app.update();
    let sentry = use_sentry_kit(&mut app, owner, Vec2::NEG_Y).expect("a sentry should be set");
    teleport(&mut app, owner, Vec2::new(0.0, -80.0));
    let neighbour = spawn_named_ship(&mut app, "Neighbour", Vec2::new(0.0, 22.0));
    app.update();
    SentryScene {
        app,
        owner,
        neighbour,
        sentry,
    }
}

impl SentryScene {
    /// Whether the sentry locks onto the neighbour within `ticks`.
    fn turns_on_neighbour(&mut self, ticks: u32) -> bool {
        let (sentry, neighbour) = (self.sentry, self.neighbour);
        happens_within(&mut self.app, ticks, |app| {
            sentry_target(app, sentry) == Some(neighbour)
        })
    }

    fn harm(&mut self, target: Entity, source: Entity, kind: DamageKind) {
        self.app
            .world_mut()
            .write_message(kyper_sim::health::Damage {
                target,
                amount: 1.0,
                point: Vec2::ZERO,
                direction: Vec2::X,
                area: HitArea::Point,
                source: Some(source),
                kind,
            });
        self.app.update();
    }

    fn spawn_owners_rig(&mut self, position: Vec2) -> Entity {
        let rock = spawn_test_asteroid(&mut self.app, position, 3.0);
        let config = self.app.world().resource::<RigConfig>().clone();
        self.app.update();
        let spot = top_of(&self.app, rock);
        let rig = kyper_sim::rig::spawn_rig(
            &mut self.app.world_mut().commands(),
            &config,
            RigKind::Mining,
            Name::new("Owner"),
            spot,
            Isometry2d::from_translation(position),
        );
        self.app.world_mut().flush();
        rig
    }
}

#[test]
fn a_ship_sets_a_sentry_that_leaves_peaceful_ships_alone() {
    let mut scene = ship_sentry_scene();
    let (owner, sentry) = (scene.owner, scene.sentry);
    assert_eq!(item_count(&scene.app, owner, ItemKind::SentryKit), 0);
    let machine = scene.app.world().get::<Machine>(sentry).unwrap();
    assert!(machine.is_working() && machine.owner.is(&Name::new("Owner")));
    assert!(
        scene.app.world().get::<LightSource>(sentry).is_some(),
        "its searchlight is on"
    );
    assert!(!scene.turns_on_neighbour(64 * 4));
    let neighbour = scene.neighbour;
    assert!(sees(&scene.app, sentry, neighbour), "it sees it");
    assert_eq!(shield(&scene.app, neighbour), 100.0);
    // Nor its owner.
    teleport(&mut scene.app, owner, Vec2::new(5.0, 15.0));
    scene.harm(sentry, owner, DamageKind::Force);
    for _ in 0..64 {
        scene.app.update();
        assert_eq!(sentry_target(&scene.app, sentry), None);
    }
}

/// Harm to its owner, to one of the owner's machines or to itself, each alone. It fires, and
/// makes peace once the last harm is long enough ago.
#[test]
fn a_ships_sentry_fires_at_a_ship_that_harmed_its_owner_or_machines() {
    type Target = fn(&mut SentryScene) -> Entity;
    let targets: [(&str, Target); 3] = [
        ("owner", |scene| scene.owner),
        ("sentry", |scene| scene.sentry),
        ("rig", |scene| scene.spawn_owners_rig(Vec2::new(60.0, 0.0))),
    ];
    for (name, target) in targets {
        let mut scene = ship_sentry_scene();
        let (sentry, neighbour) = (scene.sentry, scene.neighbour);
        let target = target(&mut scene);
        scene.harm(target, neighbour, DamageKind::Force);
        assert!(scene.turns_on_neighbour(8), "harm to its {name}");
        run_until(&mut scene.app, 120, |app| shield(app, neighbour) < 100.0);
        assert!(shield(&scene.app, neighbour) < 100.0, "it fires: {name}");
        run_until(&mut scene.app, 128, |app| {
            sentry_target(app, sentry).is_none()
        });
        assert!(!scene.turns_on_neighbour(64), "peace again: {name}");
        assert!(is_at_work(&scene.app, sentry));
    }
}

/// The last harm that counts goes with what it destroys.
#[test]
fn a_ships_sentry_avenges_a_machine_destroyed_by_one_hit() {
    let mut scene = ship_sentry_scene();
    let rig = scene.spawn_owners_rig(Vec2::new(60.0, 0.0));
    scene
        .app
        .world_mut()
        .get_mut::<Health>(rig)
        .unwrap()
        .current = 0.5;
    let neighbour = scene.neighbour;
    scene.harm(rig, neighbour, DamageKind::Force);
    assert!(scene.app.world().get_entity(rig).is_err());
    assert!(scene.turns_on_neighbour(8));
}

/// The one who closed in is to blame for a collision.
#[test]
fn a_ships_sentry_blames_the_one_who_rams() {
    use kyper_sim::health::ClosedIn;
    for (closed_in, hostile) in [(ClosedIn::Source, true), (ClosedIn::Target, false)] {
        let mut scene = ship_sentry_scene();
        let (owner, neighbour) = (scene.owner, scene.neighbour);
        scene.harm(owner, neighbour, DamageKind::Collision { closed_in });
        assert_eq!(scene.turns_on_neighbour(32), hostile, "{closed_in:?}");
    }
    // In a real one the neighbour drifts, and the owner flies into it.
    for owner_rams in [true, false] {
        let mut scene = ship_sentry_scene();
        let (owner, neighbour) = (scene.owner, scene.neighbour);
        teleport(&mut scene.app, owner, Vec2::new(12.0, 22.0));
        let (rammer, velocity) = match owner_rams {
            true => (owner, Vec2::NEG_X * 20.0),
            false => (neighbour, Vec2::X * 20.0),
        };
        set_velocity(&mut scene.app, rammer, velocity);
        run_until(&mut scene.app, 64, |app| shield(app, owner) < 100.0);
        assert!(shield(&scene.app, owner) < 100.0, "they should collide");
        assert_eq!(scene.turns_on_neighbour(16), !owner_rams);
    }
}

#[test]
fn a_ships_sentry_minds_theft_of_its_owners_things() {
    // Packing up a rig, from the first tick on.
    let mut scene = ship_sentry_scene();
    let rig = scene.spawn_owners_rig(Vec2::new(0.0, 28.0));
    let neighbour = scene.neighbour;
    teleport(&mut scene.app, neighbour, Vec2::new(10.0, 33.0));
    let aim = pos(&scene.app, rig) - pos(&scene.app, neighbour);
    let input = ShipInput {
        aim,
        beam: true,
        attach: true,
        ..default()
    };
    hold_beam(&mut scene.app, neighbour, aim, true);
    run_until(&mut scene.app, 64, |app| {
        beam_target(app, neighbour) == Some(rig)
    });
    assert_eq!(beam_target(&scene.app, neighbour), Some(rig));
    let sentry = scene.sentry;
    assert_eq!(sentry_target(&scene.app, sentry), None, "only holds it");
    scene.app.world_mut().entity_mut(neighbour).insert(input);
    assert!(scene.turns_on_neighbour(8), "packs it up");

    // Taking canisters: the owner's, and nobody's.
    for owned in [true, false] {
        let mut scene = ship_sentry_scene();
        let neighbour = scene.neighbour;
        let at = Vec2::new(0.0, 30.0);
        let canister = match owned {
            true => spawn_pushed_out_canister(&mut scene.app, "Owner", at, 10),
            false => spawn_loose_canister(&mut scene.app, at, 10),
        };
        hold_beam(&mut scene.app, neighbour, Vec2::Y, true);
        run_until(&mut scene.app, 64, |app| {
            beam_target(app, neighbour) == Some(canister)
        });
        assert_eq!(beam_target(&scene.app, neighbour), Some(canister));
        assert_eq!(scene.turns_on_neighbour(32), owned);
    }
}

/// Taking substances out of the owner's synthesizer by hand is theft; putting some in isn't.
#[test]
fn a_ships_sentry_minds_who_empties_its_owners_synthesizer() {
    let mut scene = ship_sentry_scene();
    let neighbour = scene.neighbour;
    let world = scene.app.world_mut();
    let config = world.resource::<SynthesizerConfig>().clone();
    let tug_config = world.resource::<TugConfig>().clone();
    let station = kyper_sim::synthesizer::spawn_synthesizer(
        &mut world.commands(),
        &config,
        &tug_config,
        Name::new("Owner"),
        MachineSite::InSpace(Isometry2d::from_xy(0.0, 31.0)),
    );
    scene.app.update();
    stock(&mut scene.app, station, mix(20, 0), 0);
    load_substances(&mut scene.app, neighbour, 5);
    hold_beam(&mut scene.app, neighbour, Vec2::Y, true);
    run_until(&mut scene.app, 64, |app| {
        beam_target(app, neighbour) == Some(station)
    });
    assert_eq!(beam_target(&scene.app, neighbour), Some(station));
    let canister = CarriedCanister::Towed(station);
    let kind = SubstanceKind::Brack;
    for (action, hostile) in [
        (InventoryAction::FillCanister { canister, kind }, false),
        (InventoryAction::EmptyCanister { canister, kind }, true),
    ] {
        scene
            .app
            .world_mut()
            .entity_mut(neighbour)
            .insert(ShipInput {
                aim: Vec2::Y,
                beam: true,
                inventory: Some(action),
                ..default()
            });
        assert_eq!(scene.turns_on_neighbour(32), hostile, "{action:?}");
    }
}

/// A depot's collectors count as the depot.
#[test]
fn a_ships_sentry_minds_harm_to_collectors() {
    let mut scene = ship_sentry_scene();
    let rock = spawn_test_asteroid(&mut scene.app, Vec2::new(60.0, 0.0), 3.0);
    scene.app.update();
    let spot = top_of(&scene.app, rock);
    let world = scene.app.world_mut();
    let config = world.resource::<DepotConfig>().clone();
    let tug_config = world.resource::<TugConfig>().clone();
    kyper_sim::depot::spawn_depot(
        &mut world.commands(),
        &config,
        &tug_config,
        Name::new("Owner"),
        spot,
        Isometry2d::from_xy(60.0, 0.0),
    );
    scene.app.update();
    let collector = collectors(&mut scene.app)[0];
    let neighbour = scene.neighbour;
    assert!(!scene.turns_on_neighbour(8));
    scene.harm(collector, neighbour, DamageKind::Force);
    assert!(scene.turns_on_neighbour(8));
}

#[test]
fn a_ships_sentry_fires_at_guards_and_hazards_on_sight() {
    let at = Vec2::new(8.0, 22.0);
    type Spawn = fn(&mut App, Vec2) -> Entity;
    let threats: [(&str, bool, Spawn); 9] = [
        ("guard", true, |app, at| {
            spawn_test_squad(app, GuardAlert::Search, &[at], Vec2::Y)[0]
        }),
        ("scout", true, spawn_test_scout),
        ("guard probe", true, spawn_test_guard_probe),
        ("seeker", true, spawn_test_seeker),
        ("grappler", true, spawn_test_grappler),
        ("nest", true, |app, at| spawn_test_nest(app, at).0),
        ("mine", true, spawn_test_mine),
        ("dropped mine", false, |app, at| {
            let config = app.world().resource::<MineConfig>().clone();
            let mine = kyper_sim::mine::mine_bundle(&config, MineKind::Dropped, at);
            app.world_mut().spawn(mine).id()
        }),
        ("arena's sentry", true, |app, at| {
            let rock = spawn_test_asteroid(app, at + Vec2::Y * 3.0, 3.0);
            spawn_test_sentry(app, rock, Vec2::NEG_Y)
        }),
    ];
    for (name, fires, spawn) in threats {
        let mut scene = ship_sentry_scene();
        let (sentry, neighbour) = (scene.sentry, scene.neighbour);
        scene.app.world_mut().despawn(neighbour);
        let threat = spawn(&mut scene.app, at);
        let mut locked = None;
        let has_locked = happens_within(&mut scene.app, 64 * 5, |app| {
            locked = sentry_target(app, sentry);
            locked.is_some()
        });
        assert_eq!(has_locked, fires, "{name}");
        // A nest's drone may be nearer.
        assert!(!fires || locked == Some(threat) || name == "nest", "{name}");
    }
}

/// It waits rather than shoot through a peaceful ship.
#[test]
fn a_ships_sentry_holds_its_fire_while_a_peaceful_ship_is_in_the_way() {
    let mut scene = ship_sentry_scene();
    let (sentry, neighbour) = (scene.sentry, scene.neighbour);
    let offender = spawn_named_ship(&mut scene.app, "Offender", Vec2::new(0.0, 30.0));
    scene.app.update();
    scene.harm(sentry, offender, DamageKind::Force);
    let hits_neighbour = |app: &mut App| shield(app, neighbour) < 100.0;
    assert!(!happens_within(&mut scene.app, 100, hits_neighbour));
    assert_eq!(sentry_target(&scene.app, sentry), Some(offender));
    assert_eq!(shield(&scene.app, offender), 100.0);
    teleport(&mut scene.app, neighbour, Vec2::new(12.0, 15.0));
    scene.harm(sentry, offender, DamageKind::Force);
    run_until(&mut scene.app, 64, |app| shield(app, offender) < 100.0);
    assert!(shield(&scene.app, offender) < 100.0, "a clear shot");
}

/// Not in an extraction zone, nor where its gun reaches into one, nor off a rock.
#[test]
fn a_sentry_kit_is_refused_near_extraction_zones() {
    let sets_it = |zone_at: Option<Vec2>, aim: Vec2| {
        let mut app = empty_app();
        spawn_test_asteroid(&mut app, Vec2::new(25.0, 25.0), 4.0);
        let ship = spawn_named_ship(&mut app, "Owner", Vec2::new(25.0, 34.0));
        give_items(&mut app, ship, ItemKind::SentryKit, 1);
        if let Some(at) = zone_at {
            spawn_test_zone(&mut app, at);
        }
        app.update();
        let is_set = use_sentry_kit(&mut app, ship, aim).is_some();
        let kits = item_count(&app, ship, ItemKind::SentryKit);
        assert_eq!(kits, u32::from(!is_set), "refused, it stays in the hold");
        is_set
    };
    // Cells are 50 m wide; the rock is in the middle of one, 25 m from the next.
    let (here, beside, far) = (
        Vec2::splat(25.0),
        Vec2::new(75.0, 25.0),
        Vec2::new(175.0, 25.0),
    );
    assert!(sets_it(None, Vec2::NEG_Y));
    assert!(sets_it(Some(far), Vec2::NEG_Y));
    assert!(!sets_it(Some(here), Vec2::NEG_Y), "in a zone");
    assert!(!sets_it(Some(beside), Vec2::NEG_Y), "reaches into a zone");
    assert!(!sets_it(None, Vec2::Y), "no rock in reach");
}

/// The fourth is refused until one is packed up. Shot down, it breaks up, so nobody makes a
/// whole one of it.
#[test]
fn a_ship_has_at_most_three_sentries_at_work() {
    let mut app = empty_app();
    let owner = spawn_named_ship(&mut app, "Owner", Vec2::ZERO);
    give_items(&mut app, owner, ItemKind::SentryKit, 5);
    let sides = [Vec2::X, Vec2::Y, Vec2::NEG_X, Vec2::NEG_Y];
    for side in sides {
        spawn_test_asteroid(&mut app, side * 9.0, 3.0);
    }
    app.update();
    let sentries: Vec<Option<Entity>> = sides
        .iter()
        .map(|&side| use_sentry_kit(&mut app, owner, side))
        .collect();
    assert!(sentries[..3].iter().all(Option::is_some), "{sentries:?}");
    assert_eq!(sentries[3], None);
    assert_eq!(item_count(&app, owner, ItemKind::SentryKit), 2);

    let ticks = app.world().resource::<MachineConfig>().pack_ticks;
    let packed = sentries[1].unwrap();
    pack_up(&mut app, owner, packed, ticks + 5).expect("packed up");
    assert_eq!(item_count(&app, owner, ItemKind::SentryKit), 3);
    app.update();
    let again = use_sentry_kit(&mut app, owner, Vec2::NEG_Y);
    assert!(again.is_some(), "room for another");

    let shot = sentries[0].unwrap();
    hit(&mut app, shot, 1000.0);
    app.update();
    app.update();
    assert!(app.world().get_entity(shot).is_err());
    assert_eq!(app.world().get(owner), Some(&SentriesAtWork(2)));
}

/// Dead and dark once its owner is destroyed, out of the arena or gone, but not while the
/// owner is in the arms of their transport.
#[test]
fn a_ships_sentry_goes_dead_without_its_owner() {
    type Leave = fn(&mut App, Entity);
    let ways: [(&str, bool, Leave); 4] = [
        ("destroyed", true, destroy_ship),
        ("extracted", true, |app, owner| {
            app.world_mut()
                .entity_mut(owner)
                .insert(ShipInactive::Extracted {
                    banked: Substances::NONE,
                });
        }),
        ("disconnected", true, |app, owner| {
            app.world_mut().despawn(owner);
        }),
        ("aboard", false, |app, owner| {
            app.world_mut()
                .entity_mut(owner)
                .insert(ShipInactive::Aboard);
        }),
    ];
    for (name, dead, leave) in ways {
        let mut scene = ship_sentry_scene();
        leave(&mut scene.app, scene.owner);
        for _ in 0..3 {
            scene.app.update();
        }
        let is_dark = scene.app.world().get::<LightSource>(scene.sentry).is_none();
        assert_eq!(is_at_work(&scene.app, scene.sentry), !dead, "{name}");
        assert_eq!(is_dark, dead, "{name}");
    }
}

/// Nobody packs up the arena's, working or dead.
#[test]
fn the_arenas_sentries_cant_be_packed_up() {
    let mut app = empty_app();
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 12.0), 3.0);
    let sentry = spawn_test_sentry(&mut app, rock, Vec2::NEG_Y);
    app.world_mut().get_mut::<Machine>(sentry).unwrap().state = MachineState::Loose;
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    assert_eq!(pack_up(&mut app, ship, sentry, 32), None);
    assert_eq!(beam_target(&app, ship), Some(sentry));
    assert_eq!(packing(&app, ship), Packing::Idle);
}

/// The same scene as [`ai_keeps_out_of_a_sentrys_reach`]: a peaceful sentry doesn't keep a pilot
/// from the pickup in front of it; one hostile to it does.
#[test]
fn ai_avoids_a_ships_sentry_only_while_it_is_hostile() {
    for hostile in [false, true] {
        let mut app = empty_app();
        let mount = spawn_test_asteroid(&mut app, Vec2::ZERO, 4.0);
        // It has to be there for its sentry to work.
        spawn_named_ship(&mut app, "Owner", Vec2::new(0.0, -200.0));
        let config = app.world().resource::<SentryConfig>().clone();
        app.update();
        let spot = top_of(&app, mount);
        let sentry = kyper_sim::sentry::spawn_ship_sentry(
            &mut app.world_mut().commands(),
            &config,
            Name::new("Owner"),
            spot,
            Isometry2d::IDENTITY,
        );
        app.world_mut().flush();
        let ai = spawn_test_ai(&mut app, Vec2::new(-19.0, 31.5));
        app.world_mut().entity_mut(ai).insert(Name::new("Pilot"));
        // Too far to beam before the pilot has seen the sentry.
        spawn_test_pickup(&mut app, Vec2::new(-2.0, 18.0), test_substances(5));
        spawn_test_pickup(&mut app, Vec2::new(20.0, 33.5), test_substances(3));
        if hostile {
            app.world_mut().write_message(kyper_sim::health::Damage {
                target: sentry,
                amount: 1.0,
                point: Vec2::ZERO,
                direction: Vec2::X,
                area: HitArea::Point,
                source: Some(ai),
                kind: DamageKind::Force,
            });
        }
        run_until(&mut app, 64 * 20, |app| held_substances(app, ai) > 0);
        let expected = if hostile { 3 } else { 5 };
        assert!(is_at_work(&app, sentry));
        assert_eq!(held_substances(&app, ai), expected, "hostile: {hostile}");
        assert_eq!(shield(&app, ai), 100.0);
    }
}
