# ghast-viewer web client

The page the viewer server hands to the browser: a WebGL2 renderer of the bot's world (terrain, entities,
mobs, players with skins and armour, particles, weather, lightning, the HUD), a mesher in a Web Worker and the
replay controls. It only draws: nothing the page does reaches the bot or the Minecraft server.

The page talks to the server over one binary WebSocket. The format is in `docs/protocol.md`,
`src/shared/protocol2.ts` (revision 2, what the page asks for) and `src/shared/protocol.ts` (what both revisions
share, and revision 1 of older recordings). The world is drawn with the blocks of the session's own version: the
server builds them at run time from that version's vanilla client jar and serves them under `v2/`
(`src/shared/data.ts`), so the repository holds no game assets. Entities, items, particles, the sky, the HUD, the screens
and the texts come from there too.

## Building

The built files in `dist/` are committed: the Rust crate embeds them, so `cargo build` works without Node.
Rebuild them after changing anything in `src/` or `page.html`:

```sh
cd web
npm ci              # once: esbuild, TypeScript, vitest (node_modules is git-ignored)
npm run build       # writes dist/page.html, app.js, worker.js
npm run check       # fails when dist/ does not match the sources (CI)
npm run typecheck
npm test
```

`node build.mjs --dev` builds unminified bundles with inline source maps for debugging (do not commit them).

| File | What it is |
|---|---|
| `dist/page.html` | the page; the server fills in `%APP%` and `%WORKER%` with the served file names |
| `dist/app.js` | the page script (`src/app.ts` and everything it imports) |
| `dist/worker.js` | the world worker (`src/world/worker.ts`) |

## Camera modes

- **1st person** (`fp`): the bot's own eyes, its hand and held item, view bobbing, the crosshair.
- **3rd person** (`tp`): orbits the bot. Drag to turn, wheel or pinch to zoom, double tap to get behind it again.
- **Free** (`free`): drag to look, WASD / arrow keys to move, Space / Shift up and down (left Ctrl + left Shift: 40 instead of 12 blocks a second, while sinking);
  on a touch screen two fingers move and pinch flies forward. Tapping Free again returns to the bot's view.

The **world border** is a wall as in the game, clear when the camera is near it and gone where the view ends; blue while
it stands, red while it shrinks, green while it grows. In the 3rd person and the free camera it is seen from 512 blocks, so
that an island's border can be looked at from outside; from 40 blocks on only as a faint tint with lines at
its corners. `worldborder` in the settings switches the wall off. The map has its outline in any case, and in the 1st
person the edges of the picture get red near it (with the dark corners, `vignette`).

`i` shows frame rate, latency, bandwidth and mesher statistics; it is remembered per browser.

## Settings

The ⚙ chip or O opens the settings: a panel beside the picture (below it on a phone), so that every change is seen at
once. Esc or O closes it. The browser remembers what was chosen.

Three presets set the quality with one click, and any option can be changed after it ("Custom"):

| | Fast | Fancy | Best |
|---|---|---|---|
| for | phones, slow computers | what a computer starts with | |
| `view`, chunks (0: all that the bot has) | 6 | 0 | 0 |
| `resolution`, % | 75 | 100 | 100 |
| `antialias` (seen after the page was loaded again) | 0 | 1 | 1 |
| `leaves`, see-through | 0 | 1 | 1 |
| `blend`, soft borders between biomes, blocks to each side (−1: as the version) | 1 | −1 | 5 |
| `particles` (0 none, 1 fewer, 2 all) | 1 | 2 | 2 |
| `entities`, how far they are drawn, % of the view; `shadows` under them | 50, 0 | 100, 1 | 100, 1 |
| `fps`, frame limit (0: as the screen) | 60 | 0 | 0 |
| `clouds` (0 off, 1 fast, 2 fancy), `cloudrange`, `skyfog` | 1, 32, 0 | 2, 128, 1 | 2, 128, 1 |

Touch devices start with Fast. Not part of a preset: `smooth` (smooth light), `fog` (at the end of the view), `mipmaps`,
`weather`, and `adapt`: on a device that is too slow the page lowers the resolution by itself, then the particles, and
takes both back when there is room. The settings say so when it did, and the chip has a dot.

The other groups are light and sky, the camera (field of view, bobbing, …) and the HUD with its panels.
**Copy link** makes a link that opens the page with the same settings in any browser, **Reset** goes back to the start.

## Extras

Things the game does not have, all of them but `plans` off at first and switched on in the settings (or with `set=`, by
the names here). One that is off has no part in a frame. H or ? shows the keys that work now.

| Name | |
|---|---|
| `lens` | hold C to look closer, the wheel makes it stronger |
| `glide` | a free camera that starts, stops and turns softly; the wheel sets its speed |
| `places` | in the free camera 1 to 9 save a place the first time and go back to it later, with Shift they save again; per bot and dimension |
| `turntable` | the 3rd person goes around the bot by itself: 1 in three minutes, 2 in one, 3 in 20 seconds |
| `map` | a map in the corner, M for a large one; in dimensions with a roof the floor around the bot |
| `second` | a small second picture: the bot from behind, or its eyes when the large one is not in the 1st person; a click swaps them |
| `follow` | click a player or mob, in the picture or in the list (L hides it), to go around it or, in the 1st person, look through its eyes; B goes back to the bot |
| `blockinfo` | name, state, light and biome of the block the bot looks at (in the free camera: in the middle of the picture), or of one that is clicked |
| `itemlog` | what the bot gains and loses, with the container it went to or came from, and the totals with the rate per hour since it was switched on or started again. It counts the whole inventory, so moving a stack is nothing, and goes on in a hidden tab. Not in recordings of wire revision 1 |
| `capture` | F2 saves a picture, R starts and ends a film (at most five minutes): 1 with the HUD, 2 without; Shift F2 the other way |
| `marks` | in recordings, deaths, hits, joins and dimension changes on the time bar; N and Shift N go to the next and the last one, `.` and `,` go tick by tick, K plays and pauses |
| `trail` | the way of the bot in the last 1, 5 or 20 minutes, from the moment it is switched on: blue is long ago, yellow is now |
| `plans` | lines, boxes and marks that the bot's program shows with `Viewer::draw`: at most 32 layers, 65,536 lines and the 40 nearest labels. On at first, and nothing of it is on the page before the program draws |
| `spawnlight` | the block light on the ground around: 1 where monsters can spawn by the version's rule (red: always, yellow: at night), 2 everywhere |
| `borders`, `hitboxes` | chunk borders; the box of every entity with its eyes and where it looks |

The marks of a recording are those the page has seen while it played it, until the server names them all at the start.
A step back in a recording loads its world again, as every jump back does.

## HUD, lists and screens

Everything flat on the picture looks as in the game of the session's version: hotbar and off hand, health and what
stands beside it, effects, boss bars, titles, action bar, chat, scoreboard, player list, the inventory and every
container the bot has open. It shows what the bot has; no key or button reaches the game. In the open inventory or
container a slot whose stack has just changed is marked for a moment, blue for more and orange for less.

| Key | Button | |
|---|---|---|
| Tab (hold) | Players | the player list |
| E | Inventory | the open container, or else the inventory; point at an item for its tooltip |
| T | Chat | the chat with its history: wheel, PageUp / PageDown or a finger scroll it, its text can be selected |
| F1 | | hides all of it, and brings it back |
| Esc | | closes the inventory and the chat |

Shift + Tab moves the focus as on any page, and a focused button keeps its keys. The parts can be switched one by one;
the browser remembers it. The names are those of `src/ui/switches.ts`:

- on at first: `hotbar`, `status`, `crosshair`, `attack` (how far the attack has recovered, worked out from the bot's
  swings), `effects`, `times` (time left under the effect icons), `bossbars`, `itemname`, `actionbar`, `titles`, `chat`,
  `sidebar`, `players`, `heads` (heads in the player list), `containers` (show a container as soon as the bot opens it);
- off at first: two cards the game does not have, `info` (health, food, ping, place, light, the held item and the block the
  bot looks at) and `position` (coordinates and chunk).

## URL parameters

| Parameter | Effect |
|---|---|
| `set=view:6,fov:90,chat:0` | any options by their names (`src/ui/choices.ts`, `look-options.ts`, `switches.ts`); each holds until it is touched on the page. `set=base:fast,…` (`fancy`, `best`) begins with a preset and the first value of everything else, whatever the browser remembers |
| `look=clouds:0,fov:90` | the same for light, sky and camera; any `fov` from 30 to 110 and `brightness` from 0 to 1 |
| `hud=0` | starts with the HUD, the lists and the screens hidden (F1 brings them back) |
| `hide=chat,sidebar`, `show=info,position` | switches parts of it off and on, by the names above |
| `gui=<0..6>` | the GUI scale; 0 goes by the size of the window, as the game's "Auto" does |
| `mode=fp\|tp\|free` | the camera mode to start in (default `fp`) |
| `cam=x,y,z,yaw,pitch` | a fixed free camera (screenshots, tests); yaw/pitch in radians, yaw 0 looks to −z |
| `replay=<name>` | watch a recording instead of the live bot (see below) |
| `t=<ms>`, `speed=<x>` | with `replay`: start position and playback speed (0: paused) |
| `embed=1` | for a host page that shows the viewer in a frame and has its own first/third person controls: only the Free chip is shown (the host switches modes by reloading the frame with another `mode`), and the settings have no link to copy |
| `debug=1` | open the statistics overlay |
| `fx=0\|1\|2`, `aa=0` | the same as `set=particles:…` and `set=antialias:0` |
| `skip=solid,cutout,translucent` | leave render passes out (debugging) |
| `scale=<0.25..1>` | a fixed share of the full resolution, instead of one that goes by the speed (screenshots) |
| `md=0`, `graph=0` | without `WEBGL_multi_draw`; without the visibility graph, so that what rock hides is drawn too (tests) |

For automated checks the page exposes `window.__viewerStats()` (frame and latency statistics, terrain and
mesher counts), `window.__viewerReset()`, `window.__viewerEntities()` and `window.__viewerCam(x, y, z, yaw, pitch)`,
which puts the free camera at a place in world coordinates (`cam=` counts y from the lowest row the page shows,
which is not 0 on 26.x).

## Recordings and replay

When the bot application records (the server writes recordings; when it records is the application's choice),
the **Recordings** chip lists them (`GET replays`, newest first). Picking one reloads the page with
`?replay=<name>`; the same renderer then plays the recording on its own WebSocket. The bar at the bottom plays
and pauses, seeks with the slider and switches the speed (1×, 2×, 4×, 8×, 16×); the server reports the
position a few times a second. **Live** goes back to the live view. A replay can be linked directly with
`?replay=<name>&t=<ms>&speed=<x>`.

## Browser support

WebGL2 and `DecompressionStream` are required: current Chrome, Edge, Firefox and Safari (iOS 16.4 or later).

## Source layout

| | |
|---|---|
| `src/app.ts` | boot and wiring; the list of renderers and the order they draw in |
| `src/net.ts` | the WebSocket: clock sync, flow-control ACKs, reconnect |
| `src/session.ts` | the server's messages as plain state (no GL, no DOM); one-off effects and the worker's share go to a sink |
| `src/clock.ts`, `src/track.ts` | the delay of the picture, ticks, frame statistics, the time in a paused recording, whether anybody looks; pose samples to a smooth state |
| `src/insist.ts`, `src/newbuild.ts` | files that did not come are asked for again; the page loads again when the bot was updated |
| `src/profile.ts` | what the picture of a game version does differently |
| `src/camera.ts` | camera modes |
| `src/world/` | the world worker (`worker`, `engine`): columns, light, biome colours, meshes; the page's side of it (`link`), the files it needs (`dataset`), old recordings (`revision1`) |
| `src/render/scene.ts` | the world in the picture: data, worker, `terrain` (passes), `arena` (buffers per region), `visibility` (what can be seen), `blocktextures`, `lightmap` |
| `src/render/frame.ts` | `Frame`, what every renderer reads, and `Renderer`, the contract: `prepare`, `draw`, `dispose` |
| `src/render/particles/` | particles: `kinds.ts` is the table of what each type does, `system.ts` moves them, `ambient.ts`, `events.ts` and `beings.ts` make them (the world by itself, what the server tells, entities), `matter.ts` and `sprites.ts` give them their pictures |
| `src/border.ts` | the world border: where it is at a tick, how near is too near; `render/borderwall.ts` draws its wall |
| `src/render/` | sky, terrain, clouds, weather, lightning; sun and fog (`env`), the version's pictures (`pictures`), shared shader parts (`gl`), the resolution governor |
| `src/render/entity/` | entities, items, block entities, names and the first-person hands of the session's version. `scene.ts` is the way in; `crowd.ts` keeps who is there, `being.ts` and `habits.ts` what each does from tick to tick, `poses/` turns that into models, `bodies.ts`, `things.ts` and `fixtures.ts` draw them, all through `batch.ts` |
| `src/ui/ui.ts` | the 2D side in the page: the panels in their order, keys, buttons, chat selection. A panel is one canvas (`layer`), drawn again only when what it shows changes |
| `src/ui/state.ts`, `src/ui/switches.ts`, `src/ui/assets.ts` | what the messages say about the bot; what is shown; the pictures, fonts, texts and item data of a version |
| `src/ui/panels/` | hotbar, bars, messages, effects and boss bars, scoreboard, player list, chat, containers, trades, cards |
| `src/ui/components.ts`, `font.ts`, `text.ts`, `raster.ts` | text components to styled runs, the game's fonts, layout, drawing into plain memory; `nametag.ts` is text for name tags |
| `src/ui/icons.ts`, `itemmodel.ts`, `itemname.ts`, `solid.ts`, `figure.ts` | items as icons, their names and tooltips, the bot in its inventory |
| `src/extras/` | what the game does not have: `index` starts and stops them; lines in the world (`lines`), `trail`, `plans`, `overlays`, `ground`, `map`, `second`, `people` (who can be followed), `capture`, `marks` |
| `src/ui/choices.ts`, `settings.ts`, `quality.ts` | every option as one list with its presets and the URL; the dialog; the quality options at work |
| `src/ui/` (the rest) | the top panel, the chips and URL parameters (`options`), command keys (`keys`), statistics, the replay controls |
| `src/shared/` | the wire protocol and the data file types |

Comments name vanilla classes and methods with Legacy Yarn / Yarn names.
