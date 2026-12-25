//! For tests: a server and its clients in one process, ticking in lockstep.

use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use aeronet_io::connection::{LocalAddr, PeerAddr};
use bevy::prelude::*;
use bevy::state::app::StatesPlugin;
use bevy::time::TimeUpdateStrategy;
use kyper_sim::prelude::*;
use lightyear::prelude::client::RawClient;
use lightyear::prelude::server::RawServer;
use lightyear::prelude::*;

use crate::client::NetClientPlugin;
use crate::server::{NetServerPlugin, server_session};
use crate::shared::{NetSharedPlugin, tick_duration};

/// The sim in this role, an empty arena.
fn app(role: SimRole) -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, TransformPlugin, StatesPlugin));
    match role {
        SimRole::Client => app.add_plugins(NetClientPlugin),
        SimRole::Server | SimRole::Standalone => app.add_plugins(NetServerPlugin),
    };
    app.add_plugins(NetSharedPlugin { role })
        .insert_resource(TimeUpdateStrategy::ManualDuration(tick_duration()));
    app.finish();
    app.cleanup();
    app
}

/// A server and its clients, their links joined in memory instead of by a transport.
pub(crate) struct Session {
    pub(crate) server: App,
    /// Each with its link on the server.
    pub(crate) clients: Vec<(App, Entity)>,
}

impl Session {
    pub(crate) fn start(client_count: u8) -> Self {
        let mut server = app(SimRole::Server);
        let endpoint = server.world_mut().spawn(RawServer).id();
        server.world_mut().entity_mut(endpoint).insert(Linked);
        let clients = (1..=client_count)
            .map(|number| {
                let peer = PeerId::Entity(number.into());
                let address = SocketAddr::from((Ipv4Addr::LOCALHOST, number.into()));
                let link = server
                    .world_mut()
                    .spawn((
                        LinkOf { endpoint },
                        Link::default(),
                        PeerAddr(address),
                        RemoteId(peer),
                    ))
                    .id();
                server.world_mut().entity_mut(link).insert(Linked);

                let mut client = app(SimRole::Client);
                let world = client.world_mut();
                world.insert_resource(PredictionManager::default());
                let own_link = world
                    .spawn((
                        Client,
                        RawClient,
                        ReplicationReceiver,
                        LocalAddr(address),
                        LocalId(peer),
                    ))
                    .id();
                world.entity_mut(own_link).insert(Linked);
                (client, link)
            })
            .collect();
        Self { server, clients }
    }

    /// A session in a match without AI ships, its world placed and running on every side.
    pub(crate) fn start_match(client_count: u8) -> Self {
        let mut session = Self::start(client_count);
        session.server.insert_resource(MatchSettings {
            ai_count: 0,
            duration: Duration::MAX,
            seed: Some(1),
            ..default()
        });
        let world = session.server.world_mut();
        world.spawn(server_session());
        world
            .resource_mut::<NextState<MatchState>>()
            .set(MatchState::Running);
        session.tick_until("the match", |_, clients| {
            clients.iter().all(|(client, _)| {
                *client.world().resource::<State<MatchState>>().get() == MatchState::Running
            })
        });
        session
    }

    /// One tick on every side, and what they sent each other.
    pub(crate) fn tick(&mut self) {
        self.server.update();
        for (client, link) in &mut self.clients {
            client.update();
            let mut own_links = client
                .world_mut()
                .query_filtered::<&mut Link, With<RawClient>>();
            let mut own = own_links.single_mut(client.world_mut()).unwrap();
            let mut servers = self.server.world_mut().get_mut::<Link>(*link).unwrap();
            own.send
                .drain()
                .for_each(|payload| servers.recv.push_raw(payload.into()));
            servers
                .send
                .drain()
                .for_each(|payload| own.recv.push_raw(payload.into()));
        }
    }

    pub(crate) fn tick_until(
        &mut self,
        what: &str,
        mut done: impl FnMut(&mut World, &mut [(App, Entity)]) -> bool,
    ) {
        for _ in 0..400 {
            self.tick();
            if done(self.server.world_mut(), &mut self.clients) {
                return;
            }
        }
        panic!("timed out waiting for {what}");
    }
}
