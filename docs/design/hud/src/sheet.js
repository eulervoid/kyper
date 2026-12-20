// The detail sheet every variant shares: the states of the drill, signal and evac
// icons, the prompts for keyboard and gamepads, and where the variant puts things
// (`layoutDiagram`, drawn by the variant).

function stateCell(graphic, name, note = "") {
  return `<div class="cell" style="width:128px">
    <div style="height:30px;display:flex;align-items:center;zoom:2">${graphic}</div>
    <div class="paper">${name}</div>
    <div class="caption" style="text-align:center;line-height:13px">${note}</div>
  </div>`;
}

function sheetRow(title, cells) {
  return `<div class="row" style="align-items:flex-start;gap:8px">
    <div class="caption" style="width:70px;padding-top:12px">${title}</div>
    ${cells.join("")}
  </div>`;
}

function renderSheet({ letter, name, idea, extraRows = [], layoutDiagram }) {
  const rows = [
    sheetRow("DRILL", [
      stateCell(drill("idle", COLOR.rare), "IDLE", "BIT STOWED"),
      stateCell(drill("approaching", COLOR.rare), "APPROACHING", "FLYING TO<br>THE BEAM SPOT"),
      stateCell(drill("drilling", COLOR.rare), "DRILLING", "ARMS CLAMPED,<br>VEIN COLOUR"),
      stateCell(drill("releasing", COLOR.rare), "RELEASING", "ARMS OPEN,<br>BACKING OFF"),
    ]),
    sheetRow("SIGNAL", [
      stateCell(`<div class="col" style="gap:3px;align-items:center">${eye("hidden")}${concealmentMeter(0.9, null, 30)}</div>`, "HIDDEN", "NOBODY SEES<br>OR GLIMPSES"),
      stateCell(`<div class="col" style="gap:3px;align-items:center">${eye("glimpsed")}${concealmentMeter(0.42, 0.58, 30)}</div>`, "GLIMPSED", "IN SOMEONE'S<br>GLIMPSE BAND"),
      stateCell(`<div class="col" style="gap:3px;align-items:center">${eye("exposed")}${concealmentMeter(0.2, 0.58, 30, COLOR.paper)}</div>`, "EXPOSED", "SEEN: INVERTED,<br>THE ONE SHOUT"),
    ]),
    sheetRow("EVAC", [
      stateCell(`<div class="row" style="gap:4px">${evac("ready")}${key("X")}</div>`, "READY", "HOLD THE<br>BEACON KEY"),
      stateCell(`<div class="row" style="gap:4px">${evac("calling", 0.4)}<span class="paper">40%</span></div>`, "CALLING", "RING FILLS<br>WHILE HELD"),
      stateCell(`<div class="row" style="gap:4px">${evac("incoming", 0.6)}<span style="color:${COLOR.evac}">T-12</span></div>`, "INCOMING", "COUNTS DOWN<br>THE WARP"),
      stateCell(`<div class="row" style="gap:4px">${evac("blocked")}<span style="color:${COLOR.enemy}">T-20</span></div>`, "LANE BLOCKED", "THEN THE<br>COOLDOWN"),
    ]),
    sheetRow("SHIP", [
      stateCell(`<div class="col" style="gap:3px">${segmentBar(0.55, 10, COLOR.shield, 60, 5)}${segmentBar(1, 3, COLOR.quiet, 60, 5, 3)}</div>`, "HIT", "SHIELD 10THS,<br>HULL = HITS LEFT"),
      stateCell(`<div class="col" style="gap:3px">${segmentBar(0, 10, COLOR.shield, 60, 5, 2, "rgba(238,238,238,0.55)")}${segmentBar(1 / 3, 3, COLOR.paper, 60, 5, 3)}</div>`, "BROKEN, LOW", "TRACK FLASHES;<br>LAST CELL LIGHTS"),
      stateCell(`<div class="col" style="gap:3px;align-items:center">${holdGauge(SITUATION.p1.hold, 32, 60, 6)}<span>16/32</span></div>`, "HOLD", "RUNS BY KIND,<br>GREY = CARGO"),
      stateCell(`<div class="col" style="gap:3px;align-items:center">${holdGauge([{ units: 24, color: COLOR.common }, { units: 8, color: COLOR.rare }], 32, 60, 6)}<span class="paper">FULL</span></div>`, "HOLD FULL", "LIGHTS UP"),
    ]),
    sheetRow("PROMPTS", [
      stateCell(`<div class="row" style="gap:3px">${key("R")}${key("F")}${key("X")}</div>`, "KEYBOARD", "ITEM, DRILL/<br>CANISTER, EVAC"),
      stateCell(`<div class="row" style="gap:3px">${key("RB")}${key("A")}${key("X")}</div>`, "XBOX", "SAME ORDER"),
      stateCell(`<div class="row" style="gap:3px">${key("R1")}${key("CROSS")}${key("SQUARE")}</div>`, "PLAYSTATION", "FACE BUTTONS<br>AS SHAPES"),
      stateCell(`<div class="row" style="gap:3px">${key("R")}${key("B")}${key("Y")}</div>`, "NINTENDO", "SAME ORDER"),
    ]),
    ...extraRows,
  ];
  document.body.innerHTML = `
    <div class="stage" style="background-image:url(bg-single.png);filter:brightness(0.35) blur(2px)"></div>
    <div class="abs" style="left:40px;top:34px;right:40px">
      <div class="row" style="gap:14px;align-items:baseline">
        <span class="sheet-title">${letter} · ${name}</span>
        <span class="caption">${idea}</span><span class="caption" style="margin-left:auto">ICONS AT 2×</span>
      </div>
    </div>
    <div class="abs panel marks col" style="left:40px;top:76px;width:760px;padding:14px 14px;gap:10px">
      <i class="m1"></i><i class="m2"></i>
      ${rows.join("")}
    </div>
    <div class="abs col" style="left:830px;top:76px;width:410px;gap:10px">
      ${layoutDiagram}
    </div>`;
}

// A small diagram of the screen with the variant's zones: `zones` in 1280 x 720 px.
function miniScreen(title, zones, split = false) {
  const scale = 400 / 1280;
  const boxes = zones
    .map(({ x, y, w, h, label, color = "rgba(238,238,238,0.5)", dashed = false }) =>
      `<div class="abs" style="left:${x * scale}px;top:${y * scale}px;width:${w * scale}px;height:${h * scale}px;
        border:1px ${dashed ? "dashed" : "solid"} ${color};color:${color};font-size:11px;line-height:11px;
        display:flex;align-items:center;justify-content:center;text-align:center;overflow:visible;white-space:nowrap">${label}</div>`)
    .join("");
  return `<div class="caption">${title}</div>
    <div style="position:relative;width:400px;height:225px;border:1px solid var(--line);background:rgba(0,0,0,0.5)">
      ${split ? `<div class="abs" style="left:199px;top:0;bottom:0;width:1px;background:var(--line)"></div>` : ""}
      ${boxes}
      ${(split ? [97, 297] : [197]).map((x) => `<div class="abs" style="left:${x}px;top:110px;width:6px;height:6px;background:${COLOR.shield}"></div>`).join("")}
    </div>`;
}
const NOTICE_ZONE = "rgba(255,220,120,0.9)";
