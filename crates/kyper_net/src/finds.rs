//! What a player's prospectors found, over the network (PLAN §2.3, §3.4). The server keeps each
//! ship's `Survey`, and never sends a `HiddenVein` or a `GasPocket`. A player gets the finds of their own ships
//! ([`ServerFinds`]), nobody else's, and their client copies them into the ship's `Survey`, where
//! the sim and the views look them up as in a local game.

use bevy::ecs::entity::MapEntities;
use bevy::prelude::*;
use kyper_sim::is_authoritative;
use kyper_sim::prelude::*;
use lightyear::prelude::*;
use serde::{Deserialize, Serialize};

/// The finds of a player's ship, sent only to its owner ([`KnowledgeOwner`]).
///
/// [`KnowledgeOwner`]: crate::contacts::KnowledgeOwner
#[derive(Component, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[component(map_entities)]
pub struct ServerFinds(pub Vec<ServerFind>);

/// A [`Find`] on the wire. Its rock is one every client has, bare as it may look there.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct ServerFind {
    pub rock: Entity,
    pub finding: Finding,
}

impl MapEntities for ServerFinds {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        for find in &mut self.0 {
            find.rock = mapper.get_mapped(find.rock);
        }
    }
}

pub(crate) fn server_plugin(app: &mut App) {
    app.add_systems(
        PostUpdate,
        publish_finds
            .run_if(is_authoritative)
            .before(ReplicationSystems::Send),
    );
}

pub(crate) fn client_plugin(app: &mut App) {
    app.add_systems(
        PreUpdate,
        take_in_finds
            .run_if(not(is_authoritative))
            .after(ReplicationSystems::Receive),
    );
}

fn publish_finds(mut ships: Query<(&Survey, &mut ServerFinds), Changed<Survey>>) {
    for (survey, mut server_finds) in &mut ships {
        let finds = survey
            .finds
            .iter()
            .map(|&Find { rock, finding }| ServerFind { rock, finding })
            .collect();
        server_finds.set_if_neq(ServerFinds(finds));
    }
}

fn take_in_finds(mut ships: Query<(&ServerFinds, &mut Survey), Changed<ServerFinds>>) {
    for (server_finds, mut survey) in &mut ships {
        survey.finds = server_finds
            .0
            .iter()
            .map(|&ServerFind { rock, finding }| Find { rock, finding })
            .collect();
    }
}

#[cfg(test)]
mod tests {
    use kyper_sim::asteroid::AsteroidFieldConfig;
    use kyper_sim::asteroid::asteroid_bundle;

    use super::*;
    use crate::protocol::PlayerId;
    use crate::server::player_ship;
    use crate::test_session::Session;

    /// Of the client's rocks, how many show substances, and what its own ship's survey holds.
    fn knows(client: &mut App) -> (usize, Vec<Find>) {
        let world = client.world_mut();
        let showing = world.query::<&SubstanceDeposit>().iter(world).count();
        let finds = world
            .query::<&Survey>()
            .iter(world)
            .flat_map(|survey| survey.finds.clone())
            .collect();
        (showing, finds)
    }

    /// No client is sent a hidden vein or a gas pocket; what one player's prospector found reaches that player
    /// only; laid bare, the vein shows to both.
    #[test]
    fn only_the_finder_is_told_of_a_hidden_vein() {
        let mut session = Session::start(2);
        let deposit = SubstanceDeposit {
            kind: DepositKind::Morvane,
            richness: 0.2,
        };
        let links = [session.clients[0].1, session.clients[1].1];
        let world = session.server.world_mut();
        let field = world.resource::<AsteroidFieldConfig>().clone();
        let shape = AsteroidShape::procedural(RockFamily::Boulder, 7, 6.0);
        let rock = world
            .spawn((
                asteroid_bundle(shape, &field, Vec2::new(0.0, 30.0), 0.0),
                HiddenVein(deposit),
            ))
            .id();
        let gas = GasPocket { units: 90 };
        let shape = AsteroidShape::procedural(RockFamily::Boulder, 8, 6.0);
        let gas_rock = world
            .spawn((
                asteroid_bundle(shape, &field, Vec2::new(0.0, 60.0), 0.0),
                gas,
            ))
            .id();
        let found = [
            (rock, Finding::Substances(deposit)),
            (gas_rock, Finding::Gas(gas)),
        ];
        let finds = [
            found.map(|(rock, finding)| Find { rock, finding }).to_vec(),
            Vec::new(),
        ];
        for ((link, finds), number) in links.into_iter().zip(finds).zip(1..) {
            let config = world.resource::<ShipConfig>().clone();
            let place = Vec2::X * 10.0 * number as f32;
            let ship = spawn_ship(&mut world.commands(), &config, place);
            world.flush();
            world
                .entity_mut(ship)
                .insert(player_ship(link, PeerId::Entity(number)));
            world.get_mut::<Survey>(ship).unwrap().finds = finds;
        }
        session.tick_until("the ships and the rock", |_, clients| {
            clients.iter_mut().all(|(client, _)| {
                let world = client.world_mut();
                let ships = world.query::<&PlayerId>().iter(world).count();
                let rocks = world.query::<&Asteroid>().iter(world).count();
                (ships, rocks) == (2, 2)
            }) && !knows(&mut clients[0].0).1.is_empty()
        });
        // Long enough for anything else to arrive.
        for _ in 0..64 {
            session.tick();
        }
        let [(finder, _), (other, _)] = &mut session.clients[..] else {
            panic!("two clients");
        };
        let (showing, finds) = knows(finder);
        assert_eq!(showing, 0);
        let findings: Vec<Finding> = finds.iter().map(|find| find.finding).collect();
        assert_eq!(findings, found.map(|(_, finding)| finding));
        assert!(finder.world().get::<Asteroid>(finds[0].rock).is_some());
        assert_eq!(knows(other), (0, Vec::new()));
        for client in [finder, other] {
            let world = client.world_mut();
            let known_ships = world.query::<&ServerFinds>().iter(world).count();
            assert_eq!(known_ships, 1, "its own ship's only");
            assert_eq!(world.query::<&HiddenVein>().iter(world).count(), 0);
            assert_eq!(world.query::<&GasPocket>().iter(world).count(), 0);
        }

        session
            .server
            .world_mut()
            .entity_mut(rock)
            .remove::<HiddenVein>()
            .insert(deposit);
        session.tick_until("the open vein", |_, clients| {
            clients.iter_mut().all(|(client, _)| knows(client).0 == 1)
        });
    }
}
