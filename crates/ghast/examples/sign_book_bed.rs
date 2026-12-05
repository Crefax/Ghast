//! Sign editing, book and quill editing and sleeping with the `ghast-ext` helpers, one after
//! the other: places a sign on the block `--sign X Y Z` (its top face) and writes four lines
//! into the editor the server opens; edits the book and quill in the hand (Done with two
//! pages), then signs it; right-clicks the bed `--bed X Y Z`, sleeps `--sleep TICKS` ticks and
//! leaves the bed. After each step it runs the step's `--check-sign` / `--check-book` /
//! `--check-sleep` command (the bot must be op) and prints the server's answers, so a script
//! can confirm the result on the server's side. `lab/sign_book_bed.sh` drives it.
//!
//! Output lines (for scripts): `SIGN <x> <y> <z> front=<bool>`, `BOOK done`, `BOOK signed`,
//! `HELD <item>`, `SLEEP <x> <y> <z>`, `SLEEP_TICKS <n> pitch <pitch>`, `WOKE`,
//! `CHAT[<step>] <text>` for every chat line after a step (the checks' answers),
//! `FAIL <step> <error>`.
//!
//! ```text
//! cargo run -p ghast --release --features ext --example sign_book_bed -- \
//!     --host 127.0.0.1 --port 25636 --username GhastBot9 --version 26.3 --minutes 1 \
//!     --sign 2 3 0 --bed 0 4 3
//! ```

mod support;

use ghast::ext::{Bot, Error, Event, Ext, WhenDone};
use ghast::{BlockPos, Face, Interests};

/// The example's own options (the rest are the examples' common ones).
#[derive(Debug, Clone)]
struct Opts {
    sign: Option<BlockPos>,
    sign_item: String,
    bed: Option<BlockPos>,
    sleep: u64,
    check_sign: Option<String>,
    check_book: Option<String>,
    check_sleep: Option<String>,
}

impl Opts {
    fn take(args: Vec<String>) -> (Opts, Vec<String>) {
        let mut o = Opts {
            sign: None,
            sign_item: "oak_sign".into(),
            bed: None,
            sleep: 60,
            check_sign: None,
            check_book: None,
            check_sleep: None,
        };
        let mut rest = Vec::new();
        let mut it = args.into_iter();
        let pos = |it: &mut std::vec::IntoIter<String>| {
            let mut n = || -> i32 { it.next().and_then(|v| v.parse().ok()).expect("X Y Z") };
            BlockPos::new(n(), n(), n())
        };
        while let Some(a) = it.next() {
            match a.as_str() {
                "--sign" => o.sign = Some(pos(&mut it)),
                "--bed" => o.bed = Some(pos(&mut it)),
                "--sign-item" => o.sign_item = it.next().expect("--sign-item NAME"),
                "--sleep" => o.sleep = it.next().and_then(|v| v.parse().ok()).expect("TICKS"),
                "--check-sign" => o.check_sign = it.next(),
                "--check-book" => o.check_book = it.next(),
                "--check-sleep" => o.check_sleep = it.next(),
                _ => rest.push(a),
            }
        }
        (o, rest)
    }
}

/// Runs `cmd` (without the `/`) and prints the chat lines that follow as `CHAT[<step>] <text>`:
/// until 20 ticks after the first line (one command's answers arrive together), at most
/// `ticks` ticks. `WAIT[<step>]` says after how many ticks the first line came (or none).
async fn check(bot: &Bot, step: &str, cmd: &Option<String>, ticks: u64) {
    let mut ev = bot.events();
    if let Some(c) = cmd {
        bot.chat(format!("/{c}"));
    }
    let start = bot.tick();
    let mut end = start + ticks;
    let mut first = None;
    while bot.tick() < end {
        match bot.timeout(end - bot.tick(), ev.recv()).await {
            Ok(Some(Event::Chat(m))) => {
                println!("CHAT[{step}] {}", m.plain());
                if first.is_none() {
                    let now = bot.tick();
                    first = Some(now - start);
                    end = end.min(now + 20);
                }
            }
            Ok(Some(_)) => {}
            _ => break,
        }
    }
    match first {
        Some(t) => println!("WAIT[{step}] first line after {t} ticks"),
        None => println!("WAIT[{step}] no line in {ticks} ticks"),
    }
}

async fn sign(bot: &Bot, o: &Opts, ground: BlockPos) -> Result<(), Error> {
    bot.equip(o.sign_item.as_str()).await?;
    bot.place(ground, Face::Up).await?;
    let ed = bot.wait_sign_editor(40).await?;
    // a moment with the editor open, as a player reads it
    bot.wait_ticks(10).await;
    bot.write_sign(&["Hello", "from ghast", "", "line <4>"])
        .await?;
    println!(
        "SIGN {} {} {} front={}",
        ed.pos.x, ed.pos.y, ed.pos.z, ed.front
    );
    Ok(())
}

async fn book(bot: &Bot) -> Result<(), Error> {
    // look at the sky: a right click on a block (the sign just placed) would use the block
    // instead of opening the book
    bot.look(0.0, -90.0).await?;
    bot.equip("writable_book").await?;
    bot.wait_ticks(5).await;
    bot.edit_book(false, &["Page one", "Page two\nsecond line"], None)
        .await?;
    println!("BOOK done");
    // Paper kicks a player who edits books less than 20 ticks apart ("Book edited too
    // quickly!"); a player reopening the book takes longer anyway
    bot.wait_ticks(40).await;
    bot.edit_book(
        false,
        &["Page one", "Page two\nsecond line"],
        Some("Ghast Book"),
    )
    .await?;
    println!("BOOK signed");
    bot.wait_ticks(10).await;
    let held = bot.held_item().await?;
    let name = held.map_or("nothing", |s| ghast::ext::item_name(bot.version(), s.id()));
    println!("HELD {name}");
    Ok(())
}

async fn sleep(bot: &Bot, o: &Opts, bed: BlockPos) -> Result<(), Error> {
    let at = bot.sleep_in(bed).await?;
    println!("SLEEP {} {} {}", at.x, at.y, at.z);
    bot.wait_ticks(o.sleep).await;
    let (t, pitch) = bot
        .with(|ctx| (ctx.sleep_ticks(), ctx.pose().pitch))
        .await?;
    println!("SLEEP_TICKS {t} pitch {pitch}");
    check(bot, "sleep", &o.check_sleep, 100).await;
    bot.leave_bed().await?;
    println!("WOKE");
    Ok(())
}

async fn run(bot: Bot, o: Opts) -> Result<(), Error> {
    // the join's packets, and the lab script's items and bed
    bot.wait_ticks(100).await;
    if let Some(g) = o.sign {
        if let Err(e) = sign(&bot, &o, g).await {
            println!("FAIL sign {e}");
        }
        check(&bot, "sign", &o.check_sign, 100).await;
    }
    if let Err(e) = book(&bot).await {
        println!("FAIL book {e}");
    }
    check(&bot, "book", &o.check_book, 100).await;
    if let Some(b) = o.bed
        && let Err(e) = sleep(&bot, &o, b).await
    {
        println!("FAIL sleep {e}");
    }
    bot.wait_ticks(20).await;
    Ok(())
}

fn main() {
    let (so, rest) = Opts::take(std::env::args().skip(1).collect());
    let opts = support::Options::parse_from(rest);
    support::init_logger(opts.verbose);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let mut ext = Ext::new(move |bot| run(bot, so.clone()))
        .name("sign_book_bed")
        .interests(Interests::CHAT)
        .when_done(WhenDone::Disconnect);
    let limit = opts.limit();
    let ok = rt.block_on(async {
        let client = match opts.client() {
            Ok(c) => c,
            Err(e) => {
                log::error!("{e}");
                std::process::exit(2);
            }
        };
        let shutdown = async {
            let stop = async {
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
            match limit {
                Some(l) => {
                    tokio::select! {
                        () = stop => {}
                        () = tokio::time::sleep(l) => log::warn!("time limit reached"),
                    }
                }
                None => stop.await,
            }
        };
        match client.run_until(&mut ext, shutdown).await {
            Ok(e) => {
                log::info!("session ended: {e:?}; result {:?}", ext.result());
                matches!(ext.result(), Some(Ok(())))
            }
            Err(e) => {
                log::error!("session failed: {e}");
                false
            }
        }
    });
    std::process::exit(if ok { 0 } else { 1 });
}
