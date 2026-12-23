"""Assemble ship configurations from parts, export them as glTF and render previews.

    cd tools/cad && uv run python build.py <out_dir> [--render] [<game model>...]
    cd tools/cad && uv run python build.py --finishes

Writes `<out_dir>/<config>.glb` per configuration and `<out_dir>/parts/<part>.glb` per
part. The game's models (`GAME_MODELS`: the ships' turrets and modules, the hazards, the
Guards, the items, sentry, derelicts, transport, canister, mining rig and clamp arms) go
straight to the client's `assets/models/`. With `--render`, Blender renders
previews next to the ships and parts, and to `<out_dir>/models/` for the game's models
(see `render.py`). Naming game models builds only those. Builds run in parallel.
`--finishes` builds nothing: it writes the finishes in `style.py` into the exported models.
"""

import json
import pathlib
import struct
import subprocess
import sys
from concurrent.futures import ProcessPoolExecutor, ThreadPoolExecutor

from build123d import Compound, Cylinder, Pos, export_gltf

from kyper_cad import bow, canister, clamp, derelicts, hazards, hull, items, modules, parts, player, rig, sentry, style, transport, turrets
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
    "mining_laser_turret": turrets.mining_laser_turret,
    "cannon_turret": turrets.cannon_turret,
    "charge_cannon_turret": turrets.charge_cannon_turret,
    "grenade_launcher_turret": turrets.grenade_launcher_turret,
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
    "mine": hazards.mine,
    "seeker": hazards.seeker,
    "grappler": hazards.grappler,
    "scavenger": hazards.scavenger,
    "nest": hazards.nest,
    "probe_basic": hazards.basic_probe,
    "probe_drone": hazards.drone_probe,
    "decoy": hazards.decoy,
    "guard_ship": hazards.guard_ship,
    "guard_scout": hazards.guard_scout,
    "guard_probe": hazards.guard_probe,
    "pickup_bracket": items.pickup_bracket,
    "item_shield_charge": items.shield_charge,
    "item_repair_kit": items.repair_kit,
    "item_flare": items.flare,
    "item_smoke": items.smoke,
    "item_rocket": items.rocket,
    # The ship's modules.
    "bow_basic": modules.basic_bow,
    "bow_ram": bow.ram_bow,
    "core_basic": modules.basic_core,
    "core_large": modules.large_core,
    "core_fusion": modules.fusion_core,
    "frame": modules.frame,
    "cargo_pod": modules.cargo_pod,
    "stern": modules.stern,
    "engine_small": modules.small_engine,
    "engine_large": modules.large_engine,
    "engine_double": modules.double_engine,
    "engine_vectored": modules.vectored_engine,
    "engine_wing_left": modules.left_engine_wing,
    "engine_wing_right": modules.right_engine_wing,
    "jets_basic": modules.basic_jets,
    "jets_strong": modules.strong_jets,
    "jets_vectored": modules.vectored_jets,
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
    finish_materials(path)
    return path


def finish_materials(path):
    """Give each glTF material the name and the finish of its `style` material. The exporter only
    knows the colours (it names materials `mat_<n>`); it writes them in linear RGB, as OCCT keeps them."""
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
        # By name if it already has one of ours (`--finishes`).
        found = [material for material in style.ALL if material.name == gltf_material["name"]]
        found = found or [material for material in style.ALL if all(abs(a - b) < 1e-5 for a, b in zip(color, linear(material)))]
        if len(found) != 1:
            raise RuntimeError(f"{path}: {gltf_material['name']} {color} is not exactly one style material: {found}")
        gltf_material["name"] = found[0].name
        gltf_material["pbrMetallicRoughness"].update(metallicFactor=found[0].finish.metallic, roughnessFactor=found[0].finish.roughness)

    encoded = json.dumps(document, separators=(",", ":")).encode()
    encoded += b" " * (-len(encoded) % 4)
    chunk = struct.pack("<I4s", len(encoded), b"JSON") + encoded
    path.write_bytes(struct.pack("<4sII", b"glTF", 2, 12 + len(chunk) + len(rest)) + chunk + rest)


# Builds and previews at a time: each holds a core, and a preview the GPU.
BUILD_WORKERS = 6
RENDER_WORKERS = 3


def build_ship(name, out_dir):
    return export(assemble_ship(name, CONFIGS[name]), out_dir / f"{name}.glb"), out_dir


def build_part(name, out_dir):
    return export(PARTS[name](), out_dir / "parts" / f"{name}.glb"), out_dir / "parts"


def build_game_model(name, out_dir):
    # Seen at gameplay zoom: coarse enough to keep the triangle count down.
    model = export(GAME_MODELS[name](), MODELS_DIR / f"{name}.glb", linear_deflection=4.0, angular_deflection=0.35)
    return model, out_dir / "models"


def render_previews(preview_dir, models):
    preview_dir.mkdir(parents=True, exist_ok=True)
    render = pathlib.Path(__file__).with_name("render.py")
    subprocess.run(
        [BLENDER, "-b", "--factory-startup", "--python", str(render), "--", str(preview_dir), *map(str, models)],
        check=True,
        capture_output=True,
    )


def main():
    if sys.argv[1:] == ["--finishes"]:
        for path in sorted(MODELS_DIR.glob("*.glb")):
            finish_materials(path)
        return
    arguments = [argument for argument in sys.argv[1:] if argument != "--render"]
    out_dir, named = pathlib.Path(arguments[0]).resolve(), arguments[1:]
    unknown = set(named) - set(GAME_MODELS)
    if unknown:
        raise SystemExit(f"no such game model: {', '.join(sorted(unknown))}")
    jobs = [(build_game_model, name) for name in named or GAME_MODELS]
    if not named:
        jobs += [(build_ship, name) for name in CONFIGS] + [(build_part, name) for name in PARTS]
    exported, failed = {}, []  # exported: preview dir -> models
    with ProcessPoolExecutor(BUILD_WORKERS) as pool:
        futures = [(name, pool.submit(build, name, out_dir)) for build, name in jobs]
        for name, future in futures:
            try:
                model, preview_dir = future.result()
            except Exception as error:
                failed.append(name)
                print(f"FAILED {name}: {error!r}", flush=True)
                continue
            exported.setdefault(preview_dir, []).append(model)
            print("built", name, flush=True)
    if "--render" in sys.argv:
        # A few models per Blender, so its start-up isn't paid for each.
        batches = [(preview_dir, models[start::RENDER_WORKERS]) for preview_dir, models in exported.items() for start in range(RENDER_WORKERS)]
        with ThreadPoolExecutor(RENDER_WORKERS) as pool:
            list(pool.map(lambda batch: render_previews(*batch), [batch for batch in batches if batch[1]]))
        print("rendered", sum(map(len, exported.values())), "models")
    if failed:
        raise SystemExit(f"failed: {', '.join(failed)}")


if __name__ == "__main__":
    main()
