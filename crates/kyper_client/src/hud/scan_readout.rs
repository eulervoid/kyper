//! What a view's ship learns with its scanner bow (PLAN §4), at the ship it scans: a ring round
//! it that fills while the scan runs, and beside it the rarest thing aboard (its icon in its
//! colour, its name in its class's) over the rough worth of the cargo. Each view its own
//! player's only: nobody else is sent the scan.

use std::f32::consts::{PI, TAU};

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::GameState;
use crate::camera::{PlayerView, ViewUi};
use crate::hud::POINTER_TOP_INSET;
use crate::icons::{Icon, IconNode, accent_color};
use crate::render::{BEAM_Z, LOOSE_MODULE_COLOR, PlaneMarkGizmos};
use crate::ui::{self, UiFont, colors, thing_name};

/// The ring is this far (m) outside the ship's hull.
const RING_GAP: f32 = 0.8;
const RING_BRIGHTNESS: f32 = 2.0;
/// The part still to be filled, and the whole ring once the scan is done.
const FAINT_RING_ALPHA: f32 = 0.12;
/// From the ring's right edge to the readout (logical px).
const READOUT_GAP: f32 = 10.0;
/// Half the height of the readout's two rows (logical px).
const READOUT_HALF_HEIGHT: f32 = 15.0;
/// Room for the longest line (logical px).
const READOUT_WIDTH: f32 = 160.0;

pub(super) fn plugin(app: &mut App) {
    // After the camera has followed its ship, so both stay put on the scanned ship.
    app.add_systems(
        PostUpdate,
        (
            (draw_scan_ring::<0>, draw_scan_ring::<1>),
            (spawn_readouts, update_readouts)
                .chain()
                .before(bevy::ui::UiSystems::Layout),
        )
            .after(crate::camera::follow_target)
            .run_if(in_state(GameState::Match)),
    );
}

/// How far (`0..=1`) a scan is that ends at `done_tick`.
fn scan_progress(done_tick: u64, tick: SimTick, config: &ScanConfig) -> f32 {
    let left = done_tick.saturating_sub(tick.0) as f32 / config.scan_ticks.max(1) as f32;
    1.0 - left.clamp(0.0, 1.0)
}

fn draw_scan_ring<const VIEW: usize>(
    mut gizmos: Gizmos<PlaneMarkGizmos<VIEW>>,
    tick: Res<SimTick>,
    config: Res<ScanConfig>,
    views: Query<&PlayerView>,
    scans: Query<&CargoScan>,
    targets: Query<(&Transform, &ShipStats)>,
) {
    let scan = views
        .iter()
        .find(|view| view.index == VIEW)
        .and_then(|view| scans.get(view.ship).ok());
    let (target, progress) = match scan {
        None | Some(CargoScan::Idle) => return,
        Some(&CargoScan::Scanning { target, done_tick }) => {
            (target, scan_progress(done_tick, *tick, &config))
        }
        Some(&CargoScan::Done { target, .. }) => (target, 0.0),
    };
    let Ok((transform, stats)) = targets.get(target) else {
        return;
    };
    let centre = transform.translation.truncate().extend(BEAM_Z);
    let radius = stats.hull_reach() + RING_GAP;
    let color = colors::HUD_HIGHLIGHT;
    gizmos
        .circle(
            Isometry3d::from_translation(centre),
            radius,
            color.with_alpha(FAINT_RING_ALPHA),
        )
        .resolution(64);
    // Clockwise from the top.
    const STEPS: u32 = 48;
    let bright = (color.to_linear() * RING_BRIGHTNESS).with_alpha(1.0);
    let filled = (0..=STEPS).map(|step| {
        let angle = PI / 2.0 - TAU * progress * step as f32 / STEPS as f32;
        centre + (Vec2::from_angle(angle) * radius).extend(0.0)
    });
    if progress > 0.0 {
        gizmos.linestrip(filled, bright);
    }
}

/// The readout of a view, hidden while its ship scans nothing.
#[derive(Component)]
struct ScanReadout {
    icon: Entity,
    name: Entity,
    worth: Entity,
}

fn spawn_readouts(
    mut commands: Commands,
    font: Res<UiFont>,
    views: Query<Entity, With<PlayerView>>,
    readouts: Query<&ViewUi, With<ScanReadout>>,
) {
    for camera in &views {
        if readouts.iter().any(|target| target.0 == camera) {
            continue;
        }
        let line = |color| {
            (
                font.text(String::new(), ui::TEXT_SIZE, color),
                TextLayout::no_wrap(),
            )
        };
        let icon = commands
            .spawn((
                IconNode::bundle(Icon::NoItem),
                ImageNode::default().with_color(Color::NONE),
            ))
            .id();
        let name = commands.spawn(line(colors::HUD_TEXT)).id();
        let worth = commands.spawn(line(colors::HUD_TEXT)).id();
        let row = commands
            .spawn(Node {
                align_items: AlignItems::Center,
                column_gap: px(4),
                ..default()
            })
            .add_children(&[icon, name])
            .id();
        commands
            .spawn((
                Name::new("Scan readout"),
                ScanReadout { icon, name, worth },
                DespawnOnExit(GameState::Match),
                ViewUi::root(camera),
                Node {
                    position_type: PositionType::Absolute,
                    flex_direction: FlexDirection::Column,
                    display: Display::None,
                    ..default()
                },
            ))
            .add_children(&[row, worth]);
    }
}

/// What a readout says.
#[derive(Debug, PartialEq)]
struct ReadoutText {
    name: String,
    name_color: Color,
    worth: String,
}

fn readout_text(scan: &CargoScan, tick: SimTick, config: &ScanConfig) -> Option<ReadoutText> {
    let (name, name_color, worth) = match *scan {
        CargoScan::Idle => return None,
        CargoScan::Scanning { done_tick, .. } => {
            let percent = scan_progress(done_tick, tick, config) * 100.0;
            let name = format!("SCANNING {percent:.0}%");
            (name, colors::HUD_HIGHLIGHT, String::new())
        }
        CargoScan::Done { report, .. } => match report {
            CargoReport::Empty => ("NO CARGO".to_string(), colors::HUD_TEXT, String::new()),
            CargoReport::Carries {
                rarest,
                rough_worth,
            } => (
                thing_name(rarest).into_owned(),
                colors::rarity(rarest.rarity()),
                format!("CARGO ABOUT {rough_worth} CR"),
            ),
        },
    };
    Some(ReadoutText {
        name,
        name_color,
        worth,
    })
}

fn update_readouts(
    tick: Res<SimTick>,
    config: Res<ScanConfig>,
    views: Query<(&PlayerView, &Camera, &Transform)>,
    scans: Query<&CargoScan>,
    targets: Query<(&Transform, &ShipStats)>,
    mut readouts: Query<(Entity, &ScanReadout, &ViewUi, &mut Node)>,
    mut icons: Query<(&mut IconNode, &mut ImageNode, &mut Node), Without<ScanReadout>>,
    mut texts: Query<(&mut Text, &mut TextColor)>,
    mut commands: Commands,
) {
    for (entity, readout, view_ui, mut node) in &mut readouts {
        let Ok((view, camera, camera_transform)) = views.get(view_ui.0) else {
            commands.entity(entity).despawn();
            continue;
        };
        let camera_transform = GlobalTransform::from(*camera_transform);
        let shown = scans.get(view.ship).ok().and_then(|scan| {
            let target = match *scan {
                CargoScan::Idle => return None,
                CargoScan::Scanning { target, .. } | CargoScan::Done { target, .. } => target,
            };
            let (transform, stats) = targets.get(target).ok()?;
            let edge = transform.translation.truncate() + Vec2::X * (stats.hull_reach() + RING_GAP);
            let viewport = camera.logical_viewport_rect()?;
            let screen = camera
                .world_to_viewport(&camera_transform, edge.extend(BEAM_Z))
                .ok()?;
            let corner = screen - viewport.min + Vec2::new(READOUT_GAP, -READOUT_HALF_HEIGHT);
            // Clear of the match bar and of the view's right edge.
            let corner = corner
                .min(viewport.size() - Vec2::X * READOUT_WIDTH)
                .max(Vec2::Y * POINTER_TOP_INSET);
            Some((scan, corner.round(), readout_text(scan, *tick, &config)?))
        });
        let Some((scan, corner, text)) = shown else {
            node.display = Display::None;
            continue;
        };
        node.display = Display::Flex;
        node.left = px(corner.x);
        node.top = px(corner.y);

        let rarest = match *scan {
            CargoScan::Done {
                report: CargoReport::Carries { rarest, .. },
                ..
            } => Some(rarest),
            CargoScan::Idle
            | CargoScan::Scanning { .. }
            | CargoScan::Done {
                report: CargoReport::Empty,
                ..
            } => None,
        };
        if let Ok((mut icon, mut image, mut icon_node)) = icons.get_mut(readout.icon) {
            match rarest {
                Some(thing) => {
                    icon.set_if_neq(IconNode(Icon::Thing(thing)));
                    image.color = accent_color(thing, LOOSE_MODULE_COLOR);
                    icon_node.display = Display::Flex;
                }
                None => icon_node.display = Display::None,
            }
        }
        for (line, content, color) in [
            (readout.name, text.name, text.name_color),
            (readout.worth, text.worth, colors::HUD_TEXT),
        ] {
            if let Ok((mut shown, mut shown_color)) = texts.get_mut(line) {
                shown.set_if_neq(Text(content));
                shown_color.set_if_neq(TextColor(color));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_readout_counts_up_and_then_names_the_rarest_thing() {
        let config = ScanConfig::default();
        let target = Entity::PLACEHOLDER;
        let text = |scan, tick| readout_text(&scan, SimTick(tick), &config);
        assert_eq!(text(CargoScan::Idle, 0), None);

        let done_tick = 100 + u64::from(config.scan_ticks);
        let scanning = CargoScan::Scanning { target, done_tick };
        assert_eq!(text(scanning, 100).unwrap().name, "SCANNING 0%");
        assert_eq!(text(scanning, done_tick).unwrap().name, "SCANNING 100%");

        let rarest = Thing::Item(ItemKind::WarpBeacon);
        let report = CargoReport::Carries {
            rarest,
            rough_worth: 1500,
        };
        let done = text(CargoScan::Done { target, report }, done_tick).unwrap();
        assert_eq!(done.name, "WARP BEACON");
        assert_eq!(done.name_color, colors::rarity(rarest.rarity()));
        assert_eq!(done.worth, "CARGO ABOUT 1500 CR");
    }
}
