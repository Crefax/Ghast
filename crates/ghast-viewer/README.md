# ghast-viewer

A bot screen for bots built on [ghast](https://crates.io/crates/ghast): a live 3D view of the
bot's world in the browser (first person, third person or a free camera), plus recordings, a
dash cam and replays on the same page.

- **Read-only.** The viewer wraps your behaviour and reads the bot in `after_tick`; it never
  writes to the game connection. The page can only send clock pings, flow-control ACKs, which
  panels it shows and playback controls.
- **Free while nobody watches.** No frames are built and no columns copied until a page is
  open; the server stops itself after an idle timeout.
- **One per bot.** Each bot serves its own page on its own port, on `127.0.0.1` by default,
  optionally protected by a token.
- **No game assets in the crate.** Textures and models are built at run time from the vanilla
  client jar of the session's version, downloaded from Mojang's servers into a local `.cache/ghast-viewer`
  (feature `download`, on by default), or read from a local copy (`ViewerConfig::client_jar`,
  `ViewerConfig::client_jar_dir`).
- 1.8.9, 1.12.2 (and 1.12.1), 1.16.5 (and 1.16.2 / 1.16.3), 26.1, 26.2, 26.3 and 26.4 (and 26.4.1) sessions
  are drawn (26.1 / 26.2 / 26.3 / 26.4 with the `v26_1` / `v26_2` / `v26_3` / `v26_4` features, on
  by default), each with the blocks, light, sky, entities, items, particles, HUD, fonts and texts of its
  own version, at the world's full height. 26.3's render-only packets (`add_transient_block`,
  `post_effects`) are not shown. The page works the light out itself: when a torch near the border of a chunk
  is removed while that chunk is out of view, its glow stays in the chunk beside it until something changes there.
- Recordings made by releases up to 0.9.2 still play. They hold blocks and items of 1.8.9 only, so that
  is what they show, whatever the bot played: newer ones as a look-alike, the 256 rows around the bot.

## Use

Through the facade crate:

```sh
cargo add ghast --features viewer     # ghast::viewer
```

or on its own: `cargo add ghast-viewer`.

```rust,ignore
use ghast::viewer::{Viewer, ViewerConfig};
use ghast::{Account, Client, GameVersion, Idle};

let viewer = Viewer::new(ViewerConfig::new("Bot").port(8090));
let addr = viewer.start().await?;
println!("open http://{addr}/");
let client = Client::new("127.0.0.1:25565".parse()?, GameVersion::V1_8_9, Account::offline("Bot")?)
    .world_config(viewer.world_config());
let mut behaviour = viewer.watch(Idle);
client.run(&mut behaviour).await?;
```

A bot built on ghast-ext's `Ext` can install the viewer as a plugin instead (feature `plugin`,
experimental; the facade's `plugins` feature turns it on): `.plugin(viewer.clone())` in place
of `viewer.watch(..)`. It is fed the same way and takes no control of the player. The page then shows
the path the bot walks with `goto` or `follow_path`, how far it is and where it goes to
(`ViewerConfig::walks(false)` switches that off; with `viewer.watch(ext)`, call
`viewer.show_walks(&ext.bot())` for it).

The program can show on the page what else the bot is up to: a status line (`viewer.set_status(..)`) and
lines, boxes and marks in the world:

```rust,ignore
viewer.draw("chest", Layer::new().block(chest).mark(chest, "sell here"));
```

The server stops a minute (`ViewerConfig::idle`) after the last page was closed; the next
`viewer.start()` brings it back. A page that only vanished, because the phone was locked or the
connection broke, is waited for: at least 30 minutes, so that it can go on when it wakes up.

The integration guide ([INTEGRATION.md](INTEGRATION.md)) covers ports, tokens, drawing, recordings, the
dash cam and costs. The wire protocol between server and page is in
[docs/protocol.md](docs/protocol.md).

## Examples

```sh
cargo run -p ghast-viewer --release --example afk_viewer -- 127.0.0.1:25565 ViewerBot 8090
cargo run -p ghast-viewer --release --example dashcam_nearby -- 127.0.0.1:25565 ViewerBot 8090 <token> replays
cargo run -p ghast-viewer --example dump_assets -- 26.4.1 assets-out
```

## Web client

The page (TypeScript, WebGL2) lives in `web/`; its built files in `web/dist/` are committed and
embedded in the crate, so `cargo build` needs no Node. See [web/README.md](web/README.md) to
rebuild or test it.

## Licence

MIT OR Apache-2.0.
