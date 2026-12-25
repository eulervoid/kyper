//! Fog clouds (`kyper_sim::fog`), smoke too: each one is drawn as a box over the cloud,
//! filled by the fog material's march (`crate::lighting::FogMaterial`). Always visible, in
//! every view. In `FogStyle::Sheets` one quad draws all of them instead
//! (`crate::lighting::FogSheetsMaterial`).

use bevy::prelude::*;
use kyper_sim::arena::ArenaConfig;
use kyper_sim::prelude::*;

use crate::lighting::{
    FOG_BOTTOM, FOG_TOP, FogMaterial, FogNoise, FogSheetsMaps, FogSheetsMaterial, FogStyle,
    MediaGrid, SceneBuffers,
};

pub fn plugin(app: &mut App) {
    // `KYPER_NO_FOG`, to measure what the fog costs (see `crate::debug`).
    if std::env::var_os("KYPER_NO_FOG").is_none() {
        app.add_observer(add_fog_visuals)
            .add_systems(Startup, spawn_fog_sheets)
            .add_systems(Update, (update_fog_visuals, show_fog_style));
    }
}

/// The quad that draws every cloud's sheets.
#[derive(Component)]
struct FogSheetsQuad;

fn spawn_fog_sheets(
    arena: Res<ArenaConfig>,
    maps: Res<FogSheetsMaps>,
    grid: Res<MediaGrid>,
    scene_buffers: Res<SceneBuffers>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<FogSheetsMaterial>>,
    mut commands: Commands,
) {
    let (quad, transform) = FogSheetsMaterial::quad(&arena);
    commands.spawn((
        Name::new("Fog sheets"),
        FogSheetsQuad,
        Mesh3d(meshes.add(quad)),
        MeshMaterial3d(materials.add(FogSheetsMaterial::new(&maps, &grid, &scene_buffers))),
        transform,
    ));
}

/// Shows either the clouds' volumes or the sheets.
#[allow(clippy::type_complexity)]
fn show_fog_style(
    style: Res<FogStyle>,
    mut volumes: Query<&mut Visibility, (With<FogCloud>, Without<FogSheetsQuad>)>,
    mut sheets: Query<&mut Visibility, With<FogSheetsQuad>>,
) {
    let (volume_visibility, sheets_visibility) = match *style {
        FogStyle::Volume => (Visibility::Inherited, Visibility::Hidden),
        FogStyle::Sheets => (Visibility::Hidden, Visibility::Inherited),
    };
    for mut visibility in &mut volumes {
        visibility.set_if_neq(volume_visibility);
    }
    for mut visibility in &mut sheets {
        visibility.set_if_neq(sheets_visibility);
    }
}

/// A cloud that changed (smoke thickening or thinning out, gas that drifts and spreads) changes
/// its material and the box round it.
fn update_fog_visuals(
    mut clouds: Query<(&FogCloud, &MeshMaterial3d<FogMaterial>, &mut Transform), Changed<FogCloud>>,
    mut materials: ResMut<Assets<FogMaterial>>,
) {
    for (cloud, material, mut transform) in &mut clouds {
        transform.set_if_neq(cloud_box(cloud));
        if let Some(mut material) = materials.get_mut(&material.0) {
            material.set_blobs(cloud);
        }
    }
}

/// Puts a cube of 1 m round `cloud`.
fn cloud_box(cloud: &FogCloud) -> Transform {
    let bounds = cloud.bounds();
    let height = FOG_TOP - FOG_BOTTOM;
    Transform::from_translation(bounds.center().extend(FOG_BOTTOM + height * 0.5))
        .with_scale(bounds.size().extend(height))
}

fn add_fog_visuals(
    add: On<Add<FogCloud>>,
    clouds: Query<&FogCloud>,
    grid: Res<MediaGrid>,
    scene_buffers: Res<SceneBuffers>,
    noise: Res<FogNoise>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<FogMaterial>>,
    mut commands: Commands,
) {
    let Ok(cloud) = clouds.get(add.entity) else {
        return;
    };
    let bounds = cloud.bounds();
    info!(
        "fog cloud ({:?}) from {} to {}",
        cloud.kind(),
        bounds.min,
        bounds.max
    );
    commands.entity(add.entity).insert((
        Mesh3d(meshes.add(Cuboid::from_length(1.0))),
        MeshMaterial3d(materials.add(FogMaterial::new(&grid, &scene_buffers, &noise, cloud))),
        cloud_box(cloud),
    ));
}
