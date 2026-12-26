//! Lab tool: the 26.x special screens on a 26.x lab (an opped account; the bot sets its scenes
//! up with its own commands around where it stands): an enchanting table option refused
//! without levels and accepted with them (`TickContext::click_button`), a stonecutter recipe,
//! a villager's offers (`Inventory::trade_offers`), an anvil's cost after a rename
//! (`Inventory::anvil_cost`), creative mode slots (`TickContext::creative_set_slot` and the
//! creative item menu, the server's counts read back with `/clear <item> 0`) and a recipe
//! placed from the recipe book (`TickContext::place_recipe`, its display id read off the
//! server's `recipe_book_add`, 26.4 only). The last line counts the checks that failed.
//!
//! ```text
//! lab/start.sh 26.4
//! timeout -s TERM 300 cargo run -p ghast-ext --example screen_probe -- 127.0.0.1 25638 GhastBot9 26.4
//! ```

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use ghast_client::connect::{Connector, ProxyPolicy, Route, TargetAddr};
use ghast_client::inventory::{Click, Stack};
use ghast_client::{Account, BlockPos, Client, GameVersion, Interests};
use ghast_ext::{Bot, Error, Event, Ext, WhenDone};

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

/// The count `/clear @s <item> 0` reports (the server's own view of the inventory).
async fn server_count(bot: &Bot, item: &str) -> Result<Option<String>, Error> {
    let mut ev = bot.events();
    bot.chat(format!("/clear @s {item} 0"));
    for _ in 0..40 {
        let e = tokio::time::timeout(Duration::from_secs(2), ev.recv()).await;
        match e {
            Ok(Some(Event::Chat(m))) => {
                let t = m.plain();
                println!("  server: {t}");
                return Ok(Some(t));
            }
            Ok(Some(_)) => {}
            _ => return Ok(None),
        }
    }
    Ok(None)
}

async fn enchant(bot: &Bot, bad: &AtomicU32, at: BlockPos) -> Result<(), Error> {
    cmd(bot, "/clear").await;
    cmd(bot, "/xp set @s 0 levels").await;
    cmd(
        bot,
        &format!("/setblock {} {} {} enchanting_table", at.x, at.y, at.z),
    )
    .await;
    cmd(bot, "/give @s diamond_sword 1").await;
    cmd(bot, "/give @s lapis_lazuli 3").await;
    bot.open_container(at).await?;
    let a = bot.deposit("diamond_sword", None).await;
    let b = bot.deposit("lapis_lazuli", None).await;
    bot.wait_ticks(10).await;
    let costs = bot
        .with(|ctx| {
            let w = ctx.inventory().window().cloned();
            w.map(|w| [w.property(0), w.property(1), w.property(2)])
        })
        .await?;
    println!("enchanting deposits {a:?} {b:?}, costs {costs:?}");
    // level 0: the client's check refuses, nothing is sent
    let would = bot
        .with(|ctx| {
            let would = ctx.inventory().clone().click_button(0);
            let r = ctx.click_button(0);
            (would, r)
        })
        .await?;
    bot.wait_ticks(10).await;
    let (ench, lapis) = bot
        .with(|ctx| {
            let inv = ctx.inventory();
            let v = inv.version();
            (
                inv.slot(0).map(|s| s.enchantments(v).len()),
                inv.slot(1).map(Stack::count),
            )
        })
        .await?;
    check(
        bad,
        "enchant refused without levels",
        would.0 == Ok(None) && ench == Some(0) && lapis == Some(3),
        format!(
            "would send {:?}, call {:?}, enchantments {ench:?}, lapis {lapis:?}",
            would.0, would.1
        ),
    );
    cmd(bot, "/xp set @s 30 levels").await;
    bot.wait_ticks(4).await;
    let would = bot
        .with(|ctx| {
            let would = ctx.inventory().clone().click_button(0);
            let r = ctx.click_button(0);
            (would, r)
        })
        .await?;
    bot.wait_ticks(10).await;
    let (ench, lapis) = bot
        .with(|ctx| {
            let inv = ctx.inventory();
            let v = inv.version();
            (
                inv.slot(0).map(|s| s.enchantments(v).len()),
                inv.slot(1).map(Stack::count),
            )
        })
        .await?;
    check(
        bad,
        "enchant option 1",
        matches!(would.0, Ok(Some(_))) && ench.is_some_and(|n| n > 0) && lapis == Some(2),
        format!(
            "would send {:?}, enchantments {ench:?}, lapis {lapis:?}",
            would.0
        ),
    );
    bot.close_window().await?;
    Ok(())
}

async fn stonecutter(bot: &Bot, bad: &AtomicU32, at: BlockPos) -> Result<(), Error> {
    cmd(bot, "/clear").await;
    cmd(
        bot,
        &format!("/setblock {} {} {} stonecutter", at.x, at.y, at.z),
    )
    .await;
    cmd(bot, "/give @s stone 4").await;
    bot.open_container(at).await?;
    let d = bot.deposit("stone", None).await;
    bot.wait_ticks(4).await;
    let r = bot.with(|ctx| ctx.click_button(0)).await?;
    bot.wait_ticks(10).await;
    let (result, again) = bot
        .with(|ctx| {
            let inv = ctx.inventory();
            let v = inv.version();
            let result = inv
                .slot(1)
                .map(|s| (s.item_name(v).unwrap_or("?").to_owned(), s.count()));
            // the selected recipe again: nothing to send
            (result, inv.clone().click_button(0))
        })
        .await?;
    let take = bot
        .click(Click::QuickMove {
            slot: 1,
            right: false,
        })
        .await;
    bot.wait_ticks(4).await;
    let got = match &result {
        Some((name, _)) => bot.count(name.as_str()).await?,
        None => 0,
    };
    check(
        bad,
        "stonecutter recipe 0",
        d == Ok(4) && r.is_ok() && result.is_some() && again == Ok(None) && take.is_ok() && got > 0,
        format!(
            "deposit {d:?}, button {r:?}, result {result:?}, again {again:?}, take {take:?}, got {got}"
        ),
    );
    bot.close_window().await?;
    Ok(())
}

async fn villager(bot: &Bot, bad: &AtomicU32, at: BlockPos) -> Result<(), Error> {
    cmd(bot, "/clear").await;
    cmd(
        bot,
        &format!(
            "/summon villager {} {} {} {{NoAI:1b,PersistenceRequired:1b,Silent:1b,Tags:[\"screenprobe\"],\
             VillagerData:{{profession:\"minecraft:farmer\",level:2,type:\"minecraft:plains\"}},\
             Offers:{{Recipes:[{{buy:{{id:\"minecraft:emerald\",count:1}},sell:{{id:\"minecraft:bread\",count:6}},maxUses:99,xp:3}},\
             {{buy:{{id:\"minecraft:wheat\",count:20}},buyB:{{id:\"minecraft:stick\",count:1}},sell:{{id:\"minecraft:emerald\",count:1}},maxUses:16,xp:5}}]}}}}",
            f64::from(at.x) + 0.5,
            at.y,
            f64::from(at.z) + 0.5
        ),
    )
    .await;
    bot.wait_ticks(10).await;
    let Some(v) = bot.nearest_entity(|e| e.name == "villager", 5.0).await? else {
        check(bad, "villager offers", false, "no villager".into());
        return Ok(());
    };
    bot.interact(v.id).await?;
    bot.wait_ticks(20).await;
    type Row = (
        Option<(String, i32)>,
        Option<(String, i32)>,
        Option<(String, i32)>,
        i32,
        i32,
    );
    let offers: Option<Vec<Row>> = bot
        .with(|ctx| {
            let inv = ctx.inventory();
            let ver = inv.version();
            inv.trade_offers().map(|o| {
                o.iter()
                    .map(|t| {
                        let n = |s: &Option<Stack>| {
                            s.as_ref()
                                .map(|s| (s.item_name(ver).unwrap_or("?").to_owned(), s.count()))
                        };
                        (n(&t.first), n(&t.second), n(&t.result), t.max_uses, t.xp)
                    })
                    .collect::<Vec<_>>()
            })
        })
        .await?;
    let want: Vec<Row> = vec![
        (
            Some(("emerald".to_owned(), 1)),
            None,
            Some(("bread".to_owned(), 6)),
            99,
            3,
        ),
        (
            Some(("wheat".to_owned(), 20)),
            Some(("stick".to_owned(), 1)),
            Some(("emerald".to_owned(), 1)),
            16,
            5,
        ),
    ];
    check(
        bad,
        "villager offers",
        offers.as_ref() == Some(&want),
        format!("{offers:?}"),
    );
    bot.close_window().await.ok();
    cmd(bot, "/kill @e[tag=screenprobe]").await;
    Ok(())
}

async fn anvil(bot: &Bot, bad: &AtomicU32, at: BlockPos) -> Result<(), Error> {
    cmd(bot, "/clear").await;
    cmd(bot, "/xp set @s 30 levels").await;
    cmd(bot, &format!("/setblock {} {} {} anvil", at.x, at.y, at.z)).await;
    cmd(bot, "/give @s iron_sword 1").await;
    bot.open_container(at).await?;
    let d = bot.deposit("iron_sword", None).await;
    bot.wait_ticks(4).await;
    let before = bot.with(|ctx| ctx.inventory().anvil_cost()).await?;
    let r = bot.with(|ctx| ctx.anvil_rename("probe")).await?;
    bot.wait_ticks(10).await;
    let (cost, server) = bot
        .with(|ctx| {
            let inv = ctx.inventory();
            (inv.anvil_cost(), inv.window().and_then(|w| w.property(0)))
        })
        .await?;
    check(
        bad,
        "anvil cost",
        d == Ok(1) && r.is_ok() && cost == Some(1) && server == Some(1),
        format!(
            "deposit {d:?}, before {before:?}, rename {r:?}, cost {cost:?}, server data slot {server:?}"
        ),
    );
    bot.close_window().await?;
    Ok(())
}

async fn creative(bot: &Bot, bad: &AtomicU32) -> Result<(), Error> {
    cmd(bot, "/clear").await;
    cmd(bot, "/gamemode creative").await;
    bot.wait_ticks(4).await;
    let carrots = bot
        .with(|ctx| {
            let v = ctx.inventory().version();
            ghast_client::inventory::modern::item_id(v, "golden_carrot")
                .map(|id| Stack::new(id, 17, 0))
        })
        .await?
        .expect("golden_carrot");
    let r = bot
        .with(move |ctx| ctx.creative_set_slot(36, Some(carrots)))
        .await?;
    bot.wait_ticks(6).await;
    let mine = bot
        .with(|ctx| ctx.inventory().window0_slot(36).map(Stack::count))
        .await?;
    let server = server_count(bot, "golden_carrot").await?;
    check(
        bad,
        "creative slot set",
        r.is_ok() && mine == Some(17) && server.as_deref().is_some_and(|t| t.contains("17")),
        format!("{r:?}, bot {mine:?}, server {server:?}"),
    );
    // the creative screen's item menu: hotbar key 2 takes a full stack of stone
    bot.with(|ctx| ctx.open_inventory()).await?.ok();
    bot.wait_ticks(2).await;
    let stone = bot
        .with(|ctx| {
            let v = ctx.inventory().version();
            ghast_client::inventory::modern::item_id(v, "stone").map(|id| Stack::new(id, 1, 0))
        })
        .await?
        .expect("stone");
    let r = bot
        .with(move |ctx| ctx.creative_menu_click(Some(stone), Click::Swap { slot: 0, hotbar: 1 }))
        .await?;
    bot.wait_ticks(6).await;
    let mine = bot
        .with(|ctx| ctx.inventory().window0_slot(37).map(Stack::count))
        .await?;
    bot.close_window().await.ok();
    let server = server_count(bot, "stone").await?;
    check(
        bad,
        "creative item menu",
        r.is_ok() && mine == Some(64) && server.as_deref().is_some_and(|t| t.contains("64")),
        format!("{r:?}, bot {mine:?}, server {server:?}"),
    );
    cmd(bot, "/gamemode survival").await;
    Ok(())
}

/// The display id of the recipe book entry whose result is `item`, from a 26.4
/// `recipe_book_add`.
fn display_of(body: &bytes::Bytes, item: i32) -> Option<i32> {
    use ghast_protocol::defs::p778::play::clientbound::{RecipeDisplayData, SlotDisplayData};
    use ghast_protocol::v26_4::play::clientbound as cb;
    let p = ghast_protocol::RawPacket::new(cb::id::RECIPE_BOOK_ADD, body.clone())
        .decode_as::<cb::RecipeBookAdd>()
        .ok()?;
    println!("recipe_book_add: {} entries", p.entries.len());
    p.entries.iter().find_map(|e| {
        let result = match &e.recipe.display.data {
            RecipeDisplayData::CraftingShapeless(d) => &d.result,
            RecipeDisplayData::CraftingShaped(d) => &d.result,
            _ => return None,
        };
        let id = match &result.data {
            SlotDisplayData::Item(i) => *i,
            SlotDisplayData::ItemStack(t) => t.item_id,
            _ => return None,
        };
        (id == item).then_some(e.recipe.display_id)
    })
}

async fn recipe(bot: &Bot, bad: &AtomicU32) -> Result<(), Error> {
    if !matches!(bot.version(), GameVersion::V26_4 | GameVersion::V26_4_1) {
        println!("recipe: 26.4 and 26.4.1 only");
        return Ok(());
    }
    cmd(bot, "/clear").await;
    cmd(bot, "/give @s oak_log 1").await;
    cmd(bot, "/recipe take @s minecraft:oak_planks").await;
    let planks = bot
        .with(|ctx| {
            ghast_client::inventory::modern::item_id(ctx.inventory().version(), "oak_planks")
        })
        .await?
        .expect("oak_planks");
    let mut ev = bot.events();
    bot.chat("/recipe give @s minecraft:oak_planks");
    let mut display = None;
    for _ in 0..200 {
        match tokio::time::timeout(Duration::from_secs(3), ev.recv()).await {
            Ok(Some(Event::Raw(r))) => {
                display = display_of(&r.body, planks);
                if display.is_some() {
                    break;
                }
            }
            Ok(Some(_)) => {}
            _ => break,
        }
    }
    let Some(display) = display else {
        check(
            bad,
            "recipe book place",
            false,
            "no oak_planks entry".into(),
        );
        return Ok(());
    };
    bot.with(|ctx| ctx.open_inventory()).await?.ok();
    bot.wait_ticks(2).await;
    let r = bot
        .with(move |ctx| ctx.place_recipe(display, false))
        .await?;
    bot.wait_ticks(10).await;
    let (grid, result) = bot
        .with(|ctx| {
            let inv = ctx.inventory();
            let grid: Vec<i32> = (1..5)
                .map(|i| inv.window0_slot(i).map_or(0, Stack::count))
                .collect();
            (grid, inv.window0_slot(0).map(|s| (s.id(), s.count())))
        })
        .await?;
    let take = bot
        .click(Click::QuickMove {
            slot: 0,
            right: false,
        })
        .await;
    bot.wait_ticks(4).await;
    let got = bot.count("oak_planks").await?;
    bot.close_window().await.ok();
    check(
        bad,
        "recipe book place",
        r.is_ok() && grid.iter().sum::<i32>() == 1 && result == Some((planks, 4)) && got == 4,
        format!(
            "display {display}, {r:?}, grid {grid:?}, result {result:?}, take {take:?}, planks {got}"
        ),
    );
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let host = args.first().cloned().unwrap_or_else(|| "127.0.0.1".into());
    let port: u16 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(25638);
    let name = args.get(2).cloned().unwrap_or_else(|| "GhastBot9".into());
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
            cmd(&bot, "/gamemode creative").await;
            cmd(&bot, "/tp @s -40.5 4 60.5").await;
            bot.wait_ticks(40).await;
            cmd(&bot, "/gamemode survival").await;
            let p = bot.pose().pos;
            let base = BlockPos::new(p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32);
            println!("at {base:?}");
            cmd(
                &bot,
                &format!(
                    "/fill {} {} {} {} {} {} air",
                    base.x - 3,
                    base.y,
                    base.z - 3,
                    base.x + 3,
                    base.y + 2,
                    base.z + 3
                ),
            )
            .await;
            enchant(&bot, &bad, BlockPos::new(base.x + 2, base.y, base.z)).await?;
            stonecutter(&bot, &bad, BlockPos::new(base.x - 2, base.y, base.z)).await?;
            anvil(&bot, &bad, BlockPos::new(base.x, base.y, base.z - 2)).await?;
            villager(&bot, &bad, BlockPos::new(base.x, base.y, base.z + 2)).await?;
            creative(&bot, &bad).await?;
            recipe(&bot, &bad).await?;
            println!("DONE {} failed", bad.load(Ordering::Relaxed));
            Ok(())
        }
    })
    .name("screen_probe")
    .auto_respawn(true)
    .interests(Interests::CHAT.union(Interests::ENTITIES))
    .raw_packet_ids(|v| match v {
        GameVersion::V26_4 | GameVersion::V26_4_1 => {
            vec![ghast_protocol::v26_4::play::clientbound::id::RECIPE_BOOK_ADD]
        }
        _ => Vec::new(),
    })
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
