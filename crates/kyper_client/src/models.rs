//! Models built in CAD (`tools/cad`, written by its `build.py` into `assets/models`): the
//! player ship and its turrets (one per weapon), the sentry, the derelicts and the evac transport.
//!
//! Each model is merged into one vertex-coloured body mesh, lit like everything else, a
//! team-paint mesh the caller colours (the ship's player colour), a mesh per lamp that
//! glows in its material colour, a fill strip per cargo pod that glows and grows as
//! the ship's hold (or the transport's container) fills, and the torn-open roof of each
//! transport container, shown once it is shot open. They are told apart by their material name, a contract with
//! `tools/cad/kyper_cad/style.py`. Navigation lamps blink.
//!
//! A model that fails to load is logged and left undrawn.

use std::path::Path;

use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use kyper_sim::prelude::*;

use crate::lighting::{LightFieldTextures, LitMaterial, StarShadow};

pub fn plugin(app: &mut App) {
    app.init_resource::<Models>().add_systems(Update, (blink_lamps, fill_cargo_pods, show_container_breaches));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    Ship,
    /// The ship's turrets, one per weapon. Each turns on the ship's centre, mounted
    /// `SHIP_TURRET_SEAT` above the plane.
    CannonTurret,
    ChargeCannonTurret,
    GrenadeLauncherTurret,
    SentryBase,
    /// Turns on the sentry's centre, mounted `SENTRY_HEAD_SEAT` above the plane.
    SentryHead,
    Wreck,
    Satellite,
    Transport,
}

/// Where `tools/cad/kyper_cad/player.py` mounts the turret (`TURRET_SEAT`), in metres.
pub const SHIP_TURRET_SEAT: f32 = 0.24;
/// Where `tools/cad/kyper_cad/sentry.py` mounts the head (`HEAD_SEAT`), in metres.
pub const SENTRY_HEAD_SEAT: f32 = 0.17;

impl Model {
    const ALL: [Model; 9] = [
        Model::Ship,
        Model::CannonTurret,
        Model::ChargeCannonTurret,
        Model::GrenadeLauncherTurret,
        Model::SentryBase,
        Model::SentryHead,
        Model::Wreck,
        Model::Satellite,
        Model::Transport,
    ];

    fn file_name(self) -> &'static str {
        match self {
            Model::Ship => "ship.glb",
            Model::CannonTurret => "cannon_turret.glb",
            Model::ChargeCannonTurret => "charge_cannon_turret.glb",
            Model::GrenadeLauncherTurret => "grenade_launcher_turret.glb",
            Model::SentryBase => "sentry_base.glb",
            Model::SentryHead => "sentry_head.glb",
            Model::Wreck => "wreck.glb",
            Model::Satellite => "satellite.glb",
            Model::Transport => "transport.glb",
        }
    }

    /// Derelicts shade like rocks (they cast shadows in the light field), everything else
    /// like a ship.
    fn star_shadow(self) -> StarShadow {
        match self {
            Model::Wreck | Model::Satellite => StarShadow::SurfaceHeight,
            Model::Ship
            | Model::CannonTurret
            | Model::ChargeCannonTurret
            | Model::GrenadeLauncherTurret
            | Model::SentryBase
            | Model::SentryHead
            | Model::Transport => StarShadow::Plane,
        }
    }

    /// How a lamp blinks on this model. Ships and the transport flash red and green in
    /// turn; the sentry's warning beacon blinks fast; the derelicts' distress beacons are
    /// slow, the satellite's dim and failing.
    fn blink(self, lamp: Lamp) -> Blink {
        let flash = |period, duration, phase, brightness| Blink::Flash { period, duration, phase, brightness };
        match (self, lamp) {
            (_, Lamp::Glow | Lamp::Lens) => Blink::Steady,
            (Model::Ship | Model::CannonTurret | Model::ChargeCannonTurret | Model::GrenadeLauncherTurret, Lamp::NavRed) => {
                flash(1.0, 0.12, 0.0, 5.0)
            }
            (Model::Ship | Model::CannonTurret | Model::ChargeCannonTurret | Model::GrenadeLauncherTurret, Lamp::NavGreen) => {
                flash(1.0, 0.12, 0.5, 5.0)
            }
            (Model::SentryBase | Model::SentryHead, Lamp::NavRed | Lamp::NavGreen) => flash(0.8, 0.3, 0.0, 6.0),
            (Model::Transport, Lamp::NavRed) => flash(1.2, 0.18, 0.0, 6.0),
            (Model::Transport, Lamp::NavGreen) => flash(1.2, 0.18, 0.6, 6.0),
            (Model::Wreck, Lamp::NavRed | Lamp::NavGreen) => flash(2.4, 0.5, 0.0, 5.0),
            (Model::Satellite, Lamp::NavRed | Lamp::NavGreen) => flash(1.7, 0.12, 0.3, 3.0),
        }
    }
}

/// The turret that shows a weapon.
impl From<WeaponKind> for Model {
    fn from(kind: WeaponKind) -> Self {
        match kind {
            WeaponKind::Cannon => Model::CannonTurret,
            WeaponKind::ChargeCannon => Model::ChargeCannonTurret,
            WeaponKind::GrenadeLauncher => Model::GrenadeLauncherTurret,
        }
    }
}

impl From<DerelictKind> for Model {
    fn from(kind: DerelictKind) -> Self {
        match kind {
            DerelictKind::Wreck => Model::Wreck,
            DerelictKind::Satellite => Model::Satellite,
        }
    }
}

/// What a glTF material stands for, recognised by its name (see `style.py`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Surface {
    /// Drawn in its own colour.
    Paint,
    /// Repainted by the caller, in the player's colour.
    Team,
    Lamp(Lamp),
    /// The fill strip in a cargo pod's window; pods fill in this order.
    CargoFill(usize),
    /// The torn-open roof of a transport's cargo container, numbered like the fills.
    Breach(usize),
}

impl Surface {
    /// The surface a glTF material name stands for: any name but team paint's and the
    /// lamps' is paint.
    fn of(material_name: Option<&str>) -> Surface {
        match material_name {
            Some("team") => Surface::Team,
            Some("lamp.glow") => Surface::Lamp(Lamp::Glow),
            Some("lamp.lens") => Surface::Lamp(Lamp::Lens),
            Some("lamp.nav_red") => Surface::Lamp(Lamp::NavRed),
            Some("lamp.nav_green") => Surface::Lamp(Lamp::NavGreen),
            Some(name) => {
                let numbered = |prefix: &str| name.strip_prefix(prefix).and_then(|index| index.parse().ok());
                match (numbered("cargo."), numbered("breach.")) {
                    (Some(index), _) => Surface::CargoFill(index),
                    (None, Some(index)) => Surface::Breach(index),
                    (None, None) => Surface::Paint,
                }
            }
            None => Surface::Paint,
        }
    }
}

/// A light on a model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lamp {
    /// Engine cores.
    Glow,
    /// Headlights, searchlights, guide and runway lights.
    Lens,
    NavRed,
    NavGreen,
}

#[derive(Clone, Copy, Debug)]
enum Blink {
    Steady,
    /// On for `duration` every `period` seconds, starting `phase` seconds in, at
    /// `brightness` times the lamp colour; barely glowing in between.
    Flash { period: f32, duration: f32, phase: f32, brightness: f32 },
}

/// How bright a steady lamp glows, in multiples of its colour (bloom picks it up).
const STEADY_BRIGHTNESS: f32 = 2.5;
/// A blinking lamp between flashes: the lens still catches a little light.
const UNLIT_BRIGHTNESS: f32 = 0.08;

impl Blink {
    fn brightness(self, seconds: f32) -> f32 {
        match self {
            Blink::Steady => STEADY_BRIGHTNESS,
            Blink::Flash { period, duration, phase, brightness } => {
                if (seconds - phase).rem_euclid(period) < duration { brightness } else { UNLIT_BRIGHTNESS }
            }
        }
    }
}

/// A lamp on a spawned model, so its owner can switch it off (a dead sentry's).
#[derive(Component)]
pub struct ModelLamp;

/// How bright a full cargo pod's fill glows, in multiples of its colour.
const CARGO_FILL_BRIGHTNESS: f32 = 2.5;

/// A cargo pod's fill strip on a spawned ship or transport: shown as long as the share of
/// the hold its pod holds (a transport's: of its container), growing outwards along X.
#[derive(Component)]
struct CargoFill {
    /// The pods fill in order: this one once the ones before it are full.
    index: usize,
    /// Out of this many pods.
    pods: usize,
    /// Where (ship X, m) the strip starts, at the inboard end of the pod.
    inboard_x: f32,
}

/// A transport container's torn-open roof on a spawned transport, shown once the container
/// is shot open.
#[derive(Component)]
struct ContainerBreach {
    index: usize,
}

/// A model as the GPU gets it.
struct ModelAssets {
    body: Handle<Mesh>,
    body_material: Handle<LitMaterial>,
    team_paint: Option<Handle<Mesh>>,
    lamps: Vec<LampAssets>,
    /// In fill order.
    cargo_fills: Vec<CargoFillAssets>,
    /// In the containers' order.
    breaches: Vec<Handle<Mesh>>,
}

struct CargoFillAssets {
    mesh: Handle<Mesh>,
    material: Handle<LitMaterial>,
    inboard_x: f32,
}

struct LampAssets {
    mesh: Handle<Mesh>,
    /// Shared by every instance of the model, so they blink together.
    material: Handle<LitMaterial>,
    color: LinearRgba,
    blink: Blink,
}

impl ModelAssets {
    /// The body goes on `entity`, team paint and lamps on children, so they hide and move
    /// with it. Team paint shows in `team_paint`, if the model has any.
    fn insert_visuals(&self, entity: &mut EntityCommands, team_paint: Option<&Handle<LitMaterial>>) {
        entity.insert((Mesh3d(self.body.clone()), MeshMaterial3d(self.body_material.clone())));
        if let (Some(mesh), Some(material)) = (&self.team_paint, team_paint) {
            entity.with_child((Mesh3d(mesh.clone()), MeshMaterial3d(material.clone())));
        }
        for lamp in &self.lamps {
            entity.with_child((ModelLamp, Mesh3d(lamp.mesh.clone()), MeshMaterial3d(lamp.material.clone())));
        }
        let pods = self.cargo_fills.len();
        for (index, fill) in self.cargo_fills.iter().enumerate() {
            entity.with_child((
                CargoFill { index, pods, inboard_x: fill.inboard_x },
                Mesh3d(fill.mesh.clone()),
                MeshMaterial3d(fill.material.clone()),
                Visibility::Hidden,
            ));
        }
        for (index, mesh) in self.breaches.iter().enumerate() {
            entity.with_child((
                ContainerBreach { index },
                Mesh3d(mesh.clone()),
                MeshMaterial3d(self.body_material.clone()),
                Visibility::Hidden,
            ));
        }
    }
}

/// Every model, `None` where it failed to load.
#[derive(Resource)]
pub struct Models([Option<ModelAssets>; Model::ALL.len()]);

impl Models {
    /// Puts `model`'s visuals on `entity` (see [`ModelAssets::insert_visuals`]). If it
    /// failed to load, only `Visibility`, which the mesh would have brought, so the
    /// entity's other children (a ship's turret and flames) still show.
    pub fn insert_visuals(&self, model: Model, entity: &mut EntityCommands, team_paint: Option<&Handle<LitMaterial>>) {
        let index = Model::ALL.iter().position(|&candidate| candidate == model).expect("every model is in ALL");
        match &self.0[index] {
            Some(assets) => assets.insert_visuals(entity, team_paint),
            None => {
                entity.insert_if_new(Visibility::default());
            }
        }
    }
}

impl FromWorld for Models {
    fn from_world(world: &mut World) -> Self {
        let textures = world.resource::<LightFieldTextures>().clone();
        let dir = crate::asset_root().join("models");
        Self(Model::ALL.map(|model| {
            let path = dir.join(model.file_name());
            let meshes = match ModelMeshes::load(&path) {
                Ok(meshes) => meshes,
                Err(error) => {
                    error!("loading {}, leaving {model:?} undrawn: {error}", path.display());
                    return None;
                }
            };
            let star_shadow = model.star_shadow();
            let mut mesh_assets = world.resource_mut::<Assets<Mesh>>();
            let body = mesh_assets.add(meshes.body);
            let team_paint = meshes.team_paint.map(|mesh| mesh_assets.add(mesh));
            let lamp_meshes: Vec<_> = meshes.lamps.into_iter().map(|lamp| (lamp.lamp, lamp.color, mesh_assets.add(lamp.mesh))).collect();
            let breaches = meshes.breaches.into_iter().map(|mesh| mesh_assets.add(mesh)).collect();
            let fill_meshes: Vec<_> =
                meshes.cargo_fills.into_iter().map(|fill| (fill.color, fill.inboard_x, mesh_assets.add(fill.mesh))).collect();
            let mut materials = world.resource_mut::<Assets<LitMaterial>>();
            let body_material = materials.add(LitMaterial::new(&textures, Color::WHITE, LinearRgba::BLACK, star_shadow));
            let lamps = lamp_meshes
                .into_iter()
                .map(|(lamp, color, mesh)| {
                    let blink = model.blink(lamp);
                    let material = materials.add(LitMaterial::new(&textures, Color::BLACK, color * blink.brightness(0.0), star_shadow));
                    LampAssets { mesh, material, color, blink }
                })
                .collect();
            let cargo_fills = fill_meshes
                .into_iter()
                .map(|(color, inboard_x, mesh)| CargoFillAssets {
                    mesh,
                    material: materials.add(LitMaterial::new(&textures, Color::BLACK, color * CARGO_FILL_BRIGHTNESS, star_shadow)),
                    inboard_x,
                })
                .collect();
            Some(ModelAssets { body, body_material, team_paint, lamps, cargo_fills, breaches })
        }))
    }
}

/// Switches blinking lamps on and off. Their materials only change on a switch, which
/// keeps their bind groups from re-uploading every frame.
fn blink_lamps(time: Res<Time>, models: Res<Models>, mut materials: ResMut<Assets<LitMaterial>>) {
    let seconds = time.elapsed_secs();
    for lamp in models.0.iter().flatten().flat_map(|model| &model.lamps) {
        let emissive = lamp.color * lamp.blink.brightness(seconds);
        // `AssetMut` only marks the material modified when written to, so reading it costs nothing.
        if let Some(mut material) = materials.get_mut(&lamp.material)
            && material.emissive() != emissive
        {
            material.set_emissive(emissive);
        }
    }
}

/// Grows each cargo pod's fill strip with the share of its ship's hold that pod holds, or
/// with how full its transport's container is.
fn fill_cargo_pods(
    mut fills: Query<(&CargoFill, &ChildOf, &mut Transform, &mut Visibility)>,
    ships: Query<&Cargo>,
    transports: Query<&Transport>,
    config: Res<TransportConfig>,
) {
    for (fill, parent, mut transform, mut visibility) in &mut fills {
        let share = if let Ok(cargo) = ships.get(parent.parent()) {
            let per_pod = cargo.capacity.max(1) as f32 / fill.pods.max(1) as f32;
            cargo.units as f32 / per_pod - fill.index as f32
        } else if let Ok(transport) = transports.get(parent.parent()) {
            let units = transport.containers.get(fill.index).map_or(0, |container| container.units());
            units as f32 / config.container_capacity.max(1) as f32
        } else {
            continue;
        };
        let share = share.clamp(0.0, 1.0);
        // Scaled along X about the inboard end.
        let scaled = Transform::from_xyz(fill.inboard_x * (1.0 - share), 0.0, 0.0).with_scale(Vec3::new(share, 1.0, 1.0));
        transform.set_if_neq(scaled);
        visibility.set_if_neq(if share > 0.0 { Visibility::Inherited } else { Visibility::Hidden });
    }
}

/// Shows the torn-open roof of each transport container that has been shot open.
fn show_container_breaches(
    mut breaches: Query<(&ContainerBreach, &ChildOf, &mut Visibility)>,
    transports: Query<&Transport, Changed<Transport>>,
) {
    for (breach, parent, mut visibility) in &mut breaches {
        let Ok(transport) = transports.get(parent.parent()) else { continue };
        let breached = matches!(transport.containers.get(breach.index), Some(Container::Breached));
        visibility.set_if_neq(if breached { Visibility::Inherited } else { Visibility::Hidden });
    }
}

/// A model's meshes before upload, in the game's frame: Z up, metres.
struct ModelMeshes {
    /// Everything painted in its own colour, coloured per vertex.
    body: Mesh,
    team_paint: Option<Mesh>,
    lamps: Vec<LampMesh>,
    /// In fill order.
    cargo_fills: Vec<CargoFillMesh>,
    /// In the containers' order; coloured per vertex, like the body.
    breaches: Vec<Mesh>,
}

struct CargoFillMesh {
    /// The material colour (linear), which the fill glows in.
    color: LinearRgba,
    /// The end of the strip nearest the ship's centre line (X, m).
    inboard_x: f32,
    mesh: Mesh,
}

struct LampMesh {
    lamp: Lamp,
    /// The material colour (linear), which the lamp glows in.
    color: LinearRgba,
    mesh: Mesh,
}

/// Vertices and triangles collected for one mesh.
#[derive(Default)]
struct MeshBuilder {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    colors: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

impl MeshBuilder {
    fn build(self, with_colors: bool) -> Mesh {
        let mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions)
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals)
            .with_inserted_indices(Indices::U32(self.indices));
        if with_colors { mesh.with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.colors) } else { mesh }
    }
}

impl ModelMeshes {
    /// Loads every triangle primitive of the default scene, with node transforms applied,
    /// rotated from glTF's Y up to our Z up (like asteroid models).
    fn load(path: &Path) -> Result<Self, gltf::Error> {
        let (document, buffers, _images) = gltf::import(path)?;
        let mut body = MeshBuilder::default();
        let mut team_paint: Option<MeshBuilder> = None;
        let mut lamps: Vec<(Lamp, LinearRgba, MeshBuilder)> = Vec::new();
        let mut cargo_fills: Vec<(usize, LinearRgba, MeshBuilder)> = Vec::new();
        let mut breaches: Vec<(usize, MeshBuilder)> = Vec::new();

        let y_up_to_z_up = Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2);
        let roots = document.default_scene().or_else(|| document.scenes().next()).into_iter().flat_map(|scene| scene.nodes());
        let mut stack: Vec<(gltf::Node, Mat4)> = roots.map(|node| (node, y_up_to_z_up)).collect();
        while let Some((node, parent)) = stack.pop() {
            let transform = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
            stack.extend(node.children().map(|child| (child, transform)));
            let Some(mesh) = node.mesh() else { continue };
            let normal_matrix = Mat3::from_mat4(transform).inverse().transpose();
            // A mirroring node transform flips the winding.
            let flip = transform.determinant() < 0.0;

            for primitive in mesh.primitives() {
                if primitive.mode() != gltf::mesh::Mode::Triangles {
                    continue;
                }
                let reader = primitive.reader(|buffer| Some(&buffers[buffer.index()]));
                let (Some(positions), Some(normals)) = (reader.read_positions(), reader.read_normals()) else {
                    continue;
                };
                let material = primitive.material();
                let [red, green, blue, alpha] = material.pbr_metallic_roughness().base_color_factor();
                let color = LinearRgba::new(red, green, blue, alpha);
                let builder = match Surface::of(material.name()) {
                    Surface::Paint => &mut body,
                    Surface::Team => team_paint.get_or_insert_default(),
                    Surface::Lamp(lamp) => match lamps.iter().position(|(existing, _, _)| *existing == lamp) {
                        Some(index) => &mut lamps[index].2,
                        None => {
                            lamps.push((lamp, color, MeshBuilder::default()));
                            &mut lamps.last_mut().unwrap().2
                        }
                    },
                    Surface::CargoFill(index) => match cargo_fills.iter().position(|(existing, _, _)| *existing == index) {
                        Some(position) => &mut cargo_fills[position].2,
                        None => {
                            cargo_fills.push((index, color, MeshBuilder::default()));
                            &mut cargo_fills.last_mut().unwrap().2
                        }
                    },
                    Surface::Breach(index) => match breaches.iter().position(|(existing, _)| *existing == index) {
                        Some(position) => &mut breaches[position].1,
                        None => {
                            breaches.push((index, MeshBuilder::default()));
                            &mut breaches.last_mut().unwrap().1
                        }
                    },
                };
                let base = builder.positions.len() as u32;
                builder.positions.extend(positions.map(|p| transform.transform_point3(Vec3::from_array(p)).to_array()));
                builder.normals.extend(normals.map(|n| (normal_matrix * Vec3::from_array(n)).normalize_or_zero().to_array()));
                let vertex_count = builder.positions.len() as u32 - base;
                builder.colors.extend(std::iter::repeat_n(color.to_f32_array(), vertex_count as usize));
                let indices: Vec<u32> = match reader.read_indices() {
                    Some(indices) => indices.into_u32().collect(),
                    None => (0..vertex_count).collect(),
                };
                builder.indices.extend(indices.as_chunks::<3>().0.iter().flat_map(|&[a, b, c]| {
                    if flip { [base + a, base + c, base + b] } else { [base + a, base + b, base + c] }
                }));
            }
        }

        cargo_fills.sort_by_key(|(index, ..)| *index);
        let cargo_fills = cargo_fills
            .into_iter()
            .map(|(_, color, builder)| {
                let xs = builder.positions.iter().map(|position| position[0]);
                let (min_x, max_x) = xs.fold((f32::MAX, f32::MIN), |(min, max), x| (min.min(x), max.max(x)));
                let inboard_x = if min_x.abs() < max_x.abs() { min_x } else { max_x };
                CargoFillMesh { color, inboard_x, mesh: builder.build(false) }
            })
            .collect();
        breaches.sort_by_key(|(index, _)| *index);
        Ok(Self {
            breaches: breaches.into_iter().map(|(_, builder)| builder.build(true)).collect(),
            body: body.build(true),
            team_paint: team_paint.map(|builder| builder.build(false)),
            lamps: lamps.into_iter().map(|(lamp, color, builder)| LampMesh { lamp, color, mesh: builder.build(false) }).collect(),
            cargo_fills,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(model: Model) -> ModelMeshes {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/models").join(model.file_name());
        ModelMeshes::load(&path).unwrap()
    }

    fn mesh_bounds(mesh: &Mesh) -> (Vec3, Vec3) {
        let positions = mesh.attribute(Mesh::ATTRIBUTE_POSITION).unwrap().as_float3().unwrap();
        positions.iter().fold((Vec3::MAX, Vec3::MIN), |(min, max), &p| (min.min(Vec3::from(p)), max.max(Vec3::from(p))))
    }

    /// The bounds of everything in the model.
    fn bounds(meshes: &ModelMeshes) -> (Vec3, Vec3) {
        let all = std::iter::once(&meshes.body)
            .chain(&meshes.team_paint)
            .chain(meshes.lamps.iter().map(|lamp| &lamp.mesh));
        let positions = all.flat_map(|mesh| mesh.attribute(Mesh::ATTRIBUTE_POSITION).unwrap().as_float3().unwrap().iter());
        positions.fold((Vec3::MAX, Vec3::MIN), |(min, max), &p| (min.min(Vec3::from(p)), max.max(Vec3::from(p))))
    }

    fn assert_inside(model: Model, min: Vec2, max: Vec2) {
        let tolerance = 0.1;
        let (model_min, model_max) = bounds(&load(model));
        assert!(
            model_min.xy().cmpge(min - tolerance).all() && model_max.xy().cmple(max + tolerance).all(),
            "{model:?}: {model_min} {model_max}"
        );
    }

    /// The models sit on the sim's shapes: what you see is what you hit. (The turning
    /// parts, turret and sentry head, reach past them with their barrels.)
    #[test]
    fn models_match_their_sim_shapes() {
        use kyper_sim::ship::SHIP_HULL;
        for kind in [DerelictKind::Wreck, DerelictKind::Satellite] {
            let outline_min = kind.outline().iter().fold(Vec2::MAX, |a, &b| a.min(b));
            let outline_max = kind.outline().iter().fold(Vec2::MIN, |a, &b| a.max(b));
            assert_inside(kind.into(), outline_min, outline_max);
            let (min, _) = bounds(&load(kind.into()));
            assert!(min.z > -kind.height() * 0.5 - 0.1, "{kind:?} sits on the plane like its occluder: {min}");
        }
        let half_size = TransportConfig::default().half_size;
        assert_inside(Model::Transport, -half_size, half_size);
        // Each container's window and torn-open roof lie on its hit zone, which reaches out
        // to the hull's flank, where the shots land.
        let transport = load(Model::Transport);
        let zones = TransportConfig::default().containers;
        assert_eq!((transport.cargo_fills.len(), transport.breaches.len()), (zones.len(), zones.len()));
        for (index, zone) in zones.iter().enumerate() {
            assert!(zone.min.cmpge(-half_size).all() && zone.max.cmple(half_size).all(), "zone {index} is on the hull: {zone:?}");
            assert!(zone.min.x.abs() == half_size.x || zone.max.x.abs() == half_size.x, "zone {index} reaches the flank: {zone:?}");
            for (part, mesh) in [("window", &transport.cargo_fills[index].mesh), ("breach", &transport.breaches[index])] {
                let (min, max) = mesh_bounds(mesh);
                let inside = zone.inflate(0.01).contains(min.xy()) && zone.inflate(0.01).contains(max.xy());
                // Most of the zone's width, not a corner of it.
                let covers = max.x - min.x > zone.width() * 0.6;
                assert!(inside && covers, "container {index}'s {part} {min} {max} lies on its zone {zone:?}");
            }
        }
        let half_size = SentryConfig::default().half_size;
        assert_inside(Model::SentryBase, -half_size, half_size);
        let hull_min = SHIP_HULL.iter().fold(Vec2::MAX, |a, &b| a.min(b));
        let hull_max = SHIP_HULL.iter().fold(Vec2::MIN, |a, &b| a.max(b));
        assert_inside(Model::Ship, hull_min, hull_max);
        // Every turret turns on the same mount, and its barrel ends just short of where its
        // shots spawn.
        let configs = (CannonConfig::default(), ChargeCannonConfig::default(), GrenadeLauncherConfig::default());
        for (kind, muzzle_offset) in [
            (WeaponKind::Cannon, configs.0.muzzle_offset),
            (WeaponKind::ChargeCannon, configs.1.muzzle_offset),
            (WeaponKind::GrenadeLauncher, configs.2.muzzle_offset),
        ] {
            let (min, max) = bounds(&load(kind.into()));
            assert!(min.z.abs() < 0.01 && (min.x + max.x).abs() < 0.05, "{kind:?} sits on the mount: {min} {max}");
            assert!(max.y < muzzle_offset && max.y > muzzle_offset - 0.4, "{kind:?}'s barrel ends just short of {muzzle_offset}: {max}");
        }
    }

    #[test]
    fn models_have_their_lamps_and_paint() {
        let lamps = |model| load(model).lamps.into_iter().map(|lamp| lamp.lamp).collect::<Vec<_>>();
        for model in [Model::Transport, Model::Ship] {
            let found = lamps(model);
            assert!(found.contains(&Lamp::NavRed) && found.contains(&Lamp::NavGreen), "{model:?}: {found:?}");
        }
        // Green blinking on a derelict reads as a salvage marker.
        for model in [Model::Wreck, Model::Satellite] {
            let found = lamps(model);
            assert!(found.contains(&Lamp::NavRed) && !found.contains(&Lamp::NavGreen), "{model:?}: {found:?}");
        }
        assert!(lamps(Model::SentryHead).contains(&Lamp::Lens), "the searchlight");
        for model in [Model::CannonTurret, Model::ChargeCannonTurret, Model::GrenadeLauncherTurret] {
            assert!(lamps(model).contains(&Lamp::Lens), "{model:?}'s sight");
        }
        for model in Model::ALL {
            let painted =
                matches!(model, Model::Ship | Model::CannonTurret | Model::ChargeCannonTurret | Model::GrenadeLauncherTurret);
            assert_eq!(load(model).team_paint.is_some(), painted, "{model:?}");
        }
        // Six pods (containers on the transport), filling front to back a pair at a time,
        // each strip starting inboard.
        for model in [Model::Ship, Model::Transport] {
            let fills = load(model).cargo_fills;
            assert_eq!(fills.len(), 6, "{model:?}");
            for pair in fills.chunks(2) {
                assert!(pair[0].inboard_x < 0.0 && pair[1].inboard_x > 0.0, "{model:?}: left then right");
                assert!((pair[0].inboard_x + pair[1].inboard_x).abs() < 1e-3, "{model:?}: mirrored");
            }
        }
        assert!(load(Model::Ship).breaches.is_empty());
    }

    #[test]
    fn missing_and_broken_models_are_errors() {
        let dir = std::env::temp_dir().join("kyper_models_test");
        std::fs::create_dir_all(&dir).unwrap();
        let broken = dir.join("broken.glb");
        std::fs::write(&broken, b"not a model").unwrap();
        assert!(ModelMeshes::load(&broken).is_err());
        assert!(ModelMeshes::load(&dir.join("missing.glb")).is_err());
    }

    #[test]
    fn flashes_are_short_and_bright() {
        let flash = Blink::Flash { period: 1.0, duration: 0.2, phase: 0.5, brightness: 4.0 };
        assert_eq!(flash.brightness(0.55), 4.0);
        assert_eq!(flash.brightness(0.8), UNLIT_BRIGHTNESS);
        assert_eq!(flash.brightness(0.1), UNLIT_BRIGHTNESS);
        assert_eq!(flash.brightness(1.6), 4.0);
    }
}
