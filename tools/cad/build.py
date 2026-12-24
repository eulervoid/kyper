"""Build the game's models, export them as glTF and render previews.

    cd tools/cad && uv run python build.py [--render <preview dir>] [<model>...]
    cd tools/cad && uv run python build.py --finishes

Writes the models (`MODELS`: the ships' turrets and modules, the hazards, the Guards, the
items, sentry, derelicts, transport and its docking arms, base station, canister, rigs, canister
depot, synthesizer and clamp arms) straight to the client's `assets/models/`. Naming models builds only those. Builds run in parallel. With
`--render`, Blender renders previews of them into the given directory (see `render.py`).
`--finishes` builds nothing: it writes the finishes in `style.py` into the exported models.
"""

import argparse
import json
import pathlib
import struct
import subprocess
from concurrent.futures import ProcessPoolExecutor, ThreadPoolExecutor

from build123d import export_gltf

from kyper_cad import bow, canister, clamp, compressing_rig, depot, derelicts, hazards, items, modules, rig, sentry, station, style, synthesizer, transport, turrets

BLENDER = "/Applications/Blender.app/Contents/MacOS/Blender"
MODELS_DIR = pathlib.Path(__file__).resolve().parents[2] / "crates/kyper_client/assets/models"

# By the name the client loads them under (`kyper_client/src/models.rs`).
MODELS = {
    "mining_laser_turret": turrets.mining_laser_turret,
    "cannon_turret": turrets.cannon_turret,
    "charge_cannon_turret": turrets.charge_cannon_turret,
    "grenade_launcher_turret": turrets.grenade_launcher_turret,
    "ion_cannon_turret": turrets.ion_cannon_turret,
    "sentry_base": sentry.base,
    "sentry_head": sentry.head,
    "wreck": derelicts.wreck,
    "satellite": derelicts.satellite,
    "transport": transport.transport,
    "docking_upper_arm": transport.docking_upper_arm,
    "docking_forearm": transport.docking_forearm,
    "station_outpost": station.outpost,
    "canister": canister.canister,
    "rig_base": rig.base,
    "rig_bit": rig.bit,
    "rig_beacon": rig.beacon,
    "depot": depot.depot,
    "collector": depot.collector,
    "synthesizer": synthesizer.base,
    "synthesizer_rotor": synthesizer.rotor,
    "compressing_rig_base": compressing_rig.base,
    "compressing_rig_jaw": compressing_rig.jaw,
    "clamp_upper_arm": clamp.upper_arm,
    "clamp_forearm": clamp.forearm,
    "mine": hazards.mine,
    "seeker": hazards.seeker,
    "grappler": hazards.grappler,
    "scavenger": hazards.scavenger,
    "nest": hazards.nest,
    "probe_basic": hazards.basic_probe,
    "probe_drone": hazards.drone_probe,
    "prospector": hazards.prospector,
    "decoy": hazards.decoy,
    "guard_ship": hazards.guard_ship,
    "guard_scout": hazards.guard_scout,
    "guard_probe": hazards.guard_probe,
    "pickup_bracket": items.pickup_bracket,
    "item_shield_charge": items.shield_charge,
    "item_repair_kit": items.repair_kit,
    "item_flare": items.flare,
    "item_relic": items.relic,
    "item_data_core": items.data_core,
    "item_warp_beacon": items.warp_beacon,
    "item_scrap": items.scrap,
    "item_electronics": items.electronics,
    "item_drone_core": items.drone_core,
    "item_smoke": items.smoke,
    "item_rocket": items.rocket,
    # The ship's modules.
    "bow_basic": modules.basic_bow,
    "bow_ram": bow.ram_bow,
    "bow_scanner": bow.scanner_bow,
    "bow_salvage": bow.salvage_bow,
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


def export(shape, path, linear_deflection, angular_deflection):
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


def build_model(name):
    # Seen at gameplay zoom: coarse enough to keep the triangle count down. The station is seen from
    # further away, and most of it is thin rods.
    linear, angular = (6.0, 0.6) if name == "station_outpost" else (4.0, 0.35)
    return export(MODELS[name](), MODELS_DIR / f"{name}.glb", linear_deflection=linear, angular_deflection=angular)


def render_previews(preview_dir, models):
    preview_dir.mkdir(parents=True, exist_ok=True)
    render = pathlib.Path(__file__).with_name("render.py")
    subprocess.run(
        [BLENDER, "-b", "--factory-startup", "--python", str(render), "--", str(preview_dir), *map(str, models)],
        check=True,
        capture_output=True,
    )


def main():
    parser = argparse.ArgumentParser(description="Build the game's models.")
    parser.add_argument("models", nargs="*", metavar="model", help="build only these (default: all)")
    parser.add_argument("--render", type=pathlib.Path, metavar="DIR", help="render previews into DIR")
    parser.add_argument("--finishes", action="store_true", help="build nothing, write the finishes into the exported models")
    arguments = parser.parse_args()
    if arguments.finishes:
        for path in sorted(MODELS_DIR.glob("*.glb")):
            finish_materials(path)
        return
    unknown = set(arguments.models) - set(MODELS)
    if unknown:
        parser.error(f"no such model: {', '.join(sorted(unknown))}")
    exported, failed = [], []
    with ProcessPoolExecutor(BUILD_WORKERS) as pool:
        futures = [(name, pool.submit(build_model, name)) for name in arguments.models or MODELS]
        for name, future in futures:
            try:
                exported.append(future.result())
            except Exception as error:
                failed.append(name)
                print(f"FAILED {name}: {error!r}", flush=True)
                continue
            print("built", name, flush=True)
    if arguments.render:
        # A few models per Blender, so its start-up isn't paid for each.
        batches = [batch for start in range(RENDER_WORKERS) if (batch := exported[start::RENDER_WORKERS])]
        with ThreadPoolExecutor(RENDER_WORKERS) as pool:
            list(pool.map(lambda batch: render_previews(arguments.render.resolve(), batch), batches))
        print("rendered", len(exported), "models")
    if failed:
        raise SystemExit(f"failed: {', '.join(failed)}")


if __name__ == "__main__":
    main()
