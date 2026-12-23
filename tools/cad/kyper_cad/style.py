"""Shared materials. Each one becomes its own glTF material, under its name (see
`name_materials` in `build.py`), so the game and the preview renderer can tell them apart.

The lamp materials (`lamp.*`), `team`, `cargo.*` and `breach.*` are a contract with the client
(`kyper_client/src/models.rs`): it draws the lamps as lights in their colour, the nav
lamps blinking, a canister's signal lamps by its state and a mining rig's lamps while it
drills, repaints `team` in each player's colour, fills the cargo pods' windows (`cargo.<n>`,
in fill order) as the hold fills, and a canister's window as it fills, and shows a
transport container's `breach.<n>` once it is shot open. Rename them in both places; their
colours are free to change, but the exporter tells materials apart by colour, so the
numbered ones differ a little."""

from typing import NamedTuple

from build123d import Color


class Material(NamedTuple):
    name: str
    color: Color


HULL = Material("hull", Color("#92969b"))  # cool grey ceramic
PLATE = Material("plate", Color("#c3c7c8"))  # pale armour and radiator plates
PANEL = Material("panel", Color("#555b62"))  # gunmetal: machinery and inset panels
DARK = Material("dark", Color("#202226"))  # graphite: bolts, vents, mechanisms
TEAL = Material("teal", Color("#2f6e66"))  # accent
PEACH = Material("peach", Color("#b4602c"))  # accent: safety orange
COPPER = Material("copper", Color("#8f5a38"))  # coils, busbars and coolant lines
HAZARD = Material("hazard", Color("#c79c2e"))  # warning stripes
MARK = Material("mark", Color("#e4e6e2"))  # stencilled lines: datums, ticks, registration crosses
CLAMP = Material("clamp", Color("#f4f1e8"))  # clamp arms: near white, to stand out from hulls and rocks without a glow
ALERT = Material("alert", Color("#9c2f28"))  # hostile machinery
OBSIDIAN = Material("obsidian", Color("#14161b"))  # the Guards' hulls
GLASS = Material("glass", Color("#0f1d26"))  # cockpit glass and solar cells
GLOW = Material("lamp.glow", Color("#c8ecff"))  # engine cores
LENS = Material("lamp.lens", Color("#fff1d0"))  # headlights, searchlights, guide lights
NAV_RED = Material("lamp.nav_red", Color("#ff4a3d"))  # navigation light, left
NAV_GREEN = Material("lamp.nav_green", Color("#4dff88"))  # navigation light, right
SIGNAL = Material("lamp.signal", Color("#ffb13b"))  # a canister's lamps, blinking by its state
BEACON = Material("lamp.beacon", Color("#ff9a1f"))  # a mining rig's turning beacon
HOPPER = Material("lamp.hopper", Color("#5cf0c8"))  # a mining rig's hopper rim, lit in its vein's colour
SCORCH = Material("scorch", Color("#1f1b19"))  # burn marks on derelicts
FOIL = Material("foil", Color("#86692f"))  # gold insulation foil on satellites
TEAM = Material("team", Color("#36a6d9"))  # team paint: the client repaints it in the player's colour

# The same materials after decades in the star's light: chalky, their colours washed out.
BLEACHED_HULL = Material("bleached.hull", Color("#dcd8cc"))
BLEACHED_PLATE = Material("bleached.plate", Color("#f2efe6"))
BLEACHED_PANEL = Material("bleached.panel", Color("#a19d94"))
BLEACHED_PAINT = Material("bleached.paint", Color("#dcbcae"))  # livery that was red once
BLEACHED_ORANGE = Material("bleached.orange", Color("#d6b897"))
BLEACHED_YELLOW = Material("bleached.yellow", Color("#ddd3ae"))
BLEACHED_COPPER = Material("bleached.copper", Color("#6f8a7c"))  # verdigris
BLEACHED_GLASS = Material("bleached.glass", Color("#48504f"))  # crazed and dull
PRIMER = Material("primer", Color("#a98b78"))  # where the paint flaked off
SOOT = Material("soot", Color("#4b4640"))  # blackened, further from a blast than `SCORCH`
BLEACHED = [BLEACHED_HULL, BLEACHED_PLATE, BLEACHED_PANEL, BLEACHED_PAINT, BLEACHED_ORANGE, BLEACHED_YELLOW, BLEACHED_COPPER, BLEACHED_GLASS, PRIMER, SOOT]

# A mining rig's running lamps, lit in turn in this order; one per lamp along each row.
CHASE = [Material(f"lamp.chase.{n}", Color(f"#ffd27{n}")) for n in range(6)]
# The crystal glow in a cargo pod's or container's window, one per pod.
CARGO = [Material(f"cargo.{n}", Color(f"#66ffc{n}")) for n in range(6)]
# The torn-open roof of a transport's cargo container, one per container (numbered like
# `CARGO`), hidden until the container is shot open.
BREACH = [Material(f"breach.{n}", Color(f"#2b201{n}")) for n in range(6)]

ALL = [HULL, PLATE, PANEL, DARK, TEAL, PEACH, COPPER, HAZARD, MARK, CLAMP, ALERT, OBSIDIAN, GLASS, GLOW, LENS, NAV_RED, NAV_GREEN, SIGNAL, BEACON, HOPPER, SCORCH, FOIL, TEAM, *BLEACHED, *CHASE, *CARGO, *BREACH]
