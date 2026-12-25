//! The item menu (`docs/PLAN.md` §3.4): RB (R on the keyboard) uses the *ready* item; held,
//! it opens a pie of the items in the hold round the ship.
//!
//! - A tap (released within [`MENU_HOLD_SECS`]) uses the ready item. It acts on release,
//!   since a press may turn into a hold.
//! - While the menu is open, the right stick (or the cursor) highlights a slice; the
//!   highlight stays when the stick is let go. Confirm or a right stick click (left click on
//!   the keyboard) uses the highlighted item at once; releasing the button makes it the
//!   ready item, and the back button closes the menu and leaves the ready item as it was. The turret holds its aim meanwhile; the ship flies on.
//! - Each kind has a fixed slice ([`ItemKind::ALL`] order, clockwise from the top), so the
//!   thumb learns where an item is; slices of kinds the hold lacks stay empty.
//! - A collector drone that is out counts as `OUT` instead: using the item calls it back.
//!
//! The sim only sees `ShipInput::use_item`: the menu and the ready item are the client's.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::ui::UiSystems;
use kyper_sim::prelude::*;

use crate::GameState;
use crate::bindings::ShipAction;
use crate::button_labels::ButtonCaps;
use crate::camera::{PlayerView, ViewUi};
use crate::hud::{item_color, item_name};
use crate::input::{ControlledShip, PlayerController};
use crate::prompt::{PromptText, prompt};
use crate::roster::InputDevice;
use crate::ui::{self, UiFont, colors};

/// How long (s) the item button must be held to open the menu; a shorter press is a tap.
pub const MENU_HOLD_SECS: f32 = 0.2;

/// The item a controller's ship uses on a tap of the item button, as the player last chose
/// it. What is used is [`ready_item`] of it: the hold may have run out of it.
#[derive(Component, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ReadyItem(pub Option<ItemKind>);

/// What a ship can use: the items in its hold, and a collector drone it has out, which using the
/// item calls back.
#[derive(Clone, Copy)]
pub struct UsableItems<'a> {
    pub hold: &'a Hold,
    pub collector_is_out: bool,
}

impl UsableItems<'_> {
    pub fn can_use(&self, kind: ItemKind) -> bool {
        self.hold.count(kind) > 0 || self.is_out(kind)
    }

    fn is_out(&self, kind: ItemKind) -> bool {
        kind == ItemKind::CollectorDrone && self.collector_is_out
    }

    /// How many the hold has, or that the next use calls back the one that is out.
    pub fn count_label(&self, kind: ItemKind) -> String {
        match self.is_out(kind) {
            true => "OUT".to_string(),
            false => self.hold.count(kind).to_string(),
        }
    }
}

/// The collector drones ships have out.
#[derive(SystemParam)]
pub struct LaunchedCollectors<'w, 's> {
    tugs: Query<'w, 's, &'static Tug>,
}

impl LaunchedCollectors<'_, '_> {
    pub fn is_out(&self, ship: Entity) -> bool {
        self.tugs.iter().any(|tug| tug.is_collector_of(ship))
    }

    pub fn usable<'a>(&self, ship: Entity, hold: &'a Hold) -> UsableItems<'a> {
        UsableItems {
            hold,
            collector_is_out: self.is_out(ship),
        }
    }
}

/// The item menu of a controller.
#[derive(Component, Debug, Default, Clone, Copy, PartialEq)]
pub enum ItemMenu {
    #[default]
    Closed,
    /// The item button is down, not long enough for the menu yet.
    Pressed { since_secs: f32 },
    Open {
        highlighted: Option<ItemKind>,
        /// Whether a use button was down last frame, so holding one uses one item.
        use_held: bool,
    },
    /// Closed with the back button, the item button still down.
    Dismissed,
}

/// What the player does with the menu this frame.
#[derive(Debug, Clone, Copy, Default)]
pub struct MenuControls {
    pub item_button: bool,
    /// Where the right stick (or the cursor, from the ship) points, if anywhere.
    pub pointer: Option<Vec2>,
    /// Confirm, a right stick click or a left click: use the highlighted item.
    pub use_button: bool,
    /// A press of the back button: close the menu.
    pub back: bool,
}

impl ItemMenu {
    pub fn is_open(&self) -> bool {
        match self {
            ItemMenu::Open { .. } => true,
            ItemMenu::Closed | ItemMenu::Pressed { .. } | ItemMenu::Dismissed => false,
        }
    }

    /// Steps the menu at `now_secs` (elapsed) and returns the item to use this frame, if
    /// any. `ready` is updated when the menu closes on a highlighted item.
    pub fn step(
        &mut self,
        controls: MenuControls,
        now_secs: f32,
        items: UsableItems,
        ready: &mut ReadyItem,
    ) -> Option<ItemKind> {
        match (*self, controls.item_button) {
            (ItemMenu::Open { .. }, true) if controls.back => {
                *self = ItemMenu::Dismissed;
                None
            }
            (ItemMenu::Dismissed, true) => None,
            (ItemMenu::Dismissed, false) => {
                *self = ItemMenu::Closed;
                None
            }
            (ItemMenu::Closed, false) => None,
            (ItemMenu::Closed, true) => {
                *self = ItemMenu::Pressed {
                    since_secs: now_secs,
                };
                None
            }
            (ItemMenu::Pressed { since_secs }, true) => {
                if now_secs - since_secs >= MENU_HOLD_SECS {
                    *self = ItemMenu::Open {
                        highlighted: ready_item(*ready, items),
                        use_held: controls.use_button,
                    };
                }
                None
            }
            // A tap.
            (ItemMenu::Pressed { .. }, false) => {
                *self = ItemMenu::Closed;
                ready_item(*ready, items)
            }
            (
                ItemMenu::Open {
                    highlighted,
                    use_held,
                },
                true,
            ) => {
                let highlighted = controls
                    .pointer
                    .and_then(|pointer| pointed_item(pointer, items))
                    .or(highlighted);
                *self = ItemMenu::Open {
                    highlighted,
                    use_held: controls.use_button,
                };
                highlighted.filter(|_| controls.use_button && !use_held)
            }
            (ItemMenu::Open { highlighted, .. }, false) => {
                if highlighted.is_some() {
                    ready.0 = highlighted;
                }
                *self = ItemMenu::Closed;
                None
            }
        }
    }
}

/// The item a tap uses: the chosen one while the hold has it, or the ship has it out and a
/// use calls it back; when it has run out, another
/// of its family (a drone probe for the last basic probe); failing that, the first kind the
/// hold has. A warp beacon ends the run, so it is only ever ready once chosen.
pub fn ready_item(chosen: ReadyItem, items: UsableItems) -> Option<ItemKind> {
    let carried = |kind: &ItemKind| items.hold.count(*kind) > 0;
    let family = |kind: ItemKind| -> &'static [ItemKind] {
        match kind {
            ItemKind::BasicProbe | ItemKind::DroneProbe => {
                &[ItemKind::BasicProbe, ItemKind::DroneProbe]
            }
            ItemKind::Prospector => &[ItemKind::Prospector],
            ItemKind::CollectorDrone => &[ItemKind::CollectorDrone],
            ItemKind::ShieldCharge => &[ItemKind::ShieldCharge],
            ItemKind::RepairKit => &[ItemKind::RepairKit],
            ItemKind::Rocket | ItemKind::EmpRocket => &[ItemKind::Rocket, ItemKind::EmpRocket],
            ItemKind::Mine | ItemKind::EmpMine => &[ItemKind::Mine, ItemKind::EmpMine],
            ItemKind::Flare => &[ItemKind::Flare],
            ItemKind::Smoke => &[ItemKind::Smoke],
            ItemKind::Decoy => &[ItemKind::Decoy],
            // Not one for the other: they are for different rocks.
            ItemKind::MiningRig => &[ItemKind::MiningRig],
            ItemKind::CompressingRig => &[ItemKind::CompressingRig],
            ItemKind::CanisterDepot => &[ItemKind::CanisterDepot],
            ItemKind::Synthesizer => &[ItemKind::Synthesizer],
            ItemKind::SentryKit => &[ItemKind::SentryKit],
            ItemKind::WarpBeacon => &[ItemKind::WarpBeacon],
        }
    };
    chosen
        .0
        .filter(|kind| items.can_use(*kind))
        .or_else(|| {
            chosen
                .0
                .and_then(|kind| family(kind).iter().copied().find(carried))
        })
        .or_else(|| {
            ItemKind::ALL
                .into_iter()
                .filter(|kind| *kind != ItemKind::WarpBeacon)
                .find(carried)
        })
}

/// The direction of `kind`'s slice (unit, Y up): clockwise from the top in
/// [`ItemKind::ALL`] order.
pub fn slice_direction(kind: ItemKind) -> Vec2 {
    let index = ItemKind::ALL
        .iter()
        .position(|other| *other == kind)
        .unwrap_or(0);
    let angle = index as f32 / ItemKind::ALL.len() as f32 * std::f32::consts::TAU;
    Vec2::new(angle.sin(), angle.cos())
}

/// The usable kind whose slice is closest to `pointer`'s direction.
fn pointed_item(pointer: Vec2, items: UsableItems) -> Option<ItemKind> {
    let direction = pointer.try_normalize()?;
    ItemKind::ALL
        .into_iter()
        .filter(|kind| items.can_use(*kind))
        .max_by(|a, b| {
            slice_direction(*a)
                .dot(direction)
                .total_cmp(&slice_direction(*b).dot(direction))
        })
}

pub fn plugin(app: &mut App) {
    app.add_systems(
        OnEnter(GameState::Match),
        spawn_menus.after(crate::start_match),
    )
    // Once the camera has followed its ship, so an open menu stays put on the ship.
    .add_systems(
        PostUpdate,
        update_menus
            .after(crate::camera::follow_target)
            .before(UiSystems::Prepare)
            .run_if(in_state(GameState::Match)),
    );
}

/// Distance (px) of a slice's centre from the ship on screen.
const SLICE_RADIUS: f32 = 124.0;
const SLICE_WIDTH: f32 = 62.0;
const SLICE_HEIGHT: f32 = 22.0;

/// The menu's overlay in a view: hidden unless its player's menu is open.
#[derive(Component)]
struct MenuOverlay;

#[derive(Component)]
struct MenuSlice(ItemKind);

#[derive(Component)]
struct MenuHint;

fn spawn_menus(mut commands: Commands, font: Res<UiFont>, views: Query<Entity, With<PlayerView>>) {
    for camera in &views {
        let overlay = commands
            .spawn((
                Name::new("Item menu"),
                MenuOverlay,
                ViewUi::root(camera),
                DespawnOnExit(GameState::Match),
                Node {
                    position_type: PositionType::Absolute,
                    width: px(0),
                    height: px(0),
                    display: Display::None,
                    ..default()
                },
            ))
            .id();
        for kind in ItemKind::ALL {
            let offset = slice_direction(kind) * SLICE_RADIUS;
            commands.spawn((
                MenuSlice(kind),
                ChildOf(overlay),
                Node {
                    position_type: PositionType::Absolute,
                    left: px(offset.x - SLICE_WIDTH * 0.5),
                    // Screen Y runs down.
                    top: px(-offset.y - SLICE_HEIGHT * 0.5),
                    width: px(SLICE_WIDTH),
                    height: px(SLICE_HEIGHT),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    border: UiRect::all(px(1)),
                    ..default()
                },
                BorderColor::all(Color::NONE),
                BackgroundColor(Color::NONE),
                children![(
                    PromptText::default(),
                    font.text("", ui::TEXT_SIZE, colors::SECONDARY_TEXT)
                )],
            ));
        }
        commands.spawn((
            MenuHint,
            ChildOf(overlay),
            Node {
                position_type: PositionType::Absolute,
                left: px(-120),
                top: px(SLICE_RADIUS + SLICE_HEIGHT),
                width: px(240),
                justify_content: JustifyContent::Center,
                ..default()
            },
            children![(
                PromptText::default(),
                font.text("", ui::TEXT_SIZE, colors::SECONDARY_TEXT)
            )],
        ));
    }
}

#[allow(clippy::type_complexity)]
fn update_menus(
    views: Query<(&PlayerView, &Camera, &Transform)>,
    controllers: Query<(&ControlledShip, &InputDevice, &ItemMenu), With<PlayerController>>,
    ships: Query<(&Hold, &Transform)>,
    collectors: LaunchedCollectors,
    caps: ButtonCaps,
    mut overlays: Query<(&mut Node, &ViewUi, &Children), With<MenuOverlay>>,
    mut slices: Query<
        (
            &MenuSlice,
            &mut BackgroundColor,
            &mut BorderColor,
            &Children,
        ),
        Without<MenuOverlay>,
    >,
    hints: Query<&Children, With<MenuHint>>,
    mut texts: Query<(&mut Text, &mut TextColor)>,
    mut prompts: Query<&mut PromptText>,
) {
    for (mut node, camera, children) in &mut overlays {
        let Some((view, view_camera, camera_transform)) = views.get(camera.0).ok() else {
            continue;
        };
        let camera_transform = GlobalTransform::from(*camera_transform);
        let open = controllers
            .iter()
            .find(|(ship, ..)| ship.0 == view.ship)
            .and_then(|(_, device, menu)| match *menu {
                ItemMenu::Open { highlighted, .. } => Some((*device, highlighted)),
                ItemMenu::Closed | ItemMenu::Pressed { .. } | ItemMenu::Dismissed => None,
            });
        let screen = ships.get(view.ship).ok().and_then(|(hold, transform)| {
            let viewport = view_camera.logical_viewport_rect()?;
            let screen = view_camera
                .world_to_viewport(&camera_transform, transform.translation)
                .ok()?;
            Some((hold, screen - viewport.min))
        });
        let (Some((device, highlighted)), Some((hold, screen))) = (open, screen) else {
            node.display = Display::None;
            continue;
        };
        let items = collectors.usable(view.ship, hold);
        node.display = Display::Flex;
        node.left = px(screen.x);
        node.top = px(screen.y);
        for &child in children {
            if let Ok((MenuSlice(kind), mut background, mut border, slice_children)) =
                slices.get_mut(child)
            {
                let color = item_color(*kind);
                let (ink, fill, edge) = match (items.can_use(*kind), highlighted == Some(*kind)) {
                    (false, _) => (colors::HUD_DISABLED_TEXT, Color::NONE, Color::NONE),
                    (true, true) => (colors::HUD_TEXT_ON_HIGHLIGHT, color, color),
                    (true, false) => (color, colors::HUD_BACKGROUND, color.with_alpha(0.5)),
                };
                background.set_if_neq(BackgroundColor(fill));
                border.set_if_neq(BorderColor::all(edge));
                for &text_entity in slice_children {
                    if let Ok((mut text, mut text_color)) = texts.get_mut(text_entity) {
                        let content = format!("{} {}", item_name(*kind), items.count_label(*kind));
                        if text.0 != content {
                            text.0 = content;
                        }
                        text_color.set_if_neq(TextColor(ink));
                    }
                }
            }
            if let Ok(hint_children) = hints.get(child) {
                let use_action = match device {
                    InputDevice::KeyboardMouse => ShipAction::Fire,
                    InputDevice::Gamepad(_) => ShipAction::Interact,
                };
                let content = prompt![
                    caps.action(device, use_action),
                    " USE   RELEASE ",
                    caps.action(device, ShipAction::ItemButton),
                    ": READY   ",
                    caps.action(device, ShipAction::Back),
                    " CLOSE"
                ];
                for &text_entity in hint_children {
                    if let Ok(mut prompt) = prompts.get_mut(text_entity) {
                        prompt.set_if_neq(content.clone());
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hold_with(items: &[(ItemKind, u32)]) -> Hold {
        let mut gear = Gear::default();
        for &(kind, count) in items {
            for _ in 0..count {
                gear.push(Thing::Item(kind));
            }
        }
        let mut hold = Hold::default();
        hold.put_gear(&gear);
        hold
    }

    /// With no drone out.
    fn carried(hold: &Hold) -> UsableItems<'_> {
        UsableItems {
            hold,
            collector_is_out: false,
        }
    }

    fn press(
        menu: &mut ItemMenu,
        now: f32,
        hold: &Hold,
        ready: &mut ReadyItem,
    ) -> Option<ItemKind> {
        let controls = MenuControls {
            item_button: true,
            ..default()
        };
        menu.step(controls, now, carried(hold), ready)
    }

    fn release(
        menu: &mut ItemMenu,
        now: f32,
        hold: &Hold,
        ready: &mut ReadyItem,
    ) -> Option<ItemKind> {
        menu.step(MenuControls::default(), now, carried(hold), ready)
    }

    #[test]
    fn a_tap_uses_the_ready_item() {
        let hold = hold_with(&[(ItemKind::Rocket, 2), (ItemKind::RepairKit, 1)]);
        let mut ready = ReadyItem(Some(ItemKind::Rocket));
        let mut menu = ItemMenu::Closed;
        assert_eq!(press(&mut menu, 0.0, &hold, &mut ready), None);
        assert_eq!(press(&mut menu, 0.1, &hold, &mut ready), None);
        assert_eq!(
            release(&mut menu, 0.15, &hold, &mut ready),
            Some(ItemKind::Rocket)
        );
        assert_eq!(menu, ItemMenu::Closed);
    }

    #[test]
    fn holding_opens_the_menu_and_releasing_readies_the_highlighted_item() {
        let hold = hold_with(&[(ItemKind::Rocket, 2), (ItemKind::RepairKit, 1)]);
        let mut ready = ReadyItem(Some(ItemKind::Rocket));
        let mut menu = ItemMenu::Closed;
        press(&mut menu, 0.0, &hold, &mut ready);
        press(&mut menu, MENU_HOLD_SECS, &hold, &mut ready);
        assert!(menu.is_open());
        // Towards the repair kit's slice, then let go of the stick: it stays highlighted.
        let towards = MenuControls {
            item_button: true,
            pointer: Some(slice_direction(ItemKind::RepairKit) + Vec2::X * 0.1),
            use_button: false,
            back: false,
        };
        assert_eq!(menu.step(towards, 0.3, carried(&hold), &mut ready), None);
        press(&mut menu, 0.35, &hold, &mut ready);
        assert_eq!(release(&mut menu, 0.4, &hold, &mut ready), None);
        assert_eq!(ready, ReadyItem(Some(ItemKind::RepairKit)));
    }

    #[test]
    fn the_use_button_uses_the_highlighted_item_once_per_press() {
        let hold = hold_with(&[(ItemKind::Rocket, 2), (ItemKind::ShieldCharge, 1)]);
        let mut ready = ReadyItem(Some(ItemKind::Rocket));
        let mut menu = ItemMenu::Open {
            highlighted: Some(ItemKind::ShieldCharge),
            use_held: false,
        };
        let using = MenuControls {
            item_button: true,
            pointer: None,
            use_button: true,
            back: false,
        };
        assert_eq!(
            menu.step(using, 0.0, carried(&hold), &mut ready),
            Some(ItemKind::ShieldCharge)
        );
        assert_eq!(
            menu.step(using, 0.1, carried(&hold), &mut ready),
            None,
            "still held"
        );
    }

    #[test]
    fn an_empty_ready_item_falls_back_to_its_family_then_to_anything() {
        let probes = hold_with(&[(ItemKind::DroneProbe, 1), (ItemKind::RepairKit, 1)]);
        assert_eq!(
            ready_item(ReadyItem(Some(ItemKind::BasicProbe)), carried(&probes)),
            Some(ItemKind::DroneProbe)
        );
        assert_eq!(
            ready_item(ReadyItem(Some(ItemKind::Rocket)), carried(&probes)),
            Some(ItemKind::RepairKit)
        );
        assert_eq!(ready_item(ReadyItem(None), carried(&Hold::default())), None);
    }

    /// Chosen, it stays ready while it is out, to be called back, but it is no fallback then.
    #[test]
    fn a_collector_drone_that_is_out_can_be_called_back() {
        let hold = hold_with(&[(ItemKind::Rocket, 1)]);
        let drone = Some(ItemKind::CollectorDrone);
        let out = UsableItems {
            hold: &hold,
            collector_is_out: true,
        };
        assert_eq!(ready_item(ReadyItem(drone), out), drone);
        assert_eq!(ready_item(ReadyItem(None), out), Some(ItemKind::Rocket));
        assert_eq!(out.count_label(ItemKind::CollectorDrone), "OUT");
        assert_eq!(
            ready_item(ReadyItem(drone), carried(&hold)),
            Some(ItemKind::Rocket)
        );
    }

    #[test]
    fn a_warp_beacon_is_ready_only_once_chosen() {
        let hold = hold_with(&[(ItemKind::WarpBeacon, 1)]);
        let beacon = Some(ItemKind::WarpBeacon);
        assert_eq!(ready_item(ReadyItem(None), carried(&hold)), None);
        assert_eq!(
            ready_item(ReadyItem(Some(ItemKind::Rocket)), carried(&hold)),
            None
        );
        assert_eq!(ready_item(ReadyItem(beacon), carried(&hold)), beacon);
    }

    #[test]
    fn slices_go_clockwise_from_the_top() {
        assert!(slice_direction(ItemKind::ALL[0]).distance(Vec2::Y) < 1e-5);
        assert!(slice_direction(ItemKind::ALL[1]).x > 0.0);
        assert!(slice_direction(*ItemKind::ALL.last().unwrap()).x < 0.0);
    }
}
