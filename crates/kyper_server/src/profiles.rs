//! The players' profiles (`docs/PLAN.md` §11.8): the server owns them, so players can't edit
//! their own. One RON file per player in the profile directory (`--profiles`), named by
//! their [`Account`] (`iroh-<endpoint id>.ron`). A new player starts with a new profile.
//!
//! Each player sees only their own profile ([`OwnProfile`]) and changes it by request
//! ([`ProfileRequest`]); the server checks every request against what they have. A match
//! settles the profiles like a local game does: its start takes each player's loadout out of
//! their stash ([`TakenLoadouts`]), its end banks each ship's haul, and a match that ends
//! without results (the server shutting down) gives the loadouts back; so does loading a profile
//! after a crash, as its file says what is in a match. A player who leaves mid-match loses what
//! they took in, unless their run had ended: then they get their haul at the end like everyone.

use std::collections::HashMap;
use std::path::PathBuf;

use bevy::prelude::*;
use kyper_net::account::AccountId;
use kyper_net::protocol::{LobbyChannel, OwnProfile, ProfileRequest};
use kyper_profile::Profile;
use kyper_sim::prelude::*;
use lightyear::prelude::server::ClientOf;
use lightyear::prelude::*;

use crate::accounts::Account;

pub(crate) fn plugin(app: &mut App) {
    app.add_observer(forfeit_taken_loadouts)
        .add_systems(
            Update,
            (send_profiles_to_new_players, receive_profile_requests),
        )
        .add_systems(OnEnter(MatchState::Running), take_loadouts)
        .add_systems(
            OnExit(MatchState::Running),
            settle_profiles.run_if(resource_exists::<TakenLoadouts>),
        )
        .add_systems(
            Last,
            give_loadouts_back_on_exit.run_if(resource_exists::<TakenLoadouts>),
        );
}

/// Where the profiles go without `--profiles`: `profiles` in the user's data directory.
/// `None` if there is none.
pub fn default_dir() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("kyper").join("profiles"))
}

/// The players' profiles, loaded from the profile directory as players need them.
#[derive(Resource)]
pub struct Profiles {
    dir: PathBuf,
    loaded: HashMap<AccountId, StoredProfile>,
}

struct StoredProfile {
    /// Where it is saved; `None` if its file didn't load (so it isn't overwritten).
    path: Option<PathBuf>,
    profile: Profile,
}

impl Profiles {
    /// The profiles in `dir`, one file each.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            loaded: HashMap::new(),
        }
    }

    /// The file of `player`'s profile.
    pub fn path(&self, player: AccountId) -> PathBuf {
        self.dir.join(format!("{player}.ron"))
    }

    /// `player`'s profile: from their file, or a new one if they have none yet.
    pub fn profile(&mut self, player: AccountId) -> &Profile {
        &self.stored(player).profile
    }

    /// Changes `player`'s profile and saves it if that made a difference.
    pub fn change<R>(&mut self, player: AccountId, change: impl FnOnce(&mut Profile) -> R) -> R {
        let stored = self.stored(player);
        let before = stored.profile.clone();
        let result = change(&mut stored.profile);
        if stored.profile != before
            && let Some(path) = &stored.path
            && let Err(error) = stored.profile.save(path)
        {
            warn!("{}: {error}", path.display());
        }
        result
    }

    fn stored(&mut self, player: AccountId) -> &mut StoredProfile {
        let path = self.path(player);
        self.loaded.entry(player).or_insert_with(|| load(path))
    }
}

/// Loads the profile at `path`. A loadout still in a match goes back into the stash: the server
/// that ran the match crashed.
fn load(path: PathBuf) -> StoredProfile {
    match Profile::load(&path) {
        Ok(mut profile) => {
            profile.return_loadout();
            StoredProfile {
                path: Some(path),
                profile,
            }
        }
        Err(error) => {
            warn!("{}: {error}; the player plays without it", path.display());
            StoredProfile {
                path: None,
                profile: Profile::default(),
            }
        }
    }
}

/// The loadouts the players took out of their stashes into the running match.
/// What was in them is in the profiles.
#[derive(Resource, Debug, Default)]
pub struct TakenLoadouts(Vec<TakenLoadout>);

#[derive(Debug)]
struct TakenLoadout {
    player: AccountId,
    haul: HaulSource,
}

/// Where a player's haul is when the match ends.
#[derive(Debug)]
enum HaulSource {
    /// In the match's results, under the name of their ship.
    Results { ship: String },
    /// Here: they left after their run had ended, so their ship isn't in the results. Not banked
    /// before the end: if the match has none, everyone gets their loadout back, and things of
    /// theirs in this haul would be there twice.
    Leaver(Haul),
}

/// Sends `player` their profile, if they are still linked through `client`.
fn send_profile(
    senders: &mut Query<&mut MessageSender<OwnProfile>>,
    client: Entity,
    profile: &Profile,
) {
    if let Ok(mut sender) = senders.get_mut(client) {
        sender.send::<LobbyChannel>(OwnProfile(profile.clone()));
    }
}

/// A player joined (their link has their [`Account`]): they get their profile.
fn send_profiles_to_new_players(
    new_players: Query<(Entity, &Account), (With<ClientOf>, Added<Account>)>,
    mut profiles: ResMut<Profiles>,
    mut senders: Query<&mut MessageSender<OwnProfile>>,
) {
    for (client, player) in &new_players {
        send_profile(&mut senders, client, profiles.profile(player.0));
    }
}

/// How many of a player's requests the server takes per frame. The base station sends a few per
/// key press, so only a modified client gets there.
const MAX_REQUESTS_PER_FRAME: usize = 64;

/// Players change their loadout, trade or have their station make things, within what their
/// profile allows; they get the profile
/// back either way, so they always see what the server keeps. Requests beyond
/// [`MAX_REQUESTS_PER_FRAME`] are dropped.
fn receive_profile_requests(
    mut clients: Query<(Entity, &Account, &mut MessageReceiver<ProfileRequest>), With<ClientOf>>,
    hold_config: Res<HoldConfig>,
    modules: Res<ModuleConfig>,
    mut profiles: ResMut<Profiles>,
    mut senders: Query<&mut MessageSender<OwnProfile>>,
) {
    for (client, player, mut receiver) in &mut clients {
        if !receiver.has_messages() {
            continue;
        }
        let dropped = receiver
            .num_messages()
            .saturating_sub(MAX_REQUESTS_PER_FRAME);
        if dropped > 0 {
            warn!("{}: dropped {dropped} profile requests", player.0);
        }
        profiles.change(player.0, |profile| {
            for request in receiver.receive().take(MAX_REQUESTS_PER_FRAME) {
                request.apply(profile, &hold_config, &modules);
            }
        });
        send_profile(&mut senders, client, profiles.profile(player.0));
    }
}

/// The match starts: each player's ship takes their loadout out of their stash, as far as
/// it still holds it.
fn take_loadouts(
    ships: Query<(&Name, &ControlledBy), With<Ship>>,
    players: Query<&Account, With<ClientOf>>,
    hold_config: Res<HoldConfig>,
    modules: Res<ModuleConfig>,
    mut profiles: ResMut<Profiles>,
    mut settings: ResMut<MatchSettings>,
    mut senders: Query<&mut MessageSender<OwnProfile>>,
    mut commands: Commands,
) {
    settings.loadouts.clear();
    settings.ship_colors.clear();
    let mut taken = Vec::new();
    for (name, controlled_by) in &ships {
        let Ok(player) = players.get(controlled_by.owner) else {
            continue;
        };
        let loadout = profiles.change(player.0, |profile| {
            profile.take_loadout(&hold_config, &modules)
        });
        let profile = profiles.profile(player.0);
        send_profile(&mut senders, controlled_by.owner, profile);
        settings
            .ship_colors
            .insert(name.to_string(), profile.ship_color);
        settings.loadouts.insert(name.to_string(), loadout);
        taken.push(TakenLoadout {
            player: player.0,
            haul: HaulSource::Results {
                ship: name.to_string(),
            },
        });
    }
    commands.insert_resource(TakenLoadouts(taken));
}

/// A player left mid-match: what they took in stays in the match. If their run had ended, their
/// haul waits for the end of the match instead.
fn forfeit_taken_loadouts(
    trigger: On<Remove<Connected>>,
    players: Query<&Account, With<ClientOf>>,
    ships: Query<(&ControlledBy, &Haul, Option<&ShipInactive>), With<Ship>>,
    taken: Option<ResMut<TakenLoadouts>>,
    hold_config: Res<HoldConfig>,
    modules: Res<ModuleConfig>,
    mut profiles: ResMut<Profiles>,
) {
    let (Ok(player), Some(mut taken)) = (players.get(trigger.entity), taken) else {
        return;
    };
    // Without a ship they only joined again, after leaving one behind.
    let Some((_, haul, inactive)) = ships
        .iter()
        .find(|(controlled_by, ..)| controlled_by.owner == trigger.entity)
    else {
        return;
    };
    let Some(index) = taken.0.iter().position(|taken| taken.player == player.0) else {
        return;
    };
    if inactive.is_some_and(ShipInactive::has_ended_run) {
        taken.0[index].haul = HaulSource::Leaver(haul.clone());
    } else {
        taken.0.remove(index);
        profiles.change(player.0, |profile| {
            profile.forfeit_loadout();
            profile.refit(&hold_config, &modules);
        });
    }
}

/// The match is over: each player banks their ship's haul. Without results, they get their
/// loadouts back.
fn settle_profiles(
    taken: Res<TakenLoadouts>,
    results: Option<Res<MatchResults>>,
    players: Query<(Entity, &Account), (With<ClientOf>, With<Connected>)>,
    hold_config: Res<HoldConfig>,
    modules: Res<ModuleConfig>,
    mut profiles: ResMut<Profiles>,
    mut senders: Query<&mut MessageSender<OwnProfile>>,
    mut commands: Commands,
) {
    let configs = (&*hold_config, &*modules);
    settle(&taken, results.as_deref(), configs, &mut profiles);
    for (client, player) in &players {
        send_profile(&mut senders, client, profiles.profile(player.0));
    }
    commands.remove_resource::<TakenLoadouts>();
}

fn settle(
    taken: &TakenLoadouts,
    results: Option<&MatchResults>,
    (hold_config, modules): (&HoldConfig, &ModuleConfig),
    profiles: &mut Profiles,
) {
    for taken in &taken.0 {
        let Some(results) = results else {
            profiles.change(taken.player, Profile::return_loadout);
            continue;
        };
        let haul = match &taken.haul {
            HaulSource::Results { ship } => results
                .ships
                .iter()
                .find(|result| result.name == *ship)
                .map(|result| &result.haul),
            HaulSource::Leaver(haul) => Some(haul),
        };
        profiles.change(taken.player, |profile| match haul {
            Some(haul) => profile.settle(haul, hold_config, modules),
            // A ship that is gone brings nothing home.
            None => {
                profile.forfeit_loadout();
                profile.refit(hold_config, modules);
            }
        });
    }
}

/// The server shuts down mid-match: the match ends without results, so the players get
/// their loadouts back.
fn give_loadouts_back_on_exit(
    mut exits: MessageReader<AppExit>,
    taken: Res<TakenLoadouts>,
    hold_config: Res<HoldConfig>,
    modules: Res<ModuleConfig>,
    mut profiles: ResMut<Profiles>,
    mut commands: Commands,
) {
    if exits.read().last().is_none() {
        return;
    }
    info!("shutting down mid-match: the players get their loadouts back");
    settle(&taken, None, (&hold_config, &modules), &mut profiles);
    commands.remove_resource::<TakenLoadouts>();
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use kyper_sim::substance::{SubstanceKind, Substances};

    use bevy::state::app::StatesPlugin;
    use bevy::time::TimeUpdateStrategy;
    use kyper_net::iroh::{EndpointId, RemoteEndpointId, SecretKey};
    use kyper_net::protocol::{Readiness, ServerMatch, ServerRoster, ServerSettings};
    use kyper_profile::{FabricatorKind, FabricatorLevel, fabricator_cost};
    use kyper_sim::fitting::{Core, Engine};
    use kyper_sim::match_loop::{ShipFate, ShipResult};

    use super::*;
    use crate::ServerPlugin;
    use crate::lobby::{LobbyTimes, Seats};

    /// An empty directory of its own for `test`.
    fn temp_dir(test: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kyper_server_{test}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn endpoint(n: u8) -> EndpointId {
        SecretKey::from_bytes(&[n; 32]).public()
    }

    fn player(n: u8) -> AccountId {
        AccountId::Iroh(endpoint(n))
    }

    fn repair_kits(count: u32) -> Gear {
        Gear {
            items: vec![ItemKind::RepairKit; count as usize],
            ..Gear::default()
        }
    }

    /// Gives `profile` `credits`: Brack, sold.
    fn earn(profile: &mut Profile, credits: u32) {
        let brack = Thing::Substance(SubstanceKind::Brack);
        let mut substances = Gear::default();
        substances.add(brack, credits);
        profile.stash.put(&substances);
        assert_eq!(profile.sell(brack, credits), credits);
    }

    /// 100 credits and a repair kit, which the loadout takes.
    fn stocked_profile() -> Profile {
        let mut profile = Profile::default();
        earn(&mut profile, 100);
        profile.stash.put(&repair_kits(1));
        profile.loadout.carried = repair_kits(1);
        profile
    }

    #[test]
    fn each_player_keeps_their_profile_in_their_own_file() {
        let dir = temp_dir("files");
        let mut profiles = Profiles::new(&dir);
        profiles.change(player(1), |profile| *profile = stocked_profile());
        assert!(dir.join(format!("iroh-{}.ron", endpoint(1))).exists());
        assert_eq!(Profiles::new(&dir).profile(player(1)), &stocked_profile());
        assert_eq!(
            Profiles::new(&dir).profile(player(2)),
            &Profile::default(),
            "a new player"
        );

        // An unreadable file is played around, never overwritten.
        let unreadable = profiles.path(player(3));
        std::fs::write(&unreadable, "not a profile").unwrap();
        let mut profiles = Profiles::new(&dir);
        profiles.change(player(3), |profile| *profile = stocked_profile());
        assert_eq!(
            std::fs::read_to_string(&unreadable).unwrap(),
            "not a profile"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_profile_is_saved_only_when_it_changed() {
        let dir = temp_dir("unchanged");
        let mut profiles = Profiles::new(&dir);
        profiles.change(player(1), |profile| *profile = stocked_profile());
        let path = profiles.path(player(1));
        std::fs::remove_file(&path).unwrap();
        profiles.change(player(1), |_| ());
        assert!(!path.exists());
        profiles.change(player(1), |profile| profile.ship_color = ShipColor::Lime);
        assert!(path.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn requests_stay_within_the_stash() {
        let config = (HoldConfig::default(), ModuleConfig::default());
        let mut profile = stocked_profile();
        let greedy = Loadout {
            own_weapon: Some(WeaponKind::GrenadeLauncher),
            carried: repair_kits(3),
            ..default()
        };
        ProfileRequest::SetLoadout(Box::new(greedy)).apply(&mut profile, &config.0, &config.1);
        assert!(profile.loadout.has_free_cannon(), "not stashed");
        assert_eq!(profile.loadout.carried.count(ItemKind::RepairKit), 1);

        ProfileRequest::Buy(Thing::Item(ItemKind::RepairKit)).apply(
            &mut profile,
            &config.0,
            &config.1,
        );
        assert_eq!(profile.stash.item_count(ItemKind::RepairKit), 2);
        assert_eq!(
            profile.stash.credits(),
            100 - kyper_profile::price(Thing::Item(ItemKind::RepairKit))
        );

        let mut broke = Profile::default();
        ProfileRequest::Buy(Thing::Item(ItemKind::RepairKit))
            .apply(&mut broke, &config.0, &config.1);
        assert_eq!(broke, Profile::default());

        // One of the two kits sells; the loadout takes the other.
        let credits = profile.stash.credits();
        for _ in 0..3 {
            ProfileRequest::Sell {
                thing: Thing::Item(ItemKind::RepairKit),
                count: 1,
            }
            .apply(&mut profile, &config.0, &config.1);
        }
        assert_eq!(profile.stash.item_count(ItemKind::RepairKit), 1);
        assert_eq!(profile.loadout.carried.count(ItemKind::RepairKit), 1);
        let sell_price = kyper_profile::sell_price(Thing::Item(ItemKind::RepairKit));
        assert_eq!(profile.stash.credits(), credits + sell_price);
    }

    /// A joiner's own engine on the free ship: buying it, then fitting it, in that order.
    #[test]
    fn a_joiner_fits_a_single_part_once_it_is_bought() {
        let config = (HoldConfig::default(), ModuleConfig::default());
        let mut profile = stocked_profile();
        earn(&mut profile, 1000);
        let banked = profile.stash.credits();
        let picked = Loadout {
            fitting: LoadoutFitting::new(OwnParts {
                stern_engine: Some(OwnPart {
                    kind: Engine::Large,
                    condition: ConditionPercent::WHOLE,
                }),
                ..default()
            })
            .unwrap(),
            ..default()
        };
        ProfileRequest::SetLoadout(Box::new(picked.clone())).apply(
            &mut profile,
            &config.0,
            &config.1,
        );
        assert_eq!(profile.loadout, Loadout::default(), "not stashed");

        let engine = Thing::Module(Module::Engine(Engine::Large));
        ProfileRequest::Buy(engine).apply(&mut profile, &config.0, &config.1);
        ProfileRequest::SetLoadout(Box::new(picked.clone())).apply(
            &mut profile,
            &config.0,
            &config.1,
        );
        assert_eq!(profile.loadout, picked);
        assert_eq!(
            profile.stash.credits(),
            banked - kyper_profile::price(engine)
        );
        assert_eq!(
            profile.loadout.gear().modules,
            [Module::Engine(Engine::Large)]
        );
    }

    /// Only what the stash holds and the credits pay for.
    #[test]
    fn a_joiner_repairs_by_request() {
        let config = (HoldConfig::default(), ModuleConfig::default());
        let part = DamagedPart {
            module: Module::Engine(Engine::Large),
            condition: ConditionPercent::new(40),
        };
        let mut profile = Profile::default();
        let repair = |profile: &mut Profile| {
            ProfileRequest::Repair(part).apply(profile, &config.0, &config.1);
        };
        repair(&mut profile);
        ProfileRequest::Buy(Thing::DamagedPart(part)).apply(&mut profile, &config.0, &config.1);
        assert_eq!(profile, Profile::default());

        profile.stash.put(&Gear {
            damaged_parts: vec![part],
            ..default()
        });
        let broke = profile.clone();
        repair(&mut profile);
        assert_eq!(profile, broke, "no credits");

        earn(&mut profile, 100);
        let credits = profile.stash.credits();
        repair(&mut profile);
        assert_eq!(profile.stash.module_count(part.module), 1);
        assert_eq!(profile.stash.count(Thing::DamagedPart(part)), 0);
        let cost = kyper_profile::repair_cost(part);
        assert_eq!(profile.stash.credits(), credits - cost);
    }

    /// Building, decoding and making, each only with what it takes, however often it is asked for.
    #[test]
    fn a_joiners_station_works_by_request() {
        let config = (HoldConfig::default(), ModuleConfig::default());
        let request = |profile: &mut Profile, request: ProfileRequest| {
            request.apply(profile, &config.0, &config.1);
        };
        let core = Thing::Module(Module::Core(Core::Fusion));
        let data_core = Thing::Valuable(Valuable::DataCore(Rarity::Legendary));
        let kind = FabricatorKind::ShipParts;
        let raise = |level| ProfileRequest::RaiseFabricator { kind, level };
        let decode = ProfileRequest::DecodeDataCore(Rarity::Legendary);

        let mut profile = Profile::default();
        for unpaid in [
            raise(FabricatorLevel::One),
            decode.clone(),
            ProfileRequest::Make(core),
            ProfileRequest::Make(Thing::Module(Module::Frame)),
            ProfileRequest::Buy(core),
        ] {
            request(&mut profile, unpaid);
        }
        assert_eq!(profile, Profile::default());

        earn(&mut profile, 100_000);
        let for_weapons = fabricator_cost(FabricatorKind::Weapons, FabricatorLevel::One);
        profile.stash.put(&for_weapons.gear());
        let before = profile.clone();
        request(&mut profile, raise(FabricatorLevel::One));
        assert_eq!(profile, before, "ship parts take other things");

        let mut goods = Gear::default();
        for kind in MaterialKind::BY_WORTH {
            goods.add(Thing::Material(kind), 1000);
        }
        for kind in SubstanceKind::BY_WORTH {
            goods.add(Thing::Substance(kind), 1000);
        }
        goods.add(data_core, 2);
        profile.stash.put(&goods);

        request(&mut profile, raise(FabricatorLevel::Three));
        assert_eq!(profile.station.fabricator(kind), None, "not at once");
        for level in FabricatorLevel::ALL {
            // The second one asks for a level it already has.
            request(&mut profile, raise(level));
            let raised = profile.clone();
            request(&mut profile, raise(level));
            assert_eq!(profile, raised);
        }
        request(&mut profile, ProfileRequest::Make(core));
        assert_eq!(profile.stash.count(core), 0, "no blueprint");
        request(&mut profile, decode.clone());
        request(&mut profile, decode);
        assert_eq!(profile.stash.count(data_core), 1, "nothing left to learn");
        let credits = profile.stash.credits();
        request(&mut profile, ProfileRequest::Make(core));
        assert_eq!(profile.stash.count(core), 1);
        assert!(profile.stash.credits() < credits);
        request(
            &mut profile,
            ProfileRequest::Make(Thing::Item(ItemKind::RepairKit)),
        );
        assert_eq!(
            profile.stash.item_count(ItemKind::RepairKit),
            0,
            "no fabricator for equipment"
        );
    }

    /// Without credits: the free ship and its cannon, but no cannon to carry or sell.
    #[test]
    fn the_free_cannon_cannot_be_carried_or_sold() {
        let config = (HoldConfig::default(), ModuleConfig::default());
        let mut profile = Profile::default();
        let mut with_spare = Loadout::default();
        with_spare.carried.weapons.push(WeaponKind::Cannon);
        ProfileRequest::SetLoadout(Box::new(with_spare)).apply(&mut profile, &config.0, &config.1);
        ProfileRequest::Sell {
            thing: Thing::Weapon(WeaponKind::Cannon),
            count: 1,
        }
        .apply(&mut profile, &config.0, &config.1);
        assert_eq!(profile, Profile::default());
    }

    #[test]
    fn a_haul_is_banked_by_ship_and_without_results_the_loadout_comes_back() {
        let dir = temp_dir("settle");
        let configs = (&HoldConfig::default(), &ModuleConfig::default());
        let mut profiles = Profiles::new(&dir);
        let taken = TakenLoadouts(
            [1, 2]
                .map(|n| {
                    profiles.change(player(n), |profile| {
                        *profile = stocked_profile();
                        profile.take_loadout(configs.0, configs.1);
                    });
                    TakenLoadout {
                        player: player(n),
                        haul: HaulSource::Results {
                            ship: format!("P{n}"),
                        },
                    }
                })
                .into(),
        );
        let results = MatchResults {
            seed: 1,
            // P2 left mid-match: their ship is gone.
            ships: vec![ShipResult {
                name: "P1".into(),
                taken_in: repair_kits(1),
                haul: Haul {
                    extracted: Gear {
                        substances: Substances::of(SubstanceKind::Brack, 7),
                        weapons: vec![WeaponKind::GrenadeLauncher],
                        ..repair_kits(2)
                    },
                    extracted_parts: Vec::new(),
                },
                fate: ShipFate::Extracted,
                kills: 0,
                drilled: Substances::NONE,
            }],
        };
        settle(&taken, Some(&results), configs, &mut profiles);
        let banked = profiles.profile(player(1)).stash.clone();
        assert_eq!(banked.credits(), 100, "nothing sells by itself");
        assert_eq!(banked.substance_count(SubstanceKind::Brack), 7);
        assert_eq!(banked.item_count(ItemKind::RepairKit), 2);
        assert_eq!(
            profiles
                .profile(player(2))
                .stash
                .item_count(ItemKind::RepairKit),
            0
        );

        let launcher = Thing::Weapon(WeaponKind::GrenadeLauncher);
        assert!(profiles.profile(player(1)).station.knows(launcher));
        assert!(!profiles.profile(player(2)).station.knows(launcher));
        assert!(
            Profiles::new(&dir)
                .profile(player(1))
                .station
                .knows(launcher),
            "saved"
        );

        let settled = profiles.profile(player(1)).clone();
        settle(&taken, None, configs, &mut profiles);
        assert_eq!(
            profiles.profile(player(1)),
            &settled,
            "nothing left to return"
        );

        profiles.change(player(1), |profile| {
            *profile = stocked_profile();
            profile.take_loadout(configs.0, configs.1);
        });
        settle(&taken, None, configs, &mut profiles);
        assert_eq!(profiles.profile(player(1)), &stocked_profile());
        std::fs::remove_dir_all(dir).unwrap();
    }

    const FRAME: Duration = Duration::from_millis(50);

    /// A server without a transport, a short match, and `players` stocked profiles.
    fn app(dir: &std::path::Path, players: &[u8]) -> App {
        let mut profiles = Profiles::new(dir);
        for &n in players {
            profiles.change(player(n), |profile| *profile = stocked_profile());
        }
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, TransformPlugin, StatesPlugin))
            .add_plugins(ServerPlugin {
                seats: Seats::new(2, 0),
                profile_dir: dir.into(),
            })
            .insert_resource(TimeUpdateStrategy::ManualDuration(FRAME))
            .insert_resource(LobbyTimes {
                countdown: Duration::ZERO,
                results: Duration::from_millis(500),
            })
            .insert_resource(MatchSettings {
                duration: Duration::from_secs(1),
                seed: Some(1),
                ..default()
            });
        app.finish();
        app.cleanup();
        app.world_mut().spawn((
            ServerMatch::default(),
            ServerSettings::default(),
            ServerRoster::default(),
        ));
        app.update();
        app
    }

    /// Player `n` connects and readies up; returns their link on the server.
    fn join_ready(app: &mut App, n: u8) -> Entity {
        let world = app.world_mut();
        let client = world
            .spawn((
                ClientOf,
                RemoteId(PeerId::Entity(n.into())),
                RemoteEndpointId(endpoint(n)),
            ))
            .id();
        world.entity_mut(client).insert(Connected);
        world
            .resource_mut::<Seats>()
            .set_readiness(client, Readiness::Ready);
        client
    }

    fn update_until(app: &mut App, what: &str, mut done: impl FnMut(&mut App) -> bool) {
        for _ in 0..400 {
            if done(app) {
                return;
            }
            app.update();
        }
        panic!("timed out waiting for {what}");
    }

    fn stashed_kits(app: &mut App, n: u8) -> u32 {
        app.world_mut()
            .resource_mut::<Profiles>()
            .profile(player(n))
            .stash
            .item_count(ItemKind::RepairKit)
    }

    fn running(app: &mut App) -> bool {
        app.world().contains_resource::<RunningMatch>()
    }

    #[test]
    fn a_match_takes_each_loadout_into_the_match_under_the_ship_name() {
        let dir = temp_dir("take");
        let mut app = app(&dir, &[1]);
        app.world_mut()
            .resource_mut::<Profiles>()
            .change(player(1), |profile| {
                let config = (HoldConfig::default(), ModuleConfig::default());
                ProfileRequest::SetShipColor(ShipColor::Lime).apply(profile, &config.0, &config.1);
            });
        join_ready(&mut app, 1);
        update_until(&mut app, "the match", running);
        assert_eq!(
            app.world().resource::<MatchSettings>().ship_colors["P1"],
            ShipColor::Lime
        );
        assert_eq!(
            app.world().resource::<MatchSettings>().loadouts.get("P1"),
            Some(&stocked_profile().loadout)
        );
        assert_eq!(stashed_kits(&mut app, 1), 0);
        assert_eq!(
            Profiles::new(&dir)
                .profile(player(1))
                .stash
                .item_count(ItemKind::RepairKit),
            1,
            "a server that loads it after a crash gives it back"
        );

        // Stranded at the end: the kit is lost. The results, which go to the players, say so.
        update_until(&mut app, "the results", |app| !running(app));
        let results = app.world().resource::<MatchResults>();
        assert_eq!(results.ships[0].taken_in, repair_kits(1));
        assert!(results.ships[0].haul.extracted.is_empty());
        assert_eq!(stashed_kits(&mut app, 1), 0);
        assert!(!app.world().contains_resource::<TakenLoadouts>());
        assert_eq!(
            Profiles::new(&dir)
                .profile(player(1))
                .stash
                .item_count(ItemKind::RepairKit),
            0,
            "nothing to give back once settled"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Player 1 extracted with a rocket and left while player 2 plays on. Returns the server.
    fn left_after_extracting(dir: &std::path::Path) -> App {
        let mut app = app(dir, &[1, 2]);
        let leaver = join_ready(&mut app, 1);
        join_ready(&mut app, 2);
        update_until(&mut app, "the match", running);
        app.update();
        let world = app.world_mut();
        let ship = world
            .query_filtered::<(Entity, &ControlledBy), With<Ship>>()
            .iter(world)
            .find(|(_, controlled_by)| controlled_by.owner == leaver)
            .unwrap()
            .0;
        world.entity_mut(ship).insert((
            ShipInactive::Extracted {
                banked: Substances::NONE,
            },
            Haul {
                extracted: Gear {
                    items: vec![ItemKind::Rocket],
                    ..Gear::default()
                },
                ..Haul::default()
            },
        ));
        // As lightyear does it; the ship goes too.
        world.entity_mut(leaver).insert(Disconnected::default());
        app.update();
        assert!(app.world().get_entity(ship).is_err());

        // Joining again and leaving without a ship changes nothing.
        let again = join_ready(&mut app, 1);
        app.update();
        app.world_mut()
            .entity_mut(again)
            .insert(Disconnected::default());
        app.update();
        assert!(running(&mut app));
        app
    }

    fn stashed_rockets(app: &mut App, n: u8) -> u32 {
        app.world_mut()
            .resource_mut::<Profiles>()
            .profile(player(n))
            .stash
            .item_count(ItemKind::Rocket)
    }

    #[test]
    fn who_leaves_after_extracting_gets_their_haul_at_the_end() {
        let dir = temp_dir("extracted");
        let mut app = left_after_extracting(&dir);
        assert_eq!(stashed_rockets(&mut app, 1), 0, "not yet");
        update_until(&mut app, "the results", |app| !running(app));
        assert_eq!(stashed_rockets(&mut app, 1), 1);
        assert_eq!(stashed_kits(&mut app, 1), 0, "used up");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn who_leaves_after_extracting_gets_their_loadout_back_without_results() {
        let dir = temp_dir("extracted_shutdown");
        let mut app = left_after_extracting(&dir);
        app.world_mut().write_message(AppExit::Success);
        app.update();
        assert_eq!(stashed_rockets(&mut app, 1), 0);
        assert_eq!(stashed_kits(&mut app, 1), 1);
        assert_eq!(stashed_kits(&mut app, 2), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn shutting_down_mid_match_gives_back_the_loadouts_of_those_who_stayed() {
        let dir = temp_dir("shutdown");
        let mut app = app(&dir, &[1, 2]);
        join_ready(&mut app, 1);
        let leaver = join_ready(&mut app, 2);
        update_until(&mut app, "the match", running);
        app.update();
        assert_eq!(stashed_kits(&mut app, 1), 0);
        assert_eq!(stashed_kits(&mut app, 2), 0);

        app.world_mut().entity_mut(leaver).remove::<Connected>();
        app.world_mut().write_message(AppExit::Success);
        app.update();
        assert_eq!(stashed_kits(&mut app, 1), 1);
        assert_eq!(stashed_kits(&mut app, 2), 0, "left mid-match");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
