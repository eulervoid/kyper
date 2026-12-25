//! Distant stars far below the playfield (PLAN §7.4, "Space look"): one mesh of quads, each
//! with its star's colour and brightness, drawn as a small soft core in a faint halo.

use std::ops::Range;

use bevy::{
    asset::{AssetPath, RenderAssetUsages, embedded_asset, embedded_path},
    mesh::{Indices, MeshVertexBufferLayoutRef, PrimitiveTopology},
    pbr::{MaterialPipeline, MaterialPipelineKey},
    prelude::*,
    render::render_resource::{
        AsBindGroup, BlendComponent, BlendFactor, BlendOperation, BlendState,
        RenderPipelineDescriptor, SpecializedMeshPipelineError,
    },
    shader::ShaderRef,
};
use kyper_sim::arena::ArenaConfig;

use crate::camera::farthest_seen;
use crate::random::decoration_random;
use crate::render::rect_corners;

/// Over all that can ever be in view (`farthest_seen`); a view shows only a small part.
const STAR_COUNT: usize = 7500;
/// Depths (m) of the stars below the plane. From the follow camera, 70 m up, they shift by
/// 20 % (nearest) to 7.5 % (deepest) of what the plane does: far away, but enough that flying
/// through dark, open space reads as moving. The camera draws nothing past 1000 m.
const DEPTH: Range<f32> = 280.0..860.0;
/// Brightness of the deepest stars, as a share of the nearest ones'.
const DEEPEST_BRIGHTNESS: f32 = 0.2;
/// Brightness of a star's core at the nearest depth, from the many faint stars to the few
/// brightest. Above 1 it blooms.
const BRIGHTNESS: Range<f32> = 0.75..9.0;
/// The colours of stars from hot to cool, each with the share of the stars that are hotter.
/// Real stars' colours are this pale; the reddest are a little stronger, to show at all.
const COLORS: [(f32, Color); 6] = [
    (0.0, Color::srgb(0.62, 0.74, 1.0)),
    (0.25, Color::srgb(0.80, 0.87, 1.0)),
    (0.5, Color::srgb(1.0, 0.98, 0.97)),
    (0.75, Color::srgb(1.0, 0.94, 0.84)),
    (0.94, Color::srgb(1.0, 0.84, 0.66)),
    (1.0, Color::srgb(1.0, 0.70, 0.52)),
];

pub fn plugin(app: &mut App) {
    embedded_asset!(app, "starfield.wesl");
    app.add_plugins(MaterialPlugin::<StarfieldMaterial>::default())
        .add_systems(Startup, spawn_starfield);
}

fn spawn_starfield(
    mut commands: Commands,
    arena: Res<ArenaConfig>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StarfieldMaterial>>,
) {
    commands.spawn((
        Name::new("Starfield"),
        Mesh3d(meshes.add(starfield_mesh(&arena))),
        MeshMaterial3d(materials.add(StarfieldMaterial {})),
    ));
}

/// A quad per star, all four corners at the star itself: the shader spreads them by their
/// UVs, as the size depends on the view's resolution. The vertex colour is the light of the
/// star's core, its alpha how much of a halo it has (0..1).
fn starfield_mesh(arena: &ArenaConfig) -> Mesh {
    let mut random = decoration_random(0x9e37_79b9);
    let mut positions: Vec<[f32; 3]> = Vec::with_capacity(STAR_COUNT * 4);
    let mut uvs: Vec<[f32; 2]> = Vec::with_capacity(STAR_COUNT * 4);
    let mut colors: Vec<[f32; 4]> = Vec::with_capacity(STAR_COUNT * 4);
    let mut indices: Vec<u32> = Vec::with_capacity(STAR_COUNT * 6);
    let corners = rect_corners(Rect::from_center_half_size(Vec2::ZERO, Vec2::ONE));
    for _ in 0..STAR_COUNT {
        let depth_share = random();
        let depth = DEPTH.start.lerp(DEPTH.end, depth_share);
        let half_extent = farthest_seen(arena, -depth);
        let position = Vec3::new(
            (random() - 0.5) * 2.0 * half_extent.x,
            (random() - 0.5) * 2.0 * half_extent.y,
            -depth,
        );
        // Mostly faint stars, a few bright ones.
        let brilliance = random().powi(6);
        let distance_dimming = DEEPEST_BRIGHTNESS.powf(depth_share);
        let light = star_color(random())
            * (BRIGHTNESS.start.lerp(BRIGHTNESS.end, brilliance) * distance_dimming);
        let halo = (brilliance * distance_dimming).sqrt();

        let base = positions.len() as u32;
        positions.extend([position.to_array(); 4]);
        uvs.extend(corners.map(|corner| corner.to_array()));
        colors.extend([[light.red, light.green, light.blue, halo]; 4]);
        indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    // The shader needs no normals, but Bevy's normal prepass warns about meshes without.
    let normals = vec![[0.0, 0.0, 1.0]; positions.len()];
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
    .with_inserted_indices(Indices::U32(indices))
}

/// The colour of the star that `hotter_share` (0..1) of all stars are hotter than.
fn star_color(hotter_share: f32) -> LinearRgba {
    let cooler = COLORS
        .iter()
        .position(|(share, _)| *share >= hotter_share)
        .unwrap_or(COLORS.len() - 1)
        .max(1);
    let (hot_share, hot) = COLORS[cooler - 1];
    let (cool_share, cool) = COLORS[cooler];
    let between = (hotter_share - hot_share) / (cool_share - hot_share);
    hot.to_linear().mix(&cool.to_linear(), between)
}

/// Adds the stars' light to the nebula behind them, before anything see-through (the dust
/// sheet with its fog of war, the fog clouds) is drawn over both. In the prepass it draws the
/// stars' motion vectors: with those of the nebula, which moves like the plane for TAA
/// (`NebulaMaterial`), TAA would smear and dim the stars in flight.
#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct StarfieldMaterial {}

impl StarfieldMaterial {
    fn shader() -> ShaderRef {
        ShaderRef::Path(
            AssetPath::from_path_buf(embedded_path!("starfield.wesl")).with_source("embedded"),
        )
    }
}

impl Material for StarfieldMaterial {
    fn vertex_shader() -> ShaderRef {
        Self::shader()
    }

    fn fragment_shader() -> ShaderRef {
        Self::shader()
    }

    fn prepass_vertex_shader() -> ShaderRef {
        Self::shader()
    }

    fn prepass_fragment_shader() -> ShaderRef {
        Self::shader()
    }

    /// Masked meshes come after the opaque nebula, whose light and motion they'd otherwise
    /// lose to, and before all that is blended.
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Mask(0.5)
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // Bevy numbers the attributes differently in the prepass and the main pass.
        descriptor.vertex.buffers = vec![layout.0.get_layout(&[
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            Mesh::ATTRIBUTE_UV_0.at_shader_location(1),
            Mesh::ATTRIBUTE_COLOR.at_shader_location(2),
        ])?];
        if let Some(depth_stencil) = &mut descriptor.depth_stencil {
            depth_stencil.depth_write_enabled = Some(false);
        }
        // The first target is the view's colour in the main pass, and the normals in the
        // prepass, to which the shader adds nothing.
        if let Some(fragment) = &mut descriptor.fragment
            && let Some(Some(target)) = fragment.targets.first_mut()
        {
            target.blend = Some(BlendState {
                color: BlendComponent {
                    src_factor: BlendFactor::One,
                    dst_factor: BlendFactor::One,
                    operation: BlendOperation::Add,
                },
                alpha: BlendComponent {
                    src_factor: BlendFactor::Zero,
                    dst_factor: BlendFactor::One,
                    operation: BlendOperation::Add,
                },
            });
        }
        Ok(())
    }
}
