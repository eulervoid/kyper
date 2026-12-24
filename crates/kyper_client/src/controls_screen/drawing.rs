//! The drawing of the page's device, with what each part does in flight at its leaders. What the
//! focused row is on lights up.

use bevy::image::TRANSPARENT_IMAGE_HANDLE;
use bevy::input_focus::InputFocus;
use bevy::prelude::*;

use super::{ControlRow, ControlsPage, PageDevice, listing};
use crate::bindings::{BindingSet, ShipBindings};
use crate::icons::{DRAWING_SIZE, DrawnDevice, DrawnPart, LEADER_LABEL_WIDTH, LeaderSide};
use crate::input::SteeringByDevice;
use crate::match_menu::MENU_KEY;
use crate::ui::{TEXT_SIZE, UiFont, colors};

/// Holds the drawing's layers and its labels.
#[derive(Component)]
pub(super) struct DeviceDrawing;

/// An image of the drawing, and what is on it: drawn anew when that changes.
#[derive(Component, Debug, Default, PartialEq)]
pub(super) enum DrawingLayer {
    #[default]
    Blank,
    Device {
        device: DrawnDevice,
        in_use: Vec<KeyCode>,
        ui_scale: f32,
    },
    Lit {
        device: DrawnDevice,
        part: Option<DrawnPart>,
        ui_scale: f32,
    },
}

/// Which of the two layers it is.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LayerKind {
    /// Under the other, so what is printed on a part stays on top.
    Lit,
    Device,
}

/// The labels at the leaders' ends, of this device.
#[derive(Component)]
pub(super) struct LeaderLabels(DrawnDevice);

#[derive(Component)]
pub(super) struct LeaderLabel(DrawnPart);

pub(super) fn spawn_drawing(column: &mut ChildSpawnerCommands) {
    column
        .spawn((
            DeviceDrawing,
            Node {
                width: px(DRAWING_SIZE.x),
                height: px(DRAWING_SIZE.y),
                flex_shrink: 0.0,
                ..default()
            },
        ))
        .with_children(|drawing| {
            for (kind, color) in [
                (LayerKind::Lit, colors::FOCUS),
                (LayerKind::Device, colors::TEXT),
            ] {
                drawing.spawn((
                    kind,
                    DrawingLayer::default(),
                    ImageNode::new(TRANSPARENT_IMAGE_HANDLE).with_color(color),
                    Node {
                        position_type: PositionType::Absolute,
                        width: percent(100),
                        height: percent(100),
                        ..default()
                    },
                ));
            }
        });
}

/// The device, and what of it the focused row is on.
fn drawn(
    page: &PageDevice,
    focus: &InputFocus,
    rows: &Query<&ControlRow>,
) -> Option<(DrawnDevice, ShipBindings, Option<DrawnPart>)> {
    let set = page.set()?;
    let device = match set {
        BindingSet::KeyboardMouse => DrawnDevice::KeyboardMouse,
        BindingSet::Gamepad(layout) => DrawnDevice::Controller(layout),
    };
    let bindings = page.bindings.of_set(set);
    let part = focus
        .get()
        .and_then(|focused| rows.get(focused).ok())
        .and_then(|ControlRow(control)| control.part(&bindings));
    Some((device, bindings, part))
}

pub(super) fn draw_device(
    page: PageDevice,
    focus: Res<InputFocus>,
    rows: Query<&ControlRow>,
    mut layers: Query<(&LayerKind, &ComputedNode, &mut DrawingLayer, &mut ImageNode)>,
    mut images: ResMut<Assets<Image>>,
) {
    let Some((device, bindings, part)) = drawn(&page, &focus, &rows) else {
        return;
    };
    for (kind, computed, mut layer, mut image) in &mut layers {
        // Without a size it isn't laid out yet, so neither is its scale known.
        if computed.is_empty() {
            continue;
        }
        let ui_scale = 1.0 / computed.inverse_scale_factor;
        let wanted = match kind {
            LayerKind::Lit => DrawingLayer::Lit {
                device,
                part,
                ui_scale,
            },
            LayerKind::Device => DrawingLayer::Device {
                device,
                in_use: match device {
                    DrawnDevice::Controller(_) => Vec::new(),
                    DrawnDevice::KeyboardMouse => {
                        bindings.keys().chain([MENU_KEY, KeyCode::Enter]).collect()
                    }
                },
                ui_scale,
            },
        };
        if *layer == wanted {
            continue;
        }
        let drawn = match &wanted {
            DrawingLayer::Blank => continue,
            DrawingLayer::Device {
                device,
                in_use,
                ui_scale,
            } => Some(device.draw(in_use, *ui_scale)),
            DrawingLayer::Lit {
                device,
                part,
                ui_scale,
            } => part.map(|part| device.draw_lit(part, *ui_scale)),
        };
        // The default image is white.
        image.image = drawn.map_or(TRANSPARENT_IMAGE_HANDLE, |drawn| images.add(drawn));
        *layer = wanted;
    }
}

/// Puts the labels at the leaders of the device, and says what its parts do now.
pub(super) fn label_leaders(
    mut commands: Commands,
    page: PageDevice,
    font: Res<UiFont>,
    focus: Res<InputFocus>,
    rows: Query<&ControlRow>,
    steering: Res<SteeringByDevice>,
    drawings: Query<Entity, With<DeviceDrawing>>,
    groups: Query<(Entity, &LeaderLabels)>,
    labels: Query<(&LeaderLabel, &Children)>,
    mut texts: Query<(&mut Text, &mut TextColor)>,
) {
    let Some((device, bindings, lit)) = drawn(&page, &focus, &rows) else {
        return;
    };
    let Ok(drawing) = drawings.single() else {
        return;
    };
    let shown = groups.iter().next();
    if shown.is_none_or(|(_, labels)| labels.0 != device) {
        if let Some((old, _)) = shown {
            commands.entity(old).despawn();
        }
        commands
            .entity(drawing)
            .with_child((LeaderLabels(device), whole_drawing()));
        // Its labels come below, in the next frame.
        return;
    }
    let Some((group, _)) = shown else { return };
    if labels.is_empty() {
        commands.entity(group).with_children(|group| {
            for leader in device.leaders() {
                let at = leader.label_at();
                let (left, justify, align) = match leader.side {
                    LeaderSide::Left => (
                        at.x - LEADER_LABEL_WIDTH,
                        Justify::Right,
                        JustifyContent::FlexEnd,
                    ),
                    LeaderSide::Right => (at.x, Justify::Left, JustifyContent::FlexStart),
                };
                group.spawn((
                    LeaderLabel(leader.part),
                    Node {
                        position_type: PositionType::Absolute,
                        left: px(left),
                        top: px(at.y - LABEL_HEIGHT / 2.0),
                        width: px(LEADER_LABEL_WIDTH),
                        height: px(LABEL_HEIGHT),
                        justify_content: align,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    children![(
                        font.text("", TEXT_SIZE, colors::TEXT),
                        TextLayout::justify(justify),
                    )],
                ));
            }
        });
        return;
    }
    let scheme = match page.screen.opened().map(|open| open.page) {
        Some(ControlsPage::KeyboardMouse) => steering.keyboard_mouse,
        Some(ControlsPage::Controller) | None => steering.gamepad,
    };
    for (&LeaderLabel(part), children) in &labels {
        let used = listing::use_in_flight(part, &bindings, scheme);
        let color = match (lit == Some(part), used.is_empty()) {
            (true, _) => colors::FOCUS,
            (false, true) => colors::DISABLED_TEXT,
            (false, false) => colors::SECONDARY_TEXT,
        };
        for &child in children {
            if let Ok((mut text, mut text_color)) = texts.get_mut(child) {
                let shown = if used.is_empty() { "-" } else { &used };
                crate::ui::set_text(&mut text, shown);
                text_color.set_if_neq(TextColor(color));
            }
        }
    }
}

/// Room for two lines.
const LABEL_HEIGHT: f32 = 30.0;

fn whole_drawing() -> Node {
    Node {
        position_type: PositionType::Absolute,
        width: percent(100),
        height: percent(100),
        ..default()
    }
}
