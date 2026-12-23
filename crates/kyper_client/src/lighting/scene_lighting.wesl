// Bevy's `apply_pbr_lighting` (bevy_pbr 0.20.1, `render/pbr_functions.wesl`) with three
// changes: each point and spot light is multiplied by how much of it reaches the pixel past
// the plane's cross-sections (`slice_visibility::lamp_clear`), unless Bevy gave it a shadow
// map, by how much of it the view draws (`lamp_shown`) and by its softening near
// its source (`lamp_softening`, the sim's falloff); and every light by the
// share of it the fog clouds let through (`fog_shade`). A third: the lamps' light drowns out
// the star's where it is the brighter (`media::starlight_beside_lamps`). The features no `SceneMaterial` uses
// (clearcoat, anisotropy, transmission, lightmaps, irradiance volumes, environment maps,
// rect lights, contact shadows, cluster debugging) are left out. On a Bevy upgrade, diff
// the light loop against Bevy's.
import bevy_pbr::render::{
    pbr_types,
    mesh_view_bindings as view_bindings,
    mesh_view_types,
    pbr_lighting as lighting,
    pbr_lighting::LAYER_BASE,
    clustered_forward as clustering,
    shadows,
    pbr_ambient as ambient,
    pbr_functions::{calculate_diffuse_color, calculate_F0, calculate_F0_dielectric},
    mesh_types::MESH_FLAGS_SHADOW_RECEIVER_BIT,
};
import super::slice_visibility::{lamp_shown, lamp_clear, lamp_softening};
import super::media::starlight_beside_lamps;
import super::fog_shade::{fog_transmittance, star_through_fog};

/// How far a surface's normal leans towards a lamp far from it. The lamps shine from the
/// plane, so they'd only graze the tops of rocks and ships, which are what the views see,
/// and the star would outshine them there even in the middle of a headlight's beam.
const LAMP_WRAP: f32 = 0.3;
/// How far (m) from a lamp the normal leans half of that. Closer by, where a lamp is bright
/// enough to burn out what faces it, it leans less, so tops keep their colour and shape, and
/// a ship's own lamps don't light up its bow.
const LAMP_WRAP_DISTANCE: f32 = 8.0;

/// `normal` leaning towards the lamp that lies at `to_light` from the surface.
fn leaning_to_lamp(normal: vec3<f32>, to_light: vec3<f32>) -> vec3<f32> {
    let distance_squared = dot(to_light, to_light);
    let lean = LAMP_WRAP * distance_squared / (distance_squared + LAMP_WRAP_DISTANCE * LAMP_WRAP_DISTANCE);
    return normalize(normal + lean * to_light * inverseSqrt(max(distance_squared, 1e-8)));
}

/// `pbr_input` lit by the star, the lamps (each blocked by the cross-sections, as the sim
/// blocks it), both dimmed by the fog they cross, and the ambient light. `view_index` is the view drawing it (`view_index`),
/// `own_occluder` the occluder id of the body it lies on (0 for none).
fn apply_scene_lighting(in: pbr_types::PbrInput, view_index: u32, own_occluder: u32) -> vec4<f32> {
    var output_color: vec4<f32> = in.material.base_color;
    let emissive = in.material.emissive;

    let metallic = in.material.metallic;
    let perceptual_roughness = in.material.perceptual_roughness;
    let roughness = lighting::perceptualRoughnessToRoughness(perceptual_roughness);
    let reflectance = in.material.reflectance;
    let diffuse_occlusion = in.diffuse_occlusion;

    let NdotV = max(dot(in.N, in.V), 0.0001);
    let R = reflect(-in.V, in.N);
    let diffuse_color = calculate_diffuse_color(output_color.rgb, metallic, 0.0, 0.0);
    let F0 = calculate_F0(output_color.rgb, metallic, reflectance);
    let F_ab = lighting::F_AB(perceptual_roughness, NdotV);

    var lighting_input: lighting::LightingInput;
    lighting_input.layers[LAYER_BASE].NdotV = NdotV;
    lighting_input.layers[LAYER_BASE].N = in.N;
    lighting_input.layers[LAYER_BASE].R = R;
    lighting_input.layers[LAYER_BASE].perceptual_roughness = perceptual_roughness;
    lighting_input.layers[LAYER_BASE].roughness = roughness;
    lighting_input.P = in.world_position.xyz;
    lighting_input.V = in.V;
    lighting_input.diffuse_color = diffuse_color;
    lighting_input.metallic = metallic;
    lighting_input.F0_dielectric = calculate_F0_dielectric(reflectance);
    lighting_input.F0_metallic = output_color.rgb;
    lighting_input.F_ab = F_ab;

    var lamp_light = vec3(0.0);
    var star_light = vec3(0.0);
    let receives_shadows = (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u;
    let point = in.world_position.xy;

    let view_z = dot(vec4<f32>(
        view_bindings::view.view_from_world[0].z,
        view_bindings::view.view_from_world[1].z,
        view_bindings::view.view_from_world[2].z,
        view_bindings::view.view_from_world[3].z
    ), in.world_position);
    let cluster_index = clustering::view_fragment_cluster_index(in.frag_coord.xy, view_z, in.is_orthographic);
    var clusterable_object_index_ranges =
        clustering::unpack_clusterable_object_index_ranges(cluster_index);

    // Point lights: never shadow-mapped, blocked by the cross-sections.
    for (var i: u32 = clusterable_object_index_ranges.first_point_light_index_offset;
            i < clusterable_object_index_ranges.first_spot_light_index_offset;
            i = i + 1u) {
        let light_id = clustering::get_clusterable_object_id(i);
        let light = &view_bindings::clustered_lights.data[light_id];
        var reach = lamp_shown(light_id, view_index, point, in.N, own_occluder)
            * lamp_clear(light_id, (*light).position_radius.xy, (*light).position_radius.w, point, own_occluder);
        if reach <= 0.0 {
            continue;
        }
        reach *= fog_transmittance((*light).position_radius.xy, point);
        if reach <= 0.0 {
            continue;
        }
        let to_light = (*light).position_radius.xyz - in.world_position.xyz;
        reach *= lamp_softening(light_id, dot(to_light, to_light));
        lighting_input.layers[LAYER_BASE].N = leaning_to_lamp(in.N, to_light);
        lamp_light += lighting::point_light(light_id, &lighting_input, true, true) * reach;
    }

    // Spot lights: a shadow map for the few Bevy gives one (`LampLooks`), the
    // cross-sections for the rest.
    for (var i: u32 = clusterable_object_index_ranges.first_spot_light_index_offset;
            i < clusterable_object_index_ranges.first_rect_light_index_offset;
            i = i + 1u) {
        let light_id = clustering::get_clusterable_object_id(i);
        let light = &view_bindings::clustered_lights.data[light_id];
        var reach = lamp_shown(light_id, view_index, point, in.N, own_occluder);
        if reach <= 0.0 {
            continue;
        }
        if ((*light).flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u {
            if receives_shadows {
                reach *= shadows::fetch_spot_shadow(
                    light_id,
                    in.world_position,
                    in.world_normal,
                    (*light).shadow_map_near_z,
                    in.frag_coord.xy,
                );
            }
        } else {
            reach *= lamp_clear(light_id, (*light).position_radius.xy, (*light).position_radius.w, point, own_occluder);
        }
        if reach <= 0.0 {
            continue;
        }
        reach *= fog_transmittance((*light).position_radius.xy, point);
        let to_light = (*light).position_radius.xyz - in.world_position.xyz;
        reach *= lamp_softening(light_id, dot(to_light, to_light));
        lighting_input.layers[LAYER_BASE].N = leaning_to_lamp(in.N, to_light);
        lamp_light += lighting::spot_light(light_id, &lighting_input, true) * reach;
    }

    // Directional lights (the star).
    lighting_input.layers[LAYER_BASE].N = in.N;
    let n_directional_lights = view_bindings::lights.n_directional_lights;
    for (var i: u32 = 0u; i < n_directional_lights; i = i + 1u) {
        var shadow: f32 = 1.0;
        if receives_shadows
                && (view_bindings::lights.directional_lights[i].flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u {
            shadow = shadows::fetch_directional_shadow(i, in.world_position, in.world_normal, view_z, in.frag_coord.xy);
            shadow *= in.directional_shadow_factor;
        }
        shadow *= star_through_fog(in.world_position.xyz, view_bindings::lights.directional_lights[i].direction_to_light);
        star_light += lighting::directional_light(i, &lighting_input, true) * shadow;
    }

    let direct_light = lamp_light + starlight_beside_lamps(star_light, lamp_light);

    let indirect_light = ambient::ambient_light(in.world_position, in.N, in.V, NdotV, diffuse_color, F0, perceptual_roughness, diffuse_occlusion);

    var emissive_light = emissive.rgb * output_color.a;
    emissive_light = emissive_light * mix(1.0, view_bindings::view.exposure, emissive.a);

    return vec4<f32>(
        view_bindings::view.exposure * (direct_light + indirect_light) + emissive_light,
        output_color.a
    );
}
