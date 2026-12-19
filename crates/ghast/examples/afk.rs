//! AFK bot: connects, joins, stays connected, logs chat and respawns after dying.
//!
//! ```text
//! cargo run -p ghast --release --example afk -- --host localhost --port 25565 \
//!     --username AfkBot --version 1.8.9 [--proxy socks5h://user:pass@host:1080] [--minutes 10]
//! ```

mod support;

use std::time::{Duration, Instant};

use ghast::{Behavior, Interests, SessionEnd, TickContext};

struct Afk {
    /// `--entities`: also track entities.
    entities: bool,
    started: Instant,
    limit: Option<Duration>,
    dead_ticks: u32,
    /// `--plugin-send`: sent once, a second after the join.
    plugin_send: Option<(String, Vec<u8>)>,
    /// How many server channels were printed last (`--plugin-channels`).
    server_channels_seen: usize,
}

impl Behavior for Afk {
    fn name(&self) -> &str {
        "afk"
    }

    fn interests(&self) -> Interests {
        if self.entities {
            Interests::CHAT | Interests::ENTITIES
        } else {
            Interests::CHAT
        }
    }

    fn start(&mut self, ctx: &mut TickContext<'_>) {
        let p = ctx.pose().pos;
        log::info!(
            "afk: in the world at {:.2} {:.2} {:.2} ({})",
            p.x,
            p.y,
            p.z,
            ctx.version()
        );
    }

    fn tick(&mut self, ctx: &mut TickContext<'_>) {
        for m in &ctx.events().chat {
            log::info!("chat: {}", m.plain());
        }
        for m in ctx.events().plugin_messages() {
            log::info!(
                "plugin message: {} {} {}",
                m.channel,
                m.data.len(),
                support::hex(&m.data)
            );
        }
        if ctx.events().plugin_messages_dropped() > 0 {
            log::info!(
                "plugin messages dropped: {}",
                ctx.events().plugin_messages_dropped()
            );
        }
        if ctx.server_channels().len() != self.server_channels_seen {
            self.server_channels_seen = ctx.server_channels().len();
            log::info!("server channels: {:?}", ctx.server_channels());
        }
        if ctx.tick() >= 20
            && let Some((channel, data)) = self.plugin_send.take()
        {
            let hex = support::hex(&data);
            match ctx.send_plugin_message(&channel, data) {
                Ok(()) => log::info!("plugin message sent: {channel} {hex}"),
                Err(e) => log::warn!("plugin message not sent: {e}"),
            }
        }
        for e in ctx.events().resource_packs() {
            log::info!("resource pack: {e:?}");
        }
        if ctx.events().died {
            log::info!("afk: died");
        }
        if ctx.is_dead() {
            // DeathScreen enables its buttons after 20 ticks.
            self.dead_ticks += 1;
            if self.dead_ticks == 20 {
                log::info!("afk: respawning");
                ctx.respawn();
            }
        } else {
            self.dead_ticks = 0;
        }
        if ctx.tick().is_multiple_of(1200) {
            let p = ctx.pose().pos;
            log::info!(
                "afk: tick {} at {:.2} {:.2} {:.2}, health {}",
                ctx.tick(),
                p.x,
                p.y,
                p.z,
                ctx.health().health
            );
            if let Some(e) = ctx.entities() {
                log::info!("afk: {} entities tracked", e.len());
            }
        }
        if self.limit.is_some_and(|l| self.started.elapsed() >= l) {
            ctx.disconnect("time limit reached");
        }
    }
}

fn main() {
    let opts = support::Options::parse();
    support::init_logger(opts.verbose);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    rt.block_on(run(opts));
}

async fn run(opts: support::Options) {
    let client = match opts.client() {
        Ok(c) => c,
        Err(e) => {
            log::error!("{e}");
            std::process::exit(2);
        }
    };
    let mut afk = Afk {
        entities: opts.entities,
        started: Instant::now(),
        limit: opts.limit(),
        dead_ticks: 0,
        plugin_send: opts.plugin_send.clone(),
        server_channels_seen: 0,
    };
    loop {
        let shutdown = async {
            let _ = tokio::signal::ctrl_c().await;
        };
        let end = client.run_until(&mut afk, shutdown).await;
        match &end {
            Ok(e) => log::info!("session ended: {e:?}"),
            Err(e) => log::error!("session failed: {e}"),
        }
        let stop = matches!(end, Ok(SessionEnd::Shutdown | SessionEnd::Quit(_)));
        if stop || !opts.reconnect {
            break;
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}
