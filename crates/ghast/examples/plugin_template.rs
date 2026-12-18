//! A plugin to copy and change (experimental API, feature `plugins`): `LookAround` glances at
//! the nearest player from time to time, and at once when the bot gets hurt. It asks for the
//! look at the lowest priority, so anything else that wants the look gets it first.
//!
//! It shows the parts of a plugin:
//! - the `Plugin` trait: name, interests, priority and the task (`run`) it gets every session;
//! - a control lease on the look (`Bot::acquire`) with a safe checkpoint each tick, turning
//!   one tick at a time with `turn_toward`;
//! - a `Notify` that the service methods (`pause` / `resume`) and the change watch
//!   (`Bot::watch`, here: health) use to wake the task;
//! - a typed event (`Glance`) other code receives with `bot.subscribe`;
//! - a service method (`glances`) other code reaches with `bot.get::<LookAround>()`.
//!
//! The main task turns 90 degrees every few seconds with `bot.look`. Its lease has the normal
//! priority, so the plugin gives the look away at its next checkpoint and tries again later.
//!
//! Own options (before the common ones): `--every SECONDS` (default 3: how often the plugin
//! looks around), `--radius BLOCKS` (default 16), `--turn-every SECONDS` (default 10, 0 = the
//! main task never turns).
//!
//! ```text
//! cargo run -p ghast --features plugins --example plugin_template -- \
//!     --host 127.0.0.1 --port 25565 --username Bot --version 1.8.9 --minutes 2
//! ```

mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Instant;

use ghast::ext::{
    Bot, Changes, Control, Error, Ext, Notify, Plugin, Priority, Resume, WhenDone, turn_toward,
    yaw_pitch,
};
use ghast::{Interests, Vec3};

/// What [`LookAround`] did: delivered to every `bot.subscribe::<Glance>()`.
#[derive(Clone, Debug)]
pub struct Glance {
    /// The player's tab-list name, when the server sent it.
    pub player: Option<String>,
    /// How far away the player was, in blocks.
    pub distance: f64,
}

/// The plugin. Its state is shared between its task, the executor and `bot.get` callers, so
/// everything that changes sits in atomics (or behind a `Mutex`).
pub struct LookAround {
    /// Ticks between two looks around.
    every: u64,
    /// How far it looks for players.
    radius: f64,
    paused: AtomicBool,
    glances: AtomicU32,
    /// Wakes the plugin's task: the service methods and the watched changes raise it.
    wake: Notify,
}

impl LookAround {
    /// Looks around every `every` ticks for players within `radius` blocks.
    pub fn new(every: u64, radius: f64) -> Self {
        LookAround {
            every: every.max(1),
            radius,
            paused: AtomicBool::new(false),
            glances: AtomicU32::new(0),
            wake: Notify::new(),
        }
    }

    // The service: `pub` methods that other code calls on `bot.get::<LookAround>()`. They run
    // on whatever task calls them, so they only change shared state and wake the plugin's
    // own task.

    /// Stops looking around (a glance already started finishes).
    pub fn pause(&self) {
        self.paused.store(true, Ordering::Relaxed);
        self.wake.notify();
    }

    /// Looks around again.
    pub fn resume(&self) {
        self.paused.store(false, Ordering::Relaxed);
        self.wake.notify();
    }

    /// How many glances it finished, in all sessions.
    pub fn glances(&self) -> u32 {
        self.glances.load(Ordering::Relaxed)
    }

    /// One glance: find the nearest player, take the look, turn to the player's head.
    async fn glance(&self, bot: &Bot) -> Result<(), Error> {
        let near = bot
            .nearest_entity(|e| e.name == "player" && e.alive, self.radius)
            .await?;
        let Some(player) = near else {
            return Ok(());
        };
        let head = Vec3::new(player.pos.x, player.pos.y + 1.62, player.pos.z);

        // Waits while another owner holds the look (our priority is LOW, so we never ask
        // anyone to yield). Dropping the lease at the end of this function releases it; the
        // look has no keys or buttons to let go of first.
        let lease = bot.acquire(Control::LOOK).await?;
        for _ in 0..40 {
            // Every tick of a turn is a safe moment: if an owner with a higher priority asked
            // for the look, it gets it here, and this waits until the look is ours again.
            if lease.checkpoint(true).await? == Resume::Regained {
                // Someone else turned the bot meanwhile: this glance is out of date.
                return Ok(());
            }
            let turned = lease
                .with(move |ctx| {
                    let (yaw, pitch) = yaw_pitch(ctx.eyes(ctx.pose()), head);
                    // One tick of the turn (whole mouse steps, like `bot.look`); true once the
                    // turn is planned out and the server has the final look.
                    turn_toward(ctx, yaw, pitch)
                })
                .await;
            match turned {
                Ok(true) => {
                    self.glances.fetch_add(1, Ordering::Relaxed);
                    let me = bot.pose().pos;
                    let d = player.pos;
                    let distance =
                        ((d.x - me.x).powi(2) + (d.y - me.y).powi(2) + (d.z - me.z).powi(2)).sqrt();
                    bot.emit(Glance {
                        player: player.player_name.clone(),
                        distance,
                    });
                    return Ok(());
                }
                Ok(false) => {}
                // Taken between the checkpoint and the closure: the next checkpoint waits.
                Err(Error::ControlLost) => {}
                Err(e) => return Err(e),
            }
            bot.next_tick().await;
        }
        Ok(())
    }
}

impl Plugin for LookAround {
    fn name(&self) -> &str {
        "look-around"
    }

    /// Entity tracking for `nearest_entity`, the tab list for the players' names (joined
    /// with the main task's interests).
    fn interests(&self) -> Interests {
        Interests::ENTITIES | Interests::PLAYER_LIST
    }

    /// The priority of every lease this plugin takes, also inside the helpers it calls.
    fn priority(&self) -> Priority {
        Priority::LOW
    }

    /// Started once per session (again after a reconnect), before the main task.
    async fn run(self: Arc<Self>, bot: Bot) -> Result<(), Error> {
        // Watches are per session: set them at the start of `run`.
        bot.watch(&self.wake, Changes::HEALTH);
        let mut health = bot.health().health;
        loop {
            // A service call, a health change, or `every` ticks: whichever comes first. Once
            // the session has ended the wait fails with Error::Disconnected: `?` ends the task,
            // and the host counts that as a normal end, not as a failed plugin.
            let why = self.wake.wait(&bot, Some(self.every)).await?;
            // HEALTH is raised on every change of health or food, also when they rise: keep
            // the last value to see a hurt.
            let now = bot.health().health;
            let hurt = why.contains(Changes::HEALTH) && now < health;
            health = now;
            if why.contains(Changes::HEALTH) && !hurt {
                continue; // healed or fed: nothing to look at
            }
            if self.paused.load(Ordering::Relaxed) || bot.is_dead() {
                continue;
            }
            match self.glance(&bot).await {
                Ok(()) => {}
                // The world changed under the glance: try again at the next wake.
                Err(Error::Died | Error::Teleported) => {}
                // An error ends this plugin's task for the session (it is logged); the main
                // task and the other plugins go on.
                Err(e) => return Err(e),
            }
        }
    }
}

/// The example's own options.
#[derive(Clone, Copy)]
struct Own {
    every: f64,
    radius: f64,
    turn_every: f64,
}

/// Takes this example's options out of the arguments; the rest are the common ones.
fn own_options() -> (Own, Vec<String>) {
    let mut own = Own {
        every: 3.0,
        radius: 16.0,
        turn_every: 10.0,
    };
    let mut rest = Vec::new();
    let mut args = std::env::args().skip(1);
    let fail = |e: String| -> ! {
        eprintln!("{e}");
        std::process::exit(2);
    };
    while let Some(a) = args.next() {
        let mut number = || -> f64 {
            let v = args
                .next()
                .unwrap_or_else(|| fail(format!("{a} needs a value")));
            match v.parse::<f64>() {
                Ok(n) if n >= 0.0 => n,
                _ => fail(format!("{a}: {v} is not a number >= 0")),
            }
        };
        match a.as_str() {
            "--every" => own.every = number(),
            "--radius" => own.radius = number(),
            "--turn-every" => own.turn_every = number(),
            _ => rest.push(a),
        }
    }
    (own, rest)
}

/// Seconds to ticks (20 per second).
fn ticks(seconds: f64) -> u64 {
    (seconds * 20.0).round() as u64
}

fn main() {
    let (own, rest) = own_options();
    let opts = support::Options::parse_from(rest);
    support::init_logger(opts.verbose);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let limit = opts.limit();
    let mut ext = Ext::new(move |bot| async move {
        let started = Instant::now();
        // Report the plugin's glances (a task of the main owner; it ends with the session).
        let events = bot.clone();
        let _log = bot.spawn(async move {
            let mut glances = events.subscribe::<Glance>();
            while let Some(g) = glances.recv().await {
                let who = g.player.as_deref().unwrap_or("a player");
                log::info!("looked at {who}, {:.1} blocks away", g.distance);
            }
        });
        loop {
            if own.turn_every > 0.0 {
                bot.wait_ticks(ticks(own.turn_every)).await;
                // A helper of the main task (priority NORMAL): the plugin gives the look away
                // at its next checkpoint (one each tick of its turn) and tries again later.
                let yaw = bot.pose().yaw + 90.0;
                match bot.look(yaw, 0.0).await {
                    Ok(()) | Err(Error::Died | Error::Teleported) => {}
                    Err(e) => return Err(e),
                }
            } else {
                bot.wait_ticks(20).await;
            }
            if limit.is_some_and(|l| started.elapsed() >= l) {
                // The plugin's service, found by type.
                if let Some(look) = bot.get::<LookAround>() {
                    let secs = started.elapsed().as_secs_f64();
                    log::info!("{} glances in {secs:.0} s", look.glances());
                }
                return Ok(());
            }
        }
    })
    .name("plugin template")
    .auto_respawn(true)
    .when_done(WhenDone::Disconnect)
    .plugin(LookAround::new(ticks(own.every), own.radius));
    // Dependencies and settings can be checked before connecting.
    if let Err(e) = ext.check_plugins() {
        log::error!("{e}");
        std::process::exit(2);
    }
    rt.block_on(async {
        let client = match opts.client() {
            Ok(c) => c,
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
