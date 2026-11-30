//! Prints every raw value gilrs reports for the triggers (RT2/LT2), unfiltered, with the
//! time since start and since the trigger's previous report. Set up like bevy_gilrs (no
//! default filters, only `axis_dpad_to_button`), so it sees what the client sees.
//!
//! Once a second without trigger reports it also prints the value gilrs last stored per
//! trigger, so a trigger released without a final report shows up as a value that stays.
//!
//! Run: `cargo build --workspace --examples`, then
//! `./target/debug/examples/gamepad_triggers [seconds]` (default 120)

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use gilrs::{Axis, Button, EventType, Filter, GilrsBuilder, ev::filter::axis_dpad_to_button};

#[allow(dead_code)]
#[path = "../src/gamepad_mappings.rs"]
mod gamepad_mappings;

const TRIGGERS: [Button; 2] = [Button::LeftTrigger2, Button::RightTrigger2];

fn main() {
    let seconds = std::env::args()
        .nth(1)
        .map_or(120, |arg| arg.parse().expect("seconds"));
    gamepad_mappings::install();
    let mut gilrs = GilrsBuilder::new()
        .with_default_filters(false)
        .set_update_state(false)
        .build()
        .expect("gilrs init");
    for (id, pad) in gilrs.gamepads() {
        println!(
            "pad {id}: name={:?} mapping={:?}",
            pad.name(),
            pad.mapping_source()
        );
    }
    println!("Press and release RT2/LT2 until one hangs in the game, for {seconds} s...");

    let start = Instant::now();
    let end = start + Duration::from_secs(seconds);
    let mut last_report: HashMap<String, Instant> = HashMap::new();
    let mut last_any_report = start;
    let mut last_summary = start;
    while Instant::now() < end {
        while let Some(event) = gilrs
            .next_event_blocking(Some(Duration::from_millis(50)))
            .filter_ev(&axis_dpad_to_button, &mut gilrs)
        {
            gilrs.update(&event);
            let now = Instant::now();
            let (label, value, code) = match event.event {
                EventType::ButtonChanged(button, value, code) if TRIGGERS.contains(&button) => {
                    (format!("{button:?}"), value, code)
                }
                // Unmapped controllers report triggers as Z axes.
                EventType::AxisChanged(axis @ (Axis::LeftZ | Axis::RightZ), value, code) => {
                    (format!("{axis:?}"), value, code)
                }
                EventType::ButtonPressed(button, _) | EventType::ButtonReleased(button, _)
                    if TRIGGERS.contains(&button) =>
                {
                    println!(
                        "{:>9.3}s pad {} {:?}",
                        (now - start).as_secs_f32(),
                        event.id,
                        event.event
                    );
                    continue;
                }
                EventType::Connected => {
                    let pad = gilrs.gamepad(event.id);
                    println!(
                        "{:>9.3}s pad {} connected: name={:?} mapping={:?}",
                        (now - start).as_secs_f32(),
                        event.id,
                        pad.name(),
                        pad.mapping_source(),
                    );
                    continue;
                }
                EventType::Disconnected | EventType::Dropped => {
                    println!(
                        "{:>9.3}s pad {} {:?}",
                        (now - start).as_secs_f32(),
                        event.id,
                        event.event
                    );
                    continue;
                }
                _ => continue,
            };
            let key = format!("{}:{label}", event.id);
            let since_previous = last_report.insert(key, now).map(|previous| now - previous);
            println!(
                "{:>9.3}s pad {} {label:<13} code={code} value={value:.4} (+{} ms)",
                (now - start).as_secs_f32(),
                event.id,
                since_previous.map_or("-".to_string(), |gap| gap.as_millis().to_string()),
            );
            last_any_report = now;
        }

        let now = Instant::now();
        if now - last_any_report > Duration::from_secs(1)
            && now - last_summary > Duration::from_secs(1)
        {
            last_summary = now;
            for (id, pad) in gilrs.gamepads() {
                let values: Vec<String> = TRIGGERS
                    .iter()
                    .map(|&button| {
                        let value = pad
                            .button_data(button)
                            .map_or("-".to_string(), |data| format!("{:.4}", data.value()));
                        format!("{button:?}={value}")
                    })
                    .collect();
                println!(
                    "{:>9.3}s pad {id} stored {}",
                    (now - start).as_secs_f32(),
                    values.join(" ")
                );
            }
        }
    }
}
