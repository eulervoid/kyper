//! Which input each of the ship's actions has: the defaults per device ([`ShipAction`]), what
//! the players changed ([`SavedControls`]), and the file that keeps it between runs.
//!
//! The ship's actions are bound from here (`input`) and prompts name their inputs from here
//! (`button_labels`), so a changed one is right everywhere. Fixed, and not in the table: the
//! sticks, aiming with the mouse and clicking on the inventory overlay, Start and Escape, and
//! confirm and cancel in the menus and in the overlay. On the keyboard the overlay also listens
//! to the keys of [`ShipAction::Interact`] and [`ShipAction::Back`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_enhanced_input::prelude::Binding;
use kyper_profile::{SaveFileError, controls_path, load_or_default, save};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::button_labels::{
    ButtonCap, ButtonLayout, ButtonLayouts, LayoutChoice, MouseCap, PadButton,
};
use crate::match_menu::{MENU_BUTTON, MENU_KEY};
use crate::roster::InputDevice;
use crate::ui;

pub fn plugin(app: &mut App) {
    app.insert_resource(SavedControls::load())
        .add_systems(
            PreUpdate,
            // A test run's type goes first (`debug`).
            restore_controller_types
                .run_if(|| std::env::var_os("KYPER_CONTROLLER").is_none())
                .after(bevy::input::InputSystems),
        )
        .add_systems(
            Last,
            save_controls
                .run_if(resource_changed::<SavedControls>)
                .run_if(not(resource_added::<SavedControls>)),
        );
}

/// An action of the ship, or of its inventory overlay, whose input can be changed. The file
/// has them by these names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ShipAction {
    /// The four thrust keys, on the keyboard only.
    ThrustUp,
    ThrustLeft,
    ThrustDown,
    ThrustRight,
    /// Strafing has no gamepad buttons (PLAN §11.6).
    StrafeLeft,
    StrafeRight,
    HoldHeading,
    Fire,
    Beam,
    /// Reeling has buttons of its own on gamepads only: on the keyboard, [`Self::Interact`] reels
    /// in and [`Self::Back`] out.
    ReelIn,
    ReelOut,
    Brake,
    /// Starts what there is to do with what the beam holds: takes it, clamps onto it, docks with
    /// it, packs it up. Never ends anything.
    Interact,
    /// Lets go of the rock or transport that the ship is attached to, or on its way to.
    Back,
    Beacon,
    ItemButton,
    SwapWeapon,
    ToggleLights,
    ToggleInventory,
    /// Move the overlay's focus.
    InventoryUp,
    InventoryLeft,
    InventoryDown,
    InventoryRight,
    InventoryThrow,
}

/// When an action does something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Situation {
    /// In flight, but not while the inventory overlay is open.
    OverlayClosed,
    /// In flight, whether the overlay is open or not.
    Always,
    /// Only while the overlay is open.
    OverlayOpen,
}

impl ShipAction {
    /// In the order they are declared in, so an action's place is its number.
    pub const ALL: [ShipAction; 24] = [
        ShipAction::ThrustUp,
        ShipAction::ThrustLeft,
        ShipAction::ThrustDown,
        ShipAction::ThrustRight,
        ShipAction::StrafeLeft,
        ShipAction::StrafeRight,
        ShipAction::HoldHeading,
        ShipAction::Fire,
        ShipAction::Beam,
        ShipAction::ReelIn,
        ShipAction::ReelOut,
        ShipAction::Brake,
        ShipAction::Interact,
        ShipAction::Back,
        ShipAction::Beacon,
        ShipAction::ItemButton,
        ShipAction::SwapWeapon,
        ShipAction::ToggleLights,
        ShipAction::ToggleInventory,
        ShipAction::InventoryUp,
        ShipAction::InventoryLeft,
        ShipAction::InventoryDown,
        ShipAction::InventoryRight,
        ShipAction::InventoryThrow,
    ];

    /// The input on keyboard and mouse, and the button on a gamepad, where it has one.
    fn defaults(self) -> (Option<BoundInput>, Option<PadButton>) {
        let key = |key| Some(BoundInput::Key(key));
        let mouse = |button| Some(BoundInput::Mouse(button));
        let at = |button| Some(PadButton::At(button));
        match self {
            ShipAction::ThrustUp => (key(KeyCode::KeyW), None),
            ShipAction::ThrustLeft => (key(KeyCode::KeyA), None),
            ShipAction::ThrustDown => (key(KeyCode::KeyS), None),
            ShipAction::ThrustRight => (key(KeyCode::KeyD), None),
            ShipAction::StrafeLeft => (key(KeyCode::KeyZ), None),
            ShipAction::StrafeRight => (key(KeyCode::KeyC), None),
            // Shares cancel with going back ([`ShipBindings::gives_way`]).
            ShipAction::HoldHeading => (key(KeyCode::ShiftLeft), Some(PadButton::Cancel)),
            ShipAction::Fire => (mouse(MouseButton::Left), at(GamepadButton::RightTrigger2)),
            ShipAction::Beam => (mouse(MouseButton::Right), at(GamepadButton::LeftTrigger2)),
            ShipAction::ReelIn => (None, at(GamepadButton::DPadUp)),
            ShipAction::ReelOut => (None, at(GamepadButton::DPadDown)),
            ShipAction::Brake => (key(KeyCode::Space), at(GamepadButton::LeftThumb)),
            ShipAction::Interact => (key(ui::INTERACT_KEY), Some(PadButton::Confirm)),
            ShipAction::Back => (key(ui::BACK_KEY), Some(PadButton::Cancel)),
            ShipAction::Beacon => (key(KeyCode::KeyX), at(GamepadButton::West)),
            ShipAction::ItemButton => (key(KeyCode::KeyR), at(GamepadButton::RightTrigger)),
            ShipAction::SwapWeapon => (key(KeyCode::Tab), at(GamepadButton::North)),
            ShipAction::ToggleLights => (key(KeyCode::KeyL), at(GamepadButton::RightThumb)),
            ShipAction::ToggleInventory => (key(KeyCode::KeyI), at(GamepadButton::Select)),
            ShipAction::InventoryUp => (key(KeyCode::ArrowUp), at(GamepadButton::DPadUp)),
            ShipAction::InventoryLeft => (key(KeyCode::ArrowLeft), at(GamepadButton::DPadLeft)),
            ShipAction::InventoryDown => (key(KeyCode::ArrowDown), at(GamepadButton::DPadDown)),
            ShipAction::InventoryRight => (key(KeyCode::ArrowRight), at(GamepadButton::DPadRight)),
            ShipAction::InventoryThrow => (key(KeyCode::Backspace), at(GamepadButton::West)),
        }
    }

    fn situation(self) -> Situation {
        match self {
            ShipAction::ReelIn
            | ShipAction::ReelOut
            | ShipAction::Interact
            | ShipAction::Back
            | ShipAction::Beacon
            | ShipAction::SwapWeapon => Situation::OverlayClosed,
            ShipAction::ThrustUp
            | ShipAction::ThrustLeft
            | ShipAction::ThrustDown
            | ShipAction::ThrustRight
            | ShipAction::StrafeLeft
            | ShipAction::StrafeRight
            | ShipAction::HoldHeading
            | ShipAction::Fire
            | ShipAction::Beam
            | ShipAction::Brake
            | ShipAction::ItemButton
            | ShipAction::ToggleLights
            | ShipAction::ToggleInventory => Situation::Always,
            ShipAction::InventoryUp
            | ShipAction::InventoryLeft
            | ShipAction::InventoryDown
            | ShipAction::InventoryRight
            | ShipAction::InventoryThrow => Situation::OverlayOpen,
        }
    }

    /// Whether it does something only while the inventory overlay is open.
    pub fn is_overlays(self) -> bool {
        self.situation() == Situation::OverlayOpen
    }

    fn is_steering(self) -> bool {
        matches!(
            self,
            ShipAction::ThrustUp
                | ShipAction::ThrustLeft
                | ShipAction::ThrustDown
                | ShipAction::ThrustRight
                | ShipAction::StrafeLeft
                | ShipAction::StrafeRight
        )
    }
}

/// A key or button an action is bound to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BoundInput {
    Key(KeyCode),
    Mouse(MouseButton),
    Pad(GamepadButton),
}

impl BoundInput {
    /// How prompts draw it; a button as on a controller of this `layout`.
    pub fn cap(self, layout: ButtonLayout) -> ButtonCap {
        match self {
            BoundInput::Key(key) => ButtonCap::Key(key),
            BoundInput::Mouse(button) => ButtonCap::Mouse(MouseCap::Button(button)),
            BoundInput::Pad(button) => layout.cap(button),
        }
    }
}

impl From<BoundInput> for Binding {
    fn from(input: BoundInput) -> Self {
        match input {
            BoundInput::Key(key) => key.into(),
            BoundInput::Mouse(button) => button.into(),
            BoundInput::Pad(button) => button.into(),
        }
    }
}

/// What has inputs of its own for the ship's actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingSet {
    KeyboardMouse,
    /// Every gamepad of this type.
    Gamepad(ButtonLayout),
}

/// Which buttons of a device reel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reeling {
    /// Interacting reels in, going back reels out.
    WithInteractAndBack,
    OnItsOwnButtons,
}

/// Why an action can't have an input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignError {
    /// The action, or the input, isn't on this device.
    NotOnDevice,
    /// The input is fixed to something that this action (or the one it would swap with) can't
    /// go together with.
    Reserved,
}

/// The input of every action on one kind of device. On a player's controller, those its actions
/// are bound to.
///
/// No input does two things at once: two actions of the ship never have the same one, nor two of
/// the overlay. An action of the ship may have one that the overlay
/// has too: the overlay takes it while it is open ([`Self::overlay_takes`]). And on a gamepad
/// holding the heading may share its button with going back ([`Self::gives_way`]).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShipBindings {
    set: BindingSet,
    /// By the action's place in [`ShipAction::ALL`]; `None` if it isn't on this device.
    inputs: [Option<BoundInput>; ShipAction::ALL.len()],
}

impl ShipBindings {
    pub fn defaults(set: BindingSet) -> Self {
        let inputs = ShipAction::ALL.map(|action| {
            let (key, button) = action.defaults();
            match set {
                BindingSet::KeyboardMouse => key,
                BindingSet::Gamepad(layout) => {
                    button.map(|button| BoundInput::Pad(layout.position(button)))
                }
            }
        });
        Self { set, inputs }
    }

    /// The defaults with the `changes` of a file, without those that can't be.
    fn with_changes(set: BindingSet, changes: &[(ShipAction, BoundInput)]) -> Self {
        let defaults = Self::defaults(set);
        let mut bindings = defaults;
        for &(action, input) in changes {
            match bindings.check(action, input) {
                Ok(()) => bindings.inputs[action as usize] = Some(input),
                Err(error) => warn!("controls: {action:?} can't be on {input:?}: {error:?}"),
            }
        }
        // The defaults don't clash, so of two that do, at least one is changed.
        while let Some(action) = bindings.clashing_change(&defaults) {
            warn!("controls: the input of {action:?} is taken, so it has its default");
            bindings.inputs[action as usize] = defaults.input(action);
        }
        bindings
    }

    /// The actions that differ from the defaults.
    fn changes(&self) -> impl Iterator<Item = (ShipAction, BoundInput)> {
        let defaults = Self::defaults(self.set);
        ShipAction::ALL.into_iter().filter_map(move |action| {
            let input = self.input(action)?;
            (defaults.input(action) != Some(input)).then_some((action, input))
        })
    }

    fn clashing_change(&self, defaults: &Self) -> Option<ShipAction> {
        ShipAction::ALL.into_iter().find(|&action| {
            self.input(action) != defaults.input(action)
                && ShipAction::ALL
                    .into_iter()
                    .any(|other| self.clash(action, other))
        })
    }

    /// Whether the two actions have the same input, and neither may give way to the other.
    fn clash(&self, one: ShipAction, other: ShipAction) -> bool {
        one != other
            && self.input(one).is_some()
            && self.input(one) == self.input(other)
            && match (one.is_overlays(), other.is_overlays()) {
                (true, true) => true,
                (false, false) => !self.gives_way(one, other),
                (false, true) => self.works_in_overlay(one),
                (true, false) => self.works_in_overlay(other),
            }
    }

    /// Whether one of the two holds the heading and lets the other, going back, have the button
    /// while there is something to end. On the keyboard going back also reels out, so there is
    /// no telling which is meant.
    fn gives_way(&self, one: ShipAction, other: ShipAction) -> bool {
        let pair = [one, other];
        matches!(self.set, BindingSet::Gamepad(_))
            && pair.contains(&ShipAction::HoldHeading)
            && pair.contains(&ShipAction::Back)
    }

    /// Whether the action's input does the same, or its counterpart, while the overlay is open, so
    /// that nothing of the overlay can have it: steering goes on, and on the keyboard the
    /// overlay is worked with the interact and back keys and closed with its own.
    fn works_in_overlay(&self, action: ShipAction) -> bool {
        action.is_steering()
            || (self.set == BindingSet::KeyboardMouse
                && matches!(
                    action,
                    ShipAction::ToggleInventory | ShipAction::Interact | ShipAction::Back
                ))
    }

    pub fn reeling(&self) -> Reeling {
        match self.set {
            BindingSet::KeyboardMouse => Reeling::WithInteractAndBack,
            BindingSet::Gamepad(_) => Reeling::OnItsOwnButtons,
        }
    }

    /// The action that reels in what the beam holds.
    pub fn reel_in_action(&self) -> ShipAction {
        match self.reeling() {
            Reeling::WithInteractAndBack => ShipAction::Interact,
            Reeling::OnItsOwnButtons => ShipAction::ReelIn,
        }
    }

    /// The keys that confirm and go back in the overlay beside those that are fixed.
    pub fn overlay_key(&self, action: ShipAction) -> Binding {
        match self.set {
            BindingSet::KeyboardMouse => self.binding(action),
            BindingSet::Gamepad(_) => Binding::None,
        }
    }

    /// What has them.
    pub fn set(&self) -> BindingSet {
        self.set
    }

    /// The layout the actions are bound for. The keyboard has none and ignores the gamepad's
    /// bindings, so there it doesn't matter.
    pub fn layout(&self) -> ButtonLayout {
        match self.set {
            BindingSet::KeyboardMouse => ButtonLayout::Xbox,
            BindingSet::Gamepad(layout) => layout,
        }
    }

    pub fn input(&self, action: ShipAction) -> Option<BoundInput> {
        self.inputs[action as usize]
    }

    /// Whether the action has another input than by default.
    pub fn is_changed(&self, action: ShipAction) -> bool {
        self.input(action) != Self::defaults(self.set).input(action)
    }

    pub fn has_changes(&self) -> bool {
        *self != Self::defaults(self.set)
    }

    /// The keys that do something.
    pub fn keys(&self) -> impl Iterator<Item = KeyCode> {
        self.inputs.iter().filter_map(|input| match input {
            Some(BoundInput::Key(key)) => Some(*key),
            Some(BoundInput::Mouse(_) | BoundInput::Pad(_)) | None => None,
        })
    }

    /// The action's binding, which does nothing if it has no input on this device.
    pub fn binding(&self, action: ShipAction) -> Binding {
        self.input(action).map_or(Binding::None, Binding::from)
    }

    /// Confirm and cancel in the overlay, which are fixed.
    fn is_overlays_own(&self, input: BoundInput) -> bool {
        match self.set {
            BindingSet::KeyboardMouse => input == BoundInput::Key(KeyCode::Enter),
            BindingSet::Gamepad(layout) => [PadButton::Confirm, PadButton::Cancel]
                .into_iter()
                .any(|button| input == BoundInput::Pad(layout.position(button))),
        }
    }

    /// Whether an action of the ship does nothing while the overlay is open: because it doesn't
    /// belong there, or because the overlay has its input.
    pub fn overlay_takes(&self, action: ShipAction) -> bool {
        match action.situation() {
            Situation::OverlayClosed => true,
            Situation::OverlayOpen => false,
            Situation::Always => self.input(action).is_some_and(|input| {
                self.is_overlays_own(input)
                    || ShipAction::ALL
                        .into_iter()
                        .any(|other| other.is_overlays() && self.input(other) == Some(input))
            }),
        }
    }

    /// Whether the action could have the input, whatever others have it.
    fn check(&self, action: ShipAction, input: BoundInput) -> Result<(), AssignError> {
        let on_device = match (self.set, input) {
            (BindingSet::KeyboardMouse, BoundInput::Key(_) | BoundInput::Mouse(_))
            | (BindingSet::Gamepad(_), BoundInput::Pad(_)) => true,
            (BindingSet::KeyboardMouse, BoundInput::Pad(_))
            | (BindingSet::Gamepad(_), BoundInput::Key(_) | BoundInput::Mouse(_)) => false,
        };
        if !on_device || self.input(action).is_none() {
            return Err(AssignError::NotOnDevice);
        }
        let opens_menu = [BoundInput::Key(MENU_KEY), BoundInput::Pad(MENU_BUTTON)].contains(&input);
        // Interacting confirms there too, so it may be on what confirms.
        let clashes_in_overlay = action.is_overlays()
            || (self.works_in_overlay(action) && action != ShipAction::Interact);
        if opens_menu || (clashes_in_overlay && self.is_overlays_own(input)) {
            return Err(AssignError::Reserved);
        }
        Ok(())
    }

    /// Gives the action the input. An action that has it in the same situation gets the old
    /// one, and so on until no input does two things at once. Returns the actions that changed
    /// along.
    fn assign(
        &mut self,
        action: ShipAction,
        input: BoundInput,
    ) -> Result<Vec<ShipAction>, AssignError> {
        self.check(action, input)?;
        let Some(old) = self.input(action).filter(|&old| old != input) else {
            return Ok(Vec::new());
        };
        let swapped = |action| match self.input(action) {
            Some(before) if before == old => Some(input),
            Some(before) if before == input => Some(old),
            _ => None,
        };
        let mut moved = vec![action];
        while let Some(next) = ShipAction::ALL.into_iter().find(|resident| {
            !moved.contains(resident)
                && swapped(*resident).is_some()
                && moved.iter().any(|&mover| {
                    swapped(mover) == self.input(*resident) && self.displaces(mover, *resident)
                })
        }) {
            moved.push(next);
        }
        let mut changed = *self;
        for &action in &moved {
            if let Some(input) = swapped(action) {
                self.check(action, input)?;
                changed.inputs[action as usize] = Some(input);
            }
        }
        *self = changed;
        moved.remove(0);
        Ok(moved)
    }

    /// Whether the two can't have one input, given what they do now. An action of the ship that
    /// already pauses while the overlay is open loses nothing by it.
    fn displaces(&self, mover: ShipAction, resident: ShipAction) -> bool {
        let needs_it = |action| self.works_in_overlay(action) || !self.overlay_takes(action);
        match (mover.is_overlays(), resident.is_overlays()) {
            (true, true) => true,
            (false, false) => !self.gives_way(mover, resident),
            (false, true) => needs_it(mover),
            (true, false) => needs_it(resident),
        }
    }
}

/// Which controller a type was chosen for. Two of the same model can't be told apart between
/// runs, so they share it. As a component of a gamepad it stays when the gamepad disconnects.
#[derive(Component, Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ControllerModel {
    name: String,
    vendor_id: Option<u16>,
    product_id: Option<u16>,
}

impl ControllerModel {
    pub(crate) fn new(name: &Name, gamepad: &Gamepad) -> Self {
        Self {
            name: name.to_string(),
            vendor_id: gamepad.vendor_id(),
            product_id: gamepad.product_id(),
        }
    }
}

/// What the players of this machine changed about the controls. Saved whenever it changes.
#[derive(Resource, Debug)]
pub struct SavedControls {
    keyboard_mouse: ShipBindings,
    /// Without those that have the defaults.
    gamepads: BTreeMap<ButtonLayout, ShipBindings>,
    /// Without those that are detected.
    controller_types: BTreeMap<ControllerModel, ButtonLayout>,
    storage: Storage,
}

/// Where the controls are saved.
#[derive(Debug, Default)]
enum Storage {
    /// Only for this run.
    #[default]
    Nowhere,
    File(PathBuf),
    /// The file there can't be read. It is moved aside before a new one takes its place.
    BrokenFile(PathBuf),
}

/// The defaults, not saved.
impl Default for SavedControls {
    fn default() -> Self {
        Self::from_file(ControlsFile::default(), Storage::Nowhere)
    }
}

impl SavedControls {
    fn load() -> Self {
        match controls_path() {
            Some(path) => Self::load_from(path),
            None => {
                warn!("no place for the controls: they won't be kept");
                Self::default()
            }
        }
    }

    fn load_from(path: PathBuf) -> Self {
        match load_or_default(&path) {
            Ok(file) => Self::from_file(file, Storage::File(path)),
            Err(error) => {
                warn!("{}: {error}; using the default controls", path.display());
                let storage = match error {
                    SaveFileError::Parse(_) => Storage::BrokenFile(path),
                    // Perhaps a good file.
                    SaveFileError::Io(_) | SaveFileError::Write(_) => Storage::Nowhere,
                };
                Self::from_file(ControlsFile::default(), storage)
            }
        }
    }

    /// Nothing of this run is saved.
    pub fn keep_nothing(&mut self) {
        self.storage = Storage::Nowhere;
    }

    pub fn bindings(&self, set: BindingSet) -> ShipBindings {
        match set {
            BindingSet::KeyboardMouse => self.keyboard_mouse,
            BindingSet::Gamepad(layout) => self
                .gamepads
                .get(&layout)
                .copied()
                .unwrap_or_else(|| ShipBindings::defaults(set)),
        }
    }

    /// Gives the action the input; see [`ShipBindings::assign`]. Returns the actions that
    /// changed along.
    pub fn assign(
        &mut self,
        set: BindingSet,
        action: ShipAction,
        input: BoundInput,
    ) -> Result<Vec<ShipAction>, AssignError> {
        let mut bindings = self.bindings(set);
        let changed = bindings.assign(action, input)?;
        match set {
            BindingSet::KeyboardMouse => self.keyboard_mouse = bindings,
            BindingSet::Gamepad(layout) => _ = self.gamepads.insert(layout, bindings),
        }
        Ok(changed)
    }

    /// Gives the action its default input back, as [`Self::assign`] does: an action that has it
    /// by now gets the one this had. Returns the actions that changed along.
    pub fn reset(
        &mut self,
        set: BindingSet,
        action: ShipAction,
    ) -> Result<Vec<ShipAction>, AssignError> {
        let default = ShipBindings::defaults(set).input(action);
        self.assign(set, action, default.ok_or(AssignError::NotOnDevice)?)
    }

    pub fn reset_all(&mut self, set: BindingSet) {
        match set {
            BindingSet::KeyboardMouse => self.keyboard_mouse = ShipBindings::defaults(set),
            BindingSet::Gamepad(layout) => _ = self.gamepads.remove(&layout),
        }
    }

    /// What the player of the controller chose as its type.
    pub fn set_controller_type(&mut self, model: ControllerModel, choice: LayoutChoice) {
        match choice {
            LayoutChoice::Detected => _ = self.controller_types.remove(&model),
            LayoutChoice::Chosen(layout) => _ = self.controller_types.insert(model, layout),
        }
    }

    /// Whether the ship has a use for the key.
    pub fn uses_key(&self, key: KeyCode) -> bool {
        self.keyboard_mouse
            .inputs
            .contains(&Some(BoundInput::Key(key)))
    }
}

/// The file: what differs from the defaults. Actions, inputs and types are text, so one that
/// this version doesn't know is skipped and the rest still counts.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct ControlsFile {
    keyboard_mouse: BTreeMap<String, String>,
    /// By type.
    gamepads: BTreeMap<String, BTreeMap<String, String>>,
    controller_types: Vec<ControllerType>,
}

#[derive(Debug, Serialize, Deserialize)]
struct ControllerType {
    name: String,
    vendor_id: Option<u16>,
    product_id: Option<u16>,
    controller_type: String,
}

/// The value the file calls `text`; `None` if there is none (any more).
pub fn parse<T: DeserializeOwned>(text: &str) -> Option<T> {
    ron::from_str(text)
        .inspect_err(|error| warn!("controls: skipped {text:?}: {error}"))
        .ok()
}

/// What the file calls a unit or newtype variant.
fn text_of<T: Serialize>(value: T) -> String {
    ron::to_string(&value).expect("variants of numbers and names are valid RON")
}

fn parse_changes(changes: &BTreeMap<String, String>) -> Vec<(ShipAction, BoundInput)> {
    changes
        .iter()
        .filter_map(|(action, input)| Some((parse(action)?, parse(input)?)))
        .collect()
}

fn text_of_changes(bindings: &ShipBindings) -> BTreeMap<String, String> {
    bindings
        .changes()
        .map(|(action, input)| (text_of(action), text_of(input)))
        .collect()
}

impl SavedControls {
    fn from_file(file: ControlsFile, storage: Storage) -> Self {
        let bindings = |set, changes| ShipBindings::with_changes(set, &parse_changes(changes));
        Self {
            keyboard_mouse: bindings(BindingSet::KeyboardMouse, &file.keyboard_mouse),
            gamepads: file
                .gamepads
                .iter()
                .filter_map(|(layout, changes)| {
                    let layout = parse(layout)?;
                    Some((layout, bindings(BindingSet::Gamepad(layout), changes)))
                })
                .collect(),
            controller_types: file
                .controller_types
                .into_iter()
                .filter_map(|saved| {
                    let layout = parse(&saved.controller_type)?;
                    let model = ControllerModel {
                        name: saved.name,
                        vendor_id: saved.vendor_id,
                        product_id: saved.product_id,
                    };
                    Some((model, layout))
                })
                .collect(),
            storage,
        }
    }

    fn to_file(&self) -> ControlsFile {
        ControlsFile {
            keyboard_mouse: text_of_changes(&self.keyboard_mouse),
            gamepads: self
                .gamepads
                .iter()
                .map(|(&layout, bindings)| (text_of(layout), text_of_changes(bindings)))
                .filter(|(_, changes)| !changes.is_empty())
                .collect(),
            controller_types: self
                .controller_types
                .iter()
                .map(|(model, &layout)| ControllerType {
                    name: model.name.clone(),
                    vendor_id: model.vendor_id,
                    product_id: model.product_id,
                    controller_type: text_of(layout),
                })
                .collect(),
        }
    }

    fn save(&mut self) -> Result<(), SaveFileError> {
        if let Storage::BrokenFile(path) = &self.storage {
            let aside = free_path_beside(path);
            std::fs::rename(path, &aside)?;
            warn!("the controls that can't be read are in {}", aside.display());
            self.storage = Storage::File(path.clone());
        }
        match &self.storage {
            Storage::File(path) => save(&self.to_file(), path),
            Storage::Nowhere | Storage::BrokenFile(_) => Ok(()),
        }
    }
}

/// `controls.broken-1.ron` beside `controls.ron`, or the first number that is free.
fn free_path_beside(path: &Path) -> PathBuf {
    (1..)
        .map(|number| path.with_extension(format!("broken-{number}.ron")))
        .find(|aside| !aside.exists())
        .expect("a free number")
}

fn save_controls(mut controls: ResMut<SavedControls>) {
    // Where it is saved is no change to save.
    if let Err(error) = controls.bypass_change_detection().save() {
        warn!("the controls aren't saved: {error}");
    }
}

/// A gamepad that connects is of the type its player chose, also in an earlier run.
fn restore_controller_types(
    mut commands: Commands,
    controls: Res<SavedControls>,
    connected: Query<(Entity, &Name, &Gamepad), (Added<Gamepad>, Without<LayoutChoice>)>,
) {
    for (entity, name, gamepad) in &connected {
        let model = ControllerModel::new(name, gamepad);
        if let Some(&layout) = controls.controller_types.get(&model) {
            commands.entity(entity).insert(LayoutChoice::Chosen(layout));
        }
    }
}

/// Sets the type of a gamepad, for this run and the next ones.
#[derive(SystemParam)]
pub struct ControllerTypes<'w, 's> {
    commands: Commands<'w, 's>,
    controls: ResMut<'w, SavedControls>,
    gamepads: Query<'w, 's, (&'static Name, &'static Gamepad)>,
}

impl ControllerTypes<'_, '_> {
    pub fn choose(&mut self, entity: Entity, choice: LayoutChoice) {
        // A gamepad that just disconnected may be gone.
        if let Ok((name, gamepad)) = self.gamepads.get(entity) {
            self.commands.entity(entity).insert(choice);
            let model = ControllerModel::new(name, gamepad);
            self.controls.set_controller_type(model, choice);
        }
    }
}

/// The bindings of the players' devices.
#[derive(SystemParam)]
pub struct DeviceBindings<'w, 's> {
    pub layouts: ButtonLayouts<'w, 's>,
    controls: Res<'w, SavedControls>,
}

impl DeviceBindings<'_, '_> {
    pub fn of_device(&self, device: InputDevice) -> ShipBindings {
        self.controls.bindings(match device {
            InputDevice::KeyboardMouse => BindingSet::KeyboardMouse,
            InputDevice::Gamepad(gamepad) => BindingSet::Gamepad(self.layouts.of_gamepad(gamepad)),
        })
    }

    pub fn of_set(&self, set: BindingSet) -> ShipBindings {
        self.controls.bindings(set)
    }

    pub fn of_layout(&self, layout: ButtonLayout) -> ShipBindings {
        self.controls.bindings(BindingSet::Gamepad(layout))
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;
    use BoundInput::{Key, Mouse, Pad};
    use ShipAction::*;

    const KEYBOARD: BindingSet = BindingSet::KeyboardMouse;
    const XBOX: BindingSet = BindingSet::Gamepad(ButtonLayout::Xbox);
    const SETS: [BindingSet; 4] = [
        KEYBOARD,
        XBOX,
        BindingSet::Gamepad(ButtonLayout::Nintendo),
        BindingSet::Gamepad(ButtonLayout::PlayStation),
    ];

    /// The clashing pairs, if any.
    fn clashes(bindings: &ShipBindings) -> Vec<(ShipAction, ShipAction)> {
        ShipAction::ALL
            .into_iter()
            .flat_map(|one| ShipAction::ALL.map(|other| (one, other)))
            .filter(|&(one, other)| bindings.clash(one, other))
            .collect()
    }

    fn assigned(set: BindingSet, action: ShipAction, input: BoundInput) -> ShipBindings {
        let mut bindings = ShipBindings::defaults(set);
        bindings.assign(action, input).unwrap();
        bindings
    }

    #[test]
    fn the_defaults_dont_clash() {
        for (place, action) in ShipAction::ALL.into_iter().enumerate() {
            assert_eq!(action as usize, place);
        }
        for set in SETS {
            let bindings = ShipBindings::defaults(set);
            assert_eq!(clashes(&bindings), [], "{set:?}");
            for action in ShipAction::ALL {
                if let Some(input) = bindings.input(action) {
                    assert_eq!(bindings.check(action, input), Ok(()), "{set:?} {action:?}");
                }
            }
        }
    }

    /// Whatever is assigned after whatever else, no input does two things at once, no action
    /// loses its input, and the file brings back the same.
    #[test]
    fn no_two_assignments_make_a_clash() {
        for set in SETS {
            let defaults = ShipBindings::defaults(set);
            let assignments: Vec<(ShipAction, BoundInput)> = ShipAction::ALL
                .into_iter()
                .flat_map(|action| ShipAction::ALL.map(|other| (action, defaults.input(other))))
                .filter_map(|(action, input)| Some((action, input?)))
                .collect();
            for &(first, first_input) in &assignments {
                let mut once = defaults;
                if once.assign(first, first_input).is_err() {
                    assert_eq!(once, defaults, "a refused one changes nothing");
                    continue;
                }
                for &(second, second_input) in &assignments {
                    let mut twice = once;
                    let Ok(swapped) = twice.assign(second, second_input) else {
                        continue;
                    };
                    let what = format!(
                        "{set:?}: {first:?} on {first_input:?}, {second:?} on {second_input:?}"
                    );
                    assert_eq!(twice.input(second), Some(second_input), "{what}");
                    assert_eq!(clashes(&twice), [], "{what}");
                    for action in ShipAction::ALL {
                        let has_input = twice.input(action).is_some();
                        assert_eq!(has_input, defaults.input(action).is_some(), "{what}");
                        let changed = twice.input(action) != once.input(action);
                        let told = swapped.contains(&action) || action == second;
                        assert!(!changed || told, "{what}: {action:?}");
                    }
                    let changes: Vec<_> = twice.changes().collect();
                    assert_eq!(ShipBindings::with_changes(set, &changes), twice, "{what}");
                }
            }
        }
    }

    #[test]
    fn an_input_in_use_swaps() {
        let mut bindings = ShipBindings::defaults(KEYBOARD);
        let swapped = bindings.assign(Fire, Key(KeyCode::Space));
        assert_eq!(swapped, Ok(vec![Brake]));
        assert_eq!(bindings.input(Brake), Some(Mouse(MouseButton::Left)));
        assert_eq!(bindings.assign(Fire, Key(KeyCode::KeyG)), Ok(vec![]));
        assert_eq!(bindings.input(Brake), Some(Mouse(MouseButton::Left)));
    }

    #[test]
    fn a_reset_action_swaps_back_and_all_go_back_at_once() {
        for set in SETS {
            let mut controls = SavedControls::default();
            let defaults = controls.bindings(set);
            let input = defaults.input(Brake).unwrap();
            assert_eq!(controls.assign(set, Fire, input), Ok(vec![Brake]));
            assert!(controls.bindings(set).is_changed(Fire));
            assert_eq!(controls.reset(set, Brake), Ok(vec![Fire]));
            assert!(!controls.bindings(set).has_changes(), "{set:?}");

            controls.assign(set, Fire, input).unwrap();
            controls.reset_all(set);
            assert_eq!(controls.bindings(set), defaults);
        }
    }

    /// Calling the evac and throwing out share West, as only one of them works at a time.
    #[test]
    fn only_what_works_in_the_same_situation_swaps() {
        let bindings = assigned(XBOX, Beacon, Pad(GamepadButton::North));
        assert_eq!(bindings.input(SwapWeapon), Some(Pad(GamepadButton::West)));
        assert_eq!(
            bindings.input(InventoryThrow),
            Some(Pad(GamepadButton::West))
        );
        // The brake works in both, so both make room for it.
        let bindings = assigned(XBOX, Brake, Pad(GamepadButton::West));
        for action in [Beacon, InventoryThrow] {
            assert_eq!(bindings.input(action), Some(Pad(GamepadButton::LeftThumb)));
        }
    }

    /// Confirm and cancel can be given to the ship; the overlay has them while it is open.
    #[test]
    fn the_overlay_takes_confirm_and_cancel() {
        let bindings = assigned(XBOX, Fire, Pad(GamepadButton::South));
        assert_eq!(
            bindings.input(Interact),
            Some(Pad(GamepadButton::RightTrigger2))
        );
        assert!(bindings.overlay_takes(Fire));
        assert!(!bindings.overlay_takes(Beam));
    }

    /// On a gamepad cancel holds the heading and goes back; whatever takes it moves both. The
    /// keyboard, where going back also reels out, keeps them apart.
    #[test]
    fn hold_heading_shares_its_button_with_going_back_on_gamepads() {
        let cancel = Pad(GamepadButton::East);
        let bindings = assigned(XBOX, Back, Pad(GamepadButton::Mode));
        assert_eq!(bindings.input(HoldHeading), Some(cancel));
        let bindings = assigned(XBOX, Brake, cancel);
        for action in [HoldHeading, Back] {
            assert_eq!(bindings.input(action), Some(Pad(GamepadButton::LeftThumb)));
        }
        let bindings = assigned(KEYBOARD, HoldHeading, Key(KeyCode::KeyQ));
        assert_eq!(bindings.input(Back), Some(Key(KeyCode::ShiftLeft)));
    }

    /// The interact and back keys work the overlay too, so nothing else there can have them.
    #[test]
    fn the_overlay_shares_the_interact_and_back_keys() {
        for action in [Interact, Back] {
            let bindings = assigned(KEYBOARD, action, Key(KeyCode::ArrowUp));
            let default = ShipBindings::defaults(KEYBOARD).input(action);
            assert_eq!(bindings.input(InventoryUp), default);
            assert!(bindings.overlay_takes(action));
        }
        // On a gamepad confirm and cancel are fixed there, so moving these frees nothing.
        let bindings = assigned(XBOX, Interact, Pad(GamepadButton::DPadLeft));
        let left = Some(Pad(GamepadButton::DPadLeft));
        assert_eq!(bindings.input(InventoryLeft), left);
    }

    #[test]
    fn fixed_inputs_are_refused() {
        for (set, action, input, error) in [
            (KEYBOARD, Fire, Key(KeyCode::Escape), AssignError::Reserved),
            (XBOX, Fire, Pad(GamepadButton::Start), AssignError::Reserved),
            (
                XBOX,
                InventoryThrow,
                Pad(GamepadButton::South),
                AssignError::Reserved,
            ),
            // Nothing would close the overlay.
            (
                KEYBOARD,
                ToggleInventory,
                Key(KeyCode::Enter),
                AssignError::Reserved,
            ),
            (
                KEYBOARD,
                Fire,
                Pad(GamepadButton::South),
                AssignError::NotOnDevice,
            ),
            (
                XBOX,
                ThrustUp,
                Pad(GamepadButton::DPadUp),
                AssignError::NotOnDevice,
            ),
        ] {
            let mut bindings = ShipBindings::defaults(set);
            assert_eq!(bindings.assign(action, input), Err(error), "{action:?}");
        }
    }

    /// An empty directory for a test's file; `name` tells the tests apart.
    fn directory(name: &str) -> PathBuf {
        let directory =
            std::env::temp_dir().join(format!("kyper-controls-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        directory
    }

    #[test]
    fn changes_are_kept_and_the_defaults_are_not_written() {
        let directory = directory("kept");
        let path = directory.join("controls.ron");
        let mut controls = SavedControls::load_from(path.clone());
        let nintendo = BindingSet::Gamepad(ButtonLayout::Nintendo);
        controls
            .assign(KEYBOARD, Brake, Key(KeyCode::KeyB))
            .unwrap();
        controls
            .assign(nintendo, Fire, Pad(GamepadButton::South))
            .unwrap();
        let model = ControllerModel {
            name: "8BitDo".into(),
            vendor_id: Some(1),
            product_id: None,
        };
        let chosen = LayoutChoice::Chosen(ButtonLayout::Nintendo);
        controls.set_controller_type(model.clone(), chosen);
        controls.save().unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(r#""Brake": "Key(KeyB)""#), "{text}");
        assert!(!text.contains("Beam"), "{text}");
        let loaded = SavedControls::load_from(path);
        for set in SETS {
            assert_eq!(loaded.bindings(set), controls.bindings(set));
        }
        assert_eq!(loaded.bindings(XBOX), ShipBindings::defaults(XBOX));
        assert_eq!(
            loaded.controller_types.get(&model),
            Some(&ButtonLayout::Nintendo)
        );
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn a_broken_file_gives_defaults_and_stays() {
        let directory = directory("broken");
        let path = directory.join("controls.ron");
        for (number, broken) in [(1, "(keyboard_mouse"), (2, "rubbish")] {
            std::fs::write(&path, broken).unwrap();
            let mut controls = SavedControls::load_from(path.clone());
            assert_eq!(
                controls.bindings(KEYBOARD),
                ShipBindings::defaults(KEYBOARD)
            );
            assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);
            controls
                .assign(KEYBOARD, Brake, Key(KeyCode::KeyB))
                .unwrap();
            controls.save().unwrap();
            let aside = directory.join(format!("controls.broken-{number}.ron"));
            assert_eq!(std::fs::read_to_string(aside).unwrap(), broken);
            let kept = SavedControls::load_from(path.clone()).bindings(KEYBOARD);
            assert_eq!(kept.input(Brake), Some(Key(KeyCode::KeyB)));
        }
        std::fs::remove_dir_all(directory).unwrap();
    }

    /// What this version doesn't know is skipped, and what clashes or is fixed goes back to its
    /// default.
    #[test]
    fn a_file_counts_as_far_as_it_makes_sense() {
        let file: ControlsFile = ron::from_str(
            r#"(
                keyboard_mouse: {
                    "Brake": "Key(KeyB)",
                    "Dance": "Key(KeyG)",
                    "Fire": "Key(NoSuchKey)",
                    "Beam": "Pad(South)",
                    "SwapWeapon": "Key(KeyX)",
                    "ThrustUp": "Key(Escape)",
                    "ToggleInventory": "Key(ArrowUp)",
                },
                gamepads: { "Dreamcast": { "Brake": "Pad(West)" } },
            )"#,
        )
        .unwrap();
        let bindings = SavedControls::from_file(file, Storage::Nowhere).bindings(KEYBOARD);
        let changes: Vec<_> = bindings.changes().collect();
        assert_eq!(changes, [(Brake, Key(KeyCode::KeyB))]);
    }

    /// Actions that were renamed, or are gone on the keyboard. A file that changed them still
    /// loads, with the rest of its changes, and what they were on is free.
    #[test]
    fn saved_bindings_of_former_actions_are_skipped() {
        let file: ControlsFile = ron::from_str(
            r#"(
                keyboard_mouse: { 
                    "Take": "Key(KeyQ)",
                    "Attach": "Key(KeyG)",
                    "ReelIn": "Key(KeyT)",
                    "Brake": "Key(KeyF)",
                },
                gamepads: { "Xbox": { "Take": "Pad(North)", "SwapWeapon": "Pad(LeftTrigger)" } },
            )"#,
        )
        .unwrap();
        let controls = SavedControls::from_file(file, Storage::Nowhere);
        let changes = |set| controls.bindings(set).changes().collect::<Vec<_>>();
        assert_eq!(changes(KEYBOARD), [(Brake, Key(KeyCode::KeyF))]);
        let swap_weapon = (SwapWeapon, Pad(GamepadButton::LeftTrigger));
        assert_eq!(changes(XBOX), [swap_weapon]);
    }

    /// A run of the game with its controls in `path`, and a controller that connects.
    fn run(path: &Path) -> (App, Entity) {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, plugin))
            // Instead of the player's own, before anything is saved.
            .insert_resource(SavedControls::load_from(path.to_path_buf()));
        app.update();
        let pad = (Name::new("Test pad"), Gamepad::default());
        let pad = app.world_mut().spawn(pad).id();
        app.update();
        (app, pad)
    }

    #[test]
    fn a_change_is_saved_and_the_next_run_has_it() {
        let directory = directory("runs");
        let path = directory.join("controls.ron");
        let (mut app, pad) = run(&path);
        assert!(!path.exists(), "nothing changed yet");
        let choice = LayoutChoice::Chosen(ButtonLayout::PlayStation);
        app.world_mut()
            .run_system_once(move |mut types: ControllerTypes| types.choose(pad, choice))
            .unwrap();
        app.world_mut()
            .resource_mut::<SavedControls>()
            .assign(XBOX, Brake, Pad(GamepadButton::North))
            .unwrap();
        app.update();

        let (mut app, pad) = run(&path);
        assert_eq!(app.world().get::<LayoutChoice>(pad), Some(&choice));
        let controls = app.world().resource::<SavedControls>();
        let brake = controls.bindings(XBOX).input(Brake);
        assert_eq!(brake, Some(Pad(GamepadButton::North)));

        app.world_mut()
            .run_system_once(move |mut types: ControllerTypes| {
                types.choose(pad, LayoutChoice::Detected);
            })
            .unwrap();
        app.update();
        let (app, pad) = run(&path);
        assert_eq!(app.world().get::<LayoutChoice>(pad), None);
        std::fs::remove_dir_all(directory).unwrap();
    }
}
