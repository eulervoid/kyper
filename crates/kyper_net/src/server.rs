//! The authoritative server: accepts clients and replicates to each what it can perceive
//! (`interest`). The app gives players their ships ([`player_ship`]).

use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use bevy::prelude::*;
use bevy_replicon::prelude::AppVisibilityExt;
use kyper_sim::input::ShipInput;
use kyper_sim::is_authoritative;
use kyper_sim::prelude::*;
use kyper_sim::transport::{Transport, WarpOut};
use lightyear::prelude::input::native::NativeStateSequence;
use lightyear::prelude::server::input::{InputValidationAppExt, authorize_controlled_targets};
use lightyear::prelude::server::*;
use lightyear::prelude::*;
use lightyear_replication::control::ControlledByRemote;

use crate::contacts::{self, KnowledgeOwner, ServerContacts};
use crate::finds::{self, ServerFinds};
use crate::iroh::IrohHost;
use crate::protocol::{MachineAlarmChannel, PlayerId, ServerMatch, ServerRoster, ServerSettings};
use crate::shared::{self, ServerTransport, ServerUnlinkReason, TurnedAway};
use crate::shots;
use crate::{drift, interest};

/// Lets the app serve: lightyear's `ServerPlugins` and the replication of the world. Add
/// [`NetSharedPlugin`](crate::shared::NetSharedPlugin) after it, then [`start_server`].
///
/// Every sim body is replicated and predicted on all clients as soon as it spawns. Without a
/// started server that costs nothing, so a local game can run on the same setup.
pub struct NetServerPlugin;

impl Plugin for NetServerPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(ServerPlugins {
            tick_duration: shared::tick_duration(),
        })
        // Children of the bodies are their looks, which each side builds for itself.
        // Lightyear would link every one of them for replication, and panic when one is
        // despawned in the frame it does.
        .register_required_components::<Replicate, DisableReplicateHierarchy>()
        .add_plugins(interest::plugin)
        .add_plugins(drift::server_plugin)
        .add_plugins(contacts::server_plugin)
        .add_plugins(finds::server_plugin)
        .add_visibility_filter::<KnowledgeOwner>()
        // A client steers only the ships it controls. This lets inputs for pre-spawned entities
        // through, but only shots are pre-spawned, and those take no input.
        .add_input_validator(authorize_controlled_targets::<NativeStateSequence<ShipInput>>)
        // Replication send rate.
        .insert_resource(ReplicationMetadata::new(Duration::from_millis(50)))
        .add_systems(
            Update,
            // Every frame, so a new session starts out right; only changes replicate.
            (publish_match, publish_settings, send_machine_alarms).run_if(is_authoritative),
        )
        .add_observer(on_new_link)
        .add_observer(on_client_connected)
        .add_observer(on_client_disconnected)
        .add_observer(abandon_player_ships)
        .add_observer(replicate_predicted::<Ship>)
        .add_observer(replicate_predicted::<Asteroid>)
        .add_observer(replicate_predicted::<Pickup>)
        .add_observer(replicate_predicted::<Canister>)
        .add_observer(replicate_predicted::<Machine>)
        .add_observer(replicate_predicted::<Transport>)
        .add_observer(replicate_predicted::<Mine>)
        .add_observer(replicate_predicted::<Seeker>)
        .add_observer(replicate_predicted::<Probe>)
        .add_observer(replicate_predicted::<GuardProbe>)
        .add_observer(replicate_predicted::<Flare>)
        .add_observer(replicate_predicted::<Decoy>)
        .add_observer(replicate_predicted::<Sentry>)
        .add_observer(replicate_predicted::<Grappler>)
        .add_observer(replicate_predicted::<GuardScout>)
        .add_observer(replicate_predicted::<Tug>)
        .add_observer(replicate_predicted::<Nest>)
        .add_observer(replicate_predicted::<Derelict>)
        .add_observer(shots::replicate_shot.run_if(is_authoritative))
        .add_observer(replicate_explosion)
        .add_observer(replicate_breakup)
        .add_observer(replicate_fog_cloud)
        .add_observer(replicate_megastructure)
        .add_observer(replicate_extraction_zone)
        .add_observer(replicate_warp_out)
        .add_observer(replicate_guard_arrival)
        .add_observer(replicate_projectile_hit);
    }
}

/// Spawns the server entity and starts it, and the session entity players who join follow
/// ([`ServerMatch`], [`ServerSettings`] and an empty [`ServerRoster`] the app fills). Over iroh,
/// the app needs [`IrohTransportPlugin`](crate::iroh::IrohTransportPlugin) (after `NetServerPlugin`), and
/// the server gets its [`Invite`](crate::iroh::Invite) once peers can reach it.
pub fn start_server(commands: &mut Commands, transport: ServerTransport) -> Entity {
    let server = match transport {
        ServerTransport::Udp { port } => {
            let addr = SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), port);
            info!("server listening on {addr}");
            commands
                .spawn((
                    Name::new("Server"),
                    NetcodeServer::new(NetcodeConfig {
                        protocol_id: shared::PROTOCOL_VERSION,
                        private_key: shared::PRIVATE_KEY,
                        ..default()
                    }),
                    LocalAddr(addr),
                    ServerUdpIo,
                ))
                .id()
        }
        ServerTransport::Iroh { secret_key } => commands
            .spawn((Name::new("Server"), RawServer, IrohHost { secret_key }))
            .id(),
    };
    commands.trigger(Start { entity: server });
    commands.spawn(server_session());
    server
}

/// The session entity: clients follow the server's match by it.
pub(crate) fn server_session() -> impl Bundle {
    (
        Name::new("ServerSession"),
        ServerMatch::default(),
        ServerSettings::default(),
        ServerRoster::default(),
        Replicate::to_clients(NetworkTarget::All),
    )
}

/// The countdown to the next match, in the lobby. The app inserts it, ticks it and starts
/// the match when it is done; the players who joined see it ([`ServerMatch::Countdown`]).
#[derive(Resource, Debug, Clone)]
pub struct MatchCountdown(pub Timer);

/// Mirrors the sim's match on the session entity.
fn publish_match(
    running: Option<Res<RunningMatch>>,
    results: Option<Res<MatchResults>>,
    countdown: Option<Res<MatchCountdown>>,
    mut sessions: Query<&mut ServerMatch>,
) {
    let server_match = match (running, results, countdown) {
        (Some(running), ..) => ServerMatch::Running(*running),
        (None, Some(results), _) => ServerMatch::Over(results.clone()),
        (None, None, Some(countdown)) => ServerMatch::Countdown {
            seconds_left: countdown.0.remaining_secs().ceil() as u32,
        },
        (None, None, None) => ServerMatch::Idle,
    };
    for mut session in &mut sessions {
        session.set_if_neq(server_match.clone());
    }
}

/// Mirrors the match's settings on the session entity when they change or it is new.
fn publish_settings(settings: Res<MatchSettings>, mut sessions: Query<&mut ServerSettings>) {
    for mut session in &mut sessions {
        if settings.is_changed() || session.is_added() {
            session.set_if_neq(ServerSettings(settings.clone()));
        }
    }
}

/// Tells each player who joined of trouble with their machines, wherever their ship is and
/// also once it is out.
fn send_machine_alarms(
    mut alarms: MessageReader<MachineAlarm>,
    ships: Query<(&Name, &ControlledBy), With<Ship>>,
    mut senders: Query<&mut MessageSender<MachineAlarm>>,
) {
    for alarm in alarms.read() {
        let owners = ships.iter().filter(|(name, _)| **name == alarm.owner);
        for (_, controlled_by) in owners {
            if let Ok(mut sender) = senders.get_mut(controlled_by.owner) {
                sender.send::<MachineAlarmChannel>(alarm.clone());
            }
        }
    }
}

/// A new link (not yet authenticated): enable replication towards it.
fn on_new_link(trigger: On<Add<LinkOf>>, mut commands: Commands) {
    commands.entity(trigger.entity).insert(ReplicationSender);
}

/// What makes `ship` the ship of the connected client `client` (its link entity on the
/// server): the client predicts it with its own inputs, the others from rebroadcast ones.
/// The client is sent what only this ship knows ([`KnowledgeOwner`]), which the others aren't.
/// If the client leaves, the ship becomes a derelict ([`abandon_player_ships`]).
pub fn player_ship(client: Entity, peer: PeerId) -> impl Bundle {
    (
        PlayerId(peer),
        ControlledBy {
            owner: client,
            lifetime: Lifetime::Persistent,
        },
        ServerContacts::default(),
        ServerFinds::default(),
        KnowledgeOwner(client),
    )
}

/// A player left (quit, timed out or was kicked) mid-match: their ship becomes a derelict
/// others can salvage (`AbandonShip`). The ship's `ControlledBy` is `Lifetime::Persistent`,
/// so lightyear leaves the ship to this.
fn abandon_player_ships(
    trigger: On<Add<Disconnected>>,
    clients: Query<&ControlledByRemote, With<ClientOf>>,
    mut commands: Commands,
) {
    let Ok(ships) = clients.get(trigger.entity) else {
        return;
    };
    for &ship in ships.collection() {
        info!("{ship} is abandoned");
        commands.trigger(AbandonShip { entity: ship });
    }
}

/// Doesn't let the player linked through `client` (their link entity on the server) in, and
/// tells them `why`.
pub fn turn_away(commands: &mut Commands, client: Entity, why: TurnedAway) {
    commands.trigger(Unlink {
        entity: client,
        reason: ServerUnlinkReason::TurnedAway(why).unlink_reason(),
    });
}

fn on_client_connected(trigger: On<Add<Connected>>, clients: Query<&RemoteId, With<ClientOf>>) {
    if let Ok(remote) = clients.get(trigger.entity) {
        info!("client {:?} connected", remote.0);
    }
}

fn on_client_disconnected(
    trigger: On<Add<Disconnected>>,
    clients: Query<(&RemoteId, &Disconnected), With<ClientOf>>,
) {
    if let Ok((remote, disconnected)) = clients.get(trigger.entity) {
        info!("client {:?} left: {}", remote.0, disconnected.reason);
    }
}

/// World bodies, ships included, are replicated to everyone and predicted everywhere
/// (lightyear's recommended setup for interacting physics bodies, so contacts and tows
/// exist in every world).
fn replicate_predicted<C: Component>(trigger: On<Add<C>>, mut commands: Commands) {
    commands.entity(trigger.entity).insert((
        Replicate::to_clients(NetworkTarget::All),
        PredictionTarget::to_clients(NetworkTarget::All),
    ));
}

/// Explosions are applied by the server; clients only show them.
fn replicate_explosion(trigger: On<Add<Explosion>>, mut commands: Commands) {
    commands
        .entity(trigger.entity)
        .insert(Replicate::to_clients(NetworkTarget::All));
}

/// Things break up on the server; clients only show it.
fn replicate_breakup(trigger: On<Add<Breakup>>, mut commands: Commands) {
    commands
        .entity(trigger.entity)
        .insert(Replicate::to_clients(NetworkTarget::All));
}

/// Fog clouds (and smoke) are placed by the server and always visible; clients only show
/// them.
fn replicate_fog_cloud(trigger: On<Add<FogCloud>>, mut commands: Commands) {
    commands
        .entity(trigger.entity)
        .insert(Replicate::to_clients(NetworkTarget::All));
}

/// The megastructure is placed by the server, static and always visible.
fn replicate_megastructure(trigger: On<Add<MegastructureSegment>>, mut commands: Commands) {
    commands
        .entity(trigger.entity)
        .insert(Replicate::to_clients(NetworkTarget::All));
}

/// The extraction zones are placed by the server, static and always visible.
fn replicate_extraction_zone(trigger: On<Add<ExtractionZone>>, mut commands: Commands) {
    commands
        .entity(trigger.entity)
        .insert(Replicate::to_clients(NetworkTarget::All));
}

/// Transports warp out on the server; clients only show the flash.
fn replicate_warp_out(trigger: On<Add<WarpOut>>, mut commands: Commands) {
    commands
        .entity(trigger.entity)
        .insert(Replicate::to_clients(NetworkTarget::All));
}

/// Every player is told where a Guard squad came in, wherever they are.
fn replicate_guard_arrival(trigger: On<Add<GuardArrival>>, mut commands: Commands) {
    commands
        .entity(trigger.entity)
        .insert(Replicate::to_clients(NetworkTarget::All));
}

/// Shots land on the server; clients only show the hit.
fn replicate_projectile_hit(trigger: On<Add<ProjectileHit>>, mut commands: Commands) {
    commands
        .entity(trigger.entity)
        .insert(Replicate::to_clients(NetworkTarget::All));
}

#[cfg(test)]
mod tests {
    use bevy_replicon::shared::server_entity_map::ServerEntityMap;
    use lightyear::prelude::input::native::{ActionState, InputMarker};

    use super::*;
    use crate::test_session::Session;

    #[test]
    fn a_player_who_left_abandons_their_ship() {
        #[derive(Resource, Default)]
        struct Abandoned(Vec<Entity>);

        let mut app = App::new();
        app.init_resource::<Abandoned>()
            .add_observer(abandon_player_ships)
            .add_observer(
                |trigger: On<AbandonShip>, mut abandoned: ResMut<Abandoned>| {
                    abandoned.0.push(trigger.entity);
                },
            );
        let world = app.world_mut();
        let client = world.spawn(ClientOf).id();
        let ship = world.spawn(player_ship(client, PeerId::Entity(7))).id();
        world.spawn(ShipInput::default());

        world.entity_mut(client).insert(Disconnected::default());
        world.flush();

        assert_eq!(world.resource::<Abandoned>().0, [ship]);
    }

    /// A modified client sends input for its own ship and for another player's: only its own one
    /// follows.
    #[test]
    fn a_client_cannot_steer_another_players_ship() {
        let mut session = Session::start(2);
        let links = [session.clients[0].1, session.clients[1].1];
        let world = session.server.world_mut();
        let config = world.resource::<ShipConfig>().clone();
        let [own, rival] = [(links[0], 1), (links[1], 2)].map(|(link, number)| {
            let place = Vec2::X * 12.0 * number as f32;
            let ship = spawn_ship(&mut world.commands(), &config, place);
            world.flush();
            world
                .entity_mut(ship)
                .insert(player_ship(link, PeerId::Entity(number)));
            ship
        });
        let copy = |client: &App, ship| {
            let entity_map = client.world().resource::<ServerEntityMap>();
            entity_map.to_client().get(&ship).copied()
        };
        session.tick_until("the ships", |_, clients| {
            let client = &clients[0].0;
            copy(client, rival).is_some()
                && copy(client, own)
                    .is_some_and(|own| client.world().get::<InputMarker<ShipInput>>(own).is_some())
        });

        let input = ShipInput {
            aim: Vec2::Y,
            brake: true,
            fire: true,
            ..default()
        };
        let client = &mut session.clients[0].0;
        for ship in [own, rival] {
            let copy = copy(client, ship).unwrap();
            client
                .world_mut()
                .entity_mut(copy)
                .insert((InputMarker::<ShipInput>::default(), ActionState(input)));
        }
        // Both ships' inputs travel in the same messages.
        for _ in 0..64 {
            session.tick();
            let steered = session.server.world().get::<ShipInput>(rival);
            assert_eq!(steered, Some(&ShipInput::default()));
        }
        let steered = session.server.world().get::<ShipInput>(own);
        assert_eq!(steered, Some(&input.sanitized()));
    }
}
