//! Checks on a lab server two things the server decides about the player: the End's exit portal
//! brings the bot home (the server waits for a respawn there), and on 26.x an axe that disables
//! the bot's shield ends the use in the client too. Run by `lab/end-and-shield.sh`; the account
//! must be an op.
//!
//! ```text
//! end_and_shield 127.0.0.1 25618 GhastBot2 1.8.9
//! ```

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use ghast_client::connect::{Connector, ProxyPolicy, Route, TargetAddr};
use ghast_client::{Account, Client, Controls, GameVersion, Interests};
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

async fn say(bot: &Bot, lines: &[&str]) {
    for l in lines {
        bot.chat(*l);
        bot.wait_ticks(8).await;
    }
}

/// Waits until the dimension is (or is not) the End; the ticks it took.
async fn end_is(bot: &Bot, there: bool, ticks: u64) -> Option<u64> {
    let t = bot.tick();
    while bot.tick() - t < ticks {
        let d = bot.dimension();
        // 1.8.9 and 1.12.2 number the dimensions.
        if (d == "1" || d.contains("end")) == there {
            return Some(bot.tick() - t);
        }
        bot.wait_ticks(1).await;
    }
    None
}

/// Through the exit portal and a few steps at home: the server takes the moves again.
async fn exit_portal(bot: &Bot, c: &Checks, name: &str, modern: bool) -> Result<(), Error> {
    for trip in 1..=2 {
        if modern {
            say(
                bot,
                &[
                    "/execute in minecraft:the_end run forceload add 100 0",
                    "/execute in minecraft:the_end run setblock 100 89 0 minecraft:obsidian",
                    "/execute in minecraft:the_end run setblock 100 90 0 minecraft:end_portal",
                    &format!("/execute in minecraft:the_end run tp {name} 100.5 94 0.5"),
                ],
            )
            .await;
        } else {
            bot.chat("/labmenu end");
        }
        let there = end_is(bot, true, 100).await;
        let home = end_is(bot, false, 200).await;
        bot.wait_ticks(60).await;
        let a = bot.pose().pos;
        bot.set_controls(Controls {
            forward: true,
            ..Controls::default()
        });
        bot.wait_ticks(20).await;
        bot.set_controls(Controls::default());
        bot.wait_ticks(20).await;
        let b = bot.pose().pos;
        let way = (b.x - a.x).hypot(b.z - a.z);
        c.check(
            "the End's exit portal",
            there.is_some() && home.is_some() && way > 1.0,
            format!(
                "trip {trip}: in the End after {there:?} ticks, home after {home:?}, {} then, \
                 walked {way:.2}",
                bot.dimension()
            ),
        );
    }
    Ok(())
}

/// A vindicator's axe disables the shield while the button stays down.
async fn shield(bot: &Bot, c: &Checks, name: &str) -> Result<(), Error> {
    let give = |slot: &str, item: &str| format!("/item replace entity {name} {slot} with {item}");
    say(
        bot,
        &[
            "/kill @e[type=minecraft:vindicator]",
            &format!("/tp {name} 0.5 4 0.5 0 0"),
            &give("weapon.mainhand", "minecraft:shield"),
            &give("armor.chest", "minecraft:netherite_chestplate"),
            &give("armor.legs", "minecraft:netherite_leggings"),
            "/summon minecraft:vindicator 0.5 4 3.5 {PersistenceRequired:1b,equipment:{mainhand:{id:\"minecraft:iron_axe\",count:1}}}",
        ],
    )
    .await;
    bot.activate_item();
    let t = bot.tick();
    let (mut held, mut cut) = (false, None);
    while bot.tick() - t < 300 {
        let using = bot.with(|ctx| ctx.using_item()).await?;
        held |= using;
        if held && !using {
            cut = Some(bot.tick() - t);
            break;
        }
        bot.wait_ticks(1).await;
    }
    let cooling = bot.held_cooldown().is_some();
    // The button is still down: the cooling shield does not start again at once.
    bot.wait_ticks(20).await;
    let again = bot.with(|ctx| ctx.using_item()).await?;
    bot.deactivate_item();
    say(bot, &["/kill @e[type=minecraft:vindicator]"]).await;
    c.check(
        "a disabled shield",
        cut.is_some() && !again,
        format!("held {held}, ended after {cut:?} ticks, cooling {cooling}, up again {again}"),
    );
    Ok(())
}

async fn run(bot: Bot, name: String, c: Checks) -> Result<(), Error> {
    let modern = !matches!(
        bot.version(),
        GameVersion::V1_8_9 | GameVersion::V1_12_2 | GameVersion::V1_16_5
    );
    bot.wait_ticks(40).await;
    if modern {
        shield(&bot, &c, &name).await?;
    }
    exit_portal(&bot, &c, &name, modern).await?;
    println!("DONE");
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [host, port, name, version] = args.as_slice() else {
        panic!("usage: end_and_shield <host> <port> <name> <version>");
    };
    let version = match version.as_str() {
        "1.8.9" => GameVersion::V1_8_9,
        "1.12.2" => GameVersion::V1_12_2,
        "1.16.5" => GameVersion::V1_16_5,
        "26.4" => GameVersion::V26_4,
        "26.4.1" => GameVersion::V26_4_1,
        v => panic!("version {v}: 1.8.9, 1.12.2, 1.16.5, 26.4 or 26.4.1"),
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let failed = Arc::new(AtomicU32::new(0));
    let (c, n) = (Checks(failed.clone()), name.clone());
    let mut ext = Ext::new(move |bot| run(bot, n.clone(), c.clone()))
        .name("end_and_shield")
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
