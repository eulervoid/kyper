//! Where the server's replication traffic goes: per entity kind and component, the bytes of
//! component data each client is sent. `report` sums it up.
//!
//! Counted on every replication send: each component that changed since the previous send,
//! at its serialized size (postcard, as replicon sends it), for each client it is visible to.
//! An entity whose priority for a client (its `PriorityMap` entry, else `ReplicatePriority`)
//! is 0 is not counted for that client in that send (`drift.rs` schedules sends that way).
//! Message headers, entity IDs and resends after loss are not in it; the difference to the
//! bytes measured on the link (`N` lines) is that overhead plus inputs and other messages.

use std::collections::BTreeMap;

use avian2d::prelude::*;
use bevy::ecs::resource::IsResource;
use bevy::ecs::world::EntityRef;
use bevy::prelude::*;
use bevy_replicon::server::ServerSystems;
use bevy_replicon::server::server_tick::ServerTick;
use bevy_replicon::shared::backend::server_messages::ServerMessages;
use kyper_net::interest::Interest;
use kyper_net::protocol::{
    PlayerId, WireAngularVelocity, WireLinearVelocity, WirePosition, WireRotation,
};
use kyper_sim::clamp::Clamp;
use kyper_sim::input::PreviousShipInput;
use kyper_sim::prelude::*;
use kyper_sim::rig::Rig;
use kyper_sim::transport::Transport;
use kyper_sim::weapon::{Projectile, ProjectileHit, Weapons};
use lightyear::prelude::server::ClientOf;
use lightyear::prelude::*;
use serde::Serialize;

pub fn plugin(app: &mut App) {
    app.init_resource::<ComponentTraffic>()
        .add_systems(
            PostUpdate,
            (
                (
                    count_as::<Position, WirePosition>,
                    count_as::<Rotation, WireRotation>,
                    count_as::<LinearVelocity, WireLinearVelocity>,
                    count_as::<AngularVelocity, WireAngularVelocity>,
                    count::<PlayerId>,
                    count::<Ship>,
                    count::<Asteroid>,
                    count::<AsteroidShape>,
                    count::<Health>,
                    count::<Shield>,
                    count::<Turret>,
                    count::<Weapons>,
                    count::<PreviousShipInput>,
                    count::<TractorBeam>,
                    count::<ShipInactive>,
                ),
                (
                    count::<Pickup>,
                    count::<Transport>,
                    count::<BeaconCharge>,
                    count::<Haul>,
                    count::<Exposure>,
                    count::<SubstanceDeposit>,
                    (count::<Hold>, count::<HoldFill>),
                    count::<CanisterMounts>,
                    count::<ItemUse>,
                    count::<Clamp>,
                    count::<Canister>,
                    count::<Mine>,
                    count::<Seeker>,
                    count::<Grappler>,
                    count::<GuardScout>,
                    count::<Tug>,
                ),
                (
                    count::<Nest>,
                    (
                        count::<Machine>,
                        count::<Rig>,
                        count::<Synthesizer>,
                        count::<Packing>,
                    ),
                    (count::<Sentry>, count::<HostileTo>),
                    count::<Derelict>,
                    count::<Salvage>,
                    count::<Explosion>,
                    count::<Breakup>,
                    count::<WarpOut>,
                    count::<Projectile>,
                    count::<ProjectileHit>,
                    count::<HitZones>,
                    count::<Brake>,
                ),
            )
                .run_if(resource_changed::<ServerTick>)
                .before(ServerSystems::Send),
        )
        .init_resource::<MessageTraffic>()
        .add_systems(
            PostUpdate,
            count_messages
                .after(ServerSystems::Send)
                .before(ServerSystems::SendPackets),
        )
        .add_systems(Last, report_on_exit);
}

/// (client, replicon channel) -> (messages, bytes): the replication messages as replicon
/// hands them to lightyear, before lightyear packs them into packets.
#[derive(Resource, Default)]
struct MessageTraffic(BTreeMap<(u64, &'static str), (u64, u64)>);

fn count_messages(
    messages: Res<ServerMessages>,
    clients: Query<&RemoteId>,
    mut traffic: ResMut<MessageTraffic>,
) {
    for (client, channel, message) in messages.iter_sent() {
        let Ok(remote) = clients.get(client) else {
            continue;
        };
        let channel = match channel {
            0 => "updates",
            1 => "mutations",
            _ => "other",
        };
        let tally = traffic.0.entry((remote.0.to_bits(), channel)).or_default();
        tally.0 += 1;
        tally.1 += message.len() as u64;
    }
}

/// (client, entity kind, component) -> (times sent, bytes).
#[derive(Resource, Default)]
struct ComponentTraffic(BTreeMap<(u64, &'static str, &'static str), (u64, u64)>);

/// Adds the changed `C`s to each client's tally. Runs only on sends, so "changed" means
/// "since the previous send".
fn count<C: Component + Serialize + Clone>(
    components: Query<
        (Entity, Ref<C>, Option<&ReplicatePriority>, EntityRef),
        (With<Replicating>, Without<IsResource>),
    >,
    clients: Query<(&RemoteId, Option<&Interest>, &PriorityMap), (With<ClientOf>, With<Connected>)>,
    traffic: ResMut<ComponentTraffic>,
) {
    count_as::<C, C>(components, clients, traffic);
}

/// [`count`] for components that go over the wire as another type (`protocol.rs`).
fn count_as<C: Component + Clone + Into<W>, W: Serialize>(
    // `EntityRef` would read resources too (they are entities): the counts are one of them.
    components: Query<
        (Entity, Ref<C>, Option<&ReplicatePriority>, EntityRef),
        (With<Replicating>, Without<IsResource>),
    >,
    clients: Query<(&RemoteId, Option<&Interest>, &PriorityMap), (With<ClientOf>, With<Connected>)>,
    mut traffic: ResMut<ComponentTraffic>,
) {
    let name = short_type_name::<C>();
    for (entity, component, priority, entity_ref) in &components {
        if !component.is_changed() {
            continue;
        }
        let wire: W = C::clone(&component).into();
        let bytes = postcard::to_allocvec(&wire).map_or(0, |bytes| bytes.len() as u64);
        let kind = entity_kind(entity_ref);
        let observable = entity_ref.contains::<Observable>();
        for (remote, interest, priorities) in &clients {
            let visible = !observable || interest.is_none_or(|interest| interest.shows(entity));
            let priority = priorities
                .get(&entity)
                .copied()
                .or(priority.map(|priority| priority.0))
                .unwrap_or(1.0);
            if visible && priority > 0.0 {
                let tally = traffic
                    .0
                    .entry((remote.0.to_bits(), kind, name))
                    .or_default();
                tally.0 += 1;
                tally.1 += bytes;
            }
        }
    }
}

fn short_type_name<C>() -> &'static str {
    let full = std::any::type_name::<C>();
    full.rsplit("::").next().unwrap_or(full)
}

fn entity_kind(entity: EntityRef) -> &'static str {
    let kinds: [(&'static str, bool); 19] = [
        ("ship", entity.contains::<Ship>()),
        ("asteroid", entity.contains::<Asteroid>()),
        ("pickup", entity.contains::<Pickup>()),
        ("canister", entity.contains::<Canister>()),
        ("machine", entity.contains::<Machine>()),
        ("transport", entity.contains::<Transport>()),
        ("mine", entity.contains::<Mine>()),
        ("seeker", entity.contains::<Seeker>()),
        ("sentry", entity.contains::<Sentry>()),
        ("grappler", entity.contains::<Grappler>()),
        ("guard scout", entity.contains::<GuardScout>()),
        ("tug", entity.contains::<Tug>()),
        ("nest", entity.contains::<Nest>()),
        ("derelict", entity.contains::<Derelict>()),
        ("explosion", entity.contains::<Explosion>()),
        ("breakup", entity.contains::<Breakup>()),
        ("warp-out", entity.contains::<WarpOut>()),
        ("projectile", entity.contains::<Projectile>()),
        ("projectile-hit", entity.contains::<ProjectileHit>()),
    ];
    kinds
        .into_iter()
        .find(|(_, is)| *is)
        .map_or("other", |(kind, _)| kind)
}

/// `K <peer> <kind> <component> <times sent> <bytes>` and `M <peer> <channel> <messages>
/// <bytes>` per client when the server exits.
fn report_on_exit(
    mut exit: MessageReader<AppExit>,
    traffic: Res<ComponentTraffic>,
    messages: Res<MessageTraffic>,
) {
    if exit.read().last().is_none() {
        return;
    }
    for ((peer, channel), (count, bytes)) in &messages.0 {
        println!("M {peer} {channel} {count} {bytes}");
    }
    for ((peer, kind, component), (times, bytes)) in &traffic.0 {
        println!("K {peer} {kind} {component} {times} {bytes}");
    }
}
