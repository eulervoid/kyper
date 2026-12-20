//! Fog clouds (`kyper_sim::fog`), smoke too: each one is drawn as a box over the cloud,
//! filled by the fog material's march (`crate::lighting::FogMaterial`). Always visible, in
//! every view.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::lighting::{FOG_BOTTOM, FOG_TOP, FogMaterial, FogNoise, MediaGrid, SceneBuffers};

pub fn plugin(app: &mut App) {
    // `KYPER_NO_FOG`, to measure what the fog costs (see `crate::debug`).
    if std::env::var_os("KYPER_NO_FOG").is_none() {
        app.add_observer(add_fog_visuals)
            .add_systems(Update, update_fog_visuals);
    }
}

/// A cloud that changed (smoke thickening or thinning out) changes its material. Its blobs
/// stay where they are, so its box still fits.
fn update_fog_visuals(
    clouds: Query<(&FogCloud, &MeshMaterial3d<FogMaterial>), Changed<FogCloud>>,
    mut materials: ResMut<Assets<FogMaterial>>,
) {
    for (cloud, material) in &clouds {
        if let Some(mut material) = materials.get_mut(&material.0) {
            material.set_blobs(cloud);
        }
    }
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
    let height = FOG_TOP - FOG_BOTTOM;
    commands.entity(add.entity).insert((
        Mesh3d(meshes.add(Cuboid::new(bounds.width(), bounds.height(), height))),
        MeshMaterial3d(materials.add(FogMaterial::new(&grid, &scene_buffers, &noise, cloud))),
        Transform::from_translation(bounds.center().extend(FOG_BOTTOM + height * 0.5)),
    ));
}
