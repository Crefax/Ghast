//! The helpers under control leases, with two owners (the main task and a plugin) on the
//! in-process 1.8.9 fake server (`fake`): a helper interrupted at a safe moment finishes
//! afterwards, one taken by force starts over, one cancelled while it waits leaves nothing
//! behind, and keys pressed without a lease are released at a hand-over and come back.
#![cfg(all(feature = "plugins", feature = "pathfinder", feature = "v1_8"))]

mod fake;

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use fake::Setup;
use fake::legacy::P18;
use ghast_client::{BlockPos, Buttons, Controls};
use ghast_ext::pathfinder::{Budget, Config, FollowConfig, Follower, Goal, Pathfinder};
use ghast_ext::{Bot, Control, Error, Ext, Plugin, Priority};

type Run =
    Box<dyn Fn(Bot) -> Pin<Box<dyn Future<Output = Result<(), Error>> + Send>> + Send + Sync>;

/// A plugin made of a closure.
struct Other {
    prio: Priority,
    run: Run,
}

impl Other {
    fn new<F, Fut>(prio: Priority, f: F) -> Self
    where
        F: Fn(Bot) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), Error>> + Send + 'static,
    {
        Other {
            prio,
            run: Box::new(move |bot| Box::pin(f(bot))),
        }
    }
}

impl Plugin for Other {
    fn name(&self) -> &str {
        "other"
    }
    fn priority(&self) -> Priority {
        self.prio
    }
    async fn run(self: Arc<Self>, bot: Bot) -> Result<(), Error> {
        (self.run)(bot).await
    }
}

/// A shared, ordered log: (tick, what).
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<(u64, String)>>>);

impl Log {
    fn push(&self, bot: &Bot, s: impl Into<String>) {
        self.0.lock().unwrap().push((bot.tick(), s.into()));
    }
    fn get(&self) -> Vec<(u64, String)> {
        self.0.lock().unwrap().clone()
    }
    /// The tick of the first entry `s`.
    fn at(&self, s: &str) -> u64 {
        let l = self.get();
        l.iter()
            .find(|x| x.1 == s)
            .map(|x| x.0)
            .unwrap_or_else(|| panic!("{s:?} not in {l:?}"))
    }
    fn has(&self, s: &str) -> bool {
        self.get().iter().any(|x| x.1 == s)
    }
}

/// Signals between the owners.
#[derive(Clone, Debug, PartialEq)]
struct Go(u32);

/// Waits for signal `n`.
async fn wait_go(sub: &mut ghast_ext::Subscription<Go>, n: u32) {
    while let Some(Go(k)) = sub.recv().await {
        if k == n {
            return;
        }
    }
    panic!("{n}: session ended");
}

fn ok(ext: &Ext) {
    match ext.result() {
        Some(Ok(())) => {}
        other => panic!("main task: {other:?}"),
    }
}

const FORWARD: Controls = Controls {
    forward: true,
    ..Controls::NONE
};
const SNEAK: Controls = Controls {
    sneak: true,
    ..Controls::NONE
};
const JUMP: Controls = Controls {
    jump: true,
    ..Controls::NONE
};

/// How the main task's keys pressed without a lease fare while a plugin holds MOVE.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Meanwhile {
    /// Nothing: its fire-and-forget keys come back afterwards.
    Nothing,
    /// It sets other keys: those come afterwards.
    Changes,
    /// It takes MOVE itself (waits for it): nothing comes back, it starts released.
    TakesIt,
    /// Its keys were pressed by a raw closure: released, and not given back.
    Raw,
}

async fn keys_over_a_hand_over(meanwhile: Meanwhile) -> Log {
    let log = Log::default();
    let (l1, l2) = (log.clone(), log.clone());
    let mut ext = Ext::new(move |bot| {
        let log = l1.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            if meanwhile == Meanwhile::Raw {
                bot.with(|ctx| ctx.set_controls(FORWARD)).await?;
            } else {
                bot.set_controls(FORWARD);
            }
            bot.wait_ticks(2).await;
            bot.emit(Go(1));
            wait_go(&mut go, 2).await;
            let during = bot.with(|ctx| ctx.controls()).await?;
            log.push(&bot, format!("during {}", during == SNEAK));
            match meanwhile {
                Meanwhile::Changes => bot.set_controls(JUMP),
                Meanwhile::TakesIt => {
                    let lease = bot.acquire(Control::MOVE).await?;
                    let keys = lease.with(|ctx| ctx.controls()).await?;
                    log.push(&bot, format!("main granted, keys {keys:?}"));
                    // its own keys are kept after the release
                    lease.with(|ctx| ctx.set_controls(SNEAK)).await?;
                }
                _ => {}
            }
            wait_go(&mut go, 3).await;
            bot.wait_ticks(1).await;
            let after = bot.with(|ctx| ctx.controls()).await?;
            log.push(&bot, format!("after {after:?}"));
            bot.set_controls(Controls::NONE);
            Ok(())
        }
    })
    .plugin(Other::new(Priority::HIGH, move |bot| {
        let log = l2.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            wait_go(&mut go, 1).await;
            let lease = bot.acquire(Control::MOVE).await?;
            let keys = lease.with(|ctx| ctx.controls()).await?;
            log.push(
                &bot,
                format!("plugin granted, keys {}", keys == Controls::NONE),
            );
            lease.with(|ctx| ctx.set_controls(SNEAK)).await?;
            bot.next_tick().await;
            bot.emit(Go(2));
            bot.wait_ticks(5).await;
            // a lease's release leaves the keys as they are: an owner lets go of its own
            lease.with(|ctx| ctx.set_controls(Controls::NONE)).await?;
            drop(lease);
            bot.emit(Go(3));
            Ok(())
        }
    }));
    fake::run::<P18>(Setup::flat(), &mut ext, 20).await;
    ok(&ext);
    log
}

/// Keys the main task pressed without a lease (`set_controls`) are released when a plugin
/// takes MOVE, and come back once the plugin is done.
#[tokio::test]
async fn keys_without_a_lease_come_back() {
    let log = keys_over_a_hand_over(Meanwhile::Nothing).await;
    assert!(log.has("plugin granted, keys true"), "{:?}", log.get());
    assert!(log.has("during true"), "{:?}", log.get());
    assert!(log.has(&format!("after {FORWARD:?}")), "{:?}", log.get());
}

/// A fire-and-forget call made during the plugin's hold wins over the older keys.
#[tokio::test]
async fn keys_changed_meanwhile_come_instead() {
    let log = keys_over_a_hand_over(Meanwhile::Changes).await;
    assert!(log.has("plugin granted, keys true"), "{:?}", log.get());
    assert!(log.has(&format!("after {JUMP:?}")), "{:?}", log.get());
}

/// An owner that takes the control itself meanwhile gets it released (no old keys).
#[tokio::test]
async fn keys_of_an_owner_that_takes_the_control_are_not_given_back() {
    let log = keys_over_a_hand_over(Meanwhile::TakesIt).await;
    assert!(
        log.has(&format!("main granted, keys {:?}", Controls::NONE)),
        "{:?}",
        log.get()
    );
    assert!(log.has(&format!("after {SNEAK:?}")), "{:?}", log.get());
}

/// Keys pressed by a raw closure are released at the hand-over (not given back: only
/// fire-and-forget values are remembered).
#[tokio::test]
async fn raw_keys_are_released_at_the_hand_over() {
    let log = keys_over_a_hand_over(Meanwhile::Raw).await;
    assert!(log.has("plugin granted, keys true"), "{:?}", log.get());
    assert!(
        log.has(&format!("after {:?}", Controls::NONE)),
        "{:?}",
        log.get()
    );
}

/// Fire-and-forget values a plugin set while it held the control through its own lease
/// belong to that lease: they do not come back after the main task held the control and let
/// go (the main task's own keys and slot stay).
#[tokio::test]
async fn keys_set_under_a_lease_do_not_come_back() {
    let mut ext = Ext::new(|bot| async move {
        let mut go = bot.subscribe::<Go>();
        wait_go(&mut go, 1).await;
        let lease = bot.acquire(Control::MOVE | Control::HANDS).await?;
        lease
            .with(|ctx| {
                ctx.set_controls(FORWARD);
                ctx.select_slot(2);
            })
            .await?;
        drop(lease);
        bot.wait_ticks(2).await;
        let (keys, slot) = bot.with(|ctx| (ctx.controls(), ctx.held_slot())).await?;
        assert_eq!((keys, slot), (FORWARD, 2), "the plugin's values came back");
        bot.set_controls(Controls::NONE);
        bot.next_tick().await;
        Ok(())
    })
    .plugin(Other::new(Priority::NORMAL, |bot| async move {
        let lease = bot.acquire(Control::MOVE | Control::HANDS).await?;
        // fire-and-forget calls inside its own lease
        bot.set_controls(SNEAK);
        bot.select_slot(4);
        bot.wait_ticks(2).await;
        drop(lease);
        bot.next_tick().await;
        bot.emit(Go(1));
        Ok(())
    }));
    fake::run::<P18>(Setup::flat(), &mut ext, 20).await;
    ok(&ext);
}

/// One owner: keys pressed without a lease stay under the owner's own lease (with or
/// without an idle plugin installed).
#[tokio::test]
async fn one_owner_keeps_its_keys_under_its_lease() {
    for idle_plugin in [false, true] {
        let mut ext = Ext::new(|bot| async move {
            bot.set_controls(FORWARD);
            bot.select_slot(3);
            bot.activate_item();
            bot.next_tick().await;
            let t = bot.tick();
            let lease = bot.acquire(Control::MOVE | Control::HANDS).await?;
            let (keys, slot, buttons) = lease
                .with(|ctx| (ctx.controls(), ctx.held_slot(), ctx.buttons()))
                .await?;
            assert_eq!(bot.tick(), t);
            assert_eq!(keys, FORWARD);
            assert_eq!(slot, 3);
            assert!(buttons.right);
            drop(lease);
            bot.next_tick().await;
            assert_eq!(bot.with(|ctx| ctx.controls()).await?, FORWARD);
            bot.deactivate_item();
            bot.set_controls(Controls::NONE);
            bot.next_tick().await;
            Ok(())
        });
        if idle_plugin {
            ext = ext.plugin(Other::new(Priority::NORMAL, |_bot| async { Ok(()) }));
        }
        fake::run::<P18>(Setup::flat(), &mut ext, 20).await;
        ok(&ext);
    }
}

/// look: a turn interrupted by a higher owner goes on afterwards and ends on its target.
#[tokio::test]
async fn look_interrupted_and_finished() {
    let log = Log::default();
    let (l1, l2) = (log.clone(), log.clone());
    let mut ext = Ext::new(move |bot| {
        let log = l1.clone();
        async move {
            bot.emit(Go(1));
            bot.look(180.0, 0.0).await?;
            log.push(&bot, "main looked");
            let s = bot.sent();
            let d = (s.yaw - 180.0).rem_euclid(360.0);
            assert!(d.min(360.0 - d) <= 0.15, "{s:?}");
            bot.wait_ticks(2).await;
            Ok(())
        }
    })
    .plugin(Other::new(Priority::HIGH, move |bot| {
        let log = l2.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            wait_go(&mut go, 1).await;
            bot.wait_ticks(3).await;
            let lease = bot.acquire(Control::LOOK).await?;
            log.push(&bot, "plugin granted");
            for _ in 0..5 {
                lease.with(|ctx| ctx.set_aim(0.0, 60.0)).await?;
                bot.next_tick().await;
            }
            log.push(&bot, "plugin done");
            Ok(())
        }
    }));
    fake::run::<P18>(Setup::flat(), &mut ext, 20).await;
    ok(&ext);
    // asked after 3 ticks of a 13-tick turn: given at the next tick boundary
    assert!(log.at("plugin granted") <= 6, "{:?}", log.get());
    assert!(
        log.at("plugin done") <= log.at("main looked"),
        "{:?}",
        log.get()
    );
}

/// dig: interrupted at a safe moment (a dig half done starts over: tool, aim, progress),
/// finished afterwards; the other owner starts with the buttons released.
#[tokio::test]
async fn dig_interrupted_starts_over_and_finishes() {
    let log = Log::default();
    let (l1, l2) = (log.clone(), log.clone());
    let pos = BlockPos::new(8, 64, 10);
    let mut ext = Ext::new(move |bot| {
        let log = l1.clone();
        async move {
            bot.emit(Go(1));
            bot.dig(pos).await?;
            log.push(&bot, "main dug");
            assert!(bot.block_at(pos).await?.expect("loaded").is_air());
            bot.wait_ticks(2).await;
            Ok(())
        }
    })
    .plugin(Other::new(Priority::HIGH, move |bot| {
        let log = l2.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            wait_go(&mut go, 1).await;
            bot.wait_ticks(8).await;
            let lease = bot.acquire(Control::LOOK | Control::HANDS).await?;
            let buttons = lease.with(|ctx| ctx.buttons()).await?;
            log.push(
                &bot,
                format!("plugin granted, buttons {}", buttons == Buttons::default()),
            );
            for _ in 0..10 {
                lease.with(|ctx| ctx.set_aim(0.0, -60.0)).await?;
                bot.next_tick().await;
            }
            log.push(&bot, "plugin done");
            Ok(())
        }
    }));
    let setup = Setup::flat().block([8, 64, 10], "dirt");
    let (_, wire) = fake::run::<P18>(setup, &mut ext, 30).await;
    ok(&ext);
    assert!(log.has("plugin granted, buttons true"), "{:?}", log.get());
    assert!(
        log.at("plugin done") < log.at("main dug"),
        "{:?}",
        log.get()
    );
    let starts = wire.digs.iter().filter(|d| **d == (0, pos)).count();
    assert_eq!(starts, 2, "started over once: {:?}", wire.digs);
    assert!(wire.digs.contains(&(2, pos)), "{:?}", wire.digs);
    assert_eq!(wire.blocks[&[8, 64, 10]], "air");
}

/// An owner of equal priority waits for the whole dig (no one is asked to yield).
#[tokio::test]
async fn equal_priority_waits_its_turn() {
    let log = Log::default();
    let (l1, l2) = (log.clone(), log.clone());
    let pos = BlockPos::new(8, 64, 10);
    let mut ext = Ext::new(move |bot| {
        let log = l1.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            bot.emit(Go(1));
            bot.dig(pos).await?;
            log.push(&bot, "main dug");
            wait_go(&mut go, 2).await;
            Ok(())
        }
    })
    .plugin(Other::new(Priority::NORMAL, move |bot| {
        let log = l2.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            wait_go(&mut go, 1).await;
            bot.wait_ticks(4).await;
            log.push(&bot, "plugin asks");
            let lease = bot.acquire(Control::HANDS).await?;
            log.push(&bot, "plugin granted");
            drop(lease);
            bot.emit(Go(2));
            Ok(())
        }
    }));
    let setup = Setup::flat().block([8, 64, 10], "dirt");
    let (_, wire) = fake::run::<P18>(setup, &mut ext, 30).await;
    ok(&ext);
    assert!(
        log.at("plugin asks") < log.at("main dug"),
        "{:?}",
        log.get()
    );
    assert!(
        log.at("main dug") <= log.at("plugin granted"),
        "{:?}",
        log.get()
    );
    let starts = wire.digs.iter().filter(|d| **d == (0, pos)).count();
    assert_eq!(starts, 1, "{:?}", wire.digs);
}

/// consume: no safe moment while eating, so the hands go by force after the limit; the
/// eating starts over and finishes, the other owner starts with the buttons released.
#[tokio::test]
async fn consume_taken_by_force_starts_over() {
    let log = Log::default();
    let (l1, l2) = (log.clone(), log.clone());
    let mut ext = Ext::new(move |bot| {
        let log = l1.clone();
        async move {
            bot.equip("bread").await?;
            bot.look(0.0, -90.0).await?;
            bot.chat("/hungry");
            bot.timeout(40, bot.wait_until(|ctx| ctx.health().food < 20))
                .await??;
            bot.emit(Go(1));
            bot.consume().await?;
            log.push(&bot, "main ate");
            let (using, buttons) = bot.with(|ctx| (ctx.using_item(), ctx.buttons())).await?;
            assert!(!using);
            assert_eq!(buttons, Buttons::default());
            bot.wait_ticks(2).await;
            Ok(())
        }
    })
    .yield_limit(5)
    .plugin(Other::new(Priority::URGENT, move |bot| {
        let log = l2.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            wait_go(&mut go, 1).await;
            bot.wait_ticks(4).await;
            let asked = bot.tick();
            let lease = bot.acquire(Control::HANDS).await?;
            let buttons = lease.with(|ctx| ctx.buttons()).await?;
            // the client lets go of the use in its input step, after this tick's behaviour
            bot.next_tick().await;
            let using = lease.with(|ctx| ctx.using_item()).await?;
            log.push(
                &bot,
                format!(
                    "plugin granted after {} ticks, using {using}, buttons {}",
                    bot.tick() - 1 - asked,
                    buttons == Buttons::default()
                ),
            );
            bot.wait_ticks(3).await;
            log.push(&bot, "plugin done");
            Ok(())
        }
    }));
    let setup = Setup::flat().item(36, "bread", 5);
    fake::run::<P18>(setup, &mut ext, 30).await;
    ok(&ext);
    let l = log.get();
    let granted = l
        .iter()
        .find(|x| x.1.starts_with("plugin granted"))
        .unwrap_or_else(|| panic!("{l:?}"));
    assert!(
        granted.1.ends_with("using false, buttons true"),
        "the hand-over released the use: {l:?}"
    );
    let waited: u64 = granted.1.split(' ').nth(3).unwrap().parse().unwrap();
    assert!(
        (5..=7).contains(&waited),
        "taken by force after the limit: {l:?}"
    );
    assert!(log.at("plugin done") < log.at("main ate"), "{l:?}");
}

/// A helper cancelled while it waits for its controls leaves no lease and no key behind.
#[tokio::test]
async fn cancelled_while_waiting() {
    let log = Log::default();
    let (l1, l2) = (log.clone(), log.clone());
    let pos = BlockPos::new(8, 64, 10);
    let mut ext = Ext::new(move |bot| {
        let log = l1.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            // waits for its hold behind an equal owner: cancelled there
            wait_go(&mut go, 1).await;
            assert_eq!(bot.timeout(5, bot.dig(pos)).await, Err(Error::Timeout));
            // a walk that is paused (it yielded to a higher owner) and cancelled meanwhile
            let walk = bot.timeout(
                14,
                bot.walk_straight_to(ghast_client::Vec3::new(20.5, 64.0, 8.5), 0.3),
            );
            bot.emit(Go(2));
            assert_eq!(walk.await, Err(Error::Timeout));
            log.push(&bot, "main cancelled");
            wait_go(&mut go, 3).await;
            let t = bot.tick();
            let lease = bot.acquire(Control::ALL).await?;
            assert_eq!(bot.tick(), t, "no lease left behind");
            let (keys, buttons) = lease.with(|ctx| (ctx.controls(), ctx.buttons())).await?;
            assert_eq!(keys, Controls::NONE);
            assert_eq!(buttons, Buttons::default());
            Ok(())
        }
    })
    .plugin(Other::new(Priority::NORMAL, move |bot| {
        let log = l2.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            let lease = bot.acquire(Control::LOOK | Control::HANDS).await?;
            // (the main task subscribes in its first poll, after this one)
            bot.next_tick().await;
            bot.emit(Go(1));
            bot.wait_ticks(10).await;
            drop(lease);
            wait_go(&mut go, 2).await;
            bot.wait_ticks(4).await;
            let urgent = bot.with_priority(Priority::HIGH);
            let lease = urgent.acquire(Control::MOVE | Control::LOOK).await?;
            log.push(&bot, "plugin took the walk's controls");
            bot.wait_ticks(15).await;
            drop(lease);
            bot.emit(Go(3));
            Ok(())
        }
    }));
    let setup = Setup::flat().block([8, 64, 10], "dirt");
    let (_, wire) = fake::run::<P18>(setup, &mut ext, 30).await;
    ok(&ext);
    assert!(
        wire.digs.is_empty(),
        "the dig never started: {:?}",
        wire.digs
    );
    assert!(
        log.at("plugin took the walk's controls") < log.at("main cancelled"),
        "{:?}",
        log.get()
    );
}

/// goto: a higher owner takes every control for 32 ticks in the middle of the walk; the
/// follower pauses at a safe moment (no force), then plans from where the bot stands and
/// arrives.
#[tokio::test]
async fn goto_pauses_for_a_higher_owner_and_arrives() {
    let log = Log::default();
    let (l1, l2) = (log.clone(), log.clone());
    let mut ext = Ext::new(move |bot| {
        let log = l1.clone();
        async move {
            bot.emit(Go(1));
            let f = Follower::new(
                Pathfinder::new(Config::default()),
                FollowConfig::default().with_budget(Budget::nodes(20_000)),
            );
            bot.goto_with(f, Goal::Block([16, 64, 8])).await?;
            log.push(&bot, "main arrived");
            let p = bot.pose().pos;
            assert_eq!((p.x.floor() as i32, p.z.floor() as i32), (16, 8), "{p:?}");
            bot.wait_ticks(2).await;
            Ok(())
        }
    })
    .plugin(Other::new(Priority::HIGH, move |bot| {
        let log = l2.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            wait_go(&mut go, 1).await;
            bot.wait_ticks(15).await;
            let asked = bot.tick();
            let lease = bot.acquire(Control::ALL).await?;
            let keys = lease.with(|ctx| ctx.controls()).await?;
            log.push(
                &bot,
                format!(
                    "plugin granted after {} ticks, keys {}",
                    bot.tick() - asked,
                    keys == Controls::NONE
                ),
            );
            let at = bot.pose().pos;
            for _ in 0..32 {
                lease.with(|ctx| ctx.set_aim(0.0, 0.0)).await?;
                bot.next_tick().await;
            }
            let p = bot.pose().pos;
            let moved = (p.x - at.x).hypot(p.z - at.z);
            // (a sprint stops within a block once the keys are released)
            log.push(&bot, format!("plugin done, moved {}", moved < 1.0));
            Ok(())
        }
    }));
    let mut setup = Setup::flat();
    for z in 0..=14 {
        for y in 64..=65 {
            setup.blocks.insert([12, y, z], "stone");
        }
    }
    let (_, wire) = fake::run::<P18>(setup, &mut ext, 40).await;
    ok(&ext);
    let l = log.get();
    let granted = l
        .iter()
        .find(|x| x.1.starts_with("plugin granted"))
        .unwrap_or_else(|| panic!("{l:?}"));
    let waited: u64 = granted.1.split(' ').nth(3).unwrap().parse().unwrap();
    assert!(waited < 40, "paused at a safe moment, not by force: {l:?}");
    assert!(granted.1.ends_with("keys true"), "{l:?}");
    assert!(
        log.has("plugin done, moved true"),
        "the bot stood still: {l:?}"
    );
    assert!(
        log.at("plugin done, moved true") < log.at("main arrived"),
        "{l:?}"
    );
    assert_eq!(
        (wire.pos[0].floor() as i32, wire.pos[2].floor() as i32),
        (16, 8),
        "{:?}",
        wire.pos
    );
}

/// goto without doors, digging or placing takes no HANDS: a plugin that holds the hands (a
/// totem swap, say) does not stop the walk, and the walk does not stop the plugin's hands.
#[tokio::test]
async fn a_walk_without_doors_leaves_the_hands_free() {
    let log = Log::default();
    let (l1, l2) = (log.clone(), log.clone());
    let mut ext = Ext::new(move |bot| {
        let log = l1.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            wait_go(&mut go, 1).await;
            log.push(&bot, "main walks");
            let f = Follower::new(
                Pathfinder::new(Config::default().with_doors(false)),
                FollowConfig::default().with_budget(Budget::nodes(20_000)),
            );
            bot.goto_with(f, Goal::Block([16, 64, 8])).await?;
            log.push(&bot, "main arrived");
            bot.emit(Go(2));
            bot.wait_ticks(2).await;
            Ok(())
        }
    })
    .plugin(Other::new(Priority::HIGH, move |bot| {
        let log = l2.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            let lease = bot.acquire(Control::HANDS).await?;
            lease.with(|ctx| ctx.select_slot(4)).await?;
            bot.emit(Go(1));
            wait_go(&mut go, 2).await;
            let (slot, buttons) = lease.with(|ctx| (ctx.held_slot(), ctx.buttons())).await?;
            log.push(
                &bot,
                format!(
                    "plugin kept the hands: {}",
                    slot == 4 && buttons == Buttons::default()
                ),
            );
            Ok(())
        }
    }));
    let mut setup = Setup::flat();
    for z in 0..=14 {
        for y in 64..=65 {
            setup.blocks.insert([12, y, z], "stone");
        }
    }
    let (_, wire) = fake::run::<P18>(setup, &mut ext, 40).await;
    ok(&ext);
    assert!(log.has("main arrived"), "{:?}", log.get());
    assert!(log.has("plugin kept the hands: true"), "{:?}", log.get());
    assert_eq!(
        (wire.pos[0].floor() as i32, wire.pos[2].floor() as i32),
        (16, 8),
        "{:?}",
        wire.pos
    );
}

/// Two owners that both use the chest: the one that opened it keeps WINDOW until it closes
/// it (a higher owner is not handed an open container), then the other one opens it.
#[tokio::test]
async fn two_owners_use_containers_in_turn() {
    let log = Log::default();
    let (l1, l2) = (log.clone(), log.clone());
    let pos = BlockPos::new(10, 64, 8);
    let mut ext = Ext::new(move |bot| {
        let log = l1.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            bot.open_container(pos).await?;
            bot.emit(Go(1));
            assert_eq!(bot.withdraw("bread", None).await?, 10);
            bot.wait_ticks(10).await;
            assert_eq!(bot.deposit("cobblestone", Some(1)).await?, 64);
            log.push(&bot, "main closes");
            bot.close_window().await?;
            wait_go(&mut go, 2).await;
            Ok(())
        }
    })
    .plugin(Other::new(Priority::HIGH, move |bot| {
        let log = l2.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            wait_go(&mut go, 1).await;
            log.push(&bot, "plugin asks");
            bot.open_container(pos).await?;
            log.push(&bot, "plugin opened");
            // (the fake server fills the chest anew at each opening)
            assert_eq!(bot.withdraw("bread", None).await?, 10);
            bot.close_window().await?;
            bot.emit(Go(2));
            Ok(())
        }
    }));
    let mut setup = Setup::flat()
        .block([10, 64, 8], "chest")
        .item(36, "cobblestone", 64);
    setup.chest = Some(([10, 64, 8], vec![(0, "bread", 10)]));
    let (_, wire) = fake::run::<P18>(setup, &mut ext, 30).await;
    ok(&ext);
    assert!(
        log.at("plugin asks") < log.at("main closes"),
        "{:?}",
        log.get()
    );
    assert!(
        log.at("main closes") <= log.at("plugin opened"),
        "{:?}",
        log.get()
    );
    // the main task's shift clicks (bread out, cobblestone in), then the plugin's (bread out)
    assert_eq!(wire.clicks.len(), 3, "{:?}", wire.clicks);
    assert_eq!(
        (wire.clicks[0].1, wire.clicks[1].1),
        (0, 54),
        "{:?}",
        wire.clicks
    );
    assert_eq!(wire.places.len(), 2, "two openings: {:?}", wire.places);
}

/// items: put_item yields between two moves (the cursor is empty there) and finishes
/// afterwards with the right count.
#[tokio::test]
async fn put_item_yields_between_moves() {
    let log = Log::default();
    let (l1, l2) = (log.clone(), log.clone());
    let mut ext = Ext::new(move |bot| {
        let log = l1.clone();
        async move {
            bot.with(|ctx| ctx.open_inventory()).await?.expect("screen");
            bot.next_tick().await;
            bot.emit(Go(1));
            // two stacks of 3 dirt (main slots 9 and 10) into slot 20
            bot.put_item("dirt", 20, 6).await?;
            log.push(&bot, "main put");
            let n = bot
                .with(|ctx| ctx.inventory().slot(20).map(|s| s.count()))
                .await?;
            assert_eq!(n, Some(6));
            bot.close_window().await?;
            Ok(())
        }
    })
    .plugin(Other::new(Priority::HIGH, move |bot| {
        let log = l2.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            wait_go(&mut go, 1).await;
            bot.next_tick().await;
            let lease = bot.acquire(Control::WINDOW).await?;
            let cursor = lease.with(|ctx| ctx.inventory().cursor().is_some()).await?;
            log.push(&bot, format!("plugin granted, cursor {cursor}"));
            bot.wait_ticks(3).await;
            drop(lease);
            log.push(&bot, "plugin done");
            Ok(())
        }
    }));
    let setup = Setup::flat().item(9, "dirt", 3).item(10, "dirt", 3);
    let (_, wire) = fake::run::<P18>(setup, &mut ext, 30).await;
    ok(&ext);
    assert!(log.has("plugin granted, cursor false"), "{:?}", log.get());
    assert!(
        log.at("plugin done") < log.at("main put"),
        "{:?}",
        log.get()
    );
    // each stack moved whole: two left clicks per stack, nothing more
    assert_eq!(wire.clicks.len(), 4, "{:?}", wire.clicks);
}

/// items: a click sequence taken by force (a stack on the cursor) puts the stack back when
/// the controls are back and moves the rest: the count is exact.
#[tokio::test]
async fn move_items_taken_by_force_finishes_exactly() {
    let log = Log::default();
    let (l1, l2) = (log.clone(), log.clone());
    let mut ext = Ext::new(move |bot| {
        let log = l1.clone();
        async move {
            bot.with(|ctx| ctx.open_inventory()).await?.expect("screen");
            bot.next_tick().await;
            bot.emit(Go(1));
            // 12 of 20 dirt, one right click each: a long sequence
            bot.move_items(9, 20, 12).await?;
            log.push(&bot, "main moved");
            let (a, b, cursor) = bot
                .with(|ctx| {
                    let inv = ctx.inventory();
                    (
                        inv.slot(9).map(|s| s.count()),
                        inv.slot(20).map(|s| s.count()),
                        inv.cursor().is_some(),
                    )
                })
                .await?;
            assert_eq!((a, b, cursor), (Some(8), Some(12), false));
            bot.close_window().await?;
            Ok(())
        }
    })
    .yield_limit(4)
    .plugin(Other::new(Priority::URGENT, move |bot| {
        let log = l2.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            wait_go(&mut go, 1).await;
            bot.wait_ticks(3).await;
            let lease = bot.acquire(Control::WINDOW).await?;
            log.push(&bot, "plugin granted");
            bot.wait_ticks(3).await;
            drop(lease);
            Ok(())
        }
    }));
    let setup = Setup::flat().item(9, "dirt", 20);
    fake::run::<P18>(setup, &mut ext, 30).await;
    ok(&ext);
    assert!(
        log.at("plugin granted") < log.at("main moved"),
        "{:?}",
        log.get()
    );
}

/// A plugin of `prio` that waits for `Go(1)`, takes `controls`, notes whether a screen was
/// open then, writes nothing for `ticks` ticks (aims at the horizon with LOOK) and lets go.
fn taker(log: Log, prio: Priority, controls: Control, ticks: u32) -> Other {
    taker_at(log, prio, controls, ticks, false)
}

/// [`taker`] that asks only once the inventory screen is open (`at_screen`).
fn taker_at(log: Log, prio: Priority, controls: Control, ticks: u32, at_screen: bool) -> Other {
    Other::new(prio, move |bot| {
        let log = log.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            wait_go(&mut go, 1).await;
            if at_screen {
                bot.wait_until(|ctx| ctx.inventory().inventory_open())
                    .await?;
            }
            let lease = bot.acquire(controls).await?;
            let gui = lease.with(|ctx| ctx.inventory().gui_open()).await?;
            log.push(&bot, format!("plugin granted, screen open {gui}"));
            let at = bot.pose().pos;
            for _ in 0..ticks {
                if controls.contains(Control::LOOK) {
                    lease.with(|ctx| ctx.set_aim(90.0, 0.0)).await?;
                }
                bot.next_tick().await;
            }
            let p = bot.pose().pos;
            log.push(
                &bot,
                format!(
                    "plugin done, stood {}",
                    (p.x - at.x).hypot(p.z - at.z) < 1.0
                ),
            );
            drop(lease);
            bot.emit(Go(2));
            Ok(())
        }
    })
}

/// The number of window clicks of `mode` (1.8: 2 number key, 4 drop).
fn clicks(wire: &fake::Log, mode: i32) -> usize {
    wire.clicks.iter().filter(|c| c.3 == mode).count()
}

/// toss: taken by force in the middle (the inventory screen open), it goes on afterwards
/// and drops every stack once; the screen is closed at the end.
#[tokio::test]
async fn toss_taken_by_force_finishes_once() {
    let log = Log::default();
    let l1 = log.clone();
    let mut ext = Ext::new(move |bot| {
        let log = l1.clone();
        async move {
            bot.wait_ticks(3).await;
            bot.emit(Go(1));
            let n = bot.toss("bread").await?;
            log.push(&bot, format!("main tossed {n}"));
            let (left, gui) = bot
                .with(|ctx| (ctx.inventory().count(|_| true), ctx.inventory().gui_open()))
                .await?;
            assert_eq!(left, 0);
            assert!(!gui, "the screen is closed");
            bot.wait_ticks(2).await;
            Ok(())
        }
    })
    .yield_limit(2)
    .plugin(taker(log.clone(), Priority::URGENT, Control::WINDOW, 5));
    let mut setup = Setup::flat();
    for s in 36..42 {
        setup = setup.item(s, "bread", 3);
    }
    let (_, wire) = fake::run::<P18>(setup, &mut ext, 30).await;
    ok(&ext);
    assert!(log.has("main tossed 18"), "{:?}", log.get());
    assert!(
        log.has("plugin granted, screen open true"),
        "taken in the middle: {:?}",
        log.get()
    );
    assert_eq!(clicks(&wire, 4), 6, "{:?}", wire.clicks);
    assert!(
        log.at("plugin done, stood true") <= log.at("main tossed 18"),
        "{:?}",
        log.get()
    );
}

/// swap_to_hotbar and drop_slot taken by force: each click goes out once, the screen ends
/// closed.
#[tokio::test]
async fn swap_and_drop_slot_taken_by_force() {
    for drop in [false, true] {
        let log = Log::default();
        let mut ext = Ext::new(move |bot| async move {
            let mut go = bot.subscribe::<Go>();
            bot.wait_ticks(3).await;
            bot.emit(Go(1));
            if drop {
                bot.drop_slot(20, true).await?;
                assert_eq!(bot.count("diamond_pickaxe").await?, 0);
            } else {
                bot.swap_to_hotbar(20, 0).await?;
                let held = bot.held_item().await?.expect("swapped");
                assert_eq!(
                    ghast_ext::item_name(bot.version(), held.id()),
                    "diamond_pickaxe"
                );
            }
            let gui = bot.with(|ctx| ctx.inventory().gui_open()).await?;
            assert!(!gui, "the screen is closed");
            wait_go(&mut go, 2).await;
            Ok(())
        })
        .yield_limit(1)
        .plugin(taker(log.clone(), Priority::URGENT, Control::WINDOW, 3));
        let setup = Setup::flat().item(20, "diamond_pickaxe", 1);
        let (_, wire) = fake::run::<P18>(setup, &mut ext, 30).await;
        ok(&ext);
        let mode = if drop { 4 } else { 2 };
        assert_eq!(clicks(&wire, mode), 1, "{drop}: {:?}", wire.clicks);
        assert!(log.has("plugin done, stood true"), "{:?}", log.get());
    }
}

/// equip_for_block and dig with tools from the inventory, taken by force in the middle of
/// the swap (the inventory screen open): the inventory screen is closed afterwards, the tool
/// is held, and the block is dug.
#[tokio::test]
async fn equip_for_block_taken_by_force_closes_its_screen() {
    for dig in [false, true] {
        let log = Log::default();
        let pos = BlockPos::new(8, 64, 10);
        let mut ext = Ext::new(move |bot| async move {
            let mut go = bot.subscribe::<Go>();
            bot.wait_ticks(3).await;
            bot.emit(Go(1));
            if dig {
                let opts = ghast_ext::DigOptions::default().from_inventory(true);
                bot.dig_with(pos, opts).await?;
            } else {
                bot.equip_for_block(pos).await?;
            }
            let held = bot.held_item().await?.expect("a tool");
            assert_eq!(
                ghast_ext::item_name(bot.version(), held.id()),
                "diamond_pickaxe"
            );
            wait_go(&mut go, 2).await;
            bot.next_tick().await;
            let gui = bot.with(|ctx| ctx.inventory().gui_open()).await?;
            assert!(!gui, "{dig}: the inventory screen is closed");
            Ok(())
        })
        .yield_limit(1)
        .plugin(taker_at(
            log.clone(),
            Priority::URGENT,
            Control::HANDS | Control::WINDOW,
            3,
            true,
        ));
        let setup = Setup::flat()
            .block([8, 64, 10], "stone")
            .item(20, "diamond_pickaxe", 1);
        let (_, wire) = fake::run::<P18>(setup, &mut ext, 30).await;
        ok(&ext);
        assert!(log.has("plugin done, stood true"), "{:?}", log.get());
        assert!(
            log.has("plugin granted, screen open true"),
            "{dig}: taken with the screen open: {:?}",
            log.get()
        );
        assert!(clicks(&wire, 2) >= 1, "{dig}: {:?}", wire.clicks);
        if dig {
            assert_eq!(wire.blocks[&[8, 64, 10]], "air");
        }
    }
}

/// walk_straight_to: a higher owner takes the keys and the look on the way (at a moment on
/// the ground), the bot stands meanwhile, then walks on and arrives.
#[tokio::test]
async fn walk_straight_to_interrupted_and_finished() {
    let log = Log::default();
    let l1 = log.clone();
    let mut ext = Ext::new(move |bot| {
        let log = l1.clone();
        async move {
            bot.wait_ticks(3).await;
            let b = bot.clone();
            let walk = bot.spawn(async move {
                b.walk_straight_to(ghast_client::Vec3::new(20.5, 64.0, 8.5), 0.5)
                    .await
            });
            bot.wait_ticks(8).await;
            bot.emit(Go(1));
            walk.await??;
            log.push(&bot, "main arrived");
            let p = bot.pose().pos;
            assert!((p.x - 20.5).abs() <= 0.6, "{p:?}");
            Ok(())
        }
    })
    .plugin(taker(
        log.clone(),
        Priority::HIGH,
        Control::MOVE | Control::LOOK,
        20,
    ));
    let (_, wire) = fake::run::<P18>(Setup::flat(), &mut ext, 30).await;
    ok(&ext);
    assert!(log.has("plugin done, stood true"), "{:?}", log.get());
    assert!(
        log.at("plugin done, stood true") < log.at("main arrived"),
        "{:?}",
        log.get()
    );
    assert!((wire.pos[0] - 20.5).abs() <= 0.6, "{:?}", wire.pos);
}

/// follow_path: a higher owner takes every control while the bot follows a walking mob; the
/// follower pauses, stands, then plans from where it stands and catches up.
#[tokio::test]
async fn follow_path_paused_and_going_on() {
    const END: [f64; 3] = [22.5, 64.0, 8.5];
    let log = Log::default();
    let l1 = log.clone();
    let mut ext = Ext::new(move |bot| {
        let log = l1.clone();
        async move {
            bot.wait_ticks(5).await;
            let b = bot.clone();
            let follow = bot.spawn(async move { b.follow_path(77, 2.0).await });
            bot.wait_ticks(5).await;
            bot.chat("/go");
            bot.wait_ticks(10).await;
            bot.emit(Go(1));
            let near = bot
                .timeout(
                    300,
                    bot.wait_until(|ctx| {
                        let p = ctx.pose().pos;
                        (p.x - END[0]).hypot(p.z - END[2]) <= 3.0
                    }),
                )
                .await;
            log.push(&bot, format!("main near {}", matches!(near, Ok(Ok(())))));
            assert!(!follow.is_finished(), "still following");
            follow.abort();
            bot.wait_ticks(2).await;
            assert_eq!(bot.with(|ctx| ctx.controls()).await?, Controls::NONE);
            Ok(())
        }
    })
    .interests(ghast_client::Interests::ENTITIES)
    .plugin(taker(log.clone(), Priority::HIGH, Control::ALL, 20));
    let start = [10.5, 64.0, 8.5];
    let mut setup = Setup::flat().mob(77, "zombie", start, 10);
    let steps = 80;
    setup.route = Some((
        77,
        (1..=steps)
            .map(|i| {
                let t = f64::from(i) / f64::from(steps);
                [start[0] + (END[0] - start[0]) * t, 64.0, 8.5]
            })
            .collect(),
    ));
    fake::run::<P18>(setup, &mut ext, 60).await;
    ok(&ext);
    assert!(log.has("plugin done, stood true"), "{:?}", log.get());
    assert!(log.has("main near true"), "{:?}", log.get());
}

/// follow_path paused for another owner fails like goto when the player respawned meanwhile
/// (also with interrupt_on_teleport off: the entity's position may mean another place now).
#[tokio::test]
async fn follow_path_fails_after_a_respawn_during_its_pause() {
    let log = Log::default();
    let l1 = log.clone();
    let mut ext = Ext::new(move |bot| {
        let log = l1.clone();
        async move {
            bot.wait_ticks(5).await;
            let b = bot.clone();
            let follow = bot.spawn(async move { b.follow_path(77, 2.0).await });
            bot.wait_ticks(3).await;
            bot.emit(Go(1));
            bot.wait_ticks(8).await;
            bot.chat("/respawn");
            let r = bot.timeout(100, follow).await;
            log.push(&bot, format!("follow {r:?}"));
            Ok(())
        }
    })
    .interests(ghast_client::Interests::ENTITIES)
    .interrupt_on_teleport(false)
    .plugin(taker(log.clone(), Priority::HIGH, Control::ALL, 20));
    let setup = Setup::flat().mob(77, "zombie", [14.5, 64.0, 8.5], 10);
    fake::run::<P18>(setup, &mut ext, 30).await;
    ok(&ext);
    let l = log.get();
    assert!(
        log.has(&format!(
            "follow {:?}",
            Ok::<_, Error>(Ok::<_, Error>(Err::<(), _>(Error::Teleported)))
        )),
        "{l:?}"
    );
}

/// Riding: a higher owner takes the look in the middle of mount's aim (mount finishes after
/// it), then holds the hands while the main task wants to dismount (dismount waits for it).
#[tokio::test]
async fn mount_and_dismount_with_another_owner() {
    let log = Log::default();
    let (l1, l2) = (log.clone(), log.clone());
    let mut ext = Ext::new(move |bot| {
        let log = l1.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            bot.wait_ticks(5).await;
            // look away first, so that mount has to turn
            bot.look(180.0, -60.0).await?;
            bot.emit(Go(1));
            let r = bot.mount(77).await?;
            assert_eq!(r.entity_id, 77);
            log.push(&bot, "main mounted");
            bot.emit(Go(3));
            wait_go(&mut go, 4).await;
            bot.dismount().await?;
            log.push(&bot, "main dismounted");
            assert_eq!(bot.vehicle().await?, None);
            Ok(())
        }
    })
    .interests(ghast_client::Interests::ENTITIES)
    .plugin(Other::new(Priority::HIGH, move |bot| {
        let log = l2.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            wait_go(&mut go, 1).await;
            bot.wait_ticks(2).await;
            let look = bot.acquire(Control::LOOK).await?;
            log.push(&bot, "plugin took the look");
            for _ in 0..5 {
                look.with(|ctx| ctx.set_aim(0.0, 0.0)).await?;
                bot.next_tick().await;
            }
            drop(look);
            wait_go(&mut go, 3).await;
            let hands = bot.acquire(Control::HANDS).await?;
            bot.emit(Go(4));
            bot.wait_ticks(10).await;
            log.push(&bot, "plugin lets go of the hands");
            drop(hands);
            Ok(())
        }
    }));
    let setup = Setup::flat().mob(77, "pig", [8.5, 64.0, 10.0], 10);
    let (_, wire) = fake::run::<P18>(setup, &mut ext, 30).await;
    ok(&ext);
    assert_eq!(wire.rides, vec![77, -1]);
    assert!(
        log.at("plugin took the look") < log.at("main mounted"),
        "{:?}",
        log.get()
    );
    assert!(
        log.at("plugin lets go of the hands") <= log.at("main dismounted"),
        "{:?}",
        log.get()
    );
}

/// fish: ticks the reel-in waits for the hands another owner holds do not count toward
/// its limit; the catch is reeled in once they are free.
#[tokio::test]
async fn fish_does_not_count_ticks_waiting_for_the_hands() {
    let log = Log::default();
    let (l1, l2) = (log.clone(), log.clone());
    let mut ext = Ext::new(move |bot| {
        let log = l1.clone();
        async move {
            bot.equip("fishing_rod").await?;
            bot.emit(Go(1));
            bot.fish(60).await?;
            log.push(&bot, "main fished");
            Ok(())
        }
    })
    .interests(ghast_client::Interests::ENTITIES)
    .plugin(Other::new(Priority::HIGH, move |bot| {
        let log = l2.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            wait_go(&mut go, 1).await;
            bot.wait_ticks(10).await;
            let hands = bot.acquire(Control::HANDS).await?;
            bot.wait_ticks(80).await;
            log.push(&bot, "plugin lets go of the hands");
            drop(hands);
            Ok(())
        }
    }));
    let mut setup = Setup::flat().item(36, "fishing_rod", 1);
    setup.catches = vec![fake::Catch::Bite(1000)];
    let (_, wire) = fake::run::<P18>(setup, &mut ext, 40).await;
    ok(&ext);
    assert_eq!(wire.reeled, vec![true]);
    assert!(
        log.at("plugin lets go of the hands") <= log.at("main fished"),
        "{:?}",
        log.get()
    );
}

/// Sign screen: while another owner holds the windows, write_sign waits, then answers the
/// editor with its lines.
#[tokio::test]
async fn write_sign_waits_for_the_windows() {
    let log = Log::default();
    let l1 = log.clone();
    let mut ext = Ext::new(move |bot| {
        let log = l1.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            bot.equip("sign").await?;
            bot.place(BlockPos::new(9, 63, 10), ghast_client::Face::Up)
                .await?;
            bot.wait_sign_editor(40).await?;
            bot.emit(Go(1));
            bot.next_tick().await;
            bot.write_sign(&["Hello"]).await?;
            log.push(&bot, "main wrote");
            wait_go(&mut go, 2).await;
            Ok(())
        }
    })
    .plugin(taker(log.clone(), Priority::NORMAL, Control::WINDOW, 10));
    let setup = Setup::flat().item(36, "sign", 2);
    let (_, wire) = fake::run::<P18>(setup, &mut ext, 30).await;
    ok(&ext);
    assert_eq!(wire.signs.len(), 1, "{:?}", wire.signs);
    assert!(
        log.at("plugin done, stood true") <= log.at("main wrote"),
        "{:?}",
        log.get()
    );
}

/// An open container keeps WINDOW for its owner, but an URGENT owner gets it at the next tick
/// with an empty cursor and no click in flight (not after the limit). It closes the window;
/// the main task's next container helper fails as if the server had closed it.
#[tokio::test]
async fn an_urgent_owner_does_not_wait_for_an_open_container() {
    let log = Log::default();
    let (l1, l2) = (log.clone(), log.clone());
    let pos = BlockPos::new(10, 64, 8);
    let mut ext = Ext::new(move |bot| {
        let log = l1.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            bot.open_container(pos).await?;
            bot.emit(Go(1));
            wait_go(&mut go, 2).await;
            let r = bot.deposit("cobblestone", None).await;
            log.push(&bot, format!("main deposit {r:?}"));
            Ok(())
        }
    })
    .plugin(Other::new(Priority::URGENT, move |bot| {
        let log = l2.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            wait_go(&mut go, 1).await;
            let asked = bot.tick();
            let lease = bot.acquire(Control::ALL).await?;
            let open = lease.with(|ctx| ctx.inventory().gui_open()).await?;
            log.push(
                &bot,
                format!("plugin granted after {}, open {open}", bot.tick() - asked),
            );
            bot.stow_cursor().await?;
            bot.close_window().await?;
            bot.wait_ticks(2).await;
            drop(lease);
            bot.emit(Go(2));
            Ok(())
        }
    }));
    let mut setup = Setup::flat()
        .block([10, 64, 8], "chest")
        .item(36, "cobblestone", 64);
    setup.chest = Some(([10, 64, 8], vec![(0, "bread", 10)]));
    fake::run::<P18>(setup, &mut ext, 30).await;
    ok(&ext);
    let l = log.get();
    let granted = l
        .iter()
        .find(|x| x.1.starts_with("plugin granted"))
        .unwrap_or_else(|| panic!("{l:?}"));
    let waited: u64 = granted
        .1
        .split(' ')
        .nth(3)
        .unwrap()
        .trim_end_matches(',')
        .parse()
        .unwrap();
    assert!(waited < 5, "not after the limit: {l:?}");
    assert!(granted.1.ends_with("open true"), "{l:?}");
    assert!(
        log.has(&format!(
            "main deposit {:?}",
            Err::<i32, _>(Error::NoWindow)
        )),
        "{l:?}"
    );
}

/// stow_cursor puts the cursor's stack back (onto a stack of the same item first) and does
/// nothing with an empty cursor.
#[tokio::test]
async fn stow_cursor_puts_the_stack_back() {
    let mut ext = Ext::new(|bot| async move {
        bot.stow_cursor().await?;
        bot.with(|ctx| ctx.open_inventory()).await?.expect("screen");
        bot.next_tick().await;
        bot.click(ghast_client::inventory::Click::Pickup {
            slot: 9,
            right: false,
        })
        .await?;
        assert!(bot.with(|ctx| ctx.inventory().cursor().is_some()).await?);
        bot.stow_cursor().await?;
        let (cursor, a, b) = bot
            .with(|ctx| {
                let inv = ctx.inventory();
                (
                    inv.cursor().is_some(),
                    inv.player(9).map(|s| s.count()),
                    inv.player(10).map(|s| s.count()),
                )
            })
            .await?;
        assert_eq!((cursor, a, b), (false, None, Some(50)));
        bot.close_window().await?;
        Ok(())
    });
    let setup = Setup::flat().item(9, "dirt", 20).item(10, "dirt", 30);
    fake::run::<P18>(setup, &mut ext, 20).await;
    ok(&ext);
}

/// The deadlock rule asks, it does not take at once: the main task holds MOVE through a lease
/// that never passes a checkpoint, a HIGH plugin waits for MOVE | HANDS (asked, but HIGH does
/// not force), and a second task of the main task asks for HANDS (free, but reserved for the
/// plugin): the main task waits now too, so its lease goes by force after the limit, not
/// before. Without that second request the lease is never taken.
#[tokio::test]
async fn hold_and_wait_is_forced_after_the_limit_not_at_once() {
    for more in [false, true] {
        let log = Log::default();
        let (l1, l2) = (log.clone(), log.clone());
        let mut ext = Ext::new(move |bot| {
            let log = l1.clone();
            async move {
                let lease = bot.acquire(Control::MOVE).await?;
                bot.emit(Go(1));
                bot.next_tick().await;
                let b = bot.clone();
                let hands = more.then(|| {
                    bot.spawn(async move {
                        let l = b.acquire(Control::HANDS).await?;
                        drop(l);
                        Ok::<(), Error>(())
                    })
                });
                let asked = bot.tick();
                for _ in 0..30 {
                    if !lease.is_held() {
                        log.push(&bot, format!("lost after {}", bot.tick() - asked));
                        break;
                    }
                    bot.next_tick().await;
                }
                if !more {
                    log.push(&bot, format!("held {}", lease.is_held()));
                }
                drop(lease);
                if let Some(h) = hands {
                    h.await??;
                }
                bot.wait_ticks(4).await;
                Ok(())
            }
        })
        .yield_limit(10)
        .plugin(Other::new(Priority::HIGH, move |bot| {
            let log = l2.clone();
            async move {
                let mut go = bot.subscribe::<Go>();
                wait_go(&mut go, 1).await;
                let lease = bot.acquire(Control::MOVE | Control::HANDS).await?;
                log.push(&bot, "plugin granted");
                bot.wait_ticks(2).await;
                drop(lease);
                Ok(())
            }
        }));
        fake::run::<P18>(Setup::flat(), &mut ext, 30).await;
        ok(&ext);
        let l = log.get();
        if more {
            assert!(
                log.has("lost after 10") || log.has("lost after 11"),
                "forced after the limit: {l:?}"
            );
        } else {
            assert!(log.has("held true"), "HIGH never forces: {l:?}");
        }
        assert!(log.has("plugin granted"), "{l:?}");
    }
}

/// A helper that finds it needs more controls (equip from the main inventory needs WINDOW on
/// top of HANDS) passes a safe point first: a HIGH owner that waits for the hands and the
/// windows gets them there at once instead of after the deadlock rule's limit, and the
/// helper finishes afterwards.
#[tokio::test]
async fn equip_yields_before_it_waits_for_the_windows() {
    let log = Log::default();
    let (l1, l2) = (log.clone(), log.clone());
    let mut ext = Ext::new(move |bot| {
        let log = l1.clone();
        async move {
            // the main task's own lease on the hands (it never passes a checkpoint)
            let lease = bot.acquire(Control::HANDS).await?;
            bot.emit(Go(1));
            bot.next_tick().await;
            let slot = bot.equip("diamond_pickaxe").await?;
            log.push(&bot, "main equipped");
            let held = bot.held_item().await?.expect("a pickaxe");
            assert_eq!(
                ghast_ext::item_name(bot.version(), held.id()),
                "diamond_pickaxe"
            );
            assert_eq!(bot.held_slot(), slot);
            assert_eq!(lease.checkpoint(true).await?, ghast_ext::Resume::Regained);
            drop(lease);
            Ok(())
        }
    })
    .yield_limit(30)
    .plugin(Other::new(Priority::HIGH, move |bot| {
        let log = l2.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            wait_go(&mut go, 1).await;
            let asked = bot.tick();
            let lease = bot.acquire(Control::HANDS | Control::WINDOW).await?;
            log.push(&bot, format!("plugin granted after {}", bot.tick() - asked));
            bot.wait_ticks(3).await;
            drop(lease);
            log.push(&bot, "plugin done");
            Ok(())
        }
    }));
    let setup = Setup::flat().item(20, "diamond_pickaxe", 1);
    fake::run::<P18>(setup, &mut ext, 30).await;
    ok(&ext);
    let l = log.get();
    let granted = l
        .iter()
        .find(|x| x.1.starts_with("plugin granted"))
        .unwrap_or_else(|| panic!("{l:?}"));
    let waited: u64 = granted.1.split(' ').nth(3).unwrap().parse().unwrap();
    assert!(
        waited < 5,
        "yielded at the helper's point, not by force: {l:?}"
    );
    assert!(log.at("plugin done") <= log.at("main equipped"), "{l:?}");
}

/// reel_in: the bobber goes away while another owner holds the hands: no click follows (it
/// would cast a new line).
#[tokio::test]
async fn reel_in_does_not_cast_when_the_bobber_went_away() {
    let mut ext = Ext::new(move |bot| async move {
        bot.equip("fishing_rod").await?;
        bot.cast().await?;
        bot.emit(Go(1));
        bot.wait_ticks(3).await;
        assert_eq!(bot.reel_in().await, Err(Error::NoBobber));
        bot.wait_ticks(5).await;
        assert!(bot.bobber().await?.is_none());
        Ok(())
    })
    .interests(ghast_client::Interests::ENTITIES)
    .plugin(Other::new(Priority::HIGH, move |bot| async move {
        let mut go = bot.subscribe::<Go>();
        wait_go(&mut go, 1).await;
        let hands = bot.acquire(Control::HANDS).await?;
        bot.wait_until(|ctx| ctx.fishing().is_none()).await?;
        drop(hands);
        Ok(())
    }));
    let mut setup = Setup::flat().item(36, "fishing_rod", 1);
    setup.catches = vec![fake::Catch::Lost(1500)];
    let (_, wire) = fake::run::<P18>(setup, &mut ext, 40).await;
    ok(&ext);
    assert!(wire.reeled.is_empty(), "{:?}", wire.reeled);
}
