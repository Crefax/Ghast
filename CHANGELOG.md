# Changelog

All crates share one version number.

Versioning: until 1.0, a **patch** release (0.y.Z) adds features and fixes without breaking the
public API; a **minor** release (0.Y.0) may break it and says how to migrate. 1.0 comes only when
the API has been stable for a while and the 1.0 criteria in CONTRIBUTING.md are met.

## Unreleased

## 0.9.9 — 2027-01-02

### Added
- `ghast-client`: `TickContext::camera_entity` (a spectator looking through an entity), `SignCloseReason::Portal`.

### Fixed
Right clicks and predictions
- `ghast-client`, 26.x: a right click asks the clicked block first, as vanilla does: a click on a sign ends there (before, a second packet
  went out, and the bot could eat or raise its shield). The same for shelves, cauldrons, decorated pots, crafters, vaults, copper chests and
  the rest; checked against the vanilla client for every block.
- `ghast-client`, 26.x: hoes, shovels, axes, shears, flint and steel, bone meal and the like end their click on a block as in vanilla, and the
  block changes at once.
- `ghast-client`, 26.x: carrots, potatoes and berries are eaten where they cannot be planted; lily pads, frogspawn, buckets and glass bottles
  reach the water.
- `ghast-client`: doors, trapdoors and gates open in the client before the server answers, on every version (before, only on 1.16.5).
- `ghast-client`: `TickContext::dig` under water reads the water: no more blocks that are gone for the bot alone. No bite of a cake while
  placing a block against it.
Inventory
- `ghast-inventory`, 26.x: an item keeps its name in the anvil, and a typed name does not pass to the next item: the client sends the name of
  the item put in, as the anvil screen does. Before, named gear lost its name without an error.
- `ghast-inventory`, Paper 26.x: clicks in the anvil and the grindstone that the server did are no longer reported as rejected.
- `ghast-inventory`, 26.x: `experience_level()` works; the cursor stack of the inventory screen is kept under a container.
- `ghast-ext`: `deposit` and `withdraw` go on past a stack or an item that finds no room, and click no more than needed.
- `ghast-ext`: `dig`, `place`, `consume` and `fill_bucket` miss no answer of the server when a task of another executor calls them, and
  `fill_bucket` on 26.x does not report a refused bucket as filled.
Walking
- `ghast-ext`: `goto`, `follow_path`, `ride_jump` and `dash` work from any task, `tokio::spawn` included (they fell into gaps), and stop when
  the caller is dropped. `consume` waits out a gap jump.
- `ghast-pathfinder`: a door the server keeps shut (a protected region) is given up after two clicks; ice that would turn into water is not
  dug; blocks that the rules forbid are not broken when they appear in a planned dig; a walk lets go only of buttons it pressed; a reach goal
  set in mid-walk is judged from where its plan starts; goals near the `i32` limits do not overflow.
Session and state
- `ghast-client`: screens close and take the mouse as in vanilla (a portal, a respawn, a dialog, a container over a dialog), and the first left
  click after a screen is held back. Dead players and spectating cameras send no movement; a spectator stops falling on 26.x; a far teleport
  of the steered vehicle is answered at once; the server's swing of our own arm is sent back up to 26.2.
- `ghast-client`: `SessionEnd::Kicked` keeps the whole component on 26.x; a followed transfer never leaves the proxy; one unanswered tab
  completion no longer shifts all later answers; a second creation of a team changes nothing up to 1.16.5; the server's `max-world-size` also
  ends the border the viewer draws.
- `ghast-physics`: vexes and the 26.x ender dragon do not push the player; thrown and dropped entities take the build height of their dimension.
- `ghast-client`: packets of a hostile server with absurd speeds, powers, angles, dialogs or configurations cannot hold the thread or the memory.
- `ghast-entity`: our maximum health resets at a respawn; many animals in range do not take the facts of the mount.
Viewer
- `ghast-viewer`: a page opened on a standing bot has the sky and fog of its biome; double chests up to 1.12.2 follow the chest beside them; a
  chunk sent again just before it leaves the view does not stay on the page and in recordings; a chunk sent again with other biomes gets their
  colours; hurts by fire, water, thorns and berry bushes flash red on 1.12.2 and 1.16.5; effects without an end do not count down; a crafted
  client jar cannot overflow the stack.

### Changed
- `ghast-pathfinder`: ice over a block or liquid is never dug (not with silk touch or in the nether either): a bot that could only get out
  through ice finds no path.

## 0.9.8 — 2027-01-01

### Added
- `ghast-viewer`: the page shows the world border: the moving wall as the vanilla client draws it (its colour tells whether the
  border stands, grows or shrinks), the outline on the map, and the red edge of the screen close to it in first person. The free
  and third-person cameras see it from far off as a faint box. It is part of recordings, the dash cam and replays. The setting
  "World border" hides the wall.
- `ghast-ext`: `Bot::border` reads the world border (centre, size now, size it moves to), `Bot::in_border` tells whether a block
  is inside. `ghast-client`: `WorldView::in_border`, by each version's own rule.
- `ghast-client`: `predict_throw` ends a flight at the world border on 26.x (`ThrowHit::border`). On 1.8.9 to 1.16.5
  projectiles ignore the border, in vanilla too.
- `ghast-inventory`: `Window::contents_received`. `ghast-entity`: `Entities::trim_events`. `ghast-pathfinder`: `Controller::set_using_item`.

### Fixed
- `ghast-client`: the exit portal of the End no longer leaves the bot outside every world: the "game won" event is answered
  with the respawn that ends the credits.
- `ghast-client`: the server's `max-world-size` ends the world border, and on 1.8.9 to 1.16.5 a moving border no longer falls
  behind while the bot's column is not loaded.
- `ghast-inventory`: on 1.8.9 to 1.16.5 a click that a plugin cancels, as in every chest menu, ends after a few ticks instead of
  blocking all clicks for 40 and failing with `ClickTimedOut`, and a window that opens can be clicked at once.
- `ghast-inventory`: on 26.x a shift-click on a crafting result for several batches is `Accepted`, not `Rejected`.
- `ghast-client`: on 26.x a use that the server ends (a shield disabled by an axe) ends in the client too, and a slot change
  during a use ends it only when the hand then holds another item.
- `ghast-client`: a screen that the server opens no longer cancels a meal, a drawn bow or (before 26.4) a dig.
- `ghast-client`: `attack` and `place` send nothing while the player paddles a boat.
- `ghast-client`: marker armour stands (holograms) no longer catch the crosshair on 1.8.9 and 1.12. With
  `Interests::ENTITY_TRACKING` alone, entities have their right boxes and item stacks there.
- `ghast-client`: a respawn in the same world keeps what is known about mounts and simulated entities, and entity events stay
  bounded while the player's column is not loaded.
- `ghast-client`: `edit_book` on 1.16.2 and 1.16.3 names the hand, as these versions read it; `follow_transfers` counts the
  transfers in a row, not those of the whole run.
- `ghast-ext`: `wait_server_ticks` goes on when the server's time jumps (another world, another server); `open_container` waits
  for the contents; a click from a task of its own is no longer reported as `ClickTimedOut` although it was accepted; `consume`
  right after another one no longer fails on 1.9+; `move_items` and `put_item` return `SlotTaken` when the slot takes nothing or only a part.
- `ghast-pathfinder`: the follower waits for the chunks after a teleport out of view on 26.x (it failed with `StartUnknown`);
  walks back in when it stands beyond the world border, and plans again when a moving border reaches its path; starts no run to
  a gap jump while an item is in use (the slow run fell short); plans a deep drop again when slow falling has ended; notices a
  wall on the last step and a missing floor also with digging or placing on; and no longer opens a crafting table, furnace or
  chest it wants to build on.
- `ghast-ext`: `Bot::follow_path` tries again after a failure that passes, with a pause that grows up to a minute (it stood
  still for good).
- `ghast-viewer`: clouds keep their colour when an entity is in the picture; the page goes on when the computer's clock is set
  back; a new dash cam segment no longer holds up the bot's tick. A recording in memory is
  compressed beside the tick and ends at 64 MB, so a dash cam holds at most two such segments (three for a moment).

## 0.9.7 — 2026-12-30

### Changed
- `ghast-client`: the engine was put in order inside: a packet's effect and each phase of the client tick are functions named
  after what they do, and the state that lives and dies together stands together. What the bot sends is the same, and a tick
  costs no more. Nothing public changed. The log targets of some lines did, as they follow the file: "joined" comes from
  `ghast_client::engine::join` now, "died" from `ghast_client::engine::own_state` (both were `ghast_client::engine::inbound`).
- `ghast-client`: `Capabilities::seed_planting_prediction` has no effect any more (it was `false` on every version): the
  version's placement rules decide what a planted seed uses up.

### Fixed
- `ghast-client`: the new player after a respawn is vanilla's. On 1.8.9, 1.12.2 and 1.16.5 its health reads full until the
  server's update (it read 0 after a death); on 1.16.5 it stands in its first tick, also after a crawl, and keeps a riptide
  spin and a sleep; on 26.x it keeps a sleep when the server says to keep the entity data (26.3+: if a bed stands there).
- `ghast-client`: on 1.16.5 and 26.x the server's wake-up animation ends a sleep at once, as in vanilla (before, only the
  entity data did, up to a tick later).
- `ghast-pathfinder`: on ice and blue ice the follower gets into goals narrower than one key tap moves the player (it turns
  for the last taps), down to a few hundredths of a block, instead of failing with `FollowError::CannotCentre`. With
  `movement_only` nothing turns, as before.

### Documentation
- Grim compatibility, case 15 (1.12.x): a dig right after a place, while standing still, is flagged AirLiquidBreak. The
  vanilla client sends the same packets. What helps: turn or move in the tick of the place.

## 0.9.6 — 2026-12-29

### Changed
- `ghast-pathfinder`: a bot that walks a path takes less CPU time: on rough ground about 40 to 50 % fewer instructions per
  tick of the follower on 26.4, 35 to 40 % on 1.16.5 and 15 to 25 % on 1.8.9 (measured there). The keys it presses are the same. The ticks
  the controller tries out ahead share one block cache, and more of them are foreseen without running the physics.
- `ghast-pathfinder`: the follower was put in order inside: its state is grouped by how long it lives, and a tick is a list
  of phases. Nothing public changed.

### Fixed
- `ghast-pathfinder`, `ghast-ext`: with the goal beyond the loaded terrain and a server that sends chunks late, `goto` failed
  with `GaveUp` within half a second, while the bot was still walking. It walks up to the edge now and waits there: it goes on
  as soon as a chunk beside it has loaded, and gives up after 4.5 seconds without any
  (`FollowConfig::with_max_replans`). In water it keeps afloat meanwhile, on a ladder it holds on.
- `ghast-pathfinder`: a block that broke for the goal before could count as a failed dig of the new one.
- `ghast-pathfinder`: `Follower::can_pause` said no for the whole walk after a goal was changed in the middle of a dig, so a
  plugin that wanted the controls had to wait.

## 0.9.5 — 2026-12-29

### Added
- `ghast-viewer`: as a plugin the viewer shows where the bot walks with `goto` and `follow_path`: the path it really
  follows with the part that is done, and the goal with the steps that are left. `ViewerConfig::walks(false)` switches it
  off; for a bot wrapped with `Viewer::watch`, `Viewer::show_walks(&ext.bot())` switches it on. These layers do not count
  as layers of `Viewer::draw`, and names that begin with `ghast:` are theirs.
- `ghast-ext`: `Bot::walk` tells any task what `goto` or `follow_path` is walking now (`Walk`): the points of the path, how
  many the bot has reached, the goal, the entity it follows, blocks to dig and place, and whether it plans or waits for
  another owner. `Bot::walk_reader` gives a handle for observers that must not hold on to the bot.
- `ghast-pathfinder`: `Follower::steps_done` and `Follower::path_changes`, for whoever shows the path of a follower of
  their own.
- The `goto` example takes `--viewer PORT`; `auto_eat` leaves its path to the viewer.

## 0.9.4 — 2026-12-28

The viewer again: a page that was in a background tab, on a locked phone or on a bad connection is up to date at
once, and it shows what the bot takes, stores and plans. No code changes are needed. Tabs that still show the page
of 0.9.3 have to be loaded again once; from this release on a page does that by itself when the bot was updated.

### Added
- `ghast-viewer`: `Viewer::draw` shows what the bot's program plans in the world: a line such as the path it walks, with
  the part that is done, boxes, and marks with a text, in named layers (`Layer`); `erase` and `erase_all` take them
  away. They are in recordings and clips too. The `auto_eat` example draws its path (INTEGRATION.md has a snippet for
  the pathfinder).
- `ghast-viewer`, the page: in the open container and the inventory the slots that have just changed are marked for a
  moment, blue for more and orange for less, with the number.
- `ghast-viewer`, the page: an extra "Items in and out" (off until it is switched on in the settings) lists what the bot
  gained and lost and which container it came from or went to, with totals and the rate per hour. It counts in a
  background tab too.

### Changed
- `ghast-viewer`: a server that stops when nobody watches (`ViewerConfig::idle`) waits 30 minutes for a page that
  vanished without a word, such as one on a locked phone. It stopped after the usual minute, and the page could not
  come back.
- `ghast-viewer`: recordings are written by a thread of their own. A slow disk no longer holds up the bot's tick, and a
  recording that is more than 32 MB behind the disk ends. `FeedRecorder::stop` still returns when the file is
  complete, so call it off the tick thread.
- `ghast-viewer`: on Linux, a recording that would need more than half of the free memory is not opened, and the page says why.
- `ghast-viewer`: a page that is more than 1 MB behind gets the world as it is now instead of every change it missed.

### Fixed
- `ghast-viewer`, the page:
  - After a while in a background tab it showed every block the bot had changed meanwhile one after the other, for
    minutes, and held gigabytes of memory until then. It is up to date within a few pictures now.
  - Explosions, lightning, particles and dying mobs of that time no longer go off all at once.
  - It connects again as soon as it is looked at or the network is back, and notices a connection that is dead. It
    waited up to ten seconds, or went on showing an old picture without a word.
  - Mobs, the HUD, particles, sky or skins whose files did not come once are asked for again. They were missing until
    the page was loaded again.
  - A chest is drawn with the rows it has. One with three rows had six, and every mount had a donkey's chest.
  - After the bot joined again, hearts blinked and items in the hotbar stayed squeezed, for hours at worst.
  - The large map can be closed by touch.
  - A recording goes on where it was after the connection was lost, and while it is paused titles, chat, effects and the
    sun stand still too.
  - A player whose eyes one had looked through is no longer invisible in the free camera. Cmd or Ctrl shortcuts
    do not leave the free camera flying.
  - A lost WebGL context keeps the camera and the place in a recording, and a second one within a minute no longer
    stops the page for good.
- `ghast-viewer`: players that a server takes off the tab list after they appeared, as NPC plugins do, keep their skin and
  name.
- `ghast-viewer`: a panic in the viewer does not stop the bot's behaviour. It ends the pages' connections and the
  recordings, and the pages come back.
- `ghast-viewer`: a clip that did not fit on the disk is no longer reported as kept; no cut file is left.
- `ghast-viewer`: heads whose skin could not be downloaded are tried again, a chest does not stay open after the bot left
  its area, and a recorder that ended by itself costs nothing any more.
- `ghast-viewer`: recordings during which the system clock was set play with the right times.

## 0.9.3 — 2026-12-27

A new viewer: the page draws every version with the blocks, items, entities, light and screens of its own
client, on phones too, for the same CPU time in the bot and less memory. The library gained what it needed
for that. No code changes are needed; "Changed" says what is different for recordings, for a viewer built
without the `download` feature, and for code that matches on the biomes of 26.4.

### Added
- `ghast-data`: feature `render` (off by default): light emission and dampening, ambient occlusion, the
  faces neighbours hide, side shapes, outlines and, for the numeric-id versions, the blockstates file and
  variant of every block state, read from the real clients (`render` module of each version).
- `ghast-world`: `World::column_snapshot` on every version, a column's blocks, biomes and block entities
  as they are now (`ColumnSnapshot`), to be read on another thread while the bot goes on. It takes about
  a microsecond. `Section::storage` and `Packed::words` give a section's packed data.
- `ghast-client`: `WorldView::column_snapshot`, the same for behaviours.
- `ghast-client`: `WorldView::dimension_info` (the dimension type's name, build height, sky light, ceiling,
  ambient light, sea level and the data the server sent), `WorldView::biome_registry` (every biome's id,
  name and sent data; 1.16.5 reads the server's own registry here) and `WorldView::biome_zoom_seed`.
- `ghast-world`: `DimensionType::ambient_light`, and `Registries::biome_data` with biomes kept.
- Texts with their colours, fonts and translations: `ghast_protocol::chat::Component` holds a text as the
  server sent it and gives it as JSON on every version (`to_json`; `chat::nbt_to_json` is the conversion).
  `ghast-client` has it beside the plain text of the HUD (`hud::Text::component`), chat
  (`ChatMessage::component`), teams, objectives and scores (`display_name_component` and the like, and
  `number_style` of 1.20.3+), `ghast-inventory` for window titles (`Window::title_component`),
  `ghast-entity` for names in the tab list. It is read when asked for, not when the packet arrives.
- `ghast-client`: `revision()` on `Teams`, `Scoreboard` and `Hud`, `ghast-entity`:
  `Entities::players_revision`. The number is another one after every change.
- `ghast-client`: `TickContext` and `TickView` have the experience, rain and thunder, maximum health,
  armour points, hardcore, the attack charge, air and frozen ticks; `TickView` also the vehicle and its
  health, the mount jump, gliding, sleeping, death, abilities and the server flags.
- `ghast-client`: `Interests::ENTITY_DETAILS` (off by default) keeps the data components of the items that
  entities wear and hold on 26.x, and the maximum health of living entities. The module `entity_items`
  gives worn, dropped and framed items as inventory stacks.
- `ghast-entity`: `Entity::named_data`, the entity data of every version under one set of names
  (`baby`, `wool`, `custom_name` ...) and in one form; `EquipmentSlot` and `Entity::equipment_in`, the same
  slots on every version; `Entity::{equipment_components, item_stack, health, max_health}`,
  `PlayerInfo::show_hat`, `Config::item_data` and `Config::max_health`.
- `ghast-inventory`: `Inventory::look` tells what makes an item look and read as it does, in one form on
  every version: dye, trim, model, custom model data, glint, enchantments by name, a head's skin, potion,
  banner patterns, bundle contents, loaded projectiles, names, lore, rarity and wear (`look::ItemLook`).
- `ghast-inventory`: `Window::properties` and `Events::property_changed` (a furnace's flame, a beacon's
  level).
- `ghast-viewer`: builds blocks, block states, textures and biome colours from the client jar of the
  session's own version (1.8.9, 1.12.2, 1.16.5, 26.1 to 26.4.1), served under `v2/<version>.json`. The
  first request builds them, in well under a second, after a download if the jar is not there.
- `ghast-viewer`: the same jar gives the models, textures and keyframe animations of all entities, armour,
  paintings and the blocks that are drawn like entities. They are read by running the client's own model
  builders in a small interpreter; nothing of them is in this repository.
- `ghast-viewer`: and it gives the items (models by state, transforms, tints, trims), the pictures of the HUD,
  containers, maps, sky and screen overlays, the game's fonts with their widths, the English texts and the
  particles, under the same names for every version.
- `ghast-viewer`: `ViewerConfig::client_jar_dir`, a folder with local client jars of several versions (the
  launcher's `versions` folder will do). `client_jar` is used for the version it is of.
- `ghast-viewer`: the bot tells the page, on every version, the whole inventory, the open window with a
  villager's trades, all numbers of the HUD, effects, cooldowns, the player list, teams, scoreboard, boss
  bars, titles and the chat, and particles, explosions, critical hits and other effects of every version;
  only what changed of them. What a server sends is cut to what a screen can show.
- `ghast-viewer`: options for it: `ViewerConfig::panels` (`PanelTracking`), `chat` (`ChatLog`), `particles` and
  `biomes`, and `Viewer::world_config`, the world settings that fit them (without the light, which the page
  computes itself). By default the bot now also asks its client for teams, scoreboard and HUD, for the
  whole session, so that a page opened later has them; the chat only while somebody watches.
- `ghast-viewer`, the page: HUD, off hand, effects, boss bars, titles, chat, scoreboard, player list, inventory,
  containers and tooltips as the game of the session's version draws them, with its pictures, fonts and texts.
  A chest or another container shows as soon as the bot opens it, and stacks change places there as it moves them.
  Tab, E, T and F1 or the buttons open and hide them, each part has a switch the browser remembers
  (`hide=`, `show=`, `hud=0` and `gui=` in the URL), and two cards show what the bot is doing at a glance.
- `ghast-viewer`, the page: sky, fog, clouds, rain, snow and light are those of the session's version and of the
  dimension and biome the bot is in, with what a 26.x server changes of them. New: the outline of the targeted
  block, water, fire, frost and dark corners over the screen, a field of view that widens with speed, stars, the
  End's sky, darkness and night vision. `look=` in the URL sets them (`look=clouds:0,fov:90`).
- `ghast-viewer`, the page: every entity of the session's version with its own model, textures, layers and
  movement: mobs with their variants and babies, armour with trims, what they hold and how they use it, dropped
  items, arrows, boats and minecarts, frames, paintings, display entities, leashes, crystals with their beams,
  shadows, fire, and the outline of what glows. Chests, shulker boxes, beds, banners, heads, signs, bells, shelves,
  spawners, beacons and the End's portals too; names with their team's colours and the score below; and both
  hands in the first person. All of a kind are drawn at once, so a crowd costs little.
- `ghast-viewer`, the page: particles of the session's version with its own pictures, sizes and movement: breaking
  and digging in the block's texture and tint, torches, fire, lava, drips, redstone, portals, campfires, leaves,
  spore blossoms, candles, the air of the Nether, rain on what it falls on, steps, splashes, crits, sweeps, hearts,
  food, potions, fireworks, totems, sculk, and the explosions of each version.
- `ghast-viewer`, the page: settings (the ⚙ chip or O) for everything that can be chosen, with the presets
  Fast, Fancy and Best: view distance, resolution, frame limit, leaves, smooth light, biome blend, mipmaps, fog,
  particles, clouds, camera, light and panels. Phones start with Fast. `set=` in the URL sets any of them, and
  "Copy link" makes such a link. The page says when it lowered the resolution or the particles by itself, and
  one can switch that off. The brightness chip is gone: it is in the settings.
- `ghast-viewer`, the page: extras, each off until it is switched on in the settings: a map (M for a large one), a
  small second view, following another player or mob, the bot's trail, chunk borders, hitboxes, the light on the
  ground with the places where monsters spawn, what block one points at, pictures (F2) and films (R) as files,
  marks and tick-by-tick steps in recordings, a zoom key, a soft free camera with saved places, and a camera that
  goes around the bot by itself. H or ? shows the keys. Nothing of it reaches the game.

### Changed
- `ghast-viewer`, the page: the world is drawn with the blocks of the session's own version, at its full
  height, instead of 1.8 look-alikes in 256 rows. Light is computed for every block, stained glass and
  water mix in the right order, and what rock hides is neither meshed nor drawn: in a 26.4.1 forest
  about 20 draw calls instead of 1000. The third person starts four blocks behind the bot and stops
  in front of walls; from 1.16.5 on it looks through glass, panes, bars and open gates, as in the game.
  Older recordings still play.
- `ghast-viewer`: recordings and dash cam clips hold the session as its own version has it, with panels,
  entities and effects. Releases to 0.9.2 cannot play the new ones.
- `ghast-viewer`: the viewer starts without a client jar. It needed the one of 1.8.9 for every session, and
  now only looks for the jar of the session's version, when a page asks for its files (1.8.9 for that
  version and for recordings of 0.9.2 and before). What it built from it earlier is removed from `cache_dir`.
  Without the `download` feature a bot of another version than 1.8.9 now needs that version's own jar
  (`client_jar_dir`), or there is nothing to draw its world with.
- `ghast-viewer`: a jar is downloaded to disk and read file by file, no longer held in memory whole, and
  bots that start together download and build once. Bots of several versions can share a `cache_dir`.
- `ghast-viewer`: a page that opens has the world around the bot in half the time (225 columns in 1.5 s
  instead of 2.8 s), and a column that leaves the view and comes back is not encoded again.
- `ghast-world`: 26.4 biomes take 35 KB per column of the test world with its blocks instead of 87 KB, and
  its chunks load about 2.5 times as fast. A section with 2 to 4 biomes is now
  `BiomeSection::Packed` and not `Cells`: code that matches the variants of 26.4 wants that arm, or
  `BiomeSection::get`, which reads them all.
- `ghast-world`: with block entities kept, a chunk with thousands of them no longer searches its list for
  each one.
- `ghast-client`: a team, objective or score that the server sends again unchanged is no longer read again,
  and 26.x titles, boss bars and the tab list's header and footer become text only when something reads
  them.

### Fixed
- `ghast-client`: while the server is silent and the behaviour is on hold, `TickView::events` is empty
  in `Behavior::after_tick`. It repeated the last batch on every tick, so an observer (the viewer, a
  recorder) saw the same events again until the server answered. The same after a behaviour finished:
  its last events are seen in the tick it finished in only.
- `ghast-client`: the message of a 26.x death has its translation key and arguments
  (`ChatMessage::translation`, `plain_with`), as every other system message has. It had only the text.
- `ghast-client`: on 26.x the teams and the scoreboard are emptied when the server starts a
  reconfiguration, as in the game, and no longer at each login. What a proxy sends before the login
  stays, and so do the team rules that say who pushes the player.
- `ghast-client`: a block the server puts back after it refused the client's own dig or placement
  (1.16.5, 26.x) is in `TickEvents::block_updates`. The world changed without a word before.
- `ghast-viewer`: the page shows the armour and held items of mobs and other players, on every
  version. The viewer never asked the client for them (`Interests::ENTITY_EQUIPMENT`), so nobody's
  were shown.
- `ghast-viewer`: mobs and players that are hurt on 26.x turn red. The viewer waited for a packet that only
  tilts the view of a player who was hit.
- `ghast-viewer`: with `EntityTracking::WhileWatched`, a page that opened or closed made a wrapped
  behaviour that tracks entities lose every entity it knew. The viewer now asks for its entity groups
  (tab list, skins, equipment) for as long as such a behaviour tracks entities. A viewer installed as
  a plugin cannot see that: use `Always` or `Off` there (INTEGRATION.md, section 3).
- `ghast-viewer`: `Viewer::stop` returns after five seconds at the latest. It waited for every request under
  way, and a client that sent half of one and then nothing held it up for good.
- `ghast-viewer`: the pages of several bots on one host, each with its own token, can be open at the same time.
  The one opened last took the others' access away.
- `ghast-viewer`: a page that sends clock pings and reads nothing no longer makes the bot's memory grow.
- `ghast-viewer`, the page:
  - It no longer dies on an iPhone within seconds, once some more of the world is in sight. Its shaders made
    WebGL there take new memory for every draw call.
  - The camera moves evenly (it ran at 0.4 to 1.3 times its speed twenty times a second), a mob's first
    step after a rest is no longer a jump, and one that stopped or landed stands where it is, not up to
    three steps further on.
  - Water, lava, fire and the other animated textures move (they stood still).
  - The sun rises in the east. Fog, cloud height and the eye height of a sneaking bot are those of the
    game version (on 26.x the clouds were under the ground). Players are drawn at 15/16, wither
    skeletons at 1.2, and a sneaking player stands on the ground.
  - The free camera starts behind the bot, also with `?mode=free` (it stood at 0 80 0, or inside the bot's
    head), and `?cam=` works together with that. `window.__viewerCam(x, y, z, yaw, pitch)` puts it at world
    coordinates, for tools.
  - Signs and heads of the old world no longer stay after a change of world, nor the lid of an open chest
    whose column was unloaded. Giants, ghasts and dragons no longer vanish at the edge of the picture.
    Cracks are not coloured by night and fog.
  - A bot that respawns in the same dimension stands up again. It lay there, red, until the page was
    loaded again.
  - More than 64 names, 64 banners, 256 sign texts or 48 skins in sight no longer remake their textures in
    every frame.
  - The resolution goes down when a frame is too expensive, not when the display shows fewer than 50
    frames a second. A lost WebGL context gives a message and loads the page again.

## 0.9.2 — 2026-12-26

Minecraft 26.4.1 (protocol 779). No code changes are needed: name the version you connect with. Code
that matches on `GameVersion::V26_4` may want `V26_4_1` beside it.

### Added
- `GameVersion::V26_4_1` (`"26.4.1"`, `"779"`), feature `v26_4`. 26.4.1 changed no movement, block,
  item or entity code of the client, so it runs on the 26.4 code with its own protocol number, as
  1.16.2 and 1.16.3 do on the 1.16.5 code. Everything that works on 26.4 works there: the path
  finder, `ghast-ext` and the viewer too.
- `ghast-protocol`: the row of protocol 779 in `versions`, and `v26_4_1::SetGameRule`, the only packet
  whose layout differs from 26.4 (an operator's `set_game_rule` names a rule by its registry id).

### Changed
- The status ping names the newest supported version by default, now 26.4.1 (779) instead of 26.4. A
  proxy that answers with the number it was asked for is then reported as `V26_4_1`.
- `ghast-viewer`: the page shows the session's own version for 1.12.1, 1.16.2 and 1.16.3 instead of
  1.12.2 and 1.16.5.

## 0.9.1 — 2026-12-25

Bots of a `Swarm` that stand in the same area need much less memory, on every version. No code changes
are needed.

### Added
- `SharedChunks` works on 1.8.9, 1.12.2 and 1.16.5 too: bots in the same area hold one copy of
  identical chunk sections. `Client::shared_chunks` was ignored there before. New in `ghast-world`:
  `set_shared_chunks` and `shared_chunks` on these three `World`s.
- `SwarmBuilder::shared_chunks` and `Swarm::shared_chunks`: the store of a swarm's bots.

### Changed
- The bots of a `Swarm` share identical chunk sections by default, on every version: bots in the
  same area need much less memory. Every bot still reads exactly the blocks its own packets
  produced. `Swarm::builder().shared_chunks(None)` turns it off. A `Client` outside a swarm is
  unchanged.

## 0.9.0 — 2026-12-25

Bots on 1.8.9, 1.12.2 and 1.16.5 need 4 to 7 MB less memory each on ordinary terrain at view distance
10. This release collects the breaking changes that were waiting, so that the releases up to 1.0 can
stay additive. Most bots only need the first entries of "Migration".

### Changed
- `ghast-world`: 1.8.9, 1.12.2 and 1.16.5 keep block sections packed at 1 to 8 bits per block, as the
  26.x worlds do. Chunks of 1.12.2 and 1.16.5 decode in about half the time. `Column::raw` costs
  slightly more.
- `ghast-world`: every version finds a column in a small grid instead of a hash table, so
  `World::block_state` is faster. `ColumnMap::iter` gives the columns in another order (it never
  promised one).
- `ghast-client`, `ghast-entity`: a status effect has one numbering (speed is 1) and one level on
  every version.

### Added
- `ghast-world`: `World::view` of the 1.8.9, 1.12.2 and 1.16.5 worlds, `Column::non_air`,
  `Section::any_state`.
- `ghast-protocol`: 26.x: the component predicates of `can_break` and `can_place_on` keep their value
  (`types::ComponentPredicate`) and can be encoded.
- `ghast-auth`: setters for `Timeouts` and every address of `Endpoints`; constructors for
  `CachedAccount`, `MinecraftSession`, `MinecraftProfile` and `XboxToken`.
- `ghast-pathfinder`: `Path::new`, `Step::new`. `ghast-entity`: `Item::new`. `ghast-physics`:
  `v1_8::Options::with_history_shapes`, and `v1_8::ray_shape_of` for a block that was read already.
  `ghast-viewer`: setters for `DashCamOptions`.

### Fixed
- `ghast-protocol`, 26.x: `move_minecart` with steps in it decodes (servers with the
  `minecart_improvements` experiment), a negative structure block seed is sent as it is, and the goal
  selectors of a debug event are a list.
- `ghast-entity`, 26.x: effect ids above 255 no longer turn into other effects, levels above 127 and
  equipment counts above 127 are no longer cut.

### Removed
- `ghast-inventory`: the `*_26_1` method names deprecated since 0.5.3 (use `*_modern`) and
  `PACKET_IDS_26_1` (`modern::packet_ids(version)`).
- `ghast-ext`: `Bot::follow` (`Bot::follow_straight`, or `Bot::follow_path` around obstacles).
- `ghast-physics`: `v1_16_5::follows_neighbours`, `v1_16_5::edits_need_shape_updates` and the 1.16.5
  `Pistons::untracked_near` (`Pistons::take_unmodelled`).
- `ghast-client`: `Inbound::Effect` (`EffectApplied`) and `Inbound::Died` (`Death`), which no decoder
  made any more.
- `ghast-viewer`: the modules behind the page (`feed`, `skins`, `tiles`, `blocks18`, `dashcam`,
  `v1_12`) are private; `assets`, `entities`, `hub`, `protocol`, `record`, `replay`, `stream`,
  `v1_16_5`, `v26_*`, `BotView` and `Viewer::hub` are still reachable but hidden and not public API.
  `DashCam`, `DashCamOptions`, `FeedRecorder`, `ReplayMeta` and the recording functions stay at the root.

### Migration
- **Effect ids of tracked entities on 26.x.** `Entity::effect(id)` and `Effect::id` of `ghast-entity`
  counted from 0 on 26.x and now count from 1 as everywhere else: weakness is 18, no longer 17. The
  compiler does not notice a literal here.
- Effects: `full_amplifier` is gone and `amplifier` is the full level (`i16`; it was cut to 127). Ids are
  `i32` in `ActiveEffect`, `StatusEffect`, `EffectEvent::Removed` and `ghast_entity::Effect`.
- `ghast_entity::Item::count` is `i32`; build items with `Item::new`.
- Option structs are built with their constructor and setters, no longer as literals: `Timeouts`,
  `Endpoints`, `MicrosoftConfig`, `ViewerConfig`, `DashCamOptions`, the physics `Options`.
- Types the library hands out are `#[non_exhaustive]`; a pattern needs `..`, a literal the constructor
  where there is one: `CachedAccount`, `MinecraftSession`, `MinecraftProfile`, `MicrosoftToken`,
  `XboxToken`, `EncryptionResponse`, `StreamKey`, `MoveStep`, `ClickTicket`, `ghast_entity::Effect` and
  `Item`, `Path`, `Step`, `Costs`, `ViewerStatus`, `ReplayMeta`.
- A `match` needs a `_` arm for `Route`, `ProxyPolicy`, `TimeoutStage`, `OAuthFlavor`, `XboxError`,
  `JoinRejection`, `UsernameError`, `CredentialsError`, `EntityTracking`, both physics `Pose`s,
  `v1_8::MountKind`, `v1_8::HistoryShapes`, `voxel::Points` and `ghast_world::Section`.
- `ghast_world::Section` is `paletted::Section`; `Indexed` and `Direct` are gone (`Section::get`,
  `for_each`). `Section::non_air()` is `Column::non_air(index)`, `Section::set` returns the old state,
  and `Section::single` is `Column::set_raw` on an empty column.
- `v1_8::StairsPasses::skipped` is private (`boxes()`).
- 26.x packets: `MoveMinecartSteps` has `Vec3f64` position and velocity and `i8` angles
  (`types::angle_to_degrees`); `UpdateStructureBlock::seed` is `i64`;
  `BlockBreakAnimation::destroy_stage` is `u8` ("no crack" is any value above 9);
  `DataComponentMatchers::partial_matchers` is `Vec<ComponentPredicate>`: an id `>= 0` was
  `ComponentPredicateKind::Predicate(id)`, `-1 - id` was `HasComponent(id)`;
  `DebugSubscriptionEventValueGoalSelectors` holds `goals`.
- 26.x names now follow vanilla: slot display `Dyed` (`DyedSlotDemo`), command parser
  `NbtCompoundTag` (`Nbt`), the 26.1 particles `TRIAL_SPAWNER_DETECTION` and
  `TRIAL_SPAWNER_DETECTION_OMINOUS` (`..._DETECTED_PLAYER`, `..._DETECTED_PLAYER_OMINOUS`), and `NodeType`: `FIRE`, `FIRE_IN_NEIGHBOR`, `DAMAGING`,
  `DAMAGING_IN_NEIGHBOR`, `ON_TOP_OF_POWDER_SNOW`, `ON_TOP_OF_TRAPDOOR` (`DAMAGE_FIRE`, `DANGER_FIRE`,
  `DAMAGE_OTHER`, `DANGER_OTHER`, `DANGER_POWDER_SNOW`, `DANGER_TRAPDOOR`).

## 0.8.6 — 2026-12-23

Less CPU for the same behaviour; nothing in the API changed.

### Changed
- `ghast-physics`: collision on 1.16.5 and 26.x reads only the blocks that can touch the player's
  box, the 1.16.5 push out of blocks only its own column, and a player at rest tests its standing
  pose once a tick.
- `ghast-client`: with many entities around, the crosshair and the entity collisions pass over the
  far ones early.
- `ghast-protocol`: small packets that the filter drops are skipped inside the receive buffer.
- `ghast-pathfinder`:
  - Following a path runs the physics ahead only for the key presses that can matter: none on flat
    open ground, few before jumps and drops.
  - A search for a goal that cannot be reached (in the air, inside stone, in a closed room) ends as
    soon as its answer is final, with the same path to the closest place. `Search::exhausted` is
    `true` then too, so following such a goal fails with `NoPath` where it could first run out of
    `max_nodes` and plan again.
- `ghast-world`: the 1.16.5 worlds of one thread share a decoding table.

## 0.8.5 — 2026-12-22

### Added
- `ghast-auth`: `MicrosoftAuth::with_proxy` sends the Microsoft and Mojang requests of an account
  through the bot's SOCKS5 proxy. With `MicrosoftAuth::new` they still go out directly, also when
  the bot itself plays through a proxy.
- `ghast-viewer`: `Viewer::with_download_proxy` sends the viewer's own downloads (skins, capes, the
  client jar) through a SOCKS5 proxy; without it they go out directly.
- `ghast-viewer`: `BotView::block_entity_at` and `BotView::world_time`.

### Fixed
- `ghast-auth`:
  - A proxy URL that does not parse, for example `host:port:user:pass`, no longer shows the password
    in the error.
  - A Microsoft sign-in survives an outage of the services behind it, a refresh answer without a new
    token and a cache that cannot be written; waiting for the device code goes on after time-outs,
    429 and 5xx.
  - A `%` in a proxy password works for DNS-over-HTTPS too.
- `ghast-client`:
  - 26.x: a portal keeps the player's motion, look, sprint, pose and gliding, and a scaled player
    its size.
  - Every version: a new player looks along yaw -180 until the server says otherwise, as in vanilla.
  - 26.x: digging follows the stack's own `tool` component. A rule for a block tag that vanilla's
    tools do not use matches nothing.
  - 26.x: the crosshair finds entities beyond 16 blocks when the server's reach attribute or the held
    item's `attack_range` allows it.
  - 1.16.5: conduit power speeds up digging, and a sword breaks bamboo at once.
  - A motion from the server that is not finite or beyond 1000 blocks per tick is ignored; it could
    block the thread.
- `ghast-protocol`: 26.x: the names of the chat type parameters (0 sender, 1 target, 2 content) and
  the flags of the serverbound `update_structure_block` (1, 2, 4, 8) are vanilla's.
- `ghast-physics`, `ghast-world`, `ghast-inventory`: rounding a number beyond the `int` range wraps
  like Java's; it panicked in builds with overflow checks.
- `ghast-inventory`: a window that the server refreshes often no longer keeps old packets in
  memory.
- `ghast-plugins`: `AutoEat` eats the next golden apple only once the regeneration of the last one
  is over.
- `ghast-viewer`: heads and banners of 1.16.5 and 26.x sessions are drawn with their type, colour,
  side and rotation, banners with their patterns and player heads with their skin; signs show
  their text on 26.x.
- `ghast-viewer`: 1.12.2, 1.16.5 and 26.x sessions show the server's time of day; the page showed a
  random one.
- `ghast-viewer`:
  - A page that reconnects no longer keeps old entities and columns, and one that vanished without
    closing is dropped after 150 seconds.
  - A slow page holds its replay back instead of queueing it in memory, and a seek sends only the
    world at its target; entities keep their flags and place.
- Examples: they log out on SIGTERM, `chat` ends with its session, and `afk` and `swarm` obey Ctrl-C
  and `--minutes` while the server is down; `online_chat` uses its `--proxy` for the sign-in too.

## 0.8.4 — 2026-12-22

### Added
- `ghast-client`: `TickContext::can_dig`: whether the client may dig a block with a stack (adventure
  mode, spectator mode, the world border).
- `ghast-ext`: `Error::DigNotAllowed`.

### Fixed
- `ghast-protocol`:
  - 26.x: an item nested in items deeper than 24 levels (a bundle in a bundle, an effect behind an
    effect, a recipe display in a display) is a `DecodeError`. It overflowed the stack, which ends
    the whole process: one packet from a hostile server was enough.
  - Chat text rendered through a language table is limited to 1 MiB a message: translations in
    translations could use up all memory.
  - 1.16.5: a `declare_recipes` packet with recipes of width 0 no longer asks for gigabytes.
  - 1.8.9 to 1.12.2: every negative item id is an empty slot, and up to 1.16.5 NBT is read as deep
    as vanilla reads it (one level more).
  - 26.x: items whose `can_break` / `can_place_on` has a property range, an NBT predicate or
    component predicates, and written books with filtered pages, no longer misread the rest of the
    packet. A component predicate's value is not kept, so such an item cannot be encoded.
  - 26.x: the names and constants of the consumable animations (5 trident, 11 spear) and of the
    equippable slots (feet 1 to head 4, off hand 5) are vanilla's; the raw numbers were right.
- `ghast-inventory`:
  - A 1.16.5 item name nested thousands of levels deep in an anvil no longer overflows the stack.
  - A click with a bundle that weighs nothing (26.x, an item with a negative count) no longer
    divides by zero; weights beyond vanilla's range are not predicted.
  - 26.x: a right click no longer equips an item whose `equippable` is not swappable or not for
    players, nor one that is consumed instead; an item made swappable is equipped.
  - 1.8.9 to 1.16.5: very large repair costs, damage values and enchantment levels give vanilla's
    result in the anvil and the grindstone (a build with overflow checks panicked).
  - Anvil names made only of no-break spaces follow the rule of each version.
- `ghast-client`:
  - No digs in adventure mode without a matching `CanDestroy` / `can_break`, nor beyond the world
    border.
  - Right clicks beyond the world border use no item on 1.16.5 and send nothing on 26.x.
  - 1.12.2 and later: no attacks or item uses while the player paddles a boat.
  - 1.16.5: enchantments written without `minecraft:` count for movement, digging and tridents.
  - 1.8.9 to 1.12.2: a resource pack download that ends in an HTTP error is answered as "loaded", as
    vanilla does; the behaviour still gets `FetchFailed`. Interim HTTP answers (103) are skipped.
  - 26.x: a kick or a close while a proxy moves the player to another server ends the session as
    `Kicked` / `ServerClosed`, not as a refused login.
  - `Duration::MAX` as a read or status time-out means none; it panicked.
  - Recordings note block changes, resent columns and new worlds, which a replay cannot show.
- `ghast-ext`: `Bot::dig` fails at once on a block the player may not dig instead of holding the
  button until its time limit, and the tool choice skips tools that may not dig it.
- `ghast-pathfinder`: the follower goes around a block the player may not dig at once, and picks a
  tool that may dig. It stood there for the time limit of every move.
- `ghast-viewer`:
  - Infested stone is no longer invisible (kept asset builds are made again once).
  - 1.16.5 and 26.x: falling blocks, lit TNT and the blocks in minecarts are drawn.
  - 1.16.5 and 26.x: soul and copper wall torches hang on their wall; pumpkins, filled cauldrons,
    lanterns, chains, attached stems and deepslate copper ore look like themselves or the nearest
    1.8 block.

## 0.8.3 — 2026-12-22

Fixes from a full audit of the library. No API breaks.

### Changed
- `ghast-viewer`: a viewer **without a token** answers only requests that name it by IP address or
  as `localhost`, and refuses pages of other origins: any web site open in the user's browser
  could read the bot's screen before (also through DNS rebinding). A viewer reached under a host
  name, directly or through a proxy, needs `ViewerConfig::token` now.
- `ghast-ext`: `Bot::place` and `Bot::fill_bucket` return once the server has answered, about a
  round trip later than before: they took the client's own prediction for the server's change
  and returned `Ok` for a placement the server refused. A server that never answers makes them
  fail after 5 s (`Error::NotPlaced`, `Error::CannotUse`).

### Added
- `ghast-client`: `full_amplifier` on `ActiveEffect` and `StatusEffect`: the whole amplifier (26.x
  sends up to 255, which `amplifier: i8` cannot hold).
- `ghast-viewer`: `BotView::updates_lost` (default `false`): some updates of the tick were dropped,
  every column is read again.

### Fixed
- `ghast-client`:
  - The enchanting table's button is sent on 1.8.9 and 1.12.2 (the click was dropped).
  - A respawn and a join start at hotbar slot 0 and tell the server so, as vanilla does.
  - Mining fatigue with amplifier 255 is the strongest fatigue before 26.x, not none; effect
    amplifiers above 127 reach the physics on 26.x.
  - A new world closes the sign editor and the dialog, health above 0 without a respawn makes the
    player alive again, and a join resets the attack attributes.
  - The events of a behaviour that has finished no longer pile up in memory.
  - A server that stops reading no longer hangs the session, its shutdown or
    `Swarm::shutdown`. `Swarm::shutdown` takes `Duration::MAX` and counts no worker that has just
    ended as stuck; a swarm dropped inside one of its bots ends that worker's other bots after
    the grace time.
- `ghast-auth`: a DNS answer cut inside a record header is asked again over TCP.
- `ghast-pathfinder`:
  - A path that ends in water or on a ladder arrives in its goal block.
  - With slow falling, a drop deeper than `max_fall` no longer plans again and again.
  - A player knocked away while it digs or places goes back at once instead of standing there
    until the work's time limit; a teleport while a window is open plans from the new place.
  - A floor that changes under a player waiting for a long plan no longer makes the follower
    search for ever.
  - A partial path does not end under water at the edge of the loaded terrain, and a repair that
    no longer reaches the goal does not replace a path that does.
  - Infinite fall limits, and falls deeper than 24 blocks in the estimate; no diagonal step onto
    a ladder with climbing off.
- `ghast-ext`:
  - `Bot::dig` ends when the block is broken, not when it changes (redstone ore lights up on the
    first hit); a chunk that unloads meanwhile is `Error::NotLoaded`.
  - `Bot::mount` returns the ride when the server teleports the player onto the seat.
  - `Bot::find_blocks` searches the whole build height (it stopped at y 0 and 255), and a huge
    distance costs no more than the loaded columns.
  - `Bot::right_click` returns after its own click, also when called several times in a row.
  - A task aborted right after `spawn` never runs; `wait_ticks`, `sleep` and `timeout` accept the
    longest values.
  - `Bot::toss` ends when the server gives the items back, and does not count them.
  - An item helper dropped halfway (a timeout, an abort) closes the inventory screen it opened
    and puts the stack it carried back; `Bot::move_items` also puts it back when the server
    refuses the last click.
  - The item helpers fail with `Error::Died` while the player is dead, not with
    `Error::Timeout` after 5 s.
  - `Bot::dismount` holds the sneak through a lag spike of the server.
  - `Bot::reel_in` no longer casts a new line when the bobber went away while it waited.
  - `Bot::boost` and `Bot::edit_book` release the right button when dropped halfway.
  - The keys a failed plugin pressed are let go, and the container it opened is closed.
- `ghast-plugins`: `AutoEat::is_eating` is false after a session that ended during a meal, and the
  held tool returns to the hand when a food took its place in a full hotbar.
- `ghast-inventory`:
  - A click in flight at a respawn or a join ends as `ClickOutcome::TimedOut`; it got no result.
  - A new offer list from the server keeps the active trade, as vanilla does.
  - Negative or extreme `max_damage`, trade and count values no longer panic on 26.x;
    `modern::defaults` works on 26.3 and 26.4.
- `ghast-entity`:
  - The bot's own entity is alive again after a respawn.
  - `Event::Mounted` tells a dismount on every version, and only real changes (a rider named
    again by the server is no event).
  - 1.16.5: the client view keeps the bot on a pickup of its own id, and drops an entity replaced
    by a player that is not in the tab list.
- `ghast-world`: an extreme sea level no longer panics the biome temperature.
- `ghast-viewer`:
  - Columns the server sends again, and edited block entities, are redrawn on 1.12.2, 1.16.5 and
    26.x.
  - Stopping the server always reaches every open page.
  - Rain ends with its world, the cracks of a miner that left disappear, and an entity that takes
    over the id of a removed one is drawn as itself.
  - Closed replays and the skins of players that left are freed.
  - Recordings whose meta file was lost are listed and pruned, pruning spares recordings still
    being written, and two started at the same moment get files of their own.
  - A dash cam segment that ended by itself no longer blocks clips, and a damaged asset cache is
    built again.

## 0.8.2 — 2026-12-21

Small follow-ups to 0.8.1: a path that ends on ice arrives only where the player comes to rest
inside the goal, and the Java 8 version in the pack download's `User-Agent` can be set. No API
breaks.

### Added
- `ghast-client`: `PackDownload::java8_version` sets the Java 8 runtime version the pack
  download's `User-Agent: Java/<version>` names on 1.8.9 and 1.12.2 (other launchers and
  clients run other Java 8 updates); empty strings and control characters are refused with the
  new `packs::JavaVersionError`. 1.16.5 and 26.x ignore it (the game sets its own line). The
  default stays `1.8.0_51`: checked against the official launcher's runtime manifest, whose
  `jre-legacy` is still 8u51 on Windows x64 (8u202 on Linux, 8u74 on macOS).
- `ghast-pathfinder`: `FollowError::CannotCentre`: at the end of the path, but the player
  cannot be stood precisely enough there to satisfy the goal and the new plan from where it
  stands finds no other end (a `Goal::Reach` band narrower than one centring tap on ice).
  This outcome used to be `FollowError::Plan(PlanError::NoPath)`; `Bot::goto` still reports it
  as `Error::NoPath`.

### Fixed
- `ghast-pathfinder`: on ice and blue ice the follower no longer reports `Arrived` while the
  player is still sliding out of the goal (off a `Goal::Block`, out of a `Goal::Reach`'s
  range). At the path's end it runs the physics on with the keys released to the resting
  point; where that is outside the goal it brakes against the motion and judges again each
  tick, then centres or plans again if the player slid out anyway. On a slippery floor the
  walk also lets go before the end of a straight, level run, on the tick from which the slide
  ends nearest the end's centre (on ice and blue ice a `Goal::Reach` with a narrow band now
  usually arrives in about 70 ticks instead of 200–300 ticks of centring taps). Where the coast
  ends in the goal (every ordinary floor) arrival is reported on the same tick as before.

## 0.8.1 — 2026-12-21

The open ends of 0.8.0: the resource pack download now sends the real client's request and
cannot be pointed at a local address through DNS, a `Goal::Reach` path arrives only where the
block is really in reach, and item frames tell which map they show on every version. No API
breaks.

### Changed

- **Pack download** (`resource-pack-download`): the request is now the real client's on the
  wire: an HTTP/1.1 client of our own replaces reqwest on this path, so the head matches what
  `HttpURLConnection` sends per version (header order and case, `X-Minecraft-UUID` instead of
  `X-Minecraft-Uuid`, `Host` / `Accept` / `Connection` where Java puts them, the same on every
  redirect hop); redirects follow Java's statuses (300 – 303, 307; 308 is not followed). Direct
  routes resolve the pack host with the connector's resolver, refuse it when any address is
  local (unless `PackDownload::allow_local`) and connect to the checked address, which closes
  DNS rebinding. The feature no longer pulls in reqwest. The local addresses refused now also
  take in `192.0.0.0/24`, `198.18.0.0/15` and the local-use NAT64 prefix `64:ff9b:1::/48`.

- docs: the SRV table in `ghast_auth::connect` now covers 1.17 – 1.21.11 (protocols 755 – 774),
  read in the real clients: the status ping sends the typed address from 1.17 on, the login the
  record's target from 1.17.1 on (1.17 alone logs in with the typed address). The rule in the
  code was already right; its table test now has one row per protocol.

### Added

- auth: `Connector::resolver`, the resolver of direct routes.
- entity: `Entity::framed_map`, `frame_rotation` and `frame_facing`: which map an item frame
  shows, on every version. On 26.x the tracker now keeps the framed stack's `map_id` (it kept
  only whether there is one, for the frame's box), also without the metadata store.
- ext: `Bot::framed_maps` (the frames showing a map: entity, block, facing, map id, rotation)
  and `Bot::wait_for_framed_map`; `FramedMap`.

### Fixed

- pathfinder: a `Goal::Reach` path reports `Arrived` only where the player really sees the
  block. The planner judges the end at its block's centre while the controller stops anywhere
  inside its stop tolerance; where the block was in reach only from the centre, the follower
  reported arrival out of reach. It now centres on the end block first (key taps from rest, at
  most 40 of them; the wait for rest between them, long on ice, does not count) and plans
  again only if the block is still out of sight, so a path that used to report a false
  arrival can now replan and, where the block stays out of reach, give up.
- entity: `v26_x::item_count` is 0 for entities that are not item entities (a shulker gave
  its lid state's bits there).

## 0.8.0 — 2026-12-19

Server compatibility: resource packs handled like the real client (policy, timing, an optional
real download), plugin channels, the server list ping, SRV records and map items, plus the
small open ends of 0.7.0.

Migrating from 0.7:

- `common::Inbound::ResourcePackPush` and `common::ConfigInbound::ResourcePackPush` are tuple
  variants holding a `Box<packs::ResourcePackOffer>`: read `offer.id` and `offer.required`
  instead of the old fields. `common::LoginInbound::PluginRequest` has a new `data` field: add
  it or `..` to patterns.
- `Bot::consume` returns `Err(Error::UseInterrupted)` for a use that started but was not
  finished by the server (it returned `Ok` before): handle the error where a cut meal is fine.
- Direct connections to port 25565 now follow `_minecraft._tcp` SRV records;
  `Connector::without_srv()` keeps the old behaviour. Proxied connections are unchanged.
- On 26.x the resource pack answers sent with no option set follow the vanilla client more
  closely (see Changed).

### Added

- ghast-client: `status` module, the server list ping without logging in: `status(&address,
  &connector)` / `status_with(.., &StatusOptions)` (handshake protocol, overall time-out, ping
  on / off) through the session's `Connector` (SOCKS5, remote DNS, policy). `ServerStatus`:
  version name and protocol, players with sample, description as JSON and plain text, favicon,
  `enforcesSecureChat`, `preventsChatReports`, latency, raw JSON; tolerant parsing like the
  vanilla client's. Works with no version feature. New example `status`.
- ghast-client: `GameVersion::from_protocol` and `ServerStatus::game_version` /
  `echoes_request` for version detection (what the number means behind a proxy: module docs).
- ghast-client: `packs` module, server resource packs on every version as the vanilla client's
  state machine (26.x `ServerPackManager`: several packs, removals, replacements, one reload at
  a time; 1.8 – 1.16: one pack at a time). `Client::resource_packs(ResourcePackPolicy)`
  (`DeclineAll`, `AcceptRequired` = the default, `AcceptAll`, `custom(|offer| ..)`);
  `Client::resource_pack_timing(PackTiming)`: answer / download / load delays in client ticks
  (ranges, drawn per pack), driven by the tick in play and by the clock in the 26.x
  configuration state (keep-alives answered meanwhile; packs still loading go on into play);
  default 0 = the old wire. `TickEvents::resource_packs` (offer with URL, hash, required flag,
  prompt text, decision; removal; every status sent; downloads), ghast-ext
  `Event::ResourcePack`.
- ghast-client / ghast: feature `resource-pack-download` (off by default):
  `Client::download_resource_packs(Some(PackDownload))` really fetches the packs taken, through
  the connector's SOCKS5 proxy when its policy routes the host there (remote DNS, never direct
  instead), with the vanilla headers per version, size cap, redirects and SHA-1 check;
  "downloaded" goes out when the body arrived. `PackDownload::save_to` keeps the files.
- Examples: `--packs`, `--pack-timing`, `--pack-download`; lab `resource-pack.sh` on every lab
  (26.x `require-resource-pack`, a local HTTP server that logs the request headers).
- ghast-auth: `_minecraft._tcp` SRV records (`srv` module): `Connector::connect_server` /
  `resolve_server` follow the record like the real client (port 25565 only, first record of
  the answer, typed address on any failure, `with_srv_timeout`, default 3 s); `ResolveSrv`
  hook with `Connector::with_srv_resolver` (direct routes, default `DnsSrvResolver::system`:
  a small built-in DNS client, UDP + TCP on truncation, `/etc/resolv.conf` on Unix, explicit
  servers elsewhere), `with_proxied_srv_resolver` (opt-in) and `without_srv`;
  `with_resolver` (a custom address resolver) turns the default SRV lookups off unless an SRV
  resolver is set explicitly. Proxied targets still never reach a local resolver, and a
  record that would route a proxied target directly (`localhost.`, a private address) is
  ignored. Feature `dns-over-https` (also on ghast-client and the
  facade): `DohSrvResolver`, RFC 8484 through the SOCKS5 proxy, endpoint named by the caller.
- ghast-client: map items on every version (`Interests::MAPS`, `maps` module): per map id the
  scale, lock, tracking flag, the 128 × 128 colour bytes with the server's partial patches and
  the icons, as the vanilla client keeps them; `TickContext::maps` / `TickView::maps`,
  `TickEvents::maps` (the ids that changed), `MapState::rgba` / `write_rgba` (drawn as the
  client draws them). At most `Client::max_maps` maps (default 64): the one updated longest
  ago is dropped, never a map in the main hand or the off hand, each drop counted in
  `TickEvents::maps_evicted` (the changed-ids list names only kept maps). Without the
  interest the packet stays skipped before decoding. Checked against the real clients
  (oracle `map_data.jsonl.gz`). New example `map_dump` (PPM files).
- ghast-data: `map` module, the map colours and icon type names per version (`MapPalette`),
  checked against the jar.
- ghast-inventory: `Stack::map_id`, the map a filled map shows (1.8 / 1.12 damage, 1.16.5
  `map` tag, 26.x `minecraft:map_id`).
- ghast-ext: `Bot::map`, `held_map`, `held_map_id`, `wait_for_map`.
- ghast-client: plugin channels on every version (`plugin_channel` module):
  `Client::plugin_channels` reads payloads on the listed channels only (all others stay
  skipped before decoding) into `TickEvents::plugin_messages` (at most 256 per tick, the rest
  counted in `plugin_messages_dropped`); `TickContext::send_plugin_message`;
  `Client::on_configuration_payload` answers in the 26.x configuration state and
  `Client::on_login_plugin_request` answers login plugin requests with data (1.16.5, 26.x);
  opt-in `Client::register_plugin_channels` (`minecraft:register` / `REGISTER`) with the
  server's channels in `TickContext::server_channels` (at most 128 names); a listed register,
  unregister or brand channel is read but never announced as the client's own. ghast-ext:
  `Bot::send_plugin_message`, `Event::PluginMessage`, `Error::PluginChannel`.
- ghast-client: `TickEvents::resource_packs_dropped` (pack events past 64 per tick, also in the
  26.x configuration state); a session keeps at most 64 resource packs (an offer over that is
  answered "declined"; vanilla has no cap); `PackDownload::allow_local`: local pack hosts
  (`localhost`, loopback, private, link-local, site-local, carrier-grade NAT and `0.0.0.0/8`
  addresses, also in their IPv4-mapped / IPv4-compatible IPv6 forms) are refused for the
  URL and its redirects unless allowed, and answered as a failed download (examples:
  `--pack-download-local`).
- ghast-client: `TickContext::uses_finished`, the session's count of item uses the server
  finished.
- ghast-pathfinder: `Version::warm_up()` builds the class table and the move costs before the
  first plan (otherwise a few ms inside its first tick); `Version::ALL`,
  `Version::block_state(name)` and `MemorySource`, a small in-memory world for any version.
- ghast-ext: `Block::from_name(version, name)` and `VERSIONS` (the versions of the crate's
  features). Doc examples of ghast-ext and ghast-pathfinder now run on every enabled version.

### Changed

- ghast-client: direct connections now follow SRV records like the real client: sessions,
  followed transfers and `status` connect where `_minecraft._tcp.<host>` points (port 25565)
  and send that version's handshake host (the record's target on every login, plus `_o` on
  26.4; the status ping by its protocol number). Proxied connections are unchanged unless the
  connector opts in; `Connector::without_srv()` restores the old behaviour.
- ghast-client (breaking): `common::Inbound::ResourcePackPush` and
  `common::ConfigInbound::ResourcePackPush` carry a `Box<packs::ResourcePackOffer>` (was
  `{ id, required }`); new variants `ResourcePackPop(Option<Uuid>)`.
- ghast-client (breaking): `common::LoginInbound::PluginRequest` carries the request's `data`
  (code that builds the variant or matches it without `..` needs the field).
- ghast-client: the 26.x resource pack answers with no option set now follow the vanilla
  client's `ServerPackManager` and differ from 0.7.0: every resource reload reports each pack
  it keeps "loaded" again (a second pack: "loaded" for the first one once more); a pack
  replaced by a push with the same id, or removed before it loaded, gets no final answer; a
  failed download answers "discarded" (7) for the other packs not loaded yet; a URL that is
  not `http` / `https` answers "invalid URL" (5, was accepted / declined per the policy).
  1.8 – 1.16 answer as before.
- ghast-ext: `Bot::consume` returns Ok only when the server finished the use (entity status
  9, also when the task reads it a tick late). A use that started but ended otherwise (the
  held slot or the used stack changed, a spectator switch on 26.x, a respawn) now fails with
  the new `Error::UseInterrupted` instead of Ok. AutoEat counts such a meal as a failure and
  tries again.
- ghast-plugins: AutoEat eats while a cobweb holds the player (also while it sinks through
  it) and waits while the player is in powder snow (26.x: it sinks and freezes there).

### Fixed

- ghast-client: on 26.x a respawn without KEEP_ENTITY_DATA starts the new player at full
  health and no absorption until the server's update (1.8.9 – 1.16.5 keep the old health, as
  vanilla copies the data tracker there).
- ghast-pathfinder: the follower's `Goal::Reach` arrival check judges from the standing eyes
  (a pose still sneaking after a centring tap no longer replans the same path), and from the
  live, lower eyes only where a ceiling keeps the player crouched (1.16.5, 26.x).

## 0.7.0 — 2026-12-18

Plugins: reusable parts of a bot that run next to the main task of an
`Ext` bot, and control leases through which plugins and the main task share the player's
controls. Everything plugin related sits behind the new feature `plugins` (in ghast-ext, and in
the facade, where it also brings the new crate `ghast-plugins`). It is off by default and
**experimental: the plugin API and the ready-made plugins may change in any release before
1.0**. The guide has a new chapter, "Plugins" (`docs/book/src/plugins.md`), and the facade a
`plugin_template` example to copy.

Existing code needs no changes. Without the feature, and with it but no plugin installed, every
helper sends the same packets as before, tick for tick. Visible without plugins are only the
fixes below and the new path finder switch `Config::doors`, whose default keeps today's
behaviour.

### Added

- ghast-ext (feature `plugins`): the `Plugin` trait and `Ext::plugin`. Each installed plugin
  gets its own task every session (`Plugin::run`, started before the main task and again after
  a reconnect) and may declare `interests`, `raw_packets`, the `priority` of its leases, a
  dependency `check` (`Installed::has` / `Installed::require`, `CheckError`; also before
  connecting with `Ext::check_plugins`), a read-only `after_tick` hook,
  `configuration_dialog` (26.1+) and `stop`. Every method but `name` has a default. A plugin
  whose task fails or panics is logged and stopped for the session and its controls are
  released; the main task and the other plugins go on. A task that ends with
  `Error::Disconnected` (the session ended under it, e.g. through `?`) ended normally, like
  one that returns `Ok(())`. A missing dependency or a plugin type
  installed twice ends the session at its first tick with the new `Error::Plugin`, before the
  main task runs. Plugins never keep a session open after the main task with
  `WhenDone::Disconnect`.
- ghast-ext (feature `plugins`): services and typed events. `Bot::get::<P>()` finds an
  installed plugin by type (its `pub` methods are its service); `Bot::emit` and
  `Bot::subscribe::<T>()` (`Subscription`: `recv`, `try_next`) deliver values of any
  `Clone + Send` type to every subscriber, in emit order, until the session ends.
- ghast-ext (feature `plugins`): `Notify`, `Notified`, `Changes` and `Bot::watch`. A plugin's
  service methods wake its task from any thread, and one `Notify::wait` covers "a command came,
  a watched change happened (health, inventory, held slot, window, death, respawn, game mode,
  sleep, teleport) or n ticks passed". `Notify::wait` gives `Result<Changes, Error>`:
  `Ok(Changes::NONE)` when only the ticks passed, `Err(Error::Disconnected)` once the session
  has ended, so a waiting loop ends with `?`. `Changes::HEALTH` is raised on every change of
  health or food, also when they rise. Nothing is copied per event and nothing is done per tick
  while nobody watches.
- ghast-ext: `turn_toward`, one tick of a GCD-correct turn on a `TickContext` (the step
  `Bot::look` repeats); it says when the server has the final look. For turning inside a
  plugin's own lease or a `Bot::with` closure.
- ghast-ext (feature `plugins`): control leases between the main task and the plugins:
  `Control` (`MOVE`, `LOOK`, `HANDS`, `WINDOW`), `Priority` (`LOW`, `NORMAL`, `HIGH`,
  `URGENT`), `Bot::acquire` (`Acquire`), `Lease` (`with`, `act`, `checkpoint`,
  `asked_to_yield`, `is_held`, `controls`), `Checkpoint`, `Resume`, `Bot::with_priority`,
  `Ext::yield_limit` and `Error::ControlLost`.
  - Leases arbitrate between owners only; inside one owner they nest and are granted at once.
    Waiters are served by priority, then by arrival.
  - A waiter with a higher priority asks the holder to give way at its next safe checkpoint.
    Only an `URGENT` waiter takes the controls by force, when the holder has not given way
    within `Ext::yield_limit` ticks (default 40). An owner that holds controls and waits for
    more is asked to give way by the owners that waited before it, so hold-and-wait cannot
    deadlock.
  - A hand-over releases the moved keys and buttons. Fire-and-forget calls (`set_controls`,
    `activate_item`, `select_slot`) made without a lease while another owner holds the control
    are applied once it is free (the latest value wins); values an owner set inside its own
    lease never come back later. `swing` and `left_click` are dropped while another owner
    holds the hands. Debug builds warn once when a raw `Bot::with` / `Bot::act` closure writes
    to a control another owner holds.
- ghast-ext (feature `plugins`): every helper takes the controls it uses through a lease (the
  crate docs list which), gives them to a higher-priority owner at its safe moments and then
  goes on by itself: a dig or a short helper starts over, `goto` / `follow_path` pause the
  follower and plan again from where the bot stands (a respawn during the pause fails them
  with `Error::Teleported`). An open container keeps `WINDOW` for its owner until it is
  closed; an `URGENT` owner gets it at the first tick with an empty cursor and no click in
  flight, and the owner that had it sees the window closed (`Error::NoWindow`). A helper that
  needs more controls halfway (equipping from the main inventory) first passes a safe point.
  Ticks spent waiting for a lease count toward no helper's time limit (also `fish`'s).
- ghast-ext: `Bot::stow_cursor`, which puts the cursor's stack back into the inventory (call it
  before closing a window taken from another owner, or the game drops the stack).
- ghast-plugins (new crate, experimental; facade `ghast::plugins` with the feature `plugins`):
  `AutoEat`. When hungry it takes all four controls for the few seconds it eats (a walk of
  the main task pauses and goes on afterwards), picks the food by hunger points, skips
  harmful food (`DEFAULT_DENY`), keeps golden apples for low health (`RESERVED`), restores the
  held slot and backs off after failures (`retry_after`). It asks at `Priority::HIGH` and never
  forces; at low health (`low_health`, default 10) at `Priority::URGENT`, also when the health
  falls while it waits. It asks only while the player stands on the ground, out of water and
  lava and off ladders and vines, and does not eat while a window is open unless at low health
  (then it stows the cursor, closes the window and eats). Settings `start_at`, `allow`,
  `deny`, `priority`, `urgent_priority`; service `pause`, `resume`, `is_paused`, `eat_now`,
  `is_eating`; typed events `AutoEatEvent`; the pure decision `AutoEat::decide`.
- ghast-viewer (feature `plugin`, experimental; turned on by the facade's `plugins` together
  with `viewer`): `Viewer` is a plugin. `Ext::plugin(viewer.clone())` feeds it like
  `Viewer::watch`; it takes no control of the player.
- ghast-pathfinder: `Follower::can_pause`, `pause`, `pause_released`, `resume` and
  `is_paused` hand the controls to someone else during a walk. A pause comes only when letting
  go is safe in the vanilla-exact physics; the walk resumes from where the player stands and
  keeps its bans and refused moves, and time paused counts toward no limit.
  `Follower::set_braking` / `braking` stop at the next safe moment, sneaking at edges, so a
  pause can come on a long bridge.
- ghast-pathfinder: `Config::doors` / `Config::with_doors` (default on). With it off, closed
  doors, fence gates and trapdoors are walls (open ones are still walked through), and with
  plugins a `goto` / `follow_path` that may neither dig nor place leaves the hands free.
- ghast-client: `ghast_client::hands::food_points` and `TickContext::food_points`, the hunger
  points of an item stack.
- ghast: the examples `auto_eat` (AutoEat and the viewer plugin during a `goto` walk) and
  `plugin_template` (a small plugin to copy: a lease with a checkpoint, a service method, a
  typed event, `Notify` and `Bot::watch`).

### Changed

- ghast-ext: `Ext` forwards `after_tick` and `configuration_dialog` to the installed plugins
  (no-ops without plugins).

### Fixed

- ghast-ext: `ride_jump` and `cast` / `reel_in` no longer leave the jump key or the right
  button pressed when they are cancelled halfway.

## 0.6.5 — 2026-12-17

### Added

- ghast-pathfinder: `Constraints` (`Config::with_constraints`): blocks never broken, stood on or
  placed against (by name, resolved once per version) and areas (`Area`) not dug in, not stood
  in, not built in, or to stay inside. A start on a no-step cell walks off it first; with no
  constraints the search is unchanged.
- ghast-pathfinder: goals `Goal::GetToBlock` (beside or on top of a block), `Goal::Reach` /
  `Goal::reach` (within reach with the version's crosshair ray from the eyes to the block,
  checked by the planner and again where the follower stops), `Goal::Away` (run away from
  points), `Goal::AllOf` and `Goal::Custom` (`CustomGoal`: `is_reached` and a lower-bound
  `estimate`). An empty `AnyOf` and a block walled in on all sides answer `NoPath` at once.
- ghast-client: `TickContext::dig_speed_of_state(raw, stack)`, the break progress per tick of a
  block state (standing on the ground, eyes dry), for digs planned ahead; `WorldView::state_query`
  (defaulted) answers the dig facts of a raw state.
- ghast-pathfinder follower: digs with the hotbar's best tool. Each plan prices a dig at that
  tool's real break ticks (a wooden pickaxe makes the stone way cheap, by hand the planks to
  the side win), and the follower selects the slot the tick before the dig starts, never
  during one (`FollowConfig::with_tools`, on by default). `Search::with_dig_ticks` takes break
  ticks per state for planning without a client.
- ghast-pathfinder follower: builds with the hotbar's blocks. A plan places at most as many
  blocks as the hotbar holds to build with (`Search::with_place_budget`): a held full cube
  first, then the stacks named by `FollowConfig::with_throwaway` (default
  `FollowConfig::THROWAWAY`), each selected before it is placed; out of blocks, it plans again
  without placing, and it never clicks with an item that places no block.
- ghast-client: `TickContext::v1_8_player`, `v1_12_player` and `v1_16_5_player`, the client
  player's movement state on the legacy versions (like `modern_player` on 26.x).
- ghast-client: `TickContext::air_supply`, our air from our entity data.
- ghast-pathfinder: an air limit for stretches with the head under water (`Config::air` /
  `Config::with_air`, on by default; `Search::with_air_supply`): a flooded tunnel too long to
  swim is walked round or has no path; the follower plans from the live air, and without a
  limit under water breathing or conduit power. The stretch the player is already in is
  never refused: with little or no air left it takes the way to the nearest air.
- ghast-pathfinder: `BlockSource::world_border` (defaulted; ghast-client's world view gives
  the border): the planner never enters blocks outside it (a goal beyond it gets a path to the
  border, then `NoPath`, no replans into the border), and the look-ahead and verification
  collide with it.
- ghast-pathfinder follower: in a vehicle, asleep or with a container window open it stands
  with the keys released and goes on once that ends (from where a ride left the player);
  after `FollowConfig::max_busy_ticks` (default 600) it fails with the new
  `FollowError::Busy`, which ghast-ext's `goto` reports as `Error::Timeout`.
- ghast-pathfinder: a `Config::max_fall` left at 3 follows the live player's
  `safe_fall_distance` on 26.x (`Search::with_modern_player`) and becomes 16 under slow
  falling (26.x and 1.16.5).
- ghast-client: `TickContext::hit_delay`, the ticks a held left button still waits before it
  digs on (vanilla's hit delay after a finished block or a creative dig).
- ghast-client: `TickContext::dig_snapshot` / `hands::DigSnapshot` (and a defaulted
  `WorldView::dig_snapshot`): what `dig_speed_of_state` depends on, copied for use away from
  the tick (a search reading break speeds lazily).

### Fixed

- ghast-pathfinder: `Pathfinder::start_block_in` starts a 26.x swimmer pressed against a
  ceiling from the water block below (before: `StartBlocked`), and a player against a world
  border whose edge runs through a block from the block next to it.
- ghast-pathfinder follower: the next block's dig starts no sooner after the last finish than
  a player holding the button would start it (the 5-tick hit delay; a fresh press started it
  2-3 ticks after the finish, which Grim's FastBreak flags). Instant blocks go on at once.
- ghast-pathfinder follower: every block the left button breaks counts against its two tries,
  also when the server puts it back while the follower still wants it (before, a protected
  block was dug again until the step timed out; 1.16.5 / 26.x held buttons broke it over and
  over).
- ghast-pathfinder: a step's job limit (`ControllerConfig::work_ticks`, 400) grows with its
  planned break ticks: three stone blocks dug by hand in one step no longer end as `Stuck`.
- ghast-pathfinder follower: the tool table prices a block state when the search first meets
  it instead of every state at the plan's start (1-2 ms on 1.16.5 / 26.x), and is rebuilt
  when haste, mining fatigue or the mining attributes change.
- ghast-pathfinder follower on 1.8.9, 1.12.2 and 1.16.5: speed, slowness, jump boost and the
  other movement effects of the live player go into the look-ahead, the pre-jump check and
  the verification, and switch the gap-jump table off when they change the jump (before, a
  player under Speed II or Slowness II jumped gaps into lava).
- ghast-pathfinder: places go only into blocks vanilla replaces (air, grass, ferns, dead
  bushes, vines, one snow layer, ...), no longer into torches, flowers, crops, rails or signs,
  which the server refuses.
- ghast-pathfinder follower: a dig or place the server keeps refusing (a protected region) is
  tried twice per block, then the move is avoided and the path planned again
  (`FollowStats::refused`), instead of digging the block again until the move timed out.

## 0.6.4 — 2026-12-16

### Added

- ghast-pathfinder: `FollowStats::setbacks`, `hazards` and `pushed_replans` (server setbacks,
  legs ended by the safety guard, replans after a push or a hurt).
- ghast-pathfinder follower: walking while planning (`FollowConfig::with_walk_while_planning`,
  on by default). A plan spread over several ticks no longer keeps the player standing: it
  walks the moves the search keeps expecting and the part of the path its check has passed,
  each such leg checked from the live player first, and joins the finished path without
  stopping. The next leg of a partial path and a replan after a block changed ahead are planned
  while the player walks on. `Follower::retarget` changes the goal without stopping;
  `FollowStats::standing_ticks` and `joins`.
- ghast-pathfinder: gap jumps over 4 blocks on the level and one block down (every version).
  They land only from part of the start envelope, so the jump table now keeps a window of
  starts along the axis per jump and the controller lines up inside it before jumping. The
  measurement also tries run-ups of up to 3 blocks; none lands a jump a standing start does not
  (refused by the physics: over 4 one up, over 5 at any height down to two down).
- ghast-pathfinder: diagonal gap jumps (`Config::with_diagonal_jumps`, off by default),
  landing one or two blocks to the side of the axis, measured in the physics on both sides
  and checked in all eight orientations.
- ghast-pathfinder: `FollowError::Interrupted`: a death, a respawn or a dimension change ends
  the follower's goal (it used to wait while dead and then walk on to the same coordinates,
  in another dimension too).

### Fixed

- ghast-pathfinder: a gap jump is no longer planned where a fence or wall beside the path
  reaches up into the swept space (the player stepped up onto it after the landing and the
  pre-jump check refused the jump), or where a floor under the spot the run would reach one
  tick after the jump tick keeps the player running; a jump that lands on the path's last
  block away from its centre steps to the centre instead of standing until `Stuck`.
- ghast-pathfinder follower: a move the server sets the player back on twice is avoided (no
  endless setback loop); a fall deeper than `max_fall` or lava / fire contact ends the leg at
  once; a leg in which the player was hurt is checked with a new plan before Arrived; a push or
  hurt no longer bans the move it interrupted (only a second failure does); no plans in
  mid-air; an unreachable goal in terrain larger than the node budget ends after one fruitless
  capped search instead of ten; the watch also covers diagonal side columns, jump room, drop
  columns, gap-jump cells, swims and blocks changed while a plan was made.
- ghast-pathfinder planner: no jump-up from honey; a landing whose overshoot falls into lava is
  not planned, one whose overshoot drops deep costs extra; the estimates for `Goal::Near` and
  for climbing never overestimate; `Goal::Y` and `Goal::Near` (by every chunk its sphere
  touches) count as loaded.
- ghast-pathfinder follower: plans are checked from the live player (position in the block,
  look, velocity, sprint, food) instead of a standing start, and a player with food 6 or less
  is planned without sprinting; jump-ups cost what the controller takes.
- ghast-pathfinder: a large search no longer has multi-millisecond steps when it grows or ends,
  so the follower's planning ticks stay within its time budget; its block cache is freed in
  parts too, and the follower's time budget counts the controller's own time.
- ghast-pathfinder controller: a step up under a low ceiling (into a 2-high space, or with a
  block 3 over the take-off floor) lands on the step's edge instead of jumping in place until
  Stuck; a swim step from land walks into the water instead of jumping over a small pool; on
  1.8.9 – 1.16.5 the look-ahead no longer walks through a wall the player is pressed against
  (box rebuilt from the position); settling for a gap jump no longer taps back and forth for
  ever on 1.8.9 / 1.12.2; a hungry player (food 6 or less) takes a walking gap-jump mode, and
  the simulation uses the player's food instead of 20.
- ghast-pathfinder: a player inside lava, fire, a cobweb, a berry bush, a portal block or a
  bubble column plans its way out (the start was `StartBlocked`), and the follower no longer
  stops that leg for the hazard it started in. `Goal::Near`, `Xz` and `Y` end standing on a
  floor when one is a few nodes past the first swimming or climbing node that reaches them.
  Tripwire is no hazard any more and pressure plates are no longer ignored: both are passable
  at a cost and never placed into; no step down of more than half a block onto farmland. 26.x:
  gap jumps are switched off under speed / slowness effects (the attribute's value, not its
  base). The watch of a diagonal gap jump covers the cells it sweeps.
- ghast-pathfinder: the body is kept out of hazards beside the path (a cactus, fire, a
  cobweb) on jump-ups, drops and turns: no jump-up whose head would rise into a hazard over the
  step, the jump checks and the landing steer count a hazard beside the path like fall damage,
  and the walk never gives way into one. A walk carried past a maze turn steps back instead of
  grazing the wall's corner. Swimming up, not jumping, from water onto soul sand in the same
  block. `ghast-ext`: `follow_path` retargets the follower, so it keeps walking when the
  followed entity moves.
- ghast-pathfinder: leaving a shallow lava pool walks on its floor instead of swimming up, which
  never reached a step and waited at each one until it counted as stuck: out of a 1-deep pool
  in about 60 ticks instead of about 200.
- ghast-ext: `goto` / `goto_with` fail with `Error::Teleported` (or `Error::Died` when the
  player died) when a respawn or dimension change interrupts the follower, not with
  `Error::Stuck`.
- ghast-pathfinder: planning on 26.x no longer panics when its first block lookup falls in the
  section of blocks x, y and z from -16 to -1 (that section's key was the empty cache's
  sentinel).
- ghast-pathfinder follower: `goto` or `retarget` during a gap jump, a drop deeper than a
  block and a half, a jump up or any tick in the air no longer releases the keys mid-air (a
  4-wide gap over lava ended in the lava): the move is finished and the new goal planned from
  its landing. The same for a replan after a block changed ahead.
- ghast-pathfinder follower: the plan check and the trial of a leg walked meanwhile keep to
  the per-tick time budget on 1.16.5 and 26.x (worst ticks of 25-34 ms against 5 ms; a
  simulated tick there can run the controller's look-ahead physics for milliseconds).
- ghast-pathfinder: a diagonal move whose side column holds a pressure plate or a tripwire
  costs like stepping on it (the box crosses the corner and sets it off), so the way round is
  taken where there is one.
- ghast-pathfinder follower: a planned dive into deep water deeper than `max_fall` no longer
  trips the fall guard (it released the keys mid-dive and replanned); the guard allows the
  planned drop of the move under way.
- ghast-pathfinder follower: a way out of lava or another hazard that crosses several hazard
  cells is no longer cut after a plan of more than one tick (the player stood in the lava for
  up to 100+ ticks); the way out of a portal or cobweb no longer goes through lava or fire
  beside it.
- ghast-pathfinder follower: a block change ahead while a gate, trapdoor or dig move is under
  way replans from the player instead of failing the goal with `StartBlocked`.
- ghast-pathfinder follower: legs walked while planning end on a dry floor (not swimming, on a
  ladder or under water, where the player sank while it waited); a first lava contact on the
  tick a leg is taken over still stops the leg; an idle follower frees its last large search
  (a few MB after an unreachable goal); a time budget smaller than the follower's own reserve
  no longer stops planning altogether.
- ghast-pathfinder: a gap jump or a drop into water is not planned where lava or fire lies on
  the landing's level just past it (it was read as a wall).
- ghast-pathfinder controller: every jump-up is checked in the physics from the player's state
  and then flown with the checked keys, the look held (before, the jump from a run was checked
  steering at the step but flown steering at the block before it, and a lined-up jump was not
  checked: at running speed onto a fence post it flew over the landing). A walk through water
  standing on the floor is no longer sprinted (from 1.13 the player began to swim and did not
  step up a half block at the water's edge); a turn is finished before a step up onto a block
  beside the path as high as the step after the next one.
- ghast-pathfinder controller: sprinting gap jumps need food 8 or more (at 7 the run's own
  exhaustion can stop the sprint half way), and a run whose food drops to 6 stops on the block.
  The follower plans with the same rule: at food 7 it still sprints on the ground but plans
  no gap jump that needs a sprint (it used to plan them and give up at the edge).

### Changed

- ghast-pathfinder: bottom stairs are walked up from their low side by two half step-ups (about
  5 ticks a stair) instead of being jumped (about 12).
- ghast-pathfinder: jump-ups are taken on the move: strafing toward the step while the look
  still turns, jumping as soon as the physics lands the jump on the step, and from the run a
  step early when the jump-up follows a level walk straight on (after a turn about 11.1
  instead of 13.8 ticks; a low-ceiling course runs 5.9 instead of 4.7 blocks/s).
- ghast-pathfinder planner: a jump-up is priced by the move before it (straight on from a level
  walk the jump alone, about 0.75 ticks more right after another jump-up, about 2 more after a
  turn or from rest; it was 2.75 more for all three).
- ghast-pathfinder controller: the landing steer of a drop runs about half the physics (the
  same keys).
- ghast-pathfinder planner: half steps down cost 5 ticks more and leaving the water 3.5 more
  (what the controller takes); a walked step-up no longer costs half a tick extra.

- ghast-pathfinder controller, faster paths: corners are turned strafing (no stop for the
  turn), drops are walked off without stopping at the take-off centre (about 11 instead of 26
  ticks per 1-block drop), gap jumps start from the run-up when the physics lands them, the aim
  looks past mixed walk / diagonal headings, half drops land toward the next step; the walk's
  safety look-ahead checks one candidate instead of four in the common case.

## 0.6.3 — 2026-12-13

### Added

- `TickContext::predictions_pending`: own digs / places still wait for the server's answer
  (26.x block predictions, 1.16.5 dig actions; always `false` on 1.8.9 / 1.12.2).
- ghast-pathfinder: the follower reports Arrived only after the server answered its own digs /
  places (26.x, 1.16.5; at most 2 s) and plans again when the server refused one (block back,
  player moved back).
- ghast-physics: `v1_12::first_tick_auto_jump`, the auto-jump test a new 1.12.2 client player
  runs after its first move.
- ghast-data: `place::Extra::hit_y` / `with_hit_y`, the client's `double` hit height (the 1.16.5
  bell reads it).

### Fixed

- 1.12.2: the first tick after a respawn runs vanilla's auto-jump test, so a step 0.5 – 1.2 high
  in the first move's way forces a jump in the next tick.
- A finished food (status 9) raises the movement's food at once on every version, from either
  hand, so a held sprint key starts the sprint before the server's health update; a respawn
  starts the client's food at 20 (saturation 5) as the new player does.
- 1.16.5: a bell rings by the client's `double` hit height, not the `float` cursor (a hit up to
  one float step above 0.8124 passes as in vanilla).
- 26.x: a bell click off its ring spot (top / bottom, above 0.8124, the wrong side) passes on to
  the held item instead of counting as an activation.

- `Scoreboard::sidebar` on 1.8.9 / 1.12.2 / 1.16.5 cuts the lines as those clients do: with more
  than 15 visible scores, only `15 - hidden` (`#` names) lines remain (26.x keeps 15).
- 1.16.5: a score remove that names an unknown objective removes the owner from every objective,
  as the 1.16.5 client does.

## 0.6.2 — 2026-12-12

### Added

- Legacy right clicks on everyday blocks follow the real client (oracle-proven, 0 differences):
  1.12.2 cake (the hunger decides) and cauldrons (the held item); 1.16.5 cake, cauldrons, bells,
  sweet berry bushes, flower pots, redstone ore, beehives, lecterns, respawn anchors,
  composters, pumpkins with shears and lit TNT; the 1.16.5 placement result of doors, beds,
  rails, trapdoors, fence gates, torches, signs, banners, skulls, levers, buttons, tripwire
  hooks, ladders, repeaters, comparators, pressure plates and redstone; 1.16.5 wooden doors,
  trapdoors and fence gates toggle at once. New `place::Extra` (the food level, the yaw) and
  `right_click_with` in `ghast_data::v1_12::place` / `v1_16_5::place`. The 1.12.2 / 1.16.5
  place goldens gain 1,000 focused cases each (random food level). What stays with the server
  is listed in the ghast-client README.
- 1.8.9 / 1.12.2 right clicks on horses are decided on the client: with an empty hand or an
  item the horse does not read, an adult without a rider takes the player and the look snaps to
  the horse's (`putPlayerOnBack`), an untamed horse answers an item with its angry sound, a tamed
  adult opens its inventory to a sneaking player (oracle: 12 / 10 new `mob_horse_*` cases).
- 26.x: boarding a horse, donkey, mule, skeleton / zombie horse or camel snaps the player's look
  to the mount's view (`AbstractHorse.addPassenger`), also on later passenger lists that name the
  player. New `boarding_look` in `ghast_entity::v26_x`, new field `BlockHit::inside`. Oracle: 5
  new `board_snap_*` mount cases per 26.x version.
- ghast-ext: `Ext::raw_packet_ids` (the behaviour's `raw_packets` without a wrapper); each copy
  reaches the `events()` subscribers as the new `Event::Raw`. ghast-client re-exports `bytes`.
- ghast-ext: new `Error::NotHungry` (`consume` of food at a full food bar, survival /
  adventure) and `Error::NoBlock` (`open_container` on a block the client still has as air
  after waiting 20 ticks for it). New lab tool `click_probe` (26.x clicks, deposits, in-place
  placements).
- Pathfinder: the follower replans when a block on the next 12 steps changes so that a move
  into or out of its step no longer holds (a wall filled into the way, a gate shut ahead),
  before running into it. New `Follower::stats` (`FollowStats`: plans, replans, expanded nodes,
  planning ticks, steps) and `Pathfinder::start_block_in`; ghast-ext `Bot::goto_follower`
  hands the follower back (the failure reason `StartBlocked` / `StartUnknown` / `NoPath` that
  `goto` reports as `Error::NoPath`, and the stats).
- Pathfinder: a goal in unloaded terrain ends the search at the edge of the loaded terrain on
  the cheapest way out (about 2,500 instead of 110,000 nodes at view distance 10), so long
  trips no longer stand still for seconds at every partial replan.

- ghast-ext: `Bot::drop_held`, `Bot::right_click`, `Bot::fill_bucket`, `Bot::move_items` /
  `Bot::put_item` (new errors `NotEnough`, `SlotTaken`, `CursorHeld`), `DigOptions::from_inventory`,
  and the server's clock `Bot::server_time` / `wait_server_ticks` / `server_silent_for`.
- ghast-client: `TickContext::server_game_time`, `Client::click_settle_ticks` (the 26.x click
  settle, default unchanged), `TeleportEvent::kind` (`TeleportKind`: spawn, respawn, dismount,
  correction, other; dismount and correction are documented heuristics; the opt-in
  `Client::correction_history` also matches the last 16 sent positions) and the opt-in
  `Client::silent_budget` (release the movement keys after N blocks without a word from the
  server; the 1.5 s `silent_hold` is unchanged).
- 26.x menus: `click_button` on the enchanting table (with the client's cost, lapis and level
  check, now also on 1.8.9 – 1.16.5, which send `enchant_item`), the stonecutter, the lectern
  and the loom; `trade_offers()` (with components and villager xp) and `anvil_cost()`;
  `creative_menu_click` whenever the creative screen is open, and `creative_set_slot_modern` /
  `TickContext::creative_set_slot`, which keep the bot's own slot equal to the server's (new
  `ClickError::NotCreative`); `place_recipe_modern` / `TickContext::place_recipe`
  (`Outgoing::PlaceRecipe`). New lab tool `screen_probe`.
- `WorldView` typed reads on every version: `border`, `biome_at` / `biome_name`,
  `block_entity_at`, `block_light` / `sky_light` (biomes, block entities and light follow
  `Client::world_config`; 1.16.5 `biome_at` is `None`, 26.x keeps no light). ghast-world
  `Registries::biome_names` and `World::biome_name`, shared between the worlds of a process.
- `Interests::SCOREBOARD` and `TickContext` / `TickView::scoreboard()` (`ghast_client::scoreboard`:
  objectives, scores, display slots, `sidebar`) on every version; without the flag the packets
  are dropped before decoding.
- Translatable messages: `ChatMessage::plain_with` renders through a caller's language table
  as the vanilla client formats it, `ChatMessage::translation` gives the key and arguments;
  `ghast_client::lang` (`Translate`, `parse_lang`, `parse_language_json`). No language file is
  shipped.
- 1.16.5 and 26.x: the server's look-at turn (`face_player`, `tp ... facing`) is followed as the
  vanilla client does (the next movement packet carries the turn). New
  `ghast_physics::rotation::look_at`, `Inbound::FaceAt`, `Capabilities::look_at_float_horizontal`.
- `Interests::ENTITY_EQUIPMENT`: other entities' equipment and status effects on every version
  (off by default; the `ENTITIES` doc no longer claims them).
- 26.x: `TickContext::tick_rate` (`TickRate`) and `TickEvents::tick_rate_changed` (`/tick rate`,
  freeze, step); the world's game time stands still while frozen, and the entity tracker ticks
  only players and what carries them.
- ghast-entity: `Entity::is_baby` and `Entity::custom_name_text` on every version; per-version
  `is_baby`, `frame_item`, `meta::FRAME_ITEM` / `FRAME_ROTATION`.
- 1.8.9 / 1.12.2 right clicks with items on the horse family (foods, armour, saddles, chests,
  leads, spawn eggs, name tags; 1.12 donkeys, mules, llamas, undead horses) are decided on the
  client. Oracle: 22 / 32 new cases.
- `ghast_physics::modern::riptide_in` (the riptide launch among entities).

### Fixed

- ghast-pathfinder: code that runs path simulations compiles several times faster in optimised
  builds (the simulation no longer compiles the controller for every pair of body and path
  version, of which only the equal pairs run).
- 26.x clicks: a click settles as `ClickOutcome::Rejected` (ghast-ext `Error::ClickRejected`)
  only when a server update contradicts its prediction (another cursor stack, or a slot it
  changed or clicked holding another item or more of it), no longer for the menu's own updates
  (a new crafting / smithing / anvil result, a furnace burning its fuel, a hopper, fewer of a
  stack). The live 26.1 menu session: 11 rejections -> 0; vanilla 26.4 lab: crafting, furnace
  and smithing deposits 0 rejected, a spectator's click still rejected.
- ghast-ext: a new `events()` subscription reports entities spawning in its first tick;
  `Bot::place` counts a block that merges into the clicked one (slab on slab, candles, sea
  pickles, snow layers, turtle eggs) as placed; `dismount` holds sneak 10 s (was 3 s) before
  `Timeout`; docs of `Inventory::armor` (head first) against `player(36..=39)` (feet first).

- Pathfinder: gap jumps are measured from a grid of 7,245 starts with the swept body widened
  by 1/64 along the axis and in height, so the pre-jump check no longer refuses a jump the
  planner offered (a slide after the landing could touch the block behind it). New
  `SimReport::jump_refusals`. Over the 30,000-terrain sweep: 0 refusals on all seven versions.
- Pathfinder 1.8 – 1.16: the look-ahead and the pre-jump check carry the client's sprint
  double-tap timer and last movement input (tracked from the controller's own keys).
- Pathfinder: a player inside a closed fence gate's cell beside its bar plans from the
  neighbour its box reaches into instead of failing with `StartBlocked`; a `Goal::Block` high in
  the air walks under it before `NoPath`, as documented; a half step counts as reached only
  with 0.1 of the box over it (a sliver let the next turn carry the box back off, stuck beside
  a one-block wall: all 13 failures of the long sweep on 1.16.5 / 26.1 now arrive).

- Respawns on 1.8.9 / 1.12.2 keep what vanilla's new client player copies (the entity data: the
  sprint flag without its speed modifier, sent again; a glide; the absorption), and the new
  player's hunger is the default 20 until the server's health update (also 1.16.5, which now
  keeps swimming, the glide and the absorption too). A 1.12.2 respawn ticks in its own tick when
  the column at (8, 8) is loaded (the new player is spawned at the client's default spawn).
  Oracle: 6 / 7 / 2 new respawn cases in the 1.8.9 / 1.12.2 / 1.16.5 attack golden.
- 1.16.5 / 26.x right clicks write `insideBlock` from the pick's own flag (the ray's first test
  point inside the outline) instead of guessing it from the hit distance, which marked hits
  0.0046 – 0.0051 blocks ahead of the eyes as inside.

- 26.x entity tracker: camels and camel husks seat their passengers at their body anchor, which
  follows the sit / stand animation (`Camel.getPassengerAttachmentPoint`); the tracker reads the
  game time from `set_time` (one up per tick) and the camels' `LAST_POSE_CHANGE_TICK`, also with
  metadata tracking off. Camels' head and body turn (`CamelBodyRotationControl`,
  `clampHeadRotationToBody`) and a horse-family vehicle's boarding snap (`yHeadRotO` / `xRotO`)
  are modelled. Oracle: 8 new `entity_tracking` cases per 26.x version with a running game time;
  riders now match the real client in every entity-tick on 26.1 – 26.4.
- 26.x: a shulker box lid opening into the boat or mount the player controls moves it
  (`Entity.move(SHULKER_BOX, ..)`: collisions, flags, the move kept for its next tick's block
  effects; the rider follows at the vehicle's next tick) instead of ending the tick as
  `piston_uncertain`. New `ghast_physics::modern::piston::OwnVehicle` and
  `Pistons::push_own_vehicle`. Oracle cases: a controlled horse pushed in the open and against a
  wall, a boat against a wall (`pistons.jsonl.gz`, 26.1 – 26.4, 0 differences).
- 26.x: a shulker box the server replaces while its lid moves loses its lid even when it is put
  back before the next tick (vanilla makes a new, closed block entity); the check runs only
  while something moves (`Pistons::drop_replaced_lids`). Oracle cases `lid_replaced_restored`,
  `lid_replaced_recoloured`.
- 26.x pistons: a huge mushroom block moved next to one of its kind above or below it now hides
  that face (`up` / `down`); the client model changed the `east` side instead. Oracle case
  `shape_update_mushroom`.
- 1.16.5 respawn: the new client player keeps the old one's sprint flag, pose and sent sneak /
  sprint states (`onPlayerRespawn` copies the entity data), and with `copyMetadata` its speed
  attribute, modifiers included. A respawn while sprinting or sneaking no longer sends a second
  `start_sprinting` / `start_sneaking`. Oracle: 7 `respawn_*` cases in `attacks.jsonl.gz`.
- 1.8 entity tracker: a dismount puts only riders that are not living (end crystals, boats,
  minecarts) on top of the vehicle, at its current height; living riders stay where they are,
  as on the vanilla client. Before, no rider was ever moved. Oracle: 20 new 1.8.9 `interp` cases.
- 1.8 entity tracker: with the client view on, an ageable mob takes its baby or adult size in
  the client tick after its age changes (`PassiveEntity.tickMovement`), so the crosshair of that
  tick still sees the old box. Oracle cases `age_resize_cow`, `age_resize_pig`.
- 1.16.5 entity tracker: a walking strider's passengers bob with its walk (the limb animation
  in `getMountedHeightOffset`). Oracle: 15 new 1.16.5 `interp` cases with striders.
- 26.x riptide: the spin touching other entities follows the real client
  (`LivingEntity.checkAutoSpinAttack`): a living entity in the swept box ends the spin counter
  and scales the motion by -0.2; while any entity is there a wall no longer ends the counter.
  New `ghast_physics::modern::OtherEntity` and `Surroundings::others` / `with_others`; with
  entity tracking the 26.x client collects them only while the counter runs. Oracle: 9 cases and
  10 fuzz cases with entities appended to `riptide.jsonl.gz` (26.1 – 26.4, 0 differences, also
  through the engine).
- 1.12.2 and 1.16.5: a shulker box the server replaces while its lid moves loses its lid even
  when it is put back before the next tick, as on 26.x (new `Pistons::drop_replaced_lids` in
  `ghast_physics::v1_12` / `v1_16_5`, run after block updates only while something moves). Oracle
  cases `shulker_box_replaced_restored`, `shulker_box_open_replaced_restored`.

- 26.x entity tracker: boats and rafts seat their passengers at the boat's own ride height
  (0.375 lower than before in a boat; chest boats 0.15 ahead; two passengers 0.2 ahead / 0.6
  behind, an animal 0.2 further ahead) and turn them as vanilla does; minecarts seat villagers
  and wandering traders on their origin. This also moves other players in boats. Oracle: 8 new
  `entity_tracking` vehicle cases per 26.x version.
- ghast-ext: helpers fail with `Error::Died` while the player is dead (after a login while dead
  they waited forever); without `auto_respawn` a warning is logged once per death.
- A legacy (1.8.9 / 1.12.2 / 1.16.5) cake bite raises the client's food at once, so a held
  sprint starts in the click tick. A 26.x respawn starts the new player at food 20 until the
  server's health update.
- The 26.x riptide ground launch collides with entities over the player (boats, rafts,
  shulkers). Boarding a 26.x llama or trader llama snaps the look like the other horse-family
  mounts.

## 0.6.1 — 2026-12-11

### Fixed

- 26.x entity tracker, riders: a living passenger of a chicken or a horse-family mob (horses,
  donkeys, mules, llamas, camels) turns its body with the vehicle (`positionRider`); slimes,
  magma cubes and sulfur cubes seat their passengers at `height - 0.015625 * size * scale`;
  every passenger a `set_passengers` mounts stands up (`setPose(STANDING)`, new dimensions); a
  horse-family vehicle turns a new passenger to its view (`AbstractHorse.addPassenger`). Rider
  entity-ticks that differ from the real client: 26.1 718 -> 224, 26.2 608 -> 268, 26.3 926 ->
  330, 26.4 636 -> 30; what is left is camel seats (pose animation) and their passengers.
- 1.8.9 / 1.12.2 / 1.16.5 client view (`with_client_motion`): riders of mob vehicles are seated
  (`updatePassengerPosition`: the vehicle's `getMountedHeightOffset` from its current height,
  per type: spiders, chickens, llamas, horses, donkeys, mules, skeleton horses, hoglins,
  ravagers, piglins, striders; the passenger's `getHeightOffset`, now also 1.12.2 skeletons and
  animals); 1.16.5 left them unseated, 1.8.9 / 1.12.2 used the type's registered height (none
  for mobs) and skipped horses. A chain of riders is seated from the root down (1.8.9 / 1.12.2
  went in hash order), and a 1.8.9 / 1.12.2 player riding a pig keeps its rotation through its
  tick (`PlayerEntity.tickRiding`). The 1.8.9 / 1.12.2 seat pass is gated on the riders count
  instead of a scan of every entity each tick. New oracle cases: 30 mob vehicle cases appended to
  each legacy `interp` golden, 0 diffs. Not modelled: a chicken's or llama's rider sits a little
  ahead along its body yaw, a rearing horse's moves, a walking strider's bobs.
- Pathfinder follower: the runs that ended `Stuck` / `OffPath` on rough terrain (247 of
  210,000 in a 30,000-terrain sweep on all seven versions) now arrive. The straight-run aim no
  longer spans two half drops or starts far off the axis, a half drop onto a slab is steered
  to land in its column, a walk does not drift onto a higher neighbour while turning, the
  controller goes back to a step it slid back onto, a walking gap-jump run no longer starts
  inside the double-tap window (it sprinted and overshot), a refused jump tries the other
  modes and a resettled start, and lining up for a drop turns before it walks. New ignored
  test `sweep_random_terrain`; `follower_regression_terrain` keeps one seed per cause.
- 26.x: `TickContext::attack` with a spear (any `piercing_weapon` / `minimum_attack_charge`
  stack) in the main hand sent an attack packet; it now does what the attack key does: nothing
  below the charge, else the `STAB` action. `attack_slows` / `press_slows` say no for it.
- 26.x: boarding a boat the client has already ticked now starts the ride from that tick's
  boat status (`Boat::set_watched_status`, as the physics replays do); only a boat spawned in
  the boarding's own tick starts without one.
- 26.x movement recordings (`Client::record`) now carry the teleport replies the client sent
  (`ghast_reply`: 26.1 / 26.2 the accept and the position, 26.3+ the accept with the pose), so
  a replay comparison no longer shows vanilla's reply as an extra packet.
- 1.16.5: a passenger of a living mount or a minecart picks its crosshair with the head yaw
  the last tick left (`ClientPlayerEntity.getYaw` of a passenger), not with this tick's turn;
  in a boat every turn sets the head yaw, so nothing changes there.
- 26.x: an `attack_knockback` attribute the server syncs for the player now counts as the
  client's knockback (the attack's slow-down, `attack_slows`), as in `LivingEntity.getKnockback`
  on the client; vanilla servers never sync it, so nothing changes against them.
- 1.12.2 / 1.16.5: a dig the attack button stops (released, or turned off the block) now resets
  the attack strength ticker like vanilla's `cancelBlockBreaking`, so a hit right after it is
  weak. New oracle cases `digstop_*` in the 1.12.2 / 1.16.5 `attacks` goldens.
- 26.x: moving blocks next to chorus plants update their connections like vanilla (end stone
  pushed under a plant connects it), and moves next to chests no longer count as unmodelled
  (`piston_uncertain`); new oracle cases `shape_update_chest_neighbours` / `shape_update_chorus`.
- 26.x: a shulker whose scale attribute changed pushes the entities around it with its box of the
  old scale in that tick (vanilla rebuilds the box only at the end of the shulker's tick).
- 1.12.2: a boat standing in a cobweb is in the web from its own tick, so the first piston push
  is slowed (`BoatEntity.tick` checks its block contacts); new oracle cases
  `piston_entity_web_parked_boat` / `piston_entity_web_boat`.
- 26.x: a shulker box lid that opens into the boat (or controlled mount) the player drives now
  flags the tick `piston_uncertain` instead of leaving the vehicle unmoved without a flag.
- Respawn: on 26.x a respawn without the keep-attributes flag keeps the attributes' base values
  and drops their modifiers (the attack speed and knockback were kept whole, the movement,
  mining and reach attributes reset to the defaults); 1.16.5 keeps them all with the packet's
  `copyMetadata`, else the attack speed starts from the default like on 1.12.2.
- Spectators: on 26.x `TickContext::attack` now spectates the entity like the attack key; on
  1.12.2 / 1.16.5 a spectator's attack no longer resets the attack strength ticker.
- Cargo.lock: off the yanked serde 1.0.229 and pin-project-lite 0.2.17 (now 1.0.230 / 0.2.19;
  MSRV 1.89 unchanged).

### Added

- Lab: more live runs on the vanilla 26.4 server (dimension tour, a SOCKS5 join, `/transfer`,
  the riding helpers, the HUD; all pass, 0 movement complaints) and `lab/socks5-proxy.py`, a
  minimal local SOCKS5 proxy with username / password for proxy joins.
- `ghast_physics::v1_12::boat_tick_in_web`, `ghast_physics::modern::Pistons::lid_reaches`,
  `ghast_entity::v1_12::Tracker::client_in_web` and the capability
  `Capabilities::respawn_keeps_attribute_bases`.
- Oracle: 1.16.5 case `ride_minecart_turn_click` (a passenger turns and clicks in one tick:
  the crosshair uses the last tick's head yaw).

### Performance

- The plain engine tick keeps the cost of this release's fixes off its path: the 1.12.2 boat
  cobweb hand-off runs out of line, and the head yaw for the pick is kept only on the versions
  that pick with it (1.8, 1.16.5 passengers). 1.8.9, 1.12.2 and 26.x are at or below 0.6.0;
  1.16.5 pays the passenger check on ticks with a button down.

## 0.6.0 — 2026-12-10

Minecraft 26.4 (protocol 778) in every layer, from the packets to the path finder, verified
against the 26.4 client jar like 26.3 and on by default (feature `v26_4` in every crate that
has `v26_3`). The physics replays 21.2 M fuzzed ticks of the 26.4 client at 0 diffs, the click
and engine replays run against the 26.4 goldens at 0 diffs, and the lab runs were on the
vanilla 26.4 server (no anticheat build supports 26.4 yet). Every 1.8.9 – 26.3 golden and
fuzz replay still passes unchanged; the few fixes found on the way that also apply to older
versions are listed under Fixed.

### Added: Minecraft 26.4

- `ghast_protocol::v26_4` (feature `v26_4`): protocol 778 (Minecraft 26.4),
  generated from the reviewed delta `codegen/protocol/delta/778.json` over 26.3 (new login
  packets, commands as a common packet with registry-based argument types, `add_entity_motion`,
  changed spawn info, explosion, position sync, stepped moves, transfer properties, particle
  options and item components); packet ids match the 26.4 server report, and real bytes of a
  vanilla 26.4 server (offline and online mode) decode and re-encode byte-identically.
- The 26.4 login: `ghast_auth::key_exchange` (the X25519 key exchange that replaced the RSA
  encryption request: per-direction AES keys and IVs, the integrity signature and the
  session-server join digest, bit-identical to the vanilla client); `ghast_protocol::login`
  (where `apply_options` / `options_applied` and `login_finished` / `login_acknowledged` switch
  encryption and compression, and the handshake host properties); `Cfb8Encryptor::with_iv`,
  `Cfb8Decryptor::with_iv`, `FrameDecoder::enable_encryption_with_iv` and
  `FrameEncoder::enable_encryption_with_iv`.
- `ghast_protocol::types::chunk::v778`: 26.4 chunk sections, whose biome containers hold one
  biome per block (16³ entries, indirect palettes up to 8 bits stored with exactly that many
  bits); `BiomeContainer` also reads the sections of 26.4's `chunks_biomes`.
- `ghast_data::v26_4` (feature `v26_4`): the Minecraft 26.4 data set (1,311
  blocks, 37,840 states, 1,686 items, 163 entities), generated from the 26.4 jar's oracle dumps
  like 26.3; the 25 new blocks, 3 non-block items and 2 entities take reviewed display fields
  (`codegen/data/src/v26_4.rs`, checked against the jar).
- `ghast_world::v26_4` (feature `v26_4`): the 26.1 world source over the 26.4
  data and packets. Sections keep one biome per block (`BLOCK_BIOMES`, `BIOME_CELLS`; chosen
  per version at compile time) and `biome_at` reads the block's own entry, since 26.4 resolves
  the biome zoom on the server and sends no hashed seed. Checked on two captures of a vanilla
  26.4 server: 9,226 block and 4,024 biome positions confirmed by the live server.
- The biome climate table has 26.4's `ice_caves`; `tests/golden/26.4/biome_climate.jsonl.gz`
  replays.
- `ghast_entity::v26_4` (feature `v26_4`): the modern tracker on 26.4 —
  frostbite and ice ball, the weighted stepped interpolation, `startImmediately`, the position
  sync's head rotation, `add_entity_motion`, 26.4's rounded `Mth.sin` / `Mth.cos` for shulker
  boxes and seats, armor stand spawn rotation, item frame codec base. The 26.4 entity tracking
  and entity box goldens replay at 0 diffs.
- The oracle runs Minecraft 26.4 (`MC=26.4 oracle/run.sh`), and `tests/golden/26.4/` holds the
  full 26.3 set made on the 26.4 jar, the X25519 login vectors, and new 26.4 cases: brittle ice,
  ice bricks, icicles and ice crystals, the Freezing effect, mixed water and lava currents, the
  jump out of a liquid, fall distance in liquids and berry bushes, and ice balls. The window
  click vectors open the 26.4 jukebox menu (a case's `menu` is now the `minecraft:menu`
  registry id on every 26.x version), and the cooldown vectors right-click an entity with a
  stack on cooldown (the 26.4 `MultiPlayerGameMode.interact` gate).
- `ghast_physics::modern::V26_4` (feature `v26_4`, on by default): the 26.3 rules over the
  26.4 tables plus the 26.4 changes: the rounded, odd / even `Mth.sin` / `Mth.cos` with its own
  table (`Rules::sin`, `Rules::cos`), liquid trackers with summed currents and one minimum
  push, the fall distance updated in `applyEffectsFromBlocks` (liquid multipliers,
  `#fall_damage_resetting` blocks on the feet path, for every entity), the eyes-in-water tests
  of this tick, the gated jump out of a liquid and the any-liquid jump, explosions as
  `add_entity_motion` (`PlayerState::add_entity_motion`), boosts that stop at a boost time of
  0, the nearest direction from negative infinity, the bobber's and lava orb's synchronized
  random (`Drop::with_uuid_lsb`, `Drop::set_game_time`), an orb dropping a removed player it
  follows, the lowest liquid drag for a flying mount, the ice ball, and the 26.4 piston
  tables and crosshair (`pick::v26_4`). Helpers outside the tick that turn by the sine table
  have rule-set variants (`PlayerState::apply_teleport_in`, `Boat::position_passenger_in`,
  `Mount::position_passenger_in`, `Mount::set_boost_time_in`, `launch::shoot_in`,
  `launch::drop_velocity_in`, `launch::drop_velocity_random_in`). Every committed 26.4 golden
  the physics replays is 0 diffs, and so are the 26.4 fuzz caches (19.6 M movement ticks,
  1.3 M projectile / fishing entity ticks); the 26.1 – 26.3 and older replays are unchanged.
  `v26_4` is in ghast-physics' default features.
- `ghast-inventory` 26.4 (feature `v26_4`; `Version::V26_4`): the 26.4 item
  and menu tables, the `dispense_behavior` component, the optional consumable / equippable
  sounds and `tooltip_display.split_lines` in the click hashes, and the new `jukebox` menu (a
  3-row chest menu; modern menus are now recognised by registry name, since 26.4 moved every
  menu id after 7). The 26.4 click goldens (26,053 clicks with the jukebox, 1,000 creative
  cases; two 33,000-case cache runs: 512,168 more clicks) replay byte-identically and all 4,000
  hashed stacks are exact.
- Minecraft 26.4 in the client: `GameVersion::V26_4` (protocol 778, feature `v26_4` through
  `ghast-client`, the `ghast` facade, `ghast-ext`, `ghast-viewer` and `ghast-pathfinder`'s
  client; `"26.4"` / `"778"` parse). `v26_4` is now in the default features of every crate
  that has `v26_3` there. The 26.4 login as the vanilla client runs it: the X25519 key
  exchange (with the session-server join in online mode), `apply_options` / `login_finished`
  switching encryption and compression around `options_applied` / `login_acknowledged`, and
  the empty `minecraft:mod_list` after the brand (new `LoginInbound` variants `KeyExchange`,
  `SetupCompression`, `ApplyOptions`, `Finished`, `ConnectionSwitch`, `ClientError::Protocol`).
  `Client::host_properties` puts properties into the handshake host (`host?_id=…`), and a
  followed transfer carries the transfer packet's properties to the next handshake. Explosions
  push through `add_entity_motion` (`Inbound::AddVelocity`, also the ridden vehicle's motion),
  the player-action ids follow 26.4's `CANCEL_USE_ITEM` shift, the 26.4 command argument types
  are read for signing, a right click on an entity with a cooling item passes
  (`Capabilities::entity_use_cooldown_gate`), and the 26.4 sine table is used for teleport
  deltas, mount boosts, passenger positions and throw predictions. An orb in lava jumps with
  26.4's synchronized random. The 26.4 engine replays (joins, teleports, held digs, cooldowns,
  attacks, entity clicks, places, HUD, sleep, pistons, boats, minecarts, mounts, elytra,
  riptide, entities, explosions, the dialog session) run against the 26.4 goldens at 0 diffs.
- `ghast-pathfinder` plans and follows on 26.4 (`Version::V26_4`, feature `v26_4` now also
  forwards to ghast-data and ghast-physics; `Version::from_game` maps `GameVersion::V26_4`):
  the gap-jump table and the move costs are measured on the `V26_4` rules (the jump table
  differs from 26.3's only in the last bit of three fall distances; the 26.1–26.3 tables are
  unchanged), every 26.3 block state keeps its class, brittle ice is never planned as a floor
  and an icicle is avoided like pointed dripstone. Every pathfinder test that runs on 26.3
  runs on 26.4, and the ignored random-terrain fuzz test now draws from every enabled version
  (it covered only 1.8.9 – 26.1 before, so 26.2 – 26.4 were never fuzzed).
- `ghast-ext` helper tests on 26.4: the fake server of `tests/versions.rs` speaks the 26.4
  login (compression switched around `login_acknowledged`, the brand and the empty mod list)
  and replays a captured vanilla 26.4 configuration, so every helper scenario (34) runs on
  26.4 too (238 version tests on 7 versions); the item and block lookups read 26.4's own
  tables.
- A vanilla 26.4 lab (`lab/start.sh 26.4`): Mojang's 26.4 server, sha256-pinned, on
  `127.0.0.1:25638` with the usual pad, without plugins or anticheat; the lab scripts take
  `26.4` (or `LAB_VER=26.4`) except the Paper-only proxy and online-mode sets, and
  `alerts.sh --count` counts the vanilla server's "moved wrongly / too quickly" lines there.
  Checked on it: the movement course (final pose equal to the server's bit for bit) and the
  path finding course (0 failed legs, 0 setbacks), 0 movement complaints.
- README, mdBook and crate READMEs list 26.4 (oracle-verified, lab-tested on vanilla).

### Fixed

- Every modern entity tracker (26.1 – 26.4): an empty item entity riding a vehicle is
  discarded in its ride tick, a cube mob's baby flag refreshes its dimensions, and `Mth.floor`
  of a position below `i32::MIN` no longer panics in debug builds.
- The client on every 26.x version: an allay handing its item to an empty hand is predicted,
  the eye of ender's and the brush's uses in the air follow vanilla, and an explosion's push
  skips the finite check of a set motion as vanilla does.
- `ghast-pathfinder`, every version: the landing control of drops and jumps no longer steps up
  onto a higher neighbour (a slab beside a planned 3-block drop) and so never lands with fall
  damage the plan did not drop into; about 1 rough terrain in 1,700 fell 3.35 blocks before
  (12 of 21,000 fuzz runs on 1.8.9, 1.12.2 and 26.1 – 26.4, now 0).

### Performance

- `ghast-physics`: the 65536-entry sine table (and 26.4's) is built by the compiler instead of
  lazily on the heap: a sine or cosine is a plain load without the one-time-init check, the
  table no longer costs 65536 `sin` calls and 256 KiB of heap per process, and its read-only
  pages are shared between bot processes (the executable grows by 256 KiB per table). The
  entries are bit-identical (the JDK table hash test). The plain engine tick runs 19 – 33
  instructions less on every version.
- Adding 26.4 no longer costs the older versions anything on the plain tick: the 26.x
  entity-click effect that hands over an item stays 4 bytes (it is copied twice per tick in the
  crosshair's entity hit), the player's liquid-touch flag is written back only by 26.4, and its
  per-tick default costs no extra store.

## 0.5.11 — 2026-12-09

### Added

- Shulker box lids on 1.12.2, 1.16.5 and 26.x (a box collided as a closed cube before): the
  block event (type 1, the viewer count) opens or closes the lid of the client's block entity,
  every block-entity tick moves it by 0.1, and while it is out its block collides as the block
  entity's box (the cube stretched along the facing by half the progress; on 1.12.2 one box in
  place of the cube; no suffocation). The moving lid pushes the entities in its way
  (`Entity.move(SHULKER_BOX)`, no piston budget): on 1.12.2 / 1.16.5 by the overlap while it
  opens or closes, on 26.x only while it opens, by the part of its box the step swept (a whole
  block past the half-block lid). The lids live next to the moving blocks (`v1_12::Pistons`,
  `v1_16_5::Pistons`, `modern::piston::{v26_1, v26_2, v26_3}::Pistons`: new `Pistons::lids`,
  `ShulkerLid`); the client sim feeds them from the
  block-action packets it already passes there, and the plain tick runs while no lid is out. A
  box already open when its chunk arrives is closed, as on the vanilla client. Oracle goldens
  `shulker_boxes.jsonl.gz` (1.12.2 86 cases; 1.16.5 85, 84 differed before; 26.x 94 per
  version, 93 differed): 0 differences in the physics replays and through the engine.
- Opening shulkers move the player on 1.12.2, 1.16.5 and 26.x: at the end of the shulker's
  client tick the shell's growth moves the player in the part of the box it grew into
  (`v1_12::push_by_opening_shulker`, `v1_16_5::push_by_opening_shulker`,
  `modern::push_by_opening_shulker` with `modern::ShulkerOpening`;
  `ghast_entity::v1_16_5::Tracker::client_shulker_opening`,
  `ghast_entity::v26_1::{shulker_opening, shulker_box_before_tick, shulker_opens}`), on 26.x
  scaled by the shulker's `scale` attribute (at most 3). On 26.3 a tick with a shulker about to
  open near the player sends the movement after the entities' pushes, as vanilla
  (`modern::tick_in_deferred`, `modern::send_after_entities`, `LoadGate::step_in_deferred`). A
  shulker's own crowding push now uses its box from before its tick, as in vanilla (the shell
  grows after the push), and the 1.12.2 sim grows the shulker's box from its peek entity data
  (it used the closed shell). Oracle goldens
  `shulker_mobs.jsonl.gz` (1.12.2 and 1.16.5 34 cases each: every attached face, peek 0 / 30 /
  100, 14 and 19 differed before; 26.x 45 per version, scales 0.5 to 4, 30 differed): 0
  differences in the physics replays and through the engine, except one 26.x case the engine
  replay leaves out (see Known limitations).
- `TickContext::mount_jump` (and `common::MountJump`, re-exported as `ghast::MountJump`): while
  riding a living mount, on every version, the jump bar the jump key charged, the client's jump
  counter (negative for the 10 ticks after a release) and on 26.x a camel's or nautilus's dash
  cooldown; `None` on foot, in a boat or a minecart. It reads the state the client already
  keeps: nothing new runs on a tick. The engine replays of the mount goldens on 1.8.9, 1.12.2,
  1.16.5 and 26.x check that every riding jump sent carries the bar it reports (1.8.9 86
  releases, 1.12.2 272, 1.16.5 50, 26.x horses 189, camels 7, nautili 13). `ghast-ext`'s
  `ride_jump` still returns its estimate from the ticks held (on a pig the bar stays 0 while the
  helper reports what it held) and its docs point at the getter.
- `Stack::attack` on 26.x: the stack's `attribute_modifiers` patch or the item's default
  (`ghast_data::v26_1` / `v26_2` / `v26_3::item_attack`, generated from the new oracle golden
  `tests/golden/26.{1,2,3}/item_attacks.jsonl.gz`); `ghast_inventory::modern::attack_range`,
  `minimum_attack_charge`, `piercing_weapon` (with `modern::AttackRange`). Checked for every
  item and 11 patched stacks per version. `None` for several modifiers on one attack
  attribute, a multiplying modifier or a value the attribute clamps; enchantment attribute
  effects are not read.
- `modern::Boat::set_watched_status`: the status a boat took in its last unridden tick, for a
  boat boarded after it ticked (the first ridden tick reads it as its old status). Used by the
  26.x physics replays; the sim does not call it yet (it cannot tell yet whether a boat it
  tracks has ticked since its spawn packet).
- `Inventory::take_hands_touched` / `Inventory::hands_touched`: a second changed-flag of the
  player's slots with its own reader (the client's held-item check of the 26.x attack
  strength), which never clears the `take_player_touched` flag or is cleared by it.
- Oracle proofs of formerly unexecuted physics (0 differences): arrows whose block is removed
  under them (every version; on 26.x only the server's arrow falls, the client's copy stays
  stuck, as in vanilla), concrete powder falling faster than a block per tick into water
  (1.12.2, 1.16.5), slime and honey structures that run into their own push, 1.8.9
  shared-bounds blocks of every kind pushed, stair corners, chest pairing and coral / chorus
  supports next to moving blocks; 1.16.5 boats and mounts in cobwebs, sweet berry bushes and
  bubble columns, a steered pig climbing a vine and ladder wall, boats dropped onto beds
  (1.12.2, 1.16.5); 1.16.5 riptide and elytra gliding together; 1.8.9 and 1.12.2 boats falling
  into the void and removed under their rider; a 1.8.9 spectator that starts with flight off;
  crosshair picks while riding (1.8.9, 1.12.2, 1.16.5: the entity pick's same-root-vehicle
  skip; entity records carry `same_root`); burning arrows, a spectral arrow and (1.16.5) a
  trident shot through lava into water, and items (1.16.5 also a fire-resistant netherite
  ingot) and 1.12.2 falling gravel dropped through lava onto water, on 1.12.2 and 1.16.5, both
  sides (the server's copy catches fire and the water puts it out; the 1.12.2 branch that puts
  out a burning entity in water is still not reached: 1.12.2 items burn up in the lava);
  entities (a zombie, a cow, a boat) pushed by pistons into cobwebs and sweet berry bushes
  (1.16.5, 12 cases).
- `scripts/coverage.sh`: the line coverage of ghast-physics under every golden replay and
  cached fuzz file (`GAPS=1` lists the lines no replay executes); CONTRIBUTING.md says when
  to run it.
- The mdBook guide's Rust code blocks and the repository README's are compiled by
  `cargo test --doc -p ghast` (doctest-only items in the facade crate; the files lie outside its
  package, so nothing changes for a published build). The guide's three blocks are `rust,no_run`
  with hidden setup lines instead of `rust,ignore`; all three already matched the API.

### Changed

- Client README: the 1.12.2 section no longer says recording is unavailable there
  (`Client::record` covers every version since 0.4.6). README features table: the 1.8.9 boats
  that are solid for the walking player (0.5.10) are listed.

### Fixed

- 26.x left clicks as the real client handles them (`Minecraft.startAttack` /
  `continueAttack`): a spectator's attack key sends `spectate_entity` (26.1) /
  `spectator_action` (26.2+) (`Outbound::Spectate`) instead of an attack; a main-hand stack
  with a `minimum_attack_charge` sends nothing at all until the attack strength reaches it; a
  piercing weapon (the spears) sends the `STAB` player action (`DigStatus::Stab`; 26.1 / 26.2
  with the swing, 26.3 without a punch) instead of attacking the picked entity, and the held
  button neither digs nor stops a dig with it. The attack strength ticker now resets in the
  player tick when the held item becomes another item for any reason (a server slot update
  too; only a slot select did before) and when a held dig stops (`stopDestroyBlock`), and
  reads 0 at a new player's first key handling (it read 1), so a sprint attack right after
  such a change no longer counts as full strength. While the active item has an
  `attack_range` the crosshair picks along it (`AttackRange.getClosesetHit`; new
  `ghast_physics::pick::{v26_1, v26_2, v26_3}::attack_range_target` and `AttackReach`), and a
  right click passes an entity beyond the interaction range to the item's use. Oracle
  evidence: the new combat golden `tests/golden/26.{1,2,3}/attacks.jsonl.gz` (190 cases per
  version: sprint attacks on a player, mob, boat, minecart, end crystal and armor stand, weak
  hits, misses, queued clicks, held-item changes, attacks while eating, entity and block on
  one ray, spears), replayed through the engine with every packet, the attack strength ticker,
  the miss delay and the crosshair per tick (188 cases per version failed before, 0 after);
  the engine replay of the entity click cases went from 7 pick differences per 26.x version
  (all spears, tolerated) to 0 and now fails on any. Lab (Paper 26.1 / 26.3 + Grim 2.3.74):
  queued clicks on a cow with the bare hand, a sword, an iron and a wooden spear: the cow
  takes the hits, 0 flags.
- 26.x entity tracking: passengers tick as vanilla's `ClientLevel.tickPassenger` runs them,
  right after their vehicle (depth first, only while they are players or in the tick list),
  and are then put on their seat; before, they ticked on their own and kept the position of
  their last packet for the whole ride (the server sends riders no positions). A passenger's
  `Entity::position()` is now its seat, from the jar's attachment points (new
  `ghast_data::modern::SeatPoints`, `EntityTypeData::seats` / `seat_points`, measured per
  variant and pose by the oracle's `entity_sizes` dump, which gains an `attachments` key; every
  older field unchanged): the vehicle's passenger point at the passenger's index, turned by its
  yaw, times the slime size and the scale attribute, minus the passenger's vehicle point (the
  vehicles that override it: see Known limitations). Tick list membership (`tick_seq`,
  `tick_order`, `is_ticking`) follows a passenger's own position at every move, in vanilla's
  order; `client_moved` re-seats the other passengers of the vehicle the bot steers,
  `tick_early` ticks and seats them with it. Oracle evidence: the entity tracking replays'
  tick-order misses fall from 58 / 68 / 164 to 12 / 0 / 0 (26.1 / 26.2 / 26.3); riders are
  now compared (they were skipped) and their remaining differences counted exactly (1700 /
  1824 / 2662 entity-ticks with the vehicle's height as the seat, 718 / 608 / 926 with the
  jar's points). ghast-client: the colliders of the boat the player rides skip passengers of
  the same vehicle (`isPassengerOfSameVehicle`).
- 26.x riding: a passenger in the swimming, gliding or spin attack pose sits on its boat, raft,
  minecart or mount with no vehicle attachment (its feet at the vehicle's passenger point), as
  vanilla's pose dimensions have none; only standing and crouching keep the 0.6 offset. It sat
  0.6 lower. Oracle evidence: the new `board_boat_gliding` / `board_horse_gliding` cases of the
  26.x boats and mounts goldens (diff at the boarding tick before, 0 after).
- Pistons while the player rides, on every version: on 1.12.2, 1.16.5 and 26.x (with entity
  tracking) the moving blocks now push the other entities the client follows (a zombie pushed
  by a moved block beside the vehicle was left in place; 1.16.5 also ticked the moving blocks
  right after the vehicle instead of after the other entities), and on 1.8.9, 1.12.2 and 1.16.5
  a moving block that reaches the rider's own box (a block pushed at head height over a
  minecart or a pig) now raises `piston_uncertain`, as 26.x already did (vanilla moves the
  rider and its push-out velocity follows; ghast does not model that). New
  `v1_8::Pistons::touches` and `Pistons::tick_blocks_among` (`v1_12`, `v1_16_5`,
  `modern::piston::{v26_1, v26_2, v26_3}`). Oracle evidence: the new `piston_ride_*` cases of
  the 1.8.9 / 1.12.2 `piston_entities.jsonl.gz` and the 1.16.5 / 26.x `pistons.jsonl.gz`
  (1.12.2: the `near` cases differed from tick 4, the pushed vehicles from tick 5; 1.8.9: the
  head cases differed in the rider's velocity). Through the engine the `near` cases with a
  boat, a minecart and a pig now run to the end with 0 differences and the others end flagged.
- 26.x arrows, tridents and fishing bobbers bounce off the world border as vanilla does
  (`ProjectileDeflection.REVERSE`: half the motion backwards, turned by 170 to 190 degrees,
  then x 0.2; on 26.3 only the server's copy deflects, the client's flies on); they stuck in
  it as in a block. New rule constant `modern::Rules::DEFLECT_ON_SERVER_ONLY` (default
  `false`, 26.3 `true`). Oracle evidence: the new `border_*` cases of the 26.x
  `projectiles.jsonl.gz` (arrows and bobbers differed at the border tick, 0 after).
- 1.16.5 boats: a bubble column cell the boat is in below the column's top (water or another
  bubble column above) now pushes it like any entity (up to 0.7 or down to -0.3 per tick, fall
  distance reset); it was ignored. Oracle evidence: the new `boat_bubble_under_roof` case of
  `tests/golden/1.16.5/boats.jsonl.gz` (diff from tick 27 before, 0 after).
- 1.16.5 pistons: a boat standing in a cobweb is slowed (x 0.25) from the first piston push, as
  vanilla's boat tick checks its block contacts also when the client does not move it; it was
  only slowed from the second push on. New `v1_16_5::PistonCarry::boat_tick`, called by the sim
  for boats near moving blocks (the piston path only). Oracle evidence: `piston_web_side_boat`
  in `tests/golden/1.16.5/pistons.jsonl.gz` (diff at tick 4 before, 0 after).

### Performance

- The client's key handling computes the pick rotation, its look vector and the held item id
  only on ticks with a button down or a queued click (they were computed on every tick, though
  only the crosshair pick reads them).
- 26.x entity tracking: a tick with no riders skips the passenger paths and the scan for
  carried entities it ran on every tick before (with 50 tracked mobs the 26.1 engine tick runs
  ~700 instructions less).

### Known limitations

- 26.x opening shulkers: when a shulker's scale changes in the tick of its crowding push,
  vanilla pushes with the box of the old scale; the tracker keeps only the rebuilt box (the
  engine replay leaves out `shulker_mob_scale_0_5_side`).
- Shulker box lids: the neighbours' shape updates when a lid starts or stops moving are not
  run; lids always tick before the moving pistons (vanilla follows the block-entity list); a
  26.x shulker opening among moving pistons leaves their shapes out of its push; a box
  replaced and restored to the same block between two ticks keeps its lid (vanilla makes a
  new, closed block entity); no 1.12.2 oracle case rides next to a lid.
- 26.x passengers whose vehicle overrides its seat (`getPassengerAttachmentPoint` /
  `positionRider`: slimes and magma cubes, boats, minecarts, chickens, the horse family,
  camels, ...) are seated at the generic attachment point, and a rider's body / head yaw is not
  copied from its vehicle (`Mob.rideTick`). In the 26.x entity tracking replays 718 of 3858,
  608 of 3906 and 926 of 5604 rider entity-ticks still differ (26.1 / 26.2 / 26.3), and 12
  tick-order misses remain on 26.1 (entities in one section load in the order they entered it,
  which the tracker does not keep).
- `ctx.attack(id)` with a spear still sends an attack packet (vanilla never does; use
  `ctx.press`).

## 0.5.10 — 2026-12-08

### Added

- 1.8.9: boats are solid for the walking player, as in vanilla (`World.doesBoxCollide` adds a
  boat's `getBox`; a minecart's is null). New `ghast_physics::v1_8::tick_in` takes the boxes of
  the boats around the player (move, step-up, sneak edge guard, water jump-out test); the 1.8.9
  client sim uses it with the tracked boats' drawn boxes (needs `Interests::ENTITIES`). New
  oracle golden file `tests/golden/1.8.9/boat_solids.jsonl.gz` (`oracle/run.sh boat-solids`, 8
  cases): 7 of 8 differed before, 0 after, through ghast-physics and the engine. The plain tick
  is unchanged (1.8.9 engine bench 11563 -> 11552 instructions per tick).

- Oracle case for 1.8.9 and 1.12.2 falling blocks spawned on their own block
  (`nonliving_tracking.jsonl.gz`, `nonliving_falling_own_block`, appended; the older cases are
  unchanged): as on 1.16.5 plus a falling red sand on sand (same block, other meta: cleared).
  The falling entities and the client world's cells match (0 diffs); see Fixed.
- `ghast-ext` version tests (`tests/versions.rs`, every helper scenario on 1.8.9, 1.12.2,
  1.16.5, 26.1, 26.2 and 26.3 against the in-process fake server): `select_slot`, `swing`,
  `left_click`, `activate_block`, `activate_item` / `deactivate_item`, `click`,
  `swap_to_hotbar`, `drop_slot`, `equip_for_block`, `dig_with`, `nearest_entity`, `player`,
  `predict_throw`, `respawn`, `disconnect`, `Ext::auto_respawn`, `consume`; and the tests that
  ran on 1.8.9 only: `tab_complete` and titles, the executor, teleport interrupts, `goto` and
  planning over several ticks, `mount` / `boost` / `ride_jump` / `dismount` and the mount
  refusals. The fake server learned health and hunger, respawn, the end of eating (entity
  status 9), tab completion and titles.
- More `ghast-ext` version tests (all six versions): the sign editor (`sign_editor`,
  `wait_sign_editor`, `write_sign`, `close_sign`), `edit_book`, `sleep_in` / `sleeping` /
  `leave_bed`, `wait_for_bite` and `fish` (1.8.9 / 1.12.2: the bobber splash sound; 1.16.5 and
  26.x: the biting flag), `dash` (a saddled horse; 26.x a saddled camel and its cooldown),
  `follow_straight`, `follow`, `follow_path` and `goto_with` with a mob the server walks away.
  The fake server learned sign placement and its editor, book edits, beds, per-cast bites,
  saddled horses and camels, riding jumps, the world age on 26.x joins and walking mobs.

### Notes

- `tests/golden/26.2/dialog_answers.txt` and `tests/golden/26.3/dialog_answers.txt` are written
  by `oracle/dialogs/DialogVectors.java` (run by hand, see its header), not by
  `oracle/run.sh golden`, and `oracle/run.sh verify` does not compare them: `cargo test`
  checks the client against them (`ghast-client` `tests/dialogs.rs` and the `dialog` unit
  tests). Regenerate them by hand after a dialog change.

### Fixed

- 26.x: a moving piston that arrives in chunk data no longer raises
  `TickView::piston_uncertain` (added in 0.5.9). The vanilla client gives it no block entity
  (`MovingPistonBlock.newBlockEntity` is null, so `LevelChunk.replaceWithPacketData` has nothing
  to load the chunk's tag into): the cell never moves, collides or pushes until a block update
  replaces it, which is what ghast already did. New oracle cases `chunk_moving_*` in the 26.1 /
  26.2 / 26.3 `pistons.jsonl.gz` (7 each: standing in, walking through and sneaking next to such
  cells, a piston head, a retracting base) replay with 0 diffs through ghast-physics and the
  engine, with no moving block on either side.
- `ghast-ext` `Bot::activate_item` / `Bot::deactivate_item` lost clicks: a press and a release
  in one tick (or a release and a new press) left one button state for the client's tick, so
  vanilla's click (presses are counted between two ticks) never happened: 0 and 1 item uses
  instead of 1 and 2 on all six versions. The right button now changes once per tick, later
  changes follow in the next ticks in call order (`tests/versions.rs` `item_use_clicks`).
- `ghast-world --no-default-features --features physics` no longer warns about an unused
  `ghast-physics` dependency (without a version feature nothing implements the block view).
- 1.8.9 and 1.12.2 with `Interests::ENTITY_PHYSICS`: a falling block whose first client tick
  finds its own block at its cell (same block, any meta) sets that cell to air in the client
  world (`FallingBlockEntity.tick`); before, the block stayed until the server's block change.
  The engine replay compares the client world's cells (384 per version, 0 diffs; failed at
  tick 1 before).
- `lab/mounts.sh` `NUDGE` could push the mount out of the bot's reach before it looked (1 of 10
  runs): the uneven console timing made the back-and-forth pushes a random walk. A mount more
  than `NUDGE_RADIUS` blocks (2) from its summon point is now teleported back before each push,
  and the pushes really come every `NUDGE_EVERY` s (the console's 0.7 s output wait made them
  about 0.9 s). Lab: 1.8.9 horse and 26.1 camel `NUDGE=0.25` boarded and passed (the 1.8.9
  run's one flag is Grim case (8) at the dismount); the guard fired once in the 26.1 run.
- 26.x placing (`BlockItem.canPlace` → `Level.isUnobstructed`): a remote spectator player
  (tab-list game mode 3; `getEntities` uses `EntitySelector.NO_SPECTATORS`) and a marker armor
  stand (no `blocksBuilding`, and `Shapes.create` of its zero-size box is empty) no longer count
  as an entity in the way of the placed block.
- 1.8.9 / 1.12.2 / 1.16.5 with `Interests::ENTITY_PHYSICS`: a falling block that cleared its own
  cell on its first tick kept reading that cell as air for its whole life, so a block the server
  put back there was not solid for it (it fell through). As in vanilla (the client world holds
  the air, later block updates change it) it now reads the world as it is after the first tick.
  New `Drop::cleared_block_written` (`ghast_physics::v1_8` / `v1_12` / `v1_16_5::drop`): the
  caller says it wrote the cleared cell into its world view; without the call `Drop` keeps
  overlaying air there (standalone users and the oracle replays unchanged).
- 26.x riptide: a passenger of a vehicle the sim does not ride (any entity without modelled
  vehicle physics) launched; `TridentItem.releaseUsing` refuses every passenger
  (`isPassenger`). With entity tracking the tracker's own entry knows its vehicle; without it
  such a vehicle is still unknown.

## 0.5.9 — 2026-12-07

### Added

- ghast-viewer draws 1.12.2 (and 1.12.1) and 1.16.5 (and 1.16.2 / 1.16.3) sessions, live and in
  recordings, with the 1.8.9 assets like 26.x: 1.12.2 keeps every block, item and mob 1.8 has
  and maps what 1.9 – 1.12 added onto look-alikes (`ghast_viewer::v1_12`); 1.16.5 uses the 26.x
  mapping rules (`ghast_viewer::v1_16_5`). The page names the game, the hotbar and entity text
  carry the real items and types, other entities' swings, hurts and deaths are shown, and signs
  read from the chunk show their text. Tested
  headless per version (`tests/feed_legacy.rs`). No new features: both are always drawn, like
  1.8.9 (their data was already compiled in).
- Examples for the crates that had none, each showing what that crate gives on its own:
  `ghast-physics` `walk_and_jump` (a player stepped through an in-memory world on 1.8.9 and 26.1),
  `ghast-data` `lookup` (block, item, food, entity and dig facts per version), `ghast-pathfinder`
  `grid_path` (plan and simulate a route through an ASCII maze) and `ghast-client` `walk_square`
  (the low-level `Client` with a hand-written `Behavior`). Listed in each crate's README.
- The Rust code blocks of the crate READMEs run as doctests (`cargo test --doc`; ghast-auth,
  -client, -data, -entity, -ext, -inventory, -pathfinder, -physics, -protocol, -world). Fixed
  the blocks that did not compile: the ghast-inventory example (`?` outside a function), the
  ghast-physics `BlockView` listing and crosshair-pick sketch (missing names), and the
  ghast-protocol client-side walkthrough (was `ignore`, now a checked `no_run`).
- A guide: `docs/book/` (mdBook) with chapters on getting started, the tick model and why
  actions precede movement, versions and features, interests and lazy decoding, the
  Grim-vs-vanilla cases and the oracle. Built with `mdbook build docs/book` (no CI job).
- Oracle proof of the explosion push on all six versions: 18 `explosion_*` cases in every
  `scenarios.jsonl.gz` (on ground, into a wall from a jump, in water, flying, with a velocity
  packet in the same tick in both orders, several in one tick, sub-threshold pushes, 12 seeded
  random strengths and directions), 0 diffs in the physics replays and, on 26.x, through the
  engine. No behaviour change: ghast already added the knockback like vanilla.
- Oracle proof of the team collision rules on 26.x (1.12.2 and 1.16.5 had cases already): five
  `team_*` cases in `entities.jsonl.gz` of 26.1, 26.2 and 26.3 (`never`, `pushOwnTeam`,
  `pushOtherTeams`, `always` on the pusher's and the player's side, teams created, updated,
  filled and removed mid-case), the real `set_player_team` bytes through the engine, 0 diffs.
- Oracle case for 1.16.5 falling blocks spawned on their own block (`nonliving_tracking.jsonl.gz`,
  `nonliving_falling_own_block`): the falling entities and the client world's cells match
  (0 diffs); see Fixed for the client's first-tick removal.
- ghast-physics: `v1_16_5::Pistons::remove_block`, the 1.16.5 client world's
  `World.removeBlock` (flags 3) with the neighbours' shape updates of the piston model, as
  edits to apply; unmodelled kinds and waterlogged blocks are reported by `take_unmodelled`.
- ghast-entity: the 1.8.9 tracker's mob sizes against the oracle's size dump (every type's
  default, baby and grown-up size, slime and magma cube sizes), as 1.12.2 already was. The
  1.12.2 dump shows the llama as the only mob whose constructor sizes it twice.
- ghast-ext: the helper tests run on every game version (`tests/versions.rs`, 13 scenarios ×
  6 versions) against a version-generic fake server (`tests/fake`; 26.x replays a captured
  vanilla login and configuration): look, chat and commands, dig, place / equip, inventory
  clicks, containers, search and walking, pickups, attacks, interact / mount, cooldowns, arm
  swings, fishing.
- CI: the manual oracle-verify job (`workflow_dispatch` with `oracle`) covers all six versions
  (26.1, 26.2, 26.3 added; their Java 25 toolchain is provisioned by Gradle and cached), with a
  60-minute limit per version.
- ghast-viewer: a test for recordings on 26.1, 26.2 and 26.3 (`tests/recording_26.rs`): a
  session recorded through `FeedRecorder` and played back headless through `ReplayStream`
  arrives with its game in the HELLO and STATE, its column, pose and block change mapped onto
  the 1.8 blocks and shifted by 64 rows as live. The README's "recordings untested" is gone.

### Changed

- The published `ghast-world` package no longer carries the captured-session test fixtures
  and the tests / bench that read them: 116 KiB instead of about 1.6 MB compressed. They still
  run from a checkout.
- Client README Grim case (11) adds the 26.3 camel boarded while the server moves it: 4 of 9
  recorded `lab/mounts.sh` `NUDGE` runs flagged at the boarding (Simulation 0.03 – 0.09 or
  AimModulo360), every packet of each run identical to the vanilla client's replay. The plain
  26.1 nautilus scene flags AimModulo360 in 1 of 3 runs, also identical to vanilla at the
  boarding.

### Fixed

- ghast-ext: `reel_in` (and a `cast`) right after the previous rod click sent nothing: the
  click's button release and the next press landed in the same tick, so the button never went
  up. The rod click now holds the button up for one tick.
- Lab: `LAB_PORT=N` alone moves a family's main lab server too (it also needed
  `LAB_PROPS="server-port=N"`; sub-version servers already took it).
- Oracle: `oracle/run.sh ... --out PATH` takes a relative `PATH` from the caller's directory
  (it was resolved in `oracle/`, where the JVM runs).
- Oracle: the 26.1 and 26.2 piston goldens start every case with an empty probe, as 26.3 does.
  The first tick of 57 cases printed the previous case's last probe (`entities_mid`,
  `player_section`, `query`); nothing else changed and the replays did not read it.
- `ghast-world` without a version feature no longer warns about an unused `ghast-data`
  dependency (it is now enabled by the version features).
- ghast-viewer: a 26.x recording started before the bot joined replays with its game named in
  the HELLO (the game, `drawnWith` and `worldMinY` come from the first in-game STATE when the
  recorded HELLO has none). `--no-default-features` no longer warns about an unused constant.
- 26.x: a right click with a block item whose block would land inside the player or another
  entity that blocks building (living entities, boats, minecarts, primed TNT, falling blocks, end
  crystals; others only with entity tracking) no longer swings or predicts the block: vanilla's
  `BlockItem.canPlace` fails (`Level.isUnobstructed`), the packet goes out and the click ends.
  Oracle cases `cd_block_item_into_player` / `cd_block_item_into_mob` in `cooldowns.jsonl.gz`.
- 26.x: a riptide trident released as a passenger launches nothing and starts no
  `use_cooldown` (`TridentItem.releaseUsing`); oracle case `riptide_rain_minecart`. Only the
  vehicles the client rides with modelled physics (boats, minecarts, mounts) are seen.
- 26.x: a crossbow with Quick Charge charges in 20 / 15 / 10 ticks (I / II / III; vanilla's
  `crossbow_charge_time` effect), so its release starts the `use_cooldown` (it never did);
  oracle cases `cd_crossbow_quick_charge_1..3`.
- 26.x: `TickView::piston_uncertain` is also raised while a moving piston that arrived in chunk
  data (a `level_chunk_with_light` block entity) is within two blocks of the player: the vanilla
  client runs it, ghast does not model it.
- 1.16.5: a moving block touching an entity the client view has no search order for is flagged
  (`piston_uncertain`) instead of being skipped silently; the boat the player left is checked
  before that.
- 1.16.5 with `Interests::ENTITY_PHYSICS`: a falling block whose first client tick finds its
  own block at its cell removes that block from the client world, with the neighbours' shape
  updates (`FallingBlockEntity.tick`); before, the block stayed until the server's block change
  (a plugin-spawned falling block left it for good). The engine replay of
  `nonliving_falling_own_block` now compares the client world's cells (336, 0 diffs).
- `ghast-client --no-default-features --features v1_8,v1_12_2,v1_16_5 --all-targets` builds
  again (the legacy engine tests now need 26.1 like the helpers they share).

## 0.5.8 — 2026-12-06

### Added

- 1.8.9 terrain-screen keep-alive: while the client waits for its first position after a join
  or a dimension-change respawn, it sends a keep-alive with id 0 on every 20th tick, as vanilla
  1.8.9's `DownloadingTerrainScreen` does (only when the position takes 20 ticks or more; 1.12.2
  and later have no such packet). New `Capabilities::terrain_screen_keep_alive`. Grim 2.3.73
  flags these as BadPacketsO, as it does for the vanilla client (Grim case (13) in the
  ghast-client README); `Client::terrain_screen_keep_alive(false)` (default true) never sends
  them, the behaviour up to 0.5.7.

### Fixed

- 26.x configuration state: the first configuration phase no longer counts against
  `login_timeout` (which now covers connecting and the login state, its default unchanged), and
  both configuration phases fail with `ClientError::Timeout` after `read_timeout` without data,
  as vanilla's 30 s read timeout between packets does in every state. Before, a proxy or a queue
  that held the client in configuration with keep-alives for more than 30 s ended the session
  with `Timeout("connect and login")`, and a server that went silent after
  `start_configuration` hung the session forever (it did not end on shutdown either; now a
  shutdown during a reconfiguration ends it with `SessionEnd::Shutdown`).
- Reply order (every version): a keep-alive read in the same batch as a window confirm, a ping
  or a teleport is now answered before their replies, as vanilla does (it answers keep-alives
  on its network thread, the others on the game thread's next frame); before, the answers went
  out in arrival order. Lab with Grim: 1.8 AFK 3 min (41 such pairs), 26.3 AFK 3 min (81),
  1.8 dig-place and three combat scenarios, 0 flags.

## 0.5.7 — 2026-12-06

### Added

- 26.x goat horns: the horn's own cooldown starts on the client when its use starts (the
  instrument's `use_duration`: the item's default instrument, an inline one, or an entry of the
  server's instrument registry, whose `use_duration` the configuration now keeps), and a horn
  whose instrument was removed fails its use (the off hand gets its turn). New
  `ghast_inventory::modern::instrument_seconds` and `HashRegistries::set_instrument_seconds` /
  `instrument_seconds`.
- 26.x `use_cooldown` started by a release: when the item's `releaseUsing` succeeds on the
  client (a bow with an arrow or in creative drawn at least 3 ticks, a charged crossbow drawn for
  its whole charge, a spyglass, a riptide launch) the released stack's `use_cooldown` starts, as
  in vanilla. Oracle: 11 new `cooldowns.jsonl.gz` cases on 26.1 / 26.2 (12 on 26.3), 0 diffs;
  8 of them fail without the change.
- `TickContext::press_slows(entity)`: `attack_slows` for one more queued left press on that
  pick, exact where the press differs from `attack()` (the key handling counts one more tick of
  1.9+ attack strength, after the tick's `attack` calls, the button's press edge and the
  earlier presses; a use in progress, the miss delay, a screen or death drop the press).

- The fishing rod's pull on our player (1.12.2, 1.16.5, 26.x): a bobber of another player
  hooked to us that is reeled in (entity status 31) adds a tenth of the way from the bobber to
  its owner to our velocity on the client, as vanilla does (needs `Interests::ENTITIES`, which
  reads the bobber's hooked entity). Oracle: new `fishing_pull.jsonl.gz` on all five versions,
  4 cases each, 0 diffs.

### Fixed

- 1.16.5: a block item clicked on a block of its own kind was left undecided by the placement
  rules (meant for slabs, snow and the other blocks that merge), so a plain full cube held on
  itself was always placed and swung by the engine; stone clicked on the north face of a stone
  ahead, where the new block would go into the player, is refused silently as in vanilla. Oracle:
  new `cd_block_item_into_player` cases in `cooldowns.jsonl.gz` (1.12.2, 1.16.5) and
  `use_block_into_player` in `item_use.jsonl.gz` (1.8.9), 0 diffs; the 1.16.5 one failed before.
- Oracle proof of the pickup packet on every version: the non-living tracking dump
  (`nonliving_tracking.jsonl.gz`) has 4 new pickup cases per version (`take_item_entity` /
  `collect` of whole and partial item stacks, orbs, arrows, tridents and other entities, by us,
  by another player and by an unknown collector, followed by the server's remove and entity
  data packets in vanilla order; tick lines carry the item counts). The trackers already matched:
  0 diffs on 1.8.9, 1.12.2, 1.16.5, 26.1, 26.2 and 26.3 (old cases byte-identical; a larger run of
  15 pickup cases × 60 ticks per version, 252 – 273 pickups each, also 0 diffs).

- `ghast_entity::Event::PickedUp(Pickup)` on every version: queued right after
  `Event::Collected` (with `Config::events`, i.e. `Interests::ENTITY_EVENTS`), it says what was
  picked up — the entity's type and class, the collector resolved like the vanilla client
  (`by_self`: our id, or an id the client does not know), the packet's count (`None` on 1.8), the
  item stack the client held before (raw item id and count; 1.8 / 1.12 only with metadata) and
  whether the packet removed the entity (26.x keeps orbs and partly taken items). ghast-ext
  publishes it as `Event::PickedUp`.

### Fixed

- 1.8.9 / 1.12.2 / 1.16.5 client-side physics of non-living entities (`Interests::ENTITY_PHYSICS`):
  when a simulated entity's id came back as a mob, a painting or a player (a reused id, e.g.
  after a proxy's server switch) before the next client tick, the old simulation state stayed
  and moved the new entity as the old projectile / item / orb. A living, painting or player
  spawn now drops it (packet handlers only).
- 1.16.5 entity tracking: a relative move of an entity at a coordinate below −2^51 (none a
  server sends) overflowed the packed-position floor and panicked in debug builds; it now wraps
  like vanilla's `MathHelper.lfloor` (`long` arithmetic), as 1.12.2 already did.

## 0.5.6 — 2026-12-05

### Added

- 26.x boxes of the entity types without a centred dimensions box: item frames and glow item
  frames (from the block they hang on and the facing, 1 × 1 with a framed map), paintings (the
  variant's size, even sizes shifted half a block), leash knots, shulkers (snapped onto their
  block, the lid's opening the client animates, scale capped at 3), interaction entities (width /
  height entries) and wind charges (lowered by 0.15). `Entity::bounding_box` was `None` for
  them; the tracker now also places hanging entities and shulkers where the client does and turns
  frames and paintings with their facing. The crosshair pick therefore hits them: attacks and
  right clicks on item frames, paintings, shulkers and interaction entities now work end to end.
  Oracle: new `EntityBoxDump` (`tests/golden/26.{1,2,3}/entity_boxes.jsonl.gz`), 0 diffs on all
  three versions; the engine replay of the entity click cases went from 127 / 131 / 144 pick
  differences (26.1 / 26.2 / 26.3) to 7 each, all with a spear in the main hand (attack range
  picks, not modelled), and now fails on any other pick difference.

- 26.x item uses in the air for the items whose `use` reads more than the stack: spawn eggs
  (their own block ray), filled buckets (water, lava, the mob buckets: pour into air, the hand
  becomes an empty bucket outside creative), boats and rafts (the boat box against blocks, the
  border and the entities it may collide with), bundles, books, empty maps, fishing rods,
  knowledge books, bows and crossbows (ammunition). A use the item fails now hands the turn to
  the off hand as vanilla does, and a success ends it with the swing. The engine replay of the
  entity click cases went from 41 / 46 / 32 item-use differences (26.1 / 26.2 / 26.3) to 0 and
  now fails on any.

- `ghast-ext`: `Bot::interact(id)`, one right click on an entity (turns until the crosshair is
  on it, presses for one tick): put an item into an item frame or turn it, trade, shear, name.
  `Bot::attack` aims at the box centre of the types without dimensions (item frames,
  paintings, shulkers, ...), so it knocks an item out of a frame.

- `item_frame` example (`ghast` feature `ext`) and `lab/item_frame.sh`: puts the held item into a
  frame, turns it and knocks it out with `Bot::interact` / `Bot::attack`, the server's side read
  back with op commands. Lab results: PASS with 0 Grim flags on 1.8.9, 1.12.2, 1.16.5 and 26.3.

### Fixed

- 1.16.5 boxes of item frames, paintings, leash knots and shulkers, now proven by the oracle
  (new `EntityBoxDump`, `tests/golden/1.16.5/entity_boxes.jsonl.gz`, 0 diffs on drawn position,
  rotation, box and targeting margin, with entity data tracked and without):
  - position packets move a hanging entity by its tracked position: an item frame hangs on the
    block of the new tracked position, a leash knot sits in its centre (its box stays where it
    spawned: only the knot's constructor builds one), a painting moves its block by the floored
    distance from its position to the tracked one, whose start is the origin (the painting spawn
    never sets it). Before, the entity jumped to the packet coordinates;
  - a painting is turned to its facing (yaw = facing × 90) and position packets never turn it;
  - an item frame's facing takes any spawn data (`Direction.byId`: `abs(data % 6)`);
  - a shulker's lid: the box grows away from the attached face by the opening the client
    animates 0.05 a tick towards the peek amount (it was the closed shell), and attached-block
    entity data moves the shulker onto the block at once;
  - a mob spawn clamps the pitch to ±90 (`updatePositionAndAngles`).
- 1.12.2 boxes of the same types, proven the same way (`tests/golden/1.12.2/entity_boxes.jsonl.gz`,
  0 diffs):
  - hanging entities follow their tracked position on every relative move, look and bare
    `entity` packet (a look re-hangs them from it too), a teleport within 1/32 of the client's
    position leaves them where they are, a painting turns to its facing and never by packets,
    an item frame's facing takes any spawn data (`Direction.fromHorizontal`: `abs(data % 4)`);
  - a shulker no longer follows position packets (vanilla ignores them, the look too): its
    attached-block entity data puts it on the block at once, its tick keeps it there with the
    box stretched away from the attached face by the lid's opening (animated towards the peek
    amount), and turns it to yaw 180 (`tickMovement`). The entity data of the spawn packet
    counts. With the client view on (the ghast client's default) the 1.12.2 tracker now reads
    shulker entity data even without `Config::metadata`.
- 1.8.9 boxes of item frames, paintings and leash knots, proven the same way
  (`tests/golden/1.8.9/entity_boxes.jsonl.gz`, 0 diffs): a position packet puts a hanging entity
  at its tracked position itself and keeps its box; only a new block re-hangs a frame or a
  painting there (a painting first moves onto its block's corner); a leash knot never re-hangs
  and keeps its spawn box. A painting turns to its facing and never by packets; an item frame's
  facing takes any spawn data. Not modelled: such a packet also pushes the entity up out of the
  blocks its box meets (the tracker has no world; a 1.8 server sends hanging entities hardly any
  position packets).
- Legacy click proof for these types: new `aim_*` cases in the 1.8.9 / 1.12.2 / 1.16.5
  `attacks.jsonl.gz` attack and right-click item frames (empty, with an item, with a map),
  paintings of four sizes, leash knots and (1.12.2 / 1.16.5) closed and open shulkers from random
  aims around their boxes (edge hits, the 1.8 pick margin, misses, out of reach), and right-click
  frames with an empty hand; the engine replays them with identical packets (20 / 24 / 24 new
  cases).
- 1.16.5: a right click with an empty hand on an item frame that holds an item is taken by the
  frame (SUCCESS: it turns the item), as `ItemFrameEntity.interact` answers on the client; the
  engine took every frame for empty and also sent the off hand's click, so the server turned the
  item twice (seen live on the lab). The tracker now keeps an item frame's item (entity data 7)
  without `Config::metadata`, as it does for item entities.
- `ghast-ext`: `EntityInfo::item` is filled on 26.x too (the item entity's stack id and count);
  it was always `None` there.
- 26.x: a creative (invulnerable) player eats when full, as `Player.canEat` allows
  (`Capabilities::invulnerable_eating` is `Always` on 26.x).
- A join, a respawn and a game mode change give the player the game mode's abilities at once
  (vanilla `GameType.updatePlayerAbilities`, every version), before the server's abilities
  packet: a spectator flies (it fell for those ticks, so its eye and picks were off), creative
  may fly and builds instantly, survival / adventure lose all of it. A respawn also starts from
  fresh abilities (a new client player).
- 26.x: a painting variant sent inline (`set_entity_data` with a direct holder) is read with its
  VarInt width and height (the tracker's own reader).
- `ghast-protocol` 26.x: the generated `EntityMetadataPaintingVariant` and the skip path of the
  `painting/variant` item component now read and write the width and height as VarInts, as
  vanilla's `PaintingVariant.DIRECT_STREAM_CODEC` does (26.1.2, 26.2, 26.3; minecraft-data has
  two `i32`, corrected by the codegen patch layer, which fails once upstream changes it). The
  public type is unchanged (`width` / `height` stay `i32`); before, an inline variant misread
  the rest of the packet.
- 26.x: a shulker's scale is capped at 3 (`Shulker.sanitizeScale`).

## 0.5.5 — 2026-12-05

### Added

- With `Interests::ENTITY_PHYSICS`, experience orbs now follow the nearest player within 8
  blocks on every version, as the vanilla client's own orb tick does (26.x
  `ExperienceOrb.followNearbyPlayer`; 1.8.9 / 1.12.2 / 1.16.5 `ExperienceOrbEntity.tick`: a
  target search every 20 + `id % 100` ticks of the orb's clock, 1.8.9 pulling towards the full
  eye height, later versions half of it). The players are ours and the tracked ones, each where
  it is when the orb ticks (one that ticks after the orb is read before its own interpolation
  step), with its eye height (1.8.9 / 1.12.2 from the sneaking and gliding flags, 1.12.2's box
  height following at the player's tick; 1.16.5 / 26.x from the pose), its tab-list spectator
  flag and (26.x) its health; an orb keeps following a player object that left the world.
  New in `ghast-physics`: `orb::OrbPlayer` and `tick_drop_near` / `Drop::following` per
  version, `v1_12::collides_with_any_block`, `modern::LoadGate::player_dead`; in
  `ghast-entity`: `Entities::tab_generation`, `v26_x::tab_generation`,
  `v1_16_5::Tracker::client_eye_height`. With `ENTITY_PHYSICS` the tracker also keeps the
  players' names and game modes on 1.8.9 / 1.12.2 / 1.16.5, and 1.8.9 reads entity data for
  the simulated entities even when the tracker does not (a dangerous wither skull's flag was
  missed there). Oracle: orb cases in every `nonliving_tracking.jsonl.gz` (our player on the
  floor, up to three other players coming and going), 0 diffs on all six versions.
- Cached large runs of the non-living tracking dump (`oracle/cache/<v>/fuzz-nonliving/`,
  git-ignored, orb cases included) and the ignored `ghast-client` test
  `nonliving_cache_matches_the_oracle` (per version) that replays them one line at a time:
  720 cases per 26.x version, 920 per legacy version, 0 diffs. They found that a followed
  player's pose or flags sent just before it leaves the world must change the eye height the
  orb keeps reading (fixed).

- Queued-click oracle cases on 1.12.2 and 1.16.5 (`tests/golden/<v>/attacks.jsonl.gz`, cases
  `attack_player_clicks`, `attack_player_clicks_creative`: three clicks on one pick with a
  cooldown reset each, held clicks, misses at the sky with the delay inside a tick, a yaw turn
  away), as on 1.8.9 and 26.x; the engine replays them at 0 diffs. `oracle/run.sh verify` for
  1.12.2 and 1.16.5: every golden the same.
- Grim-vs-vanilla case (12) in the ghast-client README: a signed 1.8.9 book's pages are bare
  JSON strings (vanilla `BookEditScreen.finalizeBook` through `Text.Serializer`; ghast sends the
  same bytes), and Grim 2.3.73's ExploitB on a 1.8 server reads them as `{"text": …}` objects
  with the server's strict Gson 2.2.4, which throws `MalformedJsonException` (logged, no flag,
  the book is signed). ghast keeps the vanilla encoding.
- `sign_book_bed` example: each check waits up to 100 ticks for the server's answer (and 20
  ticks after its first line) and prints `WAIT[<step>]`. On the 1.8 lab the bot still gets no
  answer to its failing `/blockdata`: CraftBukkit 1.8.8 reports a failed vanilla command to the
  other ops and the console only (packet trace: no chat packet after the command), so the
  script keeps reading the sign from the console.

### Fixed

- Item drop spreads (`launch::drop_velocity` on every version) are now bit-exact: the random
  angle's `Math.cos` / `Math.sin` come from a platform-independent double-double reference
  corrected by a table of HotSpot x86-64's own values for all 2^24 angles a `nextFloat()` can
  make (`MC=26.1 oracle/run.sh jdk-drop-trig`; 20,299 cosine and 20,876 sine one-ulp
  exceptions; JDK 21 and 25, interpreted or compiled, agree). Rust's `f64::cos` / `f64::sin`
  missed the JVM by one ulp on about 0.2 % of the angles; the launch tests no longer allow it
  (1.8.9, 1.12.2, 1.16.5, 26.x goldens: 0 drop lines off).
- **Behaviour change:** the held mouse buttons now pick their target with the look of this
  tick's turn, on every version. Vanilla turns the player at frame time, between ticks, and the
  tick's crosshair pick and key handling read that look (1.8.9 `MinecraftClient.runGameLoop`,
  1.12.2 its game loop `method_14464`: `tick` then `GameRenderer.render` →
  `Entity.increaseTransforms`; 1.16.5 `MinecraftClient.render` → `tick` then
  `Mouse.updateMouse`; 26.x `Minecraft.runTick` → `tick` then
  `MouseHandler.handleAccumulatedMovement`). The engine turned after the key handling unless a
  press was queued, so with `set_aim` and a held button the click acted on what the old look
  picked while the movement packet carried the new one, and `TickContext::press_preview` /
  `planned_look` disagreed with the click. The turn now runs before the key handling on every
  tick; the previews were already right. `Client::hold_turn_on_action` now only holds for the
  behaviour's own digs, places, uses and attacks (the buttons pick with the turned look, so
  they never need it). Oracle evidence: the 1.8.9 / 1.12.2 / 1.16.5 `attacks` + `item_use`
  goldens and the 26.x `held_dig` goldens replayed with each tick's look arriving as the
  tick's turn: 27 / 27 / 50 of 129 / 131 / 160 attack cases and 249 / 249 / 254 of 268
  held-dig cases differed before, 0 after.

## 0.5.4 — 2026-12-04

### Added

- Item cooldowns on 1.12.2, 1.16.5, 26.1, 26.2 and 26.3 (`ghast_client::cooldown`): the
  server's `set_cooldown` (an item on 1.12.2 / 1.16.5, a cooldown group on 26.x; 0 removes it)
  and the client's own cooldowns (1.12.2 / 1.16.5 an ender pearl's 20 ticks; 26.x the
  `use_cooldown` component after an instant use, a use on a block or a finished use: ender
  pearls, wind charges, chorus fruit, custom groups shared by several items), counted in the
  player tick, gone with a new player entity. A right click with a cooling stack now sends its
  packets and nothing else, like vanilla: holding the use key with ender pearls throws one every
  20 ticks (the "pearls held down" gap of 0.4.7). Oracle-proven:
  `tests/golden/<v>/cooldowns.jsonl.gz` (oracle `cooldowns`; 1.12.2 / 1.16.5 10 cases, 712
  ticks; 26.x 13 cases, 829 ticks with the client's cooldowns and hands each tick; 0 diffs).
  API: `TickContext` / `TickView` `item_cooldowns`, `item_cooldown`, `held_cooldown`;
  `TickEvents::cooldowns`; `Inbound::ItemCooldown`; `Capabilities::item_cooldowns`
  (`ItemCooldownRules`); `ghast_inventory::modern::use_cooldown` (`UseCooldown`);
  `ghast_ext::Bot::held_cooldown`, `wait_cooldown`. 1.8.9 has no item cooldowns.
- 26.x: thrown items (snowballs, eggs, ender pearls, bottles o' enchanting, splash / lingering
  potions, wind charges) answer their use with the client swing (26.1 / 26.2 send it) and end
  the click there, and take one item from the hand on the client.
- Fishing on every version (`ghast_client::fishing`): with entity tracking the client knows the
  bot's own bobber (the spawn whose object data is our entity id): `TickContext::fishing`
  (`Bobber`: id, position, `BobberState` flying / bobbing / hooked, hooked entity, `biting`,
  age) and `TickEvents::fishing` (`FishingEvent::Cast`, `Bite`, `BiteEnded`, `Hooked`,
  `Unhooked`, `Gone`); `bite_signal` (`BiteSignal`). The bite is exact on 1.16.5 / 26.x (the
  synced biting flag) and a documented heuristic on 1.8.9 / 1.12.2 (the bobber splash sound
  within 2 blocks of our bobber; the sound packets are read only while a bobber is out).
  Nothing runs per tick without a bobber. `ghast_ext::Bot::{cast, wait_for_bite, reel_in,
  fish, bobber}`, `Event::Fishing`, `Error::{NoBobber, AlreadyCast}`; example `fishing`;
  `lab/fishing.sh` (3 of 3 catches on all six versions, 0 Grim flags).
- The bobber's client physics, oracle-proven (`tests/golden/<v>/fishing.jsonl.gz`, oracle
  `fishing` / `fishing-fuzz`; 1.16.5 and 26.x 44 cases / 2,669 ticks, 1.12.2 42 cases / 2,537
  ticks, 0 diffs): a bobber hooked to an entity follows it and lets go when it is removed
  (1.12.2, 1.16.5, 26.x: `BobberState::Hooked`, `HookedEntity`, `Projectile::set_hooked`), and
  on 1.16.5 / 26.x the bite jerks it down and pulls while it bites, from the bobber's random
  that vanilla seeds with its UUID and the game time (`Projectile::with_uuid_lsb`,
  `set_game_time`, `set_biting`, `biting`, `hooked`). With `Interests::ENTITY_PHYSICS` a hooked
  bobber is simulated now (it was frozen) and a biting one takes the jerk.
  `ghast_physics::{v1_12, v1_16_5, modern}::projectile::bobber_liquid_height` and
  `v1_8::projectile::water_at`.
- Lab: `LAB_PORT` runs a lab script on another port (with `LAB_PROPS="server-port=N"`).
- Queued clicks on every version: `TickContext::press(Button::Left)` queues one press for this
  tick's key handling, as a click between two ticks does in vanilla (`while
  (attackKey.wasPressed())`, 26.x `consumeClick`); N calls are N clicks. On a tick with queued
  presses the turn comes before the key handling, which picks once (1.8 with the head yaw) and
  runs every click on that pick: the attack with its swing in the version's order and its
  slow-down, the 1.9+ cooldown reset per click, a miss's 10-tick delay that holds back the rest
  of the tick. More than 10 clicks per second, the turn not held. Oracle-proven: 1.8.9
  `attacks.jsonl.gz` (new cases `attack_player_clicks`, `attack_player_clicks_creative`) and
  26.1 / 26.2 / 26.3 `held_dig.jsonl.gz` (`attack_mob_clicks`, `attack_mob_clicks_creative`),
  0 diffs. The right button is not queued (`press` returns `false`).
  `ghast_ext::Bot::left_click`. Lab: `lab/combat.sh <v> clicks<N>` / `clicks<N>-mob`
  (`combat_probe` `PROBE=clicks`, strafing and turning): 1.8.9 at 12 and 20 clicks per second,
  60 s each on a walking player and on a mob, 0 Grim flags, 0 setbacks.
- `TickContext::sprinting` (the client's sprint flag after this tick's entity data, which
  `pose().sprinting` shows only after the step) and `TickContext::attack_slows(entity)`
  (whether an attack issued now slows the bot).
- `TickContext::set_turn_rate` / `turn_rate` and `Rotation::set_turn_rate`: the aim's cap per
  tick changed mid-session, the carried mouse budget kept.
- `ghast_entity::Event::Swing { id, off_hand }`: arm swings of tracked entities, with
  `Interests::ENTITY_EVENTS` (the trackers' new `EVENT_IDS`; 1.16.5 / 26.x read the packet only
  then). `TickEvents::knockback` (`common::Knockback { motion, explosion }`): our own velocity
  packets and explosion pushes in arrival order.

### Changed

- `TickContext::attack` and `set_aim` rustdoc: what `attack` checks (the sent pick only; no miss
  delay, cooldown or click rate) and the configurable turn rate.

### Fixed

- 1.12.2 / 1.16.5: a thrown item the server put on a cooldown is no longer taken from the hand
  on the client when its use is refused.

## 0.5.3 — 2026-12-04

### Added

- 26.1, 26.2, 26.3: the client-side physics of tracked projectiles, item entities,
  experience orbs, primed TNT and falling blocks (`Interests::ENTITY_PHYSICS`, off by default,
  on top of entity tracking): each runs its own client tick between server updates like
  vanilla's, so `Entity` position, velocity, rotation and ground flag are the vanilla client's.
  Oracle-proven: `tests/golden/<v>/nonliving_tracking.jsonl.gz` (oracle `nonliving-tracking`,
  `NonLivingTrackDump.java`; a cached 300-case run, 88,395 entity states per version, 0 diffs).
  `ghast_entity` 26.x `Tracker::client_simulated`, `client_predicted_move`,
  `client_discarded`; `ghast_physics::modern` `Projectile` / `Drop` setters (`set_pos`,
  `set_vel`, `set_rotation`, `set_on_ground`, `set_in_ground`, `set_acceleration_power`,
  `set_dangerous`, `set_fuse`), `set_interpolation_start` and `moved_last_tick`.
- 1.16.5: `Interests::ENTITY_PHYSICS` too: the client copy follows each packet the way
  `ClientPlayNetworkHandler` hands it on (spawn without the packet's motion, moves to the
  tracked position, `setVelocityClient`, a bobber ignoring moves, entity data), then runs its
  own client tick. Oracle-proven: `tests/golden/1.16.5/nonliving_tracking.jsonl.gz`; cached
  runs of 300 × 48 and 150 × 96 ticks (146,128 entity states), 0 diffs.
  `ghast_entity::v1_16_5::Tracker::client_simulated`, `client_discarded`;
  `ghast_physics::v1_16_5` `Projectile::{set_pos, set_vel, set_rotation, set_on_ground,
  set_velocity_client, skip_tick, set_dangerous, set_tipped, set_no_gravity}`,
  `Drop::{set_pos, set_vel, set_on_ground, set_fuse, set_no_gravity, set_fire_immune}`.
- 1.12.2: `Interests::ENTITY_PHYSICS` as well, with 1.12's handlers (spawn motion only for
  object data above 0, the teleport's 1/32 rule, every held entity ticks). Oracle-proven:
  `tests/golden/1.12.2/nonliving_tracking.jsonl.gz`; cached runs of 300 × 48 and 150 × 96
  ticks (141,857 entity states), 0 diffs. `ghast_entity::v1_12::Tracker::client_simulated`,
  `client_discarded`; `ghast_physics::v1_12` `Projectile::{set_pos, set_vel, set_rotation,
  set_on_ground, set_velocity_client, skip_tick, set_dangerous, set_tipped, set_no_gravity}`,
  `Drop::{set_pos, set_vel, set_on_ground, set_fuse, set_no_gravity}`.
- 1.8.9: `Interests::ENTITY_PHYSICS` as well (now on every version), with 1.8's handlers:
  `updateTrackedPositionAndAngles` pushes the copy up onto the block boxes it runs into, an
  arrow moves plainly, a fishing bobber interpolates toward a position packet over 3 ticks.
  Oracle-proven: `tests/golden/1.8.9/nonliving_tracking.jsonl.gz`; cached runs of 300 × 48
  and 150 × 96 ticks (145,940 entity states), 0 diffs. `ghast_entity::v1_8::Tracker::
  client_simulated`, `client_discarded`; `ghast_physics::v1_8` `Projectile::{set_pos,
  set_vel, set_rotation, set_on_ground, set_tracked_position, set_velocity_client, skip_tick,
  set_dangerous}`, `Drop::{set_pos, set_tracked_position, set_vel, set_on_ground}`.
- `TickContext::predict_throw` (`ghast_client::throw`: `Throw`, `ThrowPrediction`, `ThrowHit`)
  on every version: the expected flight and first block hit of a throw or shot from the sent
  pose; `ghast-ext`: `Bot::predict_throw`.
- 26.1, 26.2, 26.3: other moving entities' own physics, as the server ticks them and as a
  client shows them between server updates, oracle-proven bit for bit on both sides
  (`tests/golden/<v>/projectiles.jsonl.gz`, 165 cases, 6,489 ticks; cached fuzz 0 diffs over 1.10 M entity
  ticks per version): `ghast_physics::modern::projectile` (`Projectile`, `ProjectileKind`:
  snowballs, eggs, ender pearls, bottles o' enchanting, splash / lingering potions, wind
  charges, arrows, spectral arrows, tridents, small / large / dragon fireballs, wither skulls,
  the fishing bobber; `tick_projectile` with the tick's block hit, `run_projectile` to the
  first hit), `ghast_physics::modern::drop` (`Drop`, `DropKind`: item entities, experience
  orbs, primed TNT, falling blocks (client); `tick_drop`, `run_drop`), `modern::Side`, and
  `ghast_physics::modern::launch` (`shoot` / `LaunchSpec` / `Noise`: the exact launch of
  thrown, shot and wind-charge projectiles with the server's random spread separated,
  `bow_power`, `drop_velocity`; `tests/golden/<v>/projectile_launch.jsonl.gz`). New `Rules`
  items with defaults: `interaction_shape`, `state_id`, `FLOAT_AIR_DRAG`,
  `SIMULATED_ON_CLIENT`, `BOBBER_DEFAULT_GRAVITY`. Oracle: `projectiles`,
  `projectiles-fuzz`, `projectile-launch` (`Projectiles.java`).
- Oracle: the same non-living entity vectors for 1.8.9, 1.12.2 and 1.16.5 (thrown items,
  arrows, tridents, fireballs, wither skulls, the fishing bobber, items, orbs, primed TNT,
  falling blocks; client and server sides; `tests/golden/<v>/projectiles.jsonl.gz` and
  `projectile_launch.jsonl.gz`, legacy `Projectiles.java` per version).
- 1.8.9, 1.12.2, 1.16.5: the same non-living entity physics in each version module
  (`v1_8`, `v1_12`, `v1_16_5`: `projectile`, `drop`, `launch`, `Side`), oracle-proven bit for
  bit on both sides: golden `projectiles.jsonl.gz` (157 / 168 / 188 cases),
  `projectile_launch.jsonl.gz` (450 / 500 / 500 lines; item drop spreads allow one unit in the
  last place where the JVM's `Math.sin` / `Math.cos` intrinsic differs) and the cached fuzz
  (14,000 cases, about 1.15 M entity ticks per version, 0 diffs; one 1.8.9 case listed as a
  known world change). Covers the thrown items, arrows (tipped and spectral from 1.12.2,
  tridents on 1.16.5), fireballs and wither skulls, the fishing bobber, item entities,
  experience orbs, primed TNT and falling blocks of each version, with their launch
  constructors.
- The HUD on every version (`Interests::HUD`, off by default; `ghast_client::hud`):
  `TickContext::hud` / `TickView::hud` (`Hud`: boss bars, title and subtitle with the vanilla
  countdown and fade times, the action bar, the tab list's header and footer) and
  `TickEvents::hud` (`HudEvent`, including the countdowns running out). Each version's client
  rules are kept (subtitle before title, times for the next title, the 1.8 – 1.16.5 `clear`
  and 1.8 / 1.12 `reset` quirks, empty headers, the 1.12 / 1.16.5 boss bar fog flag, the 26.x
  reset at a reconfiguration). Boss bars are 1.9+ (`Capabilities::boss_bars`). Without the
  interest the packets are dropped undecoded.
- Tab completion on every version: `TickContext::tab_complete` / `tab_complete_with`
  (`Outbound::TabComplete`, vanilla transaction ids on 1.13+) and the answers in
  `TickEvents::tab_completions` (`TabCompletion`: request number, replaced range, matches
  with 1.13+ tooltips; `Inbound::TabComplete`). New `Inbound` variants `BossBar`, `Title`,
  `ActionBar`, `TabList`, `TabComplete`.
- `ghast-ext`: `Bot::tab_complete(text).await`, `Bot::hud`, `Event::Hud`,
  `Event::TabComplete`.
- `hud` example (`--features ext`) and `lab/hud.sh` (26.3, 1.16.5, 1.12.2, 1.8.9 PASS, 0 Grim
  flags).
- Sign editing on every version (`ghast_client::sign`): `TickContext::sign_editor`,
  `write_sign` / `close_sign` (`Outbound::UpdateSign`, written in call order before the
  movement packet), `TickEvents::signs` (`SignEvent`: opened, closed by the client, ignored),
  `Inbound::OpenSign`, `Capabilities::sign_editor` (`SignRules`). The vanilla screen's rules:
  its character filter, 1.8.9 JSON lines, the 26.x side, an editor replacing another, the
  1.16.5 first-tick check and the 26.x sign / distance checks; the keys are released while
  it is open. `ghast-ext`: `Bot::sign_editor`, `wait_sign_editor`, `write_sign`,
  `close_sign`, `Event::Sign`, `Error::Sign`.
- Book and quill editing on every version (`ghast_client::book`): `TickContext::edit_book`
  (Done or Sign with a title; `Outbound::EditBook`, `BookEdit`, `BookError`,
  `Capabilities::book` / `BookRules`): 1.8.9 / 1.12.2 `MC|BEdit` / `MC|BSign` with the stack,
  1.16.5 and 26.x `edit_book` with the slot; the screens' limits, filter and trailing-page
  rules, and the held stack's change on the client (1.8.9's signing makes it a written book).
  `ghast-ext`: `Bot::edit_book`, `Error::Book`.
- Sleeping on every version: `TickContext::sleeping`, `sleep_ticks`, `leave_bed`
  (`EntityAction::LeaveBed`), `TickEvents::sleep` (`common::SleepEvent`), `Inbound::UseBed`
  / `WakeUp` (1.8 / 1.12), `Capabilities::sleep_levels_pitch`. The client puts the player on
  the bed as each version's client does (1.8 / 1.12 facing offsets in float, 1.16.5, 26.1
  and 26.2 the centre + 0.6875, 26.3 the bed's sleep height + 0.125), keeps it still and its look level,
  and counts the sleep timer. `ghast-ext`: `Bot::sleep_in`, `leave_bed`, `sleeping`,
  `Event::Sleep`, `Error::NotAsleep`.
- Sleeping is oracle-proven on every version (`tests/golden/<v>/sleep.jsonl.gz`, oracle
  `sleep`: every facing, walls at head height, keys held, server pushes, the wake-up, the
  leave-bed packet, a bed broken under the sleeper, the full timer; replayed through the
  engine with 0 diffs). The sleeping player has vanilla's 0.2 × 0.2 box (it moves, collides
  and is pushed out of blocks with it) and eye height 0.2; 1.16.5 and 26.x apply the server's
  sleeping pose at once. Physics: `v1_8::tick_asleep`, `v1_8::sleeping_box_at`,
  `v1_8::SLEEP_SIZE`, `v1_12::SLEEP_SIZE`, `PlayerExt::sleeping` (`v1_12`, `v1_16_5`,
  `modern`), `v1_16_5::PlayerState::set_pose`, `modern::PlayerState::set_pose`.
- `ghast-ext`: `Bot::follow_straight` (the straight-line walker under a name that says so).
- The HUD is oracle-proven on every version (`tests/golden/<v>/hud.jsonl.gz`, oracle `hud`:
  the real client's handlers and HUD tick under scripted and seeded random title, subtitle,
  times, clear / reset, action bar, boss bar and tab list header / footer packets; their bytes
  replayed through each version's wire layer and the engine with 0 diffs over 1,580 ticks per
  version).

### Changed

- A plain engine tick costs no more than in 0.5.2 on any version: the sign editor, sleeping
  and death share one cold flag in the key handling, the movement keys and the pick's eye
  height; a sleeping tick holds the look through the existing gate-tick branch; 26.x tests
  the non-living entity physics once per entity tick; the post-look check's action scan is
  inline again.

### Deprecated

- `ghast-ext`: `Bot::follow` (use `follow_straight`, or `follow_path` for planned paths).
- `ghast-inventory`: the 0.4.1 `_26_1` method aliases (`Inventory::set_registries_26_1`,
  `on_open_screen_26_1`, …, `Window::menu_26_1`); use their `_modern` names.

### Fixed

- 1.12.2: an empty tab list header or footer is no header / footer (`Hud::header` /
  `footer` `None`), as the 1.12.2 client's formatted string skips empty parts; only 1.8.9
  keeps an empty one. Found by the HUD golden.
- 1.12.2 entity tracking: a fishing bobber whose owner is our own player is tracked (vanilla's
  `getEntityById` answers the client player for its id; before, only other players' bobbers
  were). 1.8.9: a bobber whose owner is not a player the client knows (or ours) is not
  tracked, as vanilla creates none (before, every bobber was).
- Oracle: the 1.12.2 projectile vectors record a primed TNT's countdown (`fuseTimer`), not
  the synced start value; `projectiles.jsonl.gz` regenerated.
- 26.1, 26.2, 26.3: the generated serverbound `CustomClickAction` packet types (play and
  configuration; `ghast_protocol::v26_1` / `v26_2` / `v26_3`) now read and write the vanilla
  layout: the id, then the payload as one unnamed NBT tag (`TAG_End` when `nbt` is `None`)
  behind its VarInt byte length (at most 65536; a longer payload is an
  `EncodeError::LengthOverflow`). They used minecraft-data's layout (a presence boolean, then
  the tag), which no server reads; the 0.4.3 note said fixing it would be breaking, but the
  type keeps its fields (`id`, `nbt: Option<AnonNbt>`), so only the bytes change. Checked
  against the vanilla 26.1.2, 26.2 and 26.3 classes (codegen patch). The client now sends the
  packet through this type; its bytes are unchanged.

## 0.5.2 — 2026-12-02

### Added

- 1.12.2, 1.16.5: boat seats: a second passenger in front of or behind the player
  (`Boat::set_seat`, `BoatSeat`), a boat someone else drives (interpolated from the server's
  moves, `look` + `steer_vehicle` only), hand-overs of the front seat, the left-over turn, the
  boat the player left; `v1_16_5::PlayerState::start_riding`, `v1_16_5::boat_push_from_player`,
  `ghast_entity::v1_16_5::Tracker::{client_vehicle_moved, client_interpolation,
  self_dismounted}`, `ghast_entity::Entity::traced`. Oracle-proven:
  `tests/golden/{1.12.2,1.16.5}/boats_seat.jsonl.gz` and 300 k cached fuzz ticks each,
  0 differences, also through the engine.

- 1.8.9: riding horses (every kind) and pigs: `ghast_physics::v1_8::{Mount, JumpBar,
  tick_mount}` and the 1.8 client wiring (boarding by `attach_entity`, the server's moves,
  looks, head yaw and entity data of the mob, `look` + `steer_vehicle`, the horse jump bar and
  its riding-jump action). Oracle-proven: `tests/golden/1.8.9/mounts.jsonl.gz` and 1 M cached
  fuzz ticks, 0 differences, also through the engine.
- 1.16.5: riding living mounts: `ghast_physics::v1_16_5::{Mount, MountKind, tick_mount}` (horse,
  donkey, mule, skeleton and zombie horse, llama, trader llama, pig, strider) and the 1.16.5
  client wiring (boarding by `set_passengers`, the client-moved mount's `vehicle_move`, the
  server's corrections, the jump bar, boosts, the server-moved mount's interpolation);
  `ghast_entity::v1_16_5::Tracker::set_steering_items`. Oracle-proven:
  `tests/golden/1.16.5/mounts.jsonl.gz` and 500 k cached fuzz ticks, 0 differences, also
  through the engine.
- `Packet::StartRidingJump` / `StopRidingJump`, `Outbound::RidingJump { entity_id, strength }`
  and `EntityAction::StopRidingJump`, written by every wire layer (`EntityAction` stays
  unit-only).
- 1.12.2: riding living mounts: `ghast_physics::v1_12::{Mount, MountKind, RiderJump, tick_mount}`
  (horse, donkey, mule, skeleton and zombie horse, llama, pig) and the 1.12.2 client wiring
  (boarding by `set_passengers`, the client-moved mount's `vehicle_move`, the server's
  corrections, the jump bar, pig boosts, the server-moved mount's interpolation);
  `ghast_entity::v1_12::Tracker::set_steer_carrot`. Oracle-proven:
  `tests/golden/1.12.2/mounts.jsonl.gz` and 1.5 M cached fuzz ticks, 0 differences, also through
  the engine. The 1.12.2 tracker sizes a llama by its spawn's baby flag (0.9 × 1.87, it was the
  horse's box).
- 26.1, 26.2, 26.3: riding horses, donkeys, mules, skeleton and zombie horses:
  `ghast_physics::modern::{Mount, MountKind, tick_mount}` (the rider's input, the jump bar and
  `start_riding_jump`, rearing, floating while ridden, step height, the server's corrections,
  the mount the player left) and the client wiring (boarding by `set_passengers`, the saddle from
  `entity_equipment`, tame / standing flags, the mount's attributes, `vehicle_move`).
  Oracle-proven: `tests/golden/26.x/mounts.jsonl.gz` and 200 k cached fuzz ticks per version,
  0 differences, also through the engine.
- 26.1, 26.2, 26.3: riding pigs and striders (`MountKind::Pig`, `Strider`; the stick in either
  hand, `Mount::set_rider_sticks`, boosts `Mount::set_boost_time`, the strider on lava, cold and
  bobbing) and camels and camel husks (`MountKind::Camel`, `CamelHusk`; dash and cooldown,
  sprint, sitting against the game time `Mount::set_game_time`, `set_camel_sitting`,
  `set_last_pose_change_tick`, `set_dashing`), with the client wiring (saddle and entity data,
  the hands each tick, the game time). Oracle-proven: `tests/golden/26.x/mounts_steer.jsonl.gz`,
  `mounts_camel.jsonl.gz` and 200 k cached fuzz ticks each per version, 0 differences, also
  through the engine.
- 26.1, 26.2, 26.3: riding the happy ghast (`MountKind::HappyGhast`: the harness, flying along
  the rider's look and up by the jump key, `flying_speed`, the server's `STAYS_STILL`
  `Mount::set_stays_still`, four seats `Mount::set_seat`) and the nautilus and zombie nautilus
  (`MountKind::Nautilus`, `ZombieNautilus`: tame and saddled, swimming along the look, the dash
  bar with its 40-tick cooldown and the server's `DASH` flag `Mount::set_dash`), with the client
  wiring (harness and saddle, entity data, the seat from `set_passengers`). An unridden adult
  happy ghast is solid to stand on (`ghast_physics::modern::happy_ghast_collides`; in the client
  with entity tracking). Oracle-proven: `tests/golden/26.x/mounts_ghast.jsonl.gz`,
  `mounts_nautilus.jsonl.gz` and 200 k cached fuzz ticks each per version, 0 differences, also
  through the engine.
- 26.1, 26.2, 26.3: two passengers. A camel or camel husk with the player behind someone
  (`Mount::set_seat`, `set_passenger_count`: the back seat 0.7 back at the back's anchor height)
  or a boat or raft (`Boat::set_passengers`: 0.2 forward / 0.6 back): only the first passenger
  steers; a mount or boat the player rides but does not steer follows the entity tracker's
  interpolation (`follow_tracker`, `server_teleport`, `server_on_ground`, `server_snap`,
  `position_passenger`), an unsteered boat keeps its turn speed until 26.3 and the passenger's
  yaw stays clamped; hand-overs both ways. The state at the boarding: a camel's or nautilus'
  dash cooldown from a `DASH` before it (`Mount::dash_synced`, `dash_clock`, `set_dash_state`),
  `Mount::mark_ticked`. `ghast_entity::v26_1::Tracker::{set_steered, client_moved}`; the client
  wiring, and `Vehicle::controlled` is false for a boat the player rides behind someone.
  Oracle-proven: `tests/golden/26.x/mounts_seat.jsonl.gz`, `boats_seat.jsonl.gz`,
  `mounts_board.jsonl.gz` and 200 k cached fuzz ticks each (camels, boats) per version,
  0 differences, also through the engine with and without entity tracking.
- 26.1, 26.2, 26.3: a mount or boat the player steers while an interpolation runs (boarded or
  taken over while the server moved it, a teleport-entity of it) takes the tracker's step before
  its travel and sends the interpolation's target in `vehicle_move`
  (`Mount::set_interpolation_target`, `Boat::set_interpolation_target`; a teleport's motion and
  ground flag apply to it too). Before, the client started it where the tracker had it and sent
  its own pose (in the lab a nautilus boarded while it swam drew Grim AimModulo360). Proven
  through the engine: `tests/golden/26.x/mounts_board_moving.jsonl.gz`. Oracle lab scenarios
  `mounts_lab.jsonl.gz` (dismount teleports above the ground with the mount's push, the strider's
  lava-to-grass square, boarding with a yaw over 180 degrees away): 0 differences; two of them
  are Grim-vs-vanilla cases (`crates/ghast-client/README.md`, Grim compatibility (5), (6)).
- `ghast-ext` riding helpers: `Bot::vehicle` (`Ride`: the vehicle's type name, the seat,
  whether the client moves it), `Bot::mount` (a right click on the entity until the server
  seats the player), `Bot::dismount` (sneak until off; the server's placement teleport does
  not interrupt it), `Bot::ride_jump` / `Bot::dash` (the jump bar, by holding the jump key),
  `Bot::boost` (carrot / warped fungus on a stick); errors `NotRideable`, `EntityOutOfReach`,
  `NotSeated`, `NotRiding`. The `ride` example (feature `ext`) and `lab/mounts.sh` run them
  under Grim on every lab version.
- `ghast_inventory::Inventory::take_player_touched`: whether the player slots or the selected
  hotbar slot may have changed since the last call (every write sets it, a clone is set). The
  1.16.5 and 26.x engines read the hands only when it is set, so the plain tick no longer
  compares the hand items.

### Fixed

- 1.12.2: a pig ride reads the carrot on a stick at each packet (a pig move in the same batch as
  a hand change used the last tick's hands).
- 1.8.9, 1.12.2: riding a horse without the metadata store logs that its flags are unknown and
  taken as saddled (documented and tested).

- 26.x: a nautilus whose server `DASH` came before its first client tick starts its 40-tick
  cooldown when the flag clears (`onSyncedDataUpdated`), as vanilla.
- 1.8.9: a rider with flight on no longer takes the flying travel (`PlayerEntity.travel` checks
  the vehicle): boats, minecarts and mounts with a creative rider.
- 26.1, 26.2, 26.3: a right click on an entity sends what vanilla sends. Every click counted as
  not handled by the entity, so the client also sent the off hand's interact and the item uses
  after a click the entity consumes (boarding a saddled pig with a carrot on a stick boosted it on
  the server at once). The client's answer per hand now comes from a per-version table the oracle
  dumped from the real client (`EntityClicks`: every pickable entity type, every item, the entity
  data, equipment, riders, leash, effects, sneak and hand that change it), with its stack change
  (an item taken, a bucket filled). Proven end to end by `tests/golden/<26.x>/entity_clicks.jsonl.gz`
  through the engine, 0 differences. `ghast_entity` keeps the 26.x body and saddle equipment
  slots (`EQUIPMENT_SLOTS` is 8).
- 26.1, 26.2, 26.3: the entity-click answers also hold for a default client
  (`Interests::ENTITIES`, which decodes no equipment or effects): the tracker keeps the
  equipment and effects of the entity types the click table reads them for (a saddle, body
  armor, a carpet, a harness, an allay's or piglin's hand, a zombie villager's weakness;
  `ghast_entity::Config::kept_types`), and the owner of a tamed animal is matched through the
  names-only tab list too (`ghast_entity::Entities::tab_uuid`). Before, a default client
  counted a saddled pig as unsaddled and still sent the item use and the off hand's interact.
  The click goldens replay at 0 differences with a default client's tracker as well.
- 26.1, 26.2, 26.3: boarding a mount or boat the client has been watching starts from the state
  vanilla's client copy has: its own motion (the add-entity motion, every `set_entity_motion`
  and teleport delta, slowed by 0.98 on each tick without a running interpolation and cut under
  0.003, pushed by the player's box; a boat's only until its next tick) and the last position
  packet's ground flag. Before, the mount started at rest and in the air: boarding a mount the
  server had walked drew Grim Simulation 0.04 – 0.49 and setbacks in the lab, and boarding a
  standing pig sent `on_ground` false in the first `vehicle_move` (Simulation 0.0044 on
  26.1 / 26.2). `ghast_entity::Config::motion_types`, `Entities::client_motion`,
  `v26_1::Tracker::push_motion`, `ghast_physics::modern::push_by_pair`,
  `Mount::set_watched_state`, `Boat::set_watched_state`. Proven through the engine:
  `tests/golden/26.x/mounts_wander.jsonl.gz` (every mount kind standing, walked, walking,
  pushed, teleported, then boarded; with and without entity tracking) and 200 k cached fuzz
  ticks per version, 0 differences. Not modelled: an unridden strider in lava
  (`Strider.floatStrider` on the client copy) and fluid currents on an unridden mount.
- 1.8.9, 1.12.2, 1.16.5: boarding a mount the client has been watching starts from the state
  vanilla's client copy has. With entity tracking every horse-family mob, pig and strider gets a
  watched state from its spawn packet on, fed the server's moves, looks, head yaw, velocity and
  entity data and ticked with the client world; boarding takes it, leaving gives it back
  (1.16.5 / 1.12.2: the spawn velocity, the interpolation and its steps, velocity packets with
  the ×0.98 decay and the cut-off, the mob's own pushes on the player, body and head yaw, walk
  animation, rearing, boosts; 1.8.9: the body clock, head turn and rearing animation). Before,
  the mount started at rest with a fresh body: boarding a horse the server had walked drew Grim
  Simulation 0.34 – 0.49 and setbacks in 4 of 6 lab runs on 1.16 (1.12 pig 0.04, 1.8 one
  setback). README case (10) lists what Grim still flags when the server moves the mount at the
  boarding: the vanilla client sends the same there (recorded lab rides, below).
  The watched state reads the entity data itself, so the flags are known without the metadata
  store too. 1.12.2 velocity packets now reach the ridden mount; 1.16.5 head-yaw packets and
  the server's rearing flag reach it too, and the hands are read again after each inventory
  packet while riding a pig or strider (as 1.12.2 already did). `v1_16_5::Mount::{watched,
  board, leave, ridden, head_steps, server_head_yaw, server_horse_flags, spawn_velocity,
  pushed_player}`, `v1_16_5::{tick_watched, push_by_with}`, `v1_12::Mount::{watched, board,
  leave, ridden, server_velocity, pushed_player}`, `v1_12::{tick_watched, push_by_with}`.
  Oracle-proven: `tests/golden/{1.8.9,1.12.2,1.16.5}/mounts_board.jsonl.gz` and 300 k cached
  fuzz ticks per version (`fuzz --mount-boards true`), physics and engine 0 differences; the
  server's dismount of a horse or pig with a placement above the ground on 1.12.2 and 1.16.5
  (`mounts_dismounts.jsonl.gz`, the 1.8.9 dismount cases on those versions), 0 differences.
  `lab/mounts.sh`: `NUDGE` moves the mount while the bot comes.
- 26.1, 26.2, 26.3: boarding while the mount or boat still interpolates with the rider's yaw
  past +-180 (`tests/golden/26.x/mounts_board_yaw.jsonl.gz`, every kind and the boat, unwrapped
  by -1, 0 and 2 turns): ghast sends what vanilla sends, 0 differences. The first
  `vehicle_move` carries the interpolation's wrapped target yaw, the next the mount's own yaw
  next to the rider's unwrapped one, a jump of 300 degrees and more in vanilla too.
- 26.1, 26.2, 26.3: `set_entity_motion` of the mount or boat the player rides sets its motion
  (vanilla's `lerpMotion` has no authority check; servers send one right after
  `set_passengers` and more while the player rides), and the vehicle counts as steered from the
  boarding packet on, so its later packets in that batch only move the packet base
  (`Mount::server_motion`, `Boat::server_motion`). Proven through the engine by
  `mounts_board_yaw.jsonl.gz` (the server's packets after the boarding) and 200 k cached fuzz
  ticks per version, 0 differences.
- 26.x recordings (`Client::record`) can hold riding: the packets of the mounts and boats whose
  spawn the session saw, the hands and the game time, replayed against vanilla by
  `oracle/run.sh replay --in`. The lab's boarding flags were checked this way (client README,
  Grim compatibility (11)).
- 1.16.5 / 1.12.2 recordings can hold riding a living mount: its packets from its spawn on
  (oracle `entity_packet` event, applied by the real packet handlers), the hands, the server's
  `vehicle_move` with the client's answer, and our real entity id in the setup (`entity_id`; on
  1.16.5 it orders the pushes). A tick's recorded state is now the player's after the entity
  tick that follows the step. 40 recorded 1.16 and 15 recorded 1.12 lab rides (19 with Grim's
  boarding flag) replay through the vanilla client with every packet identical, the flagged
  `vehicle_move` included: README case (10) is the vanilla client's behaviour.

## 0.5.1 — 2026-11-27

Documentation only, no code change.

### Fixed

- The crate descriptions and summaries now list Minecraft 26.3: `ghast` and `ghast-client`
  stopped at 26.2, `ghast-world` at 1.16.5, and the `ghast` README and crate docs still named
  1.8.9 – 1.16.5 only. Notes that called the `v26_3` feature non-default are corrected (it is on
  by default in every crate).

## 0.5.0 — 2026-11-27

No breaking change: 0.5.0 marks Minecraft 26.3 joining the supported versions. Code written
for 0.4.x compiles unchanged.

### Added

- **Minecraft 26.3 (protocol 777)**: `GameVersion::V26_3` (`"26.3".parse()`), feature `v26_3` in
  every crate, on by default like the other versions. A bot written for 26.2 runs unchanged.
  - **Protocol** (`ghast-protocol` `v26_3`): the 776 → 777 changes as a reviewed delta
    (new `add_transient_block`, `post_effects`, `swing_animation` and serverbound `punch`; entity
    moves with stepped paths, `types::EntityMoveDelta`; the teleport confirm with position and
    rotation; re-laid particles, explosion, signs, spawn info, advancements; byte-array light
    masks; 122 item component types). The packet table matches the 26.3 server's own packet
    report, and a capture of a vanilla 26.3 server decodes strictly and re-encodes
    byte-identically (`ItemStack::read_777`, `ComponentPatch::{read_777, decode_777}`).
  - **Data and world** (`ghast_data::v26_3`, `ghast_world::v26_3`): 1,286 blocks, 35,723 block
    states, 1,658 items, 161 entities from the vanilla jar and Mojang's reports. 26.3 is the
    first version whose global block palette is 16 bits wide. 9,227 positions probed on a live
    vanilla server, all confirmed. New state flag `modern::state_flags::STURDY_DOWN`.
  - **Physics** (`ghast-physics` rule row `V26_3`, `pick::v26_3`, `modern::piston::v26_3`): every
    committed 26.3 golden replays at 0 differences and so do 17.2 million cached fuzz ticks
    (182,000 cases incl. boats in bubble columns and glide starts in lava). Differences from
    26.2: the teleport confirm carries the pose and no position packet follows; the movement
    packet is built after the other entities and the moving blocks ticked; a closed liquid scan;
    a landing bounces only above gravity; the eyes-in-fluid test uses the camera height; signs
    stop fluid flow and no longer block motion; bounce is a block property (shelf mushrooms
    bounce, straw beds do not); no glide start in lava; `Boat::bubble_column_event`.
  - **Entities** (`ghast-entity`): stepped move paths and the stepped interpolation of living
    entities, position syncs without velocity, the `dye_color` serializer; a sleeping entity is
    put on a bed only where a bed is (`apply_body_in`, `tick_in`). The 26.3 tracking vectors
    (2,880 ticks, 11,954 packets) replay at 0 differences.
  - **Inventory** (`ghast-inventory` `Version::V26_3`): 25,853 random clicks byte-identical with
    the vanilla client, 1,000 creative-screen cases, 4,000 hashed stacks. Fuel is the
    `cooking_fuel` / `brewing_fuel` component and brewing slots read the synced recipe property
    sets, so data packs and component patches change the slot rules as on the real client.
  - **Client** (`ghast-client`): capabilities `sends_swing`, `sends_punch`,
    `teleport_confirm_pose`, `dig_change_direction`, `creative_attack_dig_delay`;
    `Outbound::{Punch, TeleportConfirmPose}`, `DigStatus::ChangeDirection`. 26.3 sends no swing
    packet: attacks and digs send `punch`. A server teleport aborts a dig in progress.
  - **Pathfinder, ext, viewer**: 26.3 worlds, items and entities; the jump table and move costs
    equal 26.2's; new doors, gates, trapdoors, slabs and stairs are classed like their oak
    counterparts; the viewer draws 26.3 sessions (new blocks with look-alikes).
  - **Checked live**: a vanilla 26.3 server (idle, a movement course ending at the server's
    position bit for bit, teleports, respawns, digs and places, a menu session of 80 clicks
    with the furnace and brewing stand rules, the nether, the end and a data-pack dimension
    with its own height: 12,079 block probes and a tour through them) and Paper 26.3 with
    Grim 2.3.74: 0 flags in every lab session that runs on 26.2, a 31-minute mixed soak,
    online-mode login against the local stand-in, proxy reconfiguration (Velocity 4.3.1) and
    server transfers. Note for Paper 26.3 servers: some first joins far from the world origin
    make the server log "moved too quickly" for a second; the server measures the first
    teleport confirm before the player's first tick (a vanilla 26.3 server does not, and the
    real client's join sequence draws the same lines), and the session goes on normally.
  - Not shown on 26.3: `Client::force_step_position` making a difference (the landing it
    exists for did not occur in 80 attempts; the code is the 26.1 / 26.2 one).
  - **26.3 merchants**: nothing can be taken from the trade result slot unless an offer is
    active and still paid for (a new rule of the 26.3 client); found by a 30,000-case click
    run and now part of the committed vectors (25,853 clicks; two 30,000-case runs with
    237,292 and 256,608 clicks byte-identical).
- **A held-dig oracle for 26.1, 26.2 and 26.3** (`tests/golden/<version>/held_dig.jsonl.gz`,
  about 265 cases, 14,900 ticks and 39,000 packets per version, replayed through the engine at
  0 differences): the block-breaking packet rules of the modern versions are now proven against
  the real client (held buttons, turning to another face, tool switches, drops, server slot
  changes and teleports during a dig, creative mode).

### Fixed

- **Dropping or swapping hands after the server changed the selected slot** (every version): the
  client's answer to the slot change goes out before the drop or swap, as the real client's key
  handling orders it.
- **26.x: a dig goes on after dropping part of the held stack** (no abort and new start), and
  **creative mode breaks blocks** on 26.x (it was switched off): start, break, then the
  five-tick delay; swords, tridents and maces keep the block.
- **26.x: a passenger keeps its pose on a server teleport** and only confirms it.
- **1.8.9 pistons**: `piston_uncertain` is no longer raised for minecarts, or for boats the
  player never boarded (they do not move on the client); it is raised while entity tracking
  that started after the join cannot know earlier entities. **26.x**: also raised when a piston
  touches the boat the player left while entity tracking is off.
- **26.2**: the biome climate table lacked `sulfur_caves`.
- **26.1 / 26.2**: the path debug packet wrote its targets in the wrong place (debug packets
  only).
- **Viewer**: boats of the other wood types were drawn as paper on 26.1 and 26.2.

### Notes

- Tracker tick-order misses against the oracle (the known passenger position gap) dropped from
  94 to 58 on 26.1 and from 150 to 68 on 26.2 with two ordering fixes.
- Lab: a 26.3 lab (`lab/`), `spots-26.3.sh`, `TP_EVERY=` for `dig-place.sh`; the piston `mobs`
  layout found no entity on 26.x before (a name format) and now compares them; the online-mode
  stand-in serves the discovery document the 26.3 account library reads; new examples
  `dimension_tour` and `step_edge`, and `soak` compares its final position with the server's.
- The plain engine tick of every earlier version costs no more instructions than in 0.4.11:
  the per-tick hand state reads version flags through the capability row instead of copying
  them. The engine bench now also runs 26.3.

## 0.4.11 — 2026-11-26

### Fixed

- **1.8.9 pistons: moving slabs, stairs, fences, panes, trapdoors and walls are modelled**
  (`ghast-physics`, `ghast-client`): the box of such a moving block follows the block's shared
  bounds as the real client leaves them (set by collision queries and the crosshair ray), so
  ticks next to them are no longer flagged `piston_uncertain` just for being near. A tick is
  flagged only where those bounds are not known and would change the outcome. In the 10,000-case
  piston cache the flagged cases drop from 1,528 to 545, still 0 differences.
  New, additive: `v1_8::Pistons::{begin_bounds_tick, end_bounds_tick, forget_shared_bounds,
  note_use_ray}`.
- **1.8.9 pistons: bounds are not trusted across other entities' ticks** (`ghast-client`): a
  dropped item, an arrow or another client-side moving entity can rewrite the shared bounds of a
  piston head (present in 0.4.9 and 0.4.10) or of the block kinds above. Such ticks now raise
  `piston_uncertain` instead of silently using a stale box; two oracle case families show the
  old difference. **Without entity tracking the client cannot rule those entities out**, so
  1.8.9 piston ticks are then flagged far more often: turn entity tracking on for exact 1.8.9
  piston movement.

### Notes

- Lab: the piston `mobs` layout uses named armor stands (the lab servers refuse summoned
  animals) and compares each one's final position with the server's; 1.8, 1.12 and 1.16 end
  where the server has them.

## 0.4.10 — 2026-11-26

### Fixed

- **1.8.9 pistons: far fewer "uncertain" ticks** (`ghast-client`, `ghast-physics`): the piston
  heads' shared bounds are known from the session start and stay known while the player is near
  a head, so `piston_uncertain` is no longer raised just because earlier ticks ran without a
  piston. In the committed piston-entity cases the flagged ones drop from 50 of 81 to the 3 that
  are meant to be flagged; in the 10,000-case cache from 55 % to none, still 0 differences.
  Piston heads are now also noticed when they arrive in a newly loaded chunk.
  New, additive: `v1_8::Pistons::{set_heads_loaded, watch_only}`, `Section::any_state`.
- **Block breaking compares the whole held stack of the last start** (`ghast-client`): the same
  item with other tags or components (an enchanted copy), or another damage value on an item
  without durability, starts the breaking again like vanilla; before, only the item id counted.
- **1.16.5 and later: a finished or instant break keeps the last start's block** (`ghast-client`):
  a held attack on a block the server puts back there goes on without a new start packet. 1.8.9
  and 1.12.2 keep their own rule. Proven on 1.16.5 with 27 new oracle cases of a held attack that
  comes back to an aborted block (160 combat cases, 0 differences); 26.x follows the same rule
  from reading the game code.
- **1.12.2 and 1.16.5 entity pushes keep vanilla's sign of zero** (`ghast-physics`): no change in
  any recorded case (new axis-aligned push cases replay at 0 differences before and after).

## 0.4.9 — 2026-11-26

### Added

- **Item uses in the air follow oracle-proven rules on 1.8.9, 1.12.2 and 1.16.5** (`ghast-client`,
  `ghast-data`, `ghast-physics`): a right click on nothing, or one no block took, is decided like
  the real client. Covered: buckets, boats, glass bottles, lily pads, spawn eggs and ender eyes
  with their own ray through fluids (`pick::{v1_8, v1_12}::item_ray`, `boat_item_fits`), bows
  (and 1.16.5 crossbows) with their ammunition, food, drinks and potions, shields, swords (1.8.9),
  books, empty maps, ender pearls, fireworks and the fishing rod's swing. The client's own block
  and stack changes match vanilla: filled and emptied buckets, poured or drained fluids, filled
  bottles, placed lily pads, used-up boats, drawn maps, and what does not fit in the inventory is
  dropped. Per-item use facts come from each jar (`v1_8::item_use`, `v1_12::item_use`). Checked
  packet by packet, with the hand in use, every inventory slot and the client's block changes:
  3,000 committed cases and a 30,000-case cache per version, 0 differences. Still answered
  "unknown" and left to the server: the writable book's screen, a boat item with other tracked
  entities close by, adventure-mode stacks with placement restrictions; item cooldowns (ender
  pearls held down) are not modelled.
- **1.12.2**: lily pads clicked on a block are placed on still water or ice and refused elsewhere.
- **1.16.5**: food block items (potatoes, carrots, sweet berries) are eaten when they cannot be
  placed; seeds, crops, stems, nether wart and sweet berries are refused off their soil.
- **Pistons on 26.1 and 26.2** (`ghast-physics` `modern::piston::{v26_1, v26_2}`, `ghast-entity`,
  `ghast-client`): moving blocks push, carry and block the player (`Pistons`, `MovingBlock`,
  `tick_player_among_pistons`, `tick_with_pistons`) and move the other entities' client copies
  (`tick_after_entities_among`, `PistonEntity`, `PistonCarry`, `PlayerPlace`, `EntityFacts`;
  `Tracker::client_pushed`, `Tracker::next_tick_seq`). The engine feeds them from block events,
  block updates and chunk loads and raises `piston_uncertain` for what it does not model. Checked
  against the real client: 206 committed cases and a 10,000-case / 1,000,000-tick cache per
  version, 0 differences, in the physics replay and through the engine.
- **Pistons move the other entities' client copies on 1.8.9, 1.12.2 and 1.16.5**, and the
  crosshair picks them there (`Pistons::tick_after_entities_among`, `PistonEntity`,
  `search_finds`; `Tracker::client_pushed`, `Entity::drawn_on_ground`, `Entity::drawn_in_web`;
  1.16.5 `PistonCarry`, `PlayerPlace`, `step_height`, `pushable`, `hits_pushable`, `climbing_at`).
  Entities are found by the chunk entity section they are filed in, as vanilla does.
- **Client shape updates around moving pistons** (1.16.5, 26.x): fences, bars and panes, walls,
  stairs, fence gates, snowy blocks, carpets, dead corals and mushroom blocks; 1.16.5 also chests,
  attached stems, campfires, chorus plants and concrete powder. `Pistons::take_unmodelled` tells
  which update kinds were left out (they raise `piston_uncertain`).

### Changed

- **1.8.9 `piston_uncertain` is raised more often**: vanilla shares one head-bounds state between
  piston heads and the crosshair ray, so a push can depend on a ray of a tick the engine did not
  trace. Such pushes and moves are flagged (`Pistons::head_unknown_touching`,
  `forget_head_bounds`), and the ray is traced every tick while a piston head is within reach.
- Deprecated on 1.16.5: `Pistons::untracked_near` (always false now), `edits_need_shape_updates`
  and `follows_neighbours` (replaced by the shape updates above).

### Fixed

- **A held attack that comes back to a block whose breaking was aborted** goes on without a new
  dig start, as vanilla's "currently breaking" test does (`ghast-client`, every version; proven by
  the oracle on 1.8.9 and 1.12.2, read from the code on 1.16.5 and 26.x).
- **Held food**: melon slices, carrots and potatoes are food in the hand on 1.8.9 and 1.12.2, the
  melon block and cake are not, and 1.8.9 hunger points come from the jar. 1.16.5 honey bottles
  are drunk at any hunger and cake is not food in the hand.
- **1.12.2**: the fishing rod swings the hand; a bow without arrows does not start drawing.
- **1.16.5**: charged crossbows, knowledge books and ender pearls change the hand's stack on the
  client as in vanilla.
- **1.16.5 moved multi-box blocks** (walls, stairs, fences) collide with vanilla's re-simplified
  union of their boxes.
- **Shulkers and minecarts after a piston push**: a shulker a piston moved pushes from there before
  it sits back on its block (1.12.2, 1.16.5; with an attached block too); a legacy position set
  rebuilds the drawn box from the position, also for a 1.8 / 1.12 minecart that is not
  interpolating.
- **26.x**: a mob's push on the player keeps the sign of a zero component; after a piston took the
  player out of its entity section the player is listed last there.

### Notes

- New oracle kinds and committed vectors: `air_use` (1.8.9, 1.12.2, 1.16.5), `piston_entities`
  (1.8.9, 1.12.2), modern `pistons` with its facts / entities / shapes dumps (26.1, 26.2), the
  1.16.5 `moving-shapes` dump and `shape_update_*` hand cases. `lab/pistons.sh` runs on the 26.1
  and 26.2 labs and has a `mobs` layout.
- Not modelled and not flagged yet: 26.x moving pistons that arrive inside chunk data; items, XP
  orbs, projectiles and hanging entities moved by pistons on 1.8.9 / 1.12.2.

## 0.4.8 — 2026-11-22

### Added

- **Client view of other entities on every version** (`ghast-entity`, opt-in
  `Config::client_motion` / each tracker's `track_client_motion`): `Entity::drawn_position`,
  `drawn_bounding_box`, `drawn_rotation` and `interpolation` give what the vanilla client draws
  and its crosshair pick tests. 1.8.9 / 1.12.2: players, mobs and armor stands follow the
  server position over vanilla's 3 interpolation steps (`LivingEntity.tickMovement` /
  `OtherClientPlayerEntity.tickMovement`; every move, look or bare `entity` packet restarts
  them, a teleport within 1/32 of the drawn position keeps it there; 1.12 shulkers sit on their
  block), stepped by the new `Tracker::tick_client`; 1.16.5 copies its client view (living
  entities, boats, shulkers); 26.x already held the drawn position. Per-entity clocks stamped
  with the new `Entities::set_tick`: `Entity::position_tick`, `spawn_tick` (a re-spawn with
  the same id is a new spawn tick), `last_hurt_tick` (1.8 status 2; 1.12 / 1.16 also thorns,
  drowning, burning, berry bush; 26.x `damage_event`) and `estimated_velocity` (the last two
  server positions over the ticks between them). `Event::Hurt { id, attacker }` (26.x with the
  attacking entity). One small heap block per living entity with the view on; `Entity` grew by
  8 bytes (the pointer). Oracle-checked: the new `interp` dump (real spawn / move / look /
  teleport packets through the real 1.8.9 and 1.12.2 `ClientPlayNetworkHandler`, then
  `World.tickEntities`) replays bit for bit, positions and rotations, 12 000 entity ticks per
  version (`tests/golden/{1.8.9,1.12.2}/interp.jsonl.gz`); 1.12.2 spawns clamp the drawn pitch
  to ±90 as `updatePositionAndAngles` does.
- **The client picks entities at their drawn position** (`ghast-client`, A8 of the PvP findings):
  entity tracking (`Interests::ENTITIES` / `ENTITY_TRACKING`) turns the client view on, the
  engine steps it where vanilla ticks the world's entities and stamps its clock with the tick
  in which the behaviour sees a packet, and `target_entity()`, `attack()` and the buttons'
  pick test `Entity::drawn_bounding_box` like vanilla's `updateTargetedEntity` (1.8.9 / 1.12.2
  / 1.16.5 used the newest server position before, so a fast target could count as hit where
  the vanilla client, and an anticheat modelling it, saw a miss).
  `Interests::ENTITY_EVENTS`: the tracker's events as `TickEvents::entities` (spawns, removals,
  moves, statuses, hurts with our own entity included, velocity, metadata, riding, pickups; at
  most 4096 per behaviour tick, the rest counted in `entities_dropped`). These and the other
  new event lists (`effects`, `hurt`, `deaths`) are methods of `TickEvents` over one boxed
  block that a tick touches only when something arrived: a bot without entity tracking runs
  the engine bench at the 0.4.7 instruction count.
- **Own status effects, absorption, spawn point, hurts and deaths** (`ghast-client`, every
  version, without entity tracking): `TickContext::effects` / `TickView::effects` give
  `ActiveEffect`s (id in the classic numbering, amplifier, duration, flags, the tick it arrived;
  `remaining(now)` counts down like the client, `None` for an infinite effect) and
  `TickEvents::effects` every `entity_effect` / `remove_entity_effect` for us as an
  `EffectEvent` (a re-application with the same values included, `Cleared` with a new player
  entity). `Health::absorption` from our entity data (1.8 index 17, 1.12 11, 1.16 14, 26.x 17,
  checked against each jar). `TickContext::spawn_position` (`SpawnPoint`: position; 26.x with
  yaw, pitch and dimension). `TickEvents::hurt` (`Hurt`: 1.8 – 1.16.5 the hurt statuses for us,
  26.x `damage_event` with source type, attacker and direct entity) and
  `TickContext::last_hurt_tick`. `TickEvents::deaths` (`Death`: the dead player, the killer on
  1.8 – 1.16.5, the message; 1.8 now decodes `combat_event` too). New `Inbound::EffectApplied`,
  `SpawnPoint`, `Death`, `Damage`; the decoders emit `EffectApplied` / `Death` where they emitted
  `Effect` / `Died` (both still accepted by the engine).
- **Scoreboard teams on every version** (`ghast-client`, `Interests::TEAMS`):
  `TickContext::teams` / `TickView::teams` give `teams::Teams` (`team_of(name)`, `team`,
  `same_team`, `iter`) with each `Team`'s display name, prefix and suffix as plain text, colour
  index, friendly fire, seeing invisible mates, name tag visibility, collision rule and
  members, from 1.8 `scoreboard_team`, 1.9 – 1.16.5 `teams` and 26.x `set_player_team` (each
  version's field order); a join starts an empty scoreboard. `Inbound::Teams` carries the raw
  body, parsed only with the interest.
- **Item kinds and enchantment levels on every version** (`ghast-inventory`): `ItemKind`
  (sword, axe, pickaxe, shovel, hoe, bow, crossbow, trident, mace, shield, fishing rod, the
  four armour pieces, other) from the registry name, `Stack::kind` / `is_sword`;
  `Inventory::enchantment_level(stack, "sharpness")` reads 1.8 / 1.12 numeric ids (the
  vanilla registry, checked against both jars), 1.16.5 names and 26.x registry ids through the
  server's registry; `EnchantmentId::plain_name`. For the held item:
  `ctx.inventory().held().map(|s| s.kind(ctx.inventory().version()))`.
- **Own movement state for behaviours** (`ghast-client`, every version):
  `TickContext::velocity` (the velocity this tick's step starts from, with knockback /
  explosion pushes received since the last step), `horizontal_collision` /
  `vertical_collision` of the last step (also on `TickView`), `server_flags` /
  `server_sprinting` (the flags byte the server last sent for our entity, without entity
  tracking).
- `Client::turn_rate(yaw, pitch)`: the aim's per-tick turn cap (defaults stay 14° / 10.5°;
  still whole mouse counts), `Rotation::with_turn_rate` / `turn_rate`.
- `Client::gui_releases_keys` (default on, see Fixed), `Capabilities::attack_knockback_enchantment`,
  `Inbound::LegacyAttributes` (1.12 / 1.16 movement and attack speed).
- **Item use events** (`ghast-client`, every version): `TickEvents::item_use` lists our use's
  steps as `common::UseEvent`: `Started` (the right button's key handling), `Finished` (the
  server's entity status 9, with the ticks it lasted), `Released` (`release_use_item`) and
  `Interrupted` (slot change, the stack left the hand, drop, 26.x spectator switch, new player
  entity), each with the item id and hand; behind the boxed lazy events block.
- `TickContext::can_click`: whether a click would be refused now (dead, turning, the
  inventory's own reasons) without sending anything.
- `TickContext::press_preview(Button)` → `PressOutcome` (`Entity`, `Block`, `Item`,
  `Nothing`): what a left / right press acts on in this tick's key handling, from the same
  pick the buttons run (the client's pose with the held item; `target_entity` is the server's
  view of it from the sent pose). New `Button` / `PressOutcome` in `hands`, re-exported.
- `ghast_inventory::Events::player_synced` / `window_synced`: the server sent the full
  contents of window 0 / the open window (join, respawn, a rejected click's resync).
- `Inventory::use_equips` / `equip_from_hand`: the right-click armor equip rules per version;
  `Capabilities::use_equip_swings`.
- **Pathfinder movement-only following** (`ghast-pathfinder`):
  `FollowConfig::with_movement_only(true)` leaves the aim to the behaviour (a fight keeps
  looking at its target) and steers with strafe-relative keys for the behaviour's look this
  tick: of the eight key directions the one whose simulated next ticks end closest to the next
  step and keep to the floor; digs, places, doors, gap jumps, ladders and pillars still aim
  while they last (`Follower::aiming`). `Follower::waypoint` / `current_move` (and
  `Controller::waypoint`) expose the point being walked to.
- **Pistons move the player on 1.8.9, 1.12.2 and 1.16.5** (`ghast-physics`, `ghast-client`): the
  client runs the piston itself on the block-action packet (12-block push limit, slime and, on
  1.16.5, honey; broken blocks), moving blocks collide while they travel and push, launch
  (slime) or drag (honey) the player in vanilla's order: the player's tick, the other entities
  (their pushes, rockets), then the moving blocks. 1.12+: the per-tick piston move limit against
  the client's own world time (`update_time`, advanced per tick); 1.16.5: the client's 5-tick
  hold and the moving piston's union shapes; a moving block keeps the connections and shape it
  had where it stood (fences, panes, bars, walls, stairs). 1.8.9: every piston head shares one
  set of bounds (a crosshair ray through a head leaves its plate, a collision query resets it)
  and a replaced moving-piston block entity removes its replacement, as vanilla does.
  New `v1_8` / `v1_12` / `v1_16_5` `Pistons`, `MovingBlock`, `Edits`, `tick_with_pistons`,
  `tick_player_among_pistons`, `Facing`. A world without moving blocks pays nothing.
  Oracle-checked through the real client block entity (`pistons`, `fuzz --pistons true`,
  `piston-facts`, 1.16.5 `piston-shapes`): 1,000,000 fuzz ticks per version with non-full
  blocks, neighbouring entities and world-time packets, physics and engine at 0 differences.
- `TickView::piston_uncertain` / `TickContext::piston_uncertain`: true when the last tick hit a
  piston case the model does not cover (the engine goes on with the model's result and the
  server corrects the world): 1.8.9 a moving stairs, slab, fence, wall, pane, trapdoor or iron
  bars next to the player (their box comes from vanilla's shared block bounds); 1.12.2 / 1.16.5
  a piston next to another tracked entity; 1.16.5 client shape updates after a piston's writes
  and a moving stairs or trapdoor next to the player. Not flagged: on 1.8 a moving head whose
  box comes from a plate the crosshair left on an earlier still tick. Also
  `v1_8::box_is_tracked`, `Pistons::untracked_near`, `Pistons::crosshair` / `head_bounds`,
  `v1_16_5::edits_need_shape_updates` / `follows_neighbours`, `Pistons::touches`.
- **Creative inventory on 1.8.9, 1.12.2 and 1.16.5** (`ghast-inventory`, `ghast-client`): the
  creative screen's inventory and item tabs, delete slot, listener broadcasts, server slots
  while it is open, saved toolbars (1.12.2 / 1.16.5), the pick block key and creative
  middle-click clones in containers, packet for packet as the real client (20,000 oracle cases
  per version, every sent packet byte-identical). `TickContext::set_creative_tab`,
  `creative_menu_click`, `pick_block`, `creative_load_hotbar` (capability `legacy_pick_block`).
  Drags inside the creative screen and picking a stack from outside the hotbar in survival
  (1.12.2 / 1.16.5) are refused.
- **Attack damage and attack speed of held items** on 1.8.9, 1.12.2 and 1.16.5, dumped from the
  jar: `ghast_data::<v>::item_attack(id)`, `Stack::attack(version)` (`None` for a stack with its
  own `AttributeModifiers`; enchantments are not included). Static tables of 320 / 600 / 744
  bytes.
- **Right clicks on blocks follow oracle-proven rules on 1.8.9, 1.12.2 and 1.16.5**
  (`ghast_data::<v>::place`): per hand, whether the block packet is sent,
  swing or item use, the blocks the client sets and the item it uses, byte-identical to the real
  client on every click the rules decide (30,000 oracle clicks per version). 1.8.9 covers most
  block items and items with their own use; 1.12.2 and 1.16.5 cover fewer placements. A click
  the rules do not decide keeps the previous behaviour and its block waits for the server; the
  known packet differences there are listed in `oracle/README.md` (blocks whose 1.8 box comes
  from shared bounds near the player, mushrooms (light level), wall-mounted and multi-block
  items on 1.16.5, buckets and boats).
- `Outbound::PlaceInside`: a block placement whose ray starts inside the clicked block's outline
  (see Fixed); code that handles `Outbound::Place` should handle it too.
- `TickContext::mob_state_known`: whether right clicks on mobs follow the mob's tracked state
  (entity data tracked) or read every mob as fresh.
- `Inventory::held_writes`, `Inventory::damage_held`, `Inventory::finish_into`,
  `ClickPacket::swings`, `Outgoing::Swing`, `Capabilities::own_inventory_passes_keys`,
  `living_flags_drive_use`, `pick_head_yaw`, `invulnerable_eating`.
- Lab: `lab/combat.sh` (`combat_probe`: attacks on mobs and players, a crowd, miss presses,
  armor equips, eating, bow, blocking, the own inventory), `lab/pistons.sh` (`piston_probe`: 15
  piston layouts), `lab/dig-place.sh`; `LAB_EXAMPLES` runs them on another build.

### Changed

- **The turn comes before the key handling, on every version**: vanilla turns the player at
  frame time, so the buttons pick with this tick's look and the movement packet after them
  carries the same look (1.8 picks with the head yaw: the last movement step's yaw with this
  tick's pitch). A tick on which the behaviour attacks or interacts with an entity
  (`TickContext::attack` and friends pick with the sent look) holds the turn; it follows on the
  next tick. Before, an attack could go out with the old look and the packet after it with the
  new one, a sequence no vanilla client sends.

### Fixed

- **Right-click armor equip is predicted** (`ghast-client`, every version): the use puts the
  held piece on at once like the vanilla client, before the server's slot updates (a bot saw
  the slot empty for 1–2 ticks and pressed again). 1.8.9 `ArmorItem.onStartUse`, 1.12.2 /
  1.16.5 `ArmorItem.use` / `ElytraItem.use`: only into an empty armor slot, the hand empties
  (a taken slot: FAIL, 1.9+ tries the off hand); 26.x `Equippable.swapWithEquipmentSlot`: a
  swappable armor-slot item swaps with the worn piece unless it is the same item or carries the
  binding curse outside creative (creative keeps the hand's stack when the slot was empty).
  1.16.5 and 26.x swing the arm on it (SUCCESS), 1.8.9 / 1.12.2 do not. Pumpkins and heads still
  go on only by clicks.
- `TickContext::open_inventory` is refused while turning (`ClickRefused::Turning`), like
  `click`: a screen opened mid-turn refused every click until the player was still.

- **Attack slow-down** (`ghast-client`, every version): `PlayerEntity.attack` runs on the
  client after every attack (`TickContext::attack` and left clicks): a hit the client counts as
  landed (other players, boats, minecarts, end crystals, … — mobs never) with knockback (the
  held item's knockback level on 1.8 – 1.16.5, plus one for a sprint attack, on 1.9+ only at
  full attack strength from the server's attack speed) multiplies the velocity by 0.6 on x / z
  and unsprints before the movement step. Grim predicts it; sprint hits flagged Simulation
  before.
- **Our flags byte** from the server's entity data now sets the sprint flag on 1.8.9 (and on
  1.12.2 / 1.16.5 without an elytra seen), like vanilla's data watcher (the flag, not the sprint
  speed).
- A dead player's movement keys do nothing (`isMovementBlocked`; Simulation flags at every
  death before), and an open screen (window, player inventory, dialog) releases them like
  vanilla's `setScreen` (sprint and sneak end; `Client::gui_releases_keys(false)` keeps the old
  behaviour).
- `hold_turn_on_action` also holds the turn on a tick with a plain item use when the new look
  would pick a block (Grim RotationPlace post-flying).
- The miss delay after an air swing (10 ticks) no longer applies in creative, and on 1.8 a
  block hit on air counts as a miss, like vanilla.
- **Attacks and item use on 1.8.9, 1.12.2 and 1.16.5 match the real client**, checked packet
  for packet through the real key handling (`Combat` oracle cases): what stops a use (1.8 /
  1.12 any replacement of the used hand's stack, in the player tick; 1.16.5 a change of item),
  1.9+ uses started and stopped by the server's living flags, the 1.9+ attack cooldown reset on
  an item change in the player tick, creative digging (start breaks at once, then every 5
  ticks, nothing aborted; a spectator digs nothing), eating while invulnerable (1.8 / 1.12 no,
  1.16.5 yes), 1.12 throwables, the 1.16.5 abilities packet (only the flying bit).
- The client's own stack changes: a food eaten to the end loses one item at the server's finish
  (off hand included), a potion, milk bucket or stew leaves its container, thrown items leave
  the hand at once, a 1.8 bow shot and a 1.8 / 1.12 hit on a player wear the held item.
- A hotbar select right after the server set the held slot sends the server's slot back first
  (the server kept the old slot before).
- **Right clicks on entities**: a click the client handles (armor stand, boat, minecarts, item
  frame, leash knot) no longer also uses the held item; 1.16.5 swings on SUCCESS. Right clicks
  on mobs (leads, saddles, shears, dyes, breeding food, buckets, bones, name tags, villagers)
  send what the real client sends and change the held stack as it does; with entity data
  tracked they follow the mob's state (baby, sheared, colour, saddled, tamed), otherwise a mob
  reads as fresh (`TickContext::mob_state_known`).
- Paintings, item frames and leash knots on 1.8.9, 1.12.2 and 1.16.5 hang where the client puts
  them and have their boxes: they can be hit and interacted with (the pick went through them).
- The pick order of overlapping entities follows the client's chunk-section lists.
- Every crosshair pick uses the pose's eye height (1.12 gliding; 1.16.5 crouching, swimming,
  gliding, riptide).
- 1.8.9: brewing stands and end portal frames are picked with the bounds a playing client has
  (base plate 0.125 / frame 0.8125 high), as vanilla's shared block bounds leave them.
- **Client view of other boats, minecarts, armor stands and passengers** on 1.8.9, 1.12.2 and
  1.16.5 (interpolation steps, seats, the boat's passenger yaw clamp, drawn rotations; 1.16.5
  also interpolates rotations and decides ticking at the client position), bit for bit against
  the `interp` dump.
- 1.16.5: the own inventory screen (survival and creative) passes keys pressed while it is
  open, like vanilla's `passEvents`; keys held through the opening stay released.
- 1.16.5: window clicks that throw or drop items swing the arm first, also when a server window
  replaces a screen with a carried stack; armor with the binding curse comes off in creative
  mode (1.12.2 too).
- 1.14+ block placements carry `insideBlock` (it was always false, on 26.x too).
- 1.8.9: the old seed-planting prediction used the seed twice; right clicks on blocks now come
  from the oracle-proven rules (see Added).

### Notes

- On 1.8 / 1.12 a use restarted by a held button in the tick of a finish ends at the server's
  stack update one tick later, as in the real client, while the server keeps using; release the
  button for one tick on `UseEvent::Finished` (see the client README).
- Lab runs (Paper 1.8.8 / 1.12.2 / 1.16.5 with Grim 2.3.73): combat, item use, inventory,
  placement prediction and held-click mining at 0 flags; pistons at 0 flags on 1.12.2 and
  1.16.5; on 1.8 a piston moving the floor under the player is flagged although the packets
  equal the real client's (oracle cases `lab_*`, `piston_up_under_player_*`).

## 0.4.7 — 2026-11-18

Fixes found by a survival bot on 26.2, the world time, more of the vanilla client's placement
prediction, and new pathfinder moves. Everything is additive.

### Added

- **World time** on every version (`ghast-client`): `TickContext::world_time`,
  `TickView::world_time` and `ghast_ext::Bot::world_time` give a `WorldTime` (game time, the
  dimension's day clock in ticks, its rate; `time_of_day()`, `day()`, `day_frozen()`), from
  `update_time` and counted on between the server's updates like the vanilla client. 1.8.9 –
  1.16.5: a negative day time means the daylight cycle is off. 26.x: the day is the dimension
  type's `default_clock` among the world clocks (none in the nether), with partial ticks and a
  rate of 0 while paused. `ghast-world`: `DimensionType::default_clock`,
  `Registries::world_clocks`, `World::day_clock`.
- **Placed-block prediction** (`ghast-client`): a placement predicted on the client now also
  takes one item off the stack that placed it, like vanilla (not in creative), and blocks
  whose only property is their axis are predicted too (logs, wood, stems, hyphae, quartz and
  purpur pillars, basalt, hay, bone blocks: the clicked face's axis; 1.8.9 / 1.12.2 logs keep
  the item's variant). The 26.x place oracle gained every such block item on each face (348
  cases per version, all identical to the real client, item count included); the legacy rules
  come from those versions' classes.
- **`Entity::is_alive`** (`ghast-entity`, every version): `false` once a living entity died
  (its death event sets the health to 0 like vanilla), also while its body stays tracked for
  the death animation. `ghast_ext::EntityInfo::alive`.
- **`ClickRefused::Dead`**: clicks and opening the inventory are refused while the player is
  dead.
- **Pathfinder moves** (`ghast-pathfinder`):
  - digging straight down with `Config::dig` (`MoveKind::DigDown`): onto the next full floor
    within `max_fall`, never into or next to a liquid, so goals below the player (`Goal::Y`)
    and tree tops are left; digging a staircase down (a descent with digs, no fall damage, goes
    round lava);
  - doors, fence gates and wooden trapdoors: open ones are passed along their thin slab, closed
    wooden ones in the way are clicked open (`MoveKind::Door`; the follower waits for the
    server's answer); iron ones are never clicked;
  - with `Config::place`: bridging over gaps (placing against the side of the floor block,
    sneaking back to the edge) and towering up (`MoveKind::Pillar`: jump, place under the
    feet; it relies on the client's placed-block prediction and places only once the cell is
    clear of the player's box);
  - building moves (towering, bridging, digging down) are taken only when they lead at most
    half a block further from the goal, and a search reaches at most 4096 nodes by placing
    moves, so a goal that cannot be reached ends with `NoPath` quickly instead of using up the
    whole node budget. Detours round walls and low ceilings are covered by tests on every
    version.

### Fixed

- **26.x clicks never completed in `ghast-ext`**: `TickContext::click` returned a ticket that
  matched no result for 26.x `container_click`, so equip, deposit, withdraw, toss and swap
  ended in `ClickTimedOut` although the server applied them. The ticket now carries the click's
  action number. Clicks in the 26.x creative screen, which get no result, return at once.
- **Memory leak in `ghast-ext` since 0.2.2**: every `Bot::with` call kept its result slot
  allocated for the rest of the process, and helpers call it every tick. A bot that ran for
  hours (or looped over failing `goto`s) grew without bound; a three-bot swarm reached
  several gigabytes. Fixed; a test counts the allocations.
- **An attack on a mob that already died**: a killed mob stays tracked for its death
  animation, so a fight loop hit the body once more. `Bot::attack` now answers
  `Error::NoSuchEntity` for it (`ctx.attack` still allows the hit, like vanilla).
- **No world or window actions while dead**: `TickContext::place`, `dig` and `attack` return
  `false`, held buttons do nothing and clicks are refused until the respawn, as the vanilla
  death screen does. A placement written in that window was dropped by a 26.x server without an
  answer and its predicted block stayed on the client.
- `ghast-ext`: "tasks still busy" is logged at debug level (it is normal for loops of `with`
  calls).

## 0.4.6 — 2026-11-17

Older-version parity: what the vanilla client does on 1.8.9, 1.12.2 and 1.16.5 that ghast did
not model yet. Everything is additive. "Oracle-verified" means bit-identical to the real client
classes on the stated number of randomized ticks or clicks.

### Added

- **Minecraft 1.12.1 (protocol 338), 1.16.2 (751) and 1.16.3 (753)**: `GameVersion::V1_12_1`,
  `V1_16_2`, `V1_16_3`, served by the 1.12.2 / 1.16.5 code with their own protocol number
  (1.12.1: VarInt keep-alive ids; `ghast-protocol` module `v1_12_1` on the `v1_12_2` feature,
  table rows 751 / 753 on the `v1_16_5` module). Oracle-verified on their own jars (every golden
  of their row and 1.0 – 1.2 M fuzz ticks give identical records) and lab-tested with Grim.
  1.8.2 – 1.8.8 and 1.16.4 are now oracle-verified on their own jars too (1.16.4 also
  lab-tested); 1.8 and 1.8.1 are listed as protocol only. Known difference: before 1.8.5 the
  movement speed attribute has no upper limit (ghast caps at 1024 on every 1.8.x).
- **Elytra gliding and firework rockets on 1.12.2 and 1.16.5** (`ghast-physics`, `ghast-client`):
  `TickContext::start_gliding` / `is_gliding` now work there. 1.16.5: the client's own glide
  start, the glide pose, creative flight clearing it, attached rockets in entity order. 1.12.2:
  the glide request, the server's flag starting it, the 0.6 box, rockets. 1 M fuzz ticks per
  version, 0 differences, also through the engine; lab-tested with Grim. Not modelled: a glide
  the server starts before the bot's first jump press in the air with an elytra on.
- **Riding boats on 1.8.9, 1.12.2 and 1.16.5** with entity tracking (`v1_8::Boat`,
  `v1_12::Boat`, `v1_16_5::Boat`, `tick_boat`): boarding from the server's attach / passengers
  packet, the client's own boat simulation, the steering packets every tick, the server's
  corrections, dismount. 1 M fuzz ticks per version, 0 differences, also through the engine;
  lab-tested with Grim. On 1.8.9 the boat uses Java's `Math.sin` / `Math.cos`, whose last bit
  depends on the JVM: the oracle replay takes the JVM's values as an input
  (`tick_boat_with`, `JavaTrig`), a running bot uses the platform's.
- **Sitting in minecarts on 1.8.9, 1.12.2 and 1.16.5** with entity tracking: the server moves
  the cart, the client interpolates it, sends look + `steer_vehicle` and (1.16.5) gets off on
  sneak. 1 M fuzz ticks per version, 0 differences, also through the engine; lab-tested with
  Grim.
- **Placed blocks are predicted on every version** (`ghast-client`) for blocks with a single
  full-cube state; 26.x settles them with `block_changed_ack` like vanilla (oracle: about
  12,500 placements per version, 0 differences), older versions with the server's block
  updates. Blocks with placement rules (facing, slabs, stairs, logs; on 1.8.9 / 1.12.2 also
  the variant blocks) are left to the server. New: `ghast_physics::modern::state_collides`,
  `ghast_physics::v1_16_5::state_collides`.
- **Every container menu is predicted on 1.8.9, 1.12.2 and 1.16.5** (`ghast-inventory`), each
  oracle-verified on 20,000+ clicks and lab-tested: brewing stand, enchanting table, beacon,
  furnace fuel slot and shift-click (1.16.5: blast furnace, smoker), mount inventories (saddle,
  horse armor, llama carpets, chest), villager trading (the output the client computes, trade
  use-up, `Inventory::select_trade` / `trade_offers`), the anvil (result, level cost, taking
  it, the rename packet; `Inventory::anvil_rename`, `set_experience_level`, `set_creative`,
  `anvil_cost`, `take_screen_packets`), and on 1.16.5 the smithing table, stonecutter,
  grindstone, loom, cartography table and lectern buttons (`Inventory::click_button`). The
  1.12.2 shulker box is now proven as well. Mount slot rules are read off the tracked mount
  when its window opens; `Inventory::set_mount_rules` / `TickContext::set_mount_rules`
  (`MountRules`, `MountArmor`) override them. New slot kinds: `SlotKind::BeaconPayment`,
  `TradeOutput`. Left to the server: effect choice in the beacon, anvil damage, villager
  restocks, cartography results that need map data.
- **`Interests::RECIPES`** (1.16.5, default off): reads the server's recipes and item tags.
  The menus that need them (furnace, smithing table, stonecutter, beacon payment, llama
  carpets, crafting remainders) refuse a click instead of guessing without it. With the flag,
  the recipe book is kept in a compact form (vanilla: 17.7 kB instead of 239.5 kB per bot) and
  shared between bots that receive the same recipes; switching the flag off frees it
  (`Inventory::clear_server_data`). `RecipeBook::is_declared`.
- **`Client::record` on every version** (1.12.2 and 26.x added): the recordings replay in the
  vanilla client with identical state and movement packets.
- `Capabilities::spectator_block_click_swings` and `spectator_switch_stops_use`.
- A `replay` cargo profile (thin LTO, parallel codegen) for the oracle-cache replays; see
  CONTRIBUTING.md.

### Changed

- Villager offers are read only while a merchant window is open; on 1.8.9 / 1.12.2 other
  plugin channels are skipped without decoding. A raw packet tap does not make the inventory
  decode recipes, tags or offers. A bot that opens no window decodes the same packets as in
  0.4.5 plus the experience packet (the anvil's level check).

### Fixed

- **A refused block break is restored from the server's answer** on 26.x and 1.16.5 (0.4.5)
  is now lab-proven; in addition a broken waterlogged block (and kelp, seagrass) leaves water,
  and the move-back after a refused break or placement uses the block's real collision shape
  for the player (model offset, scaffolding context).
- **1.12.2 elytra**: the packet filter is rebuilt right after the tick and after every packet
  inside a read, so the server's answer to this tick's request is not dropped (the glide never
  started and the server set the bot back every tick). The same rebuild covers a window's
  offers that arrive in the same read as `open_window`.
- 1.8.9 and 1.12.2: the player keeps ticking below y = -64 (the tick used to stop there).
- 1.8.9 / 1.12.2: no `block_place` when vanilla's placement check fails (the spot is not
  replaceable, a full block would overlap the player, or on 1.12.2 with entity tracking a
  living entity, player, boat or shulker stands there); the item use follows as in vanilla.
- A spectator's right click on a block sends the block packet and ends there; switching to
  spectator stops an item use only on 26.x.
- With the immediate-respawn rule the client asks to respawn every tick while dead and no
  screen is open, also when it joined already dead.
- Inventory: a number-key swap of a hotbar slot with itself over the slot limit.
- `ghast-ext`: no unused import in a build without a version feature.

### Known limitations

- Pistons and living mounts (horse, pig, strider) do not move the player on any version.
- Legacy placement prediction has no oracle vectors yet; 1.8.9 / 1.12.2 still send
  `block_place` in some cases vanilla would not (anvils, slabs, support rules, and on 1.8.9
  any entity in the spot).
- Refused as unpredictable: taking a filled map with data from a villager, a grindstone
  result with two curses, anvil names that are not plain text.
- An aim equal to the last rotation the client reported sends no look packet, as in vanilla:
  after a server teleport that changed the rotation, re-aiming at the old angles does not
  reach the server until the rotation changes.

## 0.4.5 — 2026-11-16

### Added

- **1.8.9, 1.12.2 and 1.16.5: the server's resource pack prompt is answered** (`ghast-client`).
  Before, `resource_pack_send` was not decoded on these versions and the bot never answered,
  so servers that need a pack could kick it. Now the bot answers like the vanilla client with
  the server entry's pack policy set (`ClientPlayNetworkHandler.onResourcePackSend`): accepted
  then loaded, or declined, by the existing `Client::accept_required_resource_packs` (default
  on; these versions have no "required" flag, so the option decides for every pack). Nothing
  is downloaded. A `level://` pack and, on 1.12.2 / 1.16.5, a URL the vanilla check rejects
  are answered "failed download" alone; the 1.8 answer echoes the pack hash. New (sealed
  trait, defaulted): `ClientVersion::resource_pack`. No engine change (engine bench unchanged).
- **Drop and swap-hands keys on every version** (`ghast-client`, `ghast-inventory`).
  `TickContext::drop_held(whole_stack)` and `TickContext::swap_hands()` do what the vanilla
  keys do outside a screen (`MinecraftClient.handleInputEvents`): a `block_dig` / player action
  "drop item" (4) or "drop all items" (3), or on 1.9+ "swap held items" (6), at the origin
  facing down, written at once in call order like the other actions. 1.16.5 and 26.x predict
  the drop as vanilla does (`ClientPlayerEntity.dropSelectedItem`, `LocalPlayer.drop`): the
  item leaves the held slot before the server's `set_slot` and, when one did, the main arm
  swings after the drop; 1.8.9 and 1.12.2 only send the packet. The swap predicts nothing.
  Refused while a screen is open, dead or in spectator mode (and the swap on 1.8.9). New:
  `DigStatus::DropStack`, `DropItem`, `SwapHands`, `Capabilities::drop_prediction`,
  `Inventory::drop_held`.
- **An item use ends when its hand no longer holds the item** (`ghast-client`): 1.16.5
  `LivingEntity.tickActiveItemStack` and 26.1 `updatingUsingItem` end it silently in the player
  tick (a dropped stack, a swap's slot updates, any other slot update that changes the item);
  ghast kept "using" until the button was released (slowed movement). 1.8.9 / 1.12.2 end it
  on any slot update of that hand (stack identity); the item-change part is modelled there too.
- **1.12.2: entities push the player and boats / shulkers are solid, as on the vanilla
  client** (`ghast-physics`, `ghast-client`). Vanilla 1.12.2 pushes the local player on the
  client (`LivingEntity.tickCramming`, `OtherClientPlayerEntity.tickMovement`, `BoatEntity.tick`;
  only the main player is pushable there) and collides it with boats and live shulkers in
  `World.doesBoxCollide`; ghast did neither on 1.12.2. With entity tracking on, the 1.12.2 sim
  now keeps the client-side positions of the entities that matter (interpolation over 3 ticks,
  10 for boats, teleports under 1/32 block ignored), pushes the player after its tick in spawn
  order (bats, parrots, armor stands and spectator players do not push; team collision rules
  from the `teams` packet, by profile name for players), adds boat and shulker boxes to the
  player's collision query (a boat destroyed by a packet still collides for that tick) and
  breaks the lily pads a boat touches. New in `ghast-physics::v1_12`: `tick_in`, `push_by`,
  `Pusher`, `PushKind`, `push_kind`, `collides`, `lily_pads_broken_by_boat`.
  `Capabilities::client_entity_push` is now true for 1.12.2 (so `Interests::ENTITIES` alone also
  keeps the names-only tab list there). Proof: the new oracle case kind `entities` (23 hand
  cases + 60 fuzz cases, `tests/golden/1.12.2/entities.jsonl.gz`) replays with 0 differences
  through the physics and through the engine, and a 2.0 M tick cached fuzz with 0 differences
  through both. Cost: none without tracked entities (engine bench 18,324 → 18,325
  instructions per tick); about 100 instructions per tick per tracked entity near the player.
  Riding (the bot or the other entity) and open shulkers are not modelled.
- **1.16.5: entities push the player and boats / shulkers are solid, as on the vanilla
  client** (`ghast-physics`, `ghast-entity`, `ghast-client`). Vanilla 1.16.5 pushes the local
  player on the client (`LivingEntity.tickCramming`, `OtherClientPlayerEntity.tickMovement`,
  `BoatEntity.tick`) and collides it with boats and live shulkers (`Entity.isCollidable`);
  ghast did neither on 1.16.5. With entity tracking on, the 1.16.5 tracker now keeps the
  client-side positions and boxes of the entities (interpolation over 3 ticks, 10 for boats,
  none for shulkers; boxes anchored as the client resizes them) and their order in the client
  world's entity map, and the sim pushes the player in that order, before or after its own
  tick as on the client (bats, parrots, armor stands, vexes, ender dragons and spectator
  players do not push; team collision rules by profile name), adds boat and shulker boxes to
  every collision query (movement, sneaking at an edge, pose changes, auto-jump) and applies
  them in the client's order relative to blocks. New in `ghast-physics::v1_16_5`: `tick_in`,
  `push_by`, `Pusher`, `PushKind`, `push_kind`, `collides`.
  `Capabilities::client_entity_push` is now true for 1.16.5 (so `Interests::ENTITIES` alone
  also keeps the names-only tab list there). Proof: the new oracle case kind `entities` (74
  cases, 3,989 ticks, `tests/golden/1.16.5/entities.jsonl.gz`) replays with 0 differences
  through the physics and through the engine (tick order, client boxes, velocity and packets,
  with and without the metadata store), and a 1.0 M tick cached fuzz with 0 differences
  through the physics. Not modelled: riding (the bot or the other entity), an opening shulker
  moving the player, and entities that move themselves on the client (squids, ghasts,
  phantoms are left out of the oracle cases).
- **1.16.5: lava pushes harder in the nether, as on the vanilla client** (`ghast-physics`,
  `ghast-client`). Vanilla 1.16.5 moves an entity in flowing lava with 0.007 per tick in an
  ultrawarm dimension and 0.0023333 elsewhere (`Entity.updateWaterState`); ghast always used
  the overworld value. The 1.16.5 sim now reads the `ultrawarm` flag of the dimension type in
  the join packet (and in a respawn into another world; a respawn into the same world keeps
  it, as `ClientPlayNetworkHandler.onPlayerRespawn` does) and runs the extended tick there.
  Nothing else in the 1.16.5 player's movement reads the dimension type. New in
  `ghast-physics::v1_16_5`: `PlayerExt` (`#[non_exhaustive]`, `ultrawarm`) and `tick_ext`.
  Proof: the new oracle case kind `nether` (8 hand cases + 100 fuzz cases, 6,329 ticks,
  `tests/golden/1.16.5/nether.jsonl.gz`) replays with 0 differences through the physics and
  through the engine (dimension from a real join packet, with and without entity tracking),
  and a 1.0 M tick cached fuzz with 0 differences through the physics. Cost: none outside an
  ultrawarm dimension (engine bench unchanged within ±1 instruction per tick).
- **1.16.5: riptide, as on the vanilla client** (`ghast-physics`, `ghast-client`). A trident
  with Riptide now works on 1.16.5 like vanilla: `TridentItem.use` refuses it out of water
  and rain (the held use key retries every 4 ticks), releasing it after at least 10 ticks
  launches the player on the client (`TridentItem.onStoppedUsing`: the push
  `3 * (1 + level) / 4` along the look in `float`, a 1.2-block move up on the ground, the
  20-tick spin counter), the counter ends on a horizontal collision or when the spin sweeps a
  living entity (which also reverses the motion, ×−0.2; other entities in the swept box keep
  a collision from ending it), and the spin pose (0.6 high) follows the server's living
  entity flag 4. The rain check follows `World.hasRain`: the rain gradient from the weather
  game events, sky light in the dimension, the biome at the block through the client's
  voronoi zoom (precipitation and base temperature; with `WorldConfig::biomes` on, otherwise
  every biome counts as rainy) and the motion-blocking column above. The sim reads our own
  entity data once a riptide trident was held (the packet filter grows by `entity_metadata`
  then). New in `ghast-physics::v1_16_5`: `riptide`, `in_water_or_rain`, `OtherEntity`,
  `Surroundings::others` / `with_others`, `PlayerExt::{spin_attack, riptide_ticks,
  apply_living_flags}`. The spin pose (vanilla `SPIN_ATTACK`) is held as `Pose::FallFlying`,
  which has the same box and eye height (the 1.16.5 physics never glides); `PlayerExt::spin_attack`
  says which it is, and the spin's behaviour is keyed on it. Proof: the
  new oracle case kind `riptide` (18 hand cases + 100 fuzz cases, 6,799 ticks,
  `tests/golden/1.16.5/riptide.jsonl.gz`) replays with 0 differences through the physics and
  through the engine (with entity tracking; a case ends where the player uses the trident
  while looking at a block, which the oracle does not do), and a 1.0 M tick cached fuzz with 0
  differences through the physics (524,602 of its ticks through the engine). Cost: none
  without a use or a riptide trident (engine bench unchanged within ±2 instructions per tick
  on every version). Not modelled: an other player hit by the spin while we sprint with a full
  attack cooldown or a knockback trident (vanilla then also scales our motion by 0.6 and stops
  sprinting), the height-adjusted biome temperature (cold biomes above y ≈ 94 snow instead of
  rain), sky light below 15 under blocks that do not block motion (cobwebs), and the spin's hits
  without entity tracking.
- **Oracle (1.16.5): real height maps, the use key's retry, rotation before the keys**
  (`oracle`). The harness's chunks now carry the `WORLD_SURFACE` and `MOTION_BLOCKING` height
  maps a server sends (before they were empty, so rain reached everywhere), the use key retries
  every 4 ticks while held (`MinecraftClient.itemUseCooldown`) and the tick's rotation is set
  before the key handling. No existing golden file changed.
- **Oracle (1.16.5): the entity cases are deterministic** (`oracle`, `tests/golden`). The
  harness now sends an item entity's velocity right after its spawn, as a server's
  `EntityTrackerEntry.sendPackets` does; before, the client item kept the random velocity of its
  constructor and `entities.jsonl.gz` changed from run to run (only the item records; the
  player's states and packets are unchanged, so every replay result stays the same).

### Fixed

- **26.1 / 26.2: a break the server refuses no longer leaves "ghost air"** (`ghast-client`).
  A block broken on the client stayed air until a block update said otherwise, but a server
  does not have to send one when it refuses or delays a break: it can answer with
  `block_changed_ack` alone, and the vanilla client then puts its remembered state back. ghast did not
  read that packet, so a long-running digger could end up with permanent air in its own world
  (the crosshair passed through blocks that were there; reconnecting fixed it). Now the sim
  keeps vanilla's `BlockStatePredictionHandler`: each broken block remembers the server's state
  under the prediction sequence of its dig packet; `block_update` and `section_blocks_update`
  for a predicted block only replace that remembered state (other positions change at once);
  `block_changed_ack` ends every prediction up to its sequence and restores the remembered
  state (`ClientLevel.syncBlockState`), moving the player back to where it was at the prediction
  when the restored block would hold it (not after a later server teleport). A new level (join,
  respawn into another dimension) starts with no predictions.
- **1.16.5: the server's dig answers are applied** (`ghast-client`). The vanilla client
  records every dig start / abort / finish with the player's position and applies the server's
  `acknowledge_player_digging` (`ClientPlayerInteractionManager.processPlayerActionResponse`):
  when the block differs from the answer's state, the answer's state is set unless it approves a
  start the client recorded, and the player moves back if the block would hold it. ghast ignored
  the packet, so a refused break stayed air here too. 1.8.9 and 1.12.2 have no such answer (the
  server sends a block change) and are unchanged.

## 0.4.4 — 2026-11-15

Additive only: every 0.4.3 API stays. Many bots in one process (`Swarm`, `SharedChunks`) and less
memory per bot for everyone; the fixes below change behaviour on 26.1 / 26.2 only.

### Added

- **`Swarm`: many bots in one process** (`ghast-client`, re-exported by `ghast`). N worker
  threads (default: 1), each with its own current-thread tokio runtime and
  `LocalSet`; `Swarm::spawn(|bot| async move { ... })` sends the closure to the least-loaded
  worker (ties round-robin), where it runs, so the bot's future need not be `Send`. Builder:
  worker count, join delay (minimum spacing between bot starts across the swarm), thread name
  prefix, drop grace. `BotHandle`: `stop`, `join` (async, any runtime), `join_blocking`;
  results are `Result<T, BotError>` (`Panicked`, `NotStarted`, `Aborted`): a panicking bot only
  ends itself. `BotContext::stopped()` is the future for `Client::run_until`.
  `Swarm::stop_all`, `Swarm::shutdown(grace)` (stop, wait, abort the rest, join the threads;
  `ShutdownReport`), and a bounded `Drop`. Handles work after the swarm is dropped. Nothing in
  `Client` or the tick loop changed; the only new dependency is tokio's `sync` feature.
- **`SharedChunks`: one copy of identical chunk sections for many bots** (`ghast-world`,
  `Client::shared_chunks`, opt-in, 26.1 / 26.2). Bots in one area share each identical
  16×16×16 section's block storage instead of holding one copy each. Sharing is per section and
  copy on write: a block change (server update or local prediction) never writes to storage
  another bot reads, so no bot sees another bot's packets (see the next entry for what a
  changed section becomes). The key is a 128-bit keyed hash of
  the section's exact chunk-packet bytes (a skip pass finds them); a section already in the store
  is not decoded at all. The store holds weak references and removes an entry when the last
  holder drops it. Reads stay one pointer hop with no lock; the store's lock is taken while a
  chunk is decoded and when a last holder lets go. Uniform sections, biomes and block entities
  stay per world (the modern worlds keep no light). New
  API: `SharedChunks` (`new`, `sections`, `heap_bytes`, `same_store`), `v26_x::World::
  set_shared_chunks` / `shared_chunks`, `paletted::Section::{Shared1, Shared2, Shared4, Shared8,
  SharedDirect}` with `paletted::Shared` and `Section::is_shared` (the enum is
  `#[non_exhaustive]`; a shared section's `heap_bytes` is 0, the store counts it once).
  The 1.8.9 / 1.12.2 / 1.16.5 worlds ignore the option.
- **`SharedChunks` keeps changed sections and whole columns shared; less memory per world**
  (`ghast-world`, 26.1 / 26.2).
  - A block change in a shared section moves that world to the section with the new content,
    looked up in the store by a content key and copied only when no world holds it yet. Bots
    that receive the same block updates keep one copy (before, each got its own copy of every
    section the server touched). The content key is the XOR over the 4096 blocks of a keyed
    128-bit hash of (protocol, index, state): a change moves it by two hashes, the order of the
    changes does not matter, and a `section_blocks_update` is applied in one step. A world that
    is the only holder changes the storage in place and moves it to its new key. A uniform
    section that gets a block joins the store the same way. Sections a world decoded without a
    store, or holds through another store, stay its own.
  - The per-column array of section handles is shared between worlds whose columns hold the
    same sections (`Arc<[Section]>`, never written while another handle exists). A chunk
    packet for a column another world already holds costs one store lookup.
  - Without a store too: the column table's slot shrank from 72 to 32 bytes (the position is
    no longer stored next to the key, in every version's world; biomes and block entities of
    the modern columns are behind one pointer that most columns do not have), and the decode
    scratch table (two bytes per block state) is one per thread instead of one per world.
  - Reads: `View` and `World::block_state` take one unsigned compare for both ends of the
    height, and a uniform section answers without computing the block index. Engine bench,
    instructions per tick, same tree with and without this entry: 1.8.9 11,800 → 11,783;
    1.12.2 18,372 → 18,323; 1.16.5 39,775 → 39,738; 26.1 36,236 → 35,890; 26.2 36,320 →
    35,969 (the same with sharing on). Chunk decode does not allocate for biomes it does not
    keep.
  - New API: `SharedChunks::columns`, `paletted::Section::get_at`. `Shared::holders` counts
    handles (section arrays), not worlds. `ColumnMap::table_bytes` counts the table's buckets
    (it counted the usable capacity).
- The block read chain of the modern worlds and the physics' per-tick block cache are always
  inlined (they were left to the compiler's size heuristic). Engine bench, instructions per
  tick: 1.8.9 12,494 → 11,792; 1.12.2 19,593 → 18,361; 1.16.5 40,462 → 39,771; 26.1
  36,317 → 36,234; 26.2 36,396 → 36,318 (the same with sharing on). Outbound packet digests
  unchanged.
- **Smaller tracked entities** (`ghast-entity`, every version; no API change). An entity's
  metadata is one exact-size block instead of a vector with spare room (a vector's first
  growth reserved four 112-byte entries); passengers, leash and effects sit behind one pointer
  that most entities never allocate; the vehicle id is packed. `Entity` is 168 bytes instead
  of 232, its map slot 176 instead of 240. A 26.1 player with the two metadata entries a server
  sends at spawn costs 520 bytes instead of 808 (slot + heap), a zombie with one entry 408; a
  test pins both (296 bytes for the player with `Config::metadata` off). The entity map, the
  tick-order map, the loaded-column set and the tab list give memory back once they hold under a
  quarter of their capacity (a crowd left), and a growth forced only by deletion markers (a
  steady crowd with fresh ids used to double the entity map) is undone at once; tick-order
  numbers are stored as `u32` (renumbered, order kept, after 2³² − 1 entries).
- **Names-only tab list** (`ghast-entity`, every version): `Config::player_names` (with
  `player_list` off) reads the tab-list packets but keeps only each entry's profile name, game
  mode and (26.x) tab-list object generation, inline: a 48-byte map slot, about 62 bytes per
  entry at 100 entries, against a 120-byte slot plus heap strings for a full `PlayerInfo`.
  `Config::reads_tab_list`. Answered from either list: `Entities::player_name`, new
  `Entities::tab_name` / `tab_game_mode` / `tab_len`, and on 26.x the new
  `Tracker::scoreboard_name` (the profile name the player entity spawned with, kept after its
  entry leaves the tab list, as vanilla keeps the `GameProfile`), `Tracker::game_mode` and
  `Tracker::is_spectator` (vanilla `getPlayerInfo`: an entity that looked its entry up keeps its
  last game mode). With either list, 26.x refuses a player spawn whose profile is not in the tab
  list (vanilla); with both off every spawn is kept, as before.
- `v26_1::alive` / `v26_2::alive` (`ghast-entity`): vanilla `LivingEntity.isAlive` from the
  health the server sent (NaN and ≤ 0 are dead), also with `Config::metadata` off. Instructions
  per packet on the entity benches are the same or lower (26.1 stream −1.3%, 26.1 metadata
  −2.3%, 1.16.5 stream −0.8%); engine bench unchanged (26.1 with 100 entities −0.2%).
- **Less memory per connection** (`ghast-protocol`, `ghast-inventory`, `ghast-client`; no
  behaviour change). The zlib inflater (~47 KB) and the compressor states are per thread
  instead of per `FrameDecoder` / `FrameEncoder` (they are reset before each use). The receive
  buffer is 8 KB instead of growing to 32 KB: reads ask only for the room they need, and a
  buffer grown for a large frame (a 2 MB chunk packet) goes back to 8 KB once 64 frames in a
  row fit again; the send buffers start at 256 bytes. Login and configuration frames are
  copied out of the receive buffer (`FrameDecoder::set_detach_frames`, `FrameDecoder::rehome`
  at the switch to play), and the stack of a single-slot packet copies its components / NBT
  (`ComponentPatch::detach`, `RawNbt::detach`), so data kept from them no longer keeps a whole
  receive buffer alive. New `FrameDecoder::reserve_read` (the read path of the client and of
  `io::FramedReader`). 26.x: the click-hash registry names (`HashRegistries`, now one `Arc`),
  the kept tags, the enchantment registry and the recipe bytes are stored once per process for
  all clients that received the same content (matched by content at join; lookups take no
  lock). The session future no longer carries a 16 KB stack array (the close drain buffer is
  allocated when closing). The kept login / respawn packets and the last-seen chat
  signatures are copies, and the 26.x command tree (kept compressed) is shared per process
  too. New module `ghast_protocol::intern` (`shared`, `bytes`).
- At most 64 dialog events are kept between two behaviour ticks (the open dialog stays current).
- **`Interests::ENTITY_TRACKING`** (`ghast-client`): entity tracking without the generic
  metadata store, roughly 450 bytes less per tracked entity. Only the generic metadata
  accessors (health, flags, custom names, raw values) return nothing; item entities keep their
  stack, and what physics, pushes and picking read is unchanged (the 26.1 entity oracle replay
  passes with it). `Interests::ENTITIES` is unchanged and keeps the metadata.
- `swarm` example: N wandering bots in one process (`--count`, `--workers`, `--join-delay-ms`).
- README: "Running many bots".

### Fixed

- 26.1 / 26.2 (only with `WorldConfig::block_entities`): a stored block entity's NBT was
  a slice of the packet it came in, which kept the whole chunk packet (or read buffer) alive.
  It is a copy of its own now, as documented and as in the older worlds.
- 26.1 / 26.2: with `Interests::ENTITIES` but without `Interests::PLAYER_LIST`, a
  player pushing the local player was judged by the teams of its UUID instead of its profile
  name, so a team collision rule other than `always` was misapplied, and a spectator player
  pushed. The 26.x tracker now keeps the names-only tab list of `ghast-entity`
  (`Config::player_names`: name and game mode per entry) when the full one is off (new
  capability `Capabilities::client_entity_push`; 1.8.9 – 1.16.5, whose clients do not push the
  player, still decode no `player_info` without `PLAYER_LIST`); the team
  check uses the profile name, spectator players no longer push (vanilla: `noPhysics`), and a
  player spawn without a tab-list profile is skipped as in vanilla. `TickContext::entities`
  still lists no tab list unless `PLAYER_LIST` is asked for.
- 26.1 / 26.2: a shulker whose health is NaN collided with the player; it now
  follows vanilla's `isAlive` (`ghast_entity::v26_x::alive`).

## 0.4.3 — 2026-11-13

Additive only: every 0.4.2 API stays, and nothing changes unless a new option is used.

### Added

- **Entity push switch** in `ghast-client`: `Client::entity_push(bool)` (default on, as in
  vanilla) and, at run time from a behaviour, `TickContext::set_entity_push` /
  `TickContext::entity_push`. Off keeps entity tracking (crosshair, attack, interact) but other
  entities no longer push the player. Off is not vanilla: a vanilla client always applies these
  pushes. On 1.8.9, 1.12.2 and 1.16.5 the client never pushes the player, so the switch does
  nothing there.
- **Server dialogs (26.1, 26.2)** in `ghast-client`, opt-in with `Interests::DIALOGS`: module
  `dialog` (the decoded `Dialog` with its body, inputs, buttons and actions; `DialogAnswer`,
  `InputValue`, `DialogOutcome`, `DialogSent`, `CommandCheck`, `DialogRefused`, `DialogEvent`).
  In play: `TickContext::dialog_events`, `TickContext::dialog` and `TickContext::answer_dialog`; in the
  configuration state: `Behavior::configuration_dialog` (default `None`). An answer sends what
  the vanilla client sends for that button or Escape: `custom_click_action` (with the inputs
  added to the payload in vanilla's order), the command as an unsigned `chat_command` when
  vanilla would send it without asking (checked against the server's command tree; otherwise
  held, or sent with `DialogAnswer::confirm_commands`), nothing for client-only actions; a
  `show_dialog` action opens the next dialog. Checked byte for byte against answers written by
  the vanilla client classes (`tests/golden/26.2/dialog_answers.txt`, generator in
  `oracle/dialogs/`) and through the whole client against replayed vanilla server sessions.
- **Raw serverbound packets** from a behaviour (every version): `TickContext::send_raw(id, body)`
  and `TickContext::send_packet(&packet)` (a generated serverbound play packet of the session's
  version; others are refused) queue a packet in call order with the other actions, before the
  tick's movement packet. An escape hatch: the client does not look at these packets, so their
  protocol correctness is the caller's job. `common::Outbound::Raw`.
- **What the client sent, for behaviours**: `TickView::outbound` (in `Behavior::after_tick`:
  the tick's serverbound packets in write order, digs with their status, block and face) and
  `TickContext::prediction_sequence` / `TickView::prediction_sequence` (26.1+: the
  block-prediction sequence number of the last predicting packet written, the number
  `block_changed_ack` answers with; `None` before 1.19). Nothing is copied or kept for them.
- Example `dialog` (the facade's examples): prints every dialog and answers it with a chosen
  button and typed input values.
- `common::{Inbound, ConfigInbound}::{ShowDialog, ClearDialog}`,
  `common::{Outbound, ConfigOutbound}::CustomClickAction` and `common::Outbound::DialogCommand`.

### Changed

- Docs: the `hands` module docs describe the one state machine with its 1.8 and 1.9+ rules
  (they still said 1.9+ was not modelled); `set_buttons`, `target()` and the client README's
  digging section say plainly that without `Interests::ENTITIES` the crosshair looks through
  players and mobs and nothing pushes the bot.
- A configuration-state dialog that no behaviour answers is logged as a warning (a server
  waiting for the answer would otherwise stall the login without a word); other configuration
  packets the client does not handle are logged at debug level.

### Fixed

- `scripts/package-check.sh` reads the packages from the actual target directory
  (`CARGO_TARGET_DIR` or a cargo config), not always `target/`.

### Known limitations

- A dialog shown in the **configuration state** is covered only by the fake-server test (vanilla
  commands cannot show one there); play-state dialogs were also checked live on a Paper 26.2
  lab.
- The **command check** (whether vanilla would send a dialog's command without asking) is
  modelled on the server's command tree and unit-tested, but not checked against vanilla's
  Brigadier with oracle vectors.
- Not modelled: a vanilla player's movement keys and buttons are up while a dialog screen is
  open (ghast leaves that to the behaviour); the multi-line input's line limit; server links in
  a `server_links` dialog; `#tag` dialog lists.
- The generated `ghast_protocol::v26_1` / `v26_2` `CustomClickAction` packet types keep
  minecraft-data's layout, which is not the wire layout; the client writes the packet itself.
  Fixing the generated type is a breaking change and waits for 0.5.0.

## 0.4.2 — 2026-11-13

Minecraft **26.2 (protocol 776)**; 26.2 is the only game version with protocol 776 so far. Additive
only: every 0.4.1 API stays.

### Added

- **Minecraft 26.2 protocol (776)** in `ghast-protocol`: module `v26_2`, feature `v26_2` (on by
  default), version table row 776 → 26.2. minecraft-data has no 26.2 data yet, so the packets are
  generated from its 26.1 data plus a reviewed delta (`codegen/protocol/delta/776.json`: each
  change names the vanilla 26.2 code it follows): the session id after the login profile,
  `onlineMode` in the play `login`, the new team parameter order with an optional team colour,
  `spectator_action` (replaces `spectate_entity`), the geyser particles, the
  `sulfur_cube_content` component, and the 26.2 particle, component, attribute and command
  parser ids. 487 of the 573 definitions are shared with older protocols. Packet ids are checked
  against the 26.2 server's packet report; a capture from a vanilla 26.2 server (status, login,
  configuration, play) decodes strictly and re-encodes byte-identically
  (`tests/capture_26_2.rs`); example `login_26_2`.
- `slot::v775::ComponentPatch` / `ItemStack` also hold 26.2 stacks: `read_776`, `decode_776`,
  `decode_all_776`, `from_parts_776`, `ComponentPatch::protocol`.
- **26.2 data** in `ghast-data` (`v26_2`, feature `v26_2`, on by default): blocks, states,
  properties, collision and crosshair shapes, items, tools, dig facts and entities from the real
  26.2 jar (oracle dumps in `tests/golden/26.2/`); display fields minecraft-data lacks for 26.2
  are its 26.1 values by name plus a reviewed table for the new blocks, items and the sulfur
  cube. Same API as `v26_1`; the movement types (`StatePhys`, `BlockKind`, `block_flags`,
  `state_flags`, `VoxelShapeRef`, `VoxelClass`) are one type shared by both, and so are the shape
  tables. 26.2 `BlockData` / `ItemData` rows hold no pointers (no `name` / `display_name`
  fields); `Block::name` / `display_name` and `Item::name` / `display_name` read them, and are
  new on `v26_1` too.
- **26.2 world** in `ghast-world` (`v26_2`, feature `v26_2`): the 26.1 world over the 26.2 block
  states and packets; checked against a vanilla 26.2 server (every chunk of a capture, 1576
  block probes confirmed by the server).
- **26.2 movement** in `ghast-physics`: rule set `modern::V26_2` (feature `v26_2`, on by
  default) over `ghast_data::v26_2`, bit-exact against the vanilla 26.2 oracle (all 26.2 movement
  goldens; 16.2 M cached fuzz ticks at 0 diffs, incl. 1.0 M of restitution fuzz; 3200 golden
  crosshair rays identical). 26.2 is the 26.1 row plus one structural
  change behind the new defaulted `Rules::RESTITUTION`: `Entity.restituteMovementAfterCollisions`
  (colliding axes reflected by the `bounciness` attribute, landing on slime (1) / beds (0.75,
  ×0.8 for a boat), gravity and drag compensation, no bounce when sneaking or on honey) and the
  `friction_modifier` / `air_drag_modifier` attributes. New: `modern::MovementAttributes`
  (`PlayerExt::attributes`, `get_mut(name)`; read by the extended ticks), `MemoryWorld262`,
  `memory_world_26_2`, per-field `Rules` methods (`friction`, `speed_factor`, `jump_factor`,
  `block_flags`, `offset`, `block_name`; defaulted from `Rules::block`), `pick::v26_2`.
- **Oracle**: one shared modern harness (`oracle/src/modern`, formerly `oracle/src/mc_26_1`)
  compiled per version with a small per-version shim (`Compat`); the 26.1 goldens it produces are
  content-identical to 0.4.1's (the 26.1 `entities` golden gains one case,
  `push_large_scale_section_reach`, for the boat-push fix below). `tests/golden/26.2/` (29 files, incl. `fuzz_restitution_seed1`;
  `scenarios` has 108 scenarios, among them 20 restitution and movement-attribute scenarios and
  15 idle drops onto slime (6 – 30 blocks) and a bed).
- **26.2 entity tracking** in `ghast-entity`: `v26_2::Tracker` (feature `v26_2`, on by default),
  the 26.1 tracker source compiled a second time over `ghast_protocol::v26_2` /
  `ghast_data::v26_2` (26.2 entity ids, the sulfur cube, sizes, `SCALE_ATTRIBUTE` = 30, the 776
  slot codec); same API as `v26_1`. Replays `tests/golden/26.2/entity_tracking.jsonl.gz` with
  every field equal (1728 ticks, 7266 packets, 305,600 fields; like 26.1, the tick order differs
  only around riding entities: 3306 of 3456 ticks equal) and the vanilla 26.2 capture.
- **26.2 inventory** in `ghast-inventory` (`Version::V26_2`, feature `v26_2`, on by default):
  click prediction for every menu, creative screen, hashed click stacks (incl. the new
  `sulfur_cube_content`), item facts from the 26.2 reports. Proven like 26.1: the 26.2 click
  vectors (23,963 golden and 237,292 cached clicks) and creative vectors (19,259 packets)
  byte-identical, 0 differences; the real client's hashes of 4,000 stacks (108 of 111 component kinds) exact. One modern
  implementation over per-version tables: components are handled as canonical kinds mapped to
  each version's wire ids at compile time.
- `ghast-inventory` version-neutral modern API (dispatches on the inventory's version):
  `Inventory::{apply_raw_modern, encode_modern, encode_creative_modern, on_open_screen_modern,
  on_registry_data_modern, on_update_tags_modern, on_merchant_offers_modern,
  on_mount_screen_modern, set_registries_modern, registries_modern, set_creative_modern,
  anvil_rename_modern, select_loom_pattern_modern, select_trade_modern, …}`,
  `Window::menu_modern`, `Version::is_modern`, and module `modern` (functions taking a
  `Version`: `item_name`, `item_id`, `defaults`, `component_id`, `component_name`, `menu_name`,
  `window_kind`, `item_use`, `component_hash`, `hash_covers`, `packet_ids`, …). The 0.4.1
  `_26_1` methods and `v26_1` functions stay and are aliases.
- **Minecraft 26.2 in the client** (`ghast-client`, `ghast`): `GameVersion::V26_2` (`"26.2"`,
  `"776"`), feature `v26_2` (on by default, forwarded by the facade, `ghast-ext`,
  `ghast-pathfinder` and `ghast-viewer`), capability row = 26.1's with the `V26_2` physics and
  the 26.2 data. The modern client is now written once and compiled per version (a small row
  module per version; no run-time version branches), and ids that versions renumber are
  resolved by name. 26.2 deltas: the play login's `onlineMode` decides whether a chat session
  starts; the new team parameter order; the movement attributes `bounciness`,
  `friction_modifier`, `air_drag_modifier`. Every 26.1 engine replay of the oracle goldens also
  runs on 26.2 (joins, teleports, elytra, riptide, entities, border, nether, boats, minecarts,
  item use, entity pick, `player_loaded`, signed chat, login encryption), plus the idle slime /
  bed drop scenarios, packet for packet. Lab: every 26.1 lab script passes on a Paper 26.2 +
  Grim 2.3.74 lab with 0 flags (one new documented Grim corner case, below).
- `ghast-pathfinder`: `Version::V26_2` (its jump table measured with the 26.2 physics);
  `ghast-viewer`: draws 26.2 sessions (module `v26_2`, feature `v26_2`); `ghast-ext`: 26.2 block,
  item and entity names.
- `Client::force_step_position` (Grim compatibility, off by default) now also works on 26.1
  and 26.2.
- Lab: a 26.2 lab (Paper 26.2 build 135, Grim 2.3.74, `127.0.0.1:25634`); the 26.x scripts take
  `LAB_VER=26.2` (proxy switch, online mode, entities, elytra, riptide, transfers).

### Changed

- **Build cost of every version.** The modern client, physics, inventory and tracker are one
  source compiled once per modern version, so the default (every-version) build carries two
  modern copies. Stripped `afk` example, release profile, x86-64, 2026-11-13: every version
  7.94 MB (0.4.1: 6.25 MB), 26.1 only 4.16 MB (0.4.1: 4.13 MB), 26.2 only 4.00 MB. Idle AFK bot
  (RSS / private dirty): every-version build 8.56 / 2.26 MB on 26.1 (0.4.1: 8.08 / 2.21 MB; the
  difference is file-backed code pages) and 8.98 / 2.28 MB on 26.2; single-version builds
  6.66 / 1.85 MB (26.1) and 6.50 / 1.68 MB (26.2). A bot that joins one server version should
  build only that version (`default-features = false, features = ["v26_2", …]`; see the README's
  Cargo features).
- `ghast_protocol::defs::p776` is `#[doc(hidden)]`: its shared definitions are not a stability
  promise; name 26.2 packets through `ghast_protocol::v26_2`. Switch enums and id newtypes of
  definition modules newer than the last published protocol (775) are `#[non_exhaustive]` (id
  newtypes gain `new()`).
- `ghast-physics`: `ModernMemoryWorld` decodes block states when they are stored, not on every
  read (a second modern row stopped the decode function pointer from being folded; the plain
  26.1 tick on the memory world is now about 1 % cheaper than in 0.4.1).

### Fixed

Both are behaviour corrections of the modern core, so they change **26.1** as well as 26.2; all
26.1 goldens and the 12.2 M cached 26.1 fuzz ticks still replay with 0 diffs.

- `ghast-physics` modern core (26.1 and 26.2): a boat pushes the player only when its push query
  reaches the player's entity section (`Level.getEntities` visits the sections of the query box
  grown by 2 blocks horizontally and 4 downwards); a scaled-up player overlapping a boat far from
  its own section is not pushed. Mob pushes are unaffected (the client tests the local player's
  box directly). New `modern::section_query_reaches` for callers filtering entity collision boxes.
  Oracle case `push_large_scale_section_reach` (26.1 and 26.2 `entities` goldens).
- `ghast-physics` modern core (26.1 and 26.2): a zero movement input still adds `Vec3.ZERO` to
  the velocity (`moveRelative`), which turns `-0.0` into `+0.0` as vanilla does. No 26.1 vector
  could show it: 26.1 never leaves a signed zero in a horizontal velocity before an input-less
  tick (its collisions zero the axis with `0.0`); 26.2's restitution does.

### Known approximations

- **Fluid shape cache: ghast behaves as a freshly started client.** Vanilla's
  `FlowingFluid.getShape` caches one shape per fluid state for the whole process, built with the
  height of the first block it was asked about (water sources have amount 8, so a source first
  clipped with water above keeps a full-block shape for every later source). Only ray clips
  with a fluid mode read it: on the client the fall-distance raycast of `Entity.move` (the client
  `fallDistance`) and the item-use ray of buckets, bottles, lily pads and other place-on-water
  items, boat items and spawn eggs. In a long-lived real client whose cache is "sticky", such a
  ray grazing the top ninth of a water source cell hits where a fresh client misses, which can
  change the item-use outcome (swing packet, predicted block and held item) and the fall
  distance. `ghast-physics` computes the fluid height per query; the oracle starts every case
  with empty caches (three 26.2 cached teleport cases had picked up a full-block source shape
  from earlier cases in the same JVM).

### Known Grim corner cases

Three situations in which Grim flags movement that the oracle proves identical to the real
client's (details in `crates/ghast-client/README.md`):

1. A landing step-up onto a 1/8-higher block (soul sand → grass) whose move stays under the
   position resend threshold (found on the 1.8.9 and 1.16.5 labs;
   `Client::force_step_position(true)`, now also on 26.1 / 26.2, avoids it).
2. 1.16.5 walking on slime (on-ground alternates every tick; GroundSpoof).
3. **New, 26.2:** an idle 20-block drop onto slime. Grim 2.3.74 (and the 2.3.75 alpha) flag
   Simulation 0.0417 at the tail of the bounce, where the vanilla client rests 6.2e-5 above the
   slime and sends only `flying(on_ground)` for a tick. ghast's packets equal the real 26.2
   client's on every tick of that drop (oracle scenario `slime_drop_20_long`, replayed through
   the engine); other drop heights (6 – 30 blocks) and beds draw no flag.
   `force_step_position` cannot help (the position did not change).

## 0.4.1 — 2026-11-12

### Added

- **Signed chat on 26.1** (online mode): `ghast_auth::chat` (`ProfileKeys`,
  `SignedMessageChain`: SHA256withRSA over the 26.1 signed body),
  `MicrosoftAuth::profile_keys` (`player/certificates`; `with_certificates_url`,
  `certificates_url`, `Stage::ProfileKeys`), `Client::signed_chat` (default on) and
  `Client::profile_keys`, re-exported `ghast::ProfileKeys`. On encrypted connections each join
  starts a chat session (`chat_session_update` from the connection tick), chat messages and the
  `minecraft:message` arguments of commands are signed; the key pair is cached per `Client` and
  refreshed when due. Which commands are signable comes from the server's command tree
  (`declare_commands`, kept raw and parsed only when a command is sent). Proven byte-identical
  (signatures included) against the real client: `tests/golden/26.1/chat_signing.jsonl.gz`.
- **Server transfers** (1.20.5+ `transfer`, configuration and play state):
  `SessionEnd::Transferred { host, port }`, `Client::follow_transfers` (opt-in: log in to the
  target with the transfer intent and the stored cookies, at most 8 in a row),
  `Inbound::Transfer`.
- `LoginInbound::EncryptionRequestUnauthenticated`: 26.1 encryption requests with
  `shouldAuthenticate = false` are answered without the session-server join (any account).
- `Outbound::ChatSessionUpdate`.
- Oracle dumps `net-crypto` and `chat-signing` (26.1): `tests/golden/26.1/net_crypto.jsonl.gz`
  (session hash, `hello`, key packet, AES/CFB8) and `chat_signing.jsonl.gz`.
- Lab: `proxy-switch.sh` (Velocity + two 26.1 backends with different overworld heights,
  repeated `/server` switches), `online-26.1.sh` + `fake-session-server.py` (online mode and
  `enforce-secure-profile` against a local account stand-in), `transfer.sh`; examples
  `server_switch`, `online_chat` (feature `microsoft`), option `--follow-transfers`.
- CI runs the protocol differential tests against node-minecraft-protocol (`setup-node`,
  `npm ci`); `GHAST_REQUIRE_NODE=1` makes a missing harness fail instead of skip.
- **26.1 click prediction for every menu**, proven against the real client (oracle `clicks`,
  `tests/golden/26.1/clicks_seed1.jsonl.gz`: all 25 `open_screen` menus, the mount screens
  and window 0, survival and creative, every click mode, screen actions; 237 292 clicks and
  actions of a 30 000-case run, all predicted and byte-identical): drags (`Click::QuickCraft`
  with `DragStage` / `DragKind`), creative middle-click (`Click::Clone`), bundles, crafting
  results taken with their remainders, furnace / smoker / blast furnace input and fuel rules
  (from the server's `update_recipes` item sets), brewing stand, enchanting table, beacon,
  smithing, stonecutter, cartography table, crafter (locked slots), lectern, hopper,
  dispenser, shulker box, and the results the client computes itself: the anvil (repair,
  combining, enchantment compatibility, cost, renaming), the grindstone, the loom (selectable
  patterns) and villager trades (offers, payment, uses and stock).
- Mount inventories (`horse_screen_open`): `Inventory::on_mount_screen_26_1(window_id,
  columns, entity_type, can_saddle, can_body)` — horse, donkey, mule, llama, trader llama,
  camel, skeleton / zombie horse, nautilus, zombie nautilus.
- Screen actions: `Inventory::anvil_rename_26_1` (`Outgoing::RenameItem`),
  `select_loom_pattern_26_1` (`Outgoing::ButtonClick`), `select_trade_26_1`
  (`Outgoing::SelectTrade`; the payment moved like the villager screen does).
  Server data for them: `on_update_tags_26_1`, `on_registry_data_26_1` (configuration state),
  `on_merchant_offers_26_1`; `apply_raw_v26_1` reads play `update_tags` and `merchant_offers`
  (`PACKET_IDS_26_1`). Recipes, tags, the enchantment registry and offers stay raw bytes until
  a click needs them; vanilla's enchantment definitions are built in
  (`src/generated/enchantments_26_1.rs`) for servers that send the registry by known pack.
- `ContainerClick::swings`: the arm swings the real client sends before a click that drops a
  stack (send them first). `WindowKind::Crafter` (the crafter screen opens on 26.1).
  `Window::menu_26_1`. `Inventory::{on_open_screen_26_1, on_recipes_26_1, set_creative_26_1,
  set_experience_level_26_1}`; `apply_raw_v26_1` also reads `declare_recipes`, `abilities`
  and `experience` (now in `PACKET_IDS_26_1`).
- `v26_1::item_use(&Stack) -> Option<ItemUse>`: use animation and duration, `use_effects`
  (speed multiplier, can sprint), `consumable`, `food` of a 26.1 stack (checked against the
  real client's components in `hashed_stacks.jsonl.gz`).
- `v26_1::{glider, can_glide_using, next_damage_will_break}`: the slot a glider (the `glider`
  component, the elytra by default) works from and `LivingEntity.canGlideUsing` (not when the
  next damage breaks it).
- `Inventory::enchantment_name_26_1(id)`: an enchantment's registry name (`minecraft:sharpness`).
- `Inventory::trident_spin_attack_strength_26_1(&Stack) -> Option<f32>`
  (`EnchantmentHelper.getTridentSpinAttackStrength`): the `trident_spin_attack_strength` effect
  of the stack's enchantments as the server's enchantment registry defines it (vanilla's
  definition for entries sent without data; level-based values and value effects evaluated
  like the game).
- `v26_1::item_name(id)`: an item's registry name without the item defaults table. The 26.1
  item, registry-name and enchantment tables ghast reads are plain read-only data now (strings
  as spans of one text, no pointers): about 205 KB less relocated data per process
  (`.data.rel.ro` of the `afk` example 1 053 560 -> 843 896 B). `v26_1::defaults` builds its
  table on the first call.
- **26.1 creative inventory screen**: window 0 opened in creative mode sends what the real
  screen sends (`Outgoing::Creative(Vec<CreativePacket>)`: `set_creative_mode_slot` for the
  slots that differ from the last broadcast, drops as slot -1 with the arm swing; echoes of
  server slots from `take_creative_echo_26_1`; the drop spam throttle), proven against the
  real screen (`tests/golden/26.1/clicks_creative_seed1.jsonl.gz`, 19 259 packets).
- Oracle dumps `clicks` and `creative-clicks` (26.1) and `examples/gen_menus_26_1.rs` (the
  menus' item facts from the click vectors).
- **Path finding on 26.1** (`ghast-pathfinder` feature `v26_1`, default on, forwarded by
  `ghast-ext` and the facade): `Version::V26_1` on the modern physics core. Block classes come
  from the jar's 26.1 movement records (powder snow, scaffolding, cobwebs, berry bushes, fire
  never entered; magma, campfires, pointed dripstone, lava cauldrons, big dripleaves, sculk
  sensors / shriekers never stood on); move costs and the gap-jump table are measured with
  `modern::tick`. The look-ahead, the pre-jump check and the verification simulate with the
  live player (server attributes such as step height, jump strength, movement speed and scale,
  effects, abilities): `Controller::set_modern_player`, `Simulation::with_modern_player`; the
  `Follower` feeds `TickContext::modern_player` every tick. Build height from the dimension
  (negative Y; below the bottom is unknown): `BlockSource::build_height` (defaulted). The
  move set follows the live attributes at plan start (`Search::with_modern_player`, used by
  the `Follower`): step height, jump strength / jump boost / gravity (jump-ups up to the
  jump's apex), gap jumps only with vanilla jump, gravity, speed and scale. On 26.1 only: a
  walk braking before a wall without progress for 10 ticks accepts the graze (the exact
  look-ahead could otherwise alternate forward and back at a corridor's mouth); 1.8.9 –
  1.16.5 plans and simulated runs are identical to 0.4.0 (209 cases compared).
  `Bot::goto` works on 26.1. Live: the lab parkour corridor and maze on Paper 26.1.2 + Grim
  2.3.74, 0 flags, 0 setbacks.
- `ghast_client::TickContext::modern_player` (26.1 movement state) and
  `WorldView::build_height` (defaulted; 26.1 from the dimension).
- **Bot screen for 26.1** (`ghast-viewer` feature `v26_1`, default on; the facade's `v26_1`
  forwards it): a 26.1 world is drawn with the 1.8.9 assets — blocks and items mapped onto
  their 1.8 states (exact where 1.8 has them, look-alikes for newer ones, by shape otherwise;
  `ghast_viewer::v26_1`), the 256 rows around the bot shown, entities from the 26.1 tracker,
  the hotbar from the component item model. Text stays the truth: new messages `ITEMS` (28) and
  `ENTITY` (29) carry the real 26.1 ids, English names, count, damage, enchantments, custom
  names (from `Inventory::enchantment_name_26_1`) and a `standIn` flag; `HELLO` and `STATE`
  name the game (`game`, `drawnWith`, `worldMinY`; replays keep them). The page shows it: the
  header ("26.1 (drawn with 1.8.9 assets)", world Y), the held item and armour, hotbar tooltips
  (name, count, enchantments, durability, id), a ≈ mark on stand-in icons, durability bars from
  the real damage, name tags over entities and dropped items drawn with a stand-in. 1.8.9
  payloads and page behaviour are unchanged (byte-identical frames to 0.4.0).
  `BotView::{build_height, enchantment_name}` (defaulted). The crate's `include` patterns are
  anchored (a local `web/node_modules` no longer leaks into the package).
  `afk_viewer --version 26.1`.
- `ghast_physics::modern::ModernMemoryWorld::{min_y, height}`.
- **26.1 gliding (elytra) and firework rockets**, proven against the real client (oracle
  `elytra`, `tests/golden/26.1/elytra.jsonl.gz`; 1 M cached fuzz ticks, 0 diffs):
  `ghast_physics::modern::PlayerExt` (glide flag, usable glider, attached rockets, rocket arm)
  with `tick_ext` / `LoadGate::step_ext`, `PlayerExt::apply_shared_flags` (the server's shared
  entity flags: sprinting, swimming, gliding), `attach_rocket` / `remove_rocket`,
  `on_climbable_ext`, `Packet::StartFallFlying`. The glide uses `Math.cos` exactly as the
  HotSpot x86-64 JVM computes it (`modern::jdk_math`, a generated exception table).
  `ghast_data::v26_1::block_flags::CAN_GLIDE_THROUGH`.
- **26.1 riptide**, proven against the real client (oracle `riptide`,
  `tests/golden/26.1/riptide.jsonl.gz`; 1 M cached fuzz ticks, 0 diffs): `modern::riptide` (the
  launch on releasing the trident), `modern::in_water_or_rain`, `PlayerExt::{spin_attack,
  auto_spin_ticks, apply_living_flags, living_flags}` (spin counter and pose).
- **26.1 entity collision and pushing**, proven against the real client (oracle `entities`,
  `tests/golden/26.1/entities.jsonl.gz`; 1 M cached fuzz ticks, 0 diffs): `modern::Surroundings`
  with `tick_in` / `LoadGate::step_in` (boxes of collidable entities: in collisions, step-up,
  pose and edge tests, auto-jump), `modern::push_by` (`Pusher`, `PushKind`), `push_kind_26_1`,
  `collides_26_1`, `MAX_ROCKETS`.
- **26.1 nether movement** proven against the real client (oracle `nether`,
  `tests/golden/26.1/nether.jsonl.gz`; 1 M cached fuzz ticks, 0 diffs): fast lava flow
  (`LevelInfo::fast_lava`) and the 0-255 build height.
- **26.1 world border, moving and set**, proven against the real client (oracle `border`,
  `tests/golden/26.1/border.jsonl.gz`; 1 M cached fuzz ticks, 0 diffs): `modern::BorderState`
  (the client's tick-based lerp; `collision_border` lags it by a tick as vanilla's collision does).
- **26.1 boats the player rides and controls**, proven against the real client (oracle `boats`,
  `tests/golden/26.1/boats.jsonl.gz`, 112 cases; 1 M cached fuzz ticks, 0 diffs): `modern::Boat`
  (`BoatKind`, `BoatStatus`, `board`, `server_move`) and `modern::tick_boat` — the boat's tick
  (status, fluid pushing, floating, paddling with the previous tick's keys, collisions with blocks
  and entities, block effects), the player's tick as a passenger and its seat on the boat, with
  the `steer_boat`, rotation-only movement and `vehicle_move` packets in vanilla order.
  `Packet::{MoveVehicle, PaddleBoat}`.
- **26.1 riding a minecart** (a vehicle the server moves), proven against the real client (oracle
  `minecarts`, `tests/golden/26.1/minecarts.jsonl.gz`, 105 cases; 1 M cached fuzz ticks, 0 diffs):
  `modern::Seat` + `modern::tick_passenger` — the passenger's tick given the vehicle's position after
  its own tick (rotation-only movement packet, no `vehicle_move`), then its seat.
- `ghast-entity` 26.1 `Tracker::{tick_seq, tick_order}`: the client's entity tick order
  (`ClientLevel.tickingEntities`, also the insertion order `getEntities` lists within a section):
  entities enter when they spawn into, move into or have their column loaded, leave when removed or
  unloaded; the local player first at login / dimension change, last at a same-dimension respawn.
  Checked against the real client's tick list in `entity_tracking.jsonl.gz` (new `tick_order`
  field): 3,362 of 3,456 ticks equal; the rest differ because the tracker does not place passengers
  on their vehicles. The full membership re-check runs only after packets were applied or when
  an entity's interpolation moved it into another column; `Tracker::tick_early` ticks an entity
  ahead of the rest (a vehicle before its passenger, entities that tick before the player).
- **26.1 elytra in the client**: `TickContext::is_gliding` / `start_gliding`; the client glides
  with the oracle-proven `modern::PlayerExt` (glide start on a jump press in the air with a glider
  equipped, `START_FALL_FLYING`), applies its own shared flags from the server's entity data and
  the boost of firework rockets attached to it (decoded without entity tracking, only for our own
  id and rockets), and swings when a rocket is used while gliding. `EntityAction::StartFallFlying`.
  13 oracle elytra cases replay through the engine packet for packet; `lab/elytra.sh`.
- **26.1 riptide in the client**: releasing a riptide trident after at least 10 ticks in water
  or rain launches the player like the real client (oracle-proven `modern::riptide`, along the
  tick's look); a riptide trident has no use state out of water and rain; the rain comes from the
  weather game events, the spin pose from the server's living entity flags. 11 oracle riptide cases
  replay through the engine; `lab/riptide.sh`. Rain counts only where the biome rains (see the
  biome climate entry). Not known: touching an entity while spinning.
- **26.1 biome climate** (`ghast_world::climate`, oracle `biome-climate`,
  `tests/golden/26.1/biome_climate.jsonl.gz`): `Biome.getPrecipitationAt` with the height-adjusted
  temperature (the fixed-seed temperature noises, the frozen-ocean modifier, the snow line), the
  vanilla climate of every 26.1 biome, and `BiomeManager`'s zoom (`zoom_cell`); all positions and
  zoomed cells identical to the real classes. The 26.1 `World` keeps each biome registry entry's
  climate (from its data, or vanilla's for known-pack entries), the spawn info's hashed seed and sea
  level, and answers `biome_at`, `biome_climate`, `precipitation_at`; `World::set_biomes` turns
  biome keeping on or off at run time. The client keeps biomes once a riptide trident is held
  (columns loaded before that count as raining until resent); `WorldConfig::biomes` keeps them from
  the start.
- **26.1 inventory routing** for every predicted menu: configuration registry and tag bodies to the
  inventory (kept raw until a screen needs them), mount screens with the entity's type and saddle /
  body slots (from a minimal mount lookup that works without entity tracking),
  `TickContext::anvil_rename` / `select_loom_pattern` / `select_trade`.
- **26.1 boats in the client** (oracle-proven `modern::tick_boat`): `set_passengers` naming the
  player boards a boat or raft (a right click on it with the crosshair on it, or the server's
  `/ride`); while riding, the client moves the boat with the movement keys and sends
  `steer_boat`, the look, `move_vehicle` (and `player_input` / sprint changes) in vanilla order;
  the server's `move_vehicle` correction is answered at once; sneaking dismounts (server-side).
  Works without entity tracking for the bot's own boat (boats are known from their spawn and
  move packets, which are decoded only while some boat is known); other boats and mobs collide
  with it only with `Interests::ENTITIES`. The boat the player left stays where it was driven.
  `TickContext::vehicle` / `is_riding`, `Vehicle`, `Outbound::VehicleMove` / `SteerBoat`. 12
  hand-written and 100 fuzz cases of `tests/golden/26.1/boats.jsonl.gz` replay through the
  engine (72 of them also without entity tracking).
- **26.1 minecarts in the client** (oracle-proven `modern::tick_passenger`): `set_passengers`
  naming the player on a minecart seats it; each tick the cart ticks first (its interpolation
  of the server's moves, `Tracker::tick_early`), then the passenger on its seat, sending
  `player_input` and the look as vanilla. Without entity tracking a small tracker of the
  vehicles only (boats and minecarts) keeps the cart's position; it replaces the boats'
  spawn-position bookkeeping. Riding anything else (living mounts) keeps the walking player
  of 0.4.0 (no mount physics before 0.4.2). 5 hand-written and 100 fuzz cases of
  `tests/golden/26.1/minecarts.jsonl.gz` replay through the engine, with and without tracking.
- **26.1 entity collision and pushing in the client** (with `Interests::ENTITIES` only): the
  player collides with boats, rafts and living shulkers (`modern::tick_in`, boxes in
  `getEntities` section order), and after its tick the tracked mobs and boats push it
  (`modern::push_by`, each with its box after its own tick), as the real client does. 13
  hand-written and 9 fuzz cases of `tests/golden/26.1/entities.jsonl.gz` replay through the
  engine packet for packet. Without entity tracking the bot neither collides with nor is pushed
  by entities (no cost; a server-side anticheat may then flag walking into a boat or a crowd).
  Team collision rules (`set_player_team` `collisionRule`, decoded only with entity tracking:
  the team name, rule and members) decide each push like `EntitySelector.pushableBy`; other
  players' teams need `Interests::PLAYER_LIST` (their scoreboard names); the team rules are
  unit-tested against the decompiled predicate and lab-tested, not oracle-proven. Pushes and
  collision boxes follow the client's tick order (`Tracker::tick_seq`): entities that tick before
  the player (or before the vehicle it rides) tick first and push before its tick. Not
  modelled: an open or scaled shulker's box (the closed shell is used), the happy ghast; tick
  order of passengers (the tracker does not place them on their vehicles).

### Changed (behaviour)

- 26.1 world border collision follows the real client: the border's lerp advances once per
  client tick after the entities (`modern::BorderState` in the 26.1 `World`), and collision reads
  the size from before the last step; it used to move with wall-clock time. Oracle `border` and
  `nether` cases (4 + 43 fuzz each) replay through the engine.
- 26.1 `start_configuration` now follows `handleConfigurationStart`: a pending chat
  acknowledgement is sent before `configuration_acknowledged`, and the level (world columns,
  tracked entities) is dropped right away instead of at the next join.
- 26.1 commands whose parse reaches a `minecraft:message` argument (`/msg`, `/say`, `/me`,
  `/teammsg` …) are sent as `chat_command_signed` like vanilla (without signatures when there is
  no chat session, e.g. offline mode); other commands stay `chat_command`.
- A server transfer ends the session (`SessionEnd::Transferred`) instead of being ignored.
- 26.1 item use: whether an item has a use state comes from its components (`item_use`:
  duration > 0, food only below a full bar unless `can_always_eat`), the item's `use_effects`
  (`can_sprint`, `speed_multiplier`) drive the movement while using, and the use stops when the
  used hand no longer holds that item. The client writes the swings of a dropping click
  (`ContainerClick::swings`) before the `container_click`, and lets `update_recipes`,
  `abilities` and `experience` through to the inventory.
- 26.1 clicks: the changed slots are written in the real client's map order and each hashed
  stack's components in type id order (both are maps the server compares by content); bundle
  clicks, crafting results and the other menus above are predicted instead of sent
  unpredicted.
- The plain 26.1 tick (`modern::tick`) compiles to the code it had in 0.4.0 again: the extensions
  are a compile-time type (instructions per tick at or below 0.4.0's in the tick benchmarks).

### Fixed

- 26.1: the player kept still in a column that is not loaded; since the level-load gate the
  real client ticks it there too (the blocks read as void air).
- 26.1: `use_item` carried the previous tick's look instead of the rotation of the tick's
  movement packet (what the real client sends); Grim flags it as BadPacketsJ when an item is used
  while turning. 1.8.9 / 1.12.2 / 1.16.5 use packets carry no rotation.
- 26.1 world border collision: each bound is clamped to ±29,999,984 on both sides, and a border
  clamped to a sliver collides as `Shapes.INFINITY` (it blocked movement before).
- 26.1: a smithing table has 4 slots (template, base, addition, result), not 3; crafting grids,
  the crafter and result slots no longer cap stacks at 99 when the server sets them.
- `oracle/run.sh golden --out DIR` now writes into `DIR` (it used to ignore the flag and overwrite
  `tests/golden/<mc>/`).

### Known approximations

- Team collision rules: unit-tested against the decompiled predicate and lab-tested, not
  oracle-proven. Other players' teams need `Interests::PLAYER_LIST`.
- Shulkers collide as a closed shell (an open lid or a scaled shulker is not modelled); the
  happy ghast does not collide.
- Living mounts (horses, pigs, striders, camels …) are not simulated: the client keeps its walking
  physics while on one (0.4.2).
- The tick order of passengers (the tracker does not place them on their vehicles).
- Biome lookup inside a loaded column and sky light for rain are not oracle-proven (the climate,
  temperature noise and zoom are).
- Incoming signed chat messages are not verified; the online-mode path is tested against a local
  stand-in of the account services, not real accounts.
- 26.1 riptide: touching an entity while spinning is not modelled.

### Memory

Idle AFK bot, x86-64, release profile, 2026-11-12 (kB; 0.4.0 → 0.4.1, two runs each):

| build | VmRSS | private dirty |
|---|---|---|
| all versions, on 26.1 | 7,296 → 8,028–8,140 | 2,292–2,328 → 2,216–2,220 |
| all versions, on 1.8.9 | 6,912–7,168 → 6,912–7,296 | 2,452 → 2,316 |
| 26.1 only (`--no-default-features --features v26_1,libdeflate`) | — → 6,436–6,444 | — → 1,788–1,792 |
| 1.8.9 only (`--features v1_8,libdeflate`) | — → 4,992 | — → 1,616 |

Per-process private memory is lower than in 0.4.0: the inventory and data tables no longer hold
load-time relocations, the idle heap keeps less. Resident shared code is higher (~0.9 MB on 26.1
with every version compiled in: the code of this release's mechanics); it is file-backed and
shared between processes running the same binary, and a single-version build avoids it. A
non-PIE build (README) lowers private memory further (about 1.4 MB).

## 0.4.0 — 2026-11-11

Minecraft 26.1 (protocol 775) is the fourth supported version, built on a shared
infrastructure that is meant to carry every later version: one generated definition per packet
layout shared across versions, a version table, capability rows in the client instead of
version checks, and one cargo feature per version in every crate. Block-breaking time and the
crosshair pick now come from tables and code proven against each version's real client, which
changes packet timing on several blocks (see *Behaviour changes*). The item model is shared:
a stack carries legacy NBT or 26.1 data components behind one type.

### Breaking changes / migration

See *Migrating from 0.3* in the README for a short checklist; the full list:

- **Cargo features per version** in `ghast`, `ghast-client`, `ghast-protocol`, `ghast-data`,
  `ghast-world`, `ghast-physics`, `ghast-entity` and `ghast-inventory` (default: every
  version). With `default-features = false`, enable the versions you use: `v1_8`, `v1_12_2`,
  `v1_16_5`, `v26_1` on `ghast` / `ghast-client` / `ghast-protocol`; `v1_8`, `v1_12`,
  `v1_16_5`, `v26_1` on the data / world / physics / entity / inventory crates. A
  `GameVersion` whose feature is off returns `ClientError::VersionNotEnabled`.
  `ghast-ext` (`v1_8`, `v1_12_2`, `v1_16_5`, `v26_1`) and `ghast-pathfinder` (`v1_8`, `v1_12_2`,
  `v1_16_5`) have them too (default: all); each publishable crate builds on its own with any one
  version (checked by `scripts/feature-matrix.sh` in CI).
- **ghast-pathfinder `Version`**: the variants exist only with their feature, and
  `From<GameVersion>` is replaced by `Version::from_game(v) -> Option<Version>` (it mapped 26.1
  to 1.16.5); the `Follower` fails with the new `FollowError::UnsupportedVersion` on 26.1.
- **ghast-ext** item / block / entity names and ids on 26.1 use the 26.1 tables (they used the
  1.16.5 ones).
- **`display-names` feature** (default on) in `ghast-data`, `ghast-client` and `ghast`: the
  English display-name fields of the data records exist only with it. Registry names are
  always there. Builds with `default-features = false` that read display names must enable it.
- **ghast-inventory `Stack`**: the fields are private. Read them with `id()`, `count()`,
  `damage()`, `data()` / `nbt()`; build stacks with `Stack::new(id, count, damage)` and
  `with_nbt`, `with_damage`, `with_count`, `with_data`. The NBT field became
  `data: ItemData` (`ItemData::None`, `ItemData::Nbt(RawNbt)`, and with `v26_1`
  `ItemData::Components(..)`); `stack.nbt()` still returns `Option<&RawNbt>`.
  `stacks_equal` / `nbt_eq` are unchanged.
- **`Inventory::new` returns `Result<Inventory, VersionNotEnabled>`** (it panicked for a
  version whose feature is off): `Inventory::new(v)?` or `.expect(..)`.
- **`Outgoing::to_v1_8` returns `Option`** like `to_v1_12_2` / `to_v1_16_5`; `None` for the new
  26.1 `Outgoing::ContainerClick`.
- **ghast-protocol packet types are type aliases** of shared generic definitions
  (`v1_8::play::serverbound::WindowClick` = `defs::p47::play::serverbound::WindowClick<47>`).
  Struct literals, patterns, `decode_as::<cb::X>()` and `write_packet(&sb::X { .. })` work
  unchanged; docs and error messages show the `defs::…` path. A nested or named type that is
  identical in two versions is now one Rust type, so a downstream trait implemented for both
  would conflict.
- **`ghast_protocol::Version` is sealed** (only ghast-protocol's version markers implement it,
  so later versions can add items without a break) and has new items (`INFO`,
  `ConfigurationClientbound`, `ConfigurationServerbound`); `State::Configuration` is new, so
  `State::Play as u8` changed (do not rely on such casts).
- **ghast-client**: `MovePacket` gained `horizontal_collision` in every variant and is
  `#[non_exhaustive]`; `Teleport` gained `relative` and `delta` (and `Default`);
  `Inbound::Respawn` gained `keep`; new `Inbound` / `Outbound` variants and the new
  `ConfigInbound`, `ConfigOutbound`, `KnownPack`, `AttributeUpdate`,
  `LoginInbound::CookieRequest`; `ChatMessage` has a private field (build it with
  `ChatMessage::from_json` / `from_text`); `BlockQuery` / `HeldItem` gained crate-private fields;
  `WorldView` gained a defaulted `crosshair` method. The sealed `ClientVersion` trait changed
  (not implementable outside the crate). `hands::pick_entity` is gone (the crosshair is one
  block-and-entity pick now, `TickContext::target` / `target_entity`, built on
  `ghast_physics::pick::<version>::pick_target`), and so is `Capabilities::entity_pick_border`.
- **`#[non_exhaustive]`** so that these types can grow in patch releases. A `match` on one of
  the enums needs a `_ =>` arm; the structs are read as before but cannot be built with a
  struct literal outside their crate:
  - enums the library returns or that will grow: `ghast_inventory::{Click, ClickOutcome}`,
    `ghast_world::Applied`, `ghast_inventory::{ItemText, EnchantmentId}`,
    `ghast_world::v26_1::BiomeSection`, `ghast_world::paletted::Section`;
  - output-only structs: `ghast_inventory::{ClickPacket, Events, ContainerClick, Enchantment,
    VersionNotEnabled}`, `ghast_world::{Border, v26_1::{Registries, Dimension,
    DimensionType}}`, `ghast_protocol::frame::DecoderStats`,
    `ghast_client::version::Capabilities`, `ghast_protocol::versions::ProtocolVersion`.
  - `ghast_inventory::ClickResult` is `#[non_exhaustive]`; build one with the new
    `ClickResult::new(window_id, action, outcome)` (tests and replays).
- New variants in already open enums: `GameVersion::V26_1`, `ghast_inventory::Version::V26_1`,
  `ghast_protocol::State::Configuration`, `Outgoing::ContainerClick`.

### Behaviour changes

- **Block-breaking time is oracle-proven on every version.** The client computes per-tick
  destroy progress with each version's own tables and code, taken from the vanilla jar and
  replayed bit for bit against the real client (`ghast_data::{v1_8, v1_12, v1_16_5,
  v26_1}::dig`); 0.3 used minecraft-data's hardness / tool tables, which are wrong for some
  blocks. Changed break times (empty hand, diamond tools, shears):
  - 1.8.9 (25 block / tool pairs): mushroom blocks are no longer instant (6 ticks); cactus with
    an axe or sword is slower; snow layers (20 → 10 ticks) and lily pads (instant) are faster.
  - 1.12.2 (187 pairs): were too fast in 0.3 — shulker boxes without a pickaxe (60 → 200
    ticks), double stone slabs and non-oak fence gates (were instant), mushroom blocks, cactus
    with an axe, leaves with an axe, hardened clay with a shovel, grass paths; the moving piston
    is unbreakable. Were too slow — a pickaxe on purpur, end bricks, magma, red nether brick,
    bone blocks, observers, shulker boxes and hardened clay; ladders and chorus with an axe;
    leaves with shears; snow layers.
  - 1.16.5 (233 pairs): were too fast in 0.3 — stone-type stairs and slabs, the blackstone
    family, bells and stonecutters without a pickaxe (45 → 150 ticks by hand), wooden slabs and
    pressure plates with a pickaxe, the conduit (12 → 90), leaves with an axe. Were too slow —
    a pickaxe on shulker boxes, purpur, bone blocks, blue ice and blackstone (45–84 → 6–11
    ticks); conduit power is now applied.
  A break that used to finish too early could trip an anticheat's fast-break check; these now
  match vanilla.
- **Crosshair picks are oracle-proven on every version** (`ghast_physics::pick`): the block
  and the face / cursor position sent with `use_item_on` / `block_dig` follow vanilla's ray
  shapes. Changed against 0.3: 1.8.9 — the moving piston (`piston_extension`) is no longer
  targetable; 1.12.2 — stairs (each part box), flowers (model offset), connected redstone wire
  and the moving piston; 1.16.5 — every non-cube block now uses vanilla's outline and
  interaction shapes instead of a union box (full cubes unchanged). `ghast_physics::pick` also
  picks entities with vanilla's entity loop (all four versions, oracle-proven), and the client
  uses one pick for block and entity like `GameRenderer.updateTargetedEntity`: an entity hit
  beyond 3 blocks but before the block is now a miss (it used to dig the block behind it), and
  entity boxes grow by their type's targeting margin (`Entity::targeting_margin`). The pick is
  computed only on ticks with a mouse button down or when a behaviour asks for the target, at
  the same point and from the same state as before, so packets do not change.
- **Disconnect**: quitting half-closes the socket and drains it like vanilla, so servers log
  "Disconnected" instead of "Connection reset by peer".

### Minecraft 26.1 (protocol 775)

26.1, 26.1.1 and 26.1.2 (same protocol, identical oracle records): `GameVersion::V26_1`,
`--version 26.1.2`. Lab: Paper 26.1.2 + Grim 2.3.74, 0 flags (AFK, movement course, chat,
dig + place, chest clicks).

- **ghast-protocol**: `v26_1` (feature `v26_1`), all five states including configuration
  (known packs, registry data, resource packs, cookies; reconfiguration not tested live),
  257 packets; data
  components in slots, read lazily (`types::slot::v775`: zero-copy component patch, structural
  skip); `nbt::AnonNbt`, `types::{Holder, HolderSet, LpVec3, chunk}`; the version table
  `ghast_protocol::versions`. Checked against a live server capture (every packet decodes
  strictly and re-encodes identically) and Mojang's packet report.
- **ghast-data**: `v26_1`: block states, voxel shapes, movement records, items, dig facts and
  entity sizes from the 26.1 jar; property maps checked against Mojang's block report.
- **ghast-world**: `v26_1::World`: dimension heights from the configuration registries,
  power-of-two packed sections (about the wire size in memory), chunk batches with vanilla's
  batch-size calculator, block entities, the world border; decoded worlds checked block by
  block against a second decoder and against a live server.
- **ghast-physics**: one modern physics core with the 26.1 rule set (attributes, powder snow,
  supporting block, teleports with delta movement), 0 diffs against the 26.1 oracle.
- **ghast-inventory**: windows and clicks with hashed stacks (vanilla `HashedStack`), every
  component kind a client can receive hashed like the real client (4000 oracle stacks
  byte-identical; a live session of 129 stacks drew no correction); click results by settle
  ticks / corrections (26.1 has no confirm); item accessors over Mojang's item defaults.
- **ghast-client**: 26.1 sessions end to end (configuration, chunk batch acks, player input,
  tick end, block sequences), the oracle-verified pick with vanilla's eye lerp and interaction
  range attributes, entity tracking with entity picks and attacks. The level-load gate
  (`player_loaded`) is `ghast_physics::modern::LoadGate`, replayed against the oracle's 27 joins (incl. joining dead);
  it opens once the player's column and the eight around it have been loaded for two ticks
  (vanilla's first section compile needs them). Opening it on the player's own column, as an
  earlier build did, drew Grim flags when logging in above the ground.
- Not yet on 26.1: path finding, the viewer, signed chat, online mode (untested).

### Added in the other crates

- **ghast-entity**: `v26_1::Tracker` (feature `v26_1`): every 26.1 entity packet parsed by hand,
  the client's entity tick (interpolation steps, head lerps, body rotation, deferred resizes,
  chunk ticking), passengers, tab list; replayed against the real `ClientPacketListener` at
  0 diffs. `Tracker::mark_column_loaded` / `mark_column_unloaded` for a tracker started late,
  `Entity::targeting_margin`. Entities of the older versions stay 232 bytes with 26.1 compiled
  in.
- **ghast-data**: per-version `dig` modules (`v1_8`, `v1_12`, `v1_16_5`, `v26_1`): destroy
  progress from the jar's block and tool tables; selection / outline / interaction shapes for
  the crosshair (`v1_8::Block::selection`, 26.1 `outline_shape`, `interaction_shape`, …); 26.1
  posed entity dimensions; the `display-names` feature.
- **ghast-physics**: `pick` (crosshair rays and entity picks for every version), `modern` (the
  26.1 player core, `modern::LoadGate` for the level-load gate, `modern::no_block_collision`),
  one feature per version.

### Shared infrastructure

- **ghast-protocol codegen** emits each packet layout once and shares it between versions with
  the same layout (−20 % generated code before 26.1); a JSON-pointer patch layer corrects
  minecraft-data where it disagrees with vanilla (each patch asserts the value it replaces, so
  a stale patch fails the build).
- **ghast-client** reads a capability row per version (`GameVersion::caps()`) instead of
  comparing versions; engine cost per tick unchanged.
- **Item model** (`ghast_inventory::ItemData`): one `Stack` for NBT and components; accessors
  (`item_name`, `max_stack_size`, `max_damage`, `damage_value`, `unbreakable`, `custom_name`,
  `lore`, `enchantments`, `potion`, …) answer per version.

### Performance

- 1.8 / 1.12 `window_items` compares each slot before converting it (−17 % instructions on a
  90-slot shop window), and the 1.8 crafting-grid result is memoised per grid (a player-window
  `window_items` 142k → 9k instructions).
- The client no longer links decoders and encoders of packets it never handles (−5 % binary).
- `afk` example, stripped, release profile: 5.3 MB with every version; 1.9 MB with 1.8.9 only,
  1.9 MB 1.12.2, 2.6 MB 1.16.5, 3.3 MB 26.1.

### Verification (at release time)

- Cached oracle fuzz: 16.9 M ticks, 0 diffs (1.8.9 4.16 M, 1.12.2 4.16 M, 1.16.5 4.40 M,
  26.1 4.20 M); crosshair: 400 000 cached rays (1.16.5, 26.1) and 240 000 cached picks (1.8.9,
  1.12.2) bit-identical; click vectors for 1.8.9 / 1.12.2 / 1.16.5 with 0 diffs; 26.1 entity
  tracking against the real client: 51 728 ticks (211 362 packets, 8.96 M fields) equal; the
  27 oracle joins through the level-load gate bit-identical; 26.1 click hashes: 4000 oracle
  stacks byte-identical.

## 0.3.0 — 2026-11-07

Minecraft 1.12.2 is the third supported version (the same bot runs on 1.8.9, 1.12.2 and
1.16.5), the path finder jumps gaps and solves mazes, and the public enums and tables that grow
with every Minecraft version are now open-ended, so that future versions (1.9 – 1.12.1, 1.13+,
1.21.x, ...) can be added in patch releases without breaking anyone.

### Breaking changes / migration

- **`#[non_exhaustive]` enums.** A `match` on one of these outside its crate needs a `_ =>`
  arm (building values is unchanged):
  - versions and protocol: `ghast_inventory::Version`, `ghast_protocol::State` (1.20.2 adds a
    configuration state); `GameVersion` and `ghast_pathfinder::Version` already were;
  - block shapes and data: `ghast_data::{ShapeDependency, NeighbourShape, DigMaterial,
    VariantApplied}`;
  - world: `ghast_world::{Biomes, BlockEntity, WorldError}`;
  - physics: `ghast_physics::Packet` (newer versions send movement input differently);
  - entities: `ghast_entity::{EntityType, EntityClass, MetaValue, Event}`;
  - inventory: `ghast_inventory::{SlotKind, ClickError, Outgoing}`;
  - path finding: `ghast_pathfinder::{Goal, MoveKind, NodeKind}`;
  - ext: `ghast_ext::{BlockMatch, ItemMatch}`;
  - viewer: `ghast_viewer::{tiles::Entry, protocol::TileKind, feed::Notice, replay::ReplayCmd}`;
  - auth errors: `ghast_auth::{AddrError, ConnectError, CryptoError, ProxyUrlError,
    Socks5Error}`, `ghast_auth::microsoft::{Stage, MicrosoftError, CacheError}`.
- **`#[non_exhaustive]` data records** (read their fields as before; they cannot be built with a
  struct literal or destructured without `..` outside `ghast-data`): `ghast_data::{BlockInfo,
  BlockPhysics, Collision, ItemInfo, EntityInfo, BiomeInfo, EnchantmentInfo, FoodInfo,
  EffectInfo}`.
- **New variants**: `GameVersion::V1_12_2`, `ghast_inventory::Version::V1_12`,
  `ghast_pathfinder::Version::V1_12`, `ghast_data::NeighbourShape::ChorusPlant`. The version
  enums are ordered oldest first, so `V1_16_5 as isize` changed; do not rely on such casts.
- **`GameVersion::ALL` is a slice** (`&'static [GameVersion]`, was `[GameVersion; 2]`):
  `for v in GameVersion::ALL` becomes `for &v in GameVersion::ALL`; `.iter()`, `.len()` and
  `.contains(..)` work as before. Its length changes with every added version.
- **Packet id lists are slices** (`&'static [i32]`, were fixed-size arrays):
  `ghast_world::v1_*::{PACKET_IDS, BLOCK_ENTITY_IDS}`, `ghast_entity::v1_*::{CORE_IDS,
  METADATA_IDS, EQUIPMENT_IDS, EFFECT_IDS, PLAYER_LIST_IDS}`. `filter.add(&CORE_IDS)` becomes
  `filter.add(CORE_IDS)`, `for id in PACKET_IDS` becomes `for &id in PACKET_IDS`.
- Behaviour: `GameVersion::V1_12_2` now plans with the 1.12 rules in `ghast-pathfinder` (it used
  1.16.5 blocks and physics); a search out of nodes now returns a partial path instead of
  `PlanError::NoPath` (see `Search::exhausted`).

### ghast-world
- 1.8: a ground-up `map_chunk` whose data is only the 256 biome bytes (sent by some servers
  for an empty column, with section 0 still in the mask) loads an empty column with those
  biomes, without an error. It used to replay vanilla's failing `fillChunk` (128 block states
  read from the biome bytes, `WorldError::Truncated`, a warning in the client log); dropping
  those client-side garbage states is a deliberate difference from vanilla, the server never
  has them. Real truncations stay errors with vanilla's column-kept semantics. 1.12.2 (256
  biome bytes) and 1.16.5 (no section data) handle the equivalent packet the same way. A
  ground-up chunk with an empty mask still unloads the column on 1.8.
- The client's "bad world packet" warning no longer claims the column was unloaded (1.8 keeps
  what vanilla keeps).

### Minecraft 1.12.2 (protocol 340)
A third supported version, end to end: the same bot runs unchanged on 1.8.9, 1.12.2 and 1.16.5
(`GameVersion::V1_12_2`, `--version 1.12.2` / `340`). Structured as the first member of a
1.9 – 1.12 family (shared chunk format, physics rules and pre-flattening block ids), so 1.9 –
1.12.1 can follow as small deltas.

- **ghast-protocol**: `v1_12_2` (feature `v1_12_2`), generated from minecraft-data; byte-exact
  against node-minecraft-protocol in both directions.
- **ghast-data**: `v1_12` (feature `v1_12`): blocks, items, entities, biomes, effects,
  enchantments, foods. Every collision box, per-state shape flag (normal cube, full cube, …),
  material, ray-test bound and 1.12 face shape (what fences, walls and panes connect to) comes
  from the vanilla 1.12.2 oracle. `NeighbourShape::ChorusPlant` is new.
- **ghast-world**: `v1_12::World`: 1.9 – 1.12 paletted sections (values spanning longs, the
  13-bit global palette), light, biomes, block entities, `unload_chunk`, block changes,
  explosions, world border.
- **ghast-physics**: `v1_12`: vanilla-exact 1.12.2 player movement, 0 diffs against the oracle
  (122 scenarios, the committed fuzz, and 4.16 M ticks of randomized fuzz). What changed since
  1.8.9 is in the crate README.
- **ghast-inventory**: `Version::V1_12`: vanilla 1.12.2 click prediction (offhand slot 45,
  shield shift-click, damage-value stacking, server-side crafting results), 0 diffs against
  the oracle's click vectors.
- **ghast-entity**: `v1_12::Tracker` with vanilla 1.12.2 position fixed-point rules, 1.9+
  metadata, passengers, one-slot equipment.
- **ghast-client**: `GameVersion::V1_12_2`, `GameVersion::combat_1_9()`; teleport confirms,
  1.9+ hands (swing after the click, off hand), attack cooldown, no idle on-ground packets.
- **ghast-ext**: block / item / entity names for 1.12.2.
- **oracle**: `MC=1.12.2 oracle/run.sh …` (vanilla 1.12.2 + Legacy Yarn 1.12.2+build.604,
  fetched at run time), golden vectors in `tests/golden/1.12.2/`.
- **lab**: `lab/start.sh 1.12` (Paper 1.12.2 build 1620 + GrimAC 2.3.73, Java 17, port 25612).

### ghast-pathfinder
- 1.12.2: `Version::V1_12` (`GameVersion::V1_12_2` maps to it; it used to plan with 1.16.5
  blocks and physics): block classes from the 1.12 data, move costs and the gap-jump table
  measured in the 1.12 physics, the whole validation suite run on it.
- Gap jumps (parkour) over 1–3 blocks on the level, onto a block one higher (also over 3) or
  one or two lower, and over 4 when landing two lower; from and onto 1×1 pillars, no run-up
  block needed. Each jump is offered only where the vanilla-exact physics lands it: a table
  measured on canonical terrain with the controller's exact key policy from 153 start states
  (`src/jump_table.rs`, regenerated by an ignored test), with every cell the body sweeps
  checked free in the world (and, up to the landing, nothing within 0.3 under the body and
  no soul sand / honey half a block under the feet, whose velocity multiplier 1.16 applies
  even in the air); before each jump the controller runs it once more in the physics from
  its actual state, jumps only if it lands, and then replays exactly those keys.
- Mazes: the default node budget is 250 000 (was 100 000), enough for all terrain a client
  loads at view distance 10; search records are half the size and the block cache faster
  (~25 % more nodes per second). A search out of nodes with nothing closer than the start
  returns a partial path to its most promising frontier node instead of `NoPath`.
- `Search::exhausted()`: whether the search expanded everything reachable (a partial result
  is then final for the loaded terrain).
- `Follower`: an unreachable goal (e.g. a flying player) ends after one search, at the block
  closest to it, with `NoPath` (no second full search). Partial-path replans count against
  `max_replans` unless they get closer to the goal, so a capped search cannot wander forever.
- Controller: brakes before a wall instead of sliding along it at corners of narrow
  corridors.

### ghast-ext
- `Bot::follow_path` / `follow_path_with`: follow an entity along planned paths (mazes, gaps,
  walls); `Bot::follow` stays the straight-line walker.

## 0.2.3 — 2026-11-06

Additive: one new crate, behind a facade feature (the default build is unchanged).

### ghast-viewer (new)
- Bot screen: a live 3D view of the bot's world in the browser (WebGL2: terrain, entities,
  players with skins and armour, particles, weather, the HUD) in first person, third person or
  a free camera. Read-only: it watches `after_tick` and never writes to the game connection.
- Costs nothing while nobody watches; per-bot HTTP / WebSocket server on loopback by default,
  optional token, idle stop.
- Recordings (`FeedRecorder`), a dash cam that saves the last minutes on demand (`DashCam`),
  and replays on the same page.
- Textures and models are built at run time from the vanilla client jar, downloaded from
  Mojang's servers into a git-ignored cache (feature `download`, on by default) or read from a
  local copy. No game assets are in the repository or the crate.
- Only 1.8.9 sessions are drawn for now.
- The built web client (`web/dist`) is committed, so `cargo build` needs no Node.

### ghast
- New feature `viewer`: re-exports `ghast-viewer` as `ghast::viewer`. Not enabled by default.

## 0.2.2 — 2026-11-06

Additive: two new crates, behind facade features (the default build is unchanged).

### ghast-pathfinder (new)
- A* over feet blocks with move costs measured in `ghast-physics` per version: walks (step-ups
  and drops up to 0.6: slabs, soul sand), diagonals, jumps up, drops (fall-damage free by
  default, deeper into water), 1- and 2-block gap jumps, swimming, ladders / vines (also
  onto a ladder from above), opt-in digging and hole filling. Unloaded blocks are never air:
  goals beyond them give partial paths.
- `Controller`: per-tick aim and keys with physics look-ahead (last-moment edge jumps,
  landing control, never stepping off the floor where the path does not go); `simulate`
  runs a path in the vanilla-exact physics, turning like the client; `plan_verified` plans
  around moves the simulation fails.
- `Follower` (feature `client`): plans, follows and replans from `Behavior::tick` through
  `TickContext` only.
- Validated on fake worlds for both versions (every move type, 96 fixed random terrains);
  1.8 lab run: 63 legs, 0 Grim flags. Planning: ~0.3 ms for 100 blocks of open ground,
  ~57 ms for a 193-step detour through rough terrain.
- Incremental planning: `Pathfinder::search` returns a resumable `Search` whose `step(world,
  Budget)` expands at most a node / time budget; `Simulation` runs `simulate` in slices. Both
  give exactly the one-shot results. The `Follower` plans and verifies across ticks within
  `FollowConfig::budget` (default 2000 nodes / 5 ms per tick) and `verify_ticks`, standing
  still meanwhile; a 193-step detour plans in 14 ticks of at most ~5 ms instead of one 57 ms
  tick. `Follower::is_planning`, `Follower::plan_ticks`.

### ghast-ext (new)
- `Ext`, a `Behavior` with a tick-driven executor: write bots as sequential async code
  (`Bot::with` runs a closure in the tick, before the movement packet). Helpers for looking,
  digging, placing, using items, attacking, equipping, window clicks, containers, block /
  entity search, chat, commands, events and walking; `goto` with ghast-pathfinder (feature
  `pathfinder`, default on).

### ghast-client
- `TickContext::item_facts(&Stack)`: the hands' version facts of any stack (block item,
  food, usable, tool speeds).
- `TickContext::dig_speed(pos, Option<&Stack>)`: the left button's per-tick break progress
  of a block with a given stack (tool, efficiency, haste / fatigue, water, on ground).

### ghast
- Features `ext` (`ghast::ext`) and `pathfinder` (`ghast::pathfinder`); example `goto`.

## 0.2.1 — 2026-11-05

Additive fixes: public types that downstream crates could not name are now exported.

### ghast-client
- Fix: `TickView` was not exported, so no crate outside ghast-client could implement
  `Behavior::after_tick`. It is now `ghast_client::TickView` (and `ghast::TickView`).
- Fix: `TeleportEvent` (the element type of `TickEvents::teleports`) is now exported.
- `TickView::dimension()` and `TickView::using_item()`, as on `TickContext`.

### ghast-world
- `Indexed` and `Direct`, the boxed section storages inside `Section`, are now exported
  (opaque types).

### All crates
- The `unnameable_types` lint is enabled (warn; CI denies warnings), so a public type that
  cannot be named from outside its crate fails the build.

## 0.2.0 — 2026-11-05

Breaking: public configuration and event structs are now `#[non_exhaustive]`; build the
configuration structs with `Default` + `with_*` builders (`WorldConfig`, `ghast_entity::Config`,
`ClientSettings`). Future fields will not be breaking changes.

### ghast-client
- Observers: `Behavior::after_tick(&TickView)` runs after every movement step with a read-only
  view (the pose sent this tick, world, entities, inventory, events).
- `WorldView::column(cx, cz)` returns a whole stored column; `ghast::world` is re-exported.
- `Client::world_config(..)` opts into light, biomes and block entities.
- `TickContext::swings()` counts every arm swing sent.
- `Interests::ENTITIES` / `PLAYER_LIST` can change mid-session; new `Interests::PLAYER_SKINS`.

### ghast-world
- Opt-in block-entity store (`WorldConfig::with_block_entities`): signs and tile entity data on
  1.8, chunk block entities and tile entity data on 1.16.5; `Column::block_entities()`.

### ghast-entity
- `PlayerInfo::textures` (skin property), opt-in via `Config::with_skins`.

## 0.1.3 — 2026-11-05

### ghast-client
- A malformed chunk packet no longer ends the session: the error is logged (rate-limited) and
  play continues, as the vanilla client does. `ClientError::World` is no longer returned.
- Opt-in `GHAST_DUMP_BAD_CHUNK=<dir>` writes the first rejected chunk bodies for bug reports.

### ghast-world
- A truncated 1.8 `map_chunk` now leaves the world as vanilla's chunk fill does: a ground-up
  chunk keeps a loaded column, blocks are filled up to the last complete pair, light and biome
  arrays only when whole. (Seen on a real server's login lobby: mask 1 with only the 256 biome
  bytes.)

## 0.1.2 — 2026-11-05

### ghast-client
- Fix: after `TickContext::close_window()` the client still treated the server-opened window
  as open, so held mouse buttons stayed blocked (no digging or placing) for the rest of the
  session. Closing a window on the client side now clears it, and the buttons follow the
  inventory's own screen state, as in vanilla.

## 0.1.1 — 2026-11-05

### ghast-client
- `Behavior::raw_packets`: receive selected inbound frames undecoded in `TickEvents::raw`
  (capped per tick, overflow counted in `raw_dropped`).
- `TickEvents::teleports`: every server position packet in arrival order, with the pose that
  was sent just before it and the resolved pose after it.
- `TickContext::last_inbound()` and `TickContext::planned_look()`.
- Fix: holding the left button on an instantly breakable block could send two `START_DIGGING`
  packets for the same position in one tick (flagged by Grim as AirLiquidBreak); the block is
  now predicted as air immediately, as vanilla does.

### All crates
- Version bump only.

## 0.1.0 — 2026-11-04

First release: 1.8.9 and 1.16.5 protocol, login (offline, Microsoft), SOCKS5, chunks,
entities, vanilla-exact player physics, window click and crafting prediction,
dig / place / use, and the fixed-tick bot API.
