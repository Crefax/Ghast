//! What `ghast-client` gives on its own: the low-level `Client` and a hand-written `Behavior`,
//! without the `ghast-ext` helpers or the facade.
//!
//! Connects (offline account), waits for the first position, then walks a square: for each side
//! it aims at the side's yaw (the client turns in whole mouse counts, a few degrees per tick)
//! and, once turned, holds forward for 20 ticks. Every 10 ticks it prints the pose the client
//! has next to the pose the server has (`TickContext::sent`, what this tick's actions are judged
//! against). Chat lines are printed as they arrive; after the square it disconnects.
//!
//! It needs a server (offline mode), for example a local lab server:
//!
//! ```sh
//! cargo run -p ghast-client --example walk_square -- localhost:25565 1.8.9 Walker
//! ```

use ghast_client::{
    Account, Behavior, Client, Controls, GameVersion, Interests, SessionEnd, TickContext,
};

/// Ticks of holding forward per side.
const SIDE_TICKS: u32 = 20;

struct WalkSquare {
    /// Side of the square being walked (0..4); 4 = done.
    side: u32,
    /// Ticks walked on this side; `None` while still turning.
    walked: Option<u32>,
    /// Yaw of the first side (the yaw the player spawned with).
    base_yaw: f32,
}

impl WalkSquare {
    fn target_yaw(&self) -> f32 {
        self.base_yaw + 90.0 * self.side as f32
    }
}

/// Smallest angle between two yaws, in degrees.
fn yaw_gap(a: f32, b: f32) -> f32 {
    let d = (a - b).rem_euclid(360.0);
    d.min(360.0 - d)
}

impl Behavior for WalkSquare {
    fn name(&self) -> &str {
        "walk_square"
    }

    // Opt into chat; packets of groups nobody asked for are skipped before full decoding.
    fn interests(&self) -> Interests {
        Interests::CHAT
    }

    fn start(&mut self, ctx: &mut TickContext<'_>) {
        let p = ctx.pose();
        self.base_yaw = p.yaw;
        let (x, y, z) = (
            p.pos.x.floor() as i32,
            p.pos.y.floor() as i32,
            p.pos.z.floor() as i32,
        );
        // The world view answers with the version's raw state (`None` = not loaded).
        let below = ctx.world().raw_block(x, y - 1, z);
        println!(
            "joined {} at {:.3} {:.3} {:.3}, yaw {:.1}; raw block below the feet: {below:?}",
            ctx.version(),
            p.pos.x,
            p.pos.y,
            p.pos.z,
            p.yaw
        );
    }

    fn tick(&mut self, ctx: &mut TickContext<'_>) {
        for m in &ctx.events().chat {
            println!("chat: {}", m.plain());
        }
        if ctx.is_dead() {
            ctx.respawn();
            return;
        }
        if self.side == 4 {
            ctx.set_controls(Controls::NONE);
            ctx.disconnect("square done");
            return;
        }

        let target = self.target_yaw();
        match self.walked {
            None => {
                // Intent only: the turn happens in this tick's rotation step, after `tick`.
                ctx.set_aim(target, 0.0);
                ctx.set_controls(Controls::NONE);
                if yaw_gap(ctx.pose().yaw, target) < 0.5 {
                    self.walked = Some(0);
                }
            }
            Some(n) if n < SIDE_TICKS => {
                ctx.set_aim(target, 0.0);
                ctx.set_controls(Controls {
                    forward: true,
                    ..Controls::NONE
                });
                self.walked = Some(n + 1);
            }
            Some(_) => {
                self.side += 1;
                self.walked = None;
            }
        }

        if ctx.tick().is_multiple_of(10) {
            let (now, sent) = (ctx.pose(), ctx.sent());
            println!(
                "tick {:4}  side {}  client {:.3} {:.3} {:.3} yaw {:7.2}  server has {:.3} {:.3} {:.3} yaw {:7.2}",
                ctx.tick(),
                self.side,
                now.pos.x,
                now.pos.y,
                now.pos.z,
                now.yaw,
                sent.pos.x,
                sent.pos.y,
                sent.pos.z,
                sent.yaw
            );
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let addr = args.next().unwrap_or_else(|| "localhost:25565".into());
    let version: GameVersion = args.next().as_deref().unwrap_or("1.8.9").parse()?;
    let name = args.next().unwrap_or_else(|| "Walker".into());

    let client = Client::new(addr.parse()?, version, Account::offline(&name)?);
    let mut behavior = WalkSquare {
        side: 0,
        walked: None,
        base_yaw: 0.0,
    };
    match client.run(&mut behavior).await? {
        SessionEnd::Kicked { reason, .. } => println!("kicked: {reason}"),
        end => println!("session ended: {end:?}"),
    }
    Ok(())
}
