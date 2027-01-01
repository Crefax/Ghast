# Integrating ghast-viewer into a bot

This guide is for apps built on [ghast](https://crates.io/crates/ghast). It shows how to give each
bot a bot screen, protect it with a token, and record what the bot saw: always, on demand, or with
a dash cam that saves the last minutes when something happens. The full example is
[`examples/dashcam_nearby.rs`](examples/dashcam_nearby.rs).

The viewer is read-only. It watches the bot's ticks and never writes to the game connection, and
the page can only send clock pings, flow-control ACKs, which panels it shows and playback controls.
1.8.9, 1.12.2, 1.16.5, 26.1, 26.2, 26.3 and 26.4 sessions are drawn, each with the blocks, items and
entities of its own version.

## 1. Wrap the behaviour

Use one `Viewer` per bot. Build the client with `viewer.world_config()` so ghast keeps biomes and
block entities. Without it, signs have no text, heads and banners no skin and patterns, and grass and
leaves the colours of plains. (The function `ghast_viewer::world_config()` also keeps the light the
server sends. The page does not need it: it works the light out itself.)

```rust
use ghast_client::{Account, Client, GameVersion};
use ghast_viewer::{Viewer, ViewerConfig};

let viewer = Viewer::new(ViewerConfig::new("ViewerBot").port(8090));
let client = Client::new(addr, GameVersion::V1_8_9, Account::offline("ViewerBot")?)
    .world_config(viewer.world_config());
let mut bot = viewer.watch(my_behaviour); // Watched<MyBehaviour>
viewer.start().await?;                    // serves http://127.0.0.1:8090/
client.run(&mut bot).await?;
```

`Watched<B>` passes everything through to your behaviour: `interests` (combined with the
viewer's), raw packets, `start`, `tick`, `running`, `after_tick` and `stop`. The viewer reads the
bot in `after_tick`, after the movement step, so the page shows the pose the server has. A
finished behaviour is not ticked any more, but the screen keeps showing the bot. Use
`bot.inner()` / `inner_mut()` to reach your behaviour.

Keep the same `Viewer` (and the same `Watched`, or `viewer.watch(..)` a new behaviour) across
reconnects. A new session resets the page by itself.

### As a plugin

A bot built on ghast-ext's `Ext` can install the viewer as a plugin instead of wrapping it
(feature `plugin` of this crate, or the facade's `plugins`; experimental until 1.0). The viewer
is fed the same way, after each tick's movement step, takes no control of the player and is
told when the session ends. Other code finds it with `bot.get::<Viewer>()`.

```rust,ignore
use ghast_ext::Ext;

let mut bot = Ext::new(|bot| async move {
    bot.wait_ticks(20 * 60).await;
    Ok(())
})
.plugin(viewer.clone()); // instead of viewer.watch(..)
viewer.start().await?;
client.run(&mut bot).await?;
```

### The bot's walks

As a plugin, the viewer shows where the bot walks with `Bot::goto`, `Bot::follow_path` and their variants,
in the main task and in other plugins: the path it really follows, darker where it has been, and its goal
with the number of steps that are left. It follows every new plan and is gone when the walk ends.

- `ViewerConfig::walks(false)` switches it off.
- An `Ext` that is wrapped with `viewer.watch(ext)` needs one line before that, once for all sessions:
  `viewer.show_walks(&ext.bot())` (feature `plugin`, too).
- A long path is shown for some 250 steps ahead. A page gets about 2.5 KB/s for it while the bot sprints,
  and nothing while it stands. Without a page or a recording nothing is made.
- These layers (their names begin with `ghast:`) are not among the 16 of `Viewer::draw`, and `erase_all`
  leaves them.
- A program that wants the same for itself reads `bot.walk()`.

## 2. Ports, tokens and access

- **Port:** each bot needs its own port (`.port(..)`). With one bot per process, pass it in the
  bot's config. The default, port 0, picks a free one; `viewer.start()` returns the address.
- **Host:** the default is `127.0.0.1`. To reach the screen from elsewhere, either put a reverse
  proxy in front of it (it passes WebSockets) or bind `.host([0, 0, 0, 0].into())`, and **always set a
  token** when you do.
- **Token:** with `.token(..)`, every route needs it:
  - Open `/?token=<token>` once. The page sets an `HttpOnly; SameSite=Strict` cookie, so links
    without the token keep working afterwards.
  - Programs send `Authorization: Bearer <token>`.
  - Without the token, the answer is `401`. The comparison runs in constant time.
- **No token:** anyone who reaches the address may watch, except other web sites through your
  browser. A request must name the server by IP address or as `localhost` (`Host`), and its
  `Origin`, if it has one, must be the server's own; otherwise the answer is `403`. Native clients
  send no `Origin` and need nothing. A proxy that serves the viewer under a DNS name, or another
  page that opens `/ws` itself, needs a token; with one, `Host` and `Origin` are not looked at.
- **Routes:**
  - `/` is the page. `?mode=fp|tp|free` picks the camera and `?replay=<name>` plays a recording.
  - `/status` returns `{running, port, viewers, inGame, account}` for a dashboard or hub.
  - `/replays` lists the recordings.
- **Idle stop:** the server stops itself after `.idle(..)` (default 60 s) with no page
  open, and it costs nothing while stopped. Call `viewer.start().await` again when someone asks
  for the screen. It is idempotent and returns the running address. A browser says when a page is
  closed; one that vanished without that (a locked phone, a sleeping laptop, a broken connection) is
  waited for at least 30 minutes, so that it finds the server when it wakes up.
- **Status line:** `viewer.set_status(status, message)` sets the line under the bot's name, and
  the message shown while the bot is not in a world (e.g. "reconnecting in 30 s").

### Showing what the bot plans

`viewer.draw(name, layer)` shows a layer in the world: one line, boxes and marks with a text. Call it from
the behaviour or from any other thread. The next `draw` of the same name replaces the layer,
`viewer.erase(name)` and `viewer.erase_all()` take it away. The walks of a ghast-ext bot are shown without
it (section 1). A behaviour that ticks a ghast-pathfinder `Follower` of its own shows its path like
this, in its `tick`:

```rust
use ghast_viewer::Layer;

self.follower.tick(ctx);
match self.follower.path() {
    Some(path) => {
        let line = path.steps.iter().map(|s| s.target());
        let done = self.follower.steps_done();
        self.viewer.draw("path", Layer::new().line(line).done(done));
    }
    None => self.viewer.erase("path"),
}
self.viewer.draw("chest", Layer::new().color(0xffc040).block(chest).mark(chest, "sell here"));
```

- Points are `[f64; 3]` or `Vec3`, or a block's `[i32; 3]` or `BlockPos`: then the middle of its floor.
  `.done(n)` draws the first `n` points of the line darker: the bot has been there.
- The same layer again costs a comparison and sends nothing. A changed one reaches the pages within half
  a second, as a whole: a small one with the next tick, one of more than 256 points, boxes and marks at
  most twice a second. A long path that changes all the time is dear all the same (4096 points are
  about 100 KB each time, for every page and in recordings): draw the part that is near, or draw it less
  often. While nobody watches a layer is only kept, so a page that opens later shows it.
- Layers belong to the world: in another dimension, on another server and after the end of the session they
  are gone. What the behaviour draws in its first tick in the new world stays, and what is drawn before
  the join waits for it. A death leaves them: erase what no longer holds.
- Recordings, clips and replays have them, too.
- At most 16 layers, each with 4096 points, 512 boxes and 256 marks; what is over that is left out.

The example `auto_eat` of the crate `ghast` has the viewer as a plugin, which shows its walks, and sets the
status line.

## 3. Entities

`ViewerConfig::entities(EntityTracking::…)` controls when the viewer has the client track entities,
the tab list, skins and equipment (armour and held items):

| setting | cost | page |
|---|---|---|
| `Always` (default) | all of it for the whole session | a page opened later shows everything at once |
| `WhileWatched` | none while nobody watches or records, unless your behaviour tracks entities (below) | entities appear as the server sends them again (when they move into view or respawn) |
| `Off` | none | the viewer asks for nothing: only the entities your behaviour tracks, with what it asked for |

If your behaviour tracks entities itself (a guard that looks for players asks for
`Interests::ENTITIES` or `ENTITY_TRACKING`), it shares one tracker with the page. The client starts
that tracker empty whenever its settings change, and the tab list, skins and equipment are such
settings. So with `WhileWatched` the viewer then asks for them for as long as your behaviour
tracks entities, whether a page is open or not: a page that opens or closes never makes the
behaviour lose the entities it knows, and it shows them all at once. On a busy server the tab list
is the most expensive part of this; `Off` avoids it.

This works for a behaviour wrapped with `viewer.watch(..)`. A viewer installed as a plugin does not
see what the rest of the bot asks for: with `WhileWatched`, a page that opens or closes restarts
the tracker of a bot that tracks entities. Use `Always` or `Off` there, or wrap the `Ext` with
`viewer.watch(..)`.

### Panels, chat, particles

The page always has the bot's own numbers, items, open window and effects. The rest is up to you:

| option | default | what it does | what a page that opens later misses |
|---|---|---|---|
| `.panels(PanelTracking::…)` | `Always` | teams (prefixes, name colours), scoreboard, boss bars, titles, the header and footer of the player list | `Always`: nothing. `WhileWatched`: all of it until the server sends it again; most servers send it once, at the join. `Off`: the viewer never asks for it |
| `.chat(ChatLog::…)` | `WhileWatched` | the last 100 lines of the chat | `WhileWatched`: what was said before a page was open. `Always`: nothing. `Off`: there is no chat |
| `.particles(bool)` | on | the particles servers send, while somebody watches | (they are gone after a moment) |
| `.biomes(bool)` | on | biomes for the colours of grass, leaves and water, through `viewer.world_config()` | (off: the colours of plains, less memory) |

The player list itself comes with `.entities(..)`. While a page is open but shows no panels, it says so
and the bot does without that work, as if nobody watched them. A recording has everything.

## 4. Textures and the cache

Textures and models come from the vanilla client jar of the session's own version, which is never
shipped with this crate. The first page that asks for its files makes the viewer look for it; a jar
that is not there is downloaded from Mojang's servers (SHA-1 checked, 8 to 43 MB) into `cache_dir`.
The viewer builds the page's files from it (well under a second) and keeps them there; later starts do
not need the jar. Recordings made by releases up to 0.9.2 are drawn with the blocks of 1.8.9, whatever
the bot played, and need that jar.

- Use an **absolute, shared** `cache_dir` for all bots on a machine, whatever versions they play
  (the default `.cache/ghast-viewer` is relative to the working directory). Several bot processes
  may start at once: one downloads and builds, the others wait and use its files.
- Offline machines: `.client_jar(path)` points at a local copy for one version,
  `.client_jar_dir(path)` at a folder with one for each (`26.4.1.jar`, …, or the launcher's
  `versions` folder). The download needs the default `download` feature.
- Without the jar of a version, a jar of a related one stands in if there is one (26.3 for 26.4).
- `cargo run --example dump_assets -- 26.4.1 <folder>` writes a version's files to look at.

### What goes out, and through which proxy

A bot that plays through a SOCKS5 proxy does not make its viewer use that proxy. Built with
`Viewer::new`, the viewer sends these requests **directly, from the machine's own address**:

- client jars and their two manifests (`piston-meta.mojang.com` and the host the manifest
  names), once per version and cache folder, when a page asks for the files of a version and there is
  no jar of it;
- the skins and capes of players and player heads in sight, the skins of the players in the player
  list (the first 100, for their faces) and of heads among the bot's items and in open windows
  (`textures.minecraft.net`), while a page, a recording or a dash cam runs.

Give the viewer the bot's proxy to send them through it:

```rust
use ghast_client::connect::Socks5Proxy;

let proxy: Socks5Proxy = "socks5h://user:pass@proxy.example:1080".parse()?;
let viewer = Viewer::with_download_proxy(ViewerConfig::new("ViewerBot").port(8090), proxy);
```

- The proxy resolves the host names. If it does not work there are no skins (and no jar), never
  a direct request. Its credentials do not appear in logs or errors.
- Bots in one process share the downloaded files. What several of them need is fetched once, by
  the first viewer that asks and the way that viewer is set up: give every viewer a proxy if
  none of them may go out directly.
- Without `Viewer::with_download_proxy`, the proxy variables of the environment (`ALL_PROXY`,
  `HTTPS_PROXY`, `HTTP_PROXY`) apply, if they are set.
- To send nothing at all, build without the `download` feature and set `.client_jar_dir(path)`;
  players then have the default skins.
- The page itself loads only from the viewer.

## 5. Recordings

A recording is exactly what a page would have received:

- `<dir>/<name>.rec` holds the frames (gzip).
- `<dir>/<name>.json` holds the meta: account, start, end, sizes, frame count and an optional note.
- Names are the UTC start time, `YYYY-MM-DD_HH-MM[-n]`.

The page lists the recordings of `ViewerConfig::replay_dir` and plays them back with pause, speed
(1–16×) and seeking. Write recordings into that folder.

```rust
use ghast_viewer::FeedRecorder;

let mut rec = FeedRecorder::start(&viewer, &replay_dir); // on disk at once
// …
let meta = rec.stop(); // also on drop
```

- A recording may start before the bot joins. Its clock starts at the first in-game frame, so
  0:00 shows the bot in the world.
- It holds the session as its own version has it, with panels, entities and effects (wire revision 2 in
  [docs/protocol.md](docs/protocol.md)), and so do the clips of the dash cam. Recordings made by releases up
  to 0.9.2 still play; those releases cannot play the new ones.
- It takes about the CPU of one watching page, and little space after the first view (section 8).
- A crash leaves a playable file: the data is flushed every 10 s, and only the `end` time is
  missing.
- A runaway recording stops at 400 MB of raw frames.
- The bot's tick only hands the frames over; a thread of the recording compresses and writes them.
  `stop()` (and the drop) waits until the file is complete and on the disk: call it off the tick thread.
- When the disk is full, or so slow that more than 32 MB wait for it, the recording ends by itself with a
  warning in the log. What it has up to there plays.
- A replay holds the whole recording in the bot's memory while a page plays it. One that needs more than
  half of the free memory is refused, and the page says why (on Linux; elsewhere the free memory is not
  known and nothing is refused).

To record only part of the time (e.g. while the bot works in a certain area), start a
`FeedRecorder` when entering and `stop()` it when leaving. Check the condition every second or
so, not every tick.

## 6. Dash cam

`DashCam` keeps the last few minutes in memory and saves them on demand, plus a little more after
the trigger. This is the cheap way to keep evidence of rare events (a player came near, the bot
took damage, a staff message arrived) without recording all day.

```rust
use ghast_viewer::{DashCam, DashCamOptions};

let v = viewer.clone();
let options = DashCamOptions::default()
    .active(move || v.status().in_game /* && !paused */)
    .every(Duration::from_secs(120)) // a new in-memory segment this often
    .life(Duration::from_secs(240)) // … each kept this long: ≥ 2 min before the trigger
    .after(Duration::from_secs(60)) // keep recording this long after the trigger
    .max_bytes(256 << 20) // folder limits, applied before and after each clip
    .max_age(Duration::from_secs(7 * 86_400));
let cam = DashCam::start(&viewer, &replay_dir, options);
// later, on an event:
if let Some(name) = cam.clip("player near: Alex") { /* link /?replay=<name> */ }
```

- A clip covers at least `life − every` before the trigger and `after` after it. Right after
  buffering began it covers less, and with nothing buffered yet it starts at the trigger. A second
  `clip()` while one runs extends it and returns the same name, so triggers do not need a
  debounce for correctness, only to keep logs quiet.
- Nothing is compressed in the bot's tick: a thread does it whenever a segment has gathered 4 MB. A
  segment takes at most those and what is compressed: 1 to 3 MB for the 4 minutes of a bot that stands or
  walks, 18 MB with 200 mobs around it that all move in every tick. By default two segments run at a
  time, for a moment three. One that takes more than 64 MB ends and the next one begins: then the
  buffer reaches back less far.
- `clip()` writes the buffered minutes to disk. Call it off the tick thread:
  have the behaviour send the note over a channel to a task that calls it inside
  `spawn_blocking`, as the example does. It returns `None` when nothing could be kept, also when the
  disk is full: then no file stays behind.
- `active` gates the buffer. Outside it (not in a world, bot paused) nothing is buffered and
  nothing costs. While active, the dash cam costs about what a recording costs.
- **A trigger for "a player came near"** (from the example): every tick, look at
  `ctx.entities()` for player entities with a tab-list name (`player_name`). Skip yourself, your
  app's other bots and server NPCs (UUID version 2). The entity tracking range of the server
  (48 blocks for players by default) is how far a bot can see players at all.

## 7. Pruning

The dash cam prunes its folder before and after every clip (`max_bytes`, `max_age`, never the clip just
saved). For `FeedRecorder` recordings, call it yourself, e.g. when a recording stops and once at
start-up:

```rust
ghast_viewer::prune_recordings(&replay_dir, 512 << 20, Duration::from_secs(14 * 86_400), None);
```

It removes the oldest recordings until the folder fits both limits. Recordings in progress stay
(also other bots' in the same folder), unless nothing was written to them for 10 minutes, e.g. while
the bot is offline: pass `Some(name)` to keep one in any case.

## 8. Costs

Measured on x86-64 (WSL), one bot process, default options, over 30 to 70 seconds each:

| state | CPU (one core), no page | one page | RSS with the page |
|---|---|---|---|
| 26.4.1, standing in a landscape | 0.25 % | 0.27 % | 38 MB |
| 26.4.1, standing among 211 entities | 0.33 % | 0.50 % | 22 MB |
| 1.8.9, moving (movement course) | 0.30 % | 0.50 % | 18 MB |

This is the whole bot, not the viewer alone. The server had nobody else on it: a busy one, with its
player list, scoreboard and moving mobs, costs more. A page of a moving bot gets about 1.5 KB/s, 20
poses a second plus the columns along the way, one of a standing bot 100 bytes/s. Without the panels
(`PanelTracking::Off`, or a page that hides them) these numbers were the same: panels cost when they
change.

A recording among the 211 entities took 0.50 %, as a page did (0.47 % in the same series). Its file begins
with everything in view: 1.5 MB for the 225 columns of the landscape, 12 KB for those of a flat world.
After that a standing bot adds 2 to 3 KB a minute. One that moves adds its way and the new columns, about
7 KB each in that landscape. A dash cam does the same while it is active, but begins anew with every
segment (`every`), with all that is in view.

While nobody watches and nothing records, the viewer builds no frames and copies no columns. Its only
work is what the client keeps for a page that comes later: the panels with `PanelTracking::Always`,
the entities with `EntityTracking::Always`. Column encoding runs off the tick thread, and each
column is encoded once for all pages. A page that falls behind gets its column stream paused
by the flow-control window and its per-tick extras dropped, never queued without bound; one that falls
far behind (1 MiB) starts over with the world as it is once it can.

A panic inside the viewer never reaches the bot: it is logged, the pages and recordings end, and pages
connect again to a viewer that starts anew after a pause. (Not in a program built with
`panic = "abort"`: there every panic ends the process.)
