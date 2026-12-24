//! Tiny dust motes over the arena, the media's specks: they show where a lamp, an
//! engine or a flash lights them, so headlight beams and their shadows read as volumes, and
//! the motes stream past in them as the ship flies. The star shows them only very faintly,
//! and not in its shadows: brighter, starlit specks in open space read as stars (PLAN §7.4,
//! "Space look").

use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use bevy_inspector_egui::prelude::*;
use kyper_sim::arena::ArenaConfig;

use crate::camera::farthest_seen;
use crate::lighting::{GlowMaterial, MediaGrid, MoteMotionMaterial, STAR_COLOR, SceneBuffers};
use crate::render::{DUST_LAMP_GAIN, decoration_random, rect_corners};

/// How strongly a mote catches the lamps (`DustMoteLooks::brightness` multiplies it).
const LAMP_COLOR: LinearRgba = LinearRgba::rgb(0.12, 0.14, 0.18);
/// Radii (m) of the smallest and the largest motes.
const RADIUS: std::ops::Range<f32> = 0.015..0.025;
/// Half the side (m) of a mote's quad: room for the soft dot the shader draws, about a pixel
/// wide even at 720p, in split-screen and in the deepest layer (`GlowMaterial::into_specks`).
const QUAD_HALF: f32 = 0.18;
/// Size (m) of the rectangle of motes that repeats over the arena: larger than any view
/// (`widest_view`), so no two copies of a mote are ever on screen together.
const TILE: Vec2 = Vec2::new(256.0, 96.0);

pub fn plugin(app: &mut App) {
    app.register_type::<DustMoteLooks>()
        .init_resource::<DustMoteLooks>()
        .add_systems(Startup, spawn_dust_motes)
        .add_systems(Update, apply_looks);
}

/// How the dust motes look (F2).
#[derive(Resource, Reflect, InspectorOptions, Debug, Clone, PartialEq)]
#[reflect(Resource, InspectorOptions)]
pub struct DustMoteLooks {
    /// Motes per square metre, all layers together.
    #[inspector(min = 0.0, max = 4.0, speed = 0.01_f32)]
    pub density: f32,
    /// Heights (m) of the layers above the plane: the further apart, the more they shift
    /// against each other as the camera moves (`SINGLE_VIEW_HEIGHT` above the plane).
    pub layers: [f32; 3],
    /// How brightly the motes catch the lamps, in multiples of `LAMP_COLOR`.
    #[inspector(min = 0.0, speed = 0.05_f32)]
    pub brightness: f32,
    /// How brightly they catch the star outside its shadows, in multiples of `STAR_COLOR`.
    #[inspector(min = 0.0, max = 1.0, speed = 0.005_f32)]
    /// Above about 0.1 they read as stars.
    pub starlight: f32,
}

impl Default for DustMoteLooks {
    fn default() -> Self {
        Self {
            density: 0.25,
            layers: [-12.0, 1.0, 12.0],
            brightness: 4.0,
            starlight: 0.05,
        }
    }
}

impl DustMoteLooks {
    fn lamp_color(&self) -> LinearRgba {
        LAMP_COLOR * self.brightness
    }

    fn star_color(&self) -> LinearRgba {
        LinearRgba::from_vec3(STAR_COLOR * self.starlight)
    }

    /// One tile of motes. A mote keeps its place when the looks change: a higher density only
    /// adds motes, and other heights only move them up or down.
    fn tile_mesh(&self) -> Mesh {
        let count = (TILE.element_product() * self.density) as usize;
        let mut random = decoration_random(0x51f1_5eed);
        let mut positions: Vec<[f32; 3]> = Vec::with_capacity(count * 4);
        let mut uvs: Vec<[f32; 2]> = Vec::with_capacity(count * 4);
        let mut indices: Vec<u32> = Vec::with_capacity(count * 6);
        for z in self.layers.into_iter().cycle().take(count) {
            let center = (Vec2::new(random(), random()) - 0.5) * TILE;
            // Mostly the smallest, a few larger ones.
            let radius = RADIUS.start.lerp(RADIUS.end, random().powi(3));
            let base = positions.len() as u32;
            let corners = rect_corners(Rect::from_center_half_size(
                Vec2::ZERO,
                Vec2::splat(QUAD_HALF),
            ));
            positions.extend(corners.map(|corner| (center + corner).extend(z).to_array()));
            uvs.extend(corners.map(|corner| (corner / radius).to_array()));
            indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        let normals = vec![[0.0, 0.0, 1.0]; positions.len()];
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
        .with_inserted_indices(Indices::U32(indices))
    }
}

/// One tile of the motes, which all share a mesh and a material.
#[derive(Component)]
struct DustMotes;

fn spawn_dust_motes(
    mut commands: Commands,
    arena: Res<ArenaConfig>,
    grid: Res<MediaGrid>,
    scene_buffers: Res<SceneBuffers>,
    looks: Res<DustMoteLooks>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<GlowMaterial>>,
    mut motion_materials: ResMut<Assets<MoteMotionMaterial>>,
) {
    let mesh = meshes.add(looks.tile_mesh());
    let material = materials.add(
        GlowMaterial::new(
            &grid,
            &scene_buffers,
            Color::BLACK,
            looks.star_color().into(),
            looks.lamp_color().into(),
        )
        .with_lamp_gain(DUST_LAMP_GAIN)
        .into_specks(),
    );
    let motion = motion_materials.add(MoteMotionMaterial::new(
        &grid,
        &scene_buffers,
        looks.star_color(),
    ));
    // A view sees most of the deepest layer.
    let deepest = looks.layers.into_iter().fold(0.0, f32::min);
    // Tiles on each side of the one in the centre, which covers half a tile itself.
    let tiles = (farthest_seen(&arena, deepest) / TILE - 0.5)
        .ceil()
        .as_ivec2();
    for (x, y) in (-tiles.x..=tiles.x).flat_map(|x| (-tiles.y..=tiles.y).map(move |y| (x, y))) {
        let center = Vec2::new(x as f32, y as f32) * TILE;
        commands.spawn((
            Name::new("Dust motes"),
            Mesh3d(mesh.clone()),
            MeshMaterial3d(material.clone()),
            Transform::from_translation(center.extend(0.0)),
            DustMotes,
            children![(
                Name::new("Dust motes' motion"),
                Mesh3d(mesh.clone()),
                MeshMaterial3d(motion.clone()),
            )],
        ));
    }
}

/// Keep the motes on the looks (F2).
fn apply_looks(
    looks: Res<DustMoteLooks>,
    motes: Query<(&Mesh3d, &MeshMaterial3d<GlowMaterial>), With<DustMotes>>,
    mut motion_materials: ResMut<Assets<MoteMotionMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<GlowMaterial>>,
) -> Result {
    if !looks.is_changed() || looks.is_added() {
        return Ok(());
    }
    // Every tile has the same mesh and material.
    let Some((mesh, material)) = motes.iter().next() else {
        return Ok(());
    };
    meshes.insert(&mesh.0, looks.tile_mesh())?;
    if let Some(mut material) = materials.get_mut(&material.0) {
        material.set_lamp_color(looks.lamp_color());
        material.set_star_color(looks.star_color());
    }
    for (_, material) in motion_materials.iter_mut() {
        material.set_star_color(looks.star_color());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::widest_view;

    #[test]
    fn no_view_shows_two_copies_of_a_mote() {
        for height in DustMoteLooks::default().layers {
            let view = 2.0 * (widest_view(height) + QUAD_HALF);
            assert!(view.cmplt(TILE).all(), "{view} at {height} m");
        }
    }
}
