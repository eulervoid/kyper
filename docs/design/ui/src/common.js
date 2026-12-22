// The game's icons and panels, and the sample ship and raid. Sizes are the game's logical pixels (1280x720).
const PAPER = "#eeeeee", DIM = "#8f8f80", SAGE = "#b9c8b8", TAN = "#d8c8b4", EVAC = "#ff8c26", GUARD = "#8073ff",
  SHIELD = "#73ccff", LOSS = "#de8576", COMMON = "#66ffcc", RARE = "#ffb847", EXOTIC = "#d966ff", PROBE = "#ff73bf", HULLPART = "#4db8e6", ENGINE = "#ff9940";
const A = "src/assets/";

// Line icons, redrawn from kyper_client/src/icons.rs in its 14-unit grid.
const ICONS = {
  bow: '<path d="M7 1l4 6v5H3V7zM3 7h8"/>',
  ram: '<path d="M2 4h10l-1.500 3v5h-7V7zM4 1.500h6V4M3.500 7h7"/>',
  core: '<circle cx="7" cy="7" r="5"/><circle cx="7" cy="7" r="2"/>',
  segment: '<path d="M1.500 3h5v8h-5zM7.500 3h5v8h-5zM1.500 7h11"/>',
  stern: '<path d="M2 2h10v5l-2 1v4H4V8L2 7z"/>',
  jets: '<path d="M7 1.500v11M1.500 7h11M5.500 3h3M5.500 11h3M3 5.500v3M11 5.500v3"/>',
  hull: '<path d="M7 1l4 8v3H3V9zM3 9h8"/>',
  shield: '<path d="M1.6 7.4A5.5 5.5 0 0 1 12.4 7.4M7 5v6M4 8h6"/>',
  repair: '<path d="M5 1h4v4h4v4H9v4H5V9H1V5h4z"/>',
  probe: '<circle cx="7" cy="9" r="3.6"/><path d="M7 5.4V1M2.4 6a6 6 0 0 1 2-2.8M11.6 6a6 6 0 0 0-2-2.8"/>',
  drone: '<path d="M4 3h6l3 4-3 4H4L1 7z"/><circle cx="7" cy="7" r=".9"/>',
  rocket: '<path d="M7 1l2 3v6H5V4zM5 7l-3 4h3M9 7l3 4H9M7 11.5V13"/>',
  mine: '<circle cx="7" cy="7" r="3.4"/><path d="M7 .8v2.8M7 10.4v2.8M.8 7h2.8M10.4 7h2.8M2.6 2.6l2 2M9.4 9.4l2 2M11.4 2.6l-2 2M4.6 9.4l-2 2"/>',
  flare: '<circle cx="7" cy="7" r="1"/><path d="M7 .5v4M7 9.5v4M.5 7h4M9.5 7h4M2.8 2.8l1.6 1.6M9.6 9.6l1.6 1.6M11.2 2.8L9.6 4.4M4.4 9.6l-1.6 1.6"/>',
  smoke: '<circle cx="7" cy="4.4" r="3"/><circle cx="4.2" cy="8.8" r="3"/><circle cx="9.8" cy="8.8" r="3"/>',
  decoy: '<path stroke-dasharray="1.8 1.2" d="M7 1l3.6 9-1 2.6H4.4l-1-2.6z"/><circle cx="7" cy="8" r=".8"/>',
  rig: '<path d="M7 4L2 12h10zM7 4v8M.8 12.6h12.4M5.4 1l3.4 1.2L6.4 3.6"/>',
  cannon: '<circle cx="7" cy="9" r="3.8"/><path d="M5.8 5.4V.8h2.4v4.6"/><circle cx="7" cy="9" r=".8"/>',
  charge: '<circle cx="7" cy="9" r="3.8"/><path d="M4.8 5.8V.8M9.2 5.8V.8M4.8 2.6h4.4M4.8 4.4h4.4"/><circle cx="7" cy="9" r=".8"/>',
  grenade: '<circle cx="7" cy="9" r="3.8"/><path d="M4.4 6V1.4h5.2V6M4.4 3h5.2"/><circle cx="7" cy="9" r=".8"/>',
  laser: '<circle cx="7" cy="9" r="3.8"/><path d="M6 5.4V3.8h2v1.6M7 .5v2" /><circle cx="7" cy="9" r=".8"/>',
  crystal: '<path d="M7 1l4 4-4 8-4-8zM3 5h8M7 1v12"/>',
  evac: '<path d="M7 9.5V1.5M3.6 4.8L7 1.5l3.4 3.3M2.5 12h9"/>',
  hidden: '<path d="M.8 5Q7 10.6 13.2 5M4 7.8L3.2 9.8M7 8.6v2.2M10 7.8l.8 2"/>',
  glimpsed: '<path stroke-dasharray="1.4 1" d="M.8 7Q7 1.2 13.2 7"/><path d="M.8 7Q7 12.6 13.2 7"/><circle cx="7" cy="7.2" r="1.3" fill="currentColor"/>',
  seen: '<path d="M.8 7Q7 .8 13.2 7Q7 13.2.8 7z"/><circle cx="7" cy="7" r="2.3"/><circle cx="7" cy="7" r=".7" fill="currentColor"/>',
  drill: '<path d="M1 2h12M2.5 2L4 .5M6 2L7.500.5M9.500 2L11 .5M4.500 13V9.500L6 8h2l1.500 1.500V13M7 8V2.500M4.500 10L2 7l1-3.500M9.500 10L12 7l-1-3.500"/>',
  engine: '<path d="M4 1.500h6v3H4zM4 4.500L2 10h10L10 4.500"/><path stroke-dasharray="1 1" d="M4.500 11v2.500M7 11v2.500M9.500 11v2.500"/>',
  lock: '<path d="M3 6h8v7H3zM4.800 6V4a2.200 2.200 0 0 1 4.400 0v2"/>',
};
const icon = (name, color = "currentColor", size = 14) =>
  '<svg class="icon" width="' + size + '" height="' + size + '" viewBox="0 0 14 14" fill="none" stroke="' + color + '" color="' + color + '" stroke-width="1.05">' + ICONS[name] + "</svg>";

const at = (x, y, body, style = "", cls = "") => '<div class="abs ' + cls + '" style="left:' + x + "px;top:" + y + "px;" + style + '">' + body + "</div>";
const go = (to) => ' data-go="' + to + '"';
const key = (label) => "<kbd>" + label + "</kbd>";
const dim = (text) => '<span class="dim">' + text + "</span>";
const tint = (color, text) => '<span style="color:' + color + '">' + text + "</span>";
const label = (text, right = "") => '<div class="label"><i></i><span>' + text + "</span><em>" + right + "</em></div>";
const button = (text, to, cls = "") => '<span class="button ' + cls + '"' + go(to) + ">" + text + "</span>";
const row = (columns, cellTexts, to, on) => '<div class="row ' + (on ? "on" : "") + '"' + (to ? go(to) : "") + ' style="grid-template-columns:' + columns + '">' + cellTexts.map((t) => "<span>" + t + "</span>").join("") + "</div>";

// A bar over its scale, with an optional second share drawn as the change.
const bar = (share, width, color = SAGE, next = share) => '<span class="scale" style="width:' + width + 'px"><b style="width:' + Math.min(share, next) * 100 + "%;background:" + color + '"></b>' +
  (next === share ? "" : '<b style="width:' + Math.abs(next - share) * 100 + "%;background:" + TAN + '"></b>') + "</span>";
const runs = (parts, width, height = 4) => '<span class="runs" style="width:' + width + "px;height:" + height + 'px">' + parts.map(([s, color]) => '<b style="width:' + s * 100 + "%;background:" + color + '"></b>').join("") + "</span>";
const cells = (share, count, width, color) => { let out = '<span class="cells" style="width:' + width + 'px">'; for (let i = 0; i < count; i++) out += '<i><b style="width:' + Math.max(0, Math.min(1, share * count - i)) * 100 + "%;background:" + color + '"></b></i>'; return out + "</span>"; };
const clock = (secs) => String(Math.floor(secs / 60)).padStart(2, "0") + ":" + String(secs % 60).padStart(2, "0");

// [icon, colour, name, buy price, kg, owned, taken]
const GEAR = [
  ["shield", SHIELD, "SHIELD CHARGE", 50, .128, 3, 2], ["repair", ENGINE, "REPAIR KIT", 75, .128, 1, 1], ["probe", PROBE, "PROBE", 25, .064, 4, 2], ["drone", PROBE, "DRONE PROBE", 110, .16, 0, 0],
  ["rocket", "#ff8040", "ROCKET", 75, .256, 2, 1], ["mine", "#ff384d", "MINE", 60, .192, 0, 0], ["flare", "#fff2b3", "FLARE", 35, .064, 2, 0], ["smoke", "#bfc7d1", "SMOKE", 50, .128, 0, 0],
  ["decoy", "#ffcc33", "DECOY", 60, .16, 0, 0], ["rig", COMMON, "MINING RIG", 300, .64, 1, 1],
  ["laser", "#ff4d38", "MINING LASER", 150, .32, 1, 0], ["cannon", "#ffcc33", "CANNON", 0, .32, 0, 0], ["charge", "#cc8cff", "CHARGE CANNON", 300, .32, 0, 0], ["grenade", "#ccff4d", "GRENADE LAUNCHER", 225, .32, 0, 0],
];
// [slot, icon, colour, fitted]
const SLOTS = [["WEAPON", "charge", "#cc8cff", "CHARGE CANNON"], ["BOW", "ram", HULLPART, "RAM BOW"], ["BOW JETS", "jets", ENGINE, "STRONG JETS"], ["CORE", "core", COMMON, "LARGE CORE"], ["SEGMENT 1", "segment", HULLPART, "CARGO POD"], ["SEGMENT 2", "segment", HULLPART, "FRAME"], ["SIDE ENGINES", "engine", ENGINE, "2 SMALL ENGINES"], ["STERN", "stern", HULLPART, "STERN"], ["STERN ENGINE", "engine", ENGINE, "LARGE ENGINE"], ["STERN JETS", "jets", ENGINE, "STRONG JETS"]];
// [name, value, share, value with the vectored engine, share with it]
const STATS = [["MASS", "4.7 KG", .47, "4.8 KG", .48], ["ACCELERATION", "21 M/S²", .42], ["TURN RATE", "190 °/S", .4, "260 °/S", .55], ["FORWARD THRUST", "100 N", .5], ["HOLD", "4.80 KG", .3], ["CANISTERS", "2", .25], ["POWER", "10 / 16", .625, "12 / 16", .75]];

// The Guards' stages as shares of a 5:00 match (PLAN 9.4).
const STAGES = [["UNAWARE", 0], ["PATROL", .25], ["SEARCH", .55], ["LOCKDOWN", .85]];
// hold: runs of the hold's capacity by weight; crystals: aboard / what fits beside the gear.
const RAID = {
  cruise: { bg: "bg_cruise", left: 252, cell: "B7", signal: ["hidden", .85, null], shield: 1, hull: 1, heat: 0, item: ["probe", PROBE, 2], hold: [[.29, DIM], [.16, RARE]], crystals: "24/106", worth: 96, evac: ["A6", 118, 205] },
  drill: { bg: "bg_drill", left: 185, cell: "C7", signal: ["glimpsed", .5, .55], shield: .7, hull: 1, heat: 0, item: ["probe", PROBE, 1], hold: [[.28, DIM], [.2, RARE], [.267, COMMON]], crystals: "70/108", worth: 160, evac: ["B8", 74, 232],
    notices: [tint(GUARD, "GUARD PROBE FOUND YOU")], prompt: tint(RARE, "DRILLING RARE, 21 LEFT") + key("F") + "STOP" },
  fight: { bg: "bg_fight", left: 100, cell: "B7", signal: ["seen", .3, .75], shield: 0, hull: .67, heat: .65, item: ["repair", ENGINE, 1], hold: [[.027, DIM], [.06, EXOTIC], [.313, RARE], [.56, COMMON]], crystals: "140/146", worth: 380, evac: ["A6", 112, 205],
    notices: [tint(LOSS, "SHIELD BROKEN"), tint(GUARD, "3 GUARDS WARPED IN / N 80 M")] },
  evac: { bg: "bg_evac", left: 52, cell: "B8", signal: ["seen", .2, .7], shield: .4, hull: .67, heat: 0, item: ["repair", ENGINE, 1], hold: [[.107, DIM], [.06, EXOTIC], [.313, RARE], [.493, COMMON]], crystals: "130/134", worth: 370, called: 3,
    prompt: tint(EVAC, "TRANSPORT IN 3 S, CLEAR THE LANE") },
};
