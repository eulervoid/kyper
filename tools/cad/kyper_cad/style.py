"""Shared materials. Each one becomes its own glTF material, under its name (see
`finish_materials` in `build.py`), so the game and the preview renderer can tell them apart.

The lamp materials (`lamp.*`), `team`, `cargo.*` and `breach.*` are a contract with the client
(`kyper_client/src/models.rs`): it draws the lamps as lights in their colour, the nav
lamps blinking, a canister's signal lamps by its state and a mining rig's lamps while it
drills, repaints `team` in each player's colour, fills the cargo pods' windows (`cargo.<n>`,
in fill order) as the hold fills, and a canister's window as it fills, and shows a
transport container's `breach.<n>` once it is shot open. Rename them in both places; their
colours are free to change, but the exporter tells materials apart by colour, so the
numbered ones differ a little.

Each material's `Finish` is written into the glTF (`metallicFactor`, `roughnessFactor`), where
both the game and the preview renderer read it. After changing one, `build.py --finishes`
updates the exported models without building them again."""

from typing import NamedTuple

from build123d import Color


class Finish(NamedTuple):
    """How a surface takes the light. Nothing is fully metallic: there is no environment to
    reflect, so metal would turn black away from a light."""

    metallic: float
    roughness: float


BARE = Finish(0.55, 0.42)  # bare or anodised metal
MECHANISM = Finish(0.4, 0.5)  # dark, oiled metal
CERAMIC = Finish(0.25, 0.46)  # the hull's skin
ARMOUR = Finish(0.15, 0.48)  # painted plates
PAINT = Finish(0.0, 0.4)  # accents and markings
LIVERY = Finish(0.0, 0.32)  # glossy team paint
COPPER_FINISH = Finish(0.6, 0.34)
FOIL_FINISH = Finish(0.6, 0.24)  # crinkled, but shiny
GLASS_FINISH = Finish(0.0, 0.1)
BLACK_GLOSS = Finish(0.0, 0.3)  # the Guards' hulls
CHALK = Finish(0.0, 0.8)  # bleached paint
CHALK_METAL = Finish(0.2, 0.68)  # bleached metal
BURNT = Finish(0.0, 0.92)  # soot
LAMP = Finish(0.0, 0.4)  # glows, so its finish hardly shows


class Material(NamedTuple):
    name: str
    color: Color
    finish: Finish


HULL = Material("hull", Color("#92969b"), CERAMIC)  # cool grey ceramic
PLATE = Material("plate", Color("#c3c7c8"), ARMOUR)  # pale armour and radiator plates
PANEL = Material("panel", Color("#555b62"), BARE)  # gunmetal: machinery and inset panels
DARK = Material("dark", Color("#202226"), MECHANISM)  # graphite: bolts, vents, mechanisms
TEAL = Material("teal", Color("#2f6e66"), PAINT)  # accent
PEACH = Material("peach", Color("#b4602c"), PAINT)  # accent: safety orange
COPPER = Material("copper", Color("#8f5a38"), COPPER_FINISH)  # coils, busbars and coolant lines
HAZARD = Material("hazard", Color("#c79c2e"), PAINT)  # warning stripes
MARK = Material("mark", Color("#e4e6e2"), PAINT)  # stencilled lines: datums, ticks, registration crosses
CLAMP = Material("clamp", Color("#f4f1e8"), PAINT)  # clamp arms and press jaws: near white, to stand out from hulls and rocks without a glow
ALERT = Material("alert", Color("#9c2f28"), PAINT)  # hostile machinery
OBSIDIAN = Material("obsidian", Color("#14161b"), BLACK_GLOSS)  # the Guards' hulls
GLASS = Material("glass", Color("#0f1d26"), GLASS_FINISH)  # camera lenses, windows over a store
SOLAR_CELL = Material("solar_cell", Color("#1a4084"), Finish(0.0, 0.2))  # dark blue, under glass
GLOW = Material("lamp.glow", Color("#c8ecff"), LAMP)  # engine cores
LENS = Material("lamp.lens", Color("#fff1d0"), LAMP)  # headlights, searchlights, guide lights
NAV_RED = Material("lamp.nav_red", Color("#ff4a3d"), LAMP)  # navigation light, left
NAV_GREEN = Material("lamp.nav_green", Color("#4dff88"), LAMP)  # navigation light, right
WINDOW = Material("lamp.window", Color("#ffb45c"), LAMP)  # the base station's windows with somebody in
SIGNAL = Material("lamp.signal", Color("#ffb13b"), LAMP)  # a canister's lamps, blinking by its state
BEACON = Material("lamp.beacon", Color("#ff9a1f"), LAMP)  # a mining rig's turning beacon
HOPPER = Material("lamp.hopper", Color("#5cf0c8"), LAMP)  # a mining rig's hopper rim, lit in its vein's colour
PRESS = Material("lamp.press", Color("#ffb84d"), LAMP)  # the bed of a compressing rig's press, glowing in the colour of what it presses (the client's)
CORE = Material("lamp.core", Color("#b47cff"), LAMP)  # the glass of a synthesizer's core, glowing in the colour of what it makes while it works (the client's)
SCORCH = Material("scorch", Color("#1f1b19"), BURNT)  # burn marks on derelicts
FOIL = Material("foil", Color("#86692f"), FOIL_FINISH)  # gold insulation foil on satellites
TEAM = Material("team", Color("#36a6d9"), LIVERY)  # team paint: the client repaints it in the player's colour

# The same materials after decades in the star's light: chalky, their colours washed out.
BLEACHED_HULL = Material("bleached.hull", Color("#dcd8cc"), CHALK)
BLEACHED_PLATE = Material("bleached.plate", Color("#f2efe6"), CHALK)
BLEACHED_PANEL = Material("bleached.panel", Color("#a19d94"), CHALK_METAL)
BLEACHED_PAINT = Material("bleached.paint", Color("#dcbcae"), CHALK)  # livery that was red once
BLEACHED_ORANGE = Material("bleached.orange", Color("#d6b897"), CHALK)
BLEACHED_YELLOW = Material("bleached.yellow", Color("#ddd3ae"), CHALK)
BLEACHED_COPPER = Material("bleached.copper", Color("#6f8a7c"), CHALK_METAL)  # verdigris
BLEACHED_GLASS = Material("bleached.glass", Color("#48504f"), Finish(0.0, 0.45))  # crazed and dull
PRIMER = Material("primer", Color("#a98b78"), CHALK)  # where the paint flaked off
SOOT = Material("soot", Color("#4b4640"), BURNT)  # blackened, further from a blast than `SCORCH`
BLEACHED = [BLEACHED_HULL, BLEACHED_PLATE, BLEACHED_PANEL, BLEACHED_PAINT, BLEACHED_ORANGE, BLEACHED_YELLOW, BLEACHED_COPPER, BLEACHED_GLASS, PRIMER, SOOT]

# A mining rig's running lamps, lit in turn in this order; one per lamp along each row.
CHASE = [Material(f"lamp.chase.{n}", Color(f"#ffd27{n}"), LAMP) for n in range(6)]
# The glow of substances in a cargo pod's or container's window, one per pod; in a synthesizer's tanks,
# which the client draws in the colour of what they hold.
CARGO = [Material(f"cargo.{n}", Color(f"#66ffc{n}"), LAMP) for n in range(6)]
# The torn-open roof of a transport's cargo container, one per container (numbered like
# `CARGO`), hidden until the container is shot open.
BREACH = [Material(f"breach.{n}", Color(f"#2b201{n}"), BURNT) for n in range(6)]

ALL = [HULL, PLATE, PANEL, DARK, TEAL, PEACH, COPPER, HAZARD, MARK, CLAMP, ALERT, OBSIDIAN, GLASS, SOLAR_CELL, GLOW, LENS, NAV_RED, NAV_GREEN, WINDOW, SIGNAL, BEACON, HOPPER, PRESS, CORE, SCORCH, FOIL, TEAM, *BLEACHED, *CHASE, *CARGO, *BREACH]
