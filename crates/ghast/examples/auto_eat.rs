//! A bot with two plugins (experimental API): `AutoEat` and the viewer. It walks back and forth
//! between two points with `goto`; when it gets hungry, AutoEat takes the controls, the walk
//! pauses, the bot eats and the walk goes on. The viewer shows it in the browser, with the path the
//! bot walks, where it goes to (`Viewer::draw`) and a status line (`Viewer::set_status`).
//!
//! Own options (before the common ones): `--from X,Z` and `--to X,Z` (default: where the bot
//! spawns and 12 blocks east of it), `--viewer-port N` (default 8080, 0 = no viewer),
//! `--hunger` (asks the server for a hunger effect with `/effect`, the bot must be opped),
//! `--chest X,Y,Z SECONDS` (first opens the container at that block and stands in its window
//! until AutoEat closes it at low health, at most SECONDS, then closes it and walks).
//!
//! ```text
//! cargo run -p ghast --release --features ext,pathfinder,plugins,viewer --example auto_eat -- \
//!     --to 20,0 --hunger --host 127.0.0.1 --port 25565 --username Bot --version 1.8.9 --minutes 5
//! ```

mod support;

use std::time::Instant;

use ghast::BlockPos;
use ghast::ext::pathfinder::{Config, Goal, Pathfinder, Version};
use ghast::ext::{Bot, Error, Ext, WhenDone};
use ghast::plugins::AutoEat;
use ghast::plugins::auto_eat::AutoEatEvent;
use ghast::viewer::{Layer, Viewer, ViewerConfig};

/// `X,Z` as block coordinates.
fn point(s: &str) -> Result<(i32, i32), String> {
    let (x, z) = s
        .split_once(',')
        .ok_or_else(|| format!("{s}: expected X,Z"))?;
    let n = |v: &str| v.trim().parse::<i32>().map_err(|e| format!("{s}: {e}"));
    Ok((n(x)?, n(z)?))
}

/// `goto` with the way on the page: the planned path with what lies behind the bot darker, and the
/// place it goes to. (`goto` checks its path in the physics too, so its own may differ a little.)
async fn walk(bot: &Bot, viewer: &Viewer, x: i32, z: i32) -> Result<(), Error> {
    let goal = Goal::Xz { x, z };
    let wanted = goal.clone();
    let path = bot
        .with(move |ctx| {
            let p = ctx.pose().pos;
            let from = Pathfinder::start_block([p.x, p.y, p.z]);
            let version = Version::from_game(ctx.version())?;
            // (few nodes: this plans within the tick; what it does not reach is not drawn)
            let planner = Pathfinder::new(Config::default().with_max_nodes(2000));
            planner.plan(version, ctx.world(), from, &wanted).ok()
        })
        .await?;
    let points: Vec<[f64; 3]> = path
        .iter()
        .flat_map(|p| p.steps.iter().map(|s| s.target()))
        .collect();
    viewer.set_status(&format!("walking to {x}, {z}"), "");
    if let Some(&end) = points.last() {
        // (the drawn path may end before it: its height is the best guess)
        let at = [f64::from(x) + 0.5, end[1], f64::from(z) + 0.5];
        viewer.draw("goal", Layer::new().mark(at, format!("{x}, {z}")));
    }
    let mut done = 0;
    let mut going = std::pin::pin!(bot.goto(goal));
    let result = loop {
        let layer = Layer::new().label("path").line(points.iter().copied());
        viewer.draw("path", layer.done(done));
        tokio::select! {
            r = &mut going => break r,
            () = bot.wait_ticks(5) => {}
        }
        let p = bot.pose().pos;
        let near = |q: &[f64; 3]| (q[0] - p.x).hypot(q[2] - p.z) < 1.0;
        if let Some(i) = points.iter().rposition(near) {
            done = done.max(i + 1);
        }
    };
    viewer.erase_all();
    viewer.set_status("", "");
    result
}

#[derive(Clone, Copy)]
struct Own {
    from: Option<(i32, i32)>,
    to: Option<(i32, i32)>,
    viewer_port: u16,
    hunger: bool,
    chest: Option<(BlockPos, u64)>,
}

/// Takes this example's options out of the arguments; the rest are the common ones.
fn own_options() -> (Own, Vec<String>) {
    let mut own = Own {
        from: None,
        to: None,
        viewer_port: 8080,
        hunger: false,
        chest: None,
    };
    let mut rest = Vec::new();
    let mut args = std::env::args().skip(1);
    let fail = |e: String| -> ! {
        eprintln!("{e}");
        std::process::exit(2);
    };
    while let Some(a) = args.next() {
        let mut val = || {
            args.next()
                .unwrap_or_else(|| fail(format!("{a} needs a value")))
        };
        match a.as_str() {
            "--from" => own.from = Some(point(&val()).unwrap_or_else(|e| fail(e))),
            "--to" => own.to = Some(point(&val()).unwrap_or_else(|e| fail(e))),
            "--viewer-port" => {
                own.viewer_port = val()
                    .parse()
                    .unwrap_or_else(|e| fail(format!("--viewer-port: {e}")));
            }
            "--hunger" => own.hunger = true,
            "--chest" => {
                let p = val();
                let n: Vec<i32> = p.split(',').filter_map(|v| v.trim().parse().ok()).collect();
                let [x, y, z] = n[..] else {
                    fail(format!("--chest {p}: expected X,Y,Z"))
                };
                let secs = val()
                    .parse()
                    .unwrap_or_else(|e| fail(format!("--chest: {e}")));
                own.chest = Some((BlockPos::new(x, y, z), secs));
            }
            _ => rest.push(a),
        }
    }
    (own, rest)
}

fn main() {
    let (own, rest) = own_options();
    let opts = support::Options::parse_from(rest);
    support::init_logger(opts.verbose);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let name = opts.username.clone();
    let limit = opts.limit();
    let flat = opts.version.protocol() >= 393;
    let viewer = Viewer::new(ViewerConfig::new(name.clone()).port(own.viewer_port));
    let screen = viewer.clone();
    let mut ext = Ext::new(move |bot| {
        let name = name.clone();
        let screen = screen.clone();
        async move {
            let started = Instant::now();
            bot.wait_ticks(20).await;
            // Report what AutoEat does.
            {
                let b = bot.clone();
                let _log = bot.spawn(async move {
                    let mut events = b.subscribe::<AutoEatEvent>();
                    while let Some(ev) = events.recv().await {
                        let h = b.health();
                        log::info!("auto-eat: {ev:?} (health {:.1}, food {})", h.health, h.food);
                    }
                });
            }
            if own.hunger {
                // 1.13 added the `give` sub-command.
                let give = if flat { "give " } else { "" };
                bot.chat(format!("/effect {give}{name} minecraft:hunger 600 40"));
            }
            if let Some((pos, secs)) = own.chest {
                // Within reach and 8 s after the join first: a setup (lab/auto-eat.sh) still
                // fills the inventory and teleports the bot there. Grim 2.3.73 does not follow
                // the player inventory while a container is open: items given then stay
                // unknown to it, and its resync after the next click ends a 1.8 item use.
                let t = Instant::now();
                loop {
                    let p = bot.pose().pos;
                    let (dx, dz) = (p.x - f64::from(pos.x) - 0.5, p.z - f64::from(pos.z) - 0.5);
                    let near = dx * dx + dz * dz < 9.0 && started.elapsed().as_secs() >= 8;
                    if near || t.elapsed().as_secs() >= 20 {
                        break;
                    }
                    bot.wait_ticks(5).await;
                }
                bot.wait_ticks(10).await;
                match bot.open_container(pos).await {
                    Ok(_) => log::info!("window open at {pos:?}"),
                    Err(e) => log::warn!("chest at {pos:?}: {e}"),
                }
                let t = Instant::now();
                let mut food = -1;
                while bot.open_window().is_some() && t.elapsed().as_secs() < secs {
                    let h = bot.health();
                    if h.food != food {
                        food = h.food;
                        log::info!("in the window: food {food}, health {:.1}", h.health);
                    }
                    bot.wait_ticks(2).await;
                }
                let s = t.elapsed().as_secs_f64();
                if bot.open_window().is_some() {
                    log::info!("closing the window after {s:.1} s");
                    bot.close_window().await?;
                } else {
                    log::info!("window closed by someone else after {s:.1} s");
                }
            }
            let here = bot.pose().pos;
            let spawn = (here.x.floor() as i32, here.z.floor() as i32);
            let a = own.from.unwrap_or(spawn);
            let b = own.to.unwrap_or((spawn.0 + 12, spawn.1));
            let mut legs = 0u32;
            loop {
                for (x, z) in [b, a] {
                    let t = Instant::now();
                    let r = walk(&bot, &screen, x, z).await;
                    let p = bot.pose().pos;
                    match &r {
                        Ok(()) => log::info!(
                            "arrived at {:.2} {:.2} {:.2} in {:.1} s",
                            p.x,
                            p.y,
                            p.z,
                            t.elapsed().as_secs_f64()
                        ),
                        Err(e) => log::warn!("{e} at {:.2} {:.2} {:.2}", p.x, p.y, p.z),
                    }
                    match r {
                        Ok(()) | Err(Error::Teleported | Error::Stuck | Error::NoPath) => {}
                        Err(e) => return Err(e),
                    }
                    legs += 1;
                    if limit.is_some_and(|l| started.elapsed() >= l) {
                        log::info!("{legs} legs in {:.0} s", started.elapsed().as_secs_f64());
                        return Ok(());
                    }
                }
            }
        }
    })
    .name("auto-eat walk")
    .auto_respawn(true)
    .interrupt_on_teleport(false)
    .when_done(WhenDone::Disconnect)
    .plugin(AutoEat::new())
    .plugin(viewer.clone());
    if let Err(e) = ext.check_plugins() {
        log::error!("{e}");
        std::process::exit(2);
    }
    rt.block_on(async {
        if own.viewer_port != 0 {
            match viewer.start().await {
                Ok(addr) => log::info!("viewer: http://{addr}/"),
                Err(e) => log::warn!("viewer: {e}"),
            }
        }
        let client = match opts.client() {
            Ok(c) => c.world_config(ghast::viewer::world_config()),
            Err(e) => {
                log::error!("{e}");
                std::process::exit(2);
            }
        };
        let shutdown = async {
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
        match client.run_until(&mut ext, shutdown).await {
            Ok(e) => log::info!("session ended: {e:?}; result {:?}", ext.result()),
            Err(e) => log::error!("session failed: {e}"),
        }
    });
}
