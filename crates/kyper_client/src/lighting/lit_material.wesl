// Solid meshes lit by the light texture (see `lighting/mod.rs`).
import bevy_pbr::render::forward_io::VertexOutput;

struct LitParams {
    base_color: vec4<f32>,
    emissive: vec4<f32>,
    towards_star: vec3<f32>,
    field_size: f32,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> params: LitParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var light_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var light_sampler: sampler;

const AMBIENT: vec3<f32> = vec3(0.02, 0.022, 0.03);
const STAR_COLOR: vec3<f32> = vec3(2.6, 2.45, 2.25);
const SHIP_LIGHT_COLOR: vec3<f32> = vec3(1.1, 1.15, 1.25);
/// Side walls read the light just outside them; tops read the light traced for them.
const WALL_OFFSET: f32 = 0.2;

@fragment
fn fragment(mesh: VertexOutput) -> @location(0) vec4<f32> {
    let normal = normalize(mesh.world_normal);
    let at = mesh.world_position.xy + normal.xy * WALL_OFFSET;
    let light = textureSample(light_texture, light_sampler, at / params.field_size);
    let star = light.r * max(dot(normal, params.towards_star), 0.0);
    let irradiance = AMBIENT + STAR_COLOR * star + SHIP_LIGHT_COLOR * light.b;
    return vec4(params.base_color.rgb * irradiance + params.emissive.rgb, 1.0);
}
