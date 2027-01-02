# ghast-ext

Sequential, mineflayer-style async helpers for ghast bots. ghast's bot API is a per-tick
state machine (`Behavior::tick`): exact and cheap, but every multi-step job becomes an
explicit state enum. ghast-ext lets you write the same job as straight-line async code
without giving up the tick model.

Versions: one cargo feature each, `v1_8`, `v1_12_2`, `v1_16_5`, `v26_1`, `v26_2`, `v26_3`, `v26_4`
(default: all, plus `pathfinder`), forwarded to ghast-client, ghast-data and the path finder.
`goto` works on 1.8.9, 1.12.2, 1.16.5, 26.1, 26.2, 26.3, 26.4 and 26.4.1. Item and block names and ids follow the
connection's version, 26.x included.

```rust,no_run
use ghast_client::{Account, BlockPos, Client, Face, GameVersion, Interests};
use ghast_ext::{Ext, pathfinder::Goal};

# async fn run() -> Result<(), Box<dyn std::error::Error>> {
let mut bot = Ext::new(|bot| async move {
    bot.goto(Goal::Block([10, 64, 3])).await?;  // planned, physics-checked path
    let below = BlockPos::new(10, 63, 4);
    bot.dig(below).await?;                       // best hotbar tool, vanilla dig time
    bot.equip("cobblestone").await?;
    bot.place(BlockPos::new(10, 62, 4), Face::Up).await?;
    let m = bot.command("/balance", |m| m.plain().contains("Balance"), 100).await?;
    println!("{}", m.plain());
    Ok(())
})
.interests(Interests::CHAT);

let client = Client::new("localhost:25565".parse()?, GameVersion::V1_8_9, Account::offline("Bot")?);
client.run(&mut bot).await?;
# Ok(()) }
```

## How it works

`Ext` is a `Behavior` with a tiny single-threaded executor inside. Every tick it polls the
tasks that are ready; a task reaches the game only through `Bot::with`, which hands a closure
to the executor to run with that tick's `TickContext` and resumes the task in the same tick.
So every action is written inside `Behavior::tick`, before the tick's single movement packet,
in call order; dig / place are refused unless the **sent** crosshair is on the block (the
helpers aim first and act on a later tick); clicks wait while turning or while another click
is in flight; rotation is whole mouse counts. Nothing runs between ticks, the silent-server
guard holds everything, and there is no `unsafe`.

Helpers fail with `Error` when the world changes under them (teleport / setback, death), and
dropping a helper's future releases the keys and buttons it held, closes the inventory screen
it opened and puts a stack it carried on the cursor back. One task should own the
look and the movement keys at a time.

## Plugins, owners and leases (feature `plugins`, experimental)

With the feature `plugins` (off by default; experimental until 1.0), `Ext::plugin` installs
plugins next to the main task: each gets its own task every session, can offer `pub` methods
(found with `Bot::get`), send and receive typed events (`Bot::emit`, `Bot::subscribe`), wake its
task with a `Notify` (also on watched changes, `Bot::watch`) and observe every tick
(`Plugin::after_tick`). Ready-made plugins are in `ghast-plugins`.

The main task and each plugin are *owners*. The player's controls come in four parts
(`Control::MOVE`, `LOOK`, `HANDS`, `WINDOW`), and an owner drives a part through a lease
(`Bot::acquire`). Every helper takes the parts it uses; a waiter with a higher `Priority` asks
the holder to give way at its next safe checkpoint, only `Priority::URGENT` takes the controls by
force after `Ext::yield_limit` ticks, and an interrupted helper goes on by itself afterwards.
Without plugins every lease is granted at once and nothing changes, tick for tick. The crate
docs list what each helper takes; the guide's
[Plugins chapter](https://github.com/Crefax/Ghast/blob/main/docs/book/src/plugins.md) has the
rules for plugin authors and a worked example.

## API

- Executor: `Ext::new(main)` with `name`, `interests`, `when_done`, `auto_respawn`,
  `interrupt_on_teleport`, `bot`, `result`; `Bot::with`, `act`, `wait_ticks`, `next_tick`,
  `sleep`, `timeout`, `wait_until`, `spawn` (`JoinHandle`: await, `abort`, `is_finished`),
  `require`; snapshot reads `tick`, `version`, `pose`, `sent`, `eyes`, `health`, `is_dead`,
  `game_mode`, `held_slot`, `open_window`, `entity_id`, `dimension`; the server's own clock
  `server_time` (stands still while the server lags), `wait_server_ticks` (waits for the
  server's ticks, in steps of its once-a-second time update), `server_silent_for`. While the
  player is dead every helper fails with `Error::Died` (also after a login while dead).
- Looking: `look`, `look_at`, `look_at_block`, `yaw_pitch`; `predict_throw` (where a throw or
  bow shot from the current pose would fly and land, every version).
- Hands: `dig`, `dig_with(DigOptions)` (`from_inventory`: bring a faster tool from the main
  inventory first), `place`, `activate_block`, `consume`, `right_click` (one click, returns
  what it acted on), `fill_bucket` (aim at a liquid, click, wait for the filled bucket),
  `activate_item`, `deactivate_item` (mouse clicks: the right button changes once per tick,
  later calls follow in the next ticks), `swing`, `attack`, `interact` (one right click on an
  entity: an item frame takes the held item or turns its item, `attack` knocks it out),
  `left_click` (a vanilla click in the key handling, several per tick).
- Items: `count`, `find_item`, `held_item`, `select_slot`, `equip`, `equip_for_block`,
  `swap_to_hotbar`, `drop_slot`, `drop_held` (the drop key, one or the whole stack), `toss`,
  `click`, `close_window`, `open_container`, `container_items`, `deposit`, `withdraw`,
  `move_items` (exactly N items from one window slot to another), `put_item` (N matching
  items into a menu slot: fuel, anvil input, a grid cell); `ItemMatch` (name, id or
  predicate), `item_id`, `item_name`.
- World: `block_at`, `find_blocks`, `find_block` (`BlockMatch`: name, names or predicate;
  `Block` names raw states), `border` (the world border: centre, size now, size it moves to), `in_border`
  (whether a block is inside),
  `find_entities`, `nearest_entity`, `entity`, `player`.
- Chat and events: `chat`, `command`, `wait_for_chat`, `wait_for`, `events` (`Event`
  stream, with `Event::Hud`, `Event::TabComplete` and `Event::PickedUp`: an item, orb or
  arrow picked up by us or another player, with `Interests::ENTITY_EVENTS`; `Event::Raw`: the
  packets of `Ext::raw_packet_ids`, undecoded), `respawn`, `disconnect`;
  `tab_complete` (sends a completion request and waits for its answer), `hud` (what the HUD
  shows, with `Interests::HUD`).
- Screens: `sign_editor`, `wait_sign_editor` (after placing a sign), `write_sign` /
  `close_sign` (the vanilla sign screen's filter and packet; `Event::Sign`), `edit_book`
  (book and quill: Done or Sign with a title), `sleep_in` (right-click a bed and wait for the
  server), `leave_bed`, `sleeping` (`Event::Sleep`).
- Maps: `map(id)`, `held_map`, `held_map_id` (the filled map in the main hand),
  `wait_for_map(id, ticks)` (until the server sent the map's data); they turn on
  `Interests::MAPS`, which is better set up front (`ghast_client::maps`; every version).
  Maps on walls: `framed_maps` lists the item frames showing a map (entity id, block, facing,
  map id, rotation) and `wait_for_framed_map(entity_id, ticks)` waits for a frame's map
  pixels; they turn on `Interests::ENTITIES` (and `MAPS`). Every version, 26.x included.
- Fishing: `cast` (one right click with the rod, waits for the bobber), `wait_for_bite`,
  `reel_in`, `fish` (equip a rod, cast, wait for the bite, reel in; recast a bobber lost
  without a bite), `bobber` (`Event::Fishing`; entity tracking, which `cast` turns on when
  none is). The bite is exact on 1.16.5 / 26.x and the splash-sound heuristic on 1.8.9 /
  1.12.2 (`ghast_client::fishing`). Every version; lab-checked under Grim with
  `lab/fishing.sh`.
- Riding: `vehicle` (`Ride`: type name, seat, whether the client moves it), `mount` (right
  click until the server seats the player), `dismount` (sneak until off), `ride_jump` /
  `dash` (the jump bar: horse family jump, camel and nautilus dash), `boost` (carrot / warped
  fungus on a stick). Every version; lab-checked under Grim with `lab/mounts.sh`.
- Moving: `walk_straight_to`, `follow_straight` (straight line), `set_controls`; `goto` / `goto_with`, `goto_follower` (hands the follower
  back: why it failed, `Follower::stats`), `follow_path` / `follow_path_with` (feature
  `pathfinder`, on by default: ghast-pathfinder's planner and follower, re-exported as
  `ghast_ext::pathfinder`); `walk` (what `goto` or `follow_path` is walking now, from any task: the
  path, how far the bot is on it, the goal, whether it plans or waits; `Walk`), `walk_reader`.
  The planned walks work from any task, also one of another executor (`tokio::spawn`): the bot's
  own executor runs them in every tick, and dropping the caller's future stops them.

## Tests

`tests/helpers.rs` runs every helper group against an in-process 1.8 fake server
(`tests/support`) with a real login, real 50 ms ticks and real packets: look (server sees
the final look), look-at-block (face, out of reach, not loaded), dig (start / finish packets,
the swing and the movement packet after the start in the same tick, refusals), place and
equip from the hotbar (refusals), equip from the main inventory (number-key swap click),
toss, chest withdraw / deposit (shift clicks), chat / commands / events / teleports,
teleport interrupting a walk (keys released), straight walking, block and entity search,
the executor (ticks, same-tick `with`, timeouts, spawn / abort / panics, `act` order) and
`goto` around a wall.

`tests/versions.rs` runs the helpers on every game version (each enabled version feature)
against a version-generic fake server (`tests/fake`: hand-built 1.8.9, 1.12.2 and 1.16.5
packets; on 26.1, 26.2, 26.3 and 26.4 the login, configuration and join game of a captured
vanilla session, 26.4 with its own login order: compression switched around
`login_acknowledged`, then the brand and the empty mod list; then hand-built chunks and
answers, block-action sequences acknowledged): look and
look-at-block, chat / commands / teleport events, dig (start / finish, the swing before the
tick's end, refusals), place and equip, the number-key swap and toss clicks, chest withdraw /
deposit, block / entity search and straight walking, the `PickedUp` event, attacks until a
mob dies, interact / mount / dismount, item cooldowns (`held_cooldown`, `wait_cooldown`;
none on 1.8), another entity's arm swing (`ghast_entity::Event::Swing` in the tick's entity
events), fishing (cast, refused second cast, reel-in), the fire-and-forget hands
(`select_slot`, `swing`, `left_click`, `activate_block`, item-use clicks), single window clicks
(`click`, `swap_to_hotbar`, `drop_slot`) with `equip_for_block` and `dig_with`,
`nearest_entity`, `player`, `predict_throw`, death (`respawn`, `Ext::auto_respawn`),
`disconnect`, `tab_complete` and titles, the executor, teleport interrupts, `goto` and planning
over several ticks (feature `pathfinder`) and riding a pig (`mount`, `boost`, `ride_jump`,
`dismount`, the mount refusals) and `consume` (refused with a full food bar, eating until the
server ends the use), the sign editor (`sign_editor`, `wait_sign_editor`, `write_sign`,
`close_sign`: the server places the sign and opens it), `edit_book` (Done and Sign), beds
(`sleep_in`, `sleeping`, `leave_bed`), bites (`wait_for_bite`, `fish` with a bobber lost
without a bite and a timeout; the splash sound on 1.8.9 / 1.12.2, the biting flag after),
`dash` on a saddled horse (26.x: camel, with its cooldown) and following a mob the server
walks away (`follow_straight`, `follow_path` around a wall, `goto_with`), the
drop key and single right clicks (`drop_held`, `right_click`: into the air and on a block),
`fill_bucket`, `move_items` / `put_item` (the exact click lists and the refusals), dig with a
tool from the main inventory, a login while dead (`Died` at once), the server's clock
(`server_time`, `wait_server_ticks`), `Client::click_settle_ticks` and the teleport kinds.

Licensed under MIT OR Apache-2.0.
