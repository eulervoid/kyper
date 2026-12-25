//! Maps devices (gamepad, keyboard & mouse) to the simulation's `ShipInput`.
//!
//! One `PlayerController` entity per local player. It owns the input context and points
//! at the ship it drives and the camera of its view (needed for mouse aiming).
//! Each controller listens only to its player's [`InputDevice`]: a gamepad player
//! ignores the keyboard and mouse, a keyboard & mouse player ignores the gamepads.
//!
//! What each action is bound to comes from the player's [`ShipBindings`], which the controls screen
//! lists and changes (`controls_screen`).

use std::collections::BTreeSet;

use avian2d::prelude::{SpatialQuery, SpatialQueryFilter};
use bevy::{
    ecs::system::SystemParam,
    input::{InputSystems, keyboard::KeyboardFocusLost},
    prelude::*,
    window::PrimaryWindow,
};
use bevy_enhanced_input::prelude::*;
// The ship's clamp and hold, not the input modifier and condition.
use kyper_sim::clamp::Clamp;
use kyper_sim::hold::Hold;
use kyper_sim::inventory::can_take;
use kyper_sim::light::blocked_by_cross_section;
use kyper_sim::prelude::*;
use kyper_sim::salvage::HatchContents;
use lightyear::prelude::PredictionSystems;
use lightyear::prelude::input::native::ActionState;
use serde::{Deserialize, Serialize};

use crate::bindings::{
    BoundInput, DeviceBindings, Reeling, SavedControls, ShipAction, ShipBindings,
};
use crate::button_labels::PadButton;
use crate::camera::ViewArea;
use crate::device_takeover::{DeviceReplaced, DeviceTakeover};
use crate::inventory_overlay::{
    Beamed, BeamedStores, CursorOver, InventoryOverlay, Listing, OverlayCommand, OverlayControls,
    OverlayNodes,
};
use crate::item_menu::{ItemMenu, LaunchedCollectors, MENU_HOLD_SECS, MenuControls, ReadyItem};
use crate::roster::{InputDevice, LocalPlayers, Roster};

#[derive(Component, Default, Clone)]
pub struct PlayerController;

#[derive(Component, Clone, Copy)]
pub struct ControlledShip(pub Entity);

#[derive(Component, Clone, Copy)]
pub struct ControllerCamera(pub Entity);

#[derive(InputAction)]
#[action_output(Vec2)]
struct Thrust;

#[derive(InputAction)]
#[action_output(Vec2)]
struct AimStick;

/// Strafing with [`SteeringScheme::Relative`] (keyboard only for now).
#[derive(InputAction)]
#[action_output(f32)]
struct StrafeLeft;

#[derive(InputAction)]
#[action_output(f32)]
struct StrafeRight;

/// Hold to keep the hull's heading with [`SteeringScheme::Relative`] and
/// [`SteeringScheme::Point`]: the thrust stick then only translates.
#[derive(InputAction)]
#[action_output(f32)]
struct HoldHeading;

#[derive(InputAction)]
#[action_output(f32)]
struct Fire;

#[derive(InputAction)]
#[action_output(f32)]
struct Beam;

#[derive(InputAction)]
#[action_output(f32)]
struct ReelIn;

#[derive(InputAction)]
#[action_output(f32)]
struct ReelOut;

#[derive(InputAction)]
#[action_output(f32)]
struct Brake;

/// Starts what there is to do with what the beam holds ([`Interaction`]).
#[derive(InputAction)]
#[action_output(f32)]
struct Interact;

/// Ends what the ship is doing ([`BackPress`]).
#[derive(InputAction)]
#[action_output(f32)]
struct Back;

/// Hold to call the evac transport.
#[derive(InputAction)]
#[action_output(f32)]
struct Beacon;

/// The item button: a tap uses the ready item, a hold opens the item menu
/// ([`crate::item_menu`]).
#[derive(InputAction)]
#[action_output(f32)]
struct ItemButton;

/// Toggles the ship lights (fires once per press).
#[derive(InputAction)]
#[action_output(f32)]
struct ToggleLights;

/// Equips the next spare weapon in the hold (the sim acts on the press).
#[derive(InputAction)]
#[action_output(f32)]
struct SwapWeapon;

/// Opens and closes the inventory overlay ([`crate::inventory_overlay`]).
#[derive(InputAction)]
#[action_output(f32)]
struct ToggleInventory;

/// Moves the overlay's focus: up and down a column, left to HOLD, right to NEARBY.
#[derive(InputAction)]
#[action_output(Vec2)]
struct InventoryMove;

/// The overlay's confirm button: takes, uses, equips, swaps; held, moves substances to or from a
/// canister.
#[derive(InputAction)]
#[action_output(f32)]
struct InventoryConfirm;

/// The overlay's throw button: throws the focused hold row out of the back.
#[derive(InputAction)]
#[action_output(f32)]
struct InventoryThrow;

/// The overlay's back button: back out of making room, or close.
#[derive(InputAction)]
#[action_output(f32)]
struct InventoryBack;

/// How long (s) an inventory action or an item's use stays pressed in the ship's input: a
/// tap fires for a single frame, which may fall between two sim ticks.
const SHORT_PRESS_SECS: f32 = 0.05;

/// Whether a controller's input reaches its ship. The in-match menu blocks it while open.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShipInputGate {
    Passing,
    /// The ship gets neutral input (lights stay as they are).
    Blocked,
    /// The ship flies, but its buttons stay off until every one is released, so the press
    /// that closed the menu (or started the match, or took over from another device) doesn't
    /// fire or drill.
    AwaitingRelease,
}

/// The inventory action a controller's ship presses (taking, equipping), held in its input
/// until `until_secs` (elapsed), and the one it presses next, if any (a swap throws out,
/// then takes).
#[derive(Component, Default, Clone, Copy)]
enum InventoryPress {
    #[default]
    Idle,
    Pressing {
        action: InventoryAction,
        until_secs: f32,
        then: Option<InventoryAction>,
    },
}

impl InventoryPress {
    /// The action held in the ship's input at `now_secs`, going on to the next one when
    /// the first is done.
    fn current(&mut self, now_secs: f32) -> Option<InventoryAction> {
        match *self {
            InventoryPress::Pressing {
                action, until_secs, ..
            } if now_secs < until_secs => Some(action),
            InventoryPress::Pressing {
                then: Some(next), ..
            } => {
                *self = InventoryPress::Pressing {
                    action: next,
                    until_secs: now_secs + SHORT_PRESS_SECS,
                    then: None,
                };
                Some(next)
            }
            InventoryPress::Pressing { then: None, .. } | InventoryPress::Idle => None,
        }
    }
}

/// What a press of the interact button starts, going by what the ship's beam holds. The button
/// and its prompts all ask [`InventoryWorld::interaction`], so they can't disagree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interaction {
    /// Take this pickup.
    Take(Entity),
    /// Clamp onto the rock, or dock with the transport.
    Attach,
    /// Pack up the machine, for as long as the button is held.
    PackUp,
    /// All there is to do with it is to reel it in.
    ReelIn,
    /// The beam holds nothing.
    Nothing,
}

/// What a press of the interact button does until it is let go, settled as it goes down.
#[derive(Component, Debug, Default, Clone, Copy, PartialEq)]
enum InteractPress {
    #[default]
    Up,
    /// The beam holds something to attach to: let go within [`TAP_SECS`], the press attaches,
    /// held longer, it reels in.
    TapOrHold {
        since_secs: f32,
    },
    /// Let go as a tap: attaches until `until_secs`, long enough for a sim tick to see it.
    Tapped {
        until_secs: f32,
    },
    Attaching,
    ReelingIn,
    /// It took something, or was for a menu: nothing more until it is let go.
    Spent,
}

/// How long (s) a tap on a rock or transport may last. The same as the item button's.
const TAP_SECS: f32 = MENU_HOLD_SECS;

impl InteractPress {
    /// Follows the button at `now_secs`; returns the pickup to take, if the press takes one.
    fn step(
        &mut self,
        is_pressed: bool,
        now_secs: f32,
        reeling: Reeling,
        interaction: impl FnOnce() -> Interaction,
    ) -> Option<Entity> {
        *self = match (*self, is_pressed) {
            (InteractPress::Tapped { until_secs }, false) if now_secs < until_secs => *self,
            (InteractPress::TapOrHold { .. }, false) => InteractPress::Tapped {
                until_secs: now_secs + SHORT_PRESS_SECS,
            },
            (_, false) => InteractPress::Up,
            (InteractPress::Up | InteractPress::Tapped { .. }, true) => {
                match (interaction(), reeling) {
                    (Interaction::Take(pickup), _) => {
                        *self = InteractPress::Spent;
                        return Some(pickup);
                    }
                    (Interaction::Attach, Reeling::WithInteractAndBack) => {
                        InteractPress::TapOrHold {
                            since_secs: now_secs,
                        }
                    }
                    (Interaction::ReelIn, Reeling::WithInteractAndBack) => InteractPress::ReelingIn,
                    // With nothing to attach to, the HUD says so (`mining`).
                    (Interaction::Attach | Interaction::ReelIn, Reeling::OnItsOwnButtons)
                    | (Interaction::PackUp | Interaction::Nothing, _) => InteractPress::Attaching,
                }
            }
            (InteractPress::TapOrHold { since_secs }, true)
                if now_secs - since_secs >= TAP_SECS =>
            {
                InteractPress::ReelingIn
            }
            (
                InteractPress::TapOrHold { .. }
                | InteractPress::Attaching
                | InteractPress::ReelingIn
                | InteractPress::Spent,
                true,
            ) => *self,
        };
        None
    }

    fn attaches(self) -> bool {
        match self {
            InteractPress::Tapped { .. } | InteractPress::Attaching => true,
            InteractPress::Up
            | InteractPress::TapOrHold { .. }
            | InteractPress::ReelingIn
            | InteractPress::Spent => false,
        }
    }
}

/// What a press of the back button does until it is let go, settled as it goes down.
#[derive(Component, Debug, Default, Clone, Copy, PartialEq, Eq)]
enum BackPress {
    #[default]
    Up,
    /// The ship lets go of its rock or transport, or gives up on its way there.
    LettingGo,
    ReelingOut,
    /// It closed a menu: nothing more until it is let go.
    Spent,
    /// There was nothing to end, so the button may hold the heading.
    Unused,
}

impl BackPress {
    /// Follows the button. `is_attached` says whether the ship has something to let go of.
    fn step(&mut self, is_pressed: bool, is_attached: bool, reeling: Reeling) {
        *self = match (*self, is_pressed) {
            (_, false) => BackPress::Up,
            (BackPress::Up, true) if is_attached => BackPress::LettingGo,
            (BackPress::Up, true) => match reeling {
                Reeling::WithInteractAndBack => BackPress::ReelingOut,
                Reeling::OnItsOwnButtons => BackPress::Unused,
            },
            (
                BackPress::LettingGo | BackPress::ReelingOut | BackPress::Spent | BackPress::Unused,
                true,
            ) => *self,
        };
    }
}

/// Whether a ship is attached to a rock or a transport, or on its way there, and can let go.
pub fn can_let_go(clamp: &Clamp, beam: &TractorBeam) -> bool {
    match clamp {
        Clamp::Approaching { .. } | Clamp::Gripping { .. } | Clamp::Clamped { .. } => true,
        Clamp::Open | Clamp::Releasing { .. } => beam.docks_with().is_some(),
    }
}

/// The item a controller's ship is using, held in its input until `until_secs` (elapsed),
/// like [`InventoryPress`].
#[derive(Component, Default, Clone, Copy)]
enum ItemPress {
    #[default]
    Idle,
    Pressing {
        kind: ItemKind,
        until_secs: f32,
    },
}

/// Buttons that the item menu or the inventory overlay took while open (confirm, the left
/// click, the d-pad and the other face buttons): they stay off for the ship until
/// released, so closing either doesn't drill, fire or call the evac.
#[derive(Component, Default, Clone)]
struct SpentOnMenu(BTreeSet<ShipAction>);

/// A mouse button, and where the press that holds it down began: one on the inventory
/// overlay's panel is the panel's until released, wherever the cursor goes, and one beside it
/// the ship's. So the right click that catches a derelict throws nothing out when the panel
/// opens under the cursor.
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
enum ButtonPress {
    #[default]
    Up,
    OnShip,
    OnOverlay,
}

impl ButtonPress {
    fn step(&mut self, down: bool, on_overlay: bool) {
        *self = match (*self, down) {
            (_, false) => ButtonPress::Up,
            (ButtonPress::Up, true) if on_overlay => ButtonPress::OnOverlay,
            (ButtonPress::Up, true) => ButtonPress::OnShip,
            (held @ (ButtonPress::OnShip | ButtonPress::OnOverlay), true) => held,
        };
    }
}

/// The mouse buttons that click on the overlay, whatever the ship has them for: left
/// confirms, right throws out.
#[derive(Component, Default, Clone, Copy)]
struct MousePresses {
    left: ButtonPress,
    right: ButtonPress,
}

impl MousePresses {
    fn step(&mut self, mouse: &ButtonInput<MouseButton>, on_overlay: bool) {
        // A click shorter than a frame counts, as it does for the actions.
        let down = |button| mouse.pressed(button) || mouse.just_pressed(button);
        self.left.step(down(MouseButton::Left), on_overlay);
        self.right.step(down(MouseButton::Right), on_overlay);
    }

    /// Whether the input is held by a click on the overlay, so it is not the ship's.
    fn on_overlay(&self, input: Option<BoundInput>) -> bool {
        let press = match input {
            Some(BoundInput::Mouse(MouseButton::Left)) => self.left,
            Some(BoundInput::Mouse(MouseButton::Right)) => self.right,
            Some(BoundInput::Mouse(_) | BoundInput::Key(_) | BoundInput::Pad(_)) | None => {
                ButtonPress::Up
            }
        };
        press == ButtonPress::OnOverlay
    }
}

/// A controller's beam button and what its ship's beam held last frame, to tell when it
/// catches something.
#[derive(Component, Default, Clone, Copy)]
struct LastBeam {
    button_down: bool,
    target: Option<Entity>,
}

/// Whether the inventory overlay holds the ship's tractor beam on. Open with the beam on
/// something, the overlay locks it: the beam button can be let go, so the mouse is free for
/// the overlay. The next press and release of the button lets go and closes the overlay;
/// closing it another way lets go too. If the beam snaps the lock ends.
#[derive(Component, Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum BeamLock {
    #[default]
    Free,
    Locked(LockedBeamButton),
}

/// What the beam button did since the beam was locked.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LockedBeamButton {
    /// Held since before: releasing it does nothing.
    StillHeld,
    Released,
    /// Pressed again: releasing it lets go.
    PressedAgain,
}

impl BeamLock {
    pub fn is_locked(self) -> bool {
        match self {
            BeamLock::Free => false,
            BeamLock::Locked(_) => true,
        }
    }

    fn locked(button_down: bool) -> Self {
        BeamLock::Locked(if button_down {
            LockedBeamButton::StillHeld
        } else {
            LockedBeamButton::Released
        })
    }

    /// Follows the beam button; returns whether the player lets go of what the locked beam
    /// holds.
    fn step(&mut self, button_down: bool) -> bool {
        let BeamLock::Locked(button) = self else {
            return false;
        };
        match (*button, button_down) {
            (LockedBeamButton::StillHeld, false) => *button = LockedBeamButton::Released,
            (LockedBeamButton::Released, true) => *button = LockedBeamButton::PressedAgain,
            (LockedBeamButton::PressedAgain, false) => {
                *self = BeamLock::Free;
                return true;
            }
            (LockedBeamButton::StillHeld | LockedBeamButton::PressedAgain, true)
            | (LockedBeamButton::Released, false) => {}
        }
        false
    }
}

/// State of a controller's light switch. Starts on, so new players can see.
#[derive(Component, Clone, Copy)]
pub struct LightSwitch {
    pub on: bool,
}

impl Default for LightSwitch {
    fn default() -> Self {
        Self { on: true }
    }
}

/// How a local player steers (`docs/PLAN.md` §11.6): what the thrust stick (or WASD)
/// means.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum SteeringScheme {
    /// Twin-stick: push where to go; the hull turns that way.
    Absolute,
    /// Rotate-and-thrust: up and down thrust forwards and backwards, left and right turn.
    /// Holding [`HoldHeading`] keeps the heading, and left and right strafe.
    Relative,
    /// Point-and-burn: push where to go; the hull turns that way and its engines push
    /// along it. Holding [`HoldHeading`] keeps the heading.
    Point,
}

/// The steering scheme of the local players on each kind of device. Set at the base station
/// or in the in-match menu, which `preferences` keeps between runs, or both at once for one run
/// with `KYPER_STEERING=absolute|relative|point`.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SteeringByDevice {
    pub keyboard_mouse: SteeringScheme,
    pub gamepad: SteeringScheme,
}

impl Default for SteeringByDevice {
    fn default() -> Self {
        Self {
            keyboard_mouse: SteeringScheme::Relative,
            gamepad: SteeringScheme::Absolute,
        }
    }
}

impl SteeringByDevice {
    pub fn scheme(&self, device: InputDevice) -> SteeringScheme {
        match device {
            InputDevice::KeyboardMouse => self.keyboard_mouse,
            InputDevice::Gamepad(_) => self.gamepad,
        }
    }
}

impl SteeringScheme {
    /// `KYPER_STEERING=absolute|relative|point`.
    pub fn from_env() -> Option<Self> {
        match std::env::var("KYPER_STEERING").ok()?.as_str() {
            "absolute" => Some(SteeringScheme::Absolute),
            "relative" => Some(SteeringScheme::Relative),
            "point" => Some(SteeringScheme::Point),
            other => {
                warn!("KYPER_STEERING: no scheme named {other:?} (absolute, relative, point)");
                None
            }
        }
    }

    /// The ship's steering for a thrust stick at `stick`, strafe buttons at `strafe` (`-1`
    /// left, `+1` right) and the heading held or not.
    fn steering(self, stick: Vec2, strafe: f32, heading: PointHeading) -> Steering {
        let axes = independent_axes(stick);
        match self {
            SteeringScheme::Point => Steering::Point {
                thrust: stick,
                heading,
            },
            SteeringScheme::Absolute => Steering::Absolute { thrust: stick },
            SteeringScheme::Relative => match heading {
                PointHeading::FollowThrust => Steering::Relative {
                    thrust: Vec2::new(strafe, axes.y),
                    // Right turns clockwise.
                    turn: -axes.x,
                },
                // The stick is one direction to push in, so it stays as it is. The strafe
                // buttons are on the keyboard, where each axis is all or nothing: there
                // left and right count once, whichever keys say so.
                PointHeading::Hold => Steering::Relative {
                    thrust: if strafe == 0.0 {
                        stick
                    } else {
                        Vec2::new((axes.x + strafe).clamp(-1.0, 1.0), axes.y)
                    },
                    turn: 0.0,
                },
            },
        }
    }
}

/// Dead zone of each stick axis on its own, while [`SteeringScheme::Relative`] turns:
/// pushing up doesn't also turn a little.
const AXIS_DEAD_ZONE: f32 = 0.2;

/// A stick's two axes as separate inputs: stretched from the disc to the square (so
/// up-and-right on the keys, or a full diagonal on the stick, is full on both), each with
/// its own dead zone.
fn independent_axes(stick: Vec2) -> Vec2 {
    let longer = stick.x.abs().max(stick.y.abs());
    if longer <= 0.0 {
        return Vec2::ZERO;
    }
    let square = (stick * stick.length() / longer).clamp(Vec2::NEG_ONE, Vec2::ONE);
    let dead_zone = |value: f32| {
        value.signum() * ((value.abs() - AXIS_DEAD_ZONE) / (1.0 - AXIS_DEAD_ZONE)).max(0.0)
    };
    Vec2::new(dead_zone(square.x), dead_zone(square.y))
}

/// Debug (`KYPER_HOLD`): the controller ignores its device, mouse cursor included, and
/// its ship gets these buttons held and nothing else. They go through the actions (as BEI
/// mocks), so the ship sees them as a player's.
#[derive(Component, Debug, Clone, Default)]
pub struct HeldInput {
    pub presses: Vec<HeldPress>,
    /// Where the turret aims (world direction), instead of keeping the ship's heading.
    pub aim: Option<Vec2>,
    /// When (s, `Time::elapsed_secs`) the presses' times count from.
    pub since_secs: f32,
}

/// A button [`HeldInput`] holds, from `from_secs` after it starts until `until_secs` (or
/// for good).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeldPress {
    pub button: HeldButton,
    pub from_secs: f32,
    pub until_secs: Option<f32>,
}

impl HeldPress {
    fn is_held(&self, secs: f32) -> bool {
        secs >= self.from_secs && self.until_secs.is_none_or(|until| secs < until)
    }
}

/// `<button>`, held for good; `<button>@<from>`, held from `<from>` seconds on; or
/// `<button>@<from>-<until>`, held between them (a press).
impl std::str::FromStr for HeldPress {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let secs = |text: &str| {
            text.parse::<f32>()
                .map_err(|_| format!("{text:?} is no number of seconds"))
        };
        let (name, window) = text.split_once('@').unwrap_or((text, ""));
        let (from_secs, until_secs) = match window.split_once('-') {
            _ if window.is_empty() => (0.0, None),
            Some((from, until)) => (secs(from)?, Some(secs(until)?)),
            None => (secs(window)?, None),
        };
        Ok(Self {
            button: name.parse()?,
            from_secs,
            until_secs,
        })
    }
}

/// A button action that can be held for [`HeldInput`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeldButton {
    Fire,
    Beam,
    ReelIn,
    ReelOut,
    Brake,
    Interact,
    Back,
    Beacon,
    ItemButton,
    SwapWeapon,
    Inventory,
    InventoryConfirm,
    InventoryThrow,
}

impl std::str::FromStr for HeldButton {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Ok(match name {
            "fire" => Self::Fire,
            "beam" => Self::Beam,
            "reel_in" => Self::ReelIn,
            "reel_out" => Self::ReelOut,
            "brake" => Self::Brake,
            "interact" => Self::Interact,
            "back" => Self::Back,
            "beacon" => Self::Beacon,
            "item" => Self::ItemButton,
            "swap_weapon" => Self::SwapWeapon,
            "inventory" => Self::Inventory,
            "inventory_confirm" => Self::InventoryConfirm,
            "inventory_throw" => Self::InventoryThrow,
            _ => return Err(format!("no button named {name:?}")),
        })
    }
}

/// Analog value at which a button action counts as pressed. Triggers are analog and can
/// come to rest slightly above zero after release, so "anything above zero" (BEI's
/// default) can make a trigger look stuck.
///
/// Button actions output `f32`, not `bool`, for this to work: BEI converts the binding
/// value to the action's output before the action's conditions see it, so a `bool`
/// action turns a trigger at 0.04 into `true` and `Down` fires.
const BUTTON_ACTUATION: f32 = 0.5;

/// Stick deflection above which the right stick takes over aiming.
const STICK_AIM_THRESHOLD: f32 = 0.3;

/// A player pressed the interact button for `ship` to attach it to something (a fresh press that
/// reaches the ship, not one that took something, reels or was for a menu).
#[derive(Message, Debug, Clone, Copy)]
pub struct AttachPressed {
    pub ship: Entity,
}

/// A player pressed the back button for `ship` to let go of what it is attached to.
#[derive(Message, Debug, Clone, Copy)]
pub struct LetGoPressed {
    pub ship: Entity,
}

/// A player used an item for `ship`, with a tap or from the item menu.
#[derive(Message, Debug, Clone, Copy)]
pub struct ItemUsed {
    pub ship: Entity,
    pub kind: ItemKind,
}

pub fn plugin(app: &mut App) {
    app.add_plugins(EnhancedInputPlugin)
        .add_message::<AttachPressed>()
        .add_message::<LetGoPressed>()
        .add_message::<ItemUsed>()
        .add_input_context::<PlayerController>()
        .init_resource::<SavedControls>()
        .init_resource::<SteeringByDevice>()
        .add_systems(
            PreUpdate,
            (
                follow_device
                    .run_if(resource_exists::<Roster>)
                    .after(DeviceTakeover)
                    .before(EnhancedInputSystems::Prepare)
                    .before(keep_own_device_bindings),
                keep_own_device_bindings.before(EnhancedInputSystems::Update),
                hold_buttons.before(EnhancedInputSystems::Update),
                release_mouse_buttons_on_focus_lost
                    .after(InputSystems)
                    .before(EnhancedInputSystems::Update),
                // After a rollback, which restores the own ship's `ActionState` to past ticks.
                write_ship_input
                    .in_set(WriteShipInput)
                    .after(EnhancedInputSystems::Apply)
                    .after(PredictionSystems::Rollback),
            ),
        );
}

/// Writes what the local players' devices say into their ships' `ShipInput`.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct WriteShipInput;

/// Releases held mouse buttons when the app loses keyboard focus. Bevy does this for keys
/// but not mouse buttons, so a button released outside the window stays held (and keeps
/// fire or the beam going) until the next click.
fn release_mouse_buttons_on_focus_lost(
    mut focus_lost: MessageReader<KeyboardFocusLost>,
    mut mouse_buttons: ResMut<ButtonInput<MouseButton>>,
) {
    if focus_lost.read().count() > 0 {
        mouse_buttons.release_all();
    }
}

/// BEI component that limits a context to the device's gamepad (or none).
pub fn gamepad_filter(device: InputDevice) -> GamepadDevice {
    match device {
        InputDevice::KeyboardMouse => GamepadDevice::None,
        InputDevice::Gamepad(gamepad) => GamepadDevice::Single(gamepad),
    }
}

/// Removes keyboard and mouse bindings from contexts that belong to a gamepad player.
/// (BEI filters gamepads per context with `GamepadDevice`, but not the keyboard.)
pub(crate) fn keep_own_device_bindings(
    mut commands: Commands,
    bindings: Query<(Entity, &Binding, &BindingOf), Added<Binding>>,
    ship_actions: Query<&ActionOf<PlayerController>>,
    menu_actions: Query<&ActionOf<crate::ui::MenuController>>,
    devices: Query<&InputDevice>,
) {
    for (entity, binding, action) in &bindings {
        let context = ship_actions
            .get(action.0)
            .map(|of| **of)
            .or_else(|_| menu_actions.get(action.0).map(|of| **of));
        let Some(device) = context.ok().and_then(|context| devices.get(context).ok()) else {
            continue;
        };
        let keyboard_or_mouse = match binding {
            Binding::Keyboard { .. }
            | Binding::MouseButton { .. }
            | Binding::MouseMotion { .. }
            | Binding::MouseWheel { .. }
            | Binding::AnyKey => true,
            Binding::GamepadButton(_)
            | Binding::GamepadAxis(_)
            | Binding::Custom(_)
            | Binding::None => false,
        };
        if keyboard_or_mouse && *device != InputDevice::KeyboardMouse {
            commands.entity(entity).despawn();
        }
    }
}

/// Up, left, down and right as one direction.
fn direction_bindings([up, left, down, right]: [Binding; 4]) -> impl SceneList {
    bsn_list! {
        Binding({up})
        ~SwizzleAxis::YXZ
        --
        Binding({left})
        ~Negate::all()
        --
        Binding({down})
        ~Negate::all()
        ~SwizzleAxis::YXZ
        --
        Binding({right})
    }
}

/// The ship's actions, bound as `bindings` says. What is fixed is bound for every device:
/// [`keep_own_device_bindings`] picks.
///
/// Every button action has the same threshold ([`BUTTON_ACTUATION`]), as any may be on a trigger.
fn ship_actions(bindings: ShipBindings) -> impl Scene {
    let bound = move |action| bindings.binding(action);
    let thrust = [
        ShipAction::ThrustUp,
        ShipAction::ThrustLeft,
        ShipAction::ThrustDown,
        ShipAction::ThrustRight,
    ]
    .map(bound);
    let inventory_move = INVENTORY_MOVES.map(bound);
    let confirm = bindings.layout().position(PadButton::Confirm);
    let cancel = bindings.layout().position(PadButton::Cancel);
    let interact_key = bindings.overlay_key(ShipAction::Interact);
    let back_key = bindings.overlay_key(ShipAction::Back);
    bsn! {
            Actions<PlayerController> [
                Action::<Thrust>::new()
                DeadZone
                Bindings [
                    {direction_bindings(thrust)}
                    --
                    {preset::axial::left_stick()}
                ]
                --
                Action::<AimStick>::new()
                Bindings [ {preset::axial::right_stick()} ]
                --
                Action::<StrafeLeft>::new()
                ~Down::new(BUTTON_ACTUATION)
                Bindings [ Binding({bound(ShipAction::StrafeLeft)}) ]
                --
                Action::<StrafeRight>::new()
                ~Down::new(BUTTON_ACTUATION)
                Bindings [ Binding({bound(ShipAction::StrafeRight)}) ]
                --
                Action::<HoldHeading>::new()
                ~Down::new(BUTTON_ACTUATION)
                Bindings [ Binding({bound(ShipAction::HoldHeading)}) ]
                --
                Action::<Fire>::new()
                ~Down::new(BUTTON_ACTUATION)
                Bindings [ Binding({bound(ShipAction::Fire)}) ]
                --
                Action::<Beam>::new()
                ~Down::new(BUTTON_ACTUATION)
                Bindings [ Binding({bound(ShipAction::Beam)}) ]
                --
                Action::<ReelIn>::new()
                ~Down::new(BUTTON_ACTUATION)
                Bindings [ Binding({bound(ShipAction::ReelIn)}) ]
                --
                Action::<ReelOut>::new()
                ~Down::new(BUTTON_ACTUATION)
                Bindings [ Binding({bound(ShipAction::ReelOut)}) ]
                --
                Action::<Brake>::new()
                ~Down::new(BUTTON_ACTUATION)
                Bindings [ Binding({bound(ShipAction::Brake)}) ]
                --
                Action::<Interact>::new()
                ~Down::new(BUTTON_ACTUATION)
                Bindings [ Binding({bound(ShipAction::Interact)}) ]
                --
                Action::<Back>::new()
                ~Down::new(BUTTON_ACTUATION)
                Bindings [ Binding({bound(ShipAction::Back)}) ]
                --
                Action::<Beacon>::new()
                ~Down::new(BUTTON_ACTUATION)
                Bindings [ Binding({bound(ShipAction::Beacon)}) ]
                --
                Action::<ItemButton>::new()
                ~Down::new(BUTTON_ACTUATION)
                Bindings [ Binding({bound(ShipAction::ItemButton)}) ]
                --
                Action::<SwapWeapon>::new()
                ~Down::new(BUTTON_ACTUATION)
                Bindings [ Binding({bound(ShipAction::SwapWeapon)}) ]
                --
                Action::<ToggleLights>::new()
                ~Press::new(BUTTON_ACTUATION)
                Bindings [ Binding({bound(ShipAction::ToggleLights)}) ]
                --
                Action::<ToggleInventory>::new()
                ~Press::new(BUTTON_ACTUATION)
                Bindings [ Binding({bound(ShipAction::ToggleInventory)}) ]
                --
                Action::<InventoryMove>::new()
                ~Press::new(BUTTON_ACTUATION)
                Bindings [
                    {direction_bindings(inventory_move)}
                ]
                --
                Action::<InventoryConfirm>::new()
                ~Down::new(BUTTON_ACTUATION)
                Bindings [
                    Binding(KeyCode::Enter)
                    --
                    Binding({confirm})
                    --
                    Binding({interact_key})
                ]
                --
                Action::<InventoryThrow>::new()
                ~Down::new(BUTTON_ACTUATION)
                Bindings [ Binding({bound(ShipAction::InventoryThrow)}) ]
                --
                Action::<InventoryBack>::new()
                ~Press::new(BUTTON_ACTUATION)
                Bindings [ Binding({cancel}) -- Binding({back_key}) ]
            ]
    }
}

const INVENTORY_MOVES: [ShipAction; 4] = [
    ShipAction::InventoryUp,
    ShipAction::InventoryLeft,
    ShipAction::InventoryDown,
    ShipAction::InventoryRight,
];

/// The ship's actions on `device`, driving nothing yet.
fn spawn_ship_actions<'a>(
    commands: &'a mut Commands,
    device: InputDevice,
    bindings: ShipBindings,
) -> EntityCommands<'a> {
    let mut controller = commands.spawn_scene(ship_actions(bindings));
    controller.insert((
        PlayerController,
        device,
        bindings,
        bindings.layout(),
        gamepad_filter(device),
    ));
    controller
}

/// The ship of a player who is alone goes on with the device they took over with, and every
/// ship with the gamepad that replaced its player's lost one, the inputs its player changed, or its gamepad's layout did. Whatever was held is let
/// go, and the buttons stay off until released, so the press that took over, or one that means
/// something else now, does nothing. The lights, an open inventory overlay and a beam it
/// locked stay as they are.
fn follow_device(
    mut commands: Commands,
    roster: Res<Roster>,
    mut replaced: MessageReader<DeviceReplaced>,
    device_bindings: DeviceBindings,
    mut controllers: Query<
        (
            Entity,
            &InputDevice,
            &ShipBindings,
            &mut ShipInputGate,
            &mut ItemMenu,
            &mut BeamLock,
            &mut InteractPress,
            &mut BackPress,
            &mut SpentOnMenu,
            &mut MousePresses,
        ),
        With<PlayerController>,
    >,
) {
    let replaced: Vec<_> = replaced.read().collect();
    for (
        controller,
        &old_device,
        &old_bindings,
        mut gate,
        mut menu,
        mut beam_lock,
        mut interact_press,
        mut back_press,
        mut spent,
        mut presses,
    ) in &mut controllers
    {
        let device = match roster.local_players() {
            LocalPlayers::One(device) => device,
            LocalPlayers::AddingSecond { .. } => old_device,
            LocalPlayers::Two { .. } => replaced
                .iter()
                .fold(old_device, |device, replaced| replaced.follow(device)),
        };
        let bindings = device_bindings.of_device(device);
        if (device, bindings) == (old_device, old_bindings) {
            continue;
        }
        commands
            .entity(controller)
            .despawn_related::<Actions<PlayerController>>()
            .insert((device, bindings, bindings.layout(), gamepad_filter(device)))
            .apply_scene(ship_actions(bindings));
        match *gate {
            ShipInputGate::Passing => *gate = ShipInputGate::AwaitingRelease,
            ShipInputGate::Blocked | ShipInputGate::AwaitingRelease => {}
        }
        *menu = ItemMenu::Closed;
        if beam_lock.is_locked() {
            // Also if the new device's beam button took over.
            *beam_lock = BeamLock::locked(true);
        }
        *interact_press = InteractPress::default();
        *back_press = BackPress::default();
        *spent = SpentOnMenu::default();
        *presses = MousePresses::default();
    }
}

pub fn spawn_local_controller(
    commands: &mut Commands,
    device: InputDevice,
    bindings: ShipBindings,
    ship: Entity,
    camera: Entity,
) -> Entity {
    spawn_ship_actions(commands, device, bindings)
        .insert((
            ControlledShip(ship),
            ControllerCamera(camera),
            LightSwitch::default(),
            InventoryPress::default(),
            InteractPress::default(),
            BackPress::default(),
            InventoryOverlay::default(),
            ItemPress::default(),
            ItemMenu::default(),
            ReadyItem::default(),
            SpentOnMenu::default(),
            BeamLock::default(),
            MousePresses::default(),
            LastBeam::default(),
            ShipInputGate::AwaitingRelease,
        ))
        .id()
}

#[derive(SystemParam)]
struct ActionQueries<'w, 's> {
    thrust: Query<'w, 's, &'static Action<Thrust>>,
    aim_stick: Query<'w, 's, &'static Action<AimStick>>,
    strafe_left: Query<'w, 's, &'static TriggerState, With<Action<StrafeLeft>>>,
    strafe_right: Query<'w, 's, &'static TriggerState, With<Action<StrafeRight>>>,
    hold_heading: Query<'w, 's, &'static TriggerState, With<Action<HoldHeading>>>,
    fire: Query<'w, 's, &'static TriggerState, With<Action<Fire>>>,
    beam: Query<'w, 's, &'static TriggerState, With<Action<Beam>>>,
    reel_in: Query<'w, 's, &'static TriggerState, With<Action<ReelIn>>>,
    reel_out: Query<'w, 's, &'static TriggerState, With<Action<ReelOut>>>,
    brake: Query<'w, 's, &'static TriggerState, With<Action<Brake>>>,
    interact: Query<'w, 's, &'static TriggerState, With<Action<Interact>>>,
    back: Query<'w, 's, &'static TriggerState, With<Action<Back>>>,
    beacon: Query<'w, 's, &'static TriggerState, With<Action<Beacon>>>,
    item_button: Query<'w, 's, &'static TriggerState, With<Action<ItemButton>>>,
    toggle_lights: Query<'w, 's, &'static TriggerState, With<Action<ToggleLights>>>,
    swap_weapon: Query<'w, 's, &'static TriggerState, With<Action<SwapWeapon>>>,
    toggle_inventory: Query<'w, 's, &'static TriggerState, With<Action<ToggleInventory>>>,
    inventory_move: Query<'w, 's, &'static Action<InventoryMove>>,
    inventory_move_state: Query<'w, 's, &'static TriggerState, With<Action<InventoryMove>>>,
    inventory_confirm: Query<'w, 's, &'static TriggerState, With<Action<InventoryConfirm>>>,
    inventory_throw: Query<'w, 's, &'static TriggerState, With<Action<InventoryThrow>>>,
    inventory_back: Query<'w, 's, &'static TriggerState, With<Action<InventoryBack>>>,
}

impl ActionQueries<'_, '_> {
    /// Whether the action entity is the one held for `button`.
    fn is_held_button(&self, button: HeldButton, action: Entity) -> bool {
        match button {
            HeldButton::Fire => self.fire.contains(action),
            HeldButton::Beam => self.beam.contains(action),
            HeldButton::ReelIn => self.reel_in.contains(action),
            HeldButton::ReelOut => self.reel_out.contains(action),
            HeldButton::Brake => self.brake.contains(action),
            HeldButton::Interact => self.interact.contains(action),
            HeldButton::Back => self.back.contains(action),
            HeldButton::Beacon => self.beacon.contains(action),
            HeldButton::ItemButton => self.item_button.contains(action),
            HeldButton::SwapWeapon => self.swap_weapon.contains(action),
            HeldButton::Inventory => self.toggle_inventory.contains(action),
            HeldButton::InventoryConfirm => self.inventory_confirm.contains(action),
            HeldButton::InventoryThrow => self.inventory_throw.contains(action),
        }
    }

    /// Whether the button of `action` is held. Steering is no button: it is read as directions.
    fn is_pressed(&self, actions: &Actions<PlayerController>, action: ShipAction) -> bool {
        match action {
            ShipAction::ThrustUp
            | ShipAction::ThrustLeft
            | ShipAction::ThrustDown
            | ShipAction::ThrustRight => false,
            ShipAction::StrafeLeft => pressed(actions, &self.strafe_left),
            ShipAction::StrafeRight => pressed(actions, &self.strafe_right),
            ShipAction::HoldHeading => pressed(actions, &self.hold_heading),
            ShipAction::Fire => pressed(actions, &self.fire),
            ShipAction::Beam => pressed(actions, &self.beam),
            ShipAction::ReelIn => pressed(actions, &self.reel_in),
            ShipAction::ReelOut => pressed(actions, &self.reel_out),
            ShipAction::Brake => pressed(actions, &self.brake),
            ShipAction::Interact => pressed(actions, &self.interact),
            ShipAction::Back => pressed(actions, &self.back),
            ShipAction::Beacon => pressed(actions, &self.beacon),
            ShipAction::ItemButton => pressed(actions, &self.item_button),
            ShipAction::SwapWeapon => pressed(actions, &self.swap_weapon),
            ShipAction::ToggleLights => pressed(actions, &self.toggle_lights),
            ShipAction::ToggleInventory => pressed(actions, &self.toggle_inventory),
            ShipAction::InventoryUp
            | ShipAction::InventoryLeft
            | ShipAction::InventoryDown
            | ShipAction::InventoryRight => pressed(actions, &self.inventory_move_state),
            ShipAction::InventoryThrow => pressed(actions, &self.inventory_throw),
        }
    }

    /// Whether any button is held that would do something but steer.
    fn any_button_pressed(&self, actions: &Actions<PlayerController>) -> bool {
        ShipAction::ALL
            .into_iter()
            .filter(|action| {
                // They steer straight away, like the sticks.
                !matches!(
                    action,
                    ShipAction::StrafeLeft | ShipAction::StrafeRight | ShipAction::HoldHeading
                )
            })
            .any(|action| self.is_pressed(actions, action))
            || pressed(actions, &self.inventory_confirm)
            || pressed(actions, &self.inventory_back)
    }
}

/// Mocks every action of a controller with [`HeldInput`]: its held buttons pressed, the
/// rest idle. The buttons wait for the gate to pass, as a player's would have to be
/// released first. A mock skips the action's conditions, so a toggle fires only on the
/// first frame of its press, as its `Press` condition would have it.
fn hold_buttons(
    mut commands: Commands,
    time: Res<Time>,
    controllers: Query<(&Actions<PlayerController>, &HeldInput, &ShipInputGate)>,
    action_values: Query<&ActionValue>,
    actions: ActionQueries,
    mut held_toggles: Local<bevy::ecs::entity::EntityHashSet>,
) {
    for (ctrl_actions, held, gate) in &controllers {
        let secs = time.elapsed_secs() - held.since_secs;
        for action in ctrl_actions.iter() {
            let Ok(value) = action_values.get(action) else {
                continue;
            };
            let held_now = *gate == ShipInputGate::Passing
                && held.presses.iter().any(|press| {
                    press.is_held(secs) && actions.is_held_button(press.button, action)
                });
            let pressed = if actions.toggle_inventory.contains(action) {
                held_now && held_toggles.insert(action)
            } else {
                held_now
            };
            if !held_now {
                held_toggles.remove(&action);
            }
            let mock = if pressed {
                ActionMock::new(TriggerState::Fired, 1.0, MockSpan::Manual)
            } else {
                ActionMock::new(
                    TriggerState::None,
                    ActionValue::zero(value.dim()),
                    MockSpan::Manual,
                )
            };
            commands.entity(action).insert(mock);
        }
    }
}

/// Value of the first action of type `A` among a controller's actions.
fn read<A: InputAction>(actions: &Actions<PlayerController>, q: &Query<&Action<A>>) -> A::Output
where
    A::Output: Default,
{
    actions
        .iter()
        .find_map(|e| q.get(e).ok().map(|a| **a))
        .unwrap_or_default()
}

/// Whether a button action of type `A` is currently firing (respects its conditions,
/// unlike the raw value).
fn pressed<A: InputAction>(
    actions: &Actions<PlayerController>,
    q: &Query<&TriggerState, With<Action<A>>>,
) -> bool {
    actions
        .iter()
        .any(|e| q.get(e).is_ok_and(|state| *state == TriggerState::Fired))
}

/// How far (m) from the ship the cursor must be to point at a slice of the item menu.
const CURSOR_POINTER_MIN: f32 = 1.5;

#[allow(clippy::type_complexity)]
fn write_ship_input(
    mut controllers: Query<(
        (
            &Actions<PlayerController>,
            &ControlledShip,
            &ControllerCamera,
            &InputDevice,
            &ShipBindings,
        ),
        (
            &mut LightSwitch,
            &mut InventoryPress,
            (&mut InteractPress, &mut BackPress),
            &mut InventoryOverlay,
            &mut ItemPress,
            &mut ItemMenu,
            &mut ReadyItem,
            &mut SpentOnMenu,
            &mut BeamLock,
            &mut MousePresses,
            &mut LastBeam,
            &mut ShipInputGate,
        ),
        Option<&HeldInput>,
    )>,
    time: Res<Time>,
    actions: ActionQueries,
    mouse: Res<ButtonInput<MouseButton>>,
    steering_schemes: Res<SteeringByDevice>,
    window: Option<Single<&Window, With<PrimaryWindow>>>,
    cameras: Query<(&Camera, &GlobalTransform, &ViewArea)>,
    mut ships: Query<(
        &mut ShipInput,
        Option<&mut ActionState<ShipInput>>,
        &GlobalTransform,
        &Hold,
        &CanisterMounts,
        &Weapons,
        &TractorBeam,
        &Clamp,
        &Salvage,
    )>,
    world: InventoryWorld,
    overlay_nodes: OverlayNodes,
    mut attach_held: Local<bevy::ecs::entity::EntityHashSet>,
    mut attach_presses: MessageWriter<AttachPressed>,
    mut let_go_presses: MessageWriter<LetGoPressed>,
    mut item_uses: MessageWriter<ItemUsed>,
    collectors: LaunchedCollectors,
) {
    for (
        (ctrl_actions, ship, camera, device, bindings),
        (
            mut lights,
            mut inventory_press,
            (mut interact_press, mut back_press),
            mut overlay,
            mut item_press,
            mut menu,
            mut ready,
            mut spent,
            mut beam_lock,
            mut presses,
            mut last_beam,
            mut gate,
        ),
        held_input,
    ) in &mut controllers
    {
        let Ok((mut input, network_input, ship_tf, hold, mounts, weapons, beam, clamp, salvage)) =
            ships.get_mut(ship.0)
        else {
            continue;
        };
        let beam_target = beam.target();
        let newly_held = beam_target.filter(|_| beam_target != last_beam.target);
        last_beam.target = beam_target;
        let buttons = match *gate {
            ShipInputGate::Passing => true,
            ShipInputGate::Blocked => {
                *menu = ItemMenu::Closed;
                *overlay = InventoryOverlay::Closed;
                *beam_lock = BeamLock::Free;
                *presses = MousePresses::default();
                last_beam.button_down = false;
                let blocked = ShipInput {
                    lights: lights.on,
                    ..default()
                };
                apply_ship_input(&mut input, network_input, blocked);
                continue;
            }
            ShipInputGate::AwaitingRelease if actions.any_button_pressed(ctrl_actions) => false,
            ShipInputGate::AwaitingRelease => {
                *gate = ShipInputGate::Passing;
                true
            }
        };
        let now = time.elapsed_secs();
        let ship_position = ship_tf.translation().truncate();

        // The mouse cursor, in the window, and whether it is on the open overlay: there it
        // neither aims nor fires, its clicks act on the rows.
        let cursor = match *device {
            InputDevice::KeyboardMouse if held_input.is_none() => window
                .as_deref()
                .and_then(|window| window.cursor_position()),
            InputDevice::KeyboardMouse | InputDevice::Gamepad(_) => None,
        };
        let cursor_over = cursor
            .map(|cursor| overlay_nodes.cursor_over(camera.0, cursor))
            .filter(|_| overlay.is_open())
            .unwrap_or(CursorOver::View);
        let on_overlay = matches!(cursor_over, CursorOver::Overlay(_));

        // Where the right stick, or the cursor from the ship, points: the turret's aim, or
        // a slice of the item menu while it is open.
        let stick = read(ctrl_actions, &actions.aim_stick);
        let pointer = match *device {
            _ if held_input.is_some() => held_input.and_then(|held| held.aim),
            InputDevice::Gamepad(_) => {
                Some(stick).filter(|stick| stick.length() > STICK_AIM_THRESHOLD)
            }
            InputDevice::KeyboardMouse if on_overlay => None,
            InputDevice::KeyboardMouse => cursor
                .and_then(|cursor| cursor_on_plane(&cameras, camera.0, cursor))
                .map(|p| p - ship_position),
        };

        // A click on the overlay is the overlay's, whatever its button is bound to.
        match *device {
            InputDevice::KeyboardMouse if held_input.is_none() => presses.step(&mouse, on_overlay),
            InputDevice::KeyboardMouse | InputDevice::Gamepad(_) => {}
        }
        let is_pressed = |action| {
            actions.is_pressed(ctrl_actions, action) && !presses.on_overlay(bindings.input(action))
        };
        // The open overlay takes the inputs it has a use for from the ship.
        let overlay_was_open = overlay.is_open();
        let reaches_ship = |action| {
            is_pressed(action)
                && !spent.0.contains(&action)
                && !(overlay_was_open && bindings.overlay_takes(action))
        };

        // While the menu is open, the interact button and the lights' (on the keyboard also the
        // fire button) use the highlighted item instead of drilling, toggling lights or firing, and
        // a press of the back button closes it.
        let menu_was_open = menu.is_open();
        let interact_pressed = is_pressed(ShipAction::Interact);
        let back_pressed = is_pressed(ShipAction::Back);
        let closes_menu = menu_was_open && back_pressed && *back_press == BackPress::Up;
        let lights_pressed = is_pressed(ShipAction::ToggleLights);
        let cursor_fire = *device == InputDevice::KeyboardMouse && is_pressed(ShipAction::Fire);
        let beam_was_down = last_beam.button_down;
        let beam_down = reaches_ship(ShipAction::Beam);
        last_beam.button_down = beam_down;
        let item_button_taken =
            is_pressed(ShipAction::ItemButton) && !reaches_ship(ShipAction::ItemButton);
        let menu_used = if buttons && !item_button_taken {
            let controls = MenuControls {
                item_button: is_pressed(ShipAction::ItemButton),
                pointer: match *device {
                    InputDevice::Gamepad(_) => pointer,
                    InputDevice::KeyboardMouse => {
                        pointer.filter(|offset| offset.length() > CURSOR_POINTER_MIN)
                    }
                },
                use_button: interact_pressed || lights_pressed || (cursor_fire && !on_overlay),
                back: closes_menu,
            };
            menu.step(controls, now, collectors.usable(ship.0, hold), &mut ready)
        } else {
            *menu = ItemMenu::Closed;
            None
        };
        let menu_open = menu_was_open || menu.is_open();

        // The inventory overlay takes its buttons while open (the item menu goes first, as a
        // button that uses its item may be one of them), and the clicks on it.
        if beam_target.is_none() {
            // Snapped, or out of sight: only the lock ends. The overlay stays, so that a press
            // meant for it doesn't drill or call the evac instead.
            *beam_lock = BeamLock::Free;
        }
        let lets_go = beam_lock.step(beam_down);
        // The player's own beam (not the AI's, `KYPER_QUICKSTART_PLAYERS`), also if the press
        // was so short that it ended by now.
        let caught_loot = (beam_down || beam_was_down)
            && newly_held.is_some_and(|target| world.may_hold_loot(target));
        let overlay_command = if lets_go {
            *overlay = InventoryOverlay::Closed;
            OverlayCommand::None
        } else if !buttons {
            OverlayCommand::None
        } else if caught_loot && !overlay_was_open {
            let listing = world.listing(beam, hold, mounts, *salvage);
            *overlay = InventoryOverlay::open_on_derelict(&listing);
            OverlayCommand::None
        } else {
            // The buttons of the overlay, and the press that opens it, are not for both.
            let listens = !menu_open;
            let moved = listens && INVENTORY_MOVES.into_iter().all(is_pressed);
            let movement = read(ctrl_actions, &actions.inventory_move);
            let controls = OverlayControls {
                toggle: reaches_ship(ShipAction::ToggleInventory),
                back: listens && pressed(ctrl_actions, &actions.inventory_back),
                up: moved && movement.y >= BUTTON_ACTUATION,
                down: moved && movement.y <= -BUTTON_ACTUATION,
                left: moved && movement.x <= -BUTTON_ACTUATION,
                right: moved && movement.x >= BUTTON_ACTUATION,
                confirm: listens
                    && (pressed(ctrl_actions, &actions.inventory_confirm)
                        || (on_overlay && presses.left == ButtonPress::OnOverlay)),
                throw: listens
                    && (is_pressed(ShipAction::InventoryThrow)
                        || (on_overlay && presses.right == ButtonPress::OnOverlay)),
                pointed: match cursor_over {
                    CursorOver::Overlay(row) => row,
                    CursorOver::View => None,
                },
            };
            let listing = world.listing(beam, hold, mounts, *salvage);
            overlay.step(&controls, now, &listing)
        };
        let overlay_open = overlay_was_open || overlay.is_open();
        if !overlay.is_open() {
            *beam_lock = BeamLock::Free;
        } else if beam_target.is_some() && !beam_lock.is_locked() {
            *beam_lock = BeamLock::locked(beam_down);
        }

        // What is held as the menu or the overlay takes it stays off until released.
        let spends = |action| {
            let menu_takes =
                action == ShipAction::Interact || (action == ShipAction::Fire && cursor_fire);
            (menu_open && menu_takes) || (overlay_open && bindings.overlay_takes(action))
        };
        let now_spent = ShipAction::ALL
            .into_iter()
            .filter(|&action| is_pressed(action) && (spent.0.contains(&action) || spends(action)))
            .collect();
        spent.0 = now_spent;
        let reaches_ship = |action| is_pressed(action) && !spent.0.contains(&action);

        let overlay_used = match overlay_command {
            OverlayCommand::UseItem(kind) => Some(kind),
            OverlayCommand::None
            | OverlayCommand::Press(_)
            | OverlayCommand::PressInTurn(..)
            | OverlayCommand::Hold(_) => None,
        };
        if let Some(kind) = menu_used.or(overlay_used) {
            item_uses.write(ItemUsed { ship: ship.0, kind });
            *item_press = ItemPress::Pressing {
                kind,
                until_secs: now + SHORT_PRESS_SECS,
            };
        }
        let use_item = match *item_press {
            ItemPress::Pressing { kind, until_secs } if now < until_secs => Some(kind),
            ItemPress::Pressing { .. } | ItemPress::Idle => None,
        };

        if buttons && reaches_ship(ShipAction::ToggleLights) && !menu_open {
            lights.on = !lights.on;
        }
        let reeling = bindings.reeling();
        let taken = if !buttons || spent.0.contains(&ShipAction::Interact) {
            *interact_press = match interact_pressed {
                true => InteractPress::Spent,
                false => InteractPress::Up,
            };
            None
        } else {
            interact_press.step(interact_pressed, now, reeling, || {
                world.interaction(beam, clamp, hold)
            })
        };
        let back_was_up = *back_press == BackPress::Up;
        if back_pressed && (closes_menu || spent.0.contains(&ShipAction::Back)) {
            *back_press = BackPress::Spent;
        } else if back_pressed && !buttons {
            *back_press = BackPress::Unused;
        } else {
            back_press.step(back_pressed, can_let_go(clamp, beam), reeling);
        }
        if back_was_up && *back_press == BackPress::LettingGo {
            let_go_presses.write(LetGoPressed { ship: ship.0 });
        }
        // Taking the pickup the callout offers, equipping the next spare weapon, or what
        // the overlay does: a press, or two in turn.
        let press = match overlay_command {
            _ if !buttons => None,
            OverlayCommand::Press(action) => Some((action, None)),
            OverlayCommand::PressInTurn(action, then) => Some((action, Some(then))),
            OverlayCommand::None | OverlayCommand::Hold(_) | OverlayCommand::UseItem(_) => {
                if let Some(pickup) = taken {
                    Some((InventoryAction::Take(pickup), None))
                } else if reaches_ship(ShipAction::SwapWeapon) {
                    hold.weapons()
                        .first()
                        .filter(|&&spare| spare != weapons.fitted())
                        .map(|&spare| (InventoryAction::Equip(spare), None))
                } else {
                    None
                }
            }
        };
        if let Some((action, then)) = press
            && !matches!(
                *inventory_press,
                InventoryPress::Pressing { action: held, until_secs, .. }
                    if held == action && now < until_secs
            )
        {
            *inventory_press = InventoryPress::Pressing {
                action,
                until_secs: now + SHORT_PRESS_SECS,
                then,
            };
        }

        // Pointing nowhere (the stick let go, or the cursor on the overlay), or the menu
        // open: the turret keeps its aim.
        let aim = if menu_open {
            Vec2::ZERO
        } else {
            pointer.unwrap_or(Vec2::ZERO)
        };

        let strafe = is_pressed(ShipAction::StrafeRight) as i32 as f32
            - is_pressed(ShipAction::StrafeLeft) as i32 as f32;
        // A press that lets go or closed a menu doesn't hold the heading too.
        let back_has_button = matches!(*back_press, BackPress::LettingGo | BackPress::Spent)
            && bindings.input(ShipAction::HoldHeading) == bindings.input(ShipAction::Back);
        let heading = if reaches_ship(ShipAction::HoldHeading) && !back_has_button {
            PointHeading::Hold
        } else {
            PointHeading::FollowThrust
        };
        let clicks_overlay = |action| presses.on_overlay(bindings.input(action));
        let mut thrust = read(ctrl_actions, &actions.thrust);
        if clicks_overlay(ShipAction::ThrustUp) || clicks_overlay(ShipAction::ThrustDown) {
            thrust.y = 0.0;
        }
        if clicks_overlay(ShipAction::ThrustLeft) || clicks_overlay(ShipAction::ThrustRight) {
            thrust.x = 0.0;
        }
        let steering = steering_schemes
            .scheme(*device)
            .steering(thrust, strafe, heading);

        let reels_in =
            reaches_ship(ShipAction::ReelIn) || *interact_press == InteractPress::ReelingIn;
        let reels_out = reaches_ship(ShipAction::ReelOut) || *back_press == BackPress::ReelingOut;
        let reel = reels_in as i32 as f32 - reels_out as i32 as f32;

        // A press goes first; moving substances to or from a canister goes on while held.
        let held_action = match overlay_command {
            OverlayCommand::Hold(action) => Some(action),
            OverlayCommand::None
            | OverlayCommand::Press(_)
            | OverlayCommand::PressInTurn(..)
            | OverlayCommand::UseItem(_) => None,
        };
        let inventory = inventory_press.current(now).or(held_action);

        let new_input = if buttons {
            ShipInput {
                steering,
                aim,
                fire: reaches_ship(ShipAction::Fire),
                beam: beam_lock.is_locked() || beam_down,
                reel,
                brake: reaches_ship(ShipAction::Brake),
                attach: interact_press.attaches(),
                let_go: *back_press == BackPress::LettingGo,
                lights: lights.on,
                beacon: reaches_ship(ShipAction::Beacon),
                use_item,
                inventory,
            }
        } else {
            ShipInput {
                steering,
                aim,
                beam: beam_lock.is_locked(),
                lights: lights.on,
                ..default()
            }
        }
        .sanitized();
        if new_input.attach {
            if attach_held.insert(ship.0) {
                attach_presses.write(AttachPressed { ship: ship.0 });
            }
        } else {
            attach_held.remove(&ship.0);
        }
        apply_ship_input(&mut input, network_input, new_input);
    }
}

/// What the inventory buttons and the overlay act on: the pickups, derelicts and canisters
/// around the ship.
#[derive(SystemParam)]
pub struct InventoryWorld<'w, 's> {
    config: Res<'w, InventoryConfig>,
    hold_config: Res<'w, HoldConfig>,
    canister_config: Res<'w, CanisterConfig>,
    pickups: Query<'w, 's, (&'static Pickup, &'static PickupState)>,
    attachable: Query<'w, 's, (), Or<(With<Asteroid>, With<Transport>)>>,
    machines: Query<'w, 's, (&'static Machine, Option<&'static Synthesizer>)>,
    derelicts: Query<'w, 's, (&'static Derelict, &'static HatchContents)>,
    stores: BeamedStores<'w, 's>,
    spatial: SpatialQuery<'w, 's>,
    sections: Query<'w, 's, (), With<CrossSection>>,
}

impl InventoryWorld<'_, '_> {
    /// The pickup `entity` is, unless someone has taken it.
    fn loose_pickup(&self, entity: Entity) -> Option<&Pickup> {
        let (pickup, state) = self.pickups.get(entity).ok()?;
        (*state == PickupState::Loose).then_some(pickup)
    }

    /// Whether a ship at `ship_position` has a line of sight to a pickup at
    /// `pickup_position`, so its player sees it.
    pub fn sees_pickup(&self, ship_position: Vec2, pickup_position: Vec2) -> bool {
        let filter = SpatialQueryFilter::default();
        !blocked_by_cross_section(
            &self.spatial,
            &self.sections,
            ship_position,
            pickup_position,
            &filter,
        )
    }

    /// What the next press of the interact button starts, for a ship with this `beam`, `clamp` and
    /// `hold`.
    pub fn interaction(&self, beam: &TractorBeam, clamp: &Clamp, hold: &Hold) -> Interaction {
        let Some(target) = beam.target() else {
            return Interaction::Nothing;
        };
        if let Some(pickup) = self.take_offer(beam, hold) {
            return Interaction::Take(pickup);
        }
        // On a rock it can do neither.
        if *clamp != Clamp::Open {
            return Interaction::ReelIn;
        }
        if self.attachable.contains(target) {
            return Interaction::Attach;
        }
        let machine_of = |entity| self.machines.get(entity).ok();
        match machine_to_pack(beam, hold, &self.hold_config, machine_of) {
            // A press says what is in the way (`mining`).
            Ok(_) | Err(PackRefusal::NoRoom(_) | PackRefusal::SynthesizerNotEmpty) => {
                Interaction::PackUp
            }
            Err(PackRefusal::NoMachineOnBeam) => Interaction::ReelIn,
        }
    }

    /// The pickup the next press of the interact button takes, if any: the one on the ship's beam,
    /// if it can take that now.
    pub fn take_offer(&self, beam: &TractorBeam, hold: &Hold) -> Option<Entity> {
        let target = beam.target()?;
        let pickup = self.loose_pickup(target)?;
        can_take(&self.hold_config, beam, hold, target, pickup).then_some(target)
    }

    /// Whether `body` is a derelict with something left in it, as far as anyone can tell.
    fn may_hold_loot(&self, body: Entity) -> bool {
        self.derelicts
            .get(body)
            .is_ok_and(|(_, contents)| contents.may_hold_loot())
    }

    /// What the overlay lists for a ship: its hold and the canisters on its mounts, and
    /// what its beam holds.
    pub fn listing(
        &self,
        beam: &TractorBeam,
        hold: &Hold,
        mounts: &CanisterMounts,
        salvage: Salvage,
    ) -> Listing {
        let target = beam.target();
        let beamed = Beamed {
            pickup: target.and_then(|target| Some((target, self.loose_pickup(target)?))),
            derelict: target.and_then(|target| {
                let (body, contents) = self.derelicts.get(target).ok()?;
                Some((target, body, contents))
            }),
            salvage,
            store: target.and_then(|target| self.stores.get(target)),
        };
        Listing::new(
            hold,
            &self.hold_config,
            self.config.substance_batch_units,
            self.canister_config.capacity,
            mounts,
            beamed,
        )
    }
}

/// A joining game's ship takes its input through lightyear (`network_input`), which sends it
/// to the host and applies it to `ShipInput` tick by tick, rollbacks included.
fn apply_ship_input(
    input: &mut Mut<ShipInput>,
    network_input: Option<Mut<ActionState<ShipInput>>>,
    new_input: ShipInput,
) {
    match network_input {
        Some(mut network_input) => {
            if network_input.0 != new_input {
                network_input.0 = new_input;
            }
        }
        None => _ = input.set_if_neq(new_input),
    }
}

pub fn mouse_label(button: MouseButton) -> String {
    match button {
        MouseButton::Left => "LEFT CLICK".into(),
        MouseButton::Right => "RIGHT CLICK".into(),
        MouseButton::Middle => "MIDDLE CLICK".into(),
        MouseButton::Back => "MOUSE BACK".into(),
        MouseButton::Forward => "MOUSE FORWARD".into(),
        MouseButton::Other(index) => format!("MOUSE {index}"),
    }
}

/// A key as printed on the keyboard: `E`, `1`, `SPACE`.
pub fn key_label(key: KeyCode) -> String {
    let printed = match key {
        KeyCode::Escape => "ESC",
        KeyCode::ShiftLeft => "SHIFT",
        KeyCode::ShiftRight => "RIGHT SHIFT",
        KeyCode::ControlLeft => "CTRL",
        KeyCode::ControlRight => "RIGHT CTRL",
        KeyCode::AltLeft => "ALT",
        KeyCode::AltRight => "RIGHT ALT",
        KeyCode::ArrowUp => "UP ARROW",
        KeyCode::ArrowLeft => "LEFT ARROW",
        KeyCode::ArrowDown => "DOWN ARROW",
        KeyCode::ArrowRight => "RIGHT ARROW",
        KeyCode::Backquote => "`",
        KeyCode::Minus => "-",
        KeyCode::Equal => "=",
        KeyCode::BracketLeft => "[",
        KeyCode::BracketRight => "]",
        KeyCode::Backslash => "\\",
        KeyCode::Semicolon => ";",
        KeyCode::Quote => "'",
        KeyCode::Comma => ",",
        KeyCode::Period => ".",
        KeyCode::Slash => "/",
        _ => {
            let name = format!("{key:?}");
            let name = name
                .strip_prefix("Key")
                .or_else(|| name.strip_prefix("Digit"))
                .unwrap_or(&name);
            return name.to_uppercase();
        }
    };
    printed.into()
}

/// Where the ray through the cursor (in the window) hits the game plane (z = 0).
fn cursor_on_plane(
    cameras: &Query<(&Camera, &GlobalTransform, &ViewArea)>,
    camera: Entity,
    cursor: Vec2,
) -> Option<Vec2> {
    let (camera, camera_tf, area) = cameras.get(camera).ok()?;
    let ray = camera
        .viewport_to_world(camera_tf, cursor - area.0.min)
        .ok()?;
    let distance = ray.intersect_plane(Vec3::ZERO, InfinitePlane3d::new(Vec3::Z))?;
    Some(ray.get_point(distance).truncate())
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;
    use bevy::input::{
        ButtonState, InputPlugin,
        gamepad::{
            GamepadConnection, GamepadConnectionEvent, RawGamepadAxisChangedEvent,
            RawGamepadButtonChangedEvent, RawGamepadEvent,
        },
        keyboard::{Key, KeyboardInput, NativeKey},
        mouse::MouseButtonInput,
    };

    use bevy::time::TimeUpdateStrategy;
    use kyper_sim::salvage::{HatchPart, Loot, SalvageSpot, Stowage};

    use super::*;
    use crate::bindings::BindingSet;
    use crate::button_labels::{ButtonLayout, LayoutChoice};
    use crate::device_takeover;
    use crate::inventory_overlay::{NearbyRow, RowKey};

    /// An app with a local player of `device` driving a ship; returns the ship.
    fn app_with_player(device: impl FnOnce(&mut App) -> InputDevice) -> (App, Entity) {
        let mut app = unfinished_app();
        app.finish();
        let device = device(&mut app);
        let ship = spawn_player(&mut app, device);
        (app, ship)
    }

    /// An app that reads input, to add more plugins to before it finishes.
    fn unfinished_app() -> App {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            bevy::scene::ScenePlugin,
            InputPlugin,
            plugin,
        ))
        .init_resource::<InventoryConfig>()
        .init_resource::<HoldConfig>()
        .init_resource::<CanisterConfig>()
        .init_resource::<SynthesizerConfig>()
        .init_resource::<avian2d::collider_tree::ColliderTrees>();
        app
    }

    /// A local player of `device`; returns their ship.
    fn spawn_player(app: &mut App, device: InputDevice) -> Entity {
        let world = app.world_mut();
        let ship = world
            .spawn((
                ShipInput::default(),
                GlobalTransform::default(),
                Hold::with_capacity(480_000),
                CanisterMounts::default(),
                Weapons::default(),
                TractorBeam::Idle,
                Clamp::Open,
                Salvage::Idle,
            ))
            .id();
        let camera = world.spawn_empty().id();
        let bindings = world
            .run_system_once(move |bindings: DeviceBindings| bindings.of_device(device))
            .unwrap();
        let mut commands = world.commands();
        spawn_local_controller(&mut commands, device, bindings, ship, camera);
        world.flush();
        app.update();
        ship
    }

    fn connect_gamepad(app: &mut App) -> InputDevice {
        let gamepad = app.world_mut().spawn_empty().id();
        app.world_mut().write_message(GamepadConnectionEvent::new(
            gamepad,
            GamepadConnection::Connected {
                name: "test".into(),
                vendor_id: None,
                product_id: None,
            },
        ));
        InputDevice::Gamepad(gamepad)
    }

    fn input(app: &App, ship: Entity) -> ShipInput {
        *app.world().get::<ShipInput>(ship).unwrap()
    }

    fn set_trigger(app: &mut App, gamepad: Entity, button: GamepadButton, value: f32) {
        app.world_mut()
            .write_message(RawGamepadEvent::Button(RawGamepadButtonChangedEvent::new(
                gamepad, button, value,
            )));
        app.update();
    }

    fn give_rockets(app: &mut App, ship: Entity, count: usize) {
        let mut gear = Gear::default();
        for _ in 0..count {
            gear.push(Thing::Item(ItemKind::Rocket));
        }
        app.world_mut()
            .get_mut::<Hold>(ship)
            .unwrap()
            .put_gear(&gear);
    }

    fn only_gamepad(app: &mut App) -> Entity {
        app.world_mut()
            .query_filtered::<Entity, With<Gamepad>>()
            .single(app.world())
            .unwrap()
    }

    /// A tap of RB uses the ready item, on release.
    #[test]
    fn tapping_the_item_button_uses_the_ready_item() {
        let (mut app, ship) = app_with_player(connect_gamepad);
        give_rockets(&mut app, ship, 2);
        let gamepad = only_gamepad(&mut app);
        set_trigger(&mut app, gamepad, GamepadButton::RightTrigger, 1.0);
        assert_eq!(
            input(&app, ship).use_item,
            None,
            "a press may become a hold"
        );
        set_trigger(&mut app, gamepad, GamepadButton::RightTrigger, 0.0);
        assert_eq!(input(&app, ship).use_item, Some(ItemKind::Rocket));
    }

    /// Held, RB opens the menu: the turret holds its aim, and South uses the highlighted
    /// item instead of drilling, also after the menu closes while it is held.
    #[test]
    fn south_in_the_open_menu_uses_the_item_and_drills_nothing() {
        let (mut app, ship) = app_with_player(connect_gamepad);
        app.insert_resource(TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(100),
        ));
        give_rockets(&mut app, ship, 2);
        let gamepad = only_gamepad(&mut app);
        set_trigger(&mut app, gamepad, GamepadButton::RightTrigger, 1.0);
        app.update();
        app.update();
        set_trigger(&mut app, gamepad, GamepadButton::South, 1.0);
        assert_eq!(input(&app, ship).use_item, Some(ItemKind::Rocket));
        assert!(!input(&app, ship).attach);
        set_trigger(&mut app, gamepad, GamepadButton::RightTrigger, 0.0);
        app.update();
        assert!(!input(&app, ship).attach, "South still held from the menu");
        set_trigger(&mut app, gamepad, GamepadButton::South, 0.0);
        set_trigger(&mut app, gamepad, GamepadButton::South, 1.0);
        assert!(input(&app, ship).attach, "a fresh press drills again");
    }

    /// A keyboard player's app with their ship, whose beam can be set.
    fn app_with_keyboard_player() -> (App, Entity) {
        let (mut app, ship) = app_with_player(|_| InputDevice::KeyboardMouse);
        app.insert_resource(TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(100),
        ));
        (app, ship)
    }

    fn spawn_pickup(app: &mut App, kind: ItemKind, x: f32) -> Entity {
        app.world_mut()
            .spawn((Pickup::Item(kind), GlobalTransform::from_xyz(x, 0.0, 0.0)))
            .id()
    }

    /// What is only near isn't taken, and neither is what the beam catches during the press.
    #[test]
    fn e_attaches_with_nothing_on_the_beam() {
        let (mut app, ship) = app_with_keyboard_player();
        let near = spawn_pickup(&mut app, ItemKind::Flare, 1.0);
        set_key(&mut app, KeyCode::KeyE, ButtonState::Pressed);
        assert!(input(&app, ship).attach);
        assert_eq!(input(&app, ship).inventory, None);
        attach_beam(&mut app, ship, near);
        assert!(input(&app, ship).attach, "the press goes on");
        assert_eq!(input(&app, ship).inventory, None);
    }

    /// A tap of E on a rock or transport attaches, as it is let go; held, it reels in instead.
    #[test]
    fn e_taps_to_attach_and_holds_to_reel_in() {
        let (mut app, ship) = app_with_keyboard_player();
        let rock = app.world_mut().spawn(Asteroid).id();
        attach_beam(&mut app, ship, rock);
        let now = |app: &App| (input(app, ship).attach, input(app, ship).reel);
        set_key(&mut app, KeyCode::KeyE, ButtonState::Pressed);
        assert_eq!(now(&app), (false, 0.0), "it may become a hold");
        set_key(&mut app, KeyCode::KeyE, ButtonState::Released);
        assert_eq!(now(&app), (true, 0.0));
        app.update();
        assert_eq!(now(&app), (false, 0.0), "a press, not more");

        set_key(&mut app, KeyCode::KeyE, ButtonState::Pressed);
        for _ in 0..3 {
            app.update();
        }
        assert_eq!(now(&app), (false, 1.0));
        set_key(&mut app, KeyCode::KeyE, ButtonState::Released);
        assert_eq!(now(&app), (false, 0.0), "a hold doesn't attach too");
    }

    /// E packs a machine up while it is held, and reels in anything else at once; also a rock
    /// while the ship is on one already.
    #[test]
    fn e_goes_by_what_the_beam_holds() {
        let (mut app, ship) = app_with_keyboard_player();
        let machine = |owner| Machine {
            kind: MachineKind::Rig(RigKind::Mining),
            owner,
            state: MachineState::Loose,
        };
        let world = app.world_mut();
        let own = world.spawn(machine(Owner::Ship(Name::new("Own")))).id();
        let arenas = world.spawn(machine(Owner::Arena)).id();
        let rock = world.spawn(Asteroid).id();
        let other = world.spawn_empty().id();
        for (target, clamp, attach, reel) in [
            (own, Clamp::Open, true, 0.0),
            (arenas, Clamp::Open, false, 1.0),
            (other, Clamp::Open, false, 1.0),
            (rock, clamped(rock), false, 1.0),
        ] {
            app.world_mut().entity_mut(ship).insert(clamp);
            attach_beam(&mut app, ship, target);
            set_key(&mut app, KeyCode::KeyE, ButtonState::Pressed);
            assert_eq!(input(&app, ship).attach, attach);
            assert_eq!(input(&app, ship).reel, reel);
            set_key(&mut app, KeyCode::KeyE, ButtonState::Released);
        }
    }

    fn clamped(rock: Entity) -> Clamp {
        Clamp::Clamped {
            weld: kyper_sim::weld::Weld {
                base: rock,
                anchor: Vec2::ZERO,
                angle: 0.0,
            },
            strain_ticks: 0,
            drill: Drill::Idle,
        }
    }

    /// Q ends what the ship is at. Only a press that finds nothing to end reels out.
    #[test]
    fn q_lets_go_or_else_reels_out() {
        let (mut app, ship) = app_with_keyboard_player();
        let rock = app.world_mut().spawn(Asteroid).id();
        attach_beam(&mut app, ship, rock);
        app.world_mut().entity_mut(ship).insert(clamped(rock));
        let now = |app: &App| (input(app, ship).let_go, input(app, ship).reel);
        set_key(&mut app, KeyCode::KeyQ, ButtonState::Pressed);
        assert_eq!(now(&app), (true, 0.0));
        app.world_mut().entity_mut(ship).insert(Clamp::Open);
        app.update();
        assert_eq!(now(&app).1, 0.0, "free, the same press doesn't reel");
        set_key(&mut app, KeyCode::KeyQ, ButtonState::Released);
        set_key(&mut app, KeyCode::KeyQ, ButtonState::Pressed);
        assert_eq!(now(&app), (false, -1.0));
        set_key(&mut app, KeyCode::KeyQ, ButtonState::Released);

        let mut beam = app.world_mut().get_mut::<TractorBeam>(ship).unwrap();
        if let TractorBeam::Attached { pull, .. } = &mut *beam {
            *pull = BeamPull::Dock;
        }
        set_key(&mut app, KeyCode::KeyQ, ButtonState::Pressed);
        assert_eq!(now(&app), (true, 0.0), "docking");
    }

    /// With the overlay open, E takes and Q closes, and neither does anything to the ship until
    /// it is let go.
    #[test]
    fn e_and_q_work_the_overlay_and_nothing_else() {
        let (mut app, ship) = app_with_keyboard_player();
        let rock = app.world_mut().spawn(Asteroid).id();
        app.world_mut().entity_mut(ship).insert(clamped(rock));
        let flare = spawn_pickup(&mut app, ItemKind::Flare, 2.0);
        attach_beam(&mut app, ship, flare);
        set_key(&mut app, KeyCode::KeyI, ButtonState::Pressed);
        set_key(&mut app, KeyCode::KeyI, ButtonState::Released);
        assert!(overlay(&mut app).is_open());
        set_key(&mut app, KeyCode::KeyE, ButtonState::Pressed);
        let take = Some(InventoryAction::Take(flare));
        assert_eq!(input(&app, ship).inventory, take);
        assert_eq!(input(&app, ship).reel, 0.0);
        set_key(&mut app, KeyCode::KeyE, ButtonState::Released);

        set_key(&mut app, KeyCode::KeyQ, ButtonState::Pressed);
        assert!(!overlay(&mut app).is_open());
        for _ in 0..3 {
            assert!(!input(&app, ship).let_go);
            assert_eq!(input(&app, ship).reel, 0.0);
            app.update();
        }
        set_key(&mut app, KeyCode::KeyQ, ButtonState::Released);
        set_key(&mut app, KeyCode::KeyQ, ButtonState::Pressed);
        assert!(input(&app, ship).let_go, "a fresh press");
    }

    /// Back closes the item menu, though its button is still down, and does no more.
    #[test]
    fn q_closes_the_item_menu_and_nothing_else() {
        let (mut app, ship) = app_with_keyboard_player();
        give_rockets(&mut app, ship, 2);
        let rock = app.world_mut().spawn(Asteroid).id();
        app.world_mut().entity_mut(ship).insert(clamped(rock));
        let menu = |app: &mut App| {
            let world = app.world_mut();
            *world.query::<&ItemMenu>().single(world).unwrap()
        };
        set_key(&mut app, KeyCode::KeyR, ButtonState::Pressed);
        for _ in 0..3 {
            app.update();
        }
        assert!(menu(&mut app).is_open());
        set_key(&mut app, KeyCode::KeyQ, ButtonState::Pressed);
        for _ in 0..4 {
            assert!(!menu(&mut app).is_open());
            assert!(!input(&app, ship).let_go);
            app.update();
        }
        set_key(&mut app, KeyCode::KeyR, ButtonState::Released);
        assert_eq!(input(&app, ship).use_item, None);
        assert_eq!(menu(&mut app), ItemMenu::Closed);
    }

    /// A press of E takes one pickup; held, it neither attaches nor takes the next one.
    #[test]
    fn e_held_after_a_take_does_nothing_more() {
        let (mut app, ship) = app_with_keyboard_player();
        let first = spawn_pickup(&mut app, ItemKind::Flare, 2.0);
        let next = spawn_pickup(&mut app, ItemKind::Smoke, 3.0);
        attach_beam(&mut app, ship, first);
        set_key(&mut app, KeyCode::KeyE, ButtonState::Pressed);
        let take = |pickup| Some(InventoryAction::Take(pickup));
        assert_eq!(input(&app, ship).inventory, take(first));
        assert!(!input(&app, ship).attach);
        app.world_mut().despawn(first);
        let rock = app.world_mut().spawn(Asteroid).id();
        for target in [rock, next] {
            attach_beam(&mut app, ship, target);
            app.update();
            assert_eq!(input(&app, ship).inventory, None);
            assert!(!input(&app, ship).attach);
        }
        set_key(&mut app, KeyCode::KeyE, ButtonState::Released);
        set_key(&mut app, KeyCode::KeyE, ButtonState::Pressed);
        assert_eq!(input(&app, ship).inventory, take(next));
    }

    /// A take the sim refused can be pressed again.
    #[test]
    fn e_takes_the_same_pickup_again() {
        let (mut app, ship) = app_with_keyboard_player();
        let flare = spawn_pickup(&mut app, ItemKind::Flare, 2.0);
        attach_beam(&mut app, ship, flare);
        for _ in 0..2 {
            set_key(&mut app, KeyCode::KeyE, ButtonState::Pressed);
            assert_eq!(
                input(&app, ship).inventory,
                Some(InventoryAction::Take(flare))
            );
            set_key(&mut app, KeyCode::KeyE, ButtonState::Released);
            assert_eq!(input(&app, ship).inventory, None);
        }
    }

    /// A pickup on the beam is taken however long the rope, unless the hold has no room for
    /// it.
    #[test]
    fn e_takes_what_the_beam_holds_first() {
        let (mut app, ship) = app_with_keyboard_player();
        let towed = spawn_pickup(&mut app, ItemKind::Smoke, 10.0);
        attach_beam(&mut app, ship, towed);
        set_key(&mut app, KeyCode::KeyE, ButtonState::Pressed);
        assert_eq!(
            input(&app, ship).inventory,
            Some(InventoryAction::Take(towed))
        );
        assert!(!input(&app, ship).attach);
        set_key(&mut app, KeyCode::KeyE, ButtonState::Released);

        app.world_mut()
            .entity_mut(ship)
            .insert(Hold::with_capacity(0));
        set_key(&mut app, KeyCode::KeyE, ButtonState::Pressed);
        assert_eq!(input(&app, ship).inventory, None);
        assert_eq!(input(&app, ship).reel, 1.0, "all there is to do with it");
    }

    /// While the beam takes a pickup in, E takes neither it again nor one that is near.
    #[test]
    fn e_takes_nothing_while_the_beam_takes_a_pickup_in() {
        let (mut app, ship) = app_with_keyboard_player();
        spawn_pickup(&mut app, ItemKind::Flare, 2.0);
        let towed = spawn_pickup(&mut app, ItemKind::Smoke, 10.0);
        attach_beam(&mut app, ship, towed);
        let mut beam = app.world_mut().get_mut::<TractorBeam>(ship).unwrap();
        if let TractorBeam::Attached { pull, .. } = &mut *beam {
            *pull = BeamPull::TakeIn { until_tick: 100 };
        }
        set_key(&mut app, KeyCode::KeyE, ButtonState::Pressed);
        assert_eq!(input(&app, ship).inventory, None);
    }

    /// On a gamepad confirm takes what the beam holds, not what is nearer; held, it neither
    /// attaches nor takes another.
    #[test]
    fn confirm_takes_what_the_beam_holds_once_per_press_on_each_layout() {
        for layout in LAYOUTS {
            let (mut app, ship, gamepad) = app_with_layout(layout);
            app.insert_resource(TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(100),
            ));
            let confirm = layout.position(PadButton::Confirm);
            spawn_pickup(&mut app, ItemKind::Flare, 2.0);
            let towed = spawn_pickup(&mut app, ItemKind::Smoke, 10.0);
            attach_beam(&mut app, ship, towed);
            set_trigger(&mut app, gamepad, confirm, 1.0);
            let take = |pickup| Some(InventoryAction::Take(pickup));
            assert_eq!(input(&app, ship).inventory, take(towed), "{layout:?}");
            assert!(!input(&app, ship).attach, "{layout:?}");

            app.world_mut().despawn(towed);
            let rock = app.world_mut().spawn(Asteroid).id();
            let next = spawn_pickup(&mut app, ItemKind::Smoke, 10.0);
            for target in [rock, next] {
                attach_beam(&mut app, ship, target);
                assert_eq!(input(&app, ship).inventory, None, "{layout:?}");
                assert!(!input(&app, ship).attach, "{layout:?}");
            }
            set_trigger(&mut app, gamepad, confirm, 0.0);
            set_trigger(&mut app, gamepad, confirm, 1.0);
            assert_eq!(input(&app, ship).inventory, take(next), "{layout:?}");
        }
    }

    /// With a rock on the beam, nothing on it, or a pickup the hold has no room for, confirm
    /// attaches, though a pickup is near, and a pickup caught later in the press stays.
    #[test]
    fn confirm_attaches_with_nothing_to_take_on_the_beam() {
        let (mut app, ship) = app_with_player(connect_gamepad);
        let gamepad = only_gamepad(&mut app);
        spawn_pickup(&mut app, ItemKind::Flare, 2.0);
        let towed = spawn_pickup(&mut app, ItemKind::Smoke, 10.0);
        let rock = app.world_mut().spawn(Asteroid).id();
        let attaches = |app: &App| {
            assert_eq!(input(app, ship).inventory, None);
            input(app, ship).attach
        };
        set_trigger(&mut app, gamepad, GamepadButton::South, 1.0);
        assert!(attaches(&app), "nothing on the beam");
        set_trigger(&mut app, gamepad, GamepadButton::South, 0.0);

        attach_beam(&mut app, ship, rock);
        set_trigger(&mut app, gamepad, GamepadButton::South, 1.0);
        assert!(attaches(&app), "a rock");
        attach_beam(&mut app, ship, towed);
        assert!(attaches(&app), "the press goes on");
        set_trigger(&mut app, gamepad, GamepadButton::South, 0.0);

        app.world_mut()
            .entity_mut(ship)
            .insert(Hold::with_capacity(0));
        set_trigger(&mut app, gamepad, GamepadButton::South, 1.0);
        assert!(attaches(&app), "no room");
    }

    /// Reeling has buttons of its own: confirm held after a take doesn't stop the d-pad.
    #[test]
    fn the_gamepad_takes_and_reels_on_separate_buttons() {
        let (mut app, ship) = app_with_player(connect_gamepad);
        let gamepad = only_gamepad(&mut app);
        let towed = spawn_pickup(&mut app, ItemKind::Flare, 10.0);
        attach_beam(&mut app, ship, towed);
        set_trigger(&mut app, gamepad, GamepadButton::South, 1.0);
        assert_eq!(
            input(&app, ship).inventory,
            Some(InventoryAction::Take(towed))
        );
        set_trigger(&mut app, gamepad, GamepadButton::DPadUp, 1.0);
        assert_eq!(input(&app, ship).reel, 1.0);
    }

    /// The overlay's button opens it; then South takes the pickup on the beam, the only one
    /// listed, instead of drilling and the d-pad moves the focus instead of reeling, until the
    /// button closes it and South is released.
    #[test]
    fn the_open_overlay_takes_the_d_pad_and_south() {
        let (mut app, ship) = app_with_player(connect_gamepad);
        let gamepad = only_gamepad(&mut app);
        spawn_pickup(&mut app, ItemKind::Flare, 1.0);
        let towed = spawn_pickup(&mut app, ItemKind::Smoke, 2.0);
        attach_beam(&mut app, ship, towed);
        set_trigger(&mut app, gamepad, GamepadButton::Select, 1.0);
        set_trigger(&mut app, gamepad, GamepadButton::Select, 0.0);
        set_trigger(&mut app, gamepad, GamepadButton::DPadDown, 1.0);
        assert_eq!(input(&app, ship).reel, 0.0, "the d-pad moves the focus");
        set_trigger(&mut app, gamepad, GamepadButton::DPadDown, 0.0);
        set_trigger(&mut app, gamepad, GamepadButton::South, 1.0);
        assert!(!input(&app, ship).attach);
        assert_eq!(
            input(&app, ship).inventory,
            Some(InventoryAction::Take(towed)),
            "not the nearest: the one on the beam"
        );
        set_trigger(&mut app, gamepad, GamepadButton::Select, 1.0);
        assert!(
            !input(&app, ship).attach,
            "South still held from the overlay"
        );
        set_trigger(&mut app, gamepad, GamepadButton::South, 0.0);
        *app.world_mut().get_mut::<TractorBeam>(ship).unwrap() = TractorBeam::Idle;
        set_trigger(&mut app, gamepad, GamepadButton::South, 1.0);
        assert!(input(&app, ship).attach, "closed, South drills again");
    }

    /// Opened with the beam on something, the overlay keeps it on after the trigger is let
    /// go, until it closes.
    #[test]
    fn the_open_overlay_locks_an_attached_beam() {
        let (mut app, ship) = app_with_player(connect_gamepad);
        let gamepad = only_gamepad(&mut app);
        set_trigger(&mut app, gamepad, GamepadButton::LeftTrigger2, 1.0);
        let target = app.world_mut().spawn_empty().id();
        *app.world_mut().get_mut::<TractorBeam>(ship).unwrap() = TractorBeam::Attached {
            target,
            local_anchor: Vec2::ZERO,
            pull: BeamPull::Rope { length: 5.0 },
            tension: 0.0,
        };
        set_trigger(&mut app, gamepad, GamepadButton::Select, 1.0);
        set_trigger(&mut app, gamepad, GamepadButton::Select, 0.0);
        set_trigger(&mut app, gamepad, GamepadButton::LeftTrigger2, 0.0);
        assert!(input(&app, ship).beam, "locked while the overlay is open");
        set_trigger(&mut app, gamepad, GamepadButton::Select, 1.0);
        assert!(!input(&app, ship).beam, "closed, the beam lets go");
        set_trigger(&mut app, gamepad, GamepadButton::Select, 0.0);
        set_trigger(&mut app, gamepad, GamepadButton::Select, 1.0);
        assert!(input(&app, ship).beam, "locked again");
        set_trigger(&mut app, gamepad, GamepadButton::LeftTrigger2, 1.0);
        assert!(input(&app, ship).beam);
        set_trigger(&mut app, gamepad, GamepadButton::LeftTrigger2, 0.0);
        assert!(!input(&app, ship).beam && !overlay(&mut app).is_open());
    }

    fn attach_beam(app: &mut App, ship: Entity, target: Entity) {
        *app.world_mut().get_mut::<TractorBeam>(ship).unwrap() = TractorBeam::Attached {
            target,
            local_anchor: Vec2::ZERO,
            pull: BeamPull::Rope { length: 5.0 },
            tension: 0.0,
        };
        app.update();
    }

    fn spawn_satellite(app: &mut App, contents: Option<Loot>) -> Entity {
        app.world_mut()
            .spawn((
                Derelict {
                    kind: DerelictKind::Satellite,
                    spots: vec![SalvageSpot {
                        offset: Vec2::ZERO,
                        state: match contents {
                            None => SpotState::Sealed,
                            Some(_) => SpotState::Open,
                        },
                    }],
                },
                HatchContents(vec![contents.map(Stowage::from)]),
            ))
            .id()
    }

    fn overlay(app: &mut App) -> InventoryOverlay {
        *app.world_mut()
            .query::<&InventoryOverlay>()
            .single(app.world())
            .unwrap()
    }

    fn set_right_mouse(app: &mut App, down: bool) {
        app.world_mut().write_message(MouseButtonInput {
            button: MouseButton::Right,
            state: if down {
                ButtonState::Pressed
            } else {
                ButtonState::Released
            },
            window: Entity::PLACEHOLDER,
        });
        app.update();
    }

    /// Catching a derelict with something left opens the overlay on it and locks the beam;
    /// the next press and release closes it and lets go, without firing again.
    #[track_caller]
    fn catch_and_let_go(
        app: &mut App,
        ship: Entity,
        contents: Option<Loot>,
        set_beam: impl Fn(&mut App, bool),
    ) {
        // Something nearer to hand, which the focus passes over.
        app.world_mut()
            .spawn((Pickup::Item(ItemKind::Flare), GlobalTransform::default()));
        let derelict = spawn_satellite(app, contents);
        set_beam(app, true);
        attach_beam(app, ship, derelict);
        let InventoryOverlay::Open(open) = overlay(app) else {
            panic!("the catch opens the overlay");
        };
        assert_eq!(
            open.focus,
            Some(RowKey::Nearby(NearbyRow::Hatch {
                derelict,
                spot: 0,
                part: HatchPart::Loot,
            }))
        );
        set_beam(app, false);
        app.update();
        assert!(input(app, ship).beam && overlay(app).is_open());

        set_beam(app, true);
        assert!(input(app, ship).beam && overlay(app).is_open());
        set_beam(app, false);
        assert!(!input(app, ship).beam && !overlay(app).is_open());
        // The sim lets go a tick later: the same catch opens nothing again.
        app.update();
        assert!(!input(app, ship).beam && !overlay(app).is_open());

        *app.world_mut().get_mut::<TractorBeam>(ship).unwrap() = TractorBeam::Idle;
        app.update();
        set_beam(app, true);
        attach_beam(app, ship, derelict);
        assert!(overlay(app).is_open(), "a new catch opens it again");
    }

    #[test]
    fn a_gamepad_press_catches_a_derelict_and_the_next_lets_go() {
        let (mut app, ship) = app_with_player(connect_gamepad);
        let gamepad = only_gamepad(&mut app);
        catch_and_let_go(&mut app, ship, None, |app, down| {
            set_trigger(
                app,
                gamepad,
                GamepadButton::LeftTrigger2,
                down as i32 as f32,
            );
        });
    }

    #[test]
    fn a_right_click_catches_a_derelict_and_the_next_lets_go() {
        let (mut app, ship) = app_with_player(|_| InputDevice::KeyboardMouse);
        let left_open = Some(Loot::Item(ItemKind::RepairKit));
        catch_and_let_go(&mut app, ship, left_open, set_right_mouse);
    }

    /// An emptied derelict is towed like a rock: while the button is held, no overlay.
    #[test]
    fn an_empty_derelict_is_only_towed() {
        let (mut app, ship) = app_with_player(|_| InputDevice::KeyboardMouse);
        let derelict = spawn_satellite(&mut app, Some(Loot::Nothing));
        set_right_mouse(&mut app, true);
        attach_beam(&mut app, ship, derelict);
        assert!(input(&app, ship).beam && !overlay(&mut app).is_open());
        set_right_mouse(&mut app, false);
        assert!(!input(&app, ship).beam);
    }

    /// Closed with its own button, the overlay lets go of the derelict and stays closed.
    #[test]
    fn closing_the_overlay_lets_go_of_the_derelict() {
        let (mut app, ship) = app_with_player(|_| InputDevice::KeyboardMouse);
        let derelict = spawn_satellite(&mut app, None);
        set_right_mouse(&mut app, true);
        attach_beam(&mut app, ship, derelict);
        set_right_mouse(&mut app, false);
        set_key(&mut app, KeyCode::KeyI, ButtonState::Pressed);
        app.update();
        assert!(!input(&app, ship).beam && !overlay(&mut app).is_open());
    }

    /// When the beam snaps, the lock ends and the overlay stays; the beam button fires again.
    #[test]
    fn a_snapped_beam_ends_the_lock_and_leaves_the_overlay_open() {
        let (mut app, ship) = app_with_player(|_| InputDevice::KeyboardMouse);
        let derelict = spawn_satellite(&mut app, None);
        set_right_mouse(&mut app, true);
        attach_beam(&mut app, ship, derelict);
        set_right_mouse(&mut app, false);
        *app.world_mut().get_mut::<TractorBeam>(ship).unwrap() = TractorBeam::Broken;
        app.update();
        assert!(!input(&app, ship).beam && overlay(&mut app).is_open());
        set_right_mouse(&mut app, true);
        assert!(input(&app, ship).beam);
        set_right_mouse(&mut app, false);
        assert!(!input(&app, ship).beam && overlay(&mut app).is_open());
    }

    /// Nothing opens behind the in-match menu, nor for that catch once it closes.
    #[test]
    fn a_catch_behind_the_menu_opens_no_overlay() {
        let (mut app, ship) = app_with_player(|_| InputDevice::KeyboardMouse);
        let derelict = spawn_satellite(&mut app, None);
        set_right_mouse(&mut app, true);
        let controller = app
            .world_mut()
            .query_filtered::<Entity, With<PlayerController>>()
            .single(app.world())
            .unwrap();
        for gate in [ShipInputGate::Blocked, ShipInputGate::AwaitingRelease] {
            app.world_mut().entity_mut(controller).insert(gate);
            attach_beam(&mut app, ship, derelict);
            assert!(!input(&app, ship).beam && !overlay(&mut app).is_open());
        }
        set_right_mouse(&mut app, false);
        assert!(!overlay(&mut app).is_open());
    }

    /// A press stays with what it began on, wherever the cursor goes while it is held.
    #[test]
    fn a_press_belongs_to_where_it_began() {
        for (on_overlay, began) in [(false, ButtonPress::OnShip), (true, ButtonPress::OnOverlay)] {
            let mut press = ButtonPress::Up;
            press.step(true, on_overlay);
            press.step(true, !on_overlay);
            assert_eq!(press, began);
            press.step(false, on_overlay);
            assert_eq!(press, ButtonPress::Up);
        }
    }

    /// The 8BitDo Pro 2 sometimes comes to rest a little above zero after a release.
    #[test]
    fn trigger_resting_above_zero_stops_fire_and_beam() {
        let (mut app, ship) = app_with_player(connect_gamepad);
        let gamepad = app
            .world_mut()
            .query_filtered::<Entity, With<Gamepad>>()
            .single(app.world())
            .unwrap();
        set_trigger(&mut app, gamepad, GamepadButton::RightTrigger2, 1.0);
        set_trigger(&mut app, gamepad, GamepadButton::LeftTrigger2, 1.0);
        assert!(input(&app, ship).fire && input(&app, ship).beam);
        set_trigger(&mut app, gamepad, GamepadButton::RightTrigger2, 0.04);
        set_trigger(&mut app, gamepad, GamepadButton::LeftTrigger2, 0.05);
        assert!(!input(&app, ship).fire && !input(&app, ship).beam);
    }

    #[test]
    fn relative_steering_reads_the_axes_on_their_own() {
        // Mostly up on the stick: full throttle, no turn.
        let axes = independent_axes(Vec2::new(0.15, 0.98));
        assert_eq!(axes.x, 0.0);
        assert!(axes.y > 0.95, "{axes}");
        // W and D (a normalized diagonal): full throttle and full turn.
        let axes = independent_axes(Vec2::new(1.0, 1.0).normalize());
        assert!((axes - Vec2::ONE).length() < 1e-4, "{axes}");
        // D turns clockwise; C strafes right.
        let Steering::Relative { thrust, turn } =
            SteeringScheme::Relative.steering(Vec2::X, 1.0, PointHeading::FollowThrust)
        else {
            panic!("relative steering");
        };
        assert!(turn < -0.99 && thrust == Vec2::X, "{thrust} {turn}");
    }

    fn set_key(app: &mut App, key_code: KeyCode, state: ButtonState) {
        app.world_mut().write_message(KeyboardInput {
            key_code,
            logical_key: Key::Unidentified(NativeKey::Unidentified),
            state,
            text: None,
            repeat: false,
            window: Entity::PLACEHOLDER,
        });
        app.update();
    }

    fn set_left_stick(app: &mut App, gamepad: Entity, stick: Vec2) {
        for (axis, value) in [
            (GamepadAxis::LeftStickX, stick.x),
            (GamepadAxis::LeftStickY, stick.y),
        ] {
            app.world_mut()
                .write_message(RawGamepadEvent::Axis(RawGamepadAxisChangedEvent::new(
                    gamepad, axis, value,
                )));
        }
        app.update();
    }

    /// The thrust and turn of a ship steered with [`SteeringScheme::Relative`].
    #[track_caller]
    fn relative(app: &App, ship: Entity) -> (Vec2, f32) {
        match input(app, ship).steering {
            Steering::Relative { thrust, turn } => (thrust, turn),
            other => panic!("not relative steering: {other:?}"),
        }
    }

    /// Shift pressed and let go with D held: turning, strafing, turning again.
    #[test]
    fn shift_strafes_instead_of_turning() {
        use ButtonState::{Pressed, Released};
        let (mut app, ship) = app_with_player(|_| InputDevice::KeyboardMouse);
        set_key(&mut app, KeyCode::KeyD, Pressed);
        assert_eq!(relative(&app, ship), (Vec2::ZERO, -1.0));
        set_key(&mut app, KeyCode::ShiftLeft, Pressed);
        assert_eq!(relative(&app, ship), (Vec2::X, 0.0));
        // The strafe key adds nothing to a full strafe.
        set_key(&mut app, KeyCode::KeyC, Pressed);
        assert_eq!(relative(&app, ship), (Vec2::X, 0.0));
        // With thrust: the same diagonal (within a step on the wire), whichever keys strafe.
        set_key(&mut app, KeyCode::KeyW, Pressed);
        let diagonal = Vec2::ONE.normalize();
        let (thrust, turn) = relative(&app, ship);
        assert!(
            (thrust - diagonal).length() < 0.012 && turn == 0.0,
            "{thrust} {turn}"
        );
        set_key(&mut app, KeyCode::KeyC, Released);
        let (thrust, turn) = relative(&app, ship);
        assert!(
            (thrust - diagonal).length() < 0.012 && turn == 0.0,
            "{thrust} {turn}"
        );
        set_key(&mut app, KeyCode::KeyW, Released);
        // Opposite strafes cancel out.
        set_key(&mut app, KeyCode::KeyZ, Pressed);
        assert_eq!(relative(&app, ship), (Vec2::ZERO, 0.0));
        set_key(&mut app, KeyCode::KeyZ, Released);
        set_key(&mut app, KeyCode::ShiftLeft, Released);
        assert_eq!(relative(&app, ship), (Vec2::ZERO, -1.0));
        set_key(&mut app, KeyCode::KeyD, Released);
        assert_eq!(relative(&app, ship), (Vec2::ZERO, 0.0));
    }

    /// The inventory overlay takes East, but not Shift: opening it mid-strafe turns nothing.
    #[test]
    fn shift_strafes_on_with_the_overlay_open() {
        use ButtonState::Pressed;
        let (mut app, ship) = app_with_player(|_| InputDevice::KeyboardMouse);
        set_key(&mut app, KeyCode::ShiftLeft, Pressed);
        set_key(&mut app, KeyCode::KeyA, Pressed);
        set_key(&mut app, KeyCode::KeyI, Pressed);
        let overlay = app
            .world_mut()
            .query::<&InventoryOverlay>()
            .single(app.world())
            .unwrap();
        assert!(overlay.is_open());
        assert_eq!(relative(&app, ship), (Vec2::NEG_X, 0.0));
    }

    /// With East held, the stick is one direction to push in: no dead zone per axis bends a
    /// shallow diagonal, and half a push is half the thrust.
    #[test]
    fn east_makes_the_stick_translate() {
        let (mut app, ship) = app_with_player(connect_gamepad);
        app.insert_resource(SteeringByDevice {
            keyboard_mouse: SteeringScheme::Relative,
            gamepad: SteeringScheme::Relative,
        });
        let gamepad = only_gamepad(&mut app);
        let shallow = Vec2::new(0.95, 0.15);
        set_left_stick(&mut app, gamepad, shallow);
        let (thrust, turn) = relative(&app, ship);
        assert!(thrust == Vec2::ZERO && turn < -0.9, "{thrust} {turn}");
        set_trigger(&mut app, gamepad, GamepadButton::East, 1.0);
        let (thrust, turn) = relative(&app, ship);
        assert_eq!(turn, 0.0);
        assert!(thrust.angle_to(shallow).abs() < 0.05, "{thrust}");
        set_left_stick(&mut app, gamepad, Vec2::splat(0.4));
        let (thrust, _) = relative(&app, ship);
        assert!((0.3..0.7).contains(&thrust.length()), "{thrust}");
        set_left_stick(&mut app, gamepad, shallow);
        set_trigger(&mut app, gamepad, GamepadButton::East, 0.0);
        let (thrust, turn) = relative(&app, ship);
        assert!(thrust == Vec2::ZERO && turn < -0.9, "{thrust} {turn}");
    }

    /// Split-screen with the defaults: the keyboard player rotates, the gamepad player
    /// flies twin-stick.
    #[test]
    fn each_player_steers_by_the_scheme_of_their_device() {
        let (mut app, keyboard_ship) = app_with_player(|_| InputDevice::KeyboardMouse);
        let device = connect_gamepad(&mut app);
        let gamepad_ship = spawn_player(&mut app, device);
        let gamepad = only_gamepad(&mut app);
        set_key(&mut app, KeyCode::KeyD, ButtonState::Pressed);
        set_left_stick(&mut app, gamepad, Vec2::X);
        assert_eq!(relative(&app, keyboard_ship), (Vec2::ZERO, -1.0));
        assert_eq!(
            input(&app, gamepad_ship).steering,
            Steering::Absolute { thrust: Vec2::X }
        );
        // Changing one leaves the other alone.
        app.world_mut().resource_mut::<SteeringByDevice>().gamepad = SteeringScheme::Relative;
        app.update();
        assert_eq!(relative(&app, keyboard_ship), (Vec2::ZERO, -1.0));
        assert_eq!(relative(&app, gamepad_ship), (Vec2::ZERO, -1.0));
    }

    /// A button held when the menu closes (or the match starts) stays off until released.
    #[test]
    fn held_buttons_wait_for_release() {
        let (mut app, ship) = app_with_player(|_| InputDevice::KeyboardMouse);
        let window = Entity::PLACEHOLDER;
        let click = |app: &mut App, state| {
            app.world_mut().write_message(MouseButtonInput {
                button: MouseButton::Left,
                state,
                window,
            });
            app.update();
        };
        click(&mut app, ButtonState::Pressed);
        assert!(input(&app, ship).fire);
        let controller = app
            .world_mut()
            .query_filtered::<Entity, With<PlayerController>>()
            .single(app.world())
            .unwrap();
        app.world_mut()
            .entity_mut(controller)
            .insert(ShipInputGate::Blocked);
        app.update();
        assert!(!input(&app, ship).fire);
        app.world_mut()
            .entity_mut(controller)
            .insert(ShipInputGate::AwaitingRelease);
        app.update();
        assert!(
            !input(&app, ship).fire,
            "the click held through the menu doesn't fire"
        );
        click(&mut app, ButtonState::Released);
        click(&mut app, ButtonState::Pressed);
        assert!(input(&app, ship).fire);
    }

    #[test]
    fn losing_focus_releases_mouse_buttons() {
        let (mut app, ship) = app_with_player(|_| InputDevice::KeyboardMouse);
        let window = Entity::PLACEHOLDER;
        for button in [MouseButton::Left, MouseButton::Right] {
            app.world_mut().write_message(MouseButtonInput {
                button,
                state: ButtonState::Pressed,
                window,
            });
        }
        app.update();
        assert!(input(&app, ship).fire && input(&app, ship).beam);
        app.world_mut().write_message(KeyboardFocusLost);
        app.update();
        assert!(!input(&app, ship).fire && !input(&app, ship).beam);
    }

    /// One player's ship in a running match, whose device can be taken over.
    fn app_with_takeover() -> (App, Entity, Entity) {
        let mut app = unfinished_app();
        app.add_plugins((bevy::state::app::StatesPlugin, device_takeover::plugin))
            .insert_state(crate::GameState::Match);
        app.finish();
        let ship = spawn_player(&mut app, InputDevice::KeyboardMouse);
        connect_gamepad(&mut app);
        app.update();
        let gamepad = only_gamepad(&mut app);
        (app, ship, gamepad)
    }

    fn set_left_mouse(app: &mut App, state: ButtonState) {
        app.world_mut().write_message(MouseButtonInput {
            button: MouseButton::Left,
            state,
            window: Entity::PLACEHOLDER,
        });
        app.update();
    }

    /// Taking over lets go of what the old device held, and the press that takes over doesn't
    /// fire. The new device steers straight away, with its own scheme.
    #[test]
    fn taking_over_in_a_match_leaves_no_button_stuck() {
        let (mut app, ship, gamepad) = app_with_takeover();
        set_key(&mut app, KeyCode::KeyW, ButtonState::Pressed);
        set_left_mouse(&mut app, ButtonState::Pressed);
        assert!(input(&app, ship).fire);

        set_trigger(&mut app, gamepad, GamepadButton::RightTrigger2, 1.0);
        assert!(!input(&app, ship).fire);
        set_left_stick(&mut app, gamepad, Vec2::X);
        let thrust = Vec2::X;
        assert_eq!(input(&app, ship).steering, Steering::Absolute { thrust });
        set_trigger(&mut app, gamepad, GamepadButton::RightTrigger2, 0.0);
        assert!(!input(&app, ship).fire, "the mouse still held");
        set_trigger(&mut app, gamepad, GamepadButton::RightTrigger2, 1.0);
        assert!(input(&app, ship).fire);

        // Back, with W and the mouse held all along: another key of the keyboard's.
        set_key(&mut app, KeyCode::KeyD, ButtonState::Pressed);
        assert!(!input(&app, ship).fire, "neither the trigger nor the mouse");
        let (thrust, turn) = relative(&app, ship);
        assert!(thrust.y > 0.5 && turn < -0.5, "{thrust} {turn}");
        set_left_mouse(&mut app, ButtonState::Released);
        set_left_mouse(&mut app, ButtonState::Pressed);
        assert!(input(&app, ship).fire);
    }

    /// The overlay stays open and the beam it locked holds, also if the beam button took over;
    /// the button that opens the overlay doesn't close it as it takes over.
    #[test]
    fn taking_over_keeps_the_overlay_and_its_beam() {
        for button in [
            GamepadButton::LeftTrigger2,
            GamepadButton::Select,
            GamepadButton::East,
        ] {
            let (mut app, ship, gamepad) = app_with_takeover();
            let derelict = spawn_satellite(&mut app, None);
            set_right_mouse(&mut app, true);
            attach_beam(&mut app, ship, derelict);
            for value in [1.0, 0.0] {
                set_trigger(&mut app, gamepad, button, value);
                app.update();
                assert!(overlay(&mut app).is_open(), "{button:?} {value}");
                assert!(input(&app, ship).beam, "{button:?} {value}");
            }
            set_trigger(&mut app, gamepad, button, 1.0);
            set_trigger(&mut app, gamepad, button, 0.0);
            assert!(!overlay(&mut app).is_open(), "{button:?} again");
        }
    }

    /// Every key the game is played with can take over.
    #[test]
    fn every_bound_key_takes_over() {
        let mut app = unfinished_app();
        app.add_input_context::<crate::ui::MenuController>();
        app.finish();
        spawn_player(&mut app, InputDevice::KeyboardMouse);
        let world = app.world_mut();
        crate::ui::spawn_menu_controller(
            &mut world.commands(),
            InputDevice::KeyboardMouse,
            ButtonLayout::Xbox,
        );
        world.flush();
        let keys: Vec<KeyCode> = world
            .query::<&Binding>()
            .iter(world)
            .filter_map(|binding| match *binding {
                Binding::Keyboard { key, .. } => Some(key),
                _ => None,
            })
            .collect();
        // One of the ship's, one of the menus'.
        for key in [KeyCode::KeyW, KeyCode::Enter] {
            assert!(keys.contains(&key), "{key:?} is bound: {keys:?}");
        }
        let controls = SavedControls::default();
        for key in keys {
            assert!(device_takeover::takes_over(&controls, key), "{key:?}");
        }
    }

    fn assign(app: &mut App, set: BindingSet, action: ShipAction, input: BoundInput) {
        app.world_mut()
            .resource_mut::<SavedControls>()
            .assign(set, action, input)
            .unwrap();
        app.update();
    }

    /// The key held while its action changes doesn't fire until it is pressed again.
    #[test]
    fn a_changed_binding_works_at_once_but_not_for_what_is_held() {
        let (mut app, ship, _) = app_with_takeover();
        set_key(&mut app, KeyCode::Space, ButtonState::Pressed);
        assert!(input(&app, ship).brake);
        let space = BoundInput::Key(KeyCode::Space);
        assign(&mut app, BindingSet::KeyboardMouse, ShipAction::Fire, space);
        app.update();
        assert!(!input(&app, ship).fire && !input(&app, ship).brake);
        set_key(&mut app, KeyCode::Space, ButtonState::Released);
        set_key(&mut app, KeyCode::Space, ButtonState::Pressed);
        assert!(input(&app, ship).fire && !input(&app, ship).brake);
        set_key(&mut app, KeyCode::Space, ButtonState::Released);
        set_left_mouse(&mut app, ButtonState::Pressed);
        assert!(input(&app, ship).brake && !input(&app, ship).fire);
    }

    #[test]
    fn a_thrust_key_can_change() {
        let (mut app, ship, _) = app_with_takeover();
        let up = BoundInput::Key(KeyCode::KeyT);
        assign(
            &mut app,
            BindingSet::KeyboardMouse,
            ShipAction::ThrustUp,
            up,
        );
        set_key(&mut app, KeyCode::KeyW, ButtonState::Pressed);
        assert_eq!(relative(&app, ship).0, Vec2::ZERO);
        set_key(&mut app, KeyCode::KeyT, ButtonState::Pressed);
        assert!(relative(&app, ship).0.y > 0.5);
    }

    const XBOX: BindingSet = BindingSet::Gamepad(ButtonLayout::Xbox);

    /// A trigger that rests above zero does nothing, whatever it is for.
    #[test]
    fn a_trigger_keeps_its_threshold_with_another_action() {
        let (mut app, ship, gamepad) = app_with_layout(ButtonLayout::Xbox);
        let trigger = GamepadButton::RightTrigger2;
        assign(&mut app, XBOX, ShipAction::Brake, BoundInput::Pad(trigger));
        for (value, brakes) in [(0.04, false), (0.4, false), (0.6, true), (0.04, false)] {
            set_trigger(&mut app, gamepad, trigger, value);
            assert_eq!(input(&app, ship).brake, brakes, "{value}");
        }
    }

    /// Firing with confirm: while the overlay is open, it is the overlay's, and what is held as
    /// it closes doesn't fire.
    #[test]
    fn the_overlay_takes_confirm_from_the_ship() {
        let (mut app, ship, gamepad) = app_with_layout(ButtonLayout::Xbox);
        let south = GamepadButton::South;
        assign(&mut app, XBOX, ShipAction::Fire, BoundInput::Pad(south));
        set_trigger(&mut app, gamepad, south, 1.0);
        assert!(input(&app, ship).fire);
        set_trigger(&mut app, gamepad, south, 0.0);
        for value in [1.0, 0.0] {
            set_trigger(&mut app, gamepad, GamepadButton::Select, value);
        }
        set_trigger(&mut app, gamepad, south, 1.0);
        assert!(!input(&app, ship).fire);
        for value in [1.0, 0.0] {
            set_trigger(&mut app, gamepad, GamepadButton::East, value);
        }
        assert!(!overlay(&mut app).is_open());
        assert!(!input(&app, ship).fire, "still held");
        set_trigger(&mut app, gamepad, south, 0.0);
        set_trigger(&mut app, gamepad, south, 1.0);
        assert!(input(&app, ship).fire);
    }

    /// `KYPER_HOLD` holds actions, not keys.
    #[test]
    fn held_input_does_not_depend_on_the_bindings() {
        let (mut app, ship, _) = app_with_takeover();
        let brake = BoundInput::Key(KeyCode::KeyB);
        assign(
            &mut app,
            BindingSet::KeyboardMouse,
            ShipAction::Brake,
            brake,
        );
        let controller = app
            .world_mut()
            .query_filtered::<Entity, With<PlayerController>>()
            .single(app.world())
            .unwrap();
        app.world_mut().entity_mut(controller).insert(HeldInput {
            presses: vec!["brake".parse().unwrap()],
            ..default()
        });
        app.update();
        app.update();
        assert!(input(&app, ship).brake);
    }

    /// A click that began on the overlay is not the ship's, whatever the button is bound to.
    #[test]
    fn clicks_on_the_overlay_are_told_from_the_ships() {
        let mut mouse = ButtonInput::default();
        mouse.press(MouseButton::Left);
        let mut presses = MousePresses::default();
        presses.step(&mouse, true);
        presses.step(&mouse, false);
        let on_overlay = |input| presses.on_overlay(Some(input));
        assert!(on_overlay(BoundInput::Mouse(MouseButton::Left)));
        assert!(!on_overlay(BoundInput::Mouse(MouseButton::Right)));
        assert!(!on_overlay(BoundInput::Key(KeyCode::Space)));
    }

    const LAYOUTS: [ButtonLayout; 3] = [
        ButtonLayout::Xbox,
        ButtonLayout::Nintendo,
        ButtonLayout::PlayStation,
    ];

    fn choose_layout(app: &mut App, gamepad: Entity, layout: ButtonLayout) {
        app.world_mut()
            .entity_mut(gamepad)
            .insert(LayoutChoice::Chosen(layout));
        app.update();
    }

    /// A pad's player in a running match, steering by [`SteeringScheme::Relative`].
    fn app_with_layout(layout: ButtonLayout) -> (App, Entity, Entity) {
        let (mut app, ship, gamepad) = app_with_takeover();
        app.world_mut().resource_mut::<SteeringByDevice>().gamepad = SteeringScheme::Relative;
        choose_layout(&mut app, gamepad, layout);
        for value in [1.0, 0.0] {
            set_trigger(&mut app, gamepad, GamepadButton::Mode, value);
        }
        app.update();
        (app, ship, gamepad)
    }

    /// Whether the ship attaches, and whether it holds its heading while the stick is right.
    fn attaches_and_holds(app: &App, ship: Entity) -> (bool, bool) {
        let (_, turn) = relative(app, ship);
        (input(app, ship).attach, turn == 0.0)
    }

    #[test]
    fn confirm_attaches_and_cancel_holds_the_heading_on_each_layout() {
        for layout in LAYOUTS {
            let (mut app, ship, gamepad) = app_with_layout(layout);
            set_left_stick(&mut app, gamepad, Vec2::X);
            for (button, expected) in [
                (PadButton::Confirm, (true, false)),
                (PadButton::Cancel, (false, true)),
            ] {
                let button = layout.position(button);
                set_trigger(&mut app, gamepad, button, 1.0);
                assert_eq!(attaches_and_holds(&app, ship), expected, "{layout:?}");
                set_trigger(&mut app, gamepad, button, 0.0);
                assert_eq!(attaches_and_holds(&app, ship), (false, false), "{layout:?}");
            }
        }
    }

    /// With something to let go of, cancel lets go and doesn't hold the heading too, also once
    /// the ship is free; a press before that goes on holding it.
    #[test]
    fn cancel_lets_go_or_else_holds_the_heading() {
        for layout in LAYOUTS {
            let (mut app, ship, gamepad) = app_with_layout(layout);
            let rock = app.world_mut().spawn(Asteroid).id();
            let cancel = layout.position(PadButton::Cancel);
            set_left_stick(&mut app, gamepad, Vec2::X);
            let now = |app: &App| (input(app, ship).let_go, attaches_and_holds(app, ship).1);

            app.world_mut().entity_mut(ship).insert(clamped(rock));
            set_trigger(&mut app, gamepad, cancel, 1.0);
            assert_eq!(now(&app), (true, false), "{layout:?}");
            app.world_mut().entity_mut(ship).insert(Clamp::Open);
            app.update();
            assert!(!now(&app).1, "{layout:?}");
            set_trigger(&mut app, gamepad, cancel, 0.0);

            set_trigger(&mut app, gamepad, cancel, 1.0);
            assert_eq!(now(&app), (false, true), "{layout:?}");
            app.world_mut().entity_mut(ship).insert(clamped(rock));
            app.update();
            assert_eq!(now(&app), (false, true), "{layout:?}");
        }
    }

    #[test]
    fn confirm_and_cancel_act_in_the_overlay_on_each_layout() {
        for layout in LAYOUTS {
            let (mut app, ship, gamepad) = app_with_layout(layout);
            let flare = app
                .world_mut()
                .spawn((Pickup::Item(ItemKind::Flare), GlobalTransform::default()))
                .id();
            attach_beam(&mut app, ship, flare);
            set_trigger(&mut app, gamepad, GamepadButton::Select, 1.0);
            set_trigger(&mut app, gamepad, GamepadButton::Select, 0.0);
            let confirm = layout.position(PadButton::Confirm);
            set_trigger(&mut app, gamepad, confirm, 1.0);
            let take = Some(InventoryAction::Take(flare));
            assert_eq!(input(&app, ship).inventory, take, "{layout:?}");
            assert!(overlay(&mut app).is_open(), "{layout:?}");
            set_trigger(&mut app, gamepad, confirm, 0.0);
            let cancel = layout.position(PadButton::Cancel);
            set_trigger(&mut app, gamepad, cancel, 1.0);
            assert!(!overlay(&mut app).is_open(), "{layout:?}");
        }
    }

    /// South held while its meaning changes neither attaches nor holds the heading until it
    /// is pressed again.
    #[test]
    fn changing_the_layout_waits_for_the_release_of_what_is_held() {
        let (mut app, ship, gamepad) = app_with_layout(ButtonLayout::Nintendo);
        let south = GamepadButton::South;
        set_trigger(&mut app, gamepad, south, 1.0);
        choose_layout(&mut app, gamepad, ButtonLayout::Xbox);
        app.update();
        assert!(!input(&app, ship).attach, "held through the change");
        set_trigger(&mut app, gamepad, south, 0.0);
        assert!(!input(&app, ship).attach);
        set_trigger(&mut app, gamepad, south, 1.0);
        assert!(input(&app, ship).attach);
    }

    /// The second player's gamepad comes back as a new entity in a match.
    #[test]
    fn a_reconnected_gamepad_flies_its_players_ship() {
        let (mut app, ship, lost) = app_with_takeover();
        app.world_mut()
            .resource_mut::<Roster>()
            .add_second(InputDevice::Gamepad(lost));
        let gamepad_ship = spawn_player(&mut app, InputDevice::Gamepad(lost));
        set_left_stick(&mut app, lost, Vec2::X);
        let thrust = |app: &App, ship| match input(app, ship).steering {
            Steering::Absolute { thrust } => thrust,
            steering => panic!("{steering:?}"),
        };
        assert_eq!(thrust(&app, gamepad_ship), Vec2::X);

        app.world_mut().write_message(GamepadConnectionEvent::new(
            lost,
            GamepadConnection::Disconnected,
        ));
        app.update();
        app.update();
        assert_eq!(thrust(&app, gamepad_ship), Vec2::ZERO);

        let InputDevice::Gamepad(returned) = connect_gamepad(&mut app) else {
            unreachable!()
        };
        app.update();
        let trigger = GamepadButton::RightTrigger2;
        set_trigger(&mut app, returned, trigger, 1.0);
        assert!(!input(&app, gamepad_ship).fire, "it only takes over");
        set_left_stick(&mut app, returned, Vec2::Y);
        assert_eq!(thrust(&app, gamepad_ship), Vec2::Y);
        set_trigger(&mut app, returned, trigger, 0.0);
        set_trigger(&mut app, returned, trigger, 1.0);
        assert!(input(&app, gamepad_ship).fire);
        assert!(!input(&app, ship).fire, "the keyboard player's");
    }

    /// In split-screen the one's choice leaves the other's buttons alone.
    #[test]
    fn two_pads_can_differ() {
        let (mut app, ship, gamepad) = app_with_takeover();
        let InputDevice::Gamepad(other) = connect_gamepad(&mut app) else {
            unreachable!()
        };
        app.update();
        let mut roster = Roster::default();
        roster.take_over(InputDevice::Gamepad(gamepad));
        roster.add_second(InputDevice::Gamepad(other));
        // The first player's controller is on their pad before the second one joins.
        set_trigger(&mut app, gamepad, GamepadButton::South, 1.0);
        set_trigger(&mut app, gamepad, GamepadButton::South, 0.0);
        app.insert_resource(roster);
        let other_ship = spawn_player(&mut app, InputDevice::Gamepad(other));
        choose_layout(&mut app, gamepad, ButtonLayout::Nintendo);
        for pad in [gamepad, other] {
            set_trigger(&mut app, pad, GamepadButton::South, 1.0);
        }
        assert!(!input(&app, ship).attach, "B on the first player's pad");
        assert!(input(&app, other_ship).attach, "A on the second player's");
    }
}
