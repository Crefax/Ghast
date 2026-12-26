//! Lab tool: window clicks, container transfers and in-place placements with the ghast-ext
//! helpers on a 26.x lab (an opped account; the bot sets its scenes up with its own commands
//! around where it stands). Every helper result is printed with the bot's and the server's
//! view where it matters; the last line counts the results that were not as expected.
//!
//! Scenes: crafting planks from a log in the 2x2 grid (`Bot::click`, the server's result is
//! no rejection), a furnace (`deposit` of the input and the fuel: the fuel starts burning),
//! a smithing table (`deposit` of template, sword and ingot: the result appears), a click the
//! server answers with its own state (spectator mode: the click must be rejected), a slab
//! placed onto a bottom slab and a candle onto a candle (`Bot::place` merges in place).
//!
//! ```text
//! lab/start.sh 26.4
//! timeout -s TERM 300 cargo run -p ghast-ext --example click_probe -- 127.0.0.1 25638 GhastBot13 26.4
//! ```

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use ghast_client::connect::{Connector, ProxyPolicy, Route, TargetAddr};
use ghast_client::inventory::Click;
use ghast_client::{Account, BlockPos, Client, Face, GameVersion, Interests};
use ghast_ext::{Bot, Error, Ext, WhenDone};

/// Runs a command and gives the server a moment.
async fn cmd(bot: &Bot, c: &str) {
    bot.chat(c);
    bot.wait_ticks(4).await;
}

fn check(bad: &AtomicU32, what: &str, ok: bool, detail: String) {
    println!("{} {what}: {detail}", if ok { "OK  " } else { "FAIL" });
    if !ok {
        bad.fetch_add(1, Ordering::Relaxed);
    }
}

async fn craft(bot: &Bot, bad: &AtomicU32) -> Result<(), Error> {
    cmd(bot, "/clear").await;
    cmd(bot, "/give @s oak_log 3").await;
    bot.select_slot(0);
    bot.wait_ticks(2).await;
    bot.with(|ctx| ctx.open_inventory()).await?.ok();
    bot.wait_ticks(2).await;
    // three times: the logs (hotbar 0 = window slot 36) onto the cursor, one into grid
    // slot 1, the rest back, then shift-click the result the server computed
    let mut results = Vec::new();
    for _ in 0..3 {
        for click in [
            Click::Pickup {
                slot: 36,
                right: false,
            },
            Click::Pickup {
                slot: 1,
                right: true,
            },
            Click::Pickup {
                slot: 36,
                right: false,
            },
        ] {
            results.push(bot.click(click).await);
        }
        bot.wait_ticks(2).await;
        results.push(
            bot.click(Click::QuickMove {
                slot: 0,
                right: false,
            })
            .await,
        );
    }
    let planks = bot.count("oak_planks").await?;
    let rejected = results
        .iter()
        .filter(|r| **r == Err(Error::ClickRejected))
        .count();
    check(
        bad,
        "craft planks",
        results.iter().all(Result::is_ok) && planks == 12,
        format!(
            "{} clicks, {rejected} rejected, results {results:?}, planks {planks}",
            results.len()
        ),
    );
    bot.close_window().await?;
    Ok(())
}

async fn furnace(bot: &Bot, bad: &AtomicU32, at: BlockPos) -> Result<(), Error> {
    cmd(bot, "/clear").await;
    cmd(
        bot,
        &format!("/setblock {} {} {} furnace", at.x, at.y, at.z),
    )
    .await;
    cmd(bot, "/give @s raw_iron 4").await;
    cmd(bot, "/give @s coal 2").await;
    let c = bot.open_container(at).await?;
    println!("furnace window {c:?}");
    let input = bot.deposit("raw_iron", None).await;
    let fuel = bot.deposit("coal", None).await;
    bot.wait_ticks(10).await;
    let items = bot.container_items().await?;
    check(
        bad,
        "furnace input + fuel",
        input == Ok(4) && fuel == Ok(2),
        format!("input {input:?}, fuel {fuel:?}, furnace now {items:?}"),
    );
    // the fuel burns: the slot shrinks
    let lit = items.iter().any(|(i, s)| *i == 1 && s.count() == 1);
    check(bad, "furnace burns its fuel", lit, format!("{items:?}"));
    bot.close_window().await?;
    Ok(())
}

async fn smithing(bot: &Bot, bad: &AtomicU32, at: BlockPos) -> Result<(), Error> {
    cmd(bot, "/clear").await;
    cmd(
        bot,
        &format!("/setblock {} {} {} smithing_table", at.x, at.y, at.z),
    )
    .await;
    cmd(bot, "/give @s netherite_upgrade_smithing_template 1").await;
    cmd(bot, "/give @s diamond_sword 1").await;
    cmd(bot, "/give @s netherite_ingot 1").await;
    bot.open_container(at).await?;
    let a = bot
        .deposit("netherite_upgrade_smithing_template", None)
        .await;
    let b = bot.deposit("diamond_sword", None).await;
    let c = bot.deposit("netherite_ingot", None).await;
    bot.wait_ticks(4).await;
    let items = bot.container_items().await?;
    let result = items.iter().any(|(i, _)| *i == 3);
    check(
        bad,
        "smithing inputs",
        a == Ok(1) && b == Ok(1) && c == Ok(1) && result,
        format!("{a:?} {b:?} {c:?}, table {items:?}"),
    );
    let take = bot
        .click(Click::QuickMove {
            slot: 3,
            right: false,
        })
        .await;
    let sword = bot.count("netherite_sword").await?;
    check(
        bad,
        "smithing result taken",
        take.is_ok() && sword == 1,
        format!("{take:?}, netherite swords {sword}"),
    );
    bot.close_window().await?;
    Ok(())
}

async fn refused(bot: &Bot, bad: &AtomicU32) -> Result<(), Error> {
    cmd(bot, "/clear").await;
    cmd(bot, "/give @s stone 5").await;
    cmd(bot, "/gamemode spectator").await;
    bot.wait_ticks(4).await;
    bot.with(|ctx| ctx.open_inventory()).await?.ok();
    bot.wait_ticks(2).await;
    let r = bot
        .click(Click::Pickup {
            slot: 36,
            right: false,
        })
        .await;
    bot.wait_ticks(4).await;
    let (cursor, slot) = bot
        .with(|ctx| {
            let inv = ctx.inventory();
            (
                inv.cursor().map(|s| s.count()),
                inv.slot(36).map(|s| s.count()),
            )
        })
        .await?;
    check(
        bad,
        "spectator click rejected",
        r == Err(Error::ClickRejected) && cursor.is_none() && slot == Some(5),
        format!("{r:?}, cursor {cursor:?}, slot 36 {slot:?}"),
    );
    bot.close_window().await.ok();
    cmd(bot, "/gamemode survival").await;
    Ok(())
}

async fn merge(
    bot: &Bot,
    bad: &AtomicU32,
    at: BlockPos,
    block: &str,
    item: &str,
) -> Result<(), Error> {
    cmd(bot, "/clear").await;
    cmd(
        bot,
        &format!("/setblock {} {} {} {block}", at.x, at.y, at.z),
    )
    .await;
    cmd(bot, &format!("/give @s {item} 4")).await;
    bot.equip(item).await?;
    let before = bot.block_at(at).await?.map(|b| b.raw());
    let r = bot.place(at, Face::Up).await;
    bot.wait_ticks(4).await;
    let after = bot.block_at(at).await?.map(|b| b.raw());
    let above = bot
        .block_at(BlockPos::new(at.x, at.y + 1, at.z))
        .await?
        .map(|b| b.name());
    check(
        bad,
        &format!("{item} merges in place"),
        r.is_ok() && after != before && above == Some("air"),
        format!("{r:?}, raw {before:?} -> {after:?}, above {above:?}"),
    );
    // the server's view
    cmd(
        bot,
        &format!(
            "/execute if block {} {} {} {block} run say probe-block-kept",
            at.x, at.y, at.z
        ),
    )
    .await;
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let host = args.first().cloned().unwrap_or_else(|| "127.0.0.1".into());
    let port: u16 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(25638);
    let name = args.get(2).cloned().unwrap_or_else(|| "GhastBot13".into());
    let version = match args.get(3).map(String::as_str) {
        Some("26.1") => GameVersion::V26_1,
        Some("26.2") => GameVersion::V26_2,
        Some("26.3") => GameVersion::V26_3,
        None | Some("26.4") => GameVersion::V26_4,
        Some("26.4.1") => GameVersion::V26_4_1,
        Some(v) => panic!("version {v}: 26.1, 26.2, 26.3, 26.4 or 26.4.1"),
    };
    let bad = Arc::new(AtomicU32::new(0));
    let b2 = bad.clone();
    let mut ext = Ext::new(move |bot| {
        let bad = b2.clone();
        async move {
            bot.wait_ticks(40).await;
            cmd(&bot, "/effect give @s saturation 1 10 true").await;
            // on the superflat ground (grass at y 3), away from the spawn (creative while it
            // gets there: a join in the air must not kill it)
            cmd(&bot, "/gamemode creative").await;
            cmd(&bot, "/tp @s 40.5 4 40.5").await;
            bot.wait_ticks(40).await;
            cmd(&bot, "/gamemode survival").await;
            let p = bot.pose().pos;
            let base = BlockPos::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32);
            println!("at {base:?}");
            for (dx, dz) in [(2, 0), (-2, 0), (0, 2), (0, -2), (0, 3)] {
                cmd(
                    &bot,
                    &format!(
                        "/fill {} {} {} {} {} {} air",
                        base.x + dx,
                        base.y,
                        base.z + dz,
                        base.x + dx,
                        base.y + 1,
                        base.z + dz
                    ),
                )
                .await;
            }
            craft(&bot, &bad).await?;
            furnace(&bot, &bad, BlockPos::new(base.x + 2, base.y, base.z)).await?;
            smithing(&bot, &bad, BlockPos::new(base.x - 2, base.y, base.z)).await?;
            refused(&bot, &bad).await?;
            merge(
                &bot,
                &bad,
                BlockPos::new(base.x, base.y, base.z + 2),
                "oak_slab",
                "oak_slab",
            )
            .await?;
            merge(
                &bot,
                &bad,
                BlockPos::new(base.x, base.y, base.z - 2),
                "candle",
                "candle",
            )
            .await?;
            println!("DONE {} failed", bad.load(Ordering::Relaxed));
            Ok(())
        }
    })
    .name("click_probe")
    .auto_respawn(true)
    .interests(Interests::CHAT)
    .when_done(WhenDone::Disconnect);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    rt.block_on(async {
        let client = Client::new(
            TargetAddr::new(&host, port).expect("address"),
            version,
            Account::offline(&name).expect("name"),
        )
        .connector(Connector::new().with_policy(ProxyPolicy::custom(|_| Route::Direct)));
        let limit = tokio::time::sleep(Duration::from_secs(240));
        match client.run_until(&mut ext, limit).await {
            Ok(e) => println!("session ended: {e:?}; result {:?}", ext.result()),
            Err(e) => println!("session failed: {e}"),
        }
        println!("SUMMARY failed {}", bad.load(Ordering::Relaxed));
    });
}
