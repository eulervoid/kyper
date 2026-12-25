//! Contacts over the network (PLAN §7.3, §7.6). Each side derives `Sight::contacts` from the
//! ships it has, but interest management (`interest`) leaves hidden ships off a client: a
//! lost contact's ship is despawned there after `LINGER_TICKS`, and a probe can't ping a
//! ship the client doesn't have. So the server sends each player its own ships' contacts as
//! it knows them ([`ServerContacts`]): snapshots, never the ships.
//!
//! A client shows its predicted contacts of the ships it has, and the server's of those it
//! doesn't ([`KnownContacts`]).

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy_replicon::prelude::VisibilityFilter;
use bevy_replicon::shared::server_entity_map::ServerEntityMap;
use kyper_sim::is_authoritative;
use kyper_sim::prelude::*;
use lightyear::prelude::*;
use serde::{Deserialize, Serialize};

use crate::finds::ServerFinds;

/// A player ship's contacts as the server knows them, sent only to the ship's owner
/// ([`KnowledgeOwner`]).
#[derive(Component, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ServerContacts(pub Vec<ServerContact>);

/// A [`Contact`] with its ship as the server knows it, which a client may not have.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct ServerContact {
    /// The server's entity, never mapped: an identity, not a reference to a ship on the client.
    pub ship: Entity,
    pub position: Vec2,
    pub velocity: Vec2,
    pub tick: u64,
    pub kind: ContactKind,
}

/// The link (on the server) of the client that what a ship knows goes to: its
/// [`ServerContacts`] and [`ServerFinds`], what is in its [`Hold`], what its scanner bow found
/// out ([`CargoScan`]) and that it was scanned itself ([`LastScanned`]).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(immutable)]
pub struct KnowledgeOwner(pub Entity);

// Decided by the link alone; links carry no `KnowledgeOwner`.
impl VisibilityFilter for KnowledgeOwner {
    type ClientComponent = Self;
    type Scope = (ServerContacts, ServerFinds, Hold, CargoScan, LastScanned);

    fn is_visible(&self, client: Entity, _: Option<&Self>) -> bool {
        self.0 == client
    }
}

pub(crate) fn server_plugin(app: &mut App) {
    app.add_systems(
        PostUpdate,
        publish_contacts
            .run_if(is_authoritative)
            .before(ReplicationSystems::Send),
    );
}

/// Copies each player ship's contacts; only changes are sent.
fn publish_contacts(mut ships: Query<(&Sight, &mut ServerContacts)>) {
    for (sight, mut server_contacts) in &mut ships {
        let contacts = sight
            .contacts
            .iter()
            .map(|contact| ServerContact {
                ship: contact.ship,
                position: contact.position,
                velocity: contact.velocity,
                tick: contact.tick,
                kind: contact.kind,
            })
            .collect();
        server_contacts.set_if_neq(ServerContacts(contacts));
    }
}

/// The ships an own ship knows of but doesn't see, with each ship as the server knows it:
/// what the ship remembers itself (`Sight::contacts`) on the authority; on a client, its
/// predicted contacts of the ships the client has, and the server's of those it doesn't.
#[derive(SystemParam)]
pub struct KnownContacts<'w, 's> {
    role: Res<'w, SimRole>,
    sights: Query<'w, 's, (&'static Sight, Option<&'static ServerContacts>)>,
    ships: Query<'w, 's, (), With<Ship>>,
    // Taken out of the world while replicon applies replication, so it may be missing.
    entity_map: Option<Res<'w, ServerEntityMap>>,
}

impl KnownContacts<'_, '_> {
    pub fn of(&self, ship: Entity) -> Vec<ServerContact> {
        let Ok((sight, server_contacts)) = self.sights.get(ship) else {
            return Vec::new();
        };
        let on_server = |local: Entity| match (self.role.is_authoritative(), &self.entity_map) {
            (true, _) => Some(local),
            (false, Some(entity_map)) => entity_map.to_server().get(&local).copied(),
            (false, None) => None,
        };
        let predicted = sight.contacts.iter().filter_map(|contact| {
            Some(ServerContact {
                ship: on_server(contact.ship)?,
                position: contact.position,
                velocity: contact.velocity,
                tick: contact.tick,
                kind: contact.kind,
            })
        });
        let here = |server_ship: &Entity| {
            self.entity_map
                .as_ref()
                .and_then(|entity_map| entity_map.to_client().get(server_ship))
                .is_some_and(|&local| self.ships.contains(local))
        };
        let from_server = server_contacts
            .filter(|_| !self.role.is_authoritative())
            .into_iter()
            .flat_map(|server_contacts| &server_contacts.0)
            .filter(|contact| !here(&contact.ship))
            .copied();
        predicted.chain(from_server).collect()
    }
}
