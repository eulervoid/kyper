//! Lists that scroll, with the wheel or by dragging a thin scrollbar that only shows while there
//! is more than fits: on the LOADOUT and TRADE tabs, in the results and in the inventory overlay.
//!
//! A list of [`MenuItem`] rows also follows the focus. Rows scrolled out of view lie behind the
//! rest of the panel, where the automatic navigation would find them, so the tabs lead the focus
//! by hand, with [`ListedRows`].

use bevy::{
    ecs::system::SystemParam,
    input_focus::{InputFocus, directional_navigation::DirectionalNavigationMap},
    math::CompassOctant,
    prelude::*,
    ui::{UiGlobalTransform, UiSystems},
    ui_widgets::{ControlOrientation, ScrollArea, ScrollIntoView, Scrollbar, ScrollbarThumb},
};

use crate::ui::{GAP, MenuItem, colors};

pub fn plugin(app: &mut App) {
    app.add_systems(Update, show_scrollbars)
        .add_systems(PostUpdate, scroll_to_focused_row.after(UiSystems::Layout));
}

/// How wide the scrollbar is drawn, and how wide the area is that takes the mouse.
const SCROLLBAR_WIDTH: f32 = 2.0;
const SCROLLBAR_GRAB_WIDTH: f32 = 8.0;
const SCROLLBAR_GAP: f32 = 3.0;
/// The room a list's scrollbar takes beside its rows.
pub const SCROLLBAR_SPACE: f32 = SCROLLBAR_GAP + SCROLLBAR_GRAB_WIDTH;
/// The margin of a column whose list reaches down to the rule under the page.
pub const DOWN_TO_RULE: UiRect = UiRect {
    bottom: Val::Px(-GAP),
    ..UiRect::ZERO
};

/// The parent of rows that scroll.
#[derive(Component)]
pub struct ScrollList;

/// A list, marked by `marker`, that takes the height its column has left, with its scrollbar.
/// Returns the parent of its rows.
pub fn spawn_scroll_list(column: &mut ChildSpawnerCommands, marker: impl Bundle) -> Entity {
    let mut rows = Entity::PLACEHOLDER;
    column
        .spawn(Node {
            flex_grow: 1.0,
            flex_basis: px(0),
            min_height: px(0),
            column_gap: px(SCROLLBAR_GAP),
            ..default()
        })
        .with_children(|area| {
            rows = area
                .spawn((
                    marker,
                    ScrollList,
                    ScrollArea,
                    Node {
                        flex_grow: 1.0,
                        flex_basis: px(0),
                        min_height: px(0),
                        flex_direction: FlexDirection::Column,
                        overflow: Overflow::scroll_y(),
                        ..default()
                    },
                ))
                .id();
            area.spawn((
                Scrollbar::new(rows, ControlOrientation::Vertical, GAP),
                Node {
                    width: px(SCROLLBAR_GRAB_WIDTH),
                    flex_shrink: 0.0,
                    ..default()
                },
                // The thumb fills the whole area; only its right edge is drawn.
                children![(
                    ScrollbarThumb {
                        border: UiRect::right(px(SCROLLBAR_WIDTH)),
                        ..default()
                    },
                    BorderColor::all(colors::SCROLLBAR),
                )],
            ));
        });
    rows
}

/// A scrollbar shows only while there is something to scroll.
fn show_scrollbars(
    mut scrollbars: Query<(&Scrollbar, &mut Visibility)>,
    lists: Query<&ComputedNode, With<ScrollList>>,
) {
    for (scrollbar, mut visibility) in &mut scrollbars {
        let Ok(list) = lists.get(scrollbar.target) else {
            continue;
        };
        // Sizes are rounded to whole pixels.
        let scrolls = list.content_size().y > list.size().y + 1.0;
        visibility.set_if_neq(match scrolls {
            true => Visibility::Inherited,
            false => Visibility::Hidden,
        });
    }
}

/// Scrolls a list by `distance` (logical px), down if positive, as far as it goes.
pub fn scroll_by(position: &mut ScrollPosition, list: &ComputedNode, distance: f32) {
    let hidden = (list.content_size().y - list.size().y) * list.inverse_scale_factor();
    position.y = (position.y + distance).clamp(0.0, hidden.max(0.0));
}

/// Keeps the focused row in view as the focus moves; the wheel may scroll it out again.
fn scroll_to_focused_row(
    focus: Res<InputFocus>,
    rows: Query<&ChildOf, With<MenuItem>>,
    lists: Query<(), With<ScrollList>>,
    mut commands: Commands,
) {
    if focus.is_changed()
        && let Some(entity) = focus.get()
        && rows
            .get(entity)
            .is_ok_and(|row| lists.contains(row.parent()))
    {
        commands.trigger(ScrollIntoView { entity });
    }
}

/// The rows of the lists, and where they are on the screen.
#[derive(SystemParam)]
pub struct ListedRows<'w, 's> {
    lists: Query<
        'w,
        's,
        (
            &'static Children,
            &'static ComputedNode,
            &'static UiGlobalTransform,
        ),
        With<ScrollList>,
    >,
    items: Query<'w, 's, (&'static ComputedNode, &'static UiGlobalTransform), With<MenuItem>>,
}

impl ListedRows<'_, '_> {
    /// The rows of `list`, top to bottom.
    pub fn of(&self, list: Entity) -> Vec<Entity> {
        let Ok((children, ..)) = self.lists.get(list) else {
            return Vec::new();
        };
        let rows = children.iter().filter(|&row| self.items.contains(row));
        rows.collect()
    }

    /// How far down the screen an item is.
    pub fn height_of(&self, item: Entity) -> Option<f32> {
        let (_, transform) = self.items.get(item).ok()?;
        Some(transform.translation.y)
    }

    /// The rows of `list` that aren't scrolled out of view, with their heights.
    pub fn visible(&self, list: Entity) -> Vec<(Entity, f32)> {
        let Ok((_, area, area_transform)) = self.lists.get(list) else {
            return Vec::new();
        };
        let visible = self.of(list).into_iter().filter_map(|row| {
            let (node, transform) = self.items.get(row).ok()?;
            let from_middle = (transform.translation.y - area_transform.translation.y).abs();
            let is_visible = from_middle < area.size().y / 2.0 && !node.is_empty();
            is_visible.then_some((row, transform.translation.y))
        });
        visible.collect()
    }

    /// The visible row of `list` nearest to the height of `item`.
    pub fn beside(&self, list: Entity, item: Entity) -> Option<Entity> {
        let height = self.height_of(item)?;
        let visible = self.visible(list).into_iter();
        visible
            .min_by(|(_, a), (_, b)| (a - height).abs().total_cmp(&(b - height).abs()))
            .map(|(row, _)| row)
    }

    /// Links the rows of `list` up and down, the first one to `above` and the last one to `below`.
    pub fn link(
        &self,
        list: Entity,
        above: Option<Entity>,
        below: Entity,
        navigation: &mut DirectionalNavigationMap,
    ) {
        let rows = self.of(list);
        for pair in rows.windows(2) {
            navigation.add_symmetrical_edge(pair[0], pair[1], CompassOctant::South);
        }
        if let (Some(&first), Some(&last)) = (rows.first(), rows.last()) {
            lead(navigation, first, CompassOctant::North, above);
            navigation.add_edge(last, below, CompassOctant::South);
        }
    }
}

/// Leads the focus from `item` to `to`, or nowhere that way.
pub fn lead(
    navigation: &mut DirectionalNavigationMap,
    item: Entity,
    direction: CompassOctant,
    to: Option<Entity>,
) {
    match to {
        Some(to) => navigation.add_edge(item, to, direction),
        None => navigation.block_edge(item, direction),
    }
}
