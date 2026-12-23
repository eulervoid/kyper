// The CAD models' surfaces: bare metal is brushed, paint is worn and scratched, glass is
// smooth. Shared by the scene materials and the base station's ship preview.
import bevy_pbr::render::{mesh_functions, pbr_types::PbrInput};

/// The wear repeats every this many metres of the model's own space.
const WEAR_PERIOD: f32 = 1.9;
/// The streaks of brushed metal and the scratches: how often (per m) the fine noise repeats
/// across them and along them.
const BRUSH_FREQUENCY: vec3<f32> = vec3(0.9, 0.09, 0.9);
const SCRATCH_FREQUENCY: vec3<f32> = vec3(0.07, 0.8, 0.8);
/// How much rougher or smoother (perceptual roughness) the wear makes a surface, and the
/// streaks bare metal.
const WEAR_ROUGHNESS: f32 = 0.3;
const BRUSH_ROUGHNESS: f32 = 0.24;
/// How much darker or lighter they make it.
const WEAR_SHADE: f32 = 0.5;
const BRUSH_SHADE: f32 = 0.3;
/// How far the streaks tilt the normal of bare metal, and the dents that of paint. The star
/// is so low that a slight tilt shows clearly, where a highlight would rarely reach the view.
const BRUSH_TILT: f32 = 0.16;
const DENT_TILT: f32 = 0.09;
/// Scratches bare a little of the metal under the paint.
const SCRATCH_METALLIC: f32 = 0.35;
const SCRATCH_SHADE: f32 = 0.45;
/// Surfaces smoother than this (glass) show no wear, those rougher than the second all of it.
const SMOOTH_ROUGHNESS: f32 = 0.2;
const WORN_ROUGHNESS: f32 = 0.35;

/// `surface` with the detail of its material at `position` in the model's own space (m).
fn model_surface(
    surface: PbrInput,
    position: vec3<f32>,
    instance_index: u32,
    model_texture: texture_3d<f32>,
    model_sampler: sampler,
) -> PbrInput {
    var worn = surface;
    let metallic = surface.material.metallic;
    let roughness = surface.material.perceptual_roughness;
    // Read before anything branches, as the reads need derivatives.
    let wear_noise = textureSample(model_texture, model_sampler, position / WEAR_PERIOD) - 0.5;
    let brush_noise = textureSample(model_texture, model_sampler, position * BRUSH_FREQUENCY) - 0.5;
    let scratch_noise = textureSample(model_texture, model_sampler, position * SCRATCH_FREQUENCY + 0.37).g;
    let wear = wear_noise.r;
    let brush = brush_noise.g;
    let amount = smoothstep(SMOOTH_ROUGHNESS, WORN_ROUGHNESS, roughness);
    let bare = smoothstep(0.2, 0.5, metallic) * amount;
    let scratch = smoothstep(0.72, 0.84, scratch_noise) * smoothstep(-0.05, 0.2, wear) * (amount - bare);

    let shade = 1.0 + WEAR_SHADE * wear * amount + BRUSH_SHADE * brush * bare + SCRATCH_SHADE * scratch;
    worn.material.base_color = vec4(surface.material.base_color.rgb * shade, surface.material.base_color.a);
    worn.material.metallic = metallic + SCRATCH_METALLIC * scratch * (1.0 - metallic);
    worn.material.perceptual_roughness = clamp(
        roughness + (WEAR_ROUGHNESS * wear - 0.15 * scratch) * amount + BRUSH_ROUGHNESS * brush * bare,
        min(roughness, 0.25),
        1.0,
    );
    let tilt = brush_noise.gba * vec3(1.0, 0.25, 0.5) * BRUSH_TILT * bare
        + wear_noise.gba * DENT_TILT * (amount - bare);
    let normal = surface.N;
    // Turned into the world with the model, whatever its scale.
    let turned = (mesh_functions::get_world_from_local(instance_index) * vec4(tilt, 0.0)).xyz;
    let world_tilt = turned / max(length(turned), 1e-5) * length(tilt);
    worn.N = normalize(normal + world_tilt - dot(world_tilt, normal) * normal);
    return worn;
}
