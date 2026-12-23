# UI redesign: structure and overview

**Built** (2026-12-22): the base station, the in-match menu and the match report. The HUD, the item menu and the inventory overlay stay as they are; their mockups here (points 5 to 7) were not taken up.

The game's look stays: the panels, hairlines, font sizes, icons, colours, the match bar and the strip. What changes is where things are and how they are grouped. Open `index.html` in a browser: click what you would click in the game, or step with the buttons or the left and right keys. "Today's screen" shows what each screen replaces. `screens/` holds each screen as a PNG, `overview.png` all of them.

## What changes

1. **The lobby goes.** The game opens on the base station, and results lead back to it.
2. **The base station is one panel that stays put,** with the tabs SHIP, HOLD, MATCH and SETTINGS. Details of what has the focus are always at the bottom left, the match, what is at stake and Launch at the bottom right.
3. **The Trader tab goes.** Stash, buy and sell are columns where you fit and pack. Taking or fitting something you don't own buys it.
4. **A slot shows all its options at once,** and the stats show old and new before you pay.
5. **The match bar draws time as a scale** with the Guards' stages on it (PLAN §9.4), and says HIDDEN, GLIMPSED or SEEN.
6. **The strip has three groups:** the ship; weapon and item; haul and way out. The drill becomes a prompt. Banked credits only show in a respawn match, where they grow during it.
7. **The item menu uses names and icons,** not codes.
8. **Pause is one page,** with the controls grouped.

## Settled while building

- Two local players at the base station aren't drawn. They take turns in the one panel, switching in the header.
- A server holds its own profile for each player (§11.8), so once joined the base station shows that server's stash.
- Pause shows a solo match. Online the match goes on and leaving loses the ship and hold, and the line under Exit says so.

## Sample data

Prices, weights, power and stage times were the game's when the screens were drawn; since then only vectored modules draw power (PLAN §11.4). The player NOVA, the raid's numbers, the sample ship's turn rate and the lengths of the stat bars are made up.

`src/common.js` holds the icons, gauges and sample data, `src/screens.js` the screens, in the game's logical pixels (1280×720). `index.html?shot#ship` shows one screen alone.
