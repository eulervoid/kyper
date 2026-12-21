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


HULL = Material("hull", Color("#8c877e"))  # warm grey ceramic
PANEL = Material("panel", Color("#5c5952"))  # darker warm grey
DARK = Material("dark", Color("#202226"))  # graphite: bolts, vents, mechanisms
TEAL = Material("teal", Color("#2f6e66"))  # accent
PEACH = Material("peach", Color("#a35f40"))  # accent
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

# A mining rig's running lamps, lit in turn in this order; one per lamp along each row.
CHASE = [Material(f"lamp.chase.{n}", Color(f"#ffd27{n}")) for n in range(6)]
# The crystal glow in a cargo pod's or container's window, one per pod.
CARGO = [Material(f"cargo.{n}", Color(f"#66ffc{n}")) for n in range(6)]
# The torn-open roof of a transport's cargo container, one per container (numbered like
# `CARGO`), hidden until the container is shot open.
BREACH = [Material(f"breach.{n}", Color(f"#2b201{n}")) for n in range(6)]

ALL = [HULL, PANEL, DARK, TEAL, PEACH, GLASS, GLOW, LENS, NAV_RED, NAV_GREEN, SIGNAL, BEACON, HOPPER, SCORCH, FOIL, TEAM, *CHASE, *CARGO, *BREACH]
