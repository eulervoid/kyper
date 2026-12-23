//! Dust a blast throws out, which lingers well after the smoke: fine motes that fly out wide
//! and drift, and a faint haze that spreads and thins. Both are GPU particles (`bevy_hanabi`)
//! lit from the media grid (`crate::lighting::MediaGrid`) and shaded like every medium
//! (`media.wesl`), like the smoke (`crate::smoke`): they glint where the star or a ship's
//! light reaches them and vanish in a rock's shadow, so a blast leaves its light and shadows
//! hanging in the air for a while.

use std::borrow::Cow;

use bevy::prelude::*;
use bevy_hanabi::{Gradient, prelude::*};

use crate::lighting::{AMBIENT_COLOR, MEDIA_WGSL, STAR_COLOR};
use crate::smoke::{SMOKE_AMBIENT_GAIN, SMOKE_NOISE_WGSL};

/// How long blast dust lingers at most (s).
pub const BLAST_DUST_LIFETIME_MAX: f32 = 9.0;
/// The texture slots every blast dust effect declares and binds, in this order: the media
/// grid.
pub const BLAST_DUST_TEXTURE_SLOTS: [(&str, SlotDimension); 1] =
    [("media_grid", SlotDimension::D2Array)];

const MOTE_PARTICLES: f32 = 320.0;
const MOTE_LIFETIME_MIN: f32 = 4.0;
const HAZE_PARTICLES: f32 = 16.0;
const HAZE_LIFETIME_MIN: f32 = 5.0;
/// Mineral dust: a little lighter and warmer than the soot. Motes are darker than the haze
/// per area, but each is a solid speck.
pub const HAZE_ALBEDO: Vec3 = Vec3::new(0.38, 0.35, 0.31);
pub const MOTE_ALBEDO: Vec3 = Vec3::new(0.36, 0.3, 0.24);
/// The haze's densest part covers this much: a veil, not a wall.
const HAZE_OPACITY: f32 = 0.1;
/// The cloud where something small broke: small, so it can be denser. Its noise is finer to match.
const CLOUD_OPACITY: f32 = 0.2;
const CLOUD_NOISE_SCALE: f32 = 1.4;
/// How far behind the explosion's other parts the haze sits, and how far in front the motes
/// fly (m), so the haze draws behind the smoke and the motes over it.
pub const HAZE_DEPTH: f32 = -0.4;
pub const MOTE_DEPTH: f32 = 0.3;

/// The two parts of blast dust.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Reflect)]
pub enum BlastDustForm {
    /// Tiny specks thrown out fast and wide, drifting once drag has slowed them.
    Motes,
    /// A few large, faint, noisy veils that spread slowly from the blast and thin out.
    Haze,
}

/// One blast dust effect. Takes the blast `radius` and the `light_view` properties, both
/// named by the caller so they match the other explosion effects.
pub fn blast_dust_effect(
    form: BlastDustForm,
    radius_property: &str,
    light_view_property: &str,
) -> EffectAsset {
    let writer = ExprWriter::new();
    let radius = writer.prop(writer.add_property(radius_property, 3.0.into()));
    let light_view = writer.prop(writer.add_property(light_view_property, 0.0.into()));
    let random = || writer.rand(ScalarType::Float);

    let (count, lifetime_min, start_spread, speed, drag, size) = match form {
        // Out to a few blast radii; drag stops them after about `speed / drag`.
        BlastDustForm::Motes => (
            MOTE_PARTICLES,
            MOTE_LIFETIME_MIN,
            0.3,
            radius.clone() * (writer.lit(0.5) + random() * random() * writer.lit(6.0)),
            1.6,
            writer.lit(0.07) + random() * random() * writer.lit(0.12),
        ),
        // Billows out to about twice the blast radius and keeps creeping.
        BlastDustForm::Haze => (
            HAZE_PARTICLES,
            HAZE_LIFETIME_MIN,
            0.4,
            radius.clone() * (writer.lit(0.2) + random() * writer.lit(1.0)),
            0.9,
            radius.clone() * (writer.lit(0.9) + random() * writer.lit(0.7)),
        ),
    };
    let init_position = SetPositionSphereModifier {
        center: writer.lit(Vec3::ZERO).expr(),
        radius: (radius.clone() * writer.lit(start_spread)).expr(),
        dimension: ShapeDimension::Volume,
    };
    let init_velocity = SetVelocitySphereModifier {
        center: writer.lit(Vec3::ZERO).expr(),
        speed: speed.expr(),
    };
    let init_lifetime = SetAttributeModifier::new(
        Attribute::LIFETIME,
        (writer.lit(lifetime_min) + random() * writer.lit(BLAST_DUST_LIFETIME_MAX - lifetime_min))
            .expr(),
    );
    // F32_0: size at birth.
    let init_base_size = SetAttributeModifier::new(Attribute::F32_0, size.expr());
    let progress = writer.attr(Attribute::AGE) / writer.attr(Attribute::LIFETIME);
    let growth = match form {
        BlastDustForm::Motes => writer.lit(1.0),
        BlastDustForm::Haze => writer.lit(0.4) + progress.sqrt() * writer.lit(1.2),
    };
    let update_size = SetAttributeModifier::new(
        Attribute::SIZE,
        (writer.attr(Attribute::F32_0) * growth).expr(),
    );
    let update_drag = LinearDragModifier::new(writer.lit(drag).expr());
    // F32_1: the light view, copied every frame (the views move while the dust hangs).
    let update_light_view = SetAttributeModifier::new(Attribute::F32_1, light_view.expr());
    let shading = BlastDustModifier {
        look: match form {
            BlastDustForm::Motes => DustLook::Mote,
            BlastDustForm::Haze => DustLook::Haze,
        },
        light_view: writer.attr(Attribute::F32_1).expr(),
    };

    // rgb: the dust's albedo; a: how much of it there is. Motes show as soon as the blast throws them
    // out; the haze fades in as the smoke clears, so it doesn't cover the fireball.
    let albedo = match form {
        BlastDustForm::Motes => MOTE_ALBEDO,
        BlastDustForm::Haze => HAZE_ALBEDO,
    };
    let amount = |share: f32| albedo.extend(share);
    let presence = match form {
        BlastDustForm::Motes => Gradient::new()
            .with_key(0.0, amount(0.0))
            .with_key(0.05, amount(1.0))
            .with_key(0.6, amount(0.7)),
        BlastDustForm::Haze => Gradient::new()
            .with_key(0.0, amount(0.0))
            .with_key(0.12, amount(0.0))
            .with_key(0.35, amount(1.0)),
    }
    .with_key(1.0, amount(0.0));

    let mut module = writer.finish();
    for (name, dimension) in BLAST_DUST_TEXTURE_SLOTS {
        module.add_texture_slot(name, dimension);
    }
    let name = match form {
        BlastDustForm::Motes => "explosion dust motes",
        BlastDustForm::Haze => "explosion dust haze",
    };
    EffectAsset::new(512, SpawnerSettings::once(count.into()), module)
        .with_name(name)
        .with_alpha_mode(bevy_hanabi::AlphaMode::Premultiply)
        .init(init_position)
        .init(init_velocity)
        .init(init_lifetime)
        .init(init_base_size)
        .update(update_size)
        .update(update_drag)
        .update(update_light_view)
        .render(ColorOverLifetimeModifier::new(presence))
        .render(shading)
        .render(OrientModifier::new(OrientMode::ParallelCameraDepthPlane))
}

/// What a dust particle looks like.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Reflect)]
pub enum DustLook {
    /// A soft round speck.
    Mote,
    /// A large, faint blob broken up by noise fixed in the world, so its veils don't look
    /// like round sprites.
    Haze,
    /// Like the haze, but small and denser.
    Cloud,
    /// A solid sliver of what broke, with one facet darker than the other.
    Shard,
}

/// Shades dust by the media grid where it hangs. The particle's colour is the dust's albedo
/// (rgb) and how much of it there is (a).
#[derive(Debug, Clone, Copy, PartialEq, Reflect)]
pub struct BlastDustModifier {
    pub look: DustLook,
    /// Which view's media grid covers the particle, as a float.
    pub light_view: ExprHandle,
}

impl Modifier for BlastDustModifier {
    fn context(&self) -> ModifierContext {
        ModifierContext::Render
    }

    fn as_render(&self) -> Option<&dyn RenderModifier> {
        Some(self)
    }

    fn as_render_mut(&mut self) -> Option<&mut dyn RenderModifier> {
        Some(self)
    }

    fn attributes(&self) -> Cow<'_, [Attribute]> {
        Cow::Borrowed(&[Attribute::POSITION, Attribute::SIZE])
    }

    fn boxed_clone(&self) -> BoxedModifier {
        Box::new(*self)
    }

    fn apply(&self, _: &mut Module, _: &mut ShaderWriter) -> Result<(), ExprError> {
        Err(ExprError::TypeError(
            "BlastDustModifier only renders".to_string(),
        ))
    }
}

impl RenderModifier for BlastDustModifier {
    fn apply_render(
        &self,
        module: &mut Module,
        context: &mut RenderContext,
    ) -> Result<(), ExprError> {
        context.set_needs_uv();
        context.set_needs_particle_fragment();
        let light_view = context.eval(module, self.light_view)?;
        let vec3 = |v: Vec3| format!("vec3<f32>({:.4}, {:.4}, {:.4})", v.x, v.y, v.z);
        let veil = |opacity: f32, noise_scale: f32| {
            format!(
                "{opacity:.3} * pow(max(1.0 - 2.0 * length(sprite), 0.0), 1.5) \
                 * smoothstep(0.25, 0.75, smoke_noise(world * {noise_scale:.3} + vec2<f32>(sim_params.time * 0.05, 0.0)))"
            )
        };
        let (albedo, density) = match self.look {
            DustLook::Mote => (
                "color.rgb",
                "1.0 - smoothstep(0.15, 0.5, length(sprite))".to_string(),
            ),
            DustLook::Haze => ("color.rgb", veil(HAZE_OPACITY, 0.45)),
            DustLook::Cloud => ("color.rgb", veil(CLOUD_OPACITY, CLOUD_NOISE_SCALE)),
            // A lopsided triangle, with a ridge down its middle.
            DustLook::Shard => (
                "color.rgb * select(0.55, 1.0, sprite.x + 0.2 * sprite.y > 0.0)",
                "smoothstep(0.0, 0.08, min(sprite.y + 0.4, min(\
                 0.42 - sprite.y - 2.4 * sprite.x, 0.42 - sprite.y + 3.2 * sprite.x)))"
                    .to_string(),
            ),
        };
        match self.look {
            DustLook::Haze | DustLook::Cloud => context.render_extra += SMOKE_NOISE_WGSL,
            DustLook::Mote | DustLook::Shard => {}
        }
        context.render_extra += MEDIA_WGSL;
        // Unrotated quads: the sprite's x and y are the world's. (Shards turn, but are too small
        // for that to shift their light.)
        context.fragment_code += &format!(
            r#"{{
    let sprite = uv - 0.5;
    let world = particle.position.xy + vec2<f32>(sprite.x, -sprite.y) * particle.size;
    let view = u32({light_view} + 0.5);
    let point = vec3<f32>(world, particle.position.z);
    let here = media_grid_light(material_texture_0, material_sampler_0, view, point);
    let in_sight = media_grid_in_sight(material_texture_0, material_sampler_0, view, world);
    let light = media_light({star_color}, here.a, here.rgb, 1.0, {ambient_gain:.3} * {ambient_color});
    let density = ({density}) * color.a;
    color = vec4<f32>({albedo} * mix(fogged(light), light, in_sight) * density, density);
}}
"#,
            star_color = vec3(STAR_COLOR),
            ambient_gain = SMOKE_AMBIENT_GAIN,
            ambient_color = vec3(AMBIENT_COLOR),
        );
        Ok(())
    }

    fn boxed_render_clone(&self) -> Box<dyn RenderModifier> {
        Box::new(*self)
    }

    fn as_modifier(&self) -> &dyn Modifier {
        self
    }
}
