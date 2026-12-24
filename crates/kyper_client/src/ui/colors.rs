//! All colours of the menus and the HUD, named by what they are for. Change one here and
//! everything that belongs to it follows.
//!
//! The colours of things in the world (items, weapons, ships) are not here: the UI shows them
//! as they are drawn on the field (`crate::render`, `crate::icons::accent_color`). Crystals
//! are the exception: they glow in the colours of the classes of rarity.

use bevy::prelude::*;
use kyper_sim::prelude::Rarity;

// The colours.

/// Text, and what the HUD highlights.
pub const TEXT: Color = rgb(0xeeeeee);
/// Labels, hints and other text that steps back.
pub const SECONDARY_TEXT: Color = rgb(0x8f8f80);
/// The menus' panels, a little see-through.
pub const MENU_BACKGROUND: Color = faded(rgb(0x1a1a1a), 0.92);
/// The HUD's panels, over the game.
pub const HUD_BACKGROUND: Color = faded(rgb(0x050505), 0.55);
/// What has the focus: Enter or the confirm button acts on it.
pub const FOCUS: Color = rgb(0xb9c8b8);
/// What stands out from the text around it: a setting being adjusted, a pressed button,
/// what a choice would change, news.
pub const EMPHASIS: Color = rgb(0xd8c8b4);
/// A run that ended well: EXTRACTED.
pub const SUCCESS: Color = rgb(0x74cc80);
/// A run that ended badly, and what it cost: DESTROYED, STRANDED, LOST.
pub const LOSS: Color = rgb(0xe2574a);
/// Notices that say why something can't be done.
pub const REFUSAL: Color = rgb(0xff9940);
/// The shield's gauge.
pub const SHIELD: Color = rgb(0x73ccff);
/// A damaged part on a ship's plan; the worse, the stronger.
pub const DAMAGED_PART: Color = rgb(0xffb833);
/// The classes of rarity ([`rarity`]). Crystals glow in the first three.
pub const COMMON: Color = rgb(0x66ffcc);
pub const RARE: Color = rgb(0xffb847);
pub const EXOTIC: Color = rgb(0xd966ff);
/// Electric lemon: a blue would look like [`EXOTIC`] to many colour-blind players, a pink too
/// much like it and like [`LOSS`] to everyone.
pub const LEGENDARY: Color = rgb(0xeaff4d);
/// Laid over the game behind the in-match menu.
pub const GAME_DIMMER: Color = faded(rgb(0x000000), 0.5);

// Derived from them. A variant can also get a colour of its own.

/// The local players' names.
pub const LOCAL_PLAYER: Color = EMPHASIS;
/// On a fill of [`FOCUS`], [`EMPHASIS`] or [`OPEN_TAB`].
pub const TEXT_ON_HIGHLIGHT: Color = faded(MENU_BACKGROUND, 1.0);
pub const SECONDARY_TEXT_ON_HIGHLIGHT: Color = faded(TEXT_ON_HIGHLIGHT, 0.7);
pub const DISABLED_TEXT: Color = faded(TEXT, 0.3);
pub const DISABLED_TEXT_ON_HIGHLIGHT: Color = faded(TEXT_ON_HIGHLIGHT, 0.65);
pub const OPEN_TAB: Color = TEXT;
/// Rules and frames.
pub const LINE: Color = faded(TEXT, 0.28);
/// A list's scrollbar: brighter than a line, as it is as thin as one.
pub const SCROLLBAR: Color = faded(TEXT, 0.5);
/// The marks at the corners of all panels.
pub const CORNER_MARK: Color = faded(TEXT, 0.5);
/// The filled part of the menus' bars, and the scale it stands on.
pub const BAR: Color = FOCUS;
pub const BAR_SCALE: Color = faded(TEXT, 0.18);
/// How full a button is that is held to press it, and the same while it has the focus.
pub const HOLD_FILL: Color = faded(FOCUS, 0.35);
pub const HOLD_FILL_ON_HIGHLIGHT: Color = TEXT;
/// The sheet the ship is drawn on: a line every metre, and its centre line.
pub const DRAWING_GRID: Color = faded(TEXT, 0.08);
pub const DRAWING_CENTRE_LINE: Color = faded(TEXT, 0.33);

/// The HUD's ordinary values and icons.
pub const HUD_TEXT: Color = faded(TEXT, 0.5);
/// What needs the player's attention.
pub const HUD_HIGHLIGHT: Color = TEXT;
/// On a fill of [`HUD_HIGHLIGHT`] or of an item's colour.
pub const HUD_TEXT_ON_HIGHLIGHT: Color = faded(HUD_BACKGROUND, 1.0);
/// What says that there is nothing.
pub const HUD_NOTE: Color = faded(TEXT, 0.3);
/// Items the hold has none of.
pub const HUD_DISABLED_TEXT: Color = faded(SECONDARY_TEXT, 0.4);
/// Rules, frames and headings.
pub const HUD_LINE: Color = faded(SECONDARY_TEXT, 0.6);
/// The empty part of a gauge.
pub const HUD_TRACK: Color = faded(SECONDARY_TEXT, 0.15);
/// A part on a ship's plan while it is whole, and the outline of a broken one (its notice
/// too).
pub const WHOLE_PART: Color = faded(TEXT, 0.35);
pub const BROKEN_PART: Color = LOSS;
pub const SHIELD_ICON: Color = faded(SHIELD, 0.8);
/// The names of the grid's cells, as faint as its lines.
pub const CELL_LABEL: Color = faded(SECONDARY_TEXT, 0.22);

/// The colour of a class.
pub fn rarity(rarity: Rarity) -> Color {
    match rarity {
        Rarity::Common => COMMON,
        Rarity::Rare => RARE,
        Rarity::Exotic => EXOTIC,
        Rarity::Legendary => LEGENDARY,
    }
}

/// The name of a thing of this class. Common ones stay as quiet as other text.
pub fn thing_name(class: Rarity) -> Color {
    match class {
        Rarity::Common => TEXT,
        Rarity::Rare | Rarity::Exotic | Rarity::Legendary => rarity(class),
    }
}

/// The frame round the icon of a thing of this class: fainter than its name, as rows of them
/// stand close together. Common ones have none.
pub fn thing_frame(class: Rarity) -> Color {
    match class {
        Rarity::Common => Color::NONE,
        Rarity::Rare | Rarity::Exotic | Rarity::Legendary => rarity(class).with_alpha(0.5),
    }
}

/// `0xrrggbb`, as colour pickers write it.
const fn rgb(hex: u32) -> Color {
    let [_, red, green, blue] = hex.to_be_bytes();
    Color::srgb(
        red as f32 / 255.0,
        green as f32 / 255.0,
        blue as f32 / 255.0,
    )
}

/// `color` at this opacity (0–1).
const fn faded(color: Color, opacity: f32) -> Color {
    let Color::Srgba(srgba) = color else {
        panic!("the colours here are sRGB");
    };
    Color::srgba(srgba.red, srgba.green, srgba.blue, opacity)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::evac_color;

    #[test]
    fn legendary_passes_for_no_other_signal() {
        let others = [
            ("text", TEXT),
            ("common", COMMON),
            ("rare", RARE),
            ("exotic", EXOTIC),
            ("loss", LOSS),
            ("success", SUCCESS),
            ("refusal", REFUSAL),
            ("damaged part", DAMAGED_PART),
            ("own evac", evac_color(true)),
            ("other's evac", evac_color(false)),
        ];
        for (name, other) in others {
            let [legendary, other] = [LEGENDARY, other].map(|color| Oklaba::from(color).to_vec3());
            let difference = legendary.distance(other);
            assert!(difference > 0.15, "{name}: {difference}");
        }
    }
}
