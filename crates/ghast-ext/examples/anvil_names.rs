//! Checks on a lab server (26.x) that items keep their names in the anvil: a named sword and a
//! book, then a renamed sword and after it an unnamed one in the same screen. The server itself
//! is asked what the bot holds then. Run by `lab/anvil-names.sh`; the account must be an op.
//!
//! ```text
//! anvil_names 127.0.0.1 25664 GhastBot2 26.4
//! ```

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use ghast_client::connect::{Connector, ProxyPolicy, Route, TargetAddr};
use ghast_client::inventory::Click;
use ghast_client::{Account, BlockPos, Client, GameVersion, Interests};
use ghast_ext::{Bot, Error, Ext, WhenDone};

/// Counts the checks that failed.
#[derive(Clone)]
struct Checks(Arc<AtomicU32>);

impl Checks {
    fn check(&self, what: &str, ok: bool, more: String) {
        println!("{} {what}: {more}", if ok { "ok  " } else { "FAIL" });
        if !ok {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }
}

async fn say(bot: &Bot, line: String) {
    bot.chat(line);
    bot.wait_ticks(8).await;
}

/// Asks the server whether the bot has an item that fits `item` in its inventory (the answer is a
/// translation key: `commands.execute.conditional.pass_count`); its answer and
/// what it has of the inventory are printed when it has none.
async fn server_says(bot: &Bot, name: &str, item: &str) -> bool {
    let line = format!("/execute if items entity {name} container.* {item}");
    let seen = bot.command(line, |_| true, 60).await;
    let ok = matches!(&seen, Ok(m) if m.plain().contains("conditional.pass"));
    if !ok {
        println!("     answer: {:?}", seen.map(|m| m.plain().to_string()));
        let all = format!("/data get entity {name} Inventory");
        let all = bot.command(all, |m| m.plain().contains('['), 60).await;
        println!("     holds: {:?}", all.map(|m| m.plain().to_string()));
    }
    ok
}

/// Shift-clicks the sword and the book from the hotbar (slots 30 and 31 of the anvil's window),
/// renames if asked, and takes the result.
async fn combine(bot: &Bot, rename: Option<&str>) -> Result<(), Error> {
    for slot in [30, 31] {
        bot.click(Click::QuickMove { slot, right: false }).await?;
    }
    if let Some(n) = rename {
        let n = n.to_owned();
        bot.with(move |ctx| ctx.anvil_rename(&n).is_ok()).await?;
    }
    bot.wait_ticks(10).await;
    bot.click(Click::QuickMove {
        slot: 2,
        right: false,
    })
    .await
}

async fn run(bot: Bot, name: String, c: Checks) -> Result<(), Error> {
    bot.wait_ticks(40).await;
    let anvil = BlockPos::new(0, 4, 2);
    let book =
        "minecraft:enchanted_book[minecraft:stored_enchantments={\"minecraft:sharpness\":1}]";
    let fresh = async |sword: &str| {
        say(&bot, format!("/clear {name}")).await;
        for (slot, item) in [(0, sword), (1, book)] {
            say(
                &bot,
                format!("/item replace entity {name} hotbar.{slot} with {item}"),
            )
            .await;
        }
    };
    say(&bot, format!("/tp {name} 0.5 4 0.5 0 30")).await;
    say(&bot, format!("/experience set {name} 30 levels")).await;
    say(&bot, "/setblock 0 4 2 minecraft:anvil".to_owned()).await;
    let level = bot.with(|ctx| ctx.inventory().experience_level()).await?;
    c.check("experience level", level == 30, format!("{level}"));

    fresh("minecraft:diamond_sword[minecraft:custom_name=\"Excalibur\"]").await;
    bot.open_container(anvil).await?;
    let r = combine(&bot, None).await;
    bot.wait_ticks(10).await;
    let kept = server_says(
        &bot,
        &name,
        "minecraft:diamond_sword[minecraft:custom_name=\"Excalibur\",minecraft:enchantments~[{enchantments:\"minecraft:sharpness\"}]]",
    )
    .await;
    c.check(
        "a named sword keeps its name",
        r.is_ok() && kept,
        format!("{r:?}"),
    );
    bot.close_window().await?;

    // In one screen: a sword that gets a name, then one that has none.
    fresh("minecraft:diamond_sword").await;
    say(&bot, "/setblock 0 4 2 minecraft:anvil".to_owned()).await;
    bot.open_container(anvil).await?;
    let r = combine(&bot, Some("Blade")).await;
    bot.wait_ticks(10).await;
    let named = server_says(
        &bot,
        &name,
        "minecraft:diamond_sword[minecraft:custom_name=\"Blade\"]",
    )
    .await;
    c.check("a typed name", r.is_ok() && named, format!("{r:?}"));
    fresh("minecraft:diamond_sword").await;
    let r = combine(&bot, None).await;
    bot.wait_ticks(10).await;
    let plain = server_says(
        &bot,
        &name,
        "minecraft:diamond_sword[!minecraft:custom_name,minecraft:enchantments~[{enchantments:\"minecraft:sharpness\"}]]",
    )
    .await;
    c.check(
        "the next sword stays unnamed",
        r.is_ok() && plain,
        format!("{r:?}"),
    );
    bot.close_window().await?;
    println!("DONE");
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [host, port, name, version] = args.as_slice() else {
        panic!("usage: anvil_names <host> <port> <name> <version>");
    };
    let version = match version.as_str() {
        "26.1" => GameVersion::V26_1,
        "26.2" => GameVersion::V26_2,
        "26.3" => GameVersion::V26_3,
        "26.4" => GameVersion::V26_4,
        "26.4.1" => GameVersion::V26_4_1,
        v => panic!("version {v}: 26.1 to 26.4.1"),
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let failed = Arc::new(AtomicU32::new(0));
    let (c, n) = (Checks(failed.clone()), name.clone());
    let mut ext = Ext::new(move |bot| run(bot, n.clone(), c.clone()))
        .name("anvil_names")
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
        let limit = tokio::time::sleep(Duration::from_secs(100));
        let r = client.run_until(&mut ext, limit).await;
        println!("session: {r:?}; result {:?}", ext.result());
    });
    let ok = matches!(ext.result(), Some(Ok(()))) && failed.load(Ordering::Relaxed) == 0;
    std::process::exit(i32::from(!ok));
}
