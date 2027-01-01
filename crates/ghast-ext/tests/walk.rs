//! `Bot::walk` against the in-process fake server (`fake`), on 1.8.9 and 26.1: another task sees
//! the path a walk really follows, how far it is, and nothing once the walk is over, however it
//! ended.
#![cfg(all(feature = "pathfinder", feature = "v1_8", feature = "v26_1"))]

mod fake;

use std::sync::{Arc, Mutex};

use fake::{Proto, Setup};
use ghast_client::{BlockPos, Controls, Interests};
use ghast_ext::pathfinder::{Budget, Config, DigCost, FollowConfig, Follower, Goal, Pathfinder};
use ghast_ext::{Bot, Error, Ext, Walk};

fn ok(ext: &Ext) {
    match ext.result() {
        Some(Ok(())) => {}
        other => panic!("main task: {other:?}"),
    }
}

/// A wall at x = 12 (z 0..=14, two high) between the player and (16, 64, 8).
fn walled() -> Setup {
    let mut setup = Setup::flat();
    for z in 0..=14 {
        for y in 64..=65 {
            setup.blocks.insert([12, y, z], "stone");
        }
    }
    setup
}

const BEHIND: Goal = Goal::Block([16, 64, 8]);
const FAR: Goal = Goal::Block([28, 64, 20]);

fn follower(cfg: Config, budget: usize) -> Follower {
    let follow = FollowConfig::default().with_budget(Budget::nodes(budget));
    Follower::new(Pathfinder::new(cfg), follow)
}

/// The walk in a tick, and where the bot was.
type Tick = (Option<Walk>, [f64; 3]);

/// What a task that looks in every tick saw.
#[derive(Clone, Default)]
struct Seen(Arc<Mutex<Vec<Tick>>>);

impl Seen {
    /// Looks from now on.
    fn watch(&self, bot: &Bot) {
        let (all, b) = (self.0.clone(), bot.clone());
        let _look = bot.spawn(async move {
            loop {
                let p = b.pose().pos;
                all.lock().unwrap().push((b.walk(), [p.x, p.y, p.z]));
                b.next_tick().await;
            }
        });
    }

    fn all(&self) -> Vec<Tick> {
        self.0.lock().unwrap().clone()
    }

    fn walks(&self) -> Vec<Walk> {
        self.all().into_iter().filter_map(|s| s.0).collect()
    }

    /// The paths (not the times without one), each at its last look.
    fn paths(&self) -> Vec<Walk> {
        let mut out: Vec<Walk> = Vec::new();
        for w in self.walks() {
            if out.last().is_some_and(|l| l.revision() == w.revision()) {
                out.pop();
            }
            out.push(w);
        }
        out.retain(|w| !w.points().is_empty());
        out
    }

    /// What holds for every walk.
    fn check(&self) {
        let all = self.all();
        for (w, at) in &all {
            let Some(w) = w else { continue };
            assert!(w.done() <= w.points().len(), "{w:?}");
            assert_eq!(w.done() == 0, w.points().is_empty(), "{w:?}");
            if w.done() > 0 {
                // the last point it reached is where the bot is, or was a moment ago
                let p = w.points()[w.done() - 1];
                let off = (p[0] - at[0]).hypot(p[2] - at[2]);
                assert!(off < 2.0, "{at:?} {w:?}");
            }
        }
        for pair in self.walks().windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            if a.revision() == b.revision() {
                // the very same points: they were not made again
                assert_eq!(a.points().as_ptr(), b.points().as_ptr());
                assert!(b.done() >= a.done(), "{a:?} {b:?}");
            }
        }
    }
}

/// A `goto` around a wall, then another right after it: the whole path from the bot to the goal,
/// step by step.
async fn a_walk_is_seen<P: Proto>() {
    let seen = Seen::default();
    let s = seen.clone();
    let mut ext = Ext::new(move |bot| {
        let s = s.clone();
        async move {
            assert!(bot.walk().is_none());
            s.watch(&bot);
            bot.goto_with(follower(Config::default(), 20_000), BEHIND)
                .await?;
            assert!(bot.walk().is_none(), "arrived");
            bot.goto(Goal::Xz { x: 20, z: 8 }).await?;
            assert!(bot.walk().is_none(), "arrived again");
            Ok(())
        }
    });
    fake::run::<P>(walled(), &mut ext, 40).await;
    ok(&ext);
    seen.check();
    let paths = seen.paths();
    let of = |goal: Goal| paths.iter().filter(move |w| *w.goal() == goal);
    let first = of(BEHIND).next().unwrap();
    assert_eq!(first.points()[0], [8.5, 64.0, 8.5]);
    assert_eq!(first.goal_blocks(), [[16, 64, 8]]);
    assert_eq!((first.entity(), first.is_paused()), (None, false));
    let last = of(BEHIND).next_back().unwrap();
    assert_eq!(last.points().last(), Some(&[16.5, 64.0, 8.5]));
    assert!(!last.is_partial());
    let around = last.points().iter().chain(first.points());
    assert!(around.into_iter().any(|p| p[2] > 14.0 || p[2] < 0.0));
    assert!(last.done() + 2 >= last.points().len(), "{last:?}");
    let second = of(Goal::Xz { x: 20, z: 8 }).next_back().unwrap();
    assert_eq!(second.goal_blocks(), [[20, 64, 8]], "at the path's end");
    assert_ne!(second.revision(), last.revision());
}

/// A plan of many ticks, walked while it is made, and a setback: other paths under other numbers.
async fn another_path_has_another_number<P: Proto>() {
    let seen = Seen::default();
    let s = seen.clone();
    let mut ext = Ext::new(move |bot| {
        let s = s.clone();
        async move {
            s.watch(&bot);
            let b = bot.clone();
            let going = bot.spawn(async move {
                let f = follower(Config::default(), 15);
                b.goto_with(f, BEHIND).await
            });
            bot.wait_until(|ctx| ctx.pose().pos.z > 12.0 || ctx.pose().pos.z < 4.0)
                .await?;
            bot.chat("/setback");
            going.await?
        }
    })
    .interrupt_on_teleport(false);
    fake::run::<P>(walled(), &mut ext, 40).await;
    ok(&ext);
    seen.check();
    let walks = seen.walks();
    assert!(walks.iter().any(Walk::is_planning));
    let paths = seen.paths();
    assert!(paths.len() >= 3, "{paths:?}");
    // the one after the setback begins where the bot was put
    assert!((paths.last().unwrap().points()[0][2] - 8.5).abs() > 2.0);
}

/// No path, a cancelled walk, one that ran out of time, a respawn, a death and the end of the
/// session: the walk goes at once.
async fn a_walk_that_ends_is_gone<P: Proto>() {
    let seen = Seen::default();
    let s = seen.clone();
    let mut ext = Ext::new(move |bot| {
        let s = s.clone();
        async move {
            assert_eq!(bot.goto(Goal::Block([12, 66, 8])).await, Err(Error::NoPath));
            assert!(bot.walk().is_none(), "no path");
            assert_eq!(bot.timeout(8, bot.goto(FAR)).await, Err(Error::Timeout));
            assert!(bot.walk().is_none(), "out of time");
            let walk = |bot: &Bot| {
                let b = bot.clone();
                bot.spawn(async move { b.goto(FAR).await })
            };
            let going = walk(&bot);
            bot.wait_ticks(8).await;
            assert!(bot.walk().is_some());
            going.abort();
            bot.wait_ticks(1).await;
            assert!(bot.walk().is_none(), "cancelled");

            s.watch(&bot);
            for end in ["/respawn", "/die"] {
                let going = walk(&bot);
                bot.wait_ticks(8).await;
                assert!(bot.walk().is_some());
                bot.chat(end);
                if end == "/die" {
                    bot.wait_until(|ctx| ctx.is_dead()).await?;
                } else {
                    bot.wait_until(|ctx| ctx.events().respawned).await?;
                }
                assert!(bot.walk().is_none(), "{end}");
                assert!(going.await?.is_err());
                assert!(bot.walk().is_none(), "{end}");
                bot.wait_ticks(10).await;
            }
            bot.respawn();
            Ok(())
        }
    })
    .interrupt_on_teleport(false);
    fake::run::<P>(walled(), &mut ext, 40).await;
    ok(&ext);
    seen.check();

    // a session that ends in the middle of a walk
    let mut ext = Ext::new(|bot| async move {
        let b = bot.clone();
        let _going = bot.spawn(async move { b.goto(FAR).await });
        bot.wait_ticks(8).await;
        assert!(bot.walk().is_some());
        Ok(())
    });
    let (bot, reader) = (ext.bot(), ext.bot().walk_reader());
    fake::run::<P>(walled(), &mut ext, 40).await;
    ok(&ext);
    assert!(bot.walk().is_none() && reader.walk().is_none());
}

/// `follow_path`: the entity's block is the goal, also while the bot stands within range (without a
/// path), and moves with it.
async fn a_chase_shows_its_target<P: Proto>() {
    let seen = Seen::default();
    let s = seen.clone();
    let start = [14.5, 64.0, 16.5];
    let mut ext = Ext::new(move |bot| {
        let s = s.clone();
        async move {
            bot.wait_ticks(5).await;
            s.watch(&bot);
            let b = bot.clone();
            let going = bot.spawn(async move { b.follow_path(77, 2.0).await });
            let there = |w: &Option<Walk>| w.as_ref().is_some_and(|w| w.points().is_empty());
            bot.wait_ticks(5).await;
            for _ in 0..200 {
                if there(&bot.walk()) {
                    break;
                }
                bot.next_tick().await;
            }
            // within range: it stands, and still has a target
            bot.wait_ticks(5).await;
            let w = bot.walk().expect("it follows on");
            assert_eq!((w.entity(), w.done()), (Some(77), 0));
            assert!(!w.is_planning() && !w.is_paused());
            assert_eq!(w.goal_blocks(), [[14, 64, 16]]);
            bot.chat("/go");
            bot.wait_ticks(80).await;
            bot.chat("/vanish");
            assert_eq!(going.await?, Err(Error::NoSuchEntity(77)));
            assert!(bot.walk().is_none());
            Ok(())
        }
    })
    .interests(Interests::ENTITIES);
    let mut setup = Setup::flat().mob(77, "zombie", start, 10);
    let route = (1..=50).map(|i| [14.5, 64.0, 16.5 - 0.2 * f64::from(i)]);
    setup.route = Some((77, route.collect()));
    fake::run::<P>(setup, &mut ext, 40).await;
    ok(&ext);
    seen.check();
    let walks = seen.walks();
    let to = |z: i32| walks.iter().any(|w| w.goal_blocks() == [[14, 64, z]]);
    assert!(to(16) && to(10) && to(6), "the goal goes with the entity");
    assert!(walks.iter().any(|w| w.done() > 1));
}

/// `follow_path` gave up for something other than the way (a window open for too long) while the
/// entity stands still: it tries again by itself once that is over.
async fn a_chase_goes_on_after_a_failure<P: Proto>() {
    let end = [14.5, 64.0, 16.5];
    let near = move |bot: &Bot| {
        let p = bot.pose().pos;
        (p.x - end[0]).hypot(p.z - end[2]) <= 3.0
    };
    let mut ext = Ext::new(move |bot| async move {
        bot.wait_ticks(5).await;
        bot.open_container(BlockPos::new(10, 64, 8)).await?;
        let follow = FollowConfig::default().with_max_busy_ticks(Some(5));
        let f = Follower::new(Pathfinder::new(Config::default()), follow);
        let b = bot.clone();
        let going = bot.spawn(async move { b.follow_path_with(f, 77, 2.0).await });
        bot.wait_ticks(20).await;
        assert!(!near(&bot) && !going.is_finished());
        bot.close_window().await?;
        for _ in 0..300 {
            if near(&bot) {
                return Ok(());
            }
            bot.next_tick().await;
        }
        panic!("it stands for ever at {:?}", bot.pose().pos);
    })
    .interests(Interests::ENTITIES);
    let mut setup = Setup::flat().mob(77, "zombie", end, 10);
    setup.blocks.insert([10, 64, 8], "chest");
    setup.chest = Some(([10, 64, 8], vec![(0, "bread", 10)]));
    fake::run::<P>(setup, &mut ext, 60).await;
    ok(&ext);
}

/// The only way, one block wide, cannot be walked for a while (the server sets the bot back in it,
/// as a crowd would hold it up), which bans it and ends in "no path": once it is free, the bot
/// goes on by itself.
async fn a_chase_through_a_passage_that_was_held_up<P: Proto>() {
    let end = [22.5, 64.0, 8.5];
    let mut ext = Ext::new(move |bot| async move {
        bot.wait_ticks(5).await;
        let b = bot.clone();
        let going = bot.spawn(async move { b.follow_path(77, 2.0).await });
        // Held up until the follower has given up: it stands for a second.
        let (mut stood, mut held) = (0, 0);
        while stood < 20 {
            let (pos, keys) = bot.with(|ctx| (ctx.pose().pos, ctx.controls())).await?;
            if pos.x > 12.0 {
                bot.chat("/setback old");
                (stood, held) = (0, held + 1);
                bot.wait_ticks(6).await;
                continue;
            }
            stood = if keys == Controls::NONE { stood + 1 } else { 0 };
            bot.next_tick().await;
        }
        assert!(held >= 2 && !going.is_finished(), "held up {held} times");
        for _ in 0..400 {
            if bot.pose().pos.x > end[0] - 3.0 {
                return Ok(());
            }
            bot.next_tick().await;
        }
        panic!("it stands for ever at {:?}", bot.pose().pos);
    })
    .interests(Interests::ENTITIES)
    .interrupt_on_teleport(false);
    let mut setup = Setup::flat().mob(77, "zombie", end, 10);
    for x in -16..32 {
        for z in [7, 9] {
            for y in 64..=66 {
                setup.blocks.insert([x, y, z], "stone");
            }
        }
    }
    fake::run::<P>(setup, &mut ext, 60).await;
    ok(&ext);
}

/// The blocks a path digs, until the bot is past them.
async fn digs_lie_ahead<P: Proto>() {
    let seen = Seen::default();
    let s = seen.clone();
    let mut ext = Ext::new(move |bot| {
        let s = s.clone();
        async move {
            s.watch(&bot);
            let cfg = Config::default().with_dig(Some(DigCost::default()));
            bot.goto_with(follower(cfg, 20_000), BEHIND).await
        }
    });
    let mut setup = Setup::flat();
    for z in -16..32 {
        for y in 64..=67 {
            setup.blocks.insert([12, y, z], "dirt");
        }
    }
    fake::run::<P>(setup, &mut ext, 60).await;
    ok(&ext);
    seen.check();
    let paths = seen.paths();
    assert_eq!(paths[0].places().count(), 0);
    let walks = seen.walks();
    let first = walks.iter().find(|w| w.done() > 0).unwrap();
    let digs: Vec<_> = first.digs().collect();
    assert_eq!(digs.len(), 2, "{first:?}");
    assert!(digs.iter().all(|b| b[0] == 12));
    assert_eq!(paths.last().unwrap().digs().count(), 0, "all behind it");
}

macro_rules! versions {
    ($($name:ident)*) => {
        mod v1_8 {
            $(#[tokio::test]
            async fn $name() {
                super::$name::<crate::fake::legacy::P18>().await;
            })*
        }
        mod v26_1 {
            $(#[tokio::test]
            async fn $name() {
                super::$name::<crate::fake::modern::P261>().await;
            })*
        }
    };
}

versions! {
    a_walk_is_seen
    another_path_has_another_number
    a_walk_that_ends_is_gone
    a_chase_shows_its_target
    a_chase_goes_on_after_a_failure
    a_chase_through_a_passage_that_was_held_up
    digs_lie_ahead
}

/// A plugin takes the controls and walks itself: the paused walk says so, the plugin's is the one
/// that is told, and a respawn hides what waits.
#[cfg(feature = "plugins")]
mod paused {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;
    use ghast_ext::{Plugin, Priority};

    struct Detour {
        respawn: bool,
        /// Its asserts held (a plugin that panics does not end the session).
        passed: Arc<AtomicBool>,
    }

    impl Plugin for Detour {
        fn name(&self) -> &str {
            "detour"
        }
        fn priority(&self) -> Priority {
            Priority::HIGH
        }
        async fn run(self: Arc<Self>, bot: Bot) -> Result<(), Error> {
            bot.wait_ticks(15).await;
            let lease = bot.acquire(ghast_ext::Control::ALL).await?;
            bot.wait_ticks(5).await;
            let w = bot.walk().expect("the main task's");
            assert!(w.is_paused() && w.points().is_empty() && !w.is_planning());
            assert_eq!(*w.goal(), BEHIND);
            if self.respawn {
                bot.chat("/respawn");
                bot.wait_until(|ctx| ctx.events().respawned).await?;
                assert!(bot.walk().is_none());
                bot.wait_ticks(5).await;
                assert!(bot.walk().is_none());
                self.passed.store(true, Ordering::Relaxed);
                return Ok(());
            }
            drop(lease);
            let home = Goal::Block([6, 64, 8]);
            let b = bot.clone();
            let to = home.clone();
            let going = bot.spawn(async move { b.goto(to).await });
            bot.wait_ticks(4).await;
            let w = bot.walk().expect("the plugin's");
            assert!(*w.goal() == home && !w.is_paused(), "{w:?}");
            self.passed.store(true, Ordering::Relaxed);
            going.await?
        }
    }

    async fn run<P: Proto>(respawn: bool) -> Seen {
        let seen = Seen::default();
        let s = seen.clone();
        let passed = Arc::new(AtomicBool::new(false));
        let mut ext = Ext::new(move |bot| {
            let s = s.clone();
            async move {
                s.watch(&bot);
                let r = bot
                    .goto_with(follower(Config::default(), 20_000), BEHIND)
                    .await;
                let want = if respawn {
                    Err(Error::Teleported)
                } else {
                    Ok(())
                };
                assert_eq!(r, want);
                assert!(bot.walk().is_none());
                Ok(())
            }
        })
        .interrupt_on_teleport(false)
        .plugin(Detour {
            respawn,
            passed: passed.clone(),
        });
        fake::run::<P>(walled(), &mut ext, 60).await;
        ok(&ext);
        assert!(passed.load(Ordering::Relaxed));
        seen.check();
        seen
    }

    async fn a_paused_walk_says_so<P: Proto>() {
        let seen = run::<P>(false).await;
        // the plugin's asserts ran: its walk was there, and after it the first went on
        let goals: Vec<_> = seen.paths().iter().map(|w| w.goal().clone()).collect();
        let other = goals.iter().position(|g| *g != BEHIND).expect("a detour");
        assert!(other > 0 && goals.last() == Some(&BEHIND), "{goals:?}");
        run::<P>(true).await;
    }

    #[tokio::test]
    async fn v1_8() {
        a_paused_walk_says_so::<fake::legacy::P18>().await;
    }

    #[tokio::test]
    async fn v26_1() {
        a_paused_walk_says_so::<fake::modern::P261>().await;
    }
}
