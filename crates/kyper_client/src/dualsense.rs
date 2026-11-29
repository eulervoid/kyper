//! DualSense (PS5) controllers over Bluetooth on macOS.
//!
//! macOS switches a DualSense connected over Bluetooth to its extended input report
//! (`0x31`) as soon as it connects. That report is vendor-defined, so gilrs sees the pad
//! connect but never reads a button or stick. This reads those reports directly with
//! hidapi and feeds them into Bevy as an ordinary gamepad, the way `bevy_gilrs` does.
//! Over USB the pad sends its standard report, which gilrs reads, so it is left alone.
//!
//! gilrs still lists the Bluetooth pad as a second gamepad, which never sends anything.
//! On other platforms the plugin does nothing.

#[cfg(not(target_os = "macos"))]
pub fn plugin(_app: &mut bevy::prelude::App) {}

#[cfg(target_os = "macos")]
pub use macos::plugin;

#[cfg(target_os = "macos")]
mod macos {
    use std::collections::{HashMap, HashSet};
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::Duration;

    use bevy::input::InputSystems;
    use bevy::input::gamepad::{
        GamepadConnection, GamepadConnectionEvent, RawGamepadAxisChangedEvent,
        RawGamepadButtonChangedEvent, RawGamepadEvent,
    };
    use bevy::prelude::*;
    use hidapi::HidApi;

    const SONY_VENDOR_ID: u16 = 0x054c;
    /// DualSense and DualSense Edge.
    const PRODUCT_IDS: [u16; 2] = [0x0ce6, 0x0df2];
    /// The extended input report, which macOS switches the pad to over Bluetooth.
    const BLUETOOTH_REPORT_ID: u8 = 0x31;
    /// How often to look for newly paired controllers.
    const SCAN_INTERVAL: Duration = Duration::from_secs(2);

    pub fn plugin(app: &mut App) {
        let (sender, receiver) = mpsc::channel();
        std::thread::Builder::new()
            .name("dualsense".into())
            .spawn(move || scan(sender))
            .expect("spawn the DualSense thread");
        app.insert_resource(DualSenseReports {
            receiver: Mutex::new(receiver),
            pads: HashMap::new(),
        })
        .add_systems(PreUpdate, forward_reports.before(InputSystems));
    }

    /// What a controller's reader thread tells the game, keyed by its HID path.
    enum Report {
        State { path: String, state: PadState },
        Disconnected { path: String },
    }

    #[derive(Resource)]
    struct DualSenseReports {
        receiver: Mutex<mpsc::Receiver<Report>>,
        /// Each connected pad's gamepad entity and the state last forwarded.
        pads: HashMap<String, (Entity, PadState)>,
    }

    /// Finds DualSense controllers and starts a reader thread for each.
    fn scan(sender: mpsc::Sender<Report>) {
        let Ok(mut api) = HidApi::new() else {
            warn!("hidapi unavailable: DualSense controllers over Bluetooth won't work");
            return;
        };
        // Share the device with gilrs, which has it open too.
        api.set_open_exclusive(false);
        let open: Arc<Mutex<HashSet<String>>> = Arc::default();
        loop {
            if api.refresh_devices().is_ok() {
                for info in api.device_list() {
                    if info.vendor_id() != SONY_VENDOR_ID
                        || !PRODUCT_IDS.contains(&info.product_id())
                    {
                        continue;
                    }
                    let path = info.path().to_string_lossy().into_owned();
                    if !open.lock().unwrap().insert(path.clone()) {
                        continue;
                    }
                    match info.open_device(&api) {
                        Ok(device) => {
                            let (sender, open) = (sender.clone(), open.clone());
                            std::thread::spawn(move || {
                                read(&device, &path, &sender);
                                open.lock().unwrap().remove(&path);
                            });
                        }
                        Err(error) => {
                            warn!("can't open DualSense {path}: {error}");
                            open.lock().unwrap().remove(&path);
                        }
                    }
                }
            }
            std::thread::sleep(SCAN_INTERVAL);
        }
    }

    /// Reads one controller's reports until it goes away.
    fn read(device: &hidapi::HidDevice, path: &str, sender: &mpsc::Sender<Report>) {
        let mut buffer = [0u8; 128];
        let mut seen = false;
        loop {
            match device.read_timeout(&mut buffer, 1000) {
                Ok(0) => {}
                Ok(length) => {
                    // Anything else (the standard report over USB) is gilrs's.
                    let Some(state) = PadState::parse(&buffer[..length]) else {
                        continue;
                    };
                    seen = true;
                    if sender
                        .send(Report::State {
                            path: path.to_owned(),
                            state,
                        })
                        .is_err()
                    {
                        return;
                    }
                }
                Err(_) => {
                    if seen {
                        let _ = sender.send(Report::Disconnected {
                            path: path.to_owned(),
                        });
                    }
                    return;
                }
            }
        }
    }

    /// The inputs of one Bluetooth report.
    #[derive(Clone, Copy, PartialEq, Default)]
    struct PadState {
        /// Left X, left Y, right X, right Y: −1..=1, Y up.
        sticks: [f32; 4],
        /// L2 and R2, 0..=1.
        triggers: [f32; 2],
        /// Whether each of [`DIGITAL_BUTTONS`] is held.
        buttons: [bool; DIGITAL_BUTTONS.len()],
    }

    /// The digital buttons, in the order of [`PadState::buttons`].
    const DIGITAL_BUTTONS: [GamepadButton; 15] = [
        GamepadButton::West,
        GamepadButton::South,
        GamepadButton::East,
        GamepadButton::North,
        GamepadButton::LeftTrigger,
        GamepadButton::RightTrigger,
        GamepadButton::Select,
        GamepadButton::Start,
        GamepadButton::LeftThumb,
        GamepadButton::RightThumb,
        GamepadButton::Mode,
        GamepadButton::DPadUp,
        GamepadButton::DPadDown,
        GamepadButton::DPadLeft,
        GamepadButton::DPadRight,
    ];

    impl PadState {
        /// Reads an extended Bluetooth report: report id, a sequence byte, then the same layout
        /// as the USB report from its sticks on.
        fn parse(report: &[u8]) -> Option<Self> {
            if report.len() < 12 || report[0] != BLUETOOTH_REPORT_ID {
                return None;
            }
            let stick = |byte: u8| (byte as f32 - 127.5) / 127.5;
            let sticks = [
                stick(report[2]),
                -stick(report[3]),
                stick(report[4]),
                -stick(report[5]),
            ];
            let triggers = [report[6] as f32 / 255.0, report[7] as f32 / 255.0];
            let (faces, shoulders, system) = (report[9], report[10], report[11]);
            // The D-pad is a hat: 0 is up, clockwise in eighths, 8 is released.
            let hat = faces & 0x0f;
            let bit = |byte: u8, index: u8| byte & (1 << index) != 0;
            let buttons = [
                bit(faces, 4),     // square
                bit(faces, 5),     // cross
                bit(faces, 6),     // circle
                bit(faces, 7),     // triangle
                bit(shoulders, 0), // L1
                bit(shoulders, 1), // R1
                bit(shoulders, 4), // create
                bit(shoulders, 5), // options
                bit(shoulders, 6), // L3
                bit(shoulders, 7), // R3
                bit(system, 0),    // PS
                matches!(hat, 7 | 0 | 1),
                matches!(hat, 3..=5),
                matches!(hat, 5..=7),
                matches!(hat, 1..=3),
            ];
            Some(Self {
                sticks,
                triggers,
                buttons,
            })
        }
    }

    /// Turns the reports into Bevy's raw gamepad events, as `bevy_gilrs` does: a connection
    /// for a new pad, then only what changed.
    fn forward_reports(
        mut commands: Commands,
        mut reports: ResMut<DualSenseReports>,
        mut events: MessageWriter<RawGamepadEvent>,
        mut connections: MessageWriter<GamepadConnectionEvent>,
        mut button_events: MessageWriter<RawGamepadButtonChangedEvent>,
        mut axis_events: MessageWriter<RawGamepadAxisChangedEvent>,
    ) {
        let DualSenseReports { receiver, pads } = &mut *reports;
        let receiver = receiver.get_mut().unwrap();
        while let Ok(report) = receiver.try_recv() {
            match report {
                Report::State { path, state } => {
                    let (gamepad, previous) = match pads.get(&path) {
                        Some(&(gamepad, previous)) => (gamepad, previous),
                        None => {
                            let gamepad = commands.spawn_empty().id();
                            let event = GamepadConnectionEvent::new(
                                gamepad,
                                GamepadConnection::Connected {
                                    name: "DualSense Wireless Controller".into(),
                                    vendor_id: Some(SONY_VENDOR_ID),
                                    product_id: None,
                                },
                            );
                            info!("DualSense connected over Bluetooth");
                            events.write(event.clone().into());
                            connections.write(event);
                            (
                                gamepad,
                                PadState {
                                    sticks: [f32::NAN; 4],
                                    triggers: [f32::NAN; 2],
                                    ..default()
                                },
                            )
                        }
                    };
                    let mut button = |button: GamepadButton, value: f32| {
                        let event = RawGamepadButtonChangedEvent::new(gamepad, button, value);
                        events.write(event.clone().into());
                        button_events.write(event);
                    };
                    for (index, held) in state.buttons.into_iter().enumerate() {
                        if held != previous.buttons[index] {
                            button(DIGITAL_BUTTONS[index], if held { 1.0 } else { 0.0 });
                        }
                    }
                    for (index, trigger) in
                        [GamepadButton::LeftTrigger2, GamepadButton::RightTrigger2]
                            .into_iter()
                            .enumerate()
                    {
                        if state.triggers[index] != previous.triggers[index] {
                            button(trigger, state.triggers[index]);
                        }
                    }
                    let axes = [
                        GamepadAxis::LeftStickX,
                        GamepadAxis::LeftStickY,
                        GamepadAxis::RightStickX,
                        GamepadAxis::RightStickY,
                    ];
                    for (index, axis) in axes.into_iter().enumerate() {
                        if state.sticks[index] != previous.sticks[index] {
                            let event =
                                RawGamepadAxisChangedEvent::new(gamepad, axis, state.sticks[index]);
                            events.write(event.clone().into());
                            axis_events.write(event);
                        }
                    }
                    pads.insert(path, (gamepad, state));
                }
                Report::Disconnected { path } => {
                    if let Some((gamepad, _)) = pads.remove(&path) {
                        info!("DualSense disconnected");
                        let event =
                            GamepadConnectionEvent::new(gamepad, GamepadConnection::Disconnected);
                        events.write(event.clone().into());
                        connections.write(event);
                    }
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn reads_a_bluetooth_report() {
            // Recorded at rest: sticks centred, triggers out, D-pad released.
            let mut report = [
                0x31, 0x11, 0x7f, 0x81, 0x84, 0x80, 0x00, 0x00, 0x01, 0x08, 0x00, 0x00,
            ];
            let rest = PadState::parse(&report).unwrap();
            assert!(rest.sticks.iter().all(|value| value.abs() < 0.05));
            assert!(rest.buttons.iter().all(|held| !held));
            // Cross, options, D-pad up-right; left stick hard left and up.
            report[9] = 0x20 | 1;
            report[10] = 0x20;
            report[2] = 0x00;
            report[3] = 0x00;
            let pressed = PadState::parse(&report).unwrap();
            let held: Vec<_> = DIGITAL_BUTTONS
                .iter()
                .zip(pressed.buttons)
                .filter(|(_, held)| *held)
                .map(|(button, _)| *button)
                .collect();
            assert_eq!(
                held,
                [
                    GamepadButton::South,
                    GamepadButton::Start,
                    GamepadButton::DPadUp,
                    GamepadButton::DPadRight
                ]
            );
            assert!(pressed.sticks[0] < -0.99 && pressed.sticks[1] > 0.99);
        }

        #[test]
        fn ignores_the_usb_report() {
            assert!(
                PadState::parse(&[0x01, 0x80, 0x80, 0x80, 0x80, 0, 0, 0, 0x08, 0, 0, 0]).is_none()
            );
        }
    }
}
