//! Item frames with the `ghast-ext` helpers: finds the nearest item frame, equips `--held NAME`,
//! right-clicks the frame to put the item in ([`Bot::interact`]), right-clicks again to turn
//! it, then left-clicks to knock it out ([`Bot::attack`]) and looks for the dropped item.
//! After each step it runs that step's `--check-put` / `--check-turn` / `--check-knock`
//! command (the bot must be op) and prints the server's answers, so a script can confirm the
//! result on the server's side. `lab/item_frame.sh` drives it.
//!
//! Output lines (for scripts): `FRAME <id> <name> <x> <y> <z>`, `PUT`, `TURN`, `KNOCK`,
//! `DROP <item id> <count>` (the nearest item entity after the knock), `CHAT[<step>] <text>`
//! for every chat line after a step (the checks' answers), `FAIL <step> <error>`.
//!
//! ```text
//! cargo run -p ghast --release --features ext --example item_frame -- \
//!     --host 127.0.0.1 --port 25636 --username GhastBot9 --version 26.3 --minutes 1 \
//!     --held diamond
//! ```
//!
//! Two map modes instead of the clicks (`lab/framed_map.sh` drives them):
//! - `--draw-map`: equips an empty map, uses it (the server makes a filled map of the area),
//!   keeps it in the hand until the picture stops changing, prints `HELD <map id>` and
//!   `MAP <id> <scale> <hash> <x>,<z>=<byte> ...`, then `READY`, and waits until the map has
//!   left the hand (the script clears it): `CLEARED`.
//! - `--framed-maps`: prints every item frame near (`ENTITY <id> <x> <y> <z>`), what
//!   [`Bot::framed_maps`] lists (`FRAMED <id> <bx> <by> <bz> <facing> <map id> <rotation>
//!   <quarter turns>`) and, per frame, the result of [`Bot::wait_for_framed_map`]:
//!   `PIXELS <id> <map id> <ticks> <scale> <hash> <x>,<z>=<byte> ...` or `NOMAP <id> <error>`.
//!
//! `<hash>` is the FNV-1a 64 of the map's 128 × 128 colour bytes; `--pixel X,Z` (repeatable)
//! names the colour bytes to print.

mod support;

use ghast::Interests;
use ghast::ext::{Bot, Error, Event, Ext, WhenDone};
use ghast::maps::MapState;

/// The example's own options (the rest are the examples' common ones).
#[derive(Debug, Clone)]
struct Opts {
    held: String,
    check_put: Option<String>,
    check_turn: Option<String>,
    check_knock: Option<String>,
    draw_map: bool,
    framed_maps: bool,
    pixels: Vec<(usize, usize)>,
}

impl Opts {
    fn take(args: Vec<String>) -> (Opts, Vec<String>) {
        let mut o = Opts {
            held: "diamond".into(),
            check_put: None,
            check_turn: None,
            check_knock: None,
            draw_map: false,
            framed_maps: false,
            pixels: Vec::new(),
        };
        let mut rest = Vec::new();
        let mut it = args.into_iter();
        while let Some(a) = it.next() {
            match a.as_str() {
                "--held" => o.held = it.next().expect("--held NAME"),
                "--check-put" => o.check_put = it.next(),
                "--check-turn" => o.check_turn = it.next(),
                "--check-knock" => o.check_knock = it.next(),
                "--draw-map" => o.draw_map = true,
                "--framed-maps" => o.framed_maps = true,
                "--pixel" => {
                    let p = it.next().expect("--pixel X,Z");
                    let (x, z) = p.split_once(',').expect("--pixel X,Z");
                    o.pixels
                        .push((x.parse().expect("pixel x"), z.parse().expect("pixel z")));
                }
                _ => rest.push(a),
            }
        }
        (o, rest)
    }
}

/// FNV-1a 64 of the map's colour bytes.
fn hash(map: &MapState) -> u64 {
    map.colors().iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// `<scale> <hash> <x>,<z>=<byte> ...` for the `MAP` / `PIXELS` lines.
fn picture(map: &MapState, pixels: &[(usize, usize)]) -> String {
    let mut s = format!("{} {:016x}", map.scale(), hash(map));
    for &(x, z) in pixels {
        let b = map.color_at(x, z).map_or(-1, i32::from);
        s.push_str(&format!(" {x},{z}={b}"));
    }
    s
}

/// `--draw-map`: an empty map used in the hand, held until its picture is still.
async fn draw_map(bot: Bot, o: Opts) -> Result<(), Error> {
    bot.wait_ticks(100).await;
    if let Err(e) = bot.equip("map").await {
        println!("FAIL equip {e}");
        return Ok(());
    }
    // straight up: the click goes into the air (an item use), not on a block
    bot.look(0.0, -90.0).await?;
    bot.wait_ticks(5).await;
    if let Err(e) = bot.right_click().await {
        println!("FAIL use {e}");
        return Ok(());
    }
    // The client predicts the use as vanilla's does (a filled map with a client-side id) until
    // the server's slot update names the real one: take the id once it held for 20 ticks.
    let (mut id, mut same) = (None, 0);
    for _ in 0..200 {
        let now = bot.held_map_id().await?;
        if now.is_some() && now == id {
            same += 1;
            if same >= 20 {
                break;
            }
        } else {
            (id, same) = (now, 0);
        }
        bot.wait_ticks(1).await;
    }
    let Some(id) = id else {
        println!("FAIL no filled map in the hand");
        return Ok(());
    };
    println!("HELD {id}");
    // the server draws a few columns per tick: wait until 40 ticks pass without a change
    let (mut last, mut still) = (None, 0);
    for _ in 0..400 {
        let h = bot.map(id).await?.map(|m| hash(&m));
        if h.is_some() && h == last {
            still += 1;
            if still >= 40 {
                break;
            }
        } else {
            (last, still) = (h, 0);
        }
        bot.wait_ticks(1).await;
    }
    match bot.map(id).await? {
        Some(m) => println!("MAP {id} {}", picture(&m, &o.pixels)),
        None => println!("FAIL no data for map {id}"),
    }
    println!("READY");
    for _ in 0..400 {
        if bot.held_map_id().await? != Some(id) {
            println!("CLEARED");
            return Ok(());
        }
        bot.wait_ticks(1).await;
    }
    println!("FAIL map still in the hand");
    Ok(())
}

/// `--framed-maps`: the frames near, the framed maps and each frame's wait.
async fn framed_maps(bot: Bot, o: Opts) -> Result<(), Error> {
    bot.wait_ticks(100).await;
    let frames = bot
        .find_entities(|e| named(e.name, "itemframe"), 24.0)
        .await?;
    for f in &frames {
        println!("ENTITY {} {} {} {}", f.id, f.pos.x, f.pos.y, f.pos.z);
    }
    for f in bot.framed_maps().await? {
        println!(
            "FRAMED {} {} {} {} {:?} {} {} {}",
            f.entity_id,
            f.block.x,
            f.block.y,
            f.block.z,
            f.facing,
            f.map_id,
            f.rotation,
            f.quarter_turns()
        );
    }
    for f in &frames {
        let start = bot.tick();
        match bot.wait_for_framed_map(f.id, 100).await {
            Ok((fm, _)) => {
                let ticks = bot.tick() - start;
                // a picture may come in several packets: let it settle, then read it again
                bot.wait_ticks(40).await;
                match bot.map(fm.map_id).await? {
                    Some(m) => println!(
                        "PIXELS {} {} {ticks} {}",
                        f.id,
                        fm.map_id,
                        picture(&m, &o.pixels)
                    ),
                    None => println!("FAIL map {} gone", fm.map_id),
                }
            }
            Err(e) => println!("NOMAP {} {e}", f.id),
        }
    }
    Ok(())
}

/// Runs `cmd` (without the `/`) and prints the chat lines that follow as `CHAT[<step>] <text>`:
/// until 20 ticks after the first line, at most `ticks` ticks.
async fn check(bot: &Bot, step: &str, cmd: &Option<String>, ticks: u64) {
    let Some(c) = cmd else { return };
    let mut ev = bot.events();
    bot.chat(format!("/{c}"));
    let start = bot.tick();
    let mut end = start + ticks;
    let mut first = None;
    while bot.tick() < end {
        match bot.timeout(end - bot.tick(), ev.recv()).await {
            Ok(Some(Event::Chat(m))) => {
                println!("CHAT[{step}] {}", m.plain());
                if first.is_none() {
                    first = Some(bot.tick() - start);
                    end = end.min(bot.tick() + 20);
                }
            }
            Ok(Some(_)) => {}
            _ => break,
        }
    }
    if first.is_none() {
        println!("WAIT[{step}] no line in {ticks} ticks");
    }
}

/// `true` for a type name of this kind on any version (1.8's minecraft-data names are
/// `ItemFrame` and `Item`, later ones `item_frame` and `item`).
fn named(name: &str, kind: &str) -> bool {
    name.replace('_', "").eq_ignore_ascii_case(kind)
}

/// The nearest item frame within 6 blocks (the lab script summons it), waiting up to 5 s.
async fn frame(bot: &Bot) -> Result<i32, Error> {
    for _ in 0..100 {
        if let Some(f) = bot
            .nearest_entity(|e| named(e.name, "itemframe"), 6.0)
            .await?
        {
            println!(
                "FRAME {} {} {} {} {}",
                f.id, f.name, f.pos.x, f.pos.y, f.pos.z
            );
            return Ok(f.id);
        }
        bot.wait_ticks(1).await;
    }
    Err(Error::Timeout)
}

async fn run(bot: Bot, o: Opts) -> Result<(), Error> {
    if o.draw_map {
        return draw_map(bot, o).await;
    }
    if o.framed_maps {
        return framed_maps(bot, o).await;
    }
    // the join's packets, and the lab script's frame and items
    bot.wait_ticks(100).await;
    let id = match frame(&bot).await {
        Ok(id) => id,
        Err(e) => {
            println!("FAIL frame {e}");
            return Ok(());
        }
    };
    if let Err(e) = bot.equip(o.held.as_str()).await {
        println!("FAIL equip {e}");
    }
    bot.wait_ticks(5).await;
    match bot.interact(id).await {
        Ok(()) => println!("PUT"),
        Err(e) => println!("FAIL put {e}"),
    }
    bot.wait_ticks(10).await;
    check(&bot, "put", &o.check_put, 100).await;
    match bot.interact(id).await {
        Ok(()) => println!("TURN"),
        Err(e) => println!("FAIL turn {e}"),
    }
    bot.wait_ticks(10).await;
    check(&bot, "turn", &o.check_turn, 100).await;
    match bot.attack(id).await {
        Ok(()) => println!("KNOCK"),
        Err(e) => println!("FAIL knock {e}"),
    }
    bot.wait_ticks(20).await;
    match bot.nearest_entity(|e| named(e.name, "item"), 4.0).await? {
        Some(d) => {
            let (item, count) = d.item.unwrap_or((-1, 0));
            println!("DROP {item} {count}");
        }
        None => println!("FAIL drop no item entity near"),
    }
    check(&bot, "knock", &o.check_knock, 100).await;
    bot.wait_ticks(20).await;
    Ok(())
}

fn main() {
    let (so, rest) = Opts::take(std::env::args().skip(1).collect());
    let opts = support::Options::parse_from(rest);
    support::init_logger(opts.verbose);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let mut ext = Ext::new(move |bot| run(bot, so.clone()))
        .name("item_frame")
        .interests(Interests::CHAT | Interests::ENTITIES | Interests::MAPS)
        .when_done(WhenDone::Disconnect);
    let limit = opts.limit();
    let ok = rt.block_on(async {
        let client = match opts.client() {
            Ok(c) => c,
            Err(e) => {
                log::error!("{e}");
                std::process::exit(2);
            }
        };
        let shutdown = async {
            let stop = async {
                #[cfg(unix)]
                {
                    let mut term =
                        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                            .expect("SIGTERM handler");
                    tokio::select! {
                        _ = tokio::signal::ctrl_c() => {}
                        _ = term.recv() => {}
                    }
                }
                #[cfg(not(unix))]
                let _ = tokio::signal::ctrl_c().await;
            };
            match limit {
                Some(l) => {
                    tokio::select! {
                        () = stop => {}
                        () = tokio::time::sleep(l) => log::warn!("time limit reached"),
                    }
                }
                None => stop.await,
            }
        };
        match client.run_until(&mut ext, shutdown).await {
            Ok(e) => {
                log::info!("session ended: {e:?}; result {:?}", ext.result());
                matches!(ext.result(), Some(Ok(())))
            }
            Err(e) => {
                log::error!("session failed: {e}");
                false
            }
        }
    });
    std::process::exit(if ok { 0 } else { 1 });
}
