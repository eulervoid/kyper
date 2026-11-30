//! Prints raw gamepad events (with native codes) for 20 seconds.
//! Used to build an SDL mapping for controllers gilrs doesn't know.
//!
//! Run: cargo run -p kyper_client --example gamepad_raw

use std::time::{Duration, Instant};

use gilrs::{EventType, Gilrs};

#[allow(dead_code)]
#[path = "../src/gamepad_mappings.rs"]
mod gamepad_mappings;

fn main() {
    gamepad_mappings::install();
    let mut gilrs = Gilrs::new().expect("gilrs init");
    for (id, pad) in gilrs.gamepads() {
        println!(
            "pad {id}: name={:?} uuid={} mapping={:?} vid={:?} pid={:?}",
            pad.name(),
            uuid::Uuid::from_bytes(pad.uuid()).simple(),
            pad.mapping_source(),
            pad.vendor_id(),
            pad.product_id(),
        );
    }
    println!(
        "Move each stick fully, then press every button once (A B X Y, L R, ZL ZR, +, -, stick clicks, D-pad)..."
    );

    let mut last_axis: std::collections::HashMap<String, f32> = Default::default();
    let end = Instant::now() + Duration::from_secs(45);
    while Instant::now() < end {
        while let Some(ev) = gilrs.next_event_blocking(Some(Duration::from_millis(50))) {
            match ev.event {
                EventType::ButtonPressed(b, code) => println!("press   {b:?} code={code}"),
                EventType::AxisChanged(a, v, code) => {
                    let key = format!("{code}");
                    let prev = last_axis.get(&key).copied().unwrap_or(0.0);
                    if (v - prev).abs() > 0.3 || (v.abs() > 0.95 && prev.abs() <= 0.95) {
                        println!("axis    {a:?} code={code} value={v:.2}");
                        last_axis.insert(key, v);
                    }
                }
                EventType::Connected => {
                    let pad = gilrs.gamepad(ev.id);
                    println!(
                        "connected {}: name={:?} uuid={} mapping={:?}",
                        ev.id,
                        pad.name(),
                        uuid::Uuid::from_bytes(pad.uuid()).simple(),
                        pad.mapping_source(),
                    );
                }
                other => println!("event   {other:?}"),
            }
        }
    }
}
