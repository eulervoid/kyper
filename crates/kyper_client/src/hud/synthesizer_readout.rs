//! What a synthesizer does and holds, beside it: for its owner's ship nearby, and for any ship
//! that has it on its beam. A line of what it makes or lacks, and one of what is in its store.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::GameState;
use crate::camera::{PlayerView, ViewUi};
use crate::hud::POINTER_TOP_INSET;
use crate::render::{BEAM_Z, SYNTHESIZER_COLOR};
use crate::synthesizer::unit_progress;
use crate::ui::{self, UiFont, colors};

/// Its owner reads it within this distance (m): about as far as it is in view.
const RANGE: f32 = 50.0;
/// From the station's middle to the readout's left edge (m), clear of the canisters at its flank
/// however it is turned.
const READOUT_OFFSET: f32 = 5.0;
/// Half the height of the three rows, and room for the longest (logical px).
const READOUT_HALF_HEIGHT: f32 = 22.0;
const READOUT_WIDTH: f32 = 260.0;

pub(super) fn plugin(app: &mut App) {
    app.add_systems(
        PostUpdate,
        (spawn_readouts, update_readouts)
            .chain()
            .after(crate::camera::follow_target)
            .before(bevy::ui::UiSystems::Layout)
            .run_if(in_state(GameState::Match)),
    );
}

/// The readout of a view, hidden while there is no synthesizer to read.
#[derive(Component)]
struct SynthesizerReadout {
    name: Entity,
    state: Entity,
    store: Entity,
}

fn spawn_readouts(
    mut commands: Commands,
    font: Res<UiFont>,
    views: Query<Entity, With<PlayerView>>,
    readouts: Query<&ViewUi, With<SynthesizerReadout>>,
) {
    for camera in &views {
        if readouts.iter().any(|target| target.0 == camera) {
            continue;
        }
        let mut line = |color| {
            let text = font.text(String::new(), ui::TEXT_SIZE, color);
            commands.spawn((text, TextLayout::no_wrap())).id()
        };
        let name = line(SYNTHESIZER_COLOR);
        let state = line(colors::HUD_TEXT);
        let store = line(colors::HUD_TEXT);
        commands
            .spawn((
                Name::new("Synthesizer readout"),
                SynthesizerReadout { name, state, store },
                DespawnOnExit(GameState::Match),
                ViewUi::root(camera),
                Node {
                    position_type: PositionType::Absolute,
                    flex_direction: FlexDirection::Column,
                    display: Display::None,
                    ..default()
                },
            ))
            .add_children(&[name, state, store]);
    }
}

fn crystal_word(kind: CrystalKind) -> &'static str {
    match kind {
        CrystalKind::Common => "COMMON",
        CrystalKind::Rare => "RARE",
        CrystalKind::Exotic => "EXOTIC",
        CrystalKind::Condensed => "CONDENSED",
        CrystalKind::Fused => "FUSED",
    }
}

/// What it makes, or why it doesn't.
fn state_text(synthesizer: &Synthesizer, tick: SimTick, config: &SynthesizerConfig) -> String {
    match synthesizer.core {
        SynthesisCore::Making { recipe, .. } => {
            let percent = unit_progress(synthesizer, tick).unwrap_or(0.0) * 100.0;
            format!("MAKING {} {percent:02.0}%", crystal_word(recipe.product))
        }
        SynthesisCore::Idle(IdleCore::LacksIngredients) => {
            let mut lacking: Vec<String> = synthesizer
                .lacking(config)
                .kinds()
                .map(|(kind, units)| format!("{units} {}", crystal_word(kind)))
                .collect();
            // The commonest first, like the store's.
            lacking.reverse();
            format!("LACKS {}", lacking.join(" + "))
        }
        SynthesisCore::Idle(IdleCore::LacksCanister) => {
            "LACKS AN EMPTY CANISTER: BRING ONE".to_string()
        }
        SynthesisCore::Idle(IdleCore::BerthsFull) => "NO BERTH FREE: TAKE A CANISTER".to_string(),
        SynthesisCore::Idle(IdleCore::OnBeam) => "WAITS WHILE ON A BEAM".to_string(),
    }
}

/// How much of each ingredient there is and fits, and finished crystal that waits, if any.
fn store_text(synthesizer: &Synthesizer, config: &SynthesizerConfig) -> String {
    let stores: Vec<String> = CrystalKind::BY_WORTH
        .into_iter()
        .rev()
        .filter_map(|kind| {
            let (units, capacity) = (synthesizer.store.units_of(kind), config.capacity(kind));
            let word = crystal_word(kind);
            match (units, capacity) {
                (0, 0) => None,
                (_, 0) => Some(format!("{word} {units:02}")),
                (_, _) => Some(format!("{word} {units:02}/{capacity:02}")),
            }
        })
        .collect();
    stores.join("  ")
}

fn update_readouts(
    tick: Res<SimTick>,
    config: Res<SynthesizerConfig>,
    views: Query<(&PlayerView, &Camera, &GlobalTransform)>,
    ships: Query<(&Name, &GlobalTransform, &TractorBeam), Without<ShipInactive>>,
    synthesizers: Query<(Entity, &Machine, &Synthesizer, &GlobalTransform)>,
    mut readouts: Query<(Entity, &SynthesizerReadout, &ViewUi, &mut Node)>,
    mut texts: Query<&mut Text>,
    mut commands: Commands,
) {
    for (entity, readout, view_ui, mut node) in &mut readouts {
        let Ok((view, camera, camera_transform)) = views.get(view_ui.0) else {
            commands.entity(entity).despawn();
            continue;
        };
        let shown = ships.get(view.ship).ok().and_then(|(name, ship, beam)| {
            let here = ship.translation().truncate();
            let distance = |at: &GlobalTransform| at.translation().truncate().distance(here);
            let (_, _, synthesizer, transform) = synthesizers
                .iter()
                .filter(|(entity, machine, _, transform)| {
                    beam.target() == Some(*entity)
                        || (machine.owner.is(name) && distance(transform) <= RANGE)
                })
                .min_by(|a, b| distance(a.3).total_cmp(&distance(b.3)))?;
            let edge = transform.translation().truncate() + Vec2::X * READOUT_OFFSET;
            let viewport = camera.logical_viewport_rect()?;
            let screen = camera
                .world_to_viewport(camera_transform, edge.extend(BEAM_Z))
                .ok()?;
            if !viewport.contains(screen) {
                return None;
            }
            let corner = screen - viewport.min - Vec2::Y * READOUT_HALF_HEIGHT;
            // Clear of the match bar and of the view's right edge.
            let corner = corner
                .min(viewport.size() - Vec2::X * READOUT_WIDTH)
                .max(Vec2::Y * POINTER_TOP_INSET);
            Some((synthesizer, corner.round()))
        });
        let Some((synthesizer, corner)) = shown else {
            node.display = Display::None;
            continue;
        };
        node.display = Display::Flex;
        node.left = px(corner.x);
        node.top = px(corner.y);
        for (line, content) in [
            (readout.name, "SYNTHESIZER".to_string()),
            (readout.state, state_text(synthesizer, *tick, &config)),
            (readout.store, store_text(synthesizer, &config)),
        ] {
            if let Ok(mut text) = texts.get_mut(line) {
                text.set_if_neq(Text(content));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_readout_says_what_it_makes_lacks_and_holds() {
        let config = SynthesizerConfig::default();
        let mut synthesizer = Synthesizer::default();
        let state =
            |synthesizer: &Synthesizer, tick| state_text(synthesizer, SimTick(tick), &config);
        assert_eq!(state(&synthesizer, 0), "LACKS 6 COMMON + 2 RARE");
        assert_eq!(
            store_text(&synthesizer, &config),
            "COMMON 00/96  RARE 00/32"
        );

        synthesizer.store = Crystals::of(CrystalKind::Common, 40);
        assert_eq!(state(&synthesizer, 0), "LACKS 2 RARE");
        synthesizer.store.add(Crystals::of(CrystalKind::Fused, 1));
        assert_eq!(
            store_text(&synthesizer, &config),
            "COMMON 40/96  RARE 00/32  FUSED 01"
        );

        let recipe = config.recipes[0];
        let done_tick = 100 + u64::from(recipe.ticks);
        synthesizer.core = SynthesisCore::Making { recipe, done_tick };
        assert_eq!(state(&synthesizer, 100), "MAKING FUSED 00%");
        assert_eq!(state(&synthesizer, done_tick), "MAKING FUSED 100%");
    }
}
