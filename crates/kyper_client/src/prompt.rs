//! Lines of text with buttons drawn in them: `prompt![button, " TO DOCK"]`. Whatever names a
//! button on screen is a [`PromptText`], in the HUD and in the menus.
//!
//! A cap is an [`InlineImage`] of the text, so it flows, wraps and lines up with the words. In
//! the layout it takes up only its width: it is a little taller than the letters, and would
//! push the line apart. [`place_caps`] then gives it its height, over the space between lines.

use std::borrow::Cow;
use std::fmt;

use bevy::prelude::*;
use bevy::text::{LetterSpacing, TextLayoutInfo, detect_text_needs_rerender};
use bevy::ui::widget::text_system;
use bevy::ui::{ComputedUiRenderTargetInfo, UiSystems};

use crate::button_labels::ButtonCap;
use crate::icons::{CAP_BASELINE, Icon, IconImages};

pub fn plugin(app: &mut App) {
    app.add_systems(
        PostUpdate,
        (
            (tint_prompts, build_prompts)
                .chain()
                .after(UiSystems::Propagate)
                .before(UiSystems::Content)
                .before(detect_text_needs_rerender),
            place_caps.in_set(UiSystems::PostLayout).after(text_system),
        ),
    );
}

/// What a text node says, buttons included. It fills the node's [`Text`], in the node's font
/// and colour, so set this one instead.
#[derive(Component, Debug, Default, Clone, PartialEq, Eq)]
#[require(Text)]
pub struct PromptText(Vec<PromptPart>);

#[derive(Debug, Clone, PartialEq, Eq)]
enum PromptPart {
    Text(String),
    Cap(ButtonCap),
}

/// A [`PromptText`] of texts, buttons and other prompts, one after the other.
macro_rules! prompt {
    ($($part:expr),* $(,)?) => {{
        let mut prompt = $crate::prompt::PromptText::default();
        $(prompt.push($part);)*
        prompt
    }};
}
pub(crate) use prompt;

impl PromptText {
    pub fn push(&mut self, prompt: impl Into<PromptText>) {
        for part in prompt.into().0 {
            match (self.0.last_mut(), part) {
                (Some(PromptPart::Text(last)), PromptPart::Text(text)) => last.push_str(&text),
                (_, part) => self.0.push(part),
            }
        }
    }

    pub fn joined(
        prompts: impl IntoIterator<Item = impl Into<PromptText>>,
        separator: &str,
    ) -> Self {
        let mut joined = PromptText::default();
        for (index, prompt) in prompts.into_iter().enumerate() {
            if index > 0 {
                joined.push(separator);
            }
            joined.push(prompt);
        }
        joined
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl From<String> for PromptText {
    fn from(text: String) -> Self {
        if text.is_empty() {
            return PromptText::default();
        }
        PromptText(vec![PromptPart::Text(text)])
    }
}

impl From<&str> for PromptText {
    fn from(text: &str) -> Self {
        text.to_string().into()
    }
}

impl From<Cow<'_, str>> for PromptText {
    fn from(text: Cow<str>) -> Self {
        text.into_owned().into()
    }
}

impl From<ButtonCap> for PromptText {
    fn from(cap: ButtonCap) -> Self {
        PromptText(vec![PromptPart::Cap(cap)])
    }
}

/// Written out, with the buttons' names in brackets: `[A] TO DOCK`.
impl fmt::Display for PromptText {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        for part in &self.0 {
            match part {
                PromptPart::Text(text) => formatter.write_str(text)?,
                PromptPart::Cap(cap) => write!(formatter, "[{cap}]")?,
            }
        }
        Ok(())
    }
}

/// A button in a prompt, `size` physical px large.
#[derive(Component)]
struct PromptCap {
    size: UVec2,
    /// From its top edge down to the line that the letters stand on, in physical px.
    baseline: f32,
}

/// The height (logical px) of a cap in the layout: next to nothing, but an empty box isn't drawn.
const LAYOUT_HEIGHT: f32 = 1.0;

/// Splits each prompt that changed, or is on another screen, into the spans and images of its
/// text node.
#[allow(clippy::type_complexity)]
fn build_prompts(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut drawn: ResMut<IconImages>,
    mut prompts: Query<
        (
            Entity,
            &PromptText,
            &mut Text,
            &TextFont,
            &TextColor,
            &ComputedUiRenderTargetInfo,
        ),
        Or<(
            Changed<PromptText>,
            Changed<TextFont>,
            Changed<ComputedUiRenderTargetInfo>,
        )>,
    >,
) {
    for (entity, prompt, mut text, font, color, target) in &mut prompts {
        let (first, rest) = match prompt.0.split_first() {
            Some((PromptPart::Text(first), rest)) => (first.as_str(), rest),
            Some((PromptPart::Cap(_), _)) | None => ("", &prompt.0[..]),
        };
        // Also if it stays the same: its spans may not, and the layout doesn't notice the last
        // one go.
        text.0 = first.to_string();
        let mut node = commands.entity(entity);
        node.despawn_related::<Children>();
        if rest.is_empty() {
            continue;
        }
        let scale = target.scale_factor();
        let has_text = |part: &PromptPart| matches!(part, PromptPart::Text(_));
        let only_caps = !prompt.0.iter().any(has_text);
        node.with_children(|parts| {
            // Only text gives a line its height and the place of its letters: a space without a
            // width does. At the end the layout would leave it out.
            if only_caps && let FontSize::Px(font_size) = font.font_size {
                let spacing = LetterSpacing::Px(-font_size * SPACE_WIDTH);
                parts.spawn((TextSpan::new("\u{a0}"), font.clone(), spacing));
            }
            for part in rest {
                match part {
                    PromptPart::Text(text) => {
                        parts.spawn((TextSpan::new(text), font.clone(), *color));
                    }
                    PromptPart::Cap(cap) => {
                        let icon = Icon::Cap(*cap);
                        let size = (icon.size() * scale).round().as_uvec2();
                        if size.min_element() == 0 {
                            continue;
                        }
                        parts.spawn((
                            PromptCap {
                                size,
                                baseline: (CAP_BASELINE * scale).round(),
                            },
                            InlineImage {
                                color: color.0,
                                image: drawn.image(&mut images, icon, size, scale),
                                width: Some(size.x as f32 / scale),
                                height: Some(LAYOUT_HEIGHT),
                                ..default()
                            },
                        ));
                    }
                }
            }
        });
    }
}

/// How wide a space of the pixel font is, of its size (7 px at 11 px).
const SPACE_WIDTH: f32 = 7.0 / 11.0;

/// The parts of a prompt take on its colour as it changes.
fn tint_prompts(
    prompts: Query<(&TextColor, &Children), (With<PromptText>, Changed<TextColor>)>,
    mut spans: Query<&mut TextColor, (With<TextSpan>, Without<PromptText>)>,
    mut caps: Query<&mut InlineImage, With<PromptCap>>,
) {
    for (color, children) in &prompts {
        for &child in children {
            if let Ok(mut span) = spans.get_mut(child) {
                span.set_if_neq(*color);
            }
            if let Ok(mut cap) = caps.get_mut(child)
                && cap.color != color.0
            {
                cap.color = color.0;
            }
        }
    }
}

/// Gives the caps of each text that was laid out their full size, on whole pixels: the layout
/// put the foot of their boxes on the line the letters stand on.
fn place_caps(
    mut texts: Query<&mut TextLayoutInfo, (With<PromptText>, Changed<TextLayoutInfo>)>,
    caps: Query<&PromptCap>,
) {
    for mut layout in &mut texts {
        for (entity, _, rect) in &mut layout.inline_boxes {
            if let Ok(cap) = caps.get(*entity) {
                let top_left = Vec2::new(rect.min.x.round(), rect.max.y.round() - cap.baseline);
                *rect = Rect::from_corners(top_left, top_left + cap.size.as_vec2());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::button_labels::FaceCap;

    const CROSS: ButtonCap = ButtonCap::Face(FaceCap::Cross);

    #[test]
    fn neighbouring_texts_are_one_part() {
        let hint = prompt![CROSS, " SELL", String::from(" ALL"), ""];
        assert_eq!(hint, prompt![CROSS, " SELL ALL"]);
        let line = PromptText::joined([hint, prompt!["NOTHING"]], "   ");
        assert_eq!(line, prompt![CROSS, " SELL ALL   NOTHING"]);
        assert_eq!(line.to_string(), "[CROSS] SELL ALL   NOTHING");
        assert!(prompt!["", String::new()].is_empty());
    }

    /// The parts follow the prompt and its colour, and nothing is left of the last one.
    #[test]
    fn a_prompt_builds_its_text_node() {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>()
            .init_resource::<IconImages>()
            .add_systems(Update, (tint_prompts, build_prompts).chain());
        let target = ComputedUiRenderTargetInfo::default();
        let node = app
            .world_mut()
            .spawn((prompt!["HOLD ", CROSS, " TO STRAFE"], target))
            .id();
        app.update();
        let spans = |app: &mut App| {
            let world = app.world_mut();
            let mut spans = world.query::<&TextSpan>();
            let spans: Vec<String> = spans.iter(world).map(|span| span.0.clone()).collect();
            let mut caps = world.query::<&InlineImage>();
            let caps: Vec<Color> = caps.iter(world).map(|cap| cap.color).collect();
            (world.get::<Text>(node).unwrap().0.clone(), spans, caps)
        };
        let strafe = vec![" TO STRAFE".to_string()];
        assert_eq!(
            spans(&mut app),
            ("HOLD ".into(), strafe.clone(), vec![Color::WHITE])
        );

        let dim = Color::srgba(1.0, 0.0, 0.0, 0.5);
        app.world_mut().entity_mut(node).insert(TextColor(dim));
        app.update();
        assert_eq!(spans(&mut app), ("HOLD ".into(), strafe, vec![dim]));

        app.world_mut().entity_mut(node).insert(prompt!["DONE"]);
        app.update();
        assert_eq!(spans(&mut app), ("DONE".into(), vec![], vec![]));
    }
}
