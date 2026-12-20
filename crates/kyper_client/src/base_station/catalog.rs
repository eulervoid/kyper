//! What the base station lists: every item, weapon and module, with a pixel-art icon in
//! its colour ([`ThingIcons`]), a description of what it does and how it is used
//! ([`description`], [`usage`]).
//!
//! The icons are drawn here as text, 11×11 pixels, the font's pixel grid, and shown at
//! whole multiples of it, so they stay as crisp as the text beside them.

use std::collections::HashMap;

use bevy::{
    asset::RenderAssetUsages,
    image::ImageSampler,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};
use kyper_sim::fitting::{Bow, Core, Engine, Jets, Module};
use kyper_sim::prelude::*;

use crate::hud::item_color;
use crate::render::{
    CANNON_COLOR, CHARGE_CANNON_COLOR, GRENADE_LAUNCHER_COLOR, LOCAL_SHIP_COLOR, MINING_LASER_COLOR,
};
use crate::ui;

/// Everything the base station lists, in its order: items, weapons, modules.
pub(super) fn all_things() -> impl Iterator<Item = Thing> {
    ItemKind::ALL
        .into_iter()
        .map(Thing::Item)
        .chain(WeaponKind::ALL.map(Thing::Weapon))
        .chain(Module::ALL.map(Thing::Module))
}

/// What a thing is called in menus.
pub(super) fn name(thing: Thing) -> &'static str {
    match thing {
        Thing::Item(kind) => ui::item_name(kind),
        Thing::Weapon(kind) => ui::weapon_name(kind),
        Thing::Module(module) => ui::module_name(module),
    }
}

/// What a thing does.
pub(super) fn description(thing: Thing) -> &'static str {
    match thing {
        Thing::Item(ItemKind::ShieldCharge) => {
            "RESTORES PART OF THE SHIELD, EVEN A BROKEN ONE. THE SHIELD NEVER RECHARGES BY ITSELF."
        }
        Thing::Item(ItemKind::RepairKit) => "RESTORES THE FULL HULL.",
        Thing::Item(ItemKind::BasicProbe) => {
            "PINGS THE SHIPS NEAR IT THAT NO ROCK HIDES, EVEN IN SHADOW AND FOG. AN ARROW AT THE PROBE POINTS AT EACH."
        }
        Thing::Item(ItemKind::DroneProbe) => {
            "A PROBE THAT FLIES ITSELF: ROUND THE ROCKS IN ITS WAY TO A POINT, WHERE IT HOVERS AND SCANS."
        }
        Thing::Item(ItemKind::Rocket) => {
            "SPEEDS UP AND EXPLODES WHERE IT HITS: A DIRECT HIT TAKES A FULL SHIELD AND PART OF THE HULL. IT DOESN'T HOME."
        }
        Thing::Item(ItemKind::MiningRig) => {
            "DRILLS A VEIN ON ITS OWN AND PUSHES OUT A FULL CANISTER EVERY 10 UNITS. LOUD, AND ANYONE CAN TAKE WHAT IT MAKES: GUARD IT."
        }
        Thing::Item(ItemKind::Mine) => {
            "BLOWS UP ON ANY SHIP THAT COMES CLOSE, YOURS TOO. HARMLESS FOR 2 S AFTER IT IS DROPPED."
        }
        Thing::Item(ItemKind::Flare) => {
            "BURNS FOR 10 S AND LIGHTS UP EVERY SHIP NEAR IT, FOR EVERYONE TO SEE."
        }
        Thing::Item(ItemKind::Smoke) => {
            "A DENSE CLOUD THAT HIDES YOU AND WHAT IS BEHIND IT. THINS OUT AFTER ABOUT 12 S."
        }
        Thing::Item(ItemKind::Decoy) => {
            "SOUNDS LIKE A SHIP'S ENGINE FOR 15 S: AI SHIPS SEARCH WHERE THEY HEAR IT, PROBES PING IT AS A SHIP."
        }
        Thing::Weapon(WeaponKind::MiningLaser) => {
            "A STEADY BEAM: EATS THROUGH ROCKS AND KNOCKS CRYSTALS OFF THEM, BUT BARELY SCRATCHES A SHIELD."
        }
        Thing::Weapon(WeaponKind::Cannon) => {
            "FIRES BOLTS WHILE THE TRIGGER IS HELD; A FEW IN A ROW OVERHEAT IT. EVERY SHIP CAN TAKE ONE FOR FREE."
        }
        Thing::Weapon(WeaponKind::ChargeCannon) => {
            "CHARGES WHILE THE TRIGGER IS HELD, FIRES WHEN IT IS LET GO: THE LONGER THE CHARGE, THE HARDER THE SHOT."
        }
        Thing::Weapon(WeaponKind::GrenadeLauncher) => {
            "LOBS A SLOW SHELL THAT EXPLODES WHERE IT HITS OR RUNS OUT. THE BLAST HURTS YOU TOO, UP CLOSE."
        }
        Thing::Module(Module::Bow(Bow::Basic)) => {
            "THE FRONT OF THE SHIP: CARRIES THE RETROS AND A PAIR OF JETS."
        }
        Thing::Module(Module::Bow(Bow::Ram)) => {
            "A BOW REINFORCED FOR RAMMING: HEAVIER, TAKES LESS FROM WHAT IT HITS AND DEALS MORE."
        }
        Thing::Module(Module::Core(Core::Basic)) => {
            "POWERS THE ENGINES AND JETS. ENOUGH FOR A SMALL SHIP."
        }
        Thing::Module(Module::Core(Core::Large)) => {
            "MORE POWER, FOR MORE AND LARGER ENGINES; BIGGER AND HEAVIER."
        }
        Thing::Module(Module::Core(Core::Fusion)) => {
            "THE MOST POWER, FOR A SHIP FULL OF VECTORED ENGINES AND JETS; THE BIGGEST AND HEAVIEST CORE."
        }
        Thing::Module(Module::Frame) => "LENGTHENS THE SHIP AND CARRIES AN ENGINE ON EACH FLANK.",
        Thing::Module(Module::CargoPod) => {
            "A SEGMENT WITH A HOLD: MORE ROOM FOR CRYSTALS AND GEAR, A LONGER SHIP."
        }
        Thing::Module(Module::Stern) => {
            "THE BACK OF THE SHIP: ONE ENGINE IN THE MIDDLE AND A PAIR OF JETS."
        }
        Thing::Module(Module::Engine(Engine::Small)) => "A LIGHT ENGINE THAT DRAWS LITTLE POWER.",
        Thing::Module(Module::Engine(Engine::Large)) => "MORE THRUST FOR MORE POWER AND WEIGHT.",
        Thing::Module(Module::Engine(Engine::Vectored)) => {
            "A LARGE ENGINE WHOSE NOZZLE SWIVELS: IT ALSO TURNS AND STRAFES THE SHIP. POWER-HUNGRY."
        }
        Thing::Module(Module::Jets(Jets::Basic)) => {
            "MANOEUVRING JETS ON THE FLANKS: THEY PUSH THE SHIP SIDEWAYS AND TURN IT."
        }
        Thing::Module(Module::Jets(Jets::Strong)) => {
            "MORE THAN TWICE THE THRUST, FOR A LITTLE MORE WEIGHT: QUICKER TURNS AND STRAFING."
        }
        Thing::Module(Module::Jets(Jets::Vectored)) => {
            "JETS ON GIMBALS: THEY PUSH FORWARDS AND BACKWARDS TOO, NOT JUST SIDEWAYS."
        }
    }
}

/// The buttons that use things, named for a player's device.
pub(super) struct UseButtons {
    /// Uses the ready item (tap) or opens the item menu (hold).
    pub item: &'static str,
    pub fire: &'static str,
    pub swap_weapon: &'static str,
}

/// How a thing is used in a match.
pub(super) fn usage(thing: Thing, buttons: &UseButtons) -> String {
    let item = buttons.item;
    let item_use = |how: &str| {
        format!("{how}. TAP {item} TO USE THE READY ITEM, HOLD IT TO PICK ONE FROM THE ITEM MENU.")
    };
    match thing {
        Thing::Item(ItemKind::ShieldCharge | ItemKind::RepairKit) => {
            item_use("TAKES A MOMENT, WHILE THE SHIP SHOWS UP")
        }
        Thing::Item(ItemKind::BasicProbe) => item_use("SHOT ALONG YOUR AIM; DRIFTS ON, SLOWING"),
        Thing::Item(ItemKind::DroneProbe) => item_use("FLIES OUT ALONG YOUR AIM"),
        Thing::Item(ItemKind::Rocket | ItemKind::Flare | ItemKind::Decoy) => {
            item_use("FIRED ALONG YOUR AIM")
        }
        Thing::Item(ItemKind::Mine) => item_use("DROPPED BEHIND YOU"),
        Thing::Item(ItemKind::Smoke) => item_use("DROPPED WHERE YOU ARE"),
        Thing::Item(ItemKind::MiningRig) => {
            item_use("SET ON THE VEIN YOUR AIM POINTS AT, UP TO 12 M OFF")
        }
        Thing::Weapon(_) => format!(
            "FIT IT, OR CARRY IT AS A SPARE. {} FIRES THE FITTED WEAPON, {} SWAPS IN THE NEXT SPARE.",
            buttons.fire, buttons.swap_weapon
        ),
        Thing::Module(_) => "BUILT INTO THE SHIP ON THE LOADOUT TAB. LOST WITH THE SHIP.".into(),
    }
}

/// Each thing's icon.
#[derive(Resource)]
pub(super) struct ThingIcons(HashMap<Thing, Handle<Image>>);

impl FromWorld for ThingIcons {
    fn from_world(world: &mut World) -> Self {
        let mut images = world.resource_mut::<Assets<Image>>();
        Self(
            all_things()
                .map(|thing| (thing, images.add(icon_image(thing))))
                .collect(),
        )
    }
}

impl ThingIcons {
    pub(super) fn get(&self, thing: Thing) -> Handle<Image> {
        self.0[&thing].clone()
    }
}

/// Icon pixels per side.
pub(super) const ICON_PIXELS: u32 = 16;

/// The four greys every icon is drawn in, dark to light.
const GREYS: [f32; 4] = [0.1, 0.32, 0.58, 0.88];
/// The flames of engines, jets and rockets.
const FLAME_COLOR: Color = Color::srgb(1.0, 0.6, 0.25);
/// The glow of a ship's core.
const CORE_GLOW_COLOR: Color = Color::srgb(0.4, 1.0, 0.8);

/// The colour `thing`'s icon picks out its point in: an item or weapon in the colour it's
/// drawn in on the field, a module in the livery, its glow or its flame.
fn accent_color(thing: Thing) -> Color {
    match thing {
        Thing::Item(kind) => item_color(kind),
        Thing::Weapon(WeaponKind::MiningLaser) => MINING_LASER_COLOR,
        Thing::Weapon(WeaponKind::Cannon) => CANNON_COLOR,
        Thing::Weapon(WeaponKind::ChargeCannon) => CHARGE_CANNON_COLOR,
        Thing::Weapon(WeaponKind::GrenadeLauncher) => GRENADE_LAUNCHER_COLOR,
        Thing::Module(Module::Core(_)) => CORE_GLOW_COLOR,
        Thing::Module(Module::Engine(_) | Module::Jets(_)) => FLAME_COLOR,
        Thing::Module(Module::Bow(_) | Module::Frame | Module::CargoPod | Module::Stern) => {
            LOCAL_SHIP_COLOR
        }
    }
}

/// `thing`'s icon, from its [`art`]: `1` to `4` the greys, dark to light; `#` its accent
/// colour, `+` lighter, `o` darker; `*` flame; `.` clear.
fn icon_image(thing: Thing) -> Image {
    let accent = accent_color(thing).to_srgba();
    let pixel = |symbol: char| -> [u8; 4] {
        let color = match symbol {
            '1' => Srgba::gray(GREYS[0]),
            '2' => Srgba::gray(GREYS[1]),
            '3' => Srgba::gray(GREYS[2]),
            '4' => Srgba::gray(GREYS[3]),
            '#' => accent,
            '+' => accent.mix(&Srgba::WHITE, 0.5),
            'o' => accent.mix(&Srgba::BLACK, 0.5),
            '*' => FLAME_COLOR.to_srgba(),
            '.' => Srgba::NONE,
            other => panic!("icon of {thing:?}: unknown symbol {other:?}"),
        };
        color.to_u8_array()
    };
    let data = art(thing)
        .iter()
        .flat_map(|row| row.chars())
        .flat_map(pixel)
        .collect();
    let mut image = Image::new(
        Extent3d {
            width: ICON_PIXELS,
            height: ICON_PIXELS,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::nearest();
    image
}

type Art = [&'static str; ICON_PIXELS as usize];

/// `thing`'s icon as text, a row per line, top to bottom. Guns and engines point up, like a
/// ship in the configurator.
fn art(thing: Thing) -> Art {
    match thing {
        Thing::Item(ItemKind::ShieldCharge) => [
            "................",
            "..111111111111..",
            "..1##########1..",
            "..1##########1..",
            "..1####44####1..",
            "..1####44####1..",
            "..1##444444##1..",
            "..1##444444##1..",
            "..1####44####1..",
            "...1###44###1...",
            "....1##44##1....",
            ".....1####1.....",
            "......1##1......",
            ".......11.......",
            "................",
            "................",
        ],
        Thing::Item(ItemKind::RepairKit) => [
            "................",
            "................",
            ".....222222.....",
            ".....2....2.....",
            ".11111111111111.",
            ".13333333333331.",
            ".13333311333331.",
            ".13333311333331.",
            ".133111##111331.",
            ".133111##111331.",
            ".13333311333331.",
            ".13333311333331.",
            ".13333311333331.",
            ".13333333333331.",
            ".11111111111111.",
            "................",
        ],
        Thing::Item(ItemKind::BasicProbe) => [
            ".......3........",
            ".......3........",
            ".......3........",
            ".......3........",
            ".....111111.....",
            "....12222221....",
            "...1222222221...",
            "...122####221...",
            "...122#++#221...",
            "...122#++#221...",
            "...122####221...",
            "...1222222221...",
            "....12222221....",
            ".....111111.....",
            "................",
            "................",
        ],
        Thing::Item(ItemKind::DroneProbe) => [
            "................",
            ".111........111.",
            ".121........121.",
            ".111..1111..111.",
            "....11333311....",
            "..11333333331...",
            "..13333###331...",
            "..1333##+##31...",
            "..1333#+++#31...",
            "..1333##+##31...",
            "..11333###331...",
            "....11333311....",
            ".111..1111..111.",
            ".121........121.",
            ".111........111.",
            "................",
        ],
        Thing::Item(ItemKind::Rocket) => [
            ".......11.......",
            "......1#1.......",
            "......1##1......",
            "......1111......",
            "......1331......",
            "......1331......",
            "......1331......",
            "......1331......",
            "......1331......",
            "...1111331111...",
            "...1#113311#1...",
            "...1#111111#1...",
            "...1#1.**.1#1...",
            "...111.**.111...",
            ".......**.......",
            ".......**.......",
        ],
        Thing::Item(ItemKind::Mine) => [
            "........3.......",
            "........3.......",
            "..3.....3....3..",
            "...3..1111..3...",
            "....11222211....",
            "....12222221....",
            "...122####221...",
            "...122#++#221...",
            "333122#++#221333",
            "...122####221...",
            "....12222221....",
            "....11222211....",
            "...3..1111..3...",
            "..3.....3....3..",
            "........3.......",
            "........3.......",
        ],
        Thing::Item(ItemKind::Flare) => [
            ".......##.......",
            ".......##.......",
            "..#....##....#..",
            "...#...##...#...",
            "....#.####.#....",
            ".....##++##.....",
            "....##++++##....",
            "#####++44++#####",
            "#####++44++#####",
            "....##++++##....",
            ".....##++##.....",
            "....#.####.#....",
            "...#...##...#...",
            "..#....##....#..",
            ".......##.......",
            ".......##.......",
        ],
        Thing::Item(ItemKind::Smoke) => [
            "................",
            "................",
            "................",
            "........1111....",
            ".......133331...",
            "......13333331..",
            "....1133333331..",
            "...13333333331..",
            "..133333333331..",
            "..1333333333331.",
            "..1333333333331.",
            "...133333333331.",
            "....11333333331.",
            "......13311111..",
            "......1111......",
            "......1111......",
        ],
        Thing::Item(ItemKind::Decoy) => [
            "................",
            ".......11.......",
            "......1221......",
            ".....122221.....",
            "....12222221....",
            "...1222222221...",
            "..12222###2221..",
            ".12222#+++#2221.",
            ".12222#+++#2221.",
            "..1222#+++#221..",
            "...1222###221...",
            "....12222221....",
            ".....122221.....",
            "......1221......",
            ".......11.......",
            "................",
        ],
        Thing::Item(ItemKind::MiningRig) => [
            "................",
            "......1##1......",
            "..111111111111..",
            "..143333333341..",
            "..132222222231..",
            "..132222222231..",
            "..133333333331..",
            "..111114411111..",
            "......1441......",
            "......1441......",
            ".......11.......",
            "..11111441111...",
            ".1222221122221..",
            "12222#####22221.",
            "1222222222#2221.",
            "1111111111111111",
        ],
        Thing::Weapon(WeaponKind::MiningLaser) => [
            ".......+#.......",
            ".......+#.......",
            ".......+#.......",
            ".......+#.......",
            ".......+#.......",
            ".......+#.......",
            "....11111111....",
            "....13333331....",
            "....13333331....",
            "....13333331....",
            "....1######1....",
            "....1######1....",
            "....13333331....",
            "....13333331....",
            "....13333331....",
            "....11111111....",
        ],
        Thing::Weapon(WeaponKind::Cannon) => [
            "......1111......",
            "......1331......",
            "......1331......",
            "......1331......",
            "......1331......",
            "......1331......",
            "......1331......",
            "......1331......",
            "......1331......",
            "...1111111111...",
            "...1333333331...",
            "...1########1...",
            "...1########1...",
            "...1333333331...",
            "...1333333331...",
            "...1111111111...",
        ],
        Thing::Weapon(WeaponKind::ChargeCannon) => [
            ".......11.......",
            "......####......",
            ".....##++##.....",
            ".....##++##.....",
            ".....##++##.....",
            "......####......",
            "......1111......",
            "......1331......",
            "......1331......",
            "...1111111111...",
            "...1333333331...",
            "...1322222231...",
            "...1322222231...",
            "...1322222231...",
            "...1333333331...",
            "...1111111111...",
        ],
        Thing::Weapon(WeaponKind::GrenadeLauncher) => [
            "....11111111....",
            "....13111131....",
            "....13333331....",
            "....13333331....",
            "....13333331....",
            "....13333331....",
            "....13333331....",
            "....13333331....",
            "....13333331....",
            "..111111111111..",
            "..133333333331..",
            "..133331133331..",
            "..13331##13331..",
            "..133331133331..",
            "..133333333331..",
            "..111111111111..",
        ],
        Thing::Module(Module::Bow(Bow::Basic)) => [
            ".......11.......",
            "......131.......",
            "......1331......",
            "......1331......",
            ".....13331......",
            ".....133331.....",
            ".....133331.....",
            "....1333331.....",
            "....13333331....",
            "....13333331....",
            "...13######1....",
            "...13######31...",
            "...1333333331...",
            "..13333333331...",
            "..111111111111..",
            "................",
        ],
        Thing::Module(Module::Bow(Bow::Ram)) => [
            ".11111111111111.",
            ".12222222222221.",
            ".12222222222221.",
            ".11111111111111.",
            "....13333331....",
            "....13333331....",
            "...1333333331...",
            "...1333333331...",
            "...1333333331...",
            "...1333333331...",
            "...1########1...",
            "...1########1...",
            "..133333333331..",
            "..133333333331..",
            "..111111111111..",
            "................",
        ],
        Thing::Module(Module::Core(Core::Basic)) => [
            "................",
            "................",
            "................",
            "...1111111111...",
            "...1333333331...",
            "...1311111131...",
            "...131####131...",
            "...131#++#131...",
            "...131#++#131...",
            "...131####131...",
            "...1311111131...",
            "...1333333331...",
            "...1111111111...",
            "................",
            "................",
            "................",
        ],
        Thing::Module(Module::Core(Core::Large)) => [
            "1111111111111111",
            "1333333333333331",
            "1333333333333331",
            "1331111111111331",
            "133111####111331",
            "13311##++##11331",
            "1331##++++##1331",
            "1331#++++++#1331",
            "1331#++++++#1331",
            "1331##++++##1331",
            "13311##++##11331",
            "133111####111331",
            "1331111111111331",
            "1333333333333331",
            "1333333333333331",
            "1111111111111111",
        ],
        Thing::Module(Module::Core(Core::Fusion)) => [
            "1111111111111111",
            "1333333333333331",
            "133331####133331",
            "1331###11###1331",
            "133##111111##331",
            "131#111##111#131",
            "13##11####11##31",
            "13#11##++##11#31",
            "13#11##++##11#31",
            "13##11####11##31",
            "131#111##111#131",
            "133##111111##331",
            "1331###11###1331",
            "133331####133331",
            "1333333333333331",
            "1111111111111111",
        ],
        Thing::Module(Module::Frame) => [
            "................",
            ".11111111111111.",
            ".13333333333331.",
            ".13311111111331.",
            ".1312......2131.",
            ".131.2....2.131.",
            ".131..1111..131.",
            ".131..1##1..131.",
            ".131..1##1..131.",
            ".131..1111..131.",
            ".131.2....2.131.",
            ".1312......2131.",
            ".13311111111331.",
            ".13333333333331.",
            ".11111111111111.",
            "................",
        ],
        Thing::Module(Module::CargoPod) => [
            "................",
            "1111111111111111",
            "1222222222222221",
            "1111111111111111",
            ".13333333333331.",
            ".13333333333331.",
            ".13333333333331.",
            ".13333333333331.",
            ".13333333333331.",
            ".1############1.",
            ".1############1.",
            ".13333333333331.",
            ".13333333333331.",
            ".13333333333331.",
            ".13333333333331.",
            ".11111111111111.",
        ],
        Thing::Module(Module::Stern) => [
            "................",
            ".11111111111111.",
            ".13333333333331.",
            "..133333333331..",
            "..13########31..",
            "..13########31..",
            "...1333333331...",
            "...1333333331...",
            "...1333333331...",
            "....13333331....",
            "....11111111....",
            ".....111111.....",
            ".....122221.....",
            ".....122221.....",
            ".....111111.....",
            "................",
        ],
        Thing::Module(Module::Engine(Engine::Small)) => [
            "................",
            ".....111111.....",
            ".....133331.....",
            ".....1####1.....",
            ".....1####1.....",
            ".....133331.....",
            ".....111111.....",
            ".....111111.....",
            "....12222221....",
            "....12222221....",
            "....12222221....",
            "...1111111111...",
            "................",
            "......****......",
            "......****......",
            ".......**.......",
        ],
        Thing::Module(Module::Engine(Engine::Large)) => [
            "...1111111111...",
            "...1333333331...",
            "...1########1...",
            "...1333333331...",
            "...1111111111...",
            "...1111111111...",
            "..122222222221..",
            "..122222222221..",
            ".12222222222221.",
            ".12222222222221.",
            "1111111111111111",
            "................",
            "..************..",
            "..************..",
            "....********....",
            "....********....",
        ],
        Thing::Module(Module::Engine(Engine::Vectored)) => [
            "................",
            ".....111111.....",
            ".....133331.....",
            ".....1####1.....",
            ".....1####1.....",
            ".....133331.....",
            ".....111111.....",
            ".....111111.....",
            ".#..12222221..#.",
            "###.12222221.###",
            ".#..12222221..#.",
            ".#.1111111111.#.",
            ".#............#.",
            "......****......",
            "......****......",
            ".......**.......",
        ],
        Thing::Module(Module::Jets(Jets::Basic)) => [
            "................",
            "................",
            "......1111......",
            "......1331......",
            "......1331......",
            "......1331......",
            "....11133111....",
            "...*111##111*...",
            "...*111##111*...",
            "....11133111....",
            "......1331......",
            "......1331......",
            "......1331......",
            "......1111......",
            "................",
            "................",
        ],
        Thing::Module(Module::Jets(Jets::Strong)) => [
            "................",
            "................",
            "......1111......",
            "......1331......",
            "......1331......",
            "......1331......",
            "...1111331111...",
            ".**1211##1121**.",
            ".**1211##1121**.",
            "...1111331111...",
            "......1331......",
            "......1331......",
            "......1331......",
            "......1111......",
            "................",
            "................",
        ],
        Thing::Module(Module::Jets(Jets::Vectored)) => [
            "................",
            "................",
            "......1111......",
            "....#.1331.#....",
            "...###1331###...",
            "......1331......",
            "...1111331111...",
            "..*1211##1121*..",
            "..*1211##1121*..",
            "...1111331111...",
            "......1331......",
            "...###1331###...",
            "....#.1331.#....",
            "......1111......",
            "................",
            "................",
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_square_and_drawn_in_known_symbols() {
        for thing in all_things() {
            for row in art(thing) {
                assert_eq!(
                    row.chars().count(),
                    ICON_PIXELS as usize,
                    "{thing:?}: {row}"
                );
            }
            // Panics on an unknown symbol.
            let image = icon_image(thing);
            assert_eq!(image.width(), ICON_PIXELS);
        }
    }

    #[test]
    fn every_icon_is_its_own() {
        let things: Vec<Thing> = all_things().collect();
        for (index, thing) in things.iter().enumerate() {
            for other in &things[index + 1..] {
                assert_ne!(art(*thing), art(*other), "{thing:?} and {other:?}");
            }
        }
    }
}
