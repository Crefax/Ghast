//! Checks on a lab server how clicks end that a plugin cancels (chest menus), and that ordinary
//! clicks stay accepted while the server keeps sending the inventory again. Run by
//! `lab/cancelled-clicks.sh`, whose lab plugin has the `/labmenu` command; with a proxy that
//! delays the connection it does the same on a slow link.
//!
//! ```text
//! cancelled_clicks 127.0.0.1 25618 GhastBot2 1.8.9 [socks5h://user:pass@127.0.0.1:1080]
//! ```

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use ghast_client::connect::{Connector, ProxyPolicy, Route, TargetAddr};
use ghast_client::inventory::Click;
use ghast_client::{Account, Client, GameVersion, Interests};
use ghast_ext::{Bot, Error, Ext, WhenDone};

/// A click the plugin answers must be over well before the 40 ticks of the timeout.
const SOON: u64 = 25;

fn left(slot: i16) -> Click {
    Click::Pickup { slot, right: false }
}

/// Waits until another window than `old` is open.
async fn window_after(bot: &Bot, old: Option<i32>) -> Option<i32> {
    for _ in 0..60 {
        let now = bot.open_window();
        if now.is_some() && now != old {
            bot.wait_ticks(4).await;
            return now;
        }
        bot.wait_ticks(1).await;
    }
    None
}

async fn open(bot: &Bot, what: &str) -> Option<i32> {
    let old = bot.open_window();
    bot.chat(format!("/labmenu {what}"));
    window_after(bot, old).await
}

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

/// A menu whose every click is cancelled; some open the next page or close it.
async fn menu(bot: &Bot, c: &Checks) {
    let menu = open(bot, "menu").await;
    c.check("menu opens", menu.is_some(), format!("{menu:?}"));
    for i in 0..5 {
        let t = bot.tick();
        let r = bot.click(left(0)).await;
        let took = bot.tick() - t;
        c.check(
            "cancelled click",
            matches!(r, Err(Error::ClickRejected)) && took <= SOON,
            format!("{i}: {r:?} after {took} ticks"),
        );
    }
    for slot in [1, 3] {
        let old = bot.open_window();
        let t = bot.tick();
        let r = bot.click(left(slot)).await;
        let took = bot.tick() - t;
        let next = window_after(bot, old).await;
        c.check(
            "next page",
            r.is_err() && next.is_some() && took <= SOON,
            format!("slot {slot}: {r:?} after {took} ticks, {old:?} -> {next:?}"),
        );
        let t = bot.tick();
        let r = bot.click(left(0)).await;
        let took = bot.tick() - t;
        c.check(
            "click in the new page",
            matches!(r, Err(Error::ClickRejected)) && took <= SOON,
            format!("{r:?} after {took} ticks"),
        );
    }
    let r = bot.click(left(2)).await;
    bot.wait_ticks(20).await;
    c.check(
        "the menu closes itself",
        bot.open_window().is_none(),
        format!("{r:?}, window {:?}", bot.open_window()),
    );
}

/// An ordinary chest: every click is accepted, whatever the server sends meanwhile.
async fn chest(bot: &Bot, c: &Checks, noise: &str) -> Result<(), Error> {
    bot.chat(format!("/labmenu {noise}"));
    let chest = open(bot, "chest").await;
    let (mut good, mut bad) = (0, Vec::new());
    for i in 0..20 {
        match bot.click(left(if i % 4 < 2 { 0 } else { 10 })).await {
            Ok(()) => good += 1,
            Err(e) => bad.push(format!("{i}: {e:?}")),
        }
        // A resend from before the click puts the old contents back over the result, and the
        // server, 1.12's above all, refuses the next click that starts from them. So it would
        // with a vanilla client: wait for a newer resend.
        bot.wait_ticks(4).await;
    }
    c.check(
        "ordinary clicks",
        chest.is_some() && bad.is_empty(),
        format!("{noise}: {good} accepted, {bad:?}"),
    );
    bot.close_window().await?;
    bot.chat("/labmenu quiet");
    bot.wait_ticks(20).await;
    Ok(())
}

/// `slow`: the ordinary clicks come first, before the client knows how long an answer takes.
async fn run(bot: Bot, c: Checks, slow: bool) -> Result<(), Error> {
    bot.wait_ticks(40).await;
    if slow {
        chest(&bot, &c, "resend").await?;
        menu(&bot, &c).await;
    } else {
        menu(&bot, &c).await;
        chest(&bot, &c, "resend").await?;
    }
    chest(&bot, &c, "quiet").await?;
    println!("DONE");
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (host, port, name, version, proxy) = match args.as_slice() {
        [h, p, n, v] => (h, p, n, v, None),
        [h, p, n, v, x] => (h, p, n, v, Some(x.parse().expect("proxy"))),
        _ => panic!("usage: cancelled_clicks <host> <port> <name> <version> [proxy]"),
    };
    let version = match version.as_str() {
        "1.8.9" => GameVersion::V1_8_9,
        "1.12.2" => GameVersion::V1_12_2,
        "1.16.5" => GameVersion::V1_16_5,
        v => panic!("version {v}: 1.8.9, 1.12.2 or 1.16.5"),
    };
    let slow = proxy.is_some();
    let connector = match proxy {
        Some(p) => Connector::new()
            .with_proxy(p)
            .with_policy(ProxyPolicy::custom(|_| Route::Proxy)),
        None => Connector::new().with_policy(ProxyPolicy::custom(|_| Route::Direct)),
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let failed = Arc::new(AtomicU32::new(0));
    let c = Checks(failed.clone());
    let mut ext = Ext::new(move |bot| run(bot, c.clone(), slow))
        .name("cancelled_clicks")
        .interests(Interests::CHAT)
        .interrupt_on_teleport(false)
        .when_done(WhenDone::Disconnect);
    let port = port.parse().expect("port");
    rt.block_on(async {
        let client = Client::new(
            TargetAddr::new(host, port).expect("address"),
            version,
            Account::offline(name).expect("name"),
        )
        .connector(connector);
        let limit = tokio::time::sleep(Duration::from_secs(120));
        let r = client.run_until(&mut ext, limit).await;
        println!("session: {r:?}; result {:?}", ext.result());
    });
    let ok = matches!(ext.result(), Some(Ok(()))) && failed.load(Ordering::Relaxed) == 0;
    std::process::exit(i32::from(!ok));
}
