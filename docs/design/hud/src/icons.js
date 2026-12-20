// The HUD's icons and small diagrams, shared by every variant: each returns an SVG (or
// HTML) string. Strokes are 1 px on the pixel grid, like the HUD's hairlines.

const COLOR = {
  paper: "#eeeeee",
  quiet: "rgba(238,238,238,0.5)",
  line: "rgba(143,143,128,0.6)",
  dim: "#8f8f80",
  track: "rgba(143,143,128,0.22)",
  panel: "rgba(5,5,5,0.55)",
  ink: "#1a1a1a",
  shield: "#73ccff", // SHIELD_COLOR
  // Crystal kinds: placeholders until the mining redesign lands its kinds and colours.
  common: "#66ffcc", // CRYSTAL_COLOR
  rare: "#9b85ff",
  cargo: "rgba(238,238,238,0.35)", // items and modules in the hold
  probe: "#ff73bf", // PROBE_COLOR
  rocket: "#ff8040", // ROCKET_COLOR
  cannon: "#ffcc66", // CANNON_COLOR
  laser: "#ff4d38", // MINING_LASER_COLOR
  evac: "#ff8c26", // EVAC_OWN
  enemy: "#ff4040", // EVAC_ENEMY
};

const svg = (w, h, body, extra = "") =>
  `<svg width="${w}" height="${h}" viewBox="0 0 ${w} ${h}" shape-rendering="crispEdges" ${extra}>${body}</svg>`;

// A keycap: keyboard keys and gamepad buttons in the same box. PlayStation face buttons
// are drawn as their shapes instead of the long names (SQUARE, CROSS).
function key(label, hot = false) {
  const shapes = {
    SQUARE: `<rect x="2.5" y="2.5" width="6" height="6" fill="none" stroke="currentColor"/>`,
    CROSS: `<path d="M2.5 2.5 L8.5 8.5 M8.5 2.5 L2.5 8.5" stroke="currentColor" shape-rendering="auto"/>`,
    CIRCLE: `<circle cx="5.5" cy="5.5" r="3.5" fill="none" stroke="currentColor" shape-rendering="auto"/>`,
    TRIANGLE: `<path d="M5.5 2 L9 8.5 L2 8.5 Z" fill="none" stroke="currentColor" shape-rendering="auto"/>`,
  };
  const inner = shapes[label] ? svg(11, 11, shapes[label], 'style="display:inline-block;vertical-align:-1px;margin-top:-1px"') : label;
  return `<span class="key${hot ? " hot" : ""}">${inner}</span>`;
}

// A bar of `count` segments, `fraction` of it lit; the last lit segment may be partly lit.
function segmentBar(fraction, count, color, width, height, gap = 2, dimColor = COLOR.track) {
  const segment = (width - gap * (count - 1)) / count;
  let body = "";
  for (let index = 0; index < count; index++) {
    const x = Math.round(index * (segment + gap));
    const w = Math.round((index + 1) * (segment + gap) - gap) - x;
    body += `<rect x="${x}" y="0" width="${w}" height="${height}" fill="${dimColor}"/>`;
    const lit = Math.max(0, Math.min(1, fraction * count - index));
    if (lit > 0) body += `<rect x="${x}" y="0" width="${Math.max(1, Math.round(w * lit))}" height="${height}" fill="${color}"/>`;
  }
  return svg(width, height, body);
}

// The hold as a fill gauge: one run per crystal kind (and the rest of the cargo), in
// their colours, over a track with a tick every `tickEvery` units.
function holdGauge(parts, capacity, width, height, { vertical = false, tickEvery = 8 } = {}) {
  const long = vertical ? height : width;
  const short = vertical ? width : height;
  let body = vertical
    ? `<rect x="0" y="0" width="${short}" height="${long}" fill="${COLOR.track}"/>`
    : `<rect x="0" y="0" width="${long}" height="${short}" fill="${COLOR.track}"/>`;
  let at = 0;
  for (const part of parts) {
    const size = Math.round((part.units / capacity) * long);
    body += vertical
      ? `<rect x="0" y="${long - at - size}" width="${short}" height="${size}" fill="${part.color}"/>`
      : `<rect x="${at}" y="0" width="${size}" height="${short}" fill="${part.color}"/>`;
    at += size;
  }
  for (let units = tickEvery; units < capacity; units += tickEvery) {
    const p = Math.round((units / capacity) * long);
    body += vertical
      ? `<rect x="0" y="${long - p}" width="${short}" height="1" fill="rgba(0,0,0,0.6)"/>`
      : `<rect x="${p}" y="0" width="1" height="${short}" fill="rgba(0,0,0,0.6)"/>`;
  }
  return svg(width, height, body);
}

// A progress ring around `inner` (an SVG fragment centred on 0,0).
function ring(fraction, radius, color, inner = "", { track = COLOR.track, stroke = 2 } = {}) {
  const size = radius * 2 + stroke + 2;
  const c = size / 2;
  const circumference = 2 * Math.PI * radius;
  const body =
    `<circle cx="${c}" cy="${c}" r="${radius}" fill="none" stroke="${track}" stroke-width="${stroke}"/>` +
    (fraction > 0
      ? `<circle cx="${c}" cy="${c}" r="${radius}" fill="none" stroke="${color}" stroke-width="${stroke}"
          stroke-dasharray="${circumference * fraction} ${circumference}" transform="rotate(-90 ${c} ${c})"/>`
      : "") +
    `<g transform="translate(${c} ${c})">${inner}</g>`;
  return svg(size, size, body, 'shape-rendering="auto"');
}

// ---- Pictograms, 16 x 16 unless noted ----

const icon = {
  shield: (color = COLOR.shield) =>
    svg(12, 14, `<path d="M6 0.5 L11.5 2.5 L11.5 7 Q11.5 11 6 13.5 Q0.5 11 0.5 7 L0.5 2.5 Z" fill="none" stroke="${color}"/>`, 'shape-rendering="auto"'),
  hull: (color = COLOR.quiet) =>
    svg(12, 14, `<rect x="0.5" y="2.5" width="11" height="9" fill="none" stroke="${color}"/><path d="M0.5 7 H11.5 M4 2.5 V7 M8 7 V11.5" stroke="${color}"/>`),
  cannon: (color = COLOR.quiet) =>
    svg(16, 12, `<rect x="0.5" y="3.5" width="7" height="5" fill="none" stroke="${color}"/><rect x="7.5" y="5.5" width="8" height="1" fill="${color}"/><rect x="2" y="8" width="2" height="3" fill="${color}"/>`),
  laser: (color = COLOR.laser) =>
    svg(16, 12, `<rect x="0.5" y="3.5" width="5" height="5" fill="none" stroke="${color}"/><path d="M6 6 H16" stroke="${color}" stroke-dasharray="2 1"/>`),
  probe: (color = COLOR.probe) =>
    svg(14, 14, `<circle cx="7" cy="7" r="3" fill="${color}"/><circle cx="7" cy="7" r="6" fill="none" stroke="${color}" stroke-dasharray="2 2"/>`, 'shape-rendering="auto"'),
  rocket: (color = COLOR.rocket) =>
    svg(14, 14, `<path d="M7 0.5 L10 4 L10 10 L4 10 L4 4 Z" fill="${color}"/><path d="M4 10 L2 13 M10 10 L12 13 M7 10 V13" stroke="${color}"/>`, 'shape-rendering="auto"'),
  canister: (color = COLOR.quiet, filled = true) =>
    svg(8, 12, `<rect x="0.5" y="1.5" width="7" height="10" fill="${filled ? color : "none"}" stroke="${color}"/><rect x="2" y="0" width="4" height="1" fill="${color}"/>`),
  bank: (color = COLOR.quiet) =>
    svg(14, 14, `<path d="M1 5.5 L7 1 L13 5.5" fill="none" stroke="${color}" shape-rendering="auto"/><rect x="1.5" y="6.5" width="11" height="6" fill="none" stroke="${color}"/><path d="M7 3 V10 M5 8 L7 10 L9 8" fill="none" stroke="${color}" shape-rendering="auto"/>`),
  clock: (color = COLOR.quiet) =>
    svg(12, 12, `<circle cx="6" cy="6" r="5.5" fill="none" stroke="${color}"/><path d="M6 2.5 V6 H9" fill="none" stroke="${color}"/>`, 'shape-rendering="auto"'),
};

// Signal: how hidden the ship is. Hidden: a closed eye. Glimpsed (someone has the ship in
// the glimpse band, PLAN §7.3): a half-open eye. Exposed (seen): an open eye, inverted
// like the current `SEEN` block, the one thing worth shouting about.
function eye(state, size = 1) {
  const w = 20 * size, h = 14 * size;
  const s = (body) => svg(w, h, `<g transform="scale(${size})">${body}</g>`, 'shape-rendering="auto"');
  switch (state) {
    case "hidden":
      return s(`<path d="M2 6 Q10 12 18 6" fill="none" stroke="${COLOR.quiet}" stroke-width="1.2"/>
        <path d="M5 8.5 L3.5 11 M10 10 V12.5 M15 8.5 L16.5 11" stroke="${COLOR.quiet}" stroke-width="1.2"/>`);
    case "glimpsed":
      return s(`<path d="M2 7 Q10 0 18 7" fill="none" stroke="${COLOR.quiet}" stroke-width="1" stroke-dasharray="1.5 1.5"/>
        <path d="M2 7 Q10 14 18 7 Z" fill="none" stroke="${COLOR.paper}" stroke-width="1.2"/>
        <path d="M7 7 A3 3 0 0 0 13 7 Z" fill="${COLOR.paper}"/>`);
    case "exposed":
      return s(`<rect x="0" y="0" width="20" height="14" fill="${COLOR.paper}"/>
        <path d="M2 7 Q10 0 18 7 Q10 14 2 7 Z" fill="none" stroke="${COLOR.ink}" stroke-width="1.4"/>
        <circle cx="10" cy="7" r="3" fill="${COLOR.ink}"/>`);
  }
}

// The concealment meter under the eye: how hidden, and the mark where the closest
// observer starts to see the ship.
function concealmentMeter(fraction, threat, width, color = COLOR.quiet) {
  return svg(width, 7,
    `<rect x="0" y="2" width="${width}" height="3" fill="${COLOR.track}"/>` +
    `<rect x="0" y="2" width="${Math.round(width * fraction)}" height="3" fill="${color}"/>` +
    (threat == null ? "" : `<rect x="${Math.round(width * threat)}" y="0" width="1" height="7" fill="${COLOR.paper}"/>`));
}

// Drill: a small side view of the ship's nose, the bit and the rock.
// idle: bit stowed, no rock. approaching: chevrons up to the rock.
// drilling: arms clamped, bit in the vein, in the vein's colour. releasing: arms open,
// chevrons back down.
function drill(state, veinColor = COLOR.rare, size = 1) {
  const W = 20, H = 18;
  const rock = (color, dashed = false) =>
    `<path d="M0 3.5 L4 1.5 L8 3 L12 1 L16 2.5 L20 1.5" fill="none" stroke="${color}" ${dashed ? 'stroke-dasharray="2 2"' : ""}/>`;
  const nose = (color) => `<path d="M6.5 17.5 L6.5 13.5 L8.5 11.5 L11.5 11.5 L13.5 13.5 L13.5 17.5" fill="none" stroke="${color}"/>`;
  let body = "";
  switch (state) {
    case "idle":
      body = nose(COLOR.quiet) + `<rect x="9.5" y="9" width="1" height="2.5" fill="${COLOR.quiet}"/>`;
      break;
    case "approaching":
      body = rock(COLOR.quiet, true) + nose(COLOR.paper) +
        `<path d="M7 9 L10 6.5 L13 9 M7 6 L10 3.5 L13 6" fill="none" stroke="${COLOR.paper}"/>`;
      break;
    case "drilling":
      body = `<rect x="0" y="0" width="20" height="4" fill="${veinColor}" opacity="0.25"/>` + rock(veinColor) + nose(COLOR.paper) +
        `<path d="M6.5 13 L3 9 L4.5 3.5 M13.5 13 L17 9 L15.5 3.5" fill="none" stroke="${COLOR.paper}"/>` +
        `<rect x="9" y="1" width="2" height="10.5" fill="${veinColor}"/>` +
        `<path d="M7 5 L5.5 4 M13 5 L14.5 4 M8 7 L6.5 7 M12 7 L13.5 7" stroke="${veinColor}"/>`;
      break;
    case "releasing":
      body = rock(COLOR.quiet) + nose(COLOR.paper) +
        `<path d="M6.5 13 L1.5 10.5 M13.5 13 L18.5 10.5" fill="none" stroke="${COLOR.quiet}"/>` +
        `<path d="M7 5 L10 7.5 L13 5 M7 8 L10 10.5 L13 8" fill="none" stroke="${COLOR.paper}"/>`;
      break;
  }
  return svg(W * size, H * size, `<g transform="scale(${size})">${body}</g>`, 'shape-rendering="auto"');
}

// Evac as a pictogram: an arrow lifting off a pad, out of the field.
const transportGlyph = (color) =>
  `<path d="M0 4 V-5 M-4 -1 L0 -5 L4 -1" fill="none" stroke="${color}" stroke-width="1.3"/><path d="M-5 5.5 H5" stroke="${color}" stroke-width="1.3"/>`;

// Evac: ready (dim, the beacon key next to it), calling (the ring fills while the beacon
// is held), incoming (the ring counts down the warp in the evac colour).
function evac(state, fraction = 0, radius = 11) {
  switch (state) {
    case "ready":
      return ring(0, radius, COLOR.quiet, transportGlyph(COLOR.quiet), { stroke: 1 });
    case "calling":
      return ring(fraction, radius, COLOR.paper, transportGlyph(COLOR.paper));
    case "incoming":
      return ring(fraction, radius, COLOR.evac, transportGlyph(COLOR.evac));
    case "blocked":
      return ring(1, radius, COLOR.enemy, transportGlyph(COLOR.enemy) + `<path d="M-8 8 L8 -8" stroke="${COLOR.enemy}" stroke-width="1.5"/>`, { stroke: 1 });
  }
}

// The two players of the mockups: the same situation in every variant.
const SITUATION = {
  // Player 1, keyboard and mouse: drilling a rare vein, shield hit, a probe ready, glimpsed.
  p1: {
    clock: "02:41",
    shield: 0.55,
    hullCells: 3,
    hullLit: 3,
    weapon: { name: "CANNON", glyph: "cannon", heat: 0.35, color: COLOR.quiet },
    item: { name: "PRB", glyph: "probe", count: 2, color: COLOR.probe, key: "R" },
    hold: [
      { kind: "COMMON", units: 9, color: COLOR.common },
      { kind: "RARE", units: 7, color: COLOR.rare },
      { kind: "CARGO", units: 3, color: COLOR.cargo },
    ],
    capacity: 32,
    canisters: 2,
    canisterKey: "F",
    banked: 12,
    drill: "drilling",
    vein: COLOR.rare,
    signal: "glimpsed",
    concealment: 0.42,
    threat: 0.58,
    evac: { state: "ready", key: "X", text: "HOLD" },
    notices: [
      { text: "RARE VEIN · 5 LEFT", color: COLOR.rare },
      { text: "PROBE LOST TRACK OF A SHIP", color: COLOR.probe },
    ],
  },
  // Player 2 in split screen, Xbox gamepad: empty-handed laser, hull hit, evac incoming.
  p2: {
    clock: "02:41",
    shield: 1.0,
    hullCells: 3,
    hullLit: 2,
    weapon: { name: "LASER", glyph: "laser", heat: 0, color: COLOR.laser },
    item: { name: "RKT", glyph: "rocket", count: 1, color: COLOR.rocket, key: "RB" },
    hold: [
      { kind: "COMMON", units: 20, color: COLOR.common },
      { kind: "CARGO", units: 2, color: COLOR.cargo },
    ],
    capacity: 32,
    canisters: 1,
    canisterKey: "A",
    banked: 4,
    drill: "idle",
    vein: COLOR.common,
    signal: "hidden",
    concealment: 0.9,
    threat: null,
    evac: { state: "incoming", fraction: 0.6, text: "T-12", key: "X" },
    notices: [{ text: "CLEAR THE LANE", color: COLOR.evac }],
  },
};

const holdUnits = (hold) => hold.filter((part) => part.kind !== "CARGO").reduce((sum, part) => sum + part.units, 0);
const params = new URLSearchParams(location.search);

// A ring of `count` arcs between `fromDeg` and `toDeg` (clockwise from 12 o'clock),
// `fraction` of them lit: the shield around a ship diagram.
function arcSegments(fraction, count, radius, color, { fromDeg = 0, toDeg = 360, gapDeg = 4, stroke = 3, dimColor = COLOR.track, centre = radius + stroke } = {}) {
  const span = (toDeg - fromDeg) / count;
  const point = (deg) => {
    const rad = ((deg - 90) * Math.PI) / 180;
    return `${(centre + radius * Math.cos(rad)).toFixed(2)} ${(centre + radius * Math.sin(rad)).toFixed(2)}`;
  };
  let body = "";
  for (let index = 0; index < count; index++) {
    const start = fromDeg + index * span + gapDeg / 2;
    const end = fromDeg + (index + 1) * span - gapDeg / 2;
    const lit = Math.max(0, Math.min(1, fraction * count - index));
    body += `<path d="M${point(start)} A${radius} ${radius} 0 0 1 ${point(end)}" fill="none" stroke="${dimColor}" stroke-width="${stroke}"/>`;
    if (lit > 0)
      body += `<path d="M${point(start)} A${radius} ${radius} 0 0 1 ${point(start + (end - start) * lit)}" fill="none" stroke="${color}" stroke-width="${stroke}"/>`;
  }
  return body;
}

// The ship from above, nose up, centred on 0,0, with its hull cells as bands across it.
function shipDiagram(hullLit, hullCells, color = COLOR.quiet) {
  let body = `<path d="M0 -12 L5 -4 L5 8 L8 12 L-8 12 L-5 8 L-5 -4 Z" fill="none" stroke="${color}"/>`;
  for (let index = 0; index < hullCells; index++) {
    const y = 8 - index * 5;
    body += `<rect x="-3" y="${y - 3}" width="6" height="3" fill="${index < hullLit ? color : COLOR.track}"/>`;
  }
  return body;
}
