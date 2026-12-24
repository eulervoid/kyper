//! The font of headlines: screen titles, how a run ended and what it came to. All other text
//! is Departure Mono ([`UiFont`](crate::ui::UiFont)).
//!
//! Two fonts are on trial ([`HeadlineFont`]): switch between them in F2, or start with one by
//! `KYPER_HEADLINE_FONT=flux|m42`. Flux only has letters, digits and `, - . @`, so
//! headlines keep to those.

use bevy::{
    ecs::system::SystemParam,
    prelude::*,
    text::{FontSmoothing, FontVariationTag, FontVariations},
    ui::UiSystems,
};

#[derive(Resource, Reflect, Debug, Default, Clone, Copy, PartialEq, Eq)]
#[reflect(Resource)]
pub enum HeadlineFont {
    /// Flux: thin rounded lines, a variable font whose width depends on the
    /// [`HeadlineKind`].
    #[default]
    Flux,
    /// M42 Flight 721: wide, heavy pixel letters.
    M42,
}

impl HeadlineFont {
    /// `KYPER_HEADLINE_FONT=flux|m42`.
    fn from_env() -> Option<Self> {
        match std::env::var("KYPER_HEADLINE_FONT").ok()?.as_str() {
            "flux" => Some(Self::Flux),
            "m42" => Some(Self::M42),
            other => {
                warn!("KYPER_HEADLINE_FONT={other}: expected flux or m42");
                None
            }
        }
    }

    /// The font size (px) that draws capitals about as tall in either font. M42 is
    /// pixel-exact at multiples of 8 px.
    fn px(self, size: HeadlineSize) -> f32 {
        match (self, size) {
            (Self::Flux, HeadlineSize::Header) => 31.8,
            (Self::Flux, HeadlineSize::Title) => 22.0,
            (Self::Flux, HeadlineSize::Outcome) => 33.0,
            (Self::M42, HeadlineSize::Header) => 24.0,
            (Self::M42, HeadlineSize::Title) => 16.0,
            (Self::M42, HeadlineSize::Outcome) => 24.0,
        }
    }

    /// How far (px) to draw capitals below where the font puts them, so they are centred in
    /// their line: both fonts leave more room below the capitals than above.
    fn drop(self, size: HeadlineSize) -> f32 {
        match (self, size) {
            (Self::Flux, HeadlineSize::Header) => 2.0,
            (Self::Flux, HeadlineSize::Title) => 1.0,
            (Self::Flux, HeadlineSize::Outcome) => 2.0,
            (Self::M42, HeadlineSize::Header) => 6.0,
            (Self::M42, HeadlineSize::Title) => 4.0,
            (Self::M42, HeadlineSize::Outcome) => 6.0,
        }
    }
}

/// Marks a text as a headline of this size, for [`apply_headline_font`].
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadlineSize {
    /// The base station's title, beside the tab buttons (24 px): Flux's thin capitals are a
    /// little smaller (22 px), M42's as tall.
    Header,
    /// Titles and the amounts of sums.
    Title,
    /// How a run ended, the largest text of the game.
    Outcome,
}

/// What a headline says, for [`apply_headline_font`].
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadlineKind {
    Words,
    /// A number, with its unit.
    Number,
}

impl HeadlineKind {
    /// How wide Flux draws it, from 300 (condensed) to 900 (ultra expanded). The wider Flux
    /// is, the more its 1 looks like its 7: both become mostly the bar along their top.
    fn flux_width(self) -> f32 {
        match self {
            Self::Words => 500.0,
            Self::Number => 300.0,
        }
    }
}

/// The files of the [`HeadlineFont`]s.
#[derive(Resource)]
struct HeadlineFontHandles {
    flux: Handle<Font>,
    m42: Handle<Font>,
}

impl FromWorld for HeadlineFontHandles {
    fn from_world(world: &mut World) -> Self {
        let assets = world.resource::<AssetServer>();
        Self {
            flux: assets.load("fonts/FluxVF.ttf"),
            m42: assets.load("fonts/m42.TTF"),
        }
    }
}

/// The file of the chosen [`HeadlineFont`].
#[derive(SystemParam)]
pub struct ChosenHeadlineFont<'w> {
    font: Res<'w, HeadlineFont>,
    handles: Res<'w, HeadlineFontHandles>,
    asset_server: Res<'w, AssetServer>,
}

impl ChosenHeadlineFont<'_> {
    pub fn is_loading(&self) -> bool {
        let handle = match *self.font {
            HeadlineFont::Flux => &self.handles.flux,
            HeadlineFont::M42 => &self.handles.m42,
        };
        self.asset_server.load_state(handle).is_loading()
    }
}

pub fn plugin(app: &mut App) {
    app.register_type::<HeadlineFont>()
        .insert_resource(HeadlineFont::from_env().unwrap_or_default())
        .init_resource::<HeadlineFontHandles>()
        .add_systems(PostUpdate, apply_headline_font.before(UiSystems::Prepare));
}

pub fn headline(
    text: impl Into<String>,
    kind: HeadlineKind,
    size: HeadlineSize,
    color: Color,
) -> impl Bundle {
    (Text::new(text), kind, size, TextColor(color))
}

/// Sets the headlines in the chosen font: new ones, and all of them when it changes.
fn apply_headline_font(
    font: Res<HeadlineFont>,
    handles: Res<HeadlineFontHandles>,
    mut headlines: Query<(
        &HeadlineKind,
        Ref<HeadlineSize>,
        &mut TextFont,
        &mut UiTransform,
    )>,
) {
    for (kind, size, mut text_font, mut transform) in &mut headlines {
        if !font.is_changed() && !size.is_added() {
            continue;
        }
        transform.translation = Val2::px(0.0, font.drop(*size));
        let base = TextFont::from_font_size(font.px(*size));
        *text_font = match *font {
            HeadlineFont::Flux => TextFont {
                font: handles.flux.clone().into(),
                font_variations: FontVariations::builder()
                    .set(FontVariationTag::WIDTH, kind.flux_width())
                    .build(),
                ..base
            },
            HeadlineFont::M42 => TextFont {
                font: handles.m42.clone().into(),
                font_smoothing: FontSmoothing::None,
                ..base
            },
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_the_font_updates_headlines_on_screen() {
        let mut app = App::new();
        app.insert_resource(HeadlineFont::Flux)
            .insert_resource(HeadlineFontHandles {
                flux: Handle::default(),
                m42: Handle::default(),
            })
            .add_systems(Update, apply_headline_font);
        let mut spawn = |text: &str, kind| {
            let color = crate::ui::colors::TEXT;
            let bundle = headline(text, kind, HeadlineSize::Title, color);
            app.world_mut().spawn(bundle).id()
        };
        let words = spawn("PAUSED", HeadlineKind::Words);
        let number = spawn("712 CR", HeadlineKind::Number);
        let flux_width = |width: f32| {
            FontVariations::builder()
                .set(FontVariationTag::WIDTH, width)
                .build()
        };
        for font in [HeadlineFont::Flux, HeadlineFont::M42, HeadlineFont::Flux] {
            app.insert_resource(font);
            app.update();
            let (words_width, number_width) = match font {
                HeadlineFont::Flux => (flux_width(500.0), flux_width(300.0)),
                HeadlineFont::M42 => (FontVariations::default(), FontVariations::default()),
            };
            for (headline, width) in [(words, words_width), (number, number_width)] {
                let text_font = app.world().get::<TextFont>(headline).unwrap();
                assert_eq!(
                    text_font.font_size,
                    FontSize::Px(font.px(HeadlineSize::Title))
                );
                assert_eq!(text_font.font_variations, width);
            }
        }
    }
}
