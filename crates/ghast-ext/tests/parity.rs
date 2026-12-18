//! Without plugins the helpers send what they sent before the control leases existed: the
//! same packets in the same ticks. Each scenario's serverbound log (every packet in order;
//! 1.8.9 sends a movement packet every tick, 26.x ends each tick with `tick_end`, so the log
//! keeps the tick boundaries) is compared with the log recorded from the helpers before the
//! leases (`tests/parity/*.txt`). `GHAST_PARITY_OUT=<dir>` writes the logs there instead.
#![cfg(all(feature = "pathfinder", feature = "v1_8", feature = "v26_4"))]

mod fake;

use fake::{Proto, Setup};
use ghast_client::BlockPos;
use ghast_ext::Ext;
use ghast_ext::pathfinder::{Budget, Config, FollowConfig, Follower, Goal, Pathfinder};

/// The log as text: one line per tick (packets up to the tick's last one), then the
/// payload lists.
fn render<P: Proto>(log: &fake::Log) -> String {
    let end = |n: &str| {
        if P::GAME == ghast_client::GameVersion::V1_8_9 {
            matches!(n, "flying" | "position" | "look" | "position_look")
        } else {
            n == "tick_end"
        }
    };
    let mut out = String::new();
    let mut line: Vec<&str> = Vec::new();
    // ticks with nothing but the movement packet are counted, not listed
    let mut quiet = 0u32;
    // keep-alive answers follow the server's wall clock, not the helpers
    for n in log.packets.iter().filter(|n| **n != "keep_alive") {
        line.push(n);
        if end(n) {
            if line.len() == 1 && matches!(line[0], "flying" | "tick_end") {
                quiet += 1;
            } else {
                if quiet > 0 {
                    out.push_str(&format!("({quiet} quiet ticks)\n"));
                    quiet = 0;
                }
                out.push_str(&line.join(" "));
                out.push('\n');
            }
            line.clear();
        }
    }
    if quiet > 0 {
        out.push_str(&format!("({quiet} quiet ticks)\n"));
    }
    if !line.is_empty() {
        out.push_str(&line.join(" "));
        out.push('\n');
    }
    out.push_str(&format!("digs {:?}\n", log.digs));
    out.push_str(&format!("places {:?}\n", log.places));
    out.push_str(&format!("uses {}\n", log.uses));
    out.push_str(&format!("clicks {:?}\n", log.clicks));
    out.push_str(&format!("held {:?}\n", log.held));
    out.push_str(&format!("chats {:?}\n", log.chats));
    out.push_str(&format!(
        "pos [{:.6}, {:.6}, {:.6}] look ({:.4}, {:.4})\n",
        log.pos[0], log.pos[1], log.pos[2], log.look.0, log.look.1
    ));
    out
}

/// Compares with (or writes) `tests/parity/<name>.txt`.
fn compare(name: &str, got: &str) {
    if let Ok(dir) = std::env::var("GHAST_PARITY_OUT") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{dir}/{name}.txt"), got).unwrap();
        return;
    }
    let path = format!("{}/tests/parity/{name}.txt", env!("CARGO_MANIFEST_DIR"));
    let want = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    if want != got {
        let first = want
            .lines()
            .zip(got.lines())
            .position(|(a, b)| a != b)
            .unwrap_or(want.lines().count().min(got.lines().count()));
        panic!(
            "{name}: the packet log differs from the one before the leases at line {}\n\
             --- before\n{want}\n--- now\n{got}",
            first + 1
        );
    }
}

fn ok(ext: &Ext) {
    match ext.result() {
        Some(Ok(())) => {}
        other => panic!("main task: {other:?}"),
    }
}

async fn dig<P: Proto>() -> String {
    let mut ext = Ext::new(|bot| async move {
        bot.dig(BlockPos::new(8, 64, 10)).await?;
        bot.dig(BlockPos::new(9, 63, 10)).await?;
        bot.wait_ticks(3).await;
        Ok(())
    });
    let setup = Setup::flat().block([8, 64, 10], "dirt");
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    render::<P>(&log)
}

async fn equip_and_consume<P: Proto>() -> String {
    let mut ext = Ext::new(|bot| async move {
        bot.equip("stick").await?;
        bot.equip("bread").await?;
        bot.look(0.0, -90.0).await?;
        bot.chat("/hungry");
        bot.timeout(40, bot.wait_until(|ctx| ctx.health().food < 20))
            .await??;
        bot.consume().await?;
        bot.select_slot(3);
        bot.wait_ticks(3).await;
        Ok(())
    });
    let setup = Setup::flat().item(36, "bread", 5).item(20, "stick", 1);
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    let mut s = render::<P>(&log);
    // The fake server ends the use after 32 ticks of wall time: the ticks in between may
    // differ by one, so the eating ticks are left out (the packets around them are kept).
    s = s
        .lines()
        .filter(|l| !l.starts_with('('))
        .collect::<Vec<_>>()
        .join("\n");
    s
}

async fn containers<P: Proto>() -> String {
    let mut ext = Ext::new(|bot| async move {
        let pos = BlockPos::new(10, 64, 8);
        bot.open_container(pos).await?;
        bot.withdraw("bread", None).await?;
        bot.deposit("cobblestone", Some(1)).await?;
        bot.move_items(27, 30, 3).await?;
        bot.close_window().await?;
        bot.wait_ticks(3).await;
        Ok(())
    });
    let mut setup = Setup::flat()
        .block([10, 64, 8], "chest")
        .item(36, "cobblestone", 64)
        .item(9, "dirt", 10);
    setup.chest = Some(([10, 64, 8], vec![(0, "bread", 10)]));
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    render::<P>(&log)
}

async fn goto<P: Proto>() -> String {
    let mut ext = Ext::new(|bot| async move {
        // a node budget only: the default one also stops at 5 ms of wall time per tick
        let f = Follower::new(
            Pathfinder::new(Config::default()),
            FollowConfig::default().with_budget(Budget::nodes(20_000)),
        );
        bot.goto_with(f, Goal::Block([16, 64, 8])).await?;
        bot.wait_ticks(3).await;
        Ok(())
    });
    let mut setup = Setup::flat();
    for z in 0..=14 {
        for y in 64..=65 {
            setup.blocks.insert([12, y, z], "stone");
        }
    }
    let (_, log) = fake::run::<P>(setup, &mut ext, 40).await;
    ok(&ext);
    render::<P>(&log)
}

macro_rules! version {
    ($m:ident, $p:ty) => {
        mod $m {
            type P = $p;

            #[tokio::test]
            async fn dig() {
                super::compare(concat!(stringify!($m), "_dig"), &super::dig::<P>().await);
            }
            #[tokio::test]
            async fn equip_and_consume() {
                super::compare(
                    concat!(stringify!($m), "_equip_and_consume"),
                    &super::equip_and_consume::<P>().await,
                );
            }
            #[tokio::test]
            async fn containers() {
                super::compare(
                    concat!(stringify!($m), "_containers"),
                    &super::containers::<P>().await,
                );
            }
            #[tokio::test]
            async fn goto() {
                super::compare(concat!(stringify!($m), "_goto"), &super::goto::<P>().await);
            }
        }
    };
}

version!(v1_8, crate::fake::legacy::P18);
version!(v26_4, crate::fake::modern::P264);
