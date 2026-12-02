//! Fog clouds (`kyper_sim::fog`): each one is drawn as a box over the cloud, filled by the
//! fog material's march (`crate::lighting::FogMaterial`). Always visible, in every view.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::lighting::{FOG_BOTTOM, FOG_TOP, FogMaterial, FogNoise, LightFieldTextures, SliceRows};

pub fn plugin(app: &mut App) {
    // `KYPER_NO_FOG`, to measure what the fog costs (see `crate::debug`).
    if std::env::var_os("KYPER_NO_FOG").is_none() {
        app.add_observer(add_fog_visuals);
    }
}

fn add_fog_visuals(
    add: On<Add<FogCloud>>,
    clouds: Query<&FogCloud>,
    textures: Res<LightFieldTextures>,
    slice_rows: Res<SliceRows>,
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
        MeshMaterial3d(materials.add(FogMaterial::new(&textures, &slice_rows, &noise, cloud))),
        Transform::from_translation(bounds.center().extend(FOG_BOTTOM + height * 0.5)),
    ));
}
