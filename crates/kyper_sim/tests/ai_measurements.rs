//! Measurements of the AI pilots, and of what they cost: they print numbers to compare before and
//! after a change, or check what holds only over many matches. All are ignored, as they take long.
//! Run one with `cargo test --release --workspace --test ai_measurements <name> -- --ignored --nocapture`.

use std::time::Duration;

// The headless tests use the rest.
#[allow(dead_code)]
mod common;

use bevy::prelude::*;
use common::*;
use kyper_sim::arena::{ArenaConfig, ArenaPart};
use kyper_sim::prelude::*;

/// Full field, AI only, three simulated minutes. Run with `--ignored --nocapture` to see
/// what the AI got up to and how long a tick takes; `KYPER_SEED=<n>` plays another world.
#[test]
#[ignore]
fn soak_ai_match() {
    soak(GuardSchedule::Clock);
}

/// The same soak without the Guards, to compare.
#[test]
#[ignore]
fn soak_ai_match_without_guards() {
    soak(GuardSchedule::Absent);
}

/// 4 AI ships for the 3 simulated minutes of a match just longer than that, so the
/// Guards' alert runs its whole course; prints what they did.
fn soak(guards: GuardSchedule) {
    let seed = std::env::var("KYPER_SEED")
        .ok()
        .and_then(|seed| seed.parse().ok())
        .unwrap_or(0x6b_7970_6572);
    let mut app = match_app(MatchSettings {
        ai_count: 4,
        duration: Duration::from_secs(181),
        seed: Some(seed),
        ..default()
    });
    app.world_mut().resource_mut::<GuardConfig>().schedule = guards;
    let started = std::time::Instant::now();
    let ticks = 64 * 180;
    let mut played = 0;
    let mut goals: std::collections::HashMap<&'static str, u32> = Default::default();
    let mut guards_in = std::collections::HashSet::new();
    let mut guards_lost = std::collections::HashSet::new();
    let mut probes_dropped = std::collections::HashSet::new();
    // Ticks a ship was known to the Guards, by how they last learned of it.
    let mut intel: std::collections::HashMap<&'static str, u32> = Default::default();
    let mut scouts = std::collections::HashMap::new();
    let mut scouts_in = 0;
    let mut scouts_lost = 0;
    let mut signals_done = 0;
    let mut signals_stopped = 0;
    for _ in 0..ticks {
        app.update();
        if match_state(&app) != MatchState::Running {
            break;
        }
        played += 1;
        // Only ships still in play: a destroyed or extracted pilot keeps its last goal.
        let mut q = app
            .world_mut()
            .query_filtered::<&AiPilot, Without<ShipInactive>>();
        for pilot in q.iter(app.world()) {
            *goals.entry(goal_name(pilot.goal)).or_default() += 1;
        }
        let mut q = app
            .world_mut()
            .query_filtered::<(Entity, Has<ShipInactive>), With<GuardShip>>();
        for (guard, wrecked) in q.iter(app.world()) {
            guards_in.insert(guard);
            if wrecked {
                guards_lost.insert(guard);
            }
        }
        let mut q = app.world_mut().query_filtered::<Entity, With<GuardProbe>>();
        probes_dropped.extend(q.iter(app.world()));
        for contact in app.world().resource::<GuardIntel>().contacts() {
            let source = match contact.source {
                IntelSource::Sighted { .. } => "sighted",
                IntelSource::Heard { .. } => "heard",
                IntelSource::Probed { .. } => "probed",
                IntelSource::Scouted { .. } => "scouted",
            };
            *intel.entry(source).or_default() += 1;
        }
        // Each scout's state last tick: one gone is shot down (they only leave that way),
        // one that went from signalling to shadowing finished its signal.
        let mut q = app.world_mut().query::<(Entity, &GuardScout)>();
        let now: std::collections::HashMap<Entity, GuardScout> =
            q.iter(app.world()).map(|(e, scout)| (e, *scout)).collect();
        for (scout, before) in &scouts {
            match (before, now.get(scout)) {
                (_, None) => scouts_lost += 1,
                (GuardScout::Signalling { .. }, Some(GuardScout::Shadowing { .. })) => {
                    signals_done += 1
                }
                _ => {}
            }
            if matches!(before, GuardScout::Signalling { .. })
                && !matches!(
                    now.get(scout),
                    Some(GuardScout::Signalling { .. } | GuardScout::Shadowing { .. })
                )
            {
                signals_stopped += 1;
            }
        }
        scouts_in += now.keys().filter(|e| !scouts.contains_key(e)).count();
        scouts = now;
    }
    let elapsed = started.elapsed();
    println!(
        "{played} ticks in {elapsed:?} ({:?}/tick)",
        elapsed / played.max(1)
    );
    println!("goal ticks: {goals:?}");
    println!(
        "guards: {} came in, {} destroyed",
        guards_in.len(),
        guards_lost.len()
    );
    println!(
        "guard probes: {} dropped, {} left; intel ticks: {intel:?}",
        probes_dropped.len(),
        guard_probes(&mut app).len()
    );
    println!(
        "scouts: {scouts_in} came in, {scouts_lost} shot down; \
         {signals_done} signals finished, {signals_stopped} stopped"
    );
    // Ended early (every AI ship out): what it left.
    if let Some(results) = app.world().get_resource::<MatchResults>() {
        for ship in &results.ships {
            println!(
                "{} banked {} {:?}",
                ship.name,
                ship.haul.extracted.substances.units(),
                ship.fate
            );
        }
    }
    let mut q = app
        .world_mut()
        .query_filtered::<(&Hold, &Haul, &Health, Option<&ShipInactive>), With<AiPilot>>();
    let mut banked = 0;
    for (hold, haul, health, inactive) in q.iter(app.world()) {
        banked += haul.extracted.substances.units();
        let gear = hold.gear();
        println!(
            "substances {} banked {} health {:.0} inactive {:?} items {} spare weapons {:?}",
            hold.substances().units(),
            haul.extracted.substances.units(),
            health.current,
            inactive,
            gear.items.len(),
            gear.weapons
        );
    }
    println!("banked in all: {banked}");
    println!("loose substances: {}", loose_units(&mut app));
    let loose_gear = app
        .world_mut()
        .query::<&Pickup>()
        .iter(app.world())
        .filter(|pickup| !matches!(pickup, Pickup::Substances { .. }))
        .count();
    let canister_units: u32 = canisters(&mut app)
        .iter()
        .map(|(_, canister)| canister.substances.units())
        .sum();
    println!("loose gear: {loose_gear}, units in canisters: {canister_units}");
}

fn is_out(app: &App, ship: Entity) -> bool {
    app.world().get::<ShipInactive>(ship).is_some()
}

/// A field for a fight: a few rocks between and around two ships 24 m apart, laid out by
/// `seed`, which also seeds the pilots' choices.
fn duel_app(seed: u64) -> App {
    use rand::{RngExt, SeedableRng};
    let mut app = empty_app();
    app.insert_resource(SimRng::from_seed(seed));
    let mut layout = rand::rngs::StdRng::seed_from_u64(seed);
    let mut rocks: Vec<Vec2> = Vec::new();
    while rocks.len() < 8 {
        let spot = Vec2::from_angle(layout.random_range(0.0..std::f32::consts::TAU))
            * layout.random_range(8.0..60.0);
        let clear = rocks.iter().all(|rock| rock.distance(spot) > 14.0)
            && [-12.0, 12.0]
                .iter()
                .all(|&x| spot.distance(Vec2::new(x, 0.0)) > 9.0);
        if clear {
            spawn_test_asteroid(&mut app, spot, layout.random_range(3.0..5.0));
            rocks.push(spot);
        }
    }
    app
}

#[derive(Debug, Default, Clone, Copy)]
struct DuelTally {
    won: u32,
    lost: u32,
    undecided: u32,
    /// Of those won and lost, how many destroyed a ship that had lost a part before.
    broke_first: u32,
}

/// Duels between a pilot with `weapon` and a [`StationaryFighter`] with `enemy_weapon`, a
/// shield charge each, from both sides on each of `seeds`, 60 s at most. Won and lost by
/// the first.
fn duel_over_seeds(
    seeds: std::ops::Range<u64>,
    weapon: WeaponKind,
    enemy_weapon: WeaponKind,
) -> DuelTally {
    let duels: Vec<(u64, f32)> = seeds
        .flat_map(|seed| [(seed, -12.0), (seed, 12.0)])
        .collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let tally = std::sync::Mutex::new(DuelTally::default());
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    std::thread::scope(|scope| {
        for _ in 0..threads.min(duels.len()) {
            scope.spawn(|| {
                while let Some(&(seed, x)) =
                    duels.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    let mut app = duel_app(seed);
                    // The left one goes first in every system, so they swap that too.
                    let left = spawn_test_ai(&mut app, Vec2::new(-12.0, 0.0));
                    let right = spawn_test_ai(&mut app, Vec2::new(12.0, 0.0));
                    let (pilot, enemy) = if x < 0.0 {
                        (left, right)
                    } else {
                        (right, left)
                    };
                    app.world_mut().entity_mut(enemy).insert(StationaryFighter);
                    fit_weapon(&mut app, pilot, weapon);
                    fit_weapon(&mut app, enemy, enemy_weapon);
                    app.update();
                    give_items(&mut app, pilot, ItemKind::ShieldCharge, 1);
                    give_items(&mut app, enemy, ItemKind::ShieldCharge, 1);
                    let is_over = |app: &mut App| is_out(app, pilot) || is_out(app, enemy);
                    if !happens_within(&mut app, 64 * 60, is_over) {
                        tally.lock().unwrap().undecided += 1;
                        continue;
                    }
                    let broke_first = [pilot, enemy].into_iter().any(|ship| {
                        is_out(&app, ship)
                            && part_conditions(&app, ship, |_| true)
                                .iter()
                                .any(Health::is_gone)
                    });
                    let mut tally = tally.lock().unwrap();
                    tally.broke_first += u32::from(broke_first);
                    match (is_out(&app, pilot), is_out(&app, enemy)) {
                        (false, true) => tally.won += 1,
                        (true, false) => tally.lost += 1,
                        (true, true) | (false, false) => tally.undecided += 1,
                    }
                }
            });
        }
    });
    tally.into_inner().unwrap()
}

/// How pilots do against the stationary ones they used to be, for pairs of weapons that take
/// each other on (a laser flees a gun). Run with `--ignored --nocapture`.
#[test]
#[ignore]
fn ai_duels() {
    use WeaponKind::{Cannon, ChargeCannon, GrenadeLauncher, MiningLaser};
    for (weapon, enemy_weapon) in [
        (Cannon, Cannon),
        (ChargeCannon, ChargeCannon),
        (ChargeCannon, Cannon),
        (Cannon, ChargeCannon),
        (GrenadeLauncher, GrenadeLauncher),
        (Cannon, GrenadeLauncher),
        (GrenadeLauncher, Cannon),
        (MiningLaser, MiningLaser),
    ] {
        let tally = duel_over_seeds(0..24, weapon, enemy_weapon);
        println!("{weapon:?} against a stationary {enemy_weapon:?}: {tally:?}");
    }
}

/// With the same weapon, aim and reaction time, a pilot that moves in a fight beats one that
/// stays put clearly more often than not. Many duels stay undecided, as the loser gets away
/// behind the rocks. The ship that loses mostly loses an engine, jets or a pod first (about
/// three in four over many duels; the bar is lower, as only some ten of these are decided).
/// It wins about three in ten, so with fewer seeds chance alone would miss the bar too often.
/// A measurement: anything that shifts a random draw rolls it anew. Run with `--ignored`.
#[test]
#[ignore]
fn ai_beats_a_stationary_fighter() {
    let tally = duel_over_seeds(0..16, WeaponKind::Cannon, WeaponKind::Cannon);
    assert!(
        tally.won >= 4 && tally.won >= 2 * tally.lost,
        "a clear lead: {tally:?}"
    );
    assert!(
        3 * tally.broke_first >= tally.won + tally.lost,
        "a part often breaks before the ship does: {tally:?}"
    );
}

/// How a test shooter aims at a moving ship.
#[derive(Debug, Clone, Copy)]
enum ShooterAim {
    /// Right at it.
    Straight,
    /// Where it will be if it flies on as it does.
    Led,
}

/// The share of its damage a still shooter with `weapon` lands on a pilot fighting it, over
/// 20 s on each of 6 seeds, never misjudging. Neither wears down.
fn damage_share_landed(weapon: WeaponKind, aim: ShooterAim, stationary: bool) -> f32 {
    use avian2d::prelude::{LinearVelocity, Position};
    let seeds: Vec<u64> = (0..6).collect();
    let shares: Vec<f32> = std::thread::scope(|scope| {
        let runs: Vec<_> = seeds
            .iter()
            .map(|&seed| {
                scope.spawn(move || {
                    let mut app = duel_app(seed);
                    // It stands its ground against any weapon.
                    app.world_mut().resource_mut::<AiConfig>().flee_odds = 0.0;
                    let shooter = spawn_test_ship(&mut app, Vec2::new(-12.0, 0.0));
                    let pilot = spawn_test_ai(&mut app, Vec2::new(12.0, 0.0));
                    fit_weapon(&mut app, shooter, weapon);
                    if stationary {
                        app.world_mut().entity_mut(pilot).insert(StationaryFighter);
                    }
                    let muzzle_speed = match weapon {
                        WeaponKind::MiningLaser => f32::INFINITY,
                        WeaponKind::Cannon => app.world().resource::<CannonConfig>().muzzle_speed,
                        WeaponKind::ChargeCannon => {
                            app.world().resource::<ChargeCannonConfig>().muzzle_speed
                        }
                        WeaponKind::GrenadeLauncher => {
                            app.world().resource::<GrenadeLauncherConfig>().muzzle_speed
                        }
                        WeaponKind::IonCannon => {
                            app.world().resource::<IonCannonConfig>().muzzle_speed
                        }
                    };
                    // Slow enough not to overheat, or long enough for a full charge.
                    let (period, held) = match weapon {
                        WeaponKind::MiningLaser => (1, 1),
                        WeaponKind::Cannon => (32, 1),
                        WeaponKind::ChargeCannon => (132, 98),
                        WeaponKind::GrenadeLauncher => (100, 1),
                        WeaponKind::IonCannon => (50, 1),
                    };
                    let mut fired = std::collections::HashMap::new();
                    let mut landed = 0.0;
                    for tick in 0..64 * 20 {
                        let (here, velocity) = (
                            app.world().get::<Position>(shooter).unwrap().0,
                            app.world().get::<LinearVelocity>(shooter).unwrap().0,
                        );
                        let (target, target_velocity) = (
                            app.world().get::<Position>(pilot).unwrap().0,
                            app.world().get::<LinearVelocity>(pilot).unwrap().0,
                        );
                        let offset = target - here;
                        let lead = match aim {
                            ShooterAim::Straight => Vec2::ZERO,
                            ShooterAim::Led => {
                                (target_velocity - velocity) * (offset.length() / muzzle_speed)
                            }
                        };
                        app.world_mut().entity_mut(shooter).insert(ShipInput {
                            aim: offset + lead,
                            fire: tick % period < held,
                            brake: true,
                            ..default()
                        });
                        app.update();
                        for ship in [shooter, pilot] {
                            let mut shield = app.world_mut().get_mut::<Shield>(ship).unwrap();
                            if ship == pilot {
                                landed += shield.max - shield.charge;
                            }
                            shield.charge = shield.max;
                        }
                        let mut shots = app.world_mut().query::<&Projectile>();
                        for shot in shots.iter(app.world()).filter(|p| p.shooter == shooter) {
                            fired.insert(
                                shot.fired_tick,
                                match shot.payload {
                                    Payload::Impact { damage, .. } => damage,
                                    Payload::Ion { shield_damage, .. } => shield_damage,
                                    Payload::Burst(Burst::Blast(blast)) => blast.damage,
                                    Payload::Burst(Burst::Emp(_)) => 0.0,
                                },
                            );
                        }
                    }
                    landed / fired.values().sum::<f32>()
                })
            })
            .collect();
        runs.into_iter().map(|run| run.join().unwrap()).collect()
    });
    shares.iter().sum::<f32>() / shares.len() as f32
}

/// How much harder pilots are to hit than the stationary ones they used to be. Run with
/// `--ignored --nocapture`.
#[test]
#[ignore]
fn ai_hit_chances() {
    use WeaponKind::{Cannon, ChargeCannon, GrenadeLauncher};
    for weapon in [Cannon, ChargeCannon, GrenadeLauncher] {
        for aim in [ShooterAim::Straight, ShooterAim::Led] {
            println!(
                "{weapon:?} aimed {aim:?}: {:.0} % of its damage lands on a moving pilot, {:.0} % on a stationary one",
                100.0 * damage_share_landed(weapon, aim, false),
                100.0 * damage_share_landed(weapon, aim, true),
            );
        }
    }
}

/// The damage per second a pilot with `weapon` fires in a fight and lands on a ship that
/// strafes back and forth, over 30 s on each of 6 seeds. Neither wears down.
fn damage_rates_in_a_fight(weapon: WeaponKind) -> (f32, f32) {
    const SECS: u32 = 30;
    let seeds: Vec<u64> = (0..6).collect();
    let totals: Vec<(f32, f32)> = std::thread::scope(|scope| {
        let runs: Vec<_> = seeds
            .iter()
            .map(|&seed| {
                scope.spawn(move || {
                    let mut app = duel_app(seed);
                    // It stands its ground against any weapon.
                    app.world_mut().resource_mut::<AiConfig>().flee_odds = 0.0;
                    let pilot = spawn_test_ai(&mut app, Vec2::new(-12.0, 0.0));
                    let target = spawn_test_ship(&mut app, Vec2::new(12.0, 0.0));
                    fit_weapon(&mut app, pilot, weapon);
                    let mut fired = std::collections::HashMap::new();
                    let mut landed = 0.0;
                    for tick in 0..64 * SECS {
                        let way = if tick / 64 % 2 == 0 { 1.0 } else { -1.0 };
                        app.world_mut().entity_mut(target).insert(ShipInput {
                            steering: Steering::Absolute {
                                thrust: Vec2::Y * way,
                            },
                            ..default()
                        });
                        app.update();
                        for ship in [pilot, target] {
                            let mut shield = app.world_mut().get_mut::<Shield>(ship).unwrap();
                            if ship == target {
                                landed += shield.max - shield.charge;
                            }
                            shield.charge = shield.max;
                        }
                        let mut shots = app.world_mut().query::<&Projectile>();
                        for shot in shots.iter(app.world()).filter(|p| p.shooter == pilot) {
                            let damage = match shot.payload {
                                Payload::Impact { damage, .. } => damage,
                                Payload::Ion { shield_damage, .. } => shield_damage,
                                Payload::Burst(Burst::Blast(blast)) => blast.damage,
                                Payload::Burst(Burst::Emp(_)) => 0.0,
                            };
                            fired.insert(shot.fired_tick, damage);
                        }
                    }
                    (fired.values().sum::<f32>(), landed)
                })
            })
            .collect();
        runs.into_iter().map(|run| run.join().unwrap()).collect()
    });
    let secs = (SECS as usize * totals.len()) as f32;
    let (fired, landed) = totals
        .iter()
        .fold((0.0, 0.0), |sum, run| (sum.0 + run.0, sum.1 + run.1));
    (fired / secs, landed / secs)
}

/// What pilots fire and land in a fight, against the sustained rate they reckon with when
/// they weigh one. Run with `--ignored --nocapture`.
#[test]
#[ignore]
fn ai_damage_rates() {
    use WeaponKind::{Cannon, ChargeCannon, GrenadeLauncher};
    for weapon in [Cannon, ChargeCannon, GrenadeLauncher] {
        let (fired, landed) = damage_rates_in_a_fight(weapon);
        println!("{weapon:?}: fires {fired:.1} damage a second, lands {landed:.1}");
    }
}

/// A pilot in a fight is harder to hit than one that stays put, but not out of a player's
/// reach: shots aimed right at it hit now and then, well led ones often. A measurement: anything
/// that shifts a random draw rolls it anew. Run with `--ignored`.
#[test]
#[ignore]
fn ai_in_a_fight_is_harder_to_hit_but_not_untouchable() {
    let straight = damage_share_landed(WeaponKind::Cannon, ShooterAim::Straight, false);
    let stationary = damage_share_landed(WeaponKind::Cannon, ShooterAim::Straight, true);
    let led = damage_share_landed(WeaponKind::Cannon, ShooterAim::Led, false);
    assert!(
        (0.2..stationary * 0.75).contains(&straight) && led > 0.5,
        "{straight} of the damage aimed straight and {led} of the led damage lands on a moving \
         pilot, {stationary} aimed straight on a stationary one"
    );
}

fn goal_name(goal: AiGoal) -> &'static str {
    match goal {
        AiGoal::Idle => "idle",
        AiGoal::ShootSeeker { .. } => "shoot seeker",
        AiGoal::ShootScout { .. } => "shoot scout",
        AiGoal::ShootDrone { .. } => "shoot drone",
        AiGoal::Flee { .. } => "flee",
        AiGoal::Engage { .. } => "engage",
        AiGoal::TakeCover { .. } => "take cover",
        AiGoal::Ambush { .. } => "ambush",
        AiGoal::Search { .. } => "search",
        AiGoal::CallTransport { .. } => "call transport",
        AiGoal::Evacuate { .. } => "evacuate",
        AiGoal::Stash { .. } => "stash",
        AiGoal::SetMachine { .. } => "set machine",
        AiGoal::TendRig { .. } => "tend rig",
        AiGoal::PackMachine { .. } => "pack machine",
        AiGoal::StealMachine { .. } => "steal machine",
        AiGoal::TakeCanister { .. } => "take canister",
        AiGoal::Guard { .. } => "guard",
        AiGoal::Raid { .. } => "raid",
        AiGoal::Collect { .. } => "collect",
        AiGoal::Salvage { .. } => "salvage",
        AiGoal::Mine { .. } => "mine",
        AiGoal::Wander { .. } => "wander",
    }
}

/// How the AI pilots do, over many seeds, to tell whether a change to them made them
/// better: a single match diverges too much from the next to judge by. Plays a real match
/// (4 AI ships, the default length and megastructure, the Guards on the clock) for each of
/// the seeds 1 to `KYPER_SCORECARD_SEEDS` (16), as many at once as the machine has cores,
/// and prints the mean, spread and range of each measure over the seeds.
/// `KYPER_SCORECARD_DETAIL=1` also prints each seed's numbers, to see which seeds a change
/// moved; `KYPER_SCORECARD_RIG_CHANCE` sets the odds of a starting rig.
/// `KYPER_SCORECARD_GUARDS=absent` leaves the Guards out (or names a stage, as in
/// `GuardSchedule::parse`). `KYPER_SCORECARD_PLAYER=1` replaces one AI ship with a stand-in
/// for a player, on the free loadout ([`spawn_stand_in_player`]).
/// Each pilot flies one run, so its fate is that run's; `KYPER_SCORECARD_NEXT_RUNS=1` lets
/// them fly on (`AiConfig::next_run`), to see how many are in play late in a match: then a
/// fate is the last run's.
/// Run with `--release -- --ignored --nocapture`.
#[test]
#[ignore]
fn ai_scorecard() {
    let seed_count: u64 = std::env::var("KYPER_SCORECARD_SEEDS")
        .ok()
        .and_then(|count| count.parse().ok())
        .unwrap_or(16);
    let seeds: Vec<u64> = (1..=seed_count).collect();
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .min(seeds.len());
    let started = std::time::Instant::now();
    let next_seed = std::sync::atomic::AtomicUsize::new(0);
    let scores = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some(&seed) =
                    seeds.get(next_seed.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    let score = play_scored_match(seed);
                    scores.lock().unwrap().push(score);
                }
            });
        }
    });
    let mut scores = scores.into_inner().unwrap();
    scores.sort_by_key(|score| score.seed);
    let settings = scored_match_settings(0);
    let ticks: u32 = scores.iter().map(|score| score.ticks).sum();
    let ticking: Duration = scores.iter().map(|score| score.elapsed).sum();
    println!(
        "AI scorecard: seeds 1–{seed_count}, {} AI ships, {} s matches, Guards {:?}; \
         {:.1} s on {threads} threads, {:?}/tick",
        settings.ai_count,
        settings.duration.as_secs(),
        scored_guard_schedule(),
        started.elapsed().as_secs_f32(),
        ticking / ticks.max(1)
    );
    if std::env::var_os("KYPER_SCORECARD_DETAIL").is_some() {
        for score in &scores {
            println!("  {score:?}");
        }
    }

    println!("{:<28}{:>8}{:>8}{:>8}{:>8}", "", "mean", "sd", "min", "max");
    let row = |label: &str, values: Vec<f64>, unit: &str| {
        let count = values.len().max(1) as f64;
        let mean = values.iter().sum::<f64>() / count;
        let variance =
            values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (count - 1.0).max(1.0);
        let min = values.iter().copied().fold(f64::INFINITY, f64::min);
        let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let cell = |value: f64| format!("{value:.1}{unit}");
        println!(
            "{label:<28}{:>8}{:>8}{:>8}{:>8}",
            cell(mean),
            cell(variance.sqrt()),
            cell(min),
            cell(max)
        );
    };
    let per_pilot = |count: fn(&MatchScore) -> u32| {
        scores
            .iter()
            .map(|score| count(score) as f64 / score.pilots.max(1) as f64)
            .collect::<Vec<_>>()
    };
    let share = |count: fn(&MatchScore) -> u32| {
        per_pilot(count)
            .into_iter()
            .map(|share| share * 100.0)
            .collect::<Vec<_>>()
    };
    row("credits banked per pilot", per_pilot(|s| s.credits), "");
    row("pilots out", share(|s| s.out), "%");
    row("destroyed by the Guards", share(|s| s.by_guards), "%");
    row("destroyed by rivals", share(|s| s.by_rivals), "%");
    row("destroyed by the arena", share(|s| s.by_arena), "%");
    row("stranded at time-out", share(|s| s.stranded), "%");
    row(
        "destroyed on the way out",
        share(|s| s.trouble.deaths_on_way_out),
        "%",
    );
    let count = |count: fn(&MatchScore) -> u32| {
        scores
            .iter()
            .map(|score| count(score) as f64)
            .collect::<Vec<_>>()
    };
    row("rivals destroyed by AI", count(|s| s.by_rivals), "");
    row(
        "Guards destroyed by AI",
        count(|s| s.kills - s.by_rivals),
        "",
    );
    row("rigs set by AI", count(|s| s.rigs.len() as u32), "");
    let rigs = || scores.iter().flat_map(|score| &score.rigs);
    let per_rig = |label: &str, value: fn(&RigRecord) -> u32| {
        row(label, rigs().map(|rig| value(rig) as f64).collect(), "");
    };
    per_rig("canisters out per rig", |rig| rig.canisters_out);
    per_rig("  fetched by its pilot", |rig| rig.fetched);
    per_rig("  fetched by others", |rig| rig.fetched_by_others);
    per_rig("credits fetched per rig", |rig| rig.credits_fetched);
    row(
        "mining operations",
        count(|s| s.operations.seen_by.len() as u32),
        "",
    );
    row(
        "  pilots who saw another's",
        share(|s| s.operations.pilots_who_saw_one()),
        "%",
    );
    row("  machines stolen", count(|s| s.operations.stolen), "");
    row("match length (s)", count(|s| s.ticks / 64), "");
    row("in play at 1/4", count(|s| s.in_play[0]), "");
    row("in play at 1/2", count(|s| s.in_play[1]), "");
    row("in play at 3/4", count(|s| s.in_play[2]), "");
    let per_pilot_minute = |events: &dyn Fn(&MatchScore) -> u32| {
        scores
            .iter()
            .map(|score| {
                let pilot_ticks: u32 = score.goal_ticks.values().sum();
                events(score) as f64 * 64.0 * 60.0 / pilot_ticks.max(1) as f64
            })
            .collect::<Vec<_>>()
    };
    // Each per pilot and minute in play, so living longer doesn't look like flying worse.
    row(
        "rock hits /min",
        per_pilot_minute(&|s| s.trouble.hits_by(HitCause::Rock)),
        "",
    );
    row(
        "rock bumps /min",
        per_pilot_minute(&|s| s.trouble.bumps.values().sum()),
        "",
    );
    row(
        "seconds stalled /min",
        per_pilot_minute(&|s| s.trouble.stalled_ticks.values().sum())
            .into_iter()
            .map(|ticks| ticks / 64.0)
            .collect(),
        "",
    );
    row(
        "seconds grappled /min",
        per_pilot_minute(&|s| s.trouble.grappled_ticks)
            .into_iter()
            .map(|ticks| ticks / 64.0)
            .collect(),
        "",
    );
    let goals: std::collections::BTreeSet<&str> = scores
        .iter()
        .flat_map(|score| score.goal_ticks.keys().copied())
        .collect();
    for goal in goals {
        let shares = scores
            .iter()
            .map(|score| {
                let pilot_ticks: u32 = score.goal_ticks.values().sum();
                let ticks = score.goal_ticks.get(goal).copied().unwrap_or(0);
                ticks as f64 * 100.0 / pilot_ticks.max(1) as f64
            })
            .collect();
        row(&format!("time on {goal}"), shares, "%");
    }

    print_scores_by_temperament(&scores);

    let mut trouble = PilotTrouble::default();
    for score in &scores {
        trouble.add(&score.trouble);
    }
    println!("all seeds together, in ticks or times, by the goal the pilot was on:");
    println!("  hits: {:?}", trouble.hits);
    println!("  destroyed: {:?}", trouble.deaths);
    println!("  destroyed while grappled: {}", trouble.deaths_grappled);
    println!(
        "  destroyed by other pilots: {} blown up, {} left derelict",
        trouble.blown_up_by_pilots, trouble.left_derelict_by_pilots
    );
    println!("  bumps into rocks: {:?}", trouble.bumps);
    println!("  stalled ticks: {:?}", trouble.stalled_ticks);
    let guard_minutes = trouble.guard_ticks as f32 / (64.0 * 60.0);
    println!(
        "  Guards: {:.2} rock hits and {:.2} bumps per ship and minute, over {guard_minutes:.0} minutes",
        trouble.guard_rock_hits as f32 / guard_minutes,
        trouble.guard_bumps as f32 / guard_minutes
    );
}

/// One column per temperament, over all pilots of it in all matches. Every match has one of
/// each, so they are compared under the same conditions.
fn print_scores_by_temperament(scores: &[MatchScore]) {
    let mut pilots: std::collections::BTreeMap<Temperament, Vec<&PilotScore>> = Default::default();
    for pilot in scores.iter().flat_map(|score| &score.by_pilot) {
        pilots.entry(pilot.temperament).or_default().push(pilot);
    }
    let row = |label: &str, cell: &dyn Fn(&[&PilotScore]) -> String| {
        print!("{label:<28}");
        for pilots in pilots.values() {
            print!("{:>14}", cell(pilots));
        }
        println!();
    };
    println!("by temperament (± one standard error):");
    row("", &|pilots| format!("{:?}", pilots[0].temperament));
    let mean = |pilots: &[&PilotScore], value: fn(&PilotScore) -> f64| {
        let count = pilots.len() as f64;
        let mean = pilots.iter().map(|p| value(p)).sum::<f64>() / count;
        let squares: f64 = pilots.iter().map(|p| (value(p) - mean).powi(2)).sum();
        let error = (squares / (count - 1.0).max(1.0) / count).sqrt();
        format!("{mean:.1} ± {error:.1}")
    };
    row("credits banked", &|pilots| {
        mean(pilots, |p| p.credits as f64)
    });
    row("worth taken in", &|pilots| {
        mean(pilots, |p| p.taken_in as f64)
    });
    row("worth brought out", &|pilots| {
        mean(pilots, |p| p.brought_out as f64)
    });
    row("worth gained", &|pilots| {
        mean(pilots, |p| p.brought_out as f64 - p.taken_in as f64)
    });
    let share = |pilots: &[&PilotScore], counts: &dyn Fn(&ShipFate) -> bool| {
        let share = pilots.iter().filter(|p| counts(&p.fate)).count() as f64 / pilots.len() as f64;
        let error = (share * (1.0 - share) / pilots.len() as f64).sqrt();
        format!("{:.1} ± {:.1}%", share * 100.0, error * 100.0)
    };
    row("out", &|pilots| {
        share(pilots, &|fate| *fate == ShipFate::Extracted)
    });
    row("destroyed by the Guards", &|pilots| {
        share(pilots, &|fate| {
            matches!(
                fate,
                ShipFate::Destroyed {
                    by: Some(Killer::Guards)
                }
            )
        })
    });
    row("destroyed by rivals", &|pilots| {
        share(pilots, &|fate| {
            matches!(
                fate,
                ShipFate::Destroyed {
                    by: Some(Killer::Ship(_))
                }
            )
        })
    });
    row("ships destroyed", &|pilots| {
        let kills: u32 = pilots.iter().map(|p| p.kills).sum();
        format!("{:.2}", kills as f64 / pilots.len() as f64)
    });
    row("seconds in play", &|pilots| {
        let ticks: u32 = pilots.iter().flat_map(|p| p.goal_ticks.values()).sum();
        format!("{:.0}", ticks as f64 / 64.0 / pilots.len() as f64)
    });
    for (label, at_drill) in [("hidden under way", false), ("hidden at the drill", true)] {
        row(label, &|pilots| {
            let looks = pilots
                .iter()
                .flat_map(|pilot| &pilot.looks)
                .filter(|look| look.at_drill == at_drill);
            let all = looks.clone().count();
            let hidden = looks.filter(|look| look.hidden).count();
            format!("{:.1}%", hidden as f64 * 100.0 / all.max(1) as f64)
        });
    }
    let goals: std::collections::BTreeSet<&str> = scores
        .iter()
        .flat_map(|score| score.goal_ticks.keys().copied())
        .collect();
    for goal in goals {
        row(&format!("time on {goal}"), &|pilots| {
            let all: u32 = pilots.iter().flat_map(|p| p.goal_ticks.values()).sum();
            let ticks: u32 = pilots.iter().filter_map(|p| p.goal_ticks.get(goal)).sum();
            format!("{:.1}%", ticks as f64 * 100.0 / all.max(1) as f64)
        });
    }
}

/// What all of `gear` sells for.
fn gear_worth(gear: &kyper_sim::loadout::Gear) -> u64 {
    gear.entries()
        .map(|(thing, count)| kyper_sim::price::sell_price(thing) * u64::from(count))
        .sum()
}

/// How one pilot did in a scored match.
#[derive(Debug)]
struct PilotScore {
    temperament: Temperament,
    credits: u32,
    /// What everything it took in and brought out sells for, substances included. The difference
    /// is what the run gained or lost it, as `kyper_profile::MatchBalance` tells a player.
    taken_in: u64,
    brought_out: u64,
    fate: ShipFate,
    kills: u32,
    goal_ticks: std::collections::BTreeMap<&'static str, u32>,
    /// Twice a second.
    looks: Vec<PilotLook>,
}

/// What a look at a pilot in play shows.
#[derive(Debug, Clone, Copy)]
struct PilotLook {
    at_drill: bool,
    /// Whether it is where pilots reckon a quiet ship is hidden: in a shadow or thick fog.
    hidden: bool,
}

/// What the AI ships did in one scored match.
#[derive(Debug)]
struct MatchScore {
    seed: u64,
    ticks: u32,
    pilots: u32,
    /// Credits of the substances banked, all pilots together.
    credits: u32,
    /// The pilots' fates: extracted, destroyed by whom, still in the arena at time-out.
    out: u32,
    by_guards: u32,
    by_rivals: u32,
    by_arena: u32,
    stranded: u32,
    /// Ships the AI ships destroyed: each other and Guards.
    kills: u32,
    /// The mining rigs the AI ships set, and what became of their canisters.
    rigs: Vec<RigRecord>,
    operations: OperationLog,
    /// Pilots in play a quarter, half and three quarters of the way into the match's length.
    in_play: [u32; 3],
    /// Ticks each pilot in play spent on each goal, all pilots together.
    goal_ticks: std::collections::BTreeMap<&'static str, u32>,
    by_pilot: Vec<PilotScore>,
    trouble: PilotTrouble,
    elapsed: Duration,
}

/// The mining operations of a scored match: whose machines stood together, two or more with a
/// rig among them, and which other ships came across them.
#[derive(Debug, Default)]
struct OperationLog {
    /// By owner, which others had a machine of it in sight while it ran.
    seen_by: std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
    /// Machines packed up by someone else.
    stolen: u32,
}

impl OperationLog {
    fn count_thefts(&mut self, app: &App) {
        self.stolen += app
            .world()
            .resource::<Messages<MachineAlarm>>()
            .iter_current_update_messages()
            .filter(|alarm| alarm.trouble == MachineTrouble::Stolen)
            .count() as u32;
    }

    fn look(&mut self, app: &mut App) {
        let mut machines: std::collections::BTreeMap<String, Vec<(Entity, MachineKind)>> =
            Default::default();
        let mut q = app.world_mut().query::<(Entity, &Machine)>();
        for (entity, machine) in q.iter(app.world()) {
            if let Some(owner) = machine.owner.ship().filter(|_| machine.is_working()) {
                let of_owner = machines.entry(owner.to_string()).or_default();
                of_owner.push((entity, machine.kind));
            }
        }
        machines.retain(|_, of_owner| {
            of_owner.len() >= 2
                && of_owner
                    .iter()
                    .any(|(_, kind)| matches!(kind, MachineKind::Rig(_)))
        });
        let mut q = app
            .world_mut()
            .query_filtered::<(&Name, &Sight), (With<AiPilot>, Without<ShipInactive>)>();
        for (owner, of_owner) in machines {
            let seen_by = self.seen_by.entry(owner.clone()).or_default();
            seen_by.extend(
                q.iter(app.world())
                    .filter(|(name, _)| name.as_str() != owner)
                    .filter(|(_, sight)| {
                        of_owner
                            .iter()
                            .any(|(machine, _)| sight.visible.contains(machine))
                    })
                    .map(|(name, _)| name.to_string()),
            );
        }
    }

    /// How many pilots of the match came across an operation that wasn't their own.
    fn pilots_who_saw_one(&self) -> u32 {
        self.seen_by
            .values()
            .flatten()
            .collect::<std::collections::BTreeSet<_>>()
            .len() as u32
    }
}

/// What hit a pilot's ship.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum HitCause {
    Rock,
    Megastructure,
    Mine,
    Seeker,
    Sentry,
    /// Another ship's shot or ram, the Guards' included.
    Ship,
    Itself,
    /// Everything else: transports and their warp, drones, wrecks.
    Other,
}

/// The trouble pilots flew into, by the goal they were on: all pilots of a match together.
#[derive(Resource, Debug, Default, Clone)]
struct PilotTrouble {
    /// Damaging hits.
    hits: std::collections::BTreeMap<(HitCause, &'static str), u32>,
    /// Ships destroyed, by what dealt the last hit.
    deaths: std::collections::BTreeMap<(HitCause, &'static str), u32>,
    /// Of those, how many a grappler held in the 3 s before.
    deaths_grappled: u32,
    /// And how many were on their way to a transport ([`heads_out`]).
    deaths_on_way_out: u32,
    /// How the ships ended that other pilots destroyed: blown up, and left derelict.
    blown_up_by_pilots: u32,
    left_derelict_by_pilots: u32,
    /// Times a pilot not at its drill ran into a rock, however softly.
    bumps: std::collections::BTreeMap<&'static str, u32>,
    /// Ticks at which a pilot had thrust for `STALL_TICKS` and got less than `STALL_DISTANCE`
    /// from where it was then, not at its drill.
    stalled_ticks: std::collections::BTreeMap<&'static str, u32>,
    grappled_ticks: u32,
    /// The same of the Guards' ships: damaging hits on rocks, bumps, and ticks in play.
    guard_rock_hits: u32,
    guard_bumps: u32,
    guard_ticks: u32,
}

const STALL_TICKS: usize = 64 * 3;
const STALL_DISTANCE: f32 = 3.0;

impl PilotTrouble {
    fn hits_by(&self, cause: HitCause) -> u32 {
        self.hits
            .iter()
            .filter(|((by, _), _)| *by == cause)
            .map(|(_, count)| count)
            .sum()
    }

    fn add(&mut self, other: &PilotTrouble) {
        for (&key, count) in &other.hits {
            *self.hits.entry(key).or_default() += count;
        }
        for (&key, count) in &other.deaths {
            *self.deaths.entry(key).or_default() += count;
        }
        for (&key, count) in &other.bumps {
            *self.bumps.entry(key).or_default() += count;
        }
        for (&key, count) in &other.stalled_ticks {
            *self.stalled_ticks.entry(key).or_default() += count;
        }
        self.deaths_grappled += other.deaths_grappled;
        self.deaths_on_way_out += other.deaths_on_way_out;
        self.blown_up_by_pilots += other.blown_up_by_pilots;
        self.left_derelict_by_pilots += other.left_derelict_by_pilots;
        self.grappled_ticks += other.grappled_ticks;
        self.guard_rock_hits += other.guard_rock_hits;
        self.guard_bumps += other.guard_bumps;
        self.guard_ticks += other.guard_ticks;
    }
}

/// What the trouble log remembers of a pilot between ticks.
#[derive(Default)]
struct TroubleMemory {
    goal: &'static str,
    on_way_out: bool,
    last_hit: Option<HitCause>,
    grappled_at: Option<u64>,
    touched_rock_at: Option<u64>,
    /// Where it was over the last `STALL_TICKS` ticks it thrust in without a break.
    thrusting_from: std::collections::VecDeque<Vec2>,
}

/// Whether a pilot with `goal` is on its way out of the arena, `before` if it was so far: a
/// fight or a flight on the way there is part of it, a job isn't.
fn heads_out(goal: AiGoal, before: bool) -> bool {
    match goal {
        AiGoal::CallTransport { .. } | AiGoal::Evacuate { .. } => true,
        AiGoal::ShootSeeker { .. }
        | AiGoal::ShootScout { .. }
        | AiGoal::ShootDrone { .. }
        | AiGoal::Flee { .. }
        | AiGoal::Engage { .. }
        | AiGoal::TakeCover { .. }
        | AiGoal::Ambush { .. }
        | AiGoal::Search { .. } => before,
        AiGoal::Idle
        | AiGoal::Stash { .. }
        | AiGoal::SetMachine { .. }
        | AiGoal::TendRig { .. }
        | AiGoal::PackMachine { .. }
        | AiGoal::StealMachine { .. }
        | AiGoal::TakeCanister { .. }
        | AiGoal::Guard { .. }
        | AiGoal::Raid { .. }
        | AiGoal::Collect { .. }
        | AiGoal::Salvage { .. }
        | AiGoal::Mine { .. }
        | AiGoal::Wander { .. } => false,
    }
}

fn log_pilot_trouble(app: &mut App) {
    use avian2d::prelude::{Collisions, PhysicsSystems, Position};
    use kyper_sim::health::{Damage, Destroyed};
    app.init_resource::<PilotTrouble>().add_systems(
        FixedPostUpdate,
        (|tick: Res<SimTick>,
          mut damage: MessageReader<Damage>,
          mut destroyed: MessageReader<Destroyed>,
          collisions: Collisions,
          mine_config: Res<MineConfig>,
          pilots: Query<
            (Entity, &AiPilot, &Position, &ShipInput, &Clamp),
            Without<ShipInactive>,
        >,
          kinds: Query<(
            Has<Asteroid>,
            Has<MegastructureSegment>,
            Has<Sentry>,
            Has<Ship>,
            Option<&Explosion>,
        )>,
          grapplers: Query<&Grappler>,
          guards: Query<Entity, (With<GuardShip>, Without<ShipInactive>)>,
          (all_pilots, inactive): (Query<(), With<AiPilot>>, Query<&ShipInactive>),
          mut guards_touched_at: Local<std::collections::HashMap<Entity, u64>>,
          mut memories: Local<std::collections::HashMap<Entity, TroubleMemory>>,
          mut trouble: ResMut<PilotTrouble>| {
            let trouble = &mut *trouble;
            let touches_rock = |ship| {
                collisions
                    .collisions_with(ship)
                    .filter(|contact| contact.is_touching())
                    .flat_map(|contact| [contact.body1, contact.body2])
                    .flatten()
                    .any(|body| kinds.get(body).is_ok_and(|(rock, ..)| rock))
            };
            // Within half a second it is still the same bump.
            let is_new_bump = |last: Option<u64>| last.is_none_or(|at| tick.0 > at + 32);
            for guard in &guards {
                trouble.guard_ticks += 1;
                if touches_rock(guard) && is_new_bump(guards_touched_at.insert(guard, tick.0)) {
                    trouble.guard_bumps += 1;
                }
            }
            for hit in damage.read() {
                if guards.contains(hit.target)
                    && hit
                        .source
                        .and_then(|source| kinds.get(source).ok())
                        .is_some_and(|(rock, ..)| rock)
                {
                    trouble.guard_rock_hits += 1;
                }
                let Ok((_, pilot, ..)) = pilots.get(hit.target) else {
                    continue;
                };
                let cause = match hit.source {
                    Some(source) if source == hit.target => HitCause::Itself,
                    source => match source.and_then(|source| kinds.get(source).ok()) {
                        Some((true, ..)) => HitCause::Rock,
                        Some((_, true, ..)) => HitCause::Megastructure,
                        Some((_, _, true, ..)) => HitCause::Sentry,
                        Some((_, _, _, true, _)) => HitCause::Ship,
                        Some((.., Some(explosion)))
                            if explosion.burst == Burst::Blast(mine_config.blast) =>
                        {
                            HitCause::Mine
                        }
                        Some((.., Some(_))) => HitCause::Seeker,
                        Some(_) | None => HitCause::Other,
                    },
                };
                memories.entry(hit.target).or_default().last_hit = Some(cause);
                *trouble
                    .hits
                    .entry((cause, goal_name(pilot.goal)))
                    .or_default() += 1;
            }
            for (ship, pilot, position, input, clamp) in &pilots {
                let goal = goal_name(pilot.goal);
                let memory = memories.entry(ship).or_default();
                memory.goal = goal;
                memory.on_way_out = heads_out(pilot.goal, memory.on_way_out);
                if grapplers.iter().any(
                    |grappler| matches!(grappler, Grappler::Reeling { target } if *target == ship),
                ) {
                    memory.grappled_at = Some(tick.0);
                    trouble.grappled_ticks += 1;
                }
                if *clamp != Clamp::Open {
                    memory.thrusting_from.clear();
                    continue;
                }
                if touches_rock(ship) && is_new_bump(memory.touched_rock_at.replace(tick.0)) {
                    *trouble.bumps.entry(goal).or_default() += 1;
                }
                let thrusts = matches!(
                    input.steering,
                    Steering::Absolute { thrust } if thrust.length() > 0.3
                );
                if !thrusts {
                    memory.thrusting_from.clear();
                    continue;
                }
                memory.thrusting_from.push_back(position.0);
                if memory.thrusting_from.len() > STALL_TICKS {
                    let from = memory.thrusting_from.pop_front().unwrap();
                    if from.distance(position.0) < STALL_DISTANCE {
                        *trouble.stalled_ticks.entry(goal).or_default() += 1;
                    }
                }
            }
            for event in destroyed.read() {
                let Some(memory) = memories.remove(&event.entity) else {
                    continue;
                };
                let cause = memory.last_hit.unwrap_or(HitCause::Other);
                *trouble.deaths.entry((cause, memory.goal)).or_default() += 1;
                if event
                    .source
                    .is_some_and(|source| all_pilots.contains(source))
                    && let Ok(ShipInactive::Destroyed { end, .. }) = inactive.get(event.entity)
                {
                    match end {
                        ShipEnd::Explosion => trouble.blown_up_by_pilots += 1,
                        ShipEnd::Derelict => trouble.left_derelict_by_pilots += 1,
                    }
                }
                if memory.grappled_at.is_some_and(|at| tick.0 < at + 64 * 3) {
                    trouble.deaths_grappled += 1;
                }
                if memory.on_way_out {
                    trouble.deaths_on_way_out += 1;
                }
            }
        })
        .after(PhysicsSystems::Last),
    );
}

/// What became of a mining rig an AI ship set.
#[derive(Debug)]
struct RigRecord {
    rig: Entity,
    pilot: Entity,
    #[expect(dead_code, reason = "printed with KYPER_SCORECARD_DETAIL")]
    kind: DepositKind,
    set_secs: u32,
    /// How long (s) the rig stood, and its pilot stayed in play after setting it.
    rig_secs: u32,
    pilot_secs: u32,
    canisters_out: u32,
    /// Canisters its pilot took onto a mount or emptied, and what they held (credits).
    fetched: u32,
    credits_fetched: u32,
    /// Canisters that went to anyone else: rivals, scavengers, transports.
    fetched_by_others: u32,
    /// What its pilot did since, in order, each with how long (s).
    pilot_goals: Vec<(&'static str, f32)>,
}

/// Follows the rigs of a scored match and the canisters they push out.
#[derive(Default)]
struct RigLog {
    records: Vec<RigRecord>,
    seen_canisters: std::collections::HashSet<Entity>,
    /// Full canisters out of a rig: its record, their substances (credits) and the ship whose
    /// beam held them last tick.
    out: std::collections::HashMap<Entity, (usize, u32, Option<Entity>)>,
}

impl RigLog {
    fn update(&mut self, app: &mut App, tick: u32) {
        let secs = tick / 64;
        let mut q = app
            .world_mut()
            .query::<(Entity, &Machine, &avian2d::prelude::Position)>();
        let rigs: Vec<_> = q
            .iter(app.world())
            .filter_map(
                |(rig, machine, position)| match (machine.kind, machine.state) {
                    (MachineKind::Rig(_), MachineState::OnRock { weld, .. }) => {
                        Some((rig, machine.owner.ship()?.clone(), weld.base, position.0))
                    }
                    _ => None,
                },
            )
            .collect();
        let mut q = app
            .world_mut()
            .query_filtered::<(Entity, &Name, &AiPilot), Without<ShipInactive>>();
        let pilots: Vec<_> = q
            .iter(app.world())
            .map(|(ship, name, pilot)| (ship, name.clone(), goal_name(pilot.goal)))
            .collect();
        for &(rig, ref owner, rock, _) in &rigs {
            if let Some(record) = self.records.iter_mut().find(|record| record.rig == rig) {
                record.rig_secs = secs - record.set_secs;
            } else if let Some(&(pilot, ..)) = pilots.iter().find(|(_, name, _)| name == owner) {
                self.records.push(RigRecord {
                    rig,
                    pilot,
                    kind: app.world().get::<SubstanceDeposit>(rock).unwrap().kind,
                    set_secs: secs,
                    rig_secs: 0,
                    pilot_secs: 0,
                    canisters_out: 0,
                    fetched: 0,
                    credits_fetched: 0,
                    fetched_by_others: 0,
                    pilot_goals: Vec::new(),
                });
            }
        }
        for record in &mut self.records {
            let Some(&(_, _, goal)) = pilots.iter().find(|(ship, ..)| *ship == record.pilot) else {
                continue;
            };
            record.pilot_secs = secs - record.set_secs;
            match record.pilot_goals.last_mut() {
                Some((last, secs)) if *last == goal => *secs += 1.0 / 64.0,
                Some(_) | None => record.pilot_goals.push((goal, 1.0 / 64.0)),
            }
        }

        let mut q = app.world_mut().query::<(Entity, &TractorBeam)>();
        let beams: Vec<_> = q
            .iter(app.world())
            .filter_map(|(holder, beam)| Some((holder, beam.target()?)))
            .collect();
        let mut q = app
            .world_mut()
            .query::<(Entity, &Canister, &avian2d::prelude::Position)>();
        let canisters: std::collections::HashMap<_, _> = q
            .iter(app.world())
            .map(|(entity, canister, position)| {
                (entity, (canister.substances.credits(), position.0))
            })
            .collect();
        for (&canister, &(credits, position)) in &canisters {
            if !self.seen_canisters.insert(canister) || credits == 0 {
                continue;
            }
            let rig = rigs.iter().find(|(.., rig)| rig.distance(position) < 3.0);
            if let Some(index) =
                rig.and_then(|&(rig, ..)| self.records.iter().position(|record| record.rig == rig))
            {
                self.records[index].canisters_out += 1;
                self.out.insert(canister, (index, credits, None));
            }
        }
        let records = &mut self.records;
        self.out.retain(|canister, (index, credits, holder)| {
            if canisters.get(canister).is_some_and(|(left, _)| *left > 0) {
                *holder = beams
                    .iter()
                    .find(|(_, target)| target == canister)
                    .map(|(holder, _)| *holder);
                return true;
            }
            let record = &mut records[*index];
            match *holder {
                Some(holder) if holder == record.pilot => {
                    record.fetched += 1;
                    record.credits_fetched += *credits;
                }
                Some(_) => record.fetched_by_others += 1,
                None => {}
            }
            false
        });
    }
}

fn scored_match_settings(seed: u64) -> MatchSettings {
    MatchSettings {
        ai_count: if stand_in_plays() { 3 } else { 4 },
        seed: Some(seed),
        ..default()
    }
}

fn scored_guard_schedule() -> GuardSchedule {
    std::env::var("KYPER_SCORECARD_GUARDS").map_or(GuardSchedule::Clock, |name| {
        GuardSchedule::parse(&name).expect("KYPER_SCORECARD_GUARDS names a schedule")
    })
}

fn stand_in_plays() -> bool {
    std::env::var_os("KYPER_SCORECARD_PLAYER").is_some()
}

/// A ship on the free loadout at the first player's spawn, flown by a pilot
/// without a temperament ([`Temperament::Balanced`], its column in the scorecard). It has the
/// AI's handicaps, so a player who aims better should do better than it.
fn spawn_stand_in_player(app: &mut App) {
    let config = app.world().resource::<ShipConfig>().clone();
    let ship = spawn_ship(&mut app.world_mut().commands(), &config, PLAYER_SPAWNS[0]);
    app.world_mut()
        .commands()
        .entity(ship)
        .insert((Name::new("Player"), AiPilot::default()));
    app.world_mut().flush();
}

fn look_at_pilots(app: &mut App) -> Vec<(String, PilotLook)> {
    /// As `DARK` in `ai/hiding.rs`.
    const HIDDEN: f32 = 0.7;
    use avian2d::prelude::{Position, SpatialQueryFilter};
    use bevy::ecs::system::RunSystemOnce;
    use kyper_sim::concealment::Surroundings;
    app.world_mut()
        .run_system_once(
            |surroundings: Surroundings,
             pilots: Query<(&Name, &Position, &Clamp), (With<AiPilot>, Without<ShipInactive>)>| {
                pilots
                    .iter()
                    .map(|(name, position, clamp)| {
                        let cover =
                            surroundings.cover(position.0, false, &SpatialQueryFilter::default());
                        let look = PilotLook {
                            at_drill: *clamp != Clamp::Open,
                            hidden: surroundings.config.concealment(&cover, 0.0) >= HIDDEN,
                        };
                        (name.to_string(), look)
                    })
                    .collect::<Vec<_>>()
            },
        )
        .unwrap()
}

fn play_scored_match(seed: u64) -> MatchScore {
    let settings = scored_match_settings(seed);
    let length_secs = settings.duration.as_secs_f64();
    let most_ticks = (length_secs + kyper_sim::match_loop::OUT_LINGER_SECS + 1.0) * 64.0;
    let mut app = match_app(settings);
    app.insert_resource(MegastructureConfig::default());
    app.world_mut().resource_mut::<GuardConfig>().schedule = scored_guard_schedule();
    if stand_in_plays() {
        spawn_stand_in_player(&mut app);
    }
    log_pilot_trouble(&mut app);
    if std::env::var_os("KYPER_SCORECARD_NEXT_RUNS").is_none() {
        app.world_mut().resource_mut::<AiConfig>().next_run = None;
    }
    if let Ok(chance) = std::env::var("KYPER_SCORECARD_RIG_CHANCE") {
        app.world_mut()
            .resource_mut::<AiConfig>()
            .starting_gear
            .mining_rig_chance = chance.parse().unwrap();
    }
    let started = std::time::Instant::now();
    let mut ticks = 0;
    let mut goal_ticks = std::collections::BTreeMap::new();
    let mut goal_ticks_by_pilot: std::collections::HashMap<
        String,
        (Temperament, std::collections::BTreeMap<_, u32>),
    > = Default::default();
    let mut looks_by_pilot: std::collections::HashMap<String, Vec<PilotLook>> = Default::default();
    let mut rigs = RigLog::default();
    let mut operations = OperationLog::default();
    let mut in_play = [0; 3];
    let quarter = (length_secs * 64.0 / 4.0) as u32;
    for _ in 0..most_ticks as u32 {
        app.update();
        if match_state(&app) != MatchState::Running {
            break;
        }
        ticks += 1;
        if let Some(index) = (1..=3).position(|quarters| ticks == quarter * quarters) {
            let mut q = app
                .world_mut()
                .query_filtered::<(), (With<AiPilot>, Without<ShipInactive>)>();
            in_play[index] = q.iter(app.world()).count() as u32;
        }
        let mut q = app
            .world_mut()
            .query_filtered::<(&Name, &AiPilot), Without<ShipInactive>>();
        for (name, pilot) in q.iter(app.world()) {
            let goal = goal_name(pilot.goal);
            *goal_ticks.entry(goal).or_default() += 1;
            let (_, ticks) = goal_ticks_by_pilot
                .entry(name.to_string())
                .or_insert_with(|| (pilot.temperament, Default::default()));
            *ticks.entry(goal).or_default() += 1;
        }
        rigs.update(&mut app, ticks);
        operations.count_thefts(&app);
        if ticks % 32 == 0 {
            operations.look(&mut app);
            for (name, look) in look_at_pilots(&mut app) {
                looks_by_pilot.entry(name).or_default().push(look);
            }
        }
    }
    let elapsed = started.elapsed();
    let results = app
        .world()
        .get_resource::<MatchResults>()
        .expect("the match ended");
    let mut score = MatchScore {
        seed,
        ticks,
        pilots: results.ships.len() as u32,
        credits: 0,
        out: 0,
        by_guards: 0,
        by_rivals: 0,
        by_arena: 0,
        stranded: 0,
        kills: 0,
        rigs: rigs.records,
        operations,
        in_play,
        goal_ticks,
        by_pilot: Vec::new(),
        trouble: app.world().resource::<PilotTrouble>().clone(),
        elapsed,
    };
    for ship in &results.ships {
        score.credits += ship.haul.extracted.substances.credits();
        score.kills += ship.kills;
        let (temperament, goal_ticks) = goal_ticks_by_pilot
            .remove(&ship.name)
            .expect("every pilot was in play");
        score.by_pilot.push(PilotScore {
            temperament,
            credits: ship.haul.extracted.substances.credits(),
            taken_in: gear_worth(&ship.taken_in),
            brought_out: gear_worth(&ship.haul.extracted),
            fate: ship.fate.clone(),
            kills: ship.kills,
            goal_ticks,
            looks: looks_by_pilot.remove(&ship.name).unwrap_or_default(),
        });
        match &ship.fate {
            ShipFate::Extracted => score.out += 1,
            ShipFate::Destroyed {
                by: Some(Killer::Guards),
            } => score.by_guards += 1,
            ShipFate::Destroyed {
                by: Some(Killer::Ship(_)),
            } => score.by_rivals += 1,
            ShipFate::Destroyed { by: None } => score.by_arena += 1,
            ShipFate::Stranded => score.stranded += 1,
            ShipFate::Unknown => unreachable!("a match of only AI ships goes on until all are out"),
        }
    }
    score
}

/// How the Guards' alert stages change extraction: for each stage (and without Guards),
/// over a few seeds, 4 AI ships play 40 s while the Guards build up, then get a hold full
/// of substances, which sends them to evacuate, and play 60 s more. Prints how many substances
/// were banked and how many ships got out. Run with `--ignored --nocapture`, in release.
#[test]
#[ignore]
fn soak_extraction_under_guards() {
    let stages = [
        GuardSchedule::Absent,
        GuardSchedule::Fixed(GuardAlert::Patrol),
        GuardSchedule::Fixed(GuardAlert::Search),
        GuardSchedule::Fixed(GuardAlert::Lockdown),
    ];
    let seeds = [0x6b_7970_6572, 1, 2, 3];
    for schedule in stages {
        let (mut loaded, mut banked, mut out, mut lost, mut shot_down) = (0, 0, 0, 0, 0);
        let mut ticks_spent = Duration::ZERO;
        let mut played = 0u32;
        let mut deaths: std::collections::BTreeMap<(&'static str, bool), u32> = Default::default();
        for seed in seeds {
            let mut app = match_app(MatchSettings {
                ai_count: 4,
                duration: Duration::from_secs(181),
                seed: Some(seed),
                ..default()
            });
            app.world_mut().resource_mut::<GuardConfig>().schedule = schedule;
            log_ai_deaths(&mut app);
            let started = std::time::Instant::now();
            let mut fates: std::collections::HashMap<Entity, Option<u32>> = Default::default();
            // Each transport's last state and position, to tell shot down from warped out.
            let mut transports_seen: std::collections::HashMap<Entity, (TransportState, Vec2)> =
                Default::default();
            let arena = app.world().resource::<ArenaConfig>().clone();
            for tick in 0..64 * 100 {
                if tick == 64 * 40 {
                    let hold_config = app.world().resource::<HoldConfig>().clone();
                    let mut q = app
                        .world_mut()
                        .query_filtered::<&mut Hold, (With<AiPilot>, Without<ShipInactive>)>();
                    for mut hold in q.iter_mut(app.world_mut()) {
                        let room = hold.room_for_substances(&hold_config);
                        loaded += hold.add_substances(brack(room), &hold_config).units();
                    }
                }
                app.update();
                if match_state(&app) != MatchState::Running {
                    break;
                }
                played += 1;
                let mut q = app
                    .world_mut()
                    .query_filtered::<(Entity, &ShipInactive), With<AiPilot>>();
                for (ship, inactive) in q.iter(app.world()) {
                    fates.entry(ship).or_insert(match inactive {
                        ShipInactive::Extracted { banked, .. } => Some(banked.units()),
                        ShipInactive::Destroyed { .. } | ShipInactive::Aboard => None,
                    });
                    if let ShipInactive::Extracted { banked, .. } = inactive {
                        fates.insert(ship, Some(banked.units()));
                    }
                }
                let mut q = app
                    .world_mut()
                    .query::<(Entity, &Transport, &avian2d::prelude::Position)>();
                let now: std::collections::HashMap<Entity, (TransportState, Vec2)> = q
                    .iter(app.world())
                    .map(|(entity, transport, position)| (entity, (transport.state, position.0)))
                    .collect();
                shot_down += transports_seen
                    .iter()
                    .filter(|(entity, (state, position))| {
                        !now.contains_key(entity)
                            && state.is_materialised()
                            && arena.is_inside(ArenaPart::Whole, *position, 2.0)
                    })
                    .count();
                transports_seen = now;
            }
            ticks_spent += started.elapsed();
            for &death in &app.world().resource::<AiDeathLog>().0 {
                *deaths.entry(death).or_default() += 1;
            }
            for fate in fates.values() {
                match fate {
                    Some(units) => {
                        banked += units;
                        out += 1;
                    }
                    None => lost += 1,
                }
            }
        }
        println!(
            "{schedule:?}: {banked} of {loaded} substances banked, {out} ships out, {lost} lost; \
             {shot_down} transports shot down; {:?}/tick",
            ticks_spent / played.max(1)
        );
        println!("  AI ships destroyed (by, transport out): {deaths:?}");
    }
}

/// Who destroyed each AI ship (a Guard, another AI ship, or something else: hazards,
/// impacts, the warp-in), and whether its transport was out then.
#[derive(Resource, Default)]
struct AiDeathLog(Vec<(&'static str, bool)>);

fn log_ai_deaths(app: &mut App) {
    app.init_resource::<AiDeathLog>().add_systems(
        FixedPostUpdate,
        |mut destroyed: MessageReader<kyper_sim::health::Destroyed>,
         ai: Query<(), With<AiPilot>>,
         guards: Query<(), With<GuardShip>>,
         projectiles: Query<&Projectile>,
         transports: Query<&Transport>,
         mut log: ResMut<AiDeathLog>| {
            for event in destroyed.read().filter(|event| ai.contains(event.entity)) {
                let shooter = event
                    .source
                    .map(|source| projectiles.get(source).map_or(source, |p| p.shooter));
                let by = match shooter {
                    Some(shooter) if guards.contains(shooter) => "guard",
                    Some(shooter) if ai.contains(shooter) => "ai",
                    _ => "other",
                };
                let transport_out = transports
                    .iter()
                    .any(|transport| transport.caller == event.entity);
                log.0.push((by, transport_out));
            }
        },
    );
}

#[test]
#[ignore = "prints towing speeds for tuning: cargo test --workspace towing_speeds -- --ignored --nocapture"]
fn towing_speeds() {
    use kyper_sim::salvage::Loot;
    for boost in [0.0, ShipConfig::default().towing_boost] {
        for load in ["rock 18", "rock 40", "satellite", "wreck"] {
            let mut app = empty_app();
            app.world_mut().resource_mut::<ShipConfig>().towing_boost = boost;
            let ship = spawn_test_ship(&mut app, Vec2::ZERO);
            let body = match load {
                "rock 18" => spawn_test_asteroid(&mut app, Vec2::new(0.0, 10.0), 2.0),
                "rock 40" => spawn_test_asteroid(&mut app, Vec2::new(0.0, 11.0), 3.0),
                "satellite" => spawn_test_derelict(
                    &mut app,
                    DerelictKind::Satellite,
                    Vec2::new(0.0, 9.0),
                    Loot::Nothing,
                ),
                _ => spawn_test_derelict(
                    &mut app,
                    DerelictKind::Wreck,
                    Vec2::new(0.0, 13.0),
                    Loot::Nothing,
                ),
            };
            app.update();
            let (speeds, mass) = tow(&mut app, ship, body, 8);
            let speeds: Vec<String> = speeds.iter().map(|speed| format!("{speed:5.2}")).collect();
            println!(
                "boost {boost:.2} {load:>9} ({mass:5.1} kg): {}",
                speeds.join(" ")
            );
        }
    }
}

/// How long the ticks of a match with 8 AI ships take, above all the slowest, which an average
/// hides: the whole tick, and each of its parts by itself ([`TICK_PARTS`]; without Guards,
/// [`SimSet::Input`] is next to only the pilots). Below them, the slowest ticks part by part,
/// and how many rocks were carved in them. Plays the first `KYPER_TICK_COST_SECS` (60) of the
/// matches of 3 seeds, each 3 times over, and counts for each tick the shortest time it took:
/// the simulation repeats exactly, what else the machine does meanwhile doesn't. The digest
/// tells whether a change left the matches as they were. Run with
/// `--release -- --ignored --nocapture`.
#[test]
#[ignore]
fn slowest_ticks() {
    const REPEATS: u32 = 3;
    const SLOWEST_SHOWN: usize = 5;
    let secs: u32 = std::env::var("KYPER_TICK_COST_SECS")
        .ok()
        .and_then(|secs| secs.parse().ok())
        .unwrap_or(60);
    let ms = |time: Duration| format!("{:.2}", time.as_secs_f64() * 1e3);
    for seed in 1..=3 {
        let (mut costs, digest) = time_ticks(seed, secs * 64);
        for _ in 1..REPEATS {
            let (again, digest_again) = time_ticks(seed, secs * 64);
            assert_eq!(digest, digest_again, "seed {seed} plays out the same");
            for (cost, again) in costs.iter_mut().zip(again) {
                cost.whole = cost.whole.min(again.whole);
                for (part, again) in cost.parts.iter_mut().zip(again.parts) {
                    *part = (*part).min(again);
                }
            }
        }
        println!(
            "{:<13}{:>8}{:>8}{:>8}{:>8}  (ms)",
            format!("seed {seed}"),
            "mean",
            "99 %",
            "99.9 %",
            "slowest"
        );
        let row = |label: &str, mut times: Vec<Duration>| {
            times.sort();
            let mean = times.iter().sum::<Duration>() / times.len() as u32;
            let quantile = |share: f64| times[((times.len() - 1) as f64 * share) as usize];
            println!(
                "{label:<13}{:>8}{:>8}{:>8}{:>8}",
                ms(mean),
                ms(quantile(0.99)),
                ms(quantile(0.999)),
                ms(quantile(1.0))
            );
        };
        row("tick", costs.iter().map(|cost| cost.whole).collect());
        for (index, part) in TICK_PARTS.iter().enumerate() {
            row(part, costs.iter().map(|cost| cost.parts[index]).collect());
        }
        let mut slowest: Vec<usize> = (0..costs.len()).collect();
        slowest.sort_by_key(|&tick| std::cmp::Reverse(costs[tick].whole));
        for &tick in slowest.iter().take(SLOWEST_SHOWN) {
            let cost = &costs[tick];
            let parts: Vec<String> = TICK_PARTS
                .iter()
                .zip(cost.parts)
                .filter(|(_, took)| *took >= Duration::from_micros(100))
                .map(|(part, took)| format!("{part} {}", ms(took)))
                .collect();
            println!(
                "tick {tick}: {} ms, {} rocks carved; {}",
                ms(cost.whole),
                cost.rocks_carved,
                parts.join(", ")
            );
        }
        println!("digest {digest:016x}\n");
    }
}

/// What [`slowest_ticks`] times by itself: each [`SimSet`], and all of `FixedPostUpdate`.
const TICK_PARTS: [&str; 9] = [
    "Input",
    "Control",
    "Hazards",
    "Beams",
    "Projectiles",
    "Damage",
    "Destruction",
    "Gameplay",
    "physics",
];

struct TickCost {
    whole: Duration,
    parts: [Duration; TICK_PARTS.len()],
    rocks_carved: u32,
}

/// Plays `ticks` of a match with 8 AI ships and returns what each took, and a digest of where
/// the ships were all along. Leaves out the first second, in which the world is built.
fn time_ticks(seed: u64, ticks: u32) -> (Vec<TickCost>, u64) {
    use std::hash::{DefaultHasher, Hash, Hasher};
    use std::time::Instant;

    #[derive(Resource)]
    struct Stopwatch {
        lap_started: Instant,
        parts: [Duration; TICK_PARTS.len()],
        rocks_carved: u32,
    }
    let start = |mut stopwatch: ResMut<Stopwatch>| stopwatch.lap_started = Instant::now();
    let end_of = |part: usize| {
        move |mut stopwatch: ResMut<Stopwatch>| {
            let now = Instant::now();
            stopwatch.parts[part] = now - stopwatch.lap_started;
            stopwatch.lap_started = now;
        }
    };

    let mut app = match_app(MatchSettings {
        ai_count: 8,
        seed: Some(seed),
        ..default()
    });
    app.insert_resource(MegastructureConfig::default())
        .insert_resource(Stopwatch {
            lap_started: Instant::now(),
            parts: default(),
            rocks_carved: 0,
        })
        .add_observer(
            |_: On<Insert<AsteroidShape>>, mut stopwatch: ResMut<Stopwatch>| {
                stopwatch.rocks_carved += 1;
            },
        )
        .add_systems(FixedUpdate, start.before(SimSet::Input))
        .add_systems(FixedLast, end_of(8));
    let sets = [
        SimSet::Input,
        SimSet::Control,
        SimSet::Hazards,
        SimSet::Beams,
        SimSet::Projectiles,
        SimSet::Damage,
        SimSet::Destruction,
        SimSet::Gameplay,
    ];
    for (part, set) in sets.iter().enumerate() {
        let end = end_of(part).after(set.clone());
        match sets.get(part + 1) {
            Some(next) => app.add_systems(FixedUpdate, end.before(next.clone())),
            None => app.add_systems(FixedUpdate, end),
        };
    }
    for _ in 0..64 {
        app.update();
    }
    let mut digest = DefaultHasher::new();
    let mut ships = app
        .world_mut()
        .query_filtered::<&avian2d::prelude::Position, With<AiPilot>>();
    let mut costs = Vec::new();
    for _ in 0..ticks {
        app.world_mut().resource_mut::<Stopwatch>().rocks_carved = 0;
        let started = Instant::now();
        app.update();
        let whole = started.elapsed();
        if match_state(&app) != MatchState::Running {
            break;
        }
        let stopwatch = app.world().resource::<Stopwatch>();
        costs.push(TickCost {
            whole,
            parts: stopwatch.parts,
            rocks_carved: stopwatch.rocks_carved,
        });
        for position in ships.iter(app.world()) {
            position.0.to_array().map(f32::to_bits).hash(&mut digest);
        }
    }
    (costs, digest.finish())
}
