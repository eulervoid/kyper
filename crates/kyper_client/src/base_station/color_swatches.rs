//! The colours a ship comes in, a swatch each under its drawing on the LOADOUT tab
//! (`docs/PLAN.md` §11.8). Confirming on one or clicking it paints the shown player's ship, the
//! free one and their own alike: their profile keeps it (`ProfileRequest::SetShipColor`).

use bevy::{
    input_focus::InputFocus, picking::hover::Hovered, prelude::*, ui::InteractionDisabled,
    ui_widgets::Activate,
};
use kyper_net::protocol::ProfileRequest;
use kyper_sim::prelude::*;

use super::ship_drawing::SHEET_SIZE;
use super::{Description, Profiles, ShownPlayer};
use crate::livery;
use crate::ui::{self, colors};

/// Paints the ship in its colour.
#[derive(Component, Debug, Clone, Copy)]
pub(super) struct ColorSwatch(pub(super) ShipColor);

const SWATCH_HEIGHT: f32 = 16.0;

pub(super) fn spawn_color_swatches(parent: &mut ChildSpawnerCommands) {
    parent
        .spawn(Node {
            width: px(SHEET_SIZE.x),
            height: px(SWATCH_HEIGHT),
            flex_shrink: 0.0,
            column_gap: px(3),
            ..default()
        })
        .with_children(|row| {
            for color in ShipColor::ALL {
                row.spawn(color_swatch(color)).observe(paint_ship);
            }
        });
}

fn color_swatch(color: ShipColor) -> impl Bundle {
    (
        ColorSwatch(color),
        Description {
            name: livery::name(color),
            text: "PAINTS YOUR SHIP, THE FREE ONE TOO. NO COLOUR IS EASIER OR HARDER TO SEE.",
        },
        ui::MenuItem,
        ui::OwnHighlight,
        Hovered::default(),
        // Until there is a profile to keep it.
        InteractionDisabled,
        Node {
            flex_grow: 1.0,
            flex_basis: px(0),
            padding: UiRect::all(px(2)),
            border: UiRect::all(px(1)),
            ..default()
        },
        BorderColor::all(Color::NONE),
        Outline::new(px(1), px(0), Color::NONE),
        children![(
            Node {
                flex_grow: 1.0,
                ..default()
            },
            BackgroundColor(livery::paint(color)),
            Pickable::IGNORE,
        )],
    )
}

pub(super) fn paint_ship(
    activate: On<Activate>,
    swatches: Query<&ColorSwatch>,
    player: Res<ShownPlayer>,
    mut profiles: Profiles,
) {
    if let Ok(&ColorSwatch(color)) = swatches.get(activate.entity) {
        profiles.change(player.0, [ProfileRequest::SetShipColor(color)]);
    }
}

/// Framed like the slots of the drawing: the ship's colour stands out, the focused one is framed
/// twice.
pub(super) fn show_color_swatches(
    mut commands: Commands,
    focus: Res<InputFocus>,
    player: Res<ShownPlayer>,
    profiles: Profiles,
    mut swatches: Query<(
        Entity,
        &ColorSwatch,
        &Hovered,
        Has<InteractionDisabled>,
        &mut BorderColor,
        &mut Outline,
    )>,
) {
    let current = profiles.get(player.0).map(|profile| profile.ship_color);
    for (entity, &ColorSwatch(color), hovered, disabled, mut border, mut outline) in &mut swatches {
        ui::enable(&mut commands, entity, disabled, current.is_some());
        let focused = focus.get() == Some(entity);
        let frame = if focused {
            colors::FOCUS
        } else if current == Some(color) {
            colors::EMPHASIS
        } else if hovered.get() {
            colors::TEXT
        } else {
            Color::NONE
        };
        border.set_if_neq(BorderColor::all(frame));
        let second_frame = if focused { frame } else { Color::NONE };
        if outline.color != second_frame {
            outline.color = second_frame;
        }
    }
}
