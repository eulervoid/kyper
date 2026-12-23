//! What a ship's colour ([`ShipColor`]) looks like: the paint of its hull's livery and its
//! turret's barrel, and the icons of the modules that wear it.
//!
//! The colours are paint, seen by the light that falls on it, so the palette is chosen to be fair
//! as well as easy to tell apart: all about equally bright, none like the Guards' ice violet, and
//! none like what glows on the field (crystals, warning lamps, mines).

use bevy::prelude::*;
use kyper_sim::prelude::*;

pub fn paint(color: ShipColor) -> Color {
    match color {
        ShipColor::Cyan => Color::srgb(0.3, 0.8, 1.0),
        ShipColor::Azure => Color::srgb(0.46, 0.64, 1.0),
        ShipColor::Teal => Color::srgb(0.12, 0.73, 0.69),
        ShipColor::Green => Color::srgb(0.28, 0.76, 0.42),
        ShipColor::Lime => Color::srgb(0.6, 0.82, 0.26),
        ShipColor::Yellow => Color::srgb(0.88, 0.83, 0.36),
        ShipColor::Orange => Color::srgb(0.98, 0.57, 0.2),
        ShipColor::Vermilion => Color::srgb(1.0, 0.43, 0.35),
        ShipColor::Pink => Color::srgb(1.0, 0.62, 0.77),
        ShipColor::Ivory => Color::srgb(0.8, 0.76, 0.67),
    }
}

pub fn name(color: ShipColor) -> &'static str {
    match color {
        ShipColor::Cyan => "CYAN",
        ShipColor::Azure => "AZURE",
        ShipColor::Teal => "TEAL",
        ShipColor::Green => "GREEN",
        ShipColor::Lime => "LIME",
        ShipColor::Yellow => "YELLOW",
        ShipColor::Orange => "ORANGE",
        ShipColor::Vermilion => "VERMILION",
        ShipColor::Pink => "PINK",
        ShipColor::Ivory => "IVORY",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guards::GUARD_ACCENT;
    use crate::render::{CRYSTAL_COLOR, EXOTIC_CRYSTAL_COLOR, RARE_CRYSTAL_COLOR};

    /// How different two colours look (the distance in Oklab).
    fn difference(a: Color, b: Color) -> f32 {
        let [a, b] = [a, b].map(|color| Oklaba::from(color).to_vec3());
        a.distance(b)
    }

    #[test]
    fn the_colors_are_easy_to_tell_apart() {
        for (index, &color) in ShipColor::ALL.iter().enumerate() {
            for &other in &ShipColor::ALL[index + 1..] {
                let difference = difference(paint(color), paint(other));
                assert!(difference > 0.09, "{color:?}, {other:?}: {difference}");
            }
        }
    }

    #[test]
    fn no_color_passes_for_the_guards_or_a_crystal() {
        let taken = [
            (GUARD_ACCENT, 0.11),
            (CRYSTAL_COLOR, 0.11),
            (EXOTIC_CRYSTAL_COLOR, 0.11),
            // Yellow and orange lie on either side of it.
            (RARE_CRYSTAL_COLOR, 0.07),
        ];
        for color in ShipColor::ALL {
            for (taken, least) in taken {
                let difference = difference(paint(color), taken);
                assert!(difference > least, "{color:?}, {taken:?}: {difference}");
            }
        }
    }

    /// So that none is much easier to make out than another, in the light or out of it.
    #[test]
    fn the_colors_are_about_equally_bright() {
        for color in ShipColor::ALL {
            let luminance = paint(color).to_linear().luminance();
            assert!((0.33..0.65).contains(&luminance), "{color:?}: {luminance}");
        }
    }
}
