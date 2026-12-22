//! Plugins and control leases against the in-process 1.8 fake server (`support`): real
//! login, real ticks, real packets.

mod support;

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use ghast_client::{Controls, GameVersion, Interests, SessionEnd, TickView};
use ghast_ext::{
    Bot, Changes, Control, Error, Event, Ext, Installed, Notify, Plugin, Priority, Resume, WhenDone,
};
use support::Setup;

type Run =
    Box<dyn Fn(Bot) -> Pin<Box<dyn Future<Output = Result<(), Error>> + Send>> + Send + Sync>;

/// A shared, ordered log of what happened.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<String>>>);

impl Log {
    fn push(&self, s: impl Into<String>) {
        self.0.lock().unwrap().push(s.into());
    }
    fn get(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
    fn index(&self, s: &str) -> usize {
        let l = self.get();
        l.iter()
            .position(|x| x == s)
            .unwrap_or_else(|| panic!("{s:?} not in {l:?}"))
    }
}

macro_rules! fn_plugin {
    ($name:ident) => {
        /// A plugin made of a closure (one type per test role).
        struct $name {
            prio: Priority,
            run: Run,
        }

        impl $name {
            fn new<F, Fut>(prio: Priority, f: F) -> Self
            where
                F: Fn(Bot) -> Fut + Send + Sync + 'static,
                Fut: Future<Output = Result<(), Error>> + Send + 'static,
            {
                $name {
                    prio,
                    run: Box::new(move |bot| Box::pin(f(bot))),
                }
            }
        }

        impl Plugin for $name {
            fn name(&self) -> &str {
                stringify!($name)
            }
            fn priority(&self) -> Priority {
                self.prio
            }
            async fn run(self: Arc<Self>, bot: Bot) -> Result<(), Error> {
                (self.run)(bot).await
            }
        }
    };
}

fn_plugin!(PluginA);
fn_plugin!(PluginB);

fn ok(ext: &Ext) {
    match ext.result() {
        Some(Ok(())) => {}
        other => panic!("main task: {other:?}"),
    }
}

/// Signals between tasks: a typed event.
#[derive(Clone, Debug, PartialEq)]
struct Go(u32);

#[tokio::test]
async fn single_owner_costs_no_tick() {
    let mut ext = Ext::new(|bot| async move {
        let t = bot.tick();
        let outer = bot.acquire(Control::MOVE | Control::LOOK).await?;
        let inner = bot.acquire(Control::LOOK | Control::HANDS).await?;
        inner.with(|ctx| ctx.set_aim(10.0, 0.0)).await?;
        assert_eq!(inner.checkpoint(true).await?, Resume::Kept);
        drop(inner);
        outer.with(|ctx| ctx.set_aim(20.0, 0.0)).await?;
        drop(outer);
        let again = bot.acquire(Control::ALL).await?;
        assert!(again.is_held());
        assert_eq!(bot.tick(), t, "leases of one owner cost no tick");
        Ok(())
    });
    support::run(Setup::flat(), &mut ext, 20).await;
    ok(&ext);
}

#[tokio::test]
async fn two_owners_want_look_the_second_waits() {
    let log = Log::default();
    let (l1, l2) = (log.clone(), log.clone());
    let mut ext = Ext::new(move |bot| {
        let log = l1.clone();
        async move {
            let lease = bot.acquire(Control::LOOK).await?;
            log.push("main has LOOK");
            bot.emit(Go(1));
            for _ in 0..5 {
                lease.with(|ctx| ctx.set_aim(90.0, 0.0)).await?;
                bot.next_tick().await;
            }
            log.push("main releases");
            drop(lease);
            bot.wait_ticks(25).await;
            Ok(())
        }
    })
    .plugin(PluginA::new(Priority::NORMAL, move |bot| {
        let log = l2.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            go.recv().await;
            log.push("plugin asks");
            let lease = bot.acquire(Control::LOOK).await?;
            log.push("plugin has LOOK");
            for _ in 0..20 {
                lease.with(|ctx| ctx.set_aim(-90.0, 0.0)).await?;
                bot.next_tick().await;
            }
            Ok(())
        }
    }));
    let (_, wire) = support::run(Setup::flat(), &mut ext, 20).await;
    ok(&ext);
    assert!(log.index("plugin asks") < log.index("main releases"));
    assert!(log.index("main releases") < log.index("plugin has LOOK"));
    assert!((wire.look.0 + 90.0).abs() < 1.0, "{:?}", wire.look);
}

#[tokio::test]
async fn higher_priority_interrupts_and_the_lower_one_goes_on() {
    let log = Log::default();
    let (l1, l2) = (log.clone(), log.clone());
    let mut ext = Ext::new(move |bot| {
        let log = l1.clone();
        async move {
            let lease = bot.acquire(Control::MOVE | Control::LOOK).await?;
            let mut done = 0;
            while done < 30 {
                match lease.checkpoint(true).await? {
                    Resume::Kept => {}
                    Resume::Regained => log.push(format!("main regained at {done}")),
                }
                let r = lease
                    .with(|ctx| {
                        ctx.set_aim(0.0, 0.0);
                        ctx.set_controls(Controls {
                            forward: true,
                            ..Controls::NONE
                        });
                    })
                    .await;
                match r {
                    Ok(()) => done += 1,
                    Err(Error::ControlLost) => log.push("main refused"),
                    Err(e) => return Err(e),
                }
                if done == 5 {
                    bot.emit(Go(5));
                }
                bot.next_tick().await;
            }
            log.push("main done");
            Ok(())
        }
    })
    .plugin(PluginA::new(Priority::HIGH, move |bot| {
        let log = l2.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            go.recv().await;
            let lease = bot.acquire(Control::LOOK).await?;
            // the hand-over released the keys of the moved controls
            let keys = lease.with(|ctx| ctx.controls()).await?;
            log.push(format!("plugin has LOOK, keys {}", keys == Controls::NONE));
            for _ in 0..4 {
                lease.with(|ctx| ctx.set_aim(180.0, 0.0)).await?;
                bot.next_tick().await;
            }
            log.push("plugin done");
            Ok(())
        }
    }));
    support::run(Setup::flat(), &mut ext, 20).await;
    ok(&ext);
    let l = log.get();
    assert!(
        l.contains(&"plugin has LOOK, keys true".to_owned()),
        "{l:?}"
    );
    let regained = l.iter().filter(|x| x.starts_with("main regained")).count();
    assert_eq!(regained, 1, "{l:?}");
    assert!(
        log.index("plugin done") < log.index("main regained at 5"),
        "{l:?}"
    );
    assert!(log.index("main regained at 5") < log.index("main done"));
}

#[tokio::test]
async fn forced_take_after_the_limit() {
    let log = Log::default();
    let (l1, l2) = (log.clone(), log.clone());
    let mut ext = Ext::new(move |bot| {
        let log = l1.clone();
        async move {
            let lease = bot.acquire(Control::LOOK).await?;
            bot.emit(Go(0));
            // never safe: the controls go by force
            loop {
                match lease.with(|ctx| ctx.set_aim(45.0, 0.0)).await {
                    Ok(()) => {}
                    Err(Error::ControlLost) => {
                        log.push(format!("main lost at {}", bot.tick()));
                        break;
                    }
                    Err(e) => return Err(e),
                }
                assert_eq!(lease.checkpoint(false).await?, Resume::Kept);
                bot.next_tick().await;
            }
            assert!(!lease.is_held());
            // waits until the plugin is done
            assert_eq!(lease.checkpoint(false).await?, Resume::Regained);
            log.push("main regained");
            assert!(lease.is_held());
            Ok(())
        }
    })
    .yield_limit(5)
    .plugin(PluginA::new(Priority::URGENT, move |bot| {
        let log = l2.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            go.recv().await;
            let t = bot.tick();
            let lease = bot.acquire(Control::LOOK).await?;
            log.push(format!("plugin waited {}", bot.tick() - t));
            bot.wait_ticks(3).await;
            drop(lease);
            Ok(())
        }
    }));
    support::run(Setup::flat(), &mut ext, 20).await;
    ok(&ext);
    let l = log.get();
    let waited = l
        .iter()
        .find_map(|x| x.strip_prefix("plugin waited "))
        .and_then(|n| n.parse::<u64>().ok())
        .unwrap_or_else(|| panic!("{l:?}"));
    assert!((5..=7).contains(&waited), "{l:?}");
    assert!(l.iter().any(|x| x.starts_with("main lost")), "{l:?}");
    assert!(l.contains(&"main regained".to_owned()), "{l:?}");
}

#[tokio::test]
async fn panicking_and_failing_plugins_release_their_leases() {
    let log = Log::default();
    let l1 = log.clone();
    let mut ext = Ext::new(move |bot| {
        let log = l1.clone();
        async move {
            bot.wait_ticks(2).await;
            let t = bot.tick();
            let hands = bot.acquire(Control::HANDS).await?;
            log.push(format!("main HANDS after {}", bot.tick() - t));
            let t = bot.tick();
            let window = bot.acquire(Control::WINDOW).await?;
            log.push(format!("main WINDOW after {}", bot.tick() - t));
            drop((hands, window));
            Ok(())
        }
    })
    .plugin(PluginA::new(Priority::NORMAL, |bot| async move {
        let lease = bot.acquire(Control::HANDS).await?;
        // a spawned task of the plugin holds a lease too: it goes with the plugin
        let b = bot.clone();
        let _sub = bot.spawn(async move {
            let _w = b.acquire(Control::MOVE).await;
            std::future::pending::<()>().await;
        });
        bot.wait_ticks(5).await;
        lease
            .with(|ctx| {
                ctx.set_buttons(ghast_client::Buttons {
                    left: false,
                    right: true,
                })
            })
            .await?;
        panic!("plugin A fails");
    }))
    .plugin(PluginB::new(Priority::NORMAL, |bot| async move {
        let _lease = bot.acquire(Control::WINDOW).await?;
        bot.wait_ticks(8).await;
        Err(Error::NoWindow)
    }));
    support::run(Setup::flat(), &mut ext, 20).await;
    ok(&ext);
    let l = log.get();
    let after = |p: &str| -> u64 {
        l.iter()
            .find_map(|x| x.strip_prefix(p))
            .and_then(|n| n.parse().ok())
            .unwrap_or_else(|| panic!("{l:?}"))
    };
    assert!((2..=5).contains(&after("main HANDS after ")), "{l:?}");
    assert!(after("main WINDOW after ") >= 1, "{l:?}");
}

#[tokio::test]
async fn waiters_end_on_teleport_death_and_session_end() {
    let out: Arc<Mutex<Vec<Result<(), Error>>>> = Arc::default();
    let o = out.clone();
    let mut ext = Ext::new(|bot| async move {
        let lease = bot.acquire(Control::LOOK).await?;
        bot.emit(Go(1));
        bot.wait_ticks(5).await;
        bot.chat("/tp");
        bot.wait_ticks(10).await;
        bot.emit(Go(2));
        bot.wait_ticks(5).await;
        bot.chat("/die");
        bot.wait_ticks(10).await;
        drop(lease);
        Ok(())
    })
    .plugin(PluginA::new(Priority::NORMAL, move |bot| {
        let out = o.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            go.recv().await;
            let r = bot.acquire(Control::LOOK).await.map(drop);
            out.lock().unwrap().push(r);
            go.recv().await;
            let r = bot.acquire(Control::LOOK).await.map(drop);
            out.lock().unwrap().push(r);
            Ok(())
        }
    }));
    support::run(Setup::flat(), &mut ext, 20).await;
    ok(&ext);
    let r = out.lock().unwrap().clone();
    assert_eq!(r, vec![Err(Error::Teleported), Err(Error::Died)]);
}

#[tokio::test]
async fn session_end_ends_a_foreign_waiter() {
    let out: Arc<Mutex<Option<Result<(), Error>>>> = Arc::default();
    let o = out.clone();
    let mut ext = Ext::new(|bot| async move {
        // a task of the main owner holds LOOK until the session ends
        let b = bot.clone();
        let _holder = bot.spawn(async move {
            let _lease = b.acquire(Control::LOOK).await;
            b.emit(Go(1));
            std::future::pending::<()>().await;
        });
        bot.wait_ticks(10).await;
        Ok(())
    })
    .plugin(PluginA::new(Priority::NORMAL, move |bot| {
        let out = o.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            go.recv().await;
            let b = bot.clone();
            tokio::spawn(async move {
                let r = b.acquire(Control::LOOK).await.map(drop);
                *out.lock().unwrap() = Some(r);
            });
            Ok(())
        }
    }));
    support::run(Setup::flat(), &mut ext, 20).await;
    ok(&ext);
    for _ in 0..50 {
        if out.lock().unwrap().is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(*out.lock().unwrap(), Some(Err(Error::Disconnected)));
}

#[tokio::test]
async fn hold_and_wait_in_both_directions_finishes() {
    let mut ext = Ext::new(|bot| async move {
        let mv = bot.acquire(Control::MOVE).await?;
        bot.emit(Go(1));
        bot.wait_ticks(3).await;
        let look = bot.acquire(Control::LOOK).await?;
        look.with(|ctx| ctx.set_aim(10.0, 0.0)).await?;
        drop((mv, look));
        bot.wait_ticks(10).await;
        Ok(())
    })
    .when_done(WhenDone::Disconnect)
    .plugin(PluginA::new(Priority::NORMAL, |bot| async move {
        let mut go = bot.subscribe::<Go>();
        go.recv().await;
        let look = bot.acquire(Control::LOOK).await?;
        bot.wait_ticks(3).await;
        let mv = bot.acquire(Control::MOVE).await?;
        drop((look, mv));
        bot.emit(Go(2));
        Ok(())
    }));
    support::run(Setup::flat(), &mut ext, 20).await;
    ok(&ext);
}

#[tokio::test]
async fn reconnect_starts_the_plugins_again() {
    let runs = Arc::new(AtomicU32::new(0));
    let r = runs.clone();
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(3).await;
        Ok(())
    })
    .plugin(PluginA::new(Priority::NORMAL, move |bot| {
        let r = r.clone();
        async move {
            r.fetch_add(1, Ordering::SeqCst);
            // leases work in each session
            let l = bot.acquire(Control::LOOK).await?;
            l.with(|_| ()).await?;
            std::future::pending::<()>().await;
            Ok(())
        }
    }));
    support::run(Setup::flat(), &mut ext, 20).await;
    ok(&ext);
    support::run(Setup::flat(), &mut ext, 20).await;
    ok(&ext);
    assert_eq!(runs.load(Ordering::SeqCst), 2);
}

/// Two tasks wait at a checkpoint of the same lease (it yielded): both are woken once the
/// controls are back.
#[tokio::test]
async fn two_checkpoints_of_one_lease_both_resume() {
    let mut ext = Ext::new(|bot| async move {
        let lease = Arc::new(bot.acquire(Control::LOOK).await?);
        bot.emit(Go(1));
        bot.next_tick().await;
        let l2 = lease.clone();
        let other = bot.spawn(async move { l2.checkpoint(true).await });
        let mine = lease.checkpoint(true).await?;
        // (the loss is acknowledged once: the other one may find the lease kept)
        let theirs = bot.timeout(10, other).await???;
        assert_eq!(mine, Resume::Regained);
        assert!(lease.is_held(), "{theirs:?}");
        Ok(())
    })
    .plugin(PluginA::new(Priority::HIGH, |bot| async move {
        let mut go = bot.subscribe::<Go>();
        go.recv().await;
        let lease = bot.acquire(Control::LOOK).await?;
        bot.wait_ticks(3).await;
        drop(lease);
        Ok(())
    }));
    support::run(Setup::flat(), &mut ext, 20).await;
    ok(&ext);
}

/// A subscription kept past its session collects nothing in the next one (it answers `None`
/// and is no longer known to the bot).
#[tokio::test]
async fn a_subscription_of_an_ended_session_collects_nothing() {
    let kept: Arc<Mutex<Option<ghast_ext::Subscription<Go>>>> = Arc::default();
    let k = kept.clone();
    let mut ext = Ext::new(move |bot| {
        let k = k.clone();
        async move {
            let first = k.lock().unwrap().is_none();
            if first {
                *k.lock().unwrap() = Some(bot.subscribe::<Go>());
            } else {
                for i in 0..3 {
                    bot.emit(Go(i));
                }
            }
            bot.wait_ticks(2).await;
            Ok(())
        }
    });
    support::run(Setup::flat(), &mut ext, 20).await;
    ok(&ext);
    support::run(Setup::flat(), &mut ext, 20).await;
    ok(&ext);
    let mut sub = kept.lock().unwrap().take().expect("kept");
    assert_eq!(sub.try_next(), None);
    let next = poll_once(sub.recv());
    assert_eq!(next, Some(None), "it answers None at once");
}

/// Polls `f` once with a no-op waker.
fn poll_once<F: Future>(f: F) -> Option<F::Output> {
    let mut f = std::pin::pin!(f);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    match f.as_mut().poll(&mut cx) {
        std::task::Poll::Ready(v) => Some(v),
        std::task::Poll::Pending => None,
    }
}

/// Needs [`PluginA`].
struct NeedsA;

impl Plugin for NeedsA {
    fn name(&self) -> &str {
        "needs-a"
    }
    fn check(&self, installed: &Installed<'_>) -> Result<(), ghast_ext::CheckError> {
        installed.require::<PluginA>()
    }
}

#[tokio::test]
async fn missing_dependency_ends_the_session_before_main() {
    let ran = Arc::new(AtomicU32::new(0));
    let r = ran.clone();
    let mut ext = Ext::new(move |_bot| {
        r.fetch_add(1, Ordering::SeqCst);
        async { Ok(()) }
    })
    .plugin(NeedsA);
    let e = ext.check_plugins().unwrap_err();
    assert!(
        matches!(&e, Error::Plugin(m) if m.contains("PluginA")),
        "{e}"
    );
    let (end, _) = support::run(Setup::flat(), &mut ext, 20).await;
    assert!(matches!(end, SessionEnd::Quit(_)), "{end:?}");
    assert_eq!(ran.load(Ordering::SeqCst), 0, "main never runs");
    assert!(matches!(ext.result(), Some(Err(Error::Plugin(_)))));

    // with the dependency installed it runs; twice the same plugin is refused
    let ok_ext = Ext::new(|_bot| async { Ok(()) })
        .plugin(NeedsA)
        .plugin(PluginA::new(Priority::NORMAL, |_| async { Ok(()) }));
    assert!(ok_ext.check_plugins().is_ok());
    let twice = Ext::new(|_bot| async { Ok(()) })
        .plugin(PluginB::new(Priority::NORMAL, |_| async { Ok(()) }))
        .plugin(PluginB::new(Priority::NORMAL, |_| async { Ok(()) }));
    assert!(matches!(twice.check_plugins(), Err(Error::Plugin(m)) if m.contains("twice")));
}

/// An observer: interests, raw packets, after_tick, a service method.
#[derive(Default)]
struct Observer {
    ticks: AtomicU32,
    stops: AtomicU32,
}

impl Observer {
    fn ticks(&self) -> u32 {
        self.ticks.load(Ordering::SeqCst)
    }
}

impl Plugin for Observer {
    fn name(&self) -> &str {
        "observer"
    }
    fn interests(&self) -> Interests {
        Interests::ENTITIES
    }
    fn raw_packets(&self, version: GameVersion) -> std::borrow::Cow<'static, [i32]> {
        // 1.8 clientbound chat
        if version == GameVersion::V1_8_9 {
            std::borrow::Cow::Borrowed(&[0x02])
        } else {
            std::borrow::Cow::Borrowed(&[])
        }
    }
    fn after_tick(&self, view: &TickView<'_>) {
        let _ = view.tick();
        self.ticks.fetch_add(1, Ordering::SeqCst);
    }
    fn stop(&self, _reason: &str) {
        self.stops.fetch_add(1, Ordering::SeqCst);
    }
}

#[tokio::test]
async fn observer_hooks_interests_and_lookup() {
    let mut ext = Ext::new(|bot| async move {
        let mut events = bot.events();
        bot.wait_ticks(3).await;
        let obs = bot.get::<Observer>().expect("installed");
        assert!(obs.ticks() >= 2, "{}", obs.ticks());
        assert!(bot.get::<PluginA>().is_none());
        // the plugin's interests reach the client: entity tracking is on
        assert!(bot.with(|ctx| ctx.entities().is_some()).await?);
        // and its raw packet ids: the chat echo arrives raw as well
        bot.chat("hello");
        let raw = bot
            .timeout(40, async {
                while let Some(e) = events.recv().await {
                    if matches!(e, Event::Raw(_)) {
                        return true;
                    }
                }
                false
            })
            .await?;
        assert!(raw);
        Ok(())
    })
    .plugin(Observer::default());
    support::run(Setup::flat(), &mut ext, 20).await;
    ok(&ext);
}

#[tokio::test]
async fn typed_events_arrive_in_order() {
    let got: Arc<Mutex<Vec<u32>>> = Arc::default();
    let g = got.clone();
    let mut ext = Ext::new(|bot| async move {
        bot.next_tick().await;
        for i in 0..5 {
            bot.emit(Go(i));
        }
        bot.emit("other type");
        bot.wait_ticks(3).await;
        Ok(())
    })
    .plugin(PluginA::new(Priority::NORMAL, move |bot| {
        let got = g.clone();
        async move {
            let mut go = bot.subscribe::<Go>();
            while let Some(Go(i)) = go.recv().await {
                got.lock().unwrap().push(i);
            }
            Ok(())
        }
    }));
    support::run(Setup::flat(), &mut ext, 20).await;
    ok(&ext);
    assert_eq!(*got.lock().unwrap(), vec![0, 1, 2, 3, 4]);
}

/// A plugin whose service method wakes its own task through a [`Notify`], and whose task
/// watches a few changes.
#[derive(Default)]
struct Woken {
    wake: Notify,
    seen: Mutex<Vec<(u64, Changes)>>,
}

impl Woken {
    fn poke(&self) {
        self.wake.notify();
    }
}

impl Plugin for Woken {
    fn name(&self) -> &str {
        "woken"
    }
    async fn run(self: Arc<Self>, bot: Bot) -> Result<(), Error> {
        bot.watch(&self.wake, Changes::TELEPORT | Changes::HELD_SLOT);
        loop {
            let why = self.wake.wait(&bot, Some(30)).await?;
            self.seen.lock().unwrap().push((bot.tick(), why));
            bot.emit(Go(100));
        }
    }
}

/// A service method wakes the plugin's task from another thread at once (also when it
/// was called before the task waited), watched changes wake it in the tick they are seen,
/// and the tick limit wakes it with nothing raised.
#[tokio::test]
async fn notify_and_watched_changes_wake_a_plugin() {
    let mut ext = Ext::new(|bot| async move {
        let w = bot.get::<Woken>().expect("installed");
        let mut seen = bot.subscribe::<Go>();
        // the first wait ends by its limit (30 ticks)
        seen.recv().await;
        // from another thread
        let w2 = w.clone();
        std::thread::spawn(move || w2.poke()).join().unwrap();
        let t = bot.tick();
        seen.recv().await;
        assert!(bot.tick() <= t + 1, "woken late: {} vs {t}", bot.tick());
        bot.select_slot(4);
        seen.recv().await;
        bot.chat("/tp");
        seen.recv().await;
        // both in one tick: nothing is lost
        w.poke();
        bot.select_slot(2);
        bot.wait_ticks(3).await;
        seen.recv().await;
        let l = w.seen.lock().unwrap().clone();
        let kinds: Vec<Changes> = l.iter().map(|x| x.1).collect();
        assert_eq!(kinds[0], Changes::NONE, "{l:?}");
        // the task first ran in tick 1
        assert_eq!(l[0].0, 31, "{l:?}");
        assert_eq!(kinds[1], Changes::NOTIFIED, "{l:?}");
        assert_eq!(kinds[2], Changes::HELD_SLOT, "{l:?}");
        assert_eq!(kinds[3], Changes::TELEPORT, "{l:?}");
        assert!(
            kinds[4].contains(Changes::NOTIFIED)
                && kinds.iter().skip(4).any(|k| k.contains(Changes::HELD_SLOT)),
            "{l:?}"
        );
        Ok(())
    })
    .plugin(Woken::default());
    support::run(Setup::flat(), &mut ext, 20).await;
    ok(&ext);
}

/// A wait without a limit ends with the session (also on a foreign executor), and a new
/// session starts without watches.
#[tokio::test]
async fn a_wait_without_limit_ends_with_the_session() {
    let out: Arc<Mutex<Option<Result<Changes, Error>>>> = Arc::default();
    let o = out.clone();
    let mut ext = Ext::new(move |bot| {
        let o = o.clone();
        async move {
            let n = Notify::new();
            let b = bot.clone();
            tokio::spawn(async move {
                let why = n.wait(&b, None).await;
                *o.lock().unwrap() = Some(why);
            });
            bot.wait_ticks(5).await;
            Ok(())
        }
    });
    support::run(Setup::flat(), &mut ext, 20).await;
    ok(&ext);
    for _ in 0..50 {
        if out.lock().unwrap().is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(*out.lock().unwrap(), Some(Err(Error::Disconnected)));
}

/// The natural loop around a wait with a limit ("go on when only the ticks passed"), polled
/// by a tokio task, ends with the session instead of spinning: the wait fails with
/// `Disconnected` (at once once the session has ended, also with changes raised), and only
/// the ticks passing give `Ok(Changes::NONE)`.
#[tokio::test]
async fn a_waiting_loop_on_another_executor_ends_with_the_session() {
    /// The loop a plugin writes: go on when only the ticks passed, `?` on the end.
    async fn wait_loop(n: &Notify, bot: &Bot, timeouts: &mut u32) -> Result<(), Error> {
        loop {
            if n.wait(bot, Some(2)).await?.is_empty() {
                *timeouts += 1;
            }
        }
    }
    type Out = (u32, Result<(), Error>, Result<Changes, Error>);
    let out: Arc<Mutex<Option<Out>>> = Arc::default();
    let o = out.clone();
    let mut ext = Ext::new(move |bot| {
        let o = o.clone();
        async move {
            let n = Notify::new();
            let b = bot.clone();
            tokio::spawn(async move {
                let mut timeouts = 0u32;
                let r = wait_loop(&n, &b, &mut timeouts).await;
                // raised after the end: the wait still fails at once
                n.notify();
                let again = n.wait(&b, Some(2)).await;
                *o.lock().unwrap() = Some((timeouts, r, again));
            });
            bot.wait_ticks(10).await;
            Ok(())
        }
    });
    support::run(Setup::flat(), &mut ext, 20).await;
    ok(&ext);
    for _ in 0..50 {
        if out.lock().unwrap().is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let got = out.lock().unwrap().take();
    let (timeouts, r, again) = got.expect("the loop ended");
    assert_eq!(r, Err(Error::Disconnected));
    assert_eq!(again, Err(Error::Disconnected));
    // the limit (2 ticks) passed a few times in the main task's 10 ticks
    assert!((1..=10).contains(&timeouts), "{timeouts} timeouts");
}

/// A plugin task that ends with `Error::Disconnected` ended normally: its spawned tasks go on,
/// like after `Ok(())`. A task that fails with another error is stopped with its tasks.
#[tokio::test]
async fn a_plugin_ending_with_disconnected_has_not_failed() {
    let ticks_a: Arc<AtomicU32> = Arc::default();
    let ticks_b: Arc<AtomicU32> = Arc::default();
    let (a, b) = (ticks_a.clone(), ticks_b.clone());
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(15).await;
        Ok(())
    })
    .plugin(PluginA::new(Priority::NORMAL, move |bot| {
        let a = a.clone();
        async move {
            let b2 = bot.clone();
            let _t = bot.spawn(async move {
                loop {
                    b2.next_tick().await;
                    a.fetch_add(1, Ordering::Relaxed);
                }
            });
            bot.wait_ticks(2).await;
            Err(Error::Disconnected)
        }
    }))
    .plugin(PluginB::new(Priority::NORMAL, move |bot| {
        let b = b.clone();
        async move {
            let b2 = bot.clone();
            let _t = bot.spawn(async move {
                loop {
                    b2.next_tick().await;
                    b.fetch_add(1, Ordering::Relaxed);
                }
            });
            bot.wait_ticks(2).await;
            Err(Error::NoWindow)
        }
    }));
    support::run(Setup::flat(), &mut ext, 20).await;
    ok(&ext);
    let (a, b) = (
        ticks_a.load(Ordering::Relaxed),
        ticks_b.load(Ordering::Relaxed),
    );
    assert!(a >= 10, "the normally ended plugin's task ran {a} ticks");
    assert!(b <= 3, "the failed plugin's task ran {b} ticks");
}

/// A plugin that fails leaves nothing behind: the keys it pressed without a lease go up, and
/// the container it opened is closed.
#[tokio::test]
async fn a_failed_plugins_keys_and_container_go() {
    let mut ext = Ext::new(|bot| async move {
        bot.wait_until(|ctx| ctx.inventory().window().is_some())
            .await?;
        bot.wait_until(|ctx| ctx.controls().sneak).await?;
        bot.emit(Go(1));
        bot.wait_ticks(6).await;
        let (controls, window) = bot
            .with(|ctx| (ctx.controls(), ctx.inventory().window().is_some()))
            .await?;
        assert_eq!((controls, window), (Controls::NONE, false));
        bot.right_click().await?;
        Ok(())
    })
    .plugin(PluginA::new(Priority::NORMAL, |bot| async move {
        let mut go = bot.subscribe::<Go>();
        bot.wait_ticks(3).await;
        bot.open_container(ghast_client::BlockPos::new(8, 64, 10))
            .await?;
        bot.set_controls(Controls {
            sneak: true,
            ..Controls::NONE
        });
        go.recv().await;
        Err(Error::CannotUse)
    }));
    let mut setup = Setup::flat().block([8, 64, 10], support::CHEST);
    setup.chest = Some(([8, 64, 10], Vec::new()));
    support::run(setup, &mut ext, 20).await;
    ok(&ext);
}
