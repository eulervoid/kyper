// Every screen of the redesign, in the game's own panels, rows and strips.
const space = '<div class="space"></div>';
const world = (bg) => '<img class="abs" style="left:0;top:0;width:1280px;height:720px" alt="" src="' + A + bg + '.webp">';
const panel = (x, y, w, h, body, cls = "") => at(x, y, '<u class="m1"></u><u class="m2"></u><u class="m3"></u><u class="m4"></u>' + body, "width:" + w + "px;height:" + h + "px", "panel " + cls);

// ---- Base station: one panel that never moves. Header, a page, the details of what has the focus, Launch.
const TABS = [["SHIP", "ship"], ["HOLD", "hold"], ["MATCH", "match"], ["SETTINGS", "settings"]];
const base = (tab, page, details, { launch = true, online = false, credits = "1240" } = {}) => space + panel(90, 80, 1100, 560,
  at(18, 14, "BASE STATION", "font-size:22px;line-height:28px") + at(210, 16, TABS.map(([name, to]) => '<span class="button tab ' + (name === tab ? "lit" : "") + '"' + go(to) + ">" + name + "</span>").join("") + dim("Q/E")) +
  at(700, 21, "P1 " + dim("KEYBOARD + MOUSE") + "&emsp;" + dim("CREDITS") + " " + credits, "width:382px;text-align:right") + at(18, 50, "", "width:1064px", "rule") +
  page + at(18, 460, "", "width:1064px", "rule") + at(18, 474, details, "width:690px") +
  at(730, 472, '<div class="pair">' + dim("MATCH") + "<span>" + (online ? "HOSTING, 2 OF 4 PLAYERS, 05:00" : "LOCAL, 4 SHIPS, 05:00") + '</span></div><div class="pair">' + dim("LOST IF YOUR SHIP IS") + "<span>2650 CR</span></div>" + '<span class="button wide ' + (launch ? "on" : "tan") + '"' + go("cruise") + ">" + (online ? "READY" : "LAUNCH") + "</span>", "width:352px"));
const about = (name, color, title, text, use, facts) => '<div class="about">' + icon(name, color, 56) + "<div><div>" + tint(TAN, title) + "</div><div>" + text + "</div>" + (use ? '<div class="dim">' + use + "</div>" : "") + '<div class="dim">' + facts + "</div></div></div>";

const shipPage = (slot, choosing) => {
  const options = slot === "WEAPON"
    ? [["cannon", "#ffcc33", "CANNON", "", "FREE"], ["charge", "#cc8cff", "CHARGE CANNON", "FITTED", 300], ["grenade", "#ccff4d", "GRENADE LAUNCHER", 0, 225], ["laser", "#ff4d38", "MINING LASER", 1, 150]]
    : [["engine", ENGINE, "NONE", "", ""], ["engine", ENGINE, "SMALL ENGINE", 0, 75], ["engine", ENGINE, "LARGE ENGINE", "FITTED", 125], ["engine", ENGINE, "VECTORED ENGINE", 0, 750]];
  return at(18, 62, label("FITTED") + SLOTS.map(([name, i, color, fitted]) => row("18px 100px 1fr 10px", [icon(i, color), dim(name), fitted, name === slot ? "&gt;" : ""], name === "WEAPON" ? "ship" : "fit", false).replace('class="row ', 'class="row ' + (name === slot ? "open " : ""))).join("") +
      '<div class="dim" style="margin-top:14px">THE FREE SHIP IS ALWAYS THERE.</div><div style="margin-top:6px">' + button("USE FREE SHIP", "ship") + "</div>", "width:300px") +
    at(340, 62, '<div class="head" style="grid-template-columns:18px 1fr 52px 46px"><span class="hatch"></span><span>' + slot + "</span><span>STASH</span><span>BUY</span></div>" +
      options.map(([i, color, name, own, price], n) => row("18px 1fr 52px 46px", [n || slot === "WEAPON" ? icon(i, color) : "", name, own === "FITTED" ? tint(SAGE, own) : own, price], choosing ? "ship" : "fit", choosing && n === 3)).join("") +
      '<div style="margin-top:14px" class="dim">' + (choosing ? key("ENTER") + "BUY AND FIT&emsp;" + key("X") + "SELL A SPARE" : key("ENTER") + "FIT, OR BUY AND FIT") + "</div>", "width:300px") +
    at(664, 62, label("SHIP", "4.90 × 1.50 M") + '<div class="plan"><img alt="" src="' + A + 'top_own.webp"></div>', "width:180px") +
    at(864, 62, label("HOW IT FLIES") + STATS.map(([name, value, share, nextValue, next]) => { const changed = choosing && nextValue; return '<div class="stat"><div class="pair">' + dim(name) + "<span>" + (changed ? dim(value + " &gt;") + " " + tint(TAN, nextValue) : value) + "</span></div>" + bar(share, 218, SAGE, changed ? next : share) + "</div>"; }).join(""), "width:218px");
};
const holdPage = () => {
  const columns = "18px 1fr 66px 48px 44px 44px 44px";
  const line = ([i, color, name, price, weight, own, take]) => row(columns, [icon(i, color), name, "&lt;&ensp;" + (take || (name === "MINE" ? 0 : dim(0))) + "&ensp;&gt;", own || dim(0), price || "FREE", price ? Math.floor(price / 2) : "", weight.toFixed(2)], "hold", name === "MINE");
  return at(18, 62, '<div class="head" style="grid-template-columns:' + columns + '"><span class="hatch"></span><span>ITEMS</span><span>TAKE</span><span>STASH</span><span>BUY</span><span>SELL</span><span>KG</span></div>' + GEAR.slice(0, 10).map(line).join("") +
      '<div class="head" style="margin-top:4px;grid-template-columns:18px 1fr"><span class="hatch"></span><span>SPARE WEAPONS</span></div>' + GEAR.slice(10).map(line).join("") + '<div class="dim" style="margin-top:6px">' + key("&gt;") + "TAKE ONE, BUYING IT IF THE STASH HAS NONE&emsp;" + key("X") + "SELL ONE</div>", "width:610px") +
    at(664, 62, label("PACKED", "1.41 / 4.80 KG") + '<div style="margin:6px 0 10px">' + runs([[.053, SHIELD], [.027, ENGINE], [.027, PROBE], [.053, "#ff8040"], [.133, COMMON]], 418, 8) + "</div>" +
      GEAR.filter((g) => g[6]).map(([i, color, name, price, weight, , take]) => row("18px 1fr 30px 80px 60px", [icon(i, color), name, take, dim(price * take + " CR"), dim((weight * take).toFixed(2))])).join("") +
      '<div class="rule" style="margin:12px 0"></div><div class="pair">' + dim("ROOM LEFT") + '<span>106 CRYSTALS</span></div><div class="pair">' + dim("CANISTERS") + '<span>2, NOT COUNTED ABOVE</span></div><div class="pair">' + dim("WORTH") + "<span>600 CR</span></div>", "width:418px");
};
const matchPage = (online) => {
  const seats = online ? [["01", "P1", "READY", SAGE], ["02", "NOVA", "FITTING THE SHIP", PAPER], ["03", "AI", "AUTOPILOT", DIM], ["04", "AI", "AUTOPILOT", DIM]] : [["01", "P1", "KEYBOARD + MOUSE", PAPER], ["02", "AI", "AUTOPILOT", DIM], ["03", "AI", "AUTOPILOT", DIM], ["04", "AI", "AUTOPILOT", DIM]];
  return at(18, 62, label("SHIPS", online ? "2 PLAYERS, 2 AI" : "1 PLAYER, 3 AI") + seats.map(([n, who, what, color]) => row("36px 90px 1fr", [dim(n), tint(color, who), tint(color, what)])).join("") +
      '<div style="margin-top:14px">' + (online ? dim("EMPTY SEATS ARE FLOWN BY THE AI.") : key("A") + dim("ON A GAMEPAD: SECOND PLAYER ON THIS SCREEN")) + "</div>", "width:500px") +
    at(18, 250, label("PLAY WITH OTHERS") + (online ? '<div class="field">7F3K9Q2M…X4TD</div><div style="margin-top:10px">' + button("COPY CODE", "online", "on") + button("STOP HOSTING", "match") + '</div><div class="dim" style="margin-top:14px">SEND THIS CODE TO YOUR FRIENDS. THE MATCH STARTS ONCE ALL ARE READY.</div>'
      : '<div>' + button("HOST", "online") + dim("&ensp;START A SERVER AND GET A CODE") + '</div><div style="margin-top:16px;display:flex;gap:10px"><div class="field dim" style="flex:1">PASTE A CODE</div>' + button("JOIN", "online") + "</div>"), "width:500px") +
    at(582, 62, label("RULES") + [["SHIPS", "4"], ["TIME", "05:00"], ["DEATH", "PERMADEATH"], ["SEED", "RANDOM"]].map(([name, value], n) => row("1fr 160px", [name, '<span class="step">&lt;<b>' + value + "</b>&gt;</span>"], "match", !online && n === 1)).join("") + '<div class="dim" style="margin-top:14px">KEPT FOR THE NEXT MATCH.</div>', "width:500px");
};
const CONTROLS = [
  ["FLY", [["THRUST / TURN", "WASD"], ["STRAFE LEFT / RIGHT", "Z / C"], ["HOLD HEADING", "SHIFT"], ["BRAKE", "SPACE"], ["LIGHTS", "L"]]],
  ["FIGHT", [["AIM", "MOUSE"], ["FIRE", "LEFT CLICK"], ["SWAP WEAPON", "TAB"], ["USE ITEM", "R"], ["ITEM MENU", "HOLD R"]]],
  ["COLLECT", [["TRACTOR BEAM", "RIGHT CLICK"], ["REEL IN / OUT", "E / Q"], ["DRILL / STOP", "F"], ["TAKE", "T"], ["INVENTORY", "I"]]],
  ["LEAVE", [["CALL EVAC", "HOLD X"], ["MENU", "ESC"]]],
];
const controls = (width) => '<div class="groups">' + CONTROLS.map(([group, rows]) => "<section>" + label(group) + rows.map(([name, input]) => '<div class="pair" style="line-height:19px"><span>' + name + "</span>" + tint(TAN, input) + "</div>").join("") + "</section>").join("") + "</div>";
const settingsPage = () => at(18, 62, label("SETTINGS") + [["STEERING", "ROTATE"], ["GRAPHICS", "FULL"]].map(([name, value], n) => row("1fr 170px", [name, '<span class="step">&lt;<b>' + value + "</b>&gt;</span>"], "settings", n === 0)).join(""), "width:330px") + at(400, 62, controls(), "width:682px");

// ---- In a raid: the match bar says how the match stands; the strip is ship, tools, haul and way out.
const hud = (r, { width = 1280, pad = false } = {}) => {
  const narrow = width < 1280, passed = 1 - r.left / 300, stage = STAGES.filter(([, share]) => share <= passed).length - 1, next = STAGES[stage + 1], until = next ? Math.round((next[1] - passed) * 300) : 0;
  const alert = stage >= 2 || until <= 10, [eye, hidden, beaten] = r.signal, seen = eye === "seen";
  const scaleWidth = narrow ? 110 : 190;
  const scale = '<span class="stages" style="width:' + scaleWidth + 'px"><b style="width:' + passed * 100 + '%"></b>' + STAGES.slice(1).map(([, share], i) => '<i style="left:' + share * 100 + "%;background:" + (i < stage ? DIM : GUARD) + '"></i>').join("") + "</span>";
  const top = '<div class="strip">' +
    '<div><span class="big">' + clock(r.left) + '</span></div><div class="stack">' + scale + "<span>" + tint(stage ? (alert ? GUARD : PAPER) : DIM, STAGES[stage][0]) + (next && !narrow ? tint(until <= 10 ? GUARD : DIM, ", " + next[0] + " IN " + clock(until)) : "") + "</span></div>" +
    '<div class="stack"><span class="meter" style="width:84px"><b style="width:' + hidden * 100 + '%"></b>' + (beaten === null ? "" : '<i style="left:' + beaten * 100 + '%"></i>') + '</span><span class="signal ' + (seen ? "seen" : "") + '" style="color:' + (eye === "hidden" ? DIM : seen ? "" : PAPER) + '">' + icon(eye, "currentColor", 12) + eye.toUpperCase() + "</span></div>" + (narrow ? "" : "<div>" + dim(r.cell) + "</div>") + "</div>";
  const broken = r.shield === 0, low = r.hull < 1;
  const ship = '<div class="strip"><div class="stack"><span class="line">' + icon("shield", broken ? LOSS : SHIELD) + cells(r.shield, 10, narrow ? 70 : 110, SHIELD) + '</span><span class="line">' + icon("hull", low ? PAPER : DIM) + cells(r.hull, 3, narrow ? 70 : 110, low ? PAPER : DIM) + "</span></div></div>";
  const tools = '<div class="strip"><div class="stack mid">' + '<span class="line">' + icon("charge", "#cc8cff") + '</span><span class="meter" style="width:40px"><b style="width:' + r.heat * 100 + '%"></b></span></div><div><span class="line">' + icon(r.item[0], r.item[1]) + r.item[2] + key(pad ? "RB" : "R") + "</span></div></div>";
  const evac = r.called ? '<div class="alarm">' + icon("evac") + "T-" + r.called + "S</div>" : '<div class="stack"><span class="line">' + icon("evac", EVAC) + r.evac[0] + '</span><span class="line">' + pointer(r.evac[2]) + r.evac[1] + " M</span></div>";
  const haul = '<div class="strip"><div class="stack">' + runs(r.hold, narrow ? 72 : 120) + "<span>" + dim(narrow ? r.crystals : r.crystals + "&ensp;") + (narrow ? "" : r.worth + " CR") + "</span></div>" + evac + "</div>";
  return at(0, 14, top + (r.notices || []).map((n) => '<div class="notice">' + n + "</div>").join(""), "width:" + width + "px", "centre") +
    at(0, 0, (r.prompt ? '<div class="prompt">' + r.prompt + "</div>" : "") + '<div class="strips">' + ship + tools + haul + "</div>", "top:auto;bottom:14px;width:" + width + "px", "centre");
};
const pointer = (degrees) => '<svg width="14" height="12" viewBox="-7 -6 14 12"><path transform="rotate(' + degrees + ')" d="M0 -5V5M-3 -2L0 -5L3 -2" fill="none" stroke="' + EVAC + '" stroke-width="1.2"/></svg>';

const itemMenu = () => GEAR.slice(0, 10).map(([i, color, name, , , , take], n) => {
  const angle = n * 36 * Math.PI / 180, x = 638 + 215 * Math.sin(angle), y = 360 - 158 * Math.cos(angle), chosen = n === 0;
  return at(x - 74, y - 13, icon(i, chosen ? "#2a2a2a" : take ? color : DIM) + "<span>" + name + "</span><em>" + (take || "") + "</em>", take ? "border-color:" + color + (chosen ? ";background:" + color + ";color:#2a2a2a" : "") : "opacity:.45;border-color:transparent", "pick");
}).join("") + at(0, 556, key("CLICK") + "USE NOW&emsp;" + key("RELEASE R") + "MAKE IT THE READY ITEM", "width:1276px;text-align:center");

const inventory = () => {
  const columns = "18px 1fr 34px 62px 40px", head = (name) => '<div class="head" style="grid-template-columns:' + columns + '"><span class="hatch"></span><span>' + name + "</span><span></span><span>CR</span><span>KG</span></div>";
  return panel(770, 210, 480, 300, at(14, 12, "HOLD") + at(14, 12, "4.61 / 4.80 KG", "width:452px;text-align:right") + at(14, 32, runs(RAID.fight.hold, 452, 5)) +
    at(14, 46, head("ABOARD") + [["crystal", EXOTIC, "EXOTIC", 9, 108, "0.29"], ["crystal", RARE, "RARE", 47, 188, "1.50"], ["crystal", COMMON, "COMMON", 84, 84, "2.69"], ["repair", ENGINE, "REPAIR KIT", 1, 75, "0.13"]].map(([i, color, ...cellTexts]) => row(columns, [icon(i, color), ...cellTexts])).join(""), "width:452px") +
    at(14, 158, head("NEARBY: WRECK") + row(columns, [icon("engine", ENGINE), "LARGE ENGINE", 1, 125, "0.32"], "evac", true) + row(columns, [icon("shield", SHIELD), "SHIELD CHARGE", 1, 50, "0.13"]), "width:452px") +
    at(14, 230, tint(TAN, "0.13 KG TOO HEAVY: LEAVES 5 COMMON BEHIND (5 CR)")) + at(14, 254, "", "width:452px", "rule") + at(14, 266, key("CLICK") + "TAKE&emsp;" + key("RIGHT CLICK") + "THROW OUT&emsp;" + key("I") + "CLOSE", "", "dim"), "overlay");
};

const report = (r) => space + panel(240, 120, 800, 480, at(18, 14, r.title, "font-size:33px;line-height:40px;color:" + r.color) + at(18, 58, r.how, "", "dim") + at(500, 14, dim("CREDITS") + "<br>" + r.credits, "width:282px;text-align:right;font-size:11px") + at(18, 86, "", "width:764px", "rule") +
  at(18, 98, label(r.leftTitle) + r.left.map(([i, color, name, count, worth]) => row("18px 1fr 40px 80px", [icon(i, color), name, count, worth])).join("") + '<div class="rule" style="margin:8px 0"></div><div class="pair" style="font-size:22px;line-height:28px"><span>' + r.sum[0] + "</span><span>" + r.sum[1] + "</span></div>", "width:364px") +
  at(418, 98, label(r.rightTitle) + r.right.map(([i, color, name, note]) => row("18px 1fr 110px", [icon(i, color), name, note])).join(""), "width:364px") + at(18, 262, "", "width:764px", "rule") +
  at(18, 276, label("ALL SHIPS") + r.ships.map(([place, who, fate, share, worth], n) => row("36px 120px 1fr 200px 80px", [dim(place), who, fate, bar(share, 180, who === "P1" ? SAGE : DIM), worth]).replace('class="row ', 'class="row ' + (who === "P1" ? "open " : ""))).join(""), "width:764px") +
  at(18, 420, "", "width:764px", "rule") + at(18, 440, r.note, "", "dim") + at(482, 436, button("BASE STATION", "ship", "on last"), "width:300px;text-align:right"));

const SCREENS = {
  ship: () => base("SHIP", shipPage("WEAPON", false), about("charge", "#cc8cff", "CHARGE CANNON", "HOLD THE TRIGGER TO CHARGE, LET GO TO FIRE ONE HEAVY BOLT.", "LEFT CLICK FIRES THE FITTED WEAPON, TAB SWAPS IN THE NEXT SPARE.", "BUYS FOR 300, SELLS FOR 150&emsp;WEIGHS 0.32 KG")),
  fit: () => base("SHIP", shipPage("STERN ENGINE", true), about("engine", ENGINE, "VECTORED ENGINE", "A LARGE ENGINE WHOSE NOZZLE SWIVELS: IT ALSO TURNS AND STRAFES THE SHIP.", "", "BUYS FOR 750, SELLS FOR 375&emsp;NEEDS 6 POWER, 2 MORE THAN THE LARGE ENGINE"), { launch: false }),
  hold: () => base("HOLD", holdPage(), about("mine", "#ff384d", "MINE", "BLOWS UP ON ANY SHIP THAT COMES CLOSE, YOURS TOO.", "DROPPED BEHIND THE SHIP, HARMLESS FOR 2 S.", "BUYS FOR 60, SELLS FOR 30&emsp;WEIGHS 0.19 KG"), { launch: false }),
  match: () => base("MATCH", matchPage(false), '<div class="dim">HOW LONG THE MATCH LASTS. THE GUARDS PATROL AFTER A QUARTER OF IT,<br>SEARCH AFTER 55 % AND LOCK THE ARENA DOWN FOR THE LAST 15 %.</div>', { launch: false }),
  online: () => base("MATCH", matchPage(true), '<div class="dim">YOU CAN KEEP CHANGING YOUR SHIP AND HOLD UNTIL YOU ARE READY.</div>', { launch: false, online: true }),
  settings: () => base("SETTINGS", settingsPage(), '<div class="dim">ROTATE: A AND D TURN THE SHIP, W THRUSTS THE WAY IT POINTS.</div>', { launch: false }),
  cruise: () => world("bg_cruise") + hud(RAID.cruise), drill: () => world("bg_drill") + hud(RAID.drill), fight: () => world("bg_fight") + hud(RAID.fight),
  items: () => world("bg_cruise") + '<div class="abs shade"></div>' + itemMenu() + hud(RAID.cruise),
  inventory: () => world("bg_wreck") + hud({ ...RAID.fight, left: 141, cell: "C5", signal: ["hidden", .8, .4], shield: .4, heat: 0, notices: [], evac: ["A6", 132, 280] }) + inventory(),
  evac: () => world("bg_evac") + hud(RAID.evac),
  pause: () => world("bg_drill") + '<div class="abs shade"></div>' + hud({ ...RAID.drill, notices: [], prompt: "" }) + panel(190, 160, 900, 370, at(18, 14, "PAUSED", "font-size:22px;line-height:28px") + at(500, 21, "P1 " + dim("KEYBOARD + MOUSE"), "width:382px;text-align:right") + at(18, 50, "", "width:864px", "rule") +
    at(18, 66, '<span class="button wide on"' + go("drill") + '>CONTINUE</span><span class="button wide"' + go("ship") + '>EXIT TO BASE STATION</span><div class="dim" style="margin:10px 0 26px">GIVES YOUR SHIP AND HOLD BACK,<br>BUT NOT WHAT YOU FOUND.</div>' + label("SETTINGS") + [["STEERING", "ROTATE"], ["GRAPHICS", "FULL"]].map(([name, value]) => row("1fr 130px", [name, '<span class="step">&lt;<b>' + value + "</b>&gt;</span>"])).join(""), "width:250px") + at(310, 66, controls(), "width:572px") + at(18, 330, "", "width:864px", "rule") + at(18, 342, key("ESC") + "CONTINUE", "", "dim")),
  split: () => world("bg_split") + '<div class="abs half">' + hud({ ...RAID.cruise, evac: ["A4", 96, 262] }, { width: 639 }) + '</div><div class="abs half" style="left:641px">' + hud({ ...RAID.fight, left: 252, evac: ["A4", 128, 262], notices: [tint(LOSS, "SHIELD BROKEN")] }, { width: 639, pad: true }) + '</div><div class="abs" style="left:639px;top:0;width:2px;height:720px;background:#111"></div>',
  extracted: () => report({ title: "EXTRACTED", color: SAGE, how: "OUT WITH 00:41 LEFT", credits: "1240 + 370 = 1610", leftTitle: "CRYSTALS SOLD", left: [["crystal", EXOTIC, "EXOTIC", 9, "108 CR"], ["crystal", RARE, "RARE", 47, "188 CR"], ["crystal", COMMON, "COMMON", 74, "74 CR"]], sum: ["EARNED", "370 CR"],
    rightTitle: "BACK IN YOUR STASH", right: [["engine", ENGINE, "LARGE ENGINE", tint(TAN, "FOUND")], ["repair", ENGINE, "REPAIR KIT", ""], ["charge", "#cc8cff", "CHARGE CANNON", ""], ["hull", HULLPART, "SHIP", "ALL MODULES"]], ships: [["01", "AI 2", "EXTRACTED", 1, "412 CR"], ["02", "P1", "EXTRACTED", .9, "370 CR"], ["03", "AI 1", "STRANDED", 0, "0 CR"], ["04", "AI 3", "DESTROYED", 0, "0 CR"]], note: "1 KILL&emsp;SEED 6" }),
  destroyed: () => report({ title: "DESTROYED", color: LOSS, how: "SHOT DOWN BY THE GUARDS WITH 01:08 LEFT", credits: "1240", leftTitle: "LOST", left: [["hull", HULLPART, "SHIP MODULES", "", "1750 CR"], ["charge", "#cc8cff", "CHARGE CANNON", 1, "300 CR"], ["rig", COMMON, "ITEMS", 7, "600 CR"]], sum: ["LOST", tint(LOSS, "2650 CR")],
    rightTitle: "STILL YOURS", right: [["crystal", DIM, "CREDITS", "1240 CR"], ["hull", HULLPART, "FREE SHIP", "ALWAYS"], ["cannon", "#ffcc33", "CANNON", "ALWAYS"]], ships: [["01", "AI 2", "EXTRACTED", 1, "412 CR"], ["02", "AI 1", "STRANDED", 0, "0 CR"], ["03", "AI 3", "STRANDED", 0, "0 CR"], ["04", "P1", "DESTROYED", 0, "0 CR"]], note: "1 KILL&emsp;SEED 6" }),
};
