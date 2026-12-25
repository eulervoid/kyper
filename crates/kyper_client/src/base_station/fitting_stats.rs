//! How the ship on the LOADOUT tab flies: its numbers, each with a bar on a scale, and what
//! the change the player is looking at would make of them.

use bevy::prelude::*;
use kyper_sim::fitting::Spine;
use kyper_sim::prelude::*;

use super::{PageSet, loadout_draft::LoadoutDraft, loadout_tab::LoadoutView};
use crate::ui::{self, TEXT_SIZE, UiFont, colors};
use crate::units;

/// The value of the `line`th of the [`fitting_stats`], now or with the change shown.
#[derive(Component, Debug, Clone, Copy)]
struct FittingStatValue {
    line: usize,
    ship: StatShip,
}

/// The bar of the `line`th of the [`fitting_stats`]: what the ship has now, or the
/// difference the change shown makes.
#[derive(Component, Debug, Clone, Copy)]
struct FittingStatBar {
    line: usize,
    ship: StatShip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StatShip {
    Now,
    WithChange,
}

/// The `line`th of the [`fitting_stats`], caption, value and bar.
#[derive(Component, Debug, Clone, Copy)]
struct FittingStatLine(usize);

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Update, show_fitting_stats.in_set(PageSet::Show));
}

/// The column of all stats.
pub(super) fn spawn_fitting_stats(column: &mut ChildSpawnerCommands, font: &UiFont) {
    for line in 0..STAT_LINES {
        spawn_stat(column, font, line);
    }
}

/// The stats of the shown player's draft, and what they would be with the change in view.
fn show_fitting_stats(
    view: LoadoutView,
    ship_config: Res<ShipConfig>,
    impact: Res<ImpactConfig>,
    mut texts: Query<(&FittingStatValue, &mut Text)>,
    mut bars: Query<(&FittingStatBar, &mut Node)>,
    mut lines: Query<(&FittingStatLine, &mut Node), Without<FittingStatBar>>,
) {
    if lines.is_empty() {
        return;
    }
    let Some(draft) = view.draft() else {
        return;
    };
    let stats_of = |draft: &LoadoutDraft| {
        fitting_stats(
            &draft.spine(),
            &draft.conditions(),
            &view.profiles.modules,
            &ship_config,
            &impact,
        )
    };
    let now = stats_of(&draft);
    let with_change = stats_of(&view.changed_draft(&draft).unwrap_or(draft));
    for (&FittingStatLine(line), mut node) in &mut lines {
        let display = match now[line].applies || with_change[line].applies {
            true => Display::Flex,
            false => Display::None,
        };
        if node.display != display {
            node.display = display;
        }
    }
    for (&FittingStatValue { line, ship }, mut text) in &mut texts {
        let changes = now[line].value != with_change[line].value;
        let shown = match (ship, changes) {
            (StatShip::Now, false) => now[line].value.clone(),
            (StatShip::Now, true) => format!("{} > ", now[line].value),
            (StatShip::WithChange, false) => String::new(),
            (StatShip::WithChange, true) => with_change[line].value.clone(),
        };
        ui::set_text(&mut text, shown);
    }
    for (&FittingStatBar { line, ship }, mut node) in &mut bars {
        let [now, with_change] =
            [&now, &with_change].map(|stats| stats[line].share.clamp(0.0, 1.0) * 100.0);
        let (left, width) = match ship {
            StatShip::Now => (0.0, now.min(with_change)),
            StatShip::WithChange => (now.min(with_change), (now - with_change).abs()),
        };
        let (left, width) = (percent(left), percent(width));
        if (node.left, node.width) != (left, width) {
            (node.left, node.width) = (left, width);
        }
    }
}

/// A stat: its caption and value (`old > new` with a change to show), over its bar.
fn spawn_stat(stats: &mut ChildSpawnerCommands, font: &UiFont, line: usize) {
    stats
        .spawn((
            FittingStatLine(line),
            Node {
                flex_direction: FlexDirection::Column,
                row_gap: px(2),
                ..default()
            },
        ))
        .with_children(|stat| {
            stat.spawn(Node::default()).with_children(|text| {
                text.spawn((
                    font.text(STAT_CAPTIONS[line], TEXT_SIZE, colors::SECONDARY_TEXT),
                    Node {
                        margin: UiRect::right(auto()),
                        ..default()
                    },
                ));
                for (ship, color) in [
                    (StatShip::Now, colors::TEXT),
                    (StatShip::WithChange, colors::EMPHASIS),
                ] {
                    text.spawn((
                        FittingStatValue { line, ship },
                        font.text("", TEXT_SIZE, color),
                    ));
                }
            });
            stat.spawn(ui::scale_bar(
                Node {
                    height: px(8),
                    ..default()
                },
                0.0,
                colors::BAR,
                FittingStatBar {
                    line,
                    ship: StatShip::Now,
                },
            ))
            .with_child((
                FittingStatBar {
                    line,
                    ship: StatShip::WithChange,
                },
                Node {
                    position_type: PositionType::Absolute,
                    bottom: px(1),
                    height: px(4),
                    ..default()
                },
                BackgroundColor(colors::EMPHASIS),
            ));
        });
}

/// One number a ship comes out to.
struct FittingStat {
    value: String,
    /// How far its bar reaches, 1 being the full scale: about the most a sensible fitting
    /// gets to, so bars compare between fittings.
    share: f32,
    /// Whether it says anything about this ship: the power doesn't while nothing draws any.
    applies: bool,
}

const STAT_LINES: usize = 10;

/// What each of the [`fitting_stats`] is.
const STAT_CAPTIONS: [&str; STAT_LINES] = [
    "MASS",
    "ACCELERATION",
    "TURN RATE",
    // Ahead and back; the bar shows ahead.
    "THRUST",
    "SIDE THRUST",
    "HOLD",
    // Canister mounts: on the cargo pods' flanks and the frames' without an engine.
    "CANISTERS",
    // What the modules draw of what the core supplies.
    "POWER",
    // Of the impact damage, when the bow hits head on.
    "BOW TAKES",
    "BOW DEALS",
];

/// What a ship built from `spine` comes out to with its parts in these `conditions`, by the
/// [`STAT_CAPTIONS`].
fn fitting_stats(
    spine: &Spine,
    conditions: &FittedConditions,
    modules: &ModuleConfig,
    ship_config: &ShipConfig,
    impact: &ImpactConfig,
) -> [FittingStat; STAT_LINES] {
    let stats = ShipStats::of_spine(spine, modules);
    let output = stats.output(&PartConditions::of_fitted(&stats, conditions), modules);
    let acceleration = output.forward.force / stats.mass;
    let bow = impact.bow_impact(spine.bow);
    let turn_rate = ship_config.top_turn_rate(output.turn_torque / stats.angular_inertia);
    let turn_rate = turn_rate.to_degrees();
    let hold = kilograms(output.hold_capacity_grams);
    let canisters = stats.canister_mounts.len();
    let (draw, budget) = (spine.power_draw(), spine.core.power_budget());
    let stat = |value, share| FittingStat {
        value,
        share,
        applies: true,
    };
    [
        stat(units::mass(stats.mass), stats.mass / 2500.0),
        stat(units::acceleration(acceleration), acceleration / 80.0),
        stat(format!("{turn_rate:.0} °/S"), turn_rate / 480.0),
        stat(
            format!(
                "{}/{}",
                units::force_number(output.forward.force),
                units::force(output.reverse.force)
            ),
            output.forward.force / 75_000.0,
        ),
        stat(
            units::force(output.strafe.force),
            output.strafe.force / 50_000.0,
        ),
        stat(units::mass(hold), hold / 2000.0),
        stat(canisters.to_string(), canisters as f32 / 10.0),
        FittingStat {
            applies: draw > 0,
            ..stat(format!("{draw} / {budget}"), draw as f32 / budget as f32)
        },
        stat(format!("×{}", bow.taken), bow.taken / 2.0),
        stat(format!("×{}", bow.dealt), bow.dealt / 2.0),
    ]
}

#[cfg(test)]
mod tests {
    use kyper_sim::fitting::{Bow, Core, Engine};

    use super::*;

    fn stat(
        spine: &Spine,
        modules: &ModuleConfig,
        impact: &ImpactConfig,
        caption: &str,
    ) -> FittingStat {
        let line = STAT_CAPTIONS
            .iter()
            .position(|&listed| listed == caption)
            .unwrap();
        fitting_stats(
            spine,
            &FittedConditions::default(),
            modules,
            &ShipConfig::default(),
            impact,
        )
        .into_iter()
        .nth(line)
        .unwrap()
    }

    #[test]
    fn stats_follow_the_modules() {
        let mut modules = ModuleConfig::default();
        modules.ram_bow.mass = 300.0;
        modules.large_core.mass = 400.0;
        modules.stern.mass = 100.0;
        modules.basic_jets.mass = 100.0;
        modules.basic_jets.lateral_thrust = 4000.0;
        modules.jets_along = 0.3;
        let mut impact = ImpactConfig::default();
        impact.ram_bow.taken = 0.5;
        let stat = |spine: &Spine, caption| stat(spine, &modules, &impact, caption);

        let mut spine = StockFitting::Light.fitting().spine().clone();
        spine.bow = Bow::Ram;
        assert_eq!(stat(&spine, "BOW TAKES").value, "×0.5");
        spine.core = Core::Large;
        assert!(!stat(&spine, "POWER").applies, "nothing fitted draws power");
        spine.stern.engine = Some(Engine::Vectored);
        let power = stat(&spine, "POWER");
        assert!(power.applies);
        let (draw, budget) = (Engine::Vectored.power(), Core::Large.power_budget());
        assert_eq!(power.value, format!("{draw} / {budget}"));
        spine.stern.engine = None;
        // The jets push a little, enough to limp home on: 2400 N on 1000 kg, shown twice as
        // long.
        assert_eq!(stat(&spine, "ACCELERATION").value, "4.8 M/S²");
    }

    /// The stock fittings' bars end within their scales.
    #[test]
    fn stat_bars_stay_on_their_scales() {
        for stock in [
            StockFitting::Light,
            StockFitting::Medium,
            StockFitting::Heavy,
        ] {
            for caption in STAT_CAPTIONS {
                let stat = stat(
                    stock.fitting().spine(),
                    &ModuleConfig::default(),
                    &ImpactConfig::default(),
                    caption,
                );
                assert!(
                    (0.0..=1.0).contains(&stat.share),
                    "{stock:?}: {caption} {} at {}",
                    stat.value,
                    stat.share
                );
            }
        }
    }
}
