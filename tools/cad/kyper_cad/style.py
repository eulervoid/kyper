"""Shared colours. Each coloured solid becomes its own glTF material, so the game (and
the preview renderer) can tell materials apart by colour.

The light colours (GLOW, LENS, NAV_RED, NAV_GREEN) and TEAM are a contract with the
client (`kyper_client/src/models.rs`): it draws the lights as lights, the nav lights
blinking, and repaints TEAM in each player's colour. Change them in both places."""

from build123d import Color

HULL = Color("#8c877e")  # warm grey ceramic
PANEL = Color("#5c5952")  # darker warm grey
DARK = Color("#202226")  # graphite: bolts, vents, mechanisms
TEAL = Color("#2f6e66")  # accent
PEACH = Color("#a35f40")  # accent
GLASS = Color("#0f1d26")  # cockpit glass and solar cells
GLOW = Color("#c8ecff")  # engine cores; emissive in the preview
LENS = Color("#fff1d0")  # headlight; emissive in the preview
NAV_RED = Color("#ff4a3d")  # navigation light, left; emissive in the preview
NAV_GREEN = Color("#4dff88")  # navigation light, right; emissive in the preview
SCORCH = Color("#1f1b19")  # burn marks on derelicts
FOIL = Color("#86692f")  # gold insulation foil on satellites
TEAM = Color("#36a6d9")  # team paint: the client repaints it in the player's colour
