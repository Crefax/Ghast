//! Checks on a lab server what the helpers do with the server's answer: `place` and
//! `fill_bucket` (accepted, and refused by the spawn protection), `dig` on redstone ore, the
//! hotbar slot after a respawn, the enchanting table's button, and a way through a door that opens
//! and through one the server keeps shut. Run by
//! `lab/server-answers.sh`, which starts the server with a spawn protection; the account must
//! be an op (it sends its own setup commands and gives up its op rights at the end).
//!
//! ```text
//! answer_probe 127.0.0.1 25618 GhastBot2 1.8.9
//! ```

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use ghast_client::connect::{Connector, ProxyPolicy, Route, TargetAddr};
use ghast_client::{Account, BlockPos, Client, Face, GameVersion, Interests};
use ghast_ext::pathfinder::Goal;
use ghast_ext::{Bot, Error, Ext, WhenDone};

/// The name of the block at `p`.
async fn block(bot: &Bot, p: BlockPos) -> Result<String, Error> {
    bot.with(move |ctx| {
        ctx.world()
            .raw_block(p.x, p.y, p.z)
            .map_or("unloaded".to_owned(), |raw| {
                ghast_ext::Block::new(ctx.version(), raw).name().to_owned()
            })
    })
    .await
}

/// A block for every hotbar slot (names that are the same on every version).
const HOTBAR: [&str; 9] = [
    "cobblestone",
    "glass",
    "bookshelf",
    "obsidian",
    "iron_block",
    "gold_block",
    "diamond_block",
    "coal_block",
    "lapis_block",
];

async fn run(bot: Bot, name: String, failed: Arc<AtomicU32>) -> Result<(), Error> {
    let old = matches!(bot.version(), GameVersion::V1_8_9 | GameVersion::V1_12_2);
    let modern = !old && bot.version() != GameVersion::V1_16_5;
    let cmd = async |c: String| {
        bot.chat(c);
        bot.wait_ticks(12).await;
    };
    let check = |what: &str, ok: bool, more: String| {
        println!("{} {what}: {more}", if ok { "ok  " } else { "FAIL" });
        if !ok {
            failed.fetch_add(1, Ordering::Relaxed);
        }
    };
    bot.wait_ticks(40).await;
    cmd("/gamemode survival".to_owned()).await;
    cmd(format!("/tp {name} 20.5 4 30.5")).await;
    cmd(format!("/clear {name}")).await;
    cmd(format!("/give {name} minecraft:cobblestone 16")).await;

    // place, five times in a row
    bot.equip("cobblestone").await?;
    for z in 28..33 {
        let t = bot.tick();
        let r = bot.place(BlockPos::new(22, 3, z), Face::Up).await;
        let took = bot.tick() - t;
        bot.wait_ticks(20).await;
        let now = block(&bot, BlockPos::new(22, 4, z)).await?;
        check(
            "place",
            r.is_ok() && now == "cobblestone",
            format!("{r:?} after {took} ticks, then {now}"),
        );
    }

    // fill_bucket from a pool of one block
    let pool = BlockPos::new(18, 3, 30);
    cmd("/setblock 18 3 30 minecraft:water".to_owned()).await;
    cmd(format!("/give {name} minecraft:bucket 1")).await;
    bot.equip("bucket").await?;
    let t = bot.tick();
    let r = bot.fill_bucket(pool).await;
    let took = bot.tick() - t;
    bot.wait_ticks(20).await;
    let (now, buckets) = (block(&bot, pool).await?, bot.count("water_bucket").await?);
    check(
        "fill_bucket",
        r.is_ok() && now == "air" && buckets == 1,
        format!("{r:?} after {took} ticks, then {now}, {buckets} water bucket"),
    );

    // dig redstone ore: it lights up on the first hit
    let ore = BlockPos::new(18, 4, 32);
    cmd("/setblock 18 4 32 minecraft:redstone_ore".to_owned()).await;
    cmd(format!("/give {name} minecraft:iron_pickaxe 1")).await;
    let t = bot.tick();
    let r = bot.dig(ore).await;
    let took = bot.tick() - t;
    let at_once = block(&bot, ore).await?;
    bot.wait_ticks(20).await;
    let now = block(&bot, ore).await?;
    check(
        "dig redstone ore",
        r.is_ok() && at_once == "air" && now == "air",
        format!("{r:?} after {took} ticks, {at_once}, then {now}"),
    );

    // the enchanting table's first option
    cmd("/setblock 20 4 33 minecraft:enchanting_table".to_owned()).await;
    cmd(format!("/clear {name}")).await;
    cmd(format!("/give {name} minecraft:diamond_sword 1")).await;
    if old {
        cmd(format!("/give {name} minecraft:dye 16 4")).await;
        cmd(format!("/xp 30L {name}")).await;
    } else {
        cmd(format!("/give {name} minecraft:lapis_lazuli 16")).await;
        cmd(format!("/xp add {name} 30 levels")).await;
    }
    bot.open_container(BlockPos::new(20, 4, 33)).await?;
    bot.put_item("diamond_sword", 0, 1).await?;
    bot.put_item(if old { "dye" } else { "lapis_lazuli" }, 1, 16)
        .await?;
    bot.wait_ticks(20).await;
    let slot = |i: usize| bot.with(move |ctx| format!("{:?}", ctx.inventory().slot(i)));
    let (sword, lapis) = (slot(0).await?, slot(1).await?);
    let r = bot.with(|ctx| ctx.click_button(0)).await?;
    bot.wait_ticks(30).await;
    let (sword2, lapis2) = (slot(0).await?, slot(1).await?);
    check(
        "enchant button",
        r.is_ok() && sword != sword2 && lapis != lapis2,
        format!("{r:?}, {sword} -> {sword2}"),
    );
    bot.close_window().await?;

    // a respawn: the server and the client agree on the selected slot (another block in every
    // slot shows which one the server places)
    for (x, keep) in [(30, true), (33, false)] {
        let rule = if modern {
            "keep_inventory"
        } else {
            "keepInventory"
        };
        cmd(format!("/gamerule {rule} {keep}")).await;
        cmd(format!("/clear {name}")).await;
        bot.select_slot(5);
        bot.wait_ticks(5).await;
        cmd("/kill".to_owned()).await;
        bot.wait_ticks(60).await;
        cmd(format!("/tp {name} {}.5 4 30.5", x - 2)).await;
        let held = bot.held_slot();
        for block in HOTBAR {
            cmd(format!("/give {name} minecraft:{block} 1")).await;
        }
        let r = bot.place(BlockPos::new(x, 3, 30), Face::Up).await;
        bot.wait_ticks(20).await;
        let now = block(&bot, BlockPos::new(x, 4, 30)).await?;
        check(
            "slot after a respawn",
            r.is_ok() && now == HOTBAR[usize::from(held)],
            format!("keep inventory {keep}: slot {held}, place {r:?}, then {now}"),
        );
    }
    cmd(format!("/clear {name}")).await;
    cmd(format!("/give {name} minecraft:cobblestone 16")).await;
    bot.equip("cobblestone").await?;

    // refused by the server (spawn protection), which the client cannot know
    // a room in the protected area whose only way out is a door
    for (x1, z1, x2, z2) in [
        (7, 7, 11, 7),
        (7, 11, 11, 11),
        (7, 7, 7, 11),
        (11, 7, 11, 11),
    ] {
        cmd(format!("/fill {x1} 4 {z1} {x2} 7 {z2} minecraft:stone")).await;
    }
    for (y, half) in [(4, "lower"), (5, "upper")] {
        let (door, state) = if old {
            let meta = if half == "lower" { 1 } else { 8 };
            ("wooden_door", format!(" {meta} replace"))
        } else {
            ("oak_door", format!("[facing=south,half={half}]"))
        };
        cmd(format!("/setblock 9 {y} 11 minecraft:{door}{state}")).await;
    }
    let inside = format!("/tp {name} 9.5 4 9.5");
    let outside = Goal::Block([9, 4, 14]);
    cmd(inside.clone()).await;
    let t = bot.tick();
    let r = bot.goto(outside.clone()).await;
    let took = bot.tick() - t;
    check(
        "a door on the way",
        r.is_ok() && took < 100,
        format!("{r:?} after {took} ticks"),
    );
    cmd(inside).await;
    cmd("/setblock 9 4 11 minecraft:air".to_owned()).await;
    for (y, half) in [(4, "lower"), (5, "upper")] {
        let (door, state) = if old {
            let meta = if half == "lower" { 1 } else { 8 };
            ("wooden_door", format!(" {meta} replace"))
        } else {
            ("oak_door", format!("[facing=south,half={half}]"))
        };
        cmd(format!("/setblock 9 {y} 11 minecraft:{door}{state}")).await;
    }

    cmd(format!("/deop {name}")).await;
    let t = bot.tick();
    let r = bot.goto(outside.clone()).await;
    let took = bot.tick() - t;
    let z = bot.pose().pos.z;
    check(
        "a door that stays shut",
        r.is_err() && took < 400 && z < 11.5,
        format!("{r:?} after {took} ticks, at z {z:.2}"),
    );
    // the same for a block put down in the room
    let t = bot.tick();
    let r = bot.place(BlockPos::new(8, 3, 8), Face::Up).await;
    let took = bot.tick() - t;
    let now = block(&bot, BlockPos::new(8, 4, 8)).await?;
    check(
        "place refused",
        matches!(r, Err(Error::NotPlaced(_))) && now == "air",
        format!("{r:?} after {took} ticks, then {now}"),
    );
    println!("DONE");
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [host, port, name, version] = args.as_slice() else {
        panic!("usage: answer_probe <host> <port> <name> <version>");
    };
    let version = match version.as_str() {
        "1.8.9" => GameVersion::V1_8_9,
        "1.12.2" => GameVersion::V1_12_2,
        "1.16.5" => GameVersion::V1_16_5,
        "26.1" => GameVersion::V26_1,
        "26.2" => GameVersion::V26_2,
        "26.3" => GameVersion::V26_3,
        "26.4" => GameVersion::V26_4,
        "26.4.1" => GameVersion::V26_4_1,
        v => panic!("version {v}: 1.8.9, 1.12.2, 1.16.5, 26.1, 26.2, 26.3, 26.4 or 26.4.1"),
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let failed = Arc::new(AtomicU32::new(0));
    let (f, n) = (failed.clone(), name.clone());
    let mut ext = Ext::new(move |bot| run(bot, n.clone(), f.clone()))
        .name("answer_probe")
        .interests(Interests::CHAT)
        .auto_respawn(true)
        .interrupt_on_teleport(false)
        .when_done(WhenDone::Disconnect);
    let port = port.parse().expect("port");
    rt.block_on(async {
        let client = Client::new(
            TargetAddr::new(host, port).expect("address"),
            version,
            Account::offline(name).expect("name"),
        )
        .connector(Connector::new().with_policy(ProxyPolicy::custom(|_| Route::Direct)));
        let limit = tokio::time::sleep(Duration::from_secs(210));
        let r = client.run_until(&mut ext, limit).await;
        println!("session: {r:?}; result {:?}", ext.result());
    });
    let ok = matches!(ext.result(), Some(Ok(()))) && failed.load(Ordering::Relaxed) == 0;
    std::process::exit(i32::from(!ok));
}
