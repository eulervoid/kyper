// Steps through the screens: click what you would click in the game, or use the step buttons and the left/right keys.
// #ship opens a screen, ?shot renders it alone at 1920x1080.
const STEPS = [
  ["Base station", "ship", "Ship", "base", "Lobby first, then the base station. Its panel changes size and place with each tab, and modules are stepped through one at a time.", "The game opens here. The panel never moves: tabs on top, details and Launch at the bottom. Slots on the left, every option for one slot beside them."],
  ["", "fit", "Change a part", "trader", "Pick the module in one tab, buy it in another or with Buy missing modules.", "Options show stash and price, so one press buys and fits. Stats show old and new before you pay."],
  ["", "hold", "Hold", "trader", "The same 14 rows under Loadout and under Trader.", "One table with take, stash, buy, sell and weight. What is packed, and the room left, stand beside it."],
  ["", "match", "Match", "lobby", "Mixed with steering, graphics and the network row.", "Who flies, how to play with others, and the rules. The summary by Launch repeats the result, so you rarely come here."],
  ["", "online", "Hosting", "lobby", "Host in the lobby, then get ready in the base station.", "The same tab: the code to send, who is ready. Launch turns into Ready."],
  ["", "settings", "Settings", "controls", "Steering and graphics in the lobby; controls only during a match, in a scrolling list.", "One tab, with the controls grouped and visible at once."],
  ["Raid", "cruise", "Fly", "match", "Seven equal cells in the strip. Time and Guards are two countdowns.", "The same strip in three groups: ship, tools, haul and way out. The match bar draws time and the Guards' stages on one scale."],
  ["", "drill", "Mine", "drill9", "The drill has a cell of its own, even far from any rock.", "The drill shows as a prompt, only when there is something to drill."],
  ["", "fight", "Fight", "fight", "A broken shield is an empty gauge.", "Broken shield, lost hull and being seen light up and are spelled out."],
  ["", "items", "Item menu", "itemmenu", "Codes such as CHG and KIT; boxes overlap.", "The same ring of boxes with icons and full names, spaced so none overlap."],
  ["", "inventory", "Inventory", "wreck", "Hold and nearby side by side, without values.", "One above the other in the same columns, with worth and weight, and what a swap costs you."],
  ["", "evac", "Evac", "evac8", "The countdown is the last cell of the strip.", "The cell lights up, and the prompt over the strip says what to do."],
  ["", "pause", "Pause", "pause", "Three buttons in an empty panel; controls a page further.", "Everything on one page: continue, exit and what it costs, settings, controls."],
  ["", "split", "Split screen", "split", "Two full HUDs, squeezed.", "The same groups, narrower: the longer texts go first, the gauges stay."],
  ["Report", "extracted", "Extracted", "results", "One long column, then back to the lobby.", "What you earned, what you got back, how the others did. Leads to the base station."],
  ["", "destroyed", "Destroyed", "drill2", "Shows 0 CR and Nothing banked.", "What it cost, and what you still have."],
];
const $ = (id) => document.getElementById(id);
let screen = "ship", today = false;

function draw() {
  const step = STEPS.find((s) => s[1] === screen), frame = $("frame");
  frame.innerHTML = '<div class="stage" id="stage">' + (today ? '<img class="abs" style="left:0;top:0;width:1280px;height:720px" alt="" src="' + A + "today/" + step[3] + '.webp">' : SCREENS[screen]()) + "</div>";
  $("today").className = today ? "on" : "";
  $("flow").innerHTML = STEPS.map(([group, id, name]) => (group ? "<span>" + group + "</span>" : "") + '<button data-go="' + id + '" class="' + (id === screen ? "on" : "") + '">' + name + "</button>").join("");
  $("note").innerHTML = "<div><h2>Today</h2><p></p></div><div><h2>Redesign</h2><p></p></div>";
  const text = $("note").querySelectorAll("p"); text[0].textContent = step[4]; text[1].textContent = step[5];
  fit();
}
function fit() {
  const frame = $("frame"), scale = Math.min(frame.clientWidth / 1280, (frame.clientHeight || 720) / 720), stage = $("stage");
  stage.style.transform = "translate(" + (frame.clientWidth - 1280 * scale) / 2 + "px," + ((frame.clientHeight || 720 * scale) - 720 * scale) / 2 + "px) scale(" + scale + ")";
}
function show(next) { screen = next; today = false; history.replaceState(null, "", location.search + "#" + screen); draw(); }
function route() { const wanted = location.hash.slice(1); if (SCREENS[wanted]) screen = wanted; draw(); }

document.addEventListener("click", (e) => { const hit = e.target.closest("[data-go]"); if (hit) show(hit.dataset.go); });
$("today").onclick = () => { today = !today; draw(); };
$("full").onclick = () => $("frame").requestFullscreen();
document.addEventListener("keydown", (e) => {
  const by = { ArrowRight: 1, ArrowLeft: -1 }[e.key]; if (!by) return;
  const at = STEPS.findIndex((s) => s[1] === screen); show(STEPS[(at + by + STEPS.length) % STEPS.length][1]);
});
addEventListener("resize", fit); addEventListener("fullscreenchange", fit); addEventListener("hashchange", route);
if (new URLSearchParams(location.search).has("shot")) document.body.classList.add("shot");
route();
