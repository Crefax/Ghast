//! Map dump: asks for map items (`Interests::MAPS`) and writes every map the server sends as a
//! PPM picture (`map_<id>.ppm`, 128 × 128, transparent pixels on white) into `--out DIR`
//! (default `.`), each time the map changes. Logs the map in the main hand when it changes.
//! A map in the hand or in an item frame near the bot is enough: the server sends its data.
//! `--use-held`: one right click with the held item after the join, looking up (an empty map
//! becomes a filled map of the area around the player).
//!
//! Output lines (for scripts): `MAP <id> <file> <scale> <icons> <byte> <argb>` per write (the
//! colour byte and ARGB at the map's centre pixel, 64 / 64), `HELD <id>` when the main hand
//! starts holding a filled map.
//!
//! ```text
//! cargo run -p ghast --release --example map_dump -- --host localhost --port 25565 \
//!     --username MapBot --version 26.4 --minutes 1 --out /tmp/maps [--use-held]
//! ```

mod support;

use std::path::PathBuf;

use ghast::maps::{MAP_SIZE, MapState};
use ghast::{Behavior, Interests, TickContext};

struct MapDump {
    out: PathBuf,
    held: Option<i32>,
    /// `--use-held`: ticks since the join until the right click (`None` when done or off).
    use_in: Option<u32>,
}

/// The map as a binary PPM (P6): RGB, alpha blended onto white (PPM has no alpha).
fn ppm(map: &MapState) -> Vec<u8> {
    let rgba = map.rgba();
    let mut out = format!("P6\n{MAP_SIZE} {MAP_SIZE}\n255\n").into_bytes();
    for px in rgba.as_chunks::<4>().0 {
        let a = u32::from(px[3]);
        for &c in &px[..3] {
            out.push(((u32::from(c) * a + 255 * (255 - a)) / 255) as u8);
        }
    }
    out
}

impl Behavior for MapDump {
    fn name(&self) -> &str {
        "map_dump"
    }

    fn interests(&self) -> Interests {
        Interests::MAPS
    }

    fn tick(&mut self, ctx: &mut TickContext<'_>) {
        let inv = ctx.inventory();
        let held = inv.held().and_then(|s| s.map_id(inv.version()));
        let empty_map = inv.held().and_then(|s| s.item_name(inv.version())) == Some("map");
        if held != self.held {
            self.held = held;
            if let Some(id) = held {
                println!("HELD {id}");
            }
        }
        // `--use-held`: once an empty map is in the hand, look up (the aim is a per-tick intent:
        // the mouse turns a limited step each tick), then one right click.
        if let Some(n) = self.use_in.as_mut()
            && (empty_map || *n >= 30)
        {
            *n += 1;
            if *n < 30 {
                ctx.set_aim(ctx.pose().yaw, -90.0);
            } else if *n == 30 {
                // A right click is the button's press edge; released on the next tick.
                ctx.set_buttons(ghast::Buttons {
                    left: false,
                    right: true,
                });
            } else {
                ctx.set_buttons(ghast::Buttons::default());
                self.use_in = None;
            }
        }
        let Some(maps) = ctx.maps() else { return };
        for &id in ctx.events().maps() {
            let Some(map) = maps.get(id) else { continue };
            let file = self.out.join(format!("map_{id}.ppm"));
            let centre = map.color_at(64, 64).unwrap_or(0);
            match std::fs::write(&file, ppm(map)) {
                Ok(()) => println!(
                    "MAP {id} {} {} {} {centre} {:08x}",
                    file.display(),
                    map.scale(),
                    map.decorations().len(),
                    map.argb_at(64, 64).unwrap_or(0)
                ),
                Err(e) => log::error!("{}: {e}", file.display()),
            }
        }
    }
}

fn main() {
    // `--out DIR` is this example's own; the rest are the examples' common options.
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut out = PathBuf::from(".");
    if let Some(i) = args.iter().position(|a| a == "--out") {
        if i + 1 >= args.len() {
            eprintln!("--out needs a directory");
            std::process::exit(2);
        }
        out = PathBuf::from(args.remove(i + 1));
        args.remove(i);
    }
    let use_held = match args.iter().position(|a| a == "--use-held") {
        Some(i) => {
            args.remove(i);
            true
        }
        None => false,
    };
    let opts = support::Options::parse_from(args);
    support::init_logger(opts.verbose);
    if let Err(e) = std::fs::create_dir_all(&out) {
        eprintln!("{}: {e}", out.display());
        std::process::exit(2);
    }
    let client = match opts.client() {
        Ok(c) => c,
        Err(e) => {
            log::error!("{e}");
            std::process::exit(2);
        }
    };
    let limit = opts.limit();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let mut b = MapDump {
        out,
        held: None,
        use_in: use_held.then_some(0),
    };
    let end = rt.block_on(client.run_until(&mut b, async {
        match limit {
            Some(l) => tokio::time::sleep(l).await,
            None => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }));
    log::info!("session ended: {end:?}");
}
