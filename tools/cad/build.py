"""Assemble ship configurations from parts, export them as glTF and render previews.

    cd tools/cad && uv run python build.py <out_dir> [--render]

Writes `<out_dir>/<config>.glb` per configuration and `<out_dir>/parts/<part>.glb` per
part. The game's models (player ship and its turrets, sentry, derelicts, transport,
canister, the mining rig, the clamp arms, the ram bow) go straight to the client's `assets/models/`. With `--render`, Blender renders
previews next to the ships and parts, and to `<out_dir>/models/` for the game's models
(see `render.py`).
"""

import json
import pathlib
import struct
import subprocess
import sys

from build123d import Compound, Cylinder, Pos, export_gltf

from kyper_cad import bow, canister, clamp, derelicts, hull, parts, player, rig, sentry, style, transport
from kyper_cad.common import MIN_Z

BLENDER = "/Applications/Blender.app/Contents/MacOS/Blender"
MODELS_DIR = pathlib.Path(__file__).resolve().parents[2] / "crates/kyper_client/assets/models"

small_block = lambda: parts.block_engine(width=110, height=100, length=210)
small_bell = lambda: parts.bell_engine(radius=55, length=230)
sphere_pair = lambda: parts.sphere_tank(radius=90, count=2)

# Which part goes in which socket. Sockets left out get a cover cap.
CONFIGS = {
    "pathfinder": {
        "hull": hull.surveyor,
        "engine.main": parts.block_engine,
        "side.left": parts.solar_panel,
        "side.right": parts.solar_panel,
        "dorsal.rear": parts.sensor_pack,
    },
    "hauler": {
        "hull": hull.surveyor,
        "engine.main": parts.bell_engine,
        "engine.left": small_block,
        "engine.right": small_block,
        "side.left": sphere_pair,
        "side.right": sphere_pair,
        "dorsal": parts.turret,
        "dorsal.rear": parts.sensor_pack,
    },
    "interceptor": {
        "hull": hull.surveyor,
        "engine.main": parts.block_engine,
        "engine.left": small_block,
        "engine.right": small_block,
        "side.left": parts.radiator,
        "side.right": parts.radiator,
        "dorsal": parts.turret,
    },
    "prospector": {
        "hull": hull.longbow,
        "engine.main": parts.bell_engine,
        "engine.left": small_block,
        "engine.right": small_block,
        "side.front.left": parts.sphere_tank,
        "side.front.right": parts.sphere_tank,
        "side.rear.left": parts.radiator,
        "side.rear.right": parts.radiator,
        "dorsal.mid": parts.dish_antenna,
        "dorsal.rear": parts.lattice_mast,
    },
    "tanker": {
        "hull": hull.longbow,
        "engine.main": parts.bell_engine,
        "engine.left": small_bell,
        "engine.right": small_bell,
        "side.front.left": sphere_pair,
        "side.front.right": sphere_pair,
        "side.rear.left": parts.tank,
        "side.rear.right": parts.tank,
        "dorsal": parts.turret,
        "dorsal.mid": sphere_pair,
        "dorsal.rear": parts.sensor_pack,
    },
    "relay": {
        "hull": hull.longbow,
        "engine.main": parts.block_engine,
        "side.front.left": parts.radiator,
        "side.front.right": parts.radiator,
        "side.rear.left": parts.solar_panel,
        "side.rear.right": parts.solar_panel,
        "dorsal": parts.sensor_pack,
        "dorsal.mid": parts.dish_antenna,
        "dorsal.rear": parts.lattice_mast,
    },
}

PARTS = {
    "surveyor": hull.surveyor,
    "longbow": hull.longbow,
    "block_engine": parts.block_engine,
    "bell_engine": parts.bell_engine,
    "tank": parts.tank,
    "sphere_tank": parts.sphere_tank,
    "sphere_tank_2": sphere_pair,
    "solar_panel": parts.solar_panel,
    "radiator": parts.radiator,
    "dish_antenna": parts.dish_antenna,
    "lattice_mast": parts.lattice_mast,
    "sensor_pack": parts.sensor_pack,
    "turret": parts.turret,
    "cap": parts.cap,
}


# The game's models (`kyper_client/src/models.rs`), not assembled from sockets.
GAME_MODELS = {
    "ship": player.ship,
    "mining_laser_turret": player.mining_laser_turret,
    "cannon_turret": player.cannon_turret,
    "charge_cannon_turret": player.charge_cannon_turret,
    "grenade_launcher_turret": player.grenade_launcher_turret,
    "sentry_base": sentry.base,
    "sentry_head": sentry.head,
    "wreck": derelicts.wreck,
    "satellite": derelicts.satellite,
    "transport": transport.transport,
    "canister": canister.canister,
    "rig_base": rig.base,
    "rig_bit": rig.bit,
    "rig_beacon": rig.beacon,
    "clamp_upper_arm": clamp.upper_arm,
    "clamp_forearm": clamp.forearm,
    "ram_bow": bow.ram_bow,
}


class Blocked(Exception):
    pass


def check_sweeps(name, shapes):
    """Parts that turn (turrets) must have their whole sweep clear of everything else."""
    for part in shapes:
        for radius, bottom, top in getattr(part, "sweeps", []):
            swept = part.location * (Pos(0, 0, bottom) * Cylinder(radius, top - bottom, align=MIN_Z))
            for other in shapes:
                if other is part:
                    continue
                for child in other.children:
                    placed = other.location * child
                    if (swept & placed).volume > 1.0:
                        raise Blocked(f"{name}: {part.label} can't turn, {other.label}/{child.label} is in the way")


def assemble_ship(name, config):
    body = config["hull"]()
    mounted = []
    for socket_name, joint in body.joints.items():
        if socket_name == "mount":
            continue
        part = config.get(socket_name, parts.cap)()
        joint.connect_to(part.joints["mount"])
        mounted.append(part)
    check_sweeps(name, [body, *mounted])
    return Compound(children=[body, *mounted], label=name)


def export(shape, path, linear_deflection=0.15, angular_deflection=0.15):
    """Tessellate and write a glTF. Deflections are in millimetres and radians."""
    path.parent.mkdir(parents=True, exist_ok=True)
    if not export_gltf(shape, str(path), binary=True, linear_deflection=linear_deflection, angular_deflection=angular_deflection):
        raise RuntimeError(f"export failed: {path}")
    name_materials(path)
    return path


def name_materials(path):
    """Rename each glTF material after its `style` material. The exporter only knows the
    colours (it names materials `mat_<n>`); it writes them in linear RGB, as OCCT keeps them."""
    data = path.read_bytes()
    magic, version, _ = struct.unpack_from("<4sII", data)
    json_length, json_type = struct.unpack_from("<I4s", data, 12)
    assert magic == b"glTF" and version == 2 and json_type == b"JSON", f"{path}: not a binary glTF 2"
    document = json.loads(data[20 : 20 + json_length])
    rest = data[20 + json_length :]

    def linear(material):
        rgb = material.color.wrapped.GetRGB()
        return (rgb.Red(), rgb.Green(), rgb.Blue())

    for gltf_material in document.get("materials", []):
        color = gltf_material["pbrMetallicRoughness"]["baseColorFactor"][:3]
        found = [material for material in style.ALL if all(abs(a - b) < 1e-5 for a, b in zip(color, linear(material)))]
        if len(found) != 1:
            raise RuntimeError(f"{path}: {gltf_material['name']} {color} is not exactly one style material: {found}")
        gltf_material["name"] = found[0].name

    encoded = json.dumps(document, separators=(",", ":")).encode()
    encoded += b" " * (-len(encoded) % 4)
    chunk = struct.pack("<I4s", len(encoded), b"JSON") + encoded
    path.write_bytes(struct.pack("<4sII", b"glTF", 2, 12 + len(chunk) + len(rest)) + chunk + rest)


def main():
    out_dir = pathlib.Path(sys.argv[1]).resolve()
    exported = []  # (model, preview dir)
    for name, config in CONFIGS.items():
        exported.append((export(assemble_ship(name, config), out_dir / f"{name}.glb"), out_dir))
        print("built", name)
    for name, build in PARTS.items():
        exported.append((export(build(), out_dir / "parts" / f"{name}.glb"), out_dir / "parts"))
        print("built part", name)
    for name, build in GAME_MODELS.items():
        # Seen at gameplay zoom: coarse enough to keep the triangle count down.
        model = export(build(), MODELS_DIR / f"{name}.glb", linear_deflection=4.0, angular_deflection=0.35)
        exported.append((model, out_dir / "models"))
        print("built game model", name)
    if "--render" in sys.argv:
        render = pathlib.Path(__file__).with_name("render.py")
        for model, preview_dir in exported:
            preview_dir.mkdir(parents=True, exist_ok=True)
            subprocess.run(
                [BLENDER, "-b", "--factory-startup", "--python", str(render), "--", str(preview_dir), str(model)],
                check=True,
                capture_output=True,
            )
        print("rendered", len(exported), "models")


main()
