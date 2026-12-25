//! The simulation must run without any rendering or windowing, as it does in the dedicated server.
//! One module per topic, all in one target: each target links Bevy and avian again.

#[path = "../common/mod.rs"]
mod common;

mod ai;
mod ai_finishing;
mod ai_hazards_and_items;
mod ai_launched_items;
mod ai_mining;
mod canister_mounts;
mod canisters;
mod client_prediction;
mod collector_drones;
mod collision_assist;
mod deposits;
mod depots;
mod determinism;
mod drilling;
mod flight;
mod gas;
mod guard_probes;
mod guard_scouts;
mod guards;
mod hazards;
mod hunting_tools;
mod impacts;
mod inventory;
mod items;
mod launched_items;
mod loadouts;
mod match_loop;
mod prospecting;
mod rigs;
mod rock_families;
mod salvage;
mod sentries;
mod ship_ends;
mod ship_parts;
mod ship_sentries;
mod sight;
mod synthesizers;
mod towing;
mod tractor_beam;
mod transports;
mod turn_assist;
mod weapons;
