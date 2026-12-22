//! AutoEat against the in-process 1.8 fake server (`support`): real login, real ticks, real
//! eating packets.

mod support;

use std::sync::Arc;

use ghast_client::Controls;
use ghast_client::inventory::ClickError;
use ghast_ext::{Bot, Error, Ext};
use ghast_plugins::AutoEat;
use ghast_plugins::auto_eat::AutoEatEvent;
use support::{BREAD, CHEST, COOKED_BEEF, GOLDEN_APPLE, ROTTEN_FLESH, STONE_SWORD, Server, Setup};

fn ok(ext: &Ext) {
    match ext.result() {
        Some(Ok(())) => {}
        other => panic!("main task: {other:?}"),
    }
}

/// The next AutoEat event within `ticks` ticks.
async fn next(
    bot: &Bot,
    events: &mut ghast_ext::Subscription<AutoEatEvent>,
    ticks: u64,
) -> Result<AutoEatEvent, Error> {
    bot.timeout(ticks, events.recv())
        .await?
        .ok_or(Error::Disconnected)
}

/// Waits for `Ate`, failing on anything else.
async fn ate(
    bot: &Bot,
    events: &mut ghast_ext::Subscription<AutoEatEvent>,
) -> Result<(&'static str, i32), Error> {
    match next(bot, events, 200).await? {
        AutoEatEvent::Started { .. } => {}
        other => panic!("expected Started, got {other:?}"),
    }
    match next(bot, events, 200).await? {
        AutoEatEvent::Ate { item, food } => Ok((item, food)),
        other => panic!("expected Ate, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn gets_hungry_eats_from_the_main_inventory_and_restores_the_slot() {
    let setup = Setup::flat()
        .item(36, STONE_SWORD, 1)
        .item(20, BREAD, 3)
        .item(21, COOKED_BEEF, 2);
    let mut ext = Ext::new(|bot| async move {
        let mut events = bot.subscribe::<AutoEatEvent>();
        bot.wait_ticks(5).await;
        assert_eq!(bot.held_slot(), 0);
        bot.chat("/hunger 10");
        let (item, food) = ate(&bot, &mut events).await?;
        assert_eq!((item, food), ("cooked_beef", 18), "steak fits at 10");
        bot.wait_ticks(3).await;
        assert_eq!(bot.held_slot(), 0, "the held slot is restored");
        assert!(!bot.get::<AutoEat>().unwrap().is_eating());
        // full enough: nothing more (bread does not fit at 18)
        assert!(next(&bot, &mut events, 60).await.is_err());
        Ok(())
    })
    .plugin(AutoEat::new());
    let (_, log) = support::run(setup, &mut ext, 30).await;
    ok(&ext);
    assert_eq!(log.eaten, vec![COOKED_BEEF]);
    assert!(
        log.clicks.iter().any(|c| c.0 == 0 && c.1 == 21 && c.3 == 2),
        "the steak was swapped into the hotbar: {:?}",
        log.clicks
    );
    assert_eq!(
        log.held.first(),
        Some(&1),
        "selected an empty hotbar slot: {:?}",
        log.held
    );
    assert_eq!(log.held.last(), Some(&0), "and back: {:?}", log.held);
}

/// The slot AutoEat restores after a meal is its own lease's business: the main task's
/// `equip` afterwards keeps its slot (the restore does not come back once the hands are
/// free).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_main_task_equips_after_a_meal_and_keeps_its_slot() {
    let setup = Setup::flat().item(38, STONE_SWORD, 1).item(40, BREAD, 3);
    let mut ext = Ext::new(|bot| async move {
        let mut events = bot.subscribe::<AutoEatEvent>();
        bot.wait_ticks(5).await;
        bot.chat("/hunger 15");
        assert_eq!(ate(&bot, &mut events).await?, ("bread", 20));
        bot.wait_ticks(3).await;
        assert_eq!(bot.held_slot(), 0, "the held slot is restored");
        let slot = bot
            .equip(|s: &ghast_client::inventory::Stack| s.id() == i32::from(STONE_SWORD))
            .await?;
        assert_eq!(slot, 2);
        bot.wait_ticks(3).await;
        assert_eq!(bot.held_slot(), 2, "the main task's slot stays");
        Ok(())
    })
    .plugin(AutoEat::new());
    let (_, log) = support::run(setup, &mut ext, 30).await;
    ok(&ext);
    assert_eq!(log.held.last(), Some(&2), "{:?}", log.held);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn does_nothing_when_full_and_stops_nothing_while_idle() {
    let setup = Setup::flat().item(36, BREAD, 3).item(37, GOLDEN_APPLE, 1);
    let mut ext = Ext::new(|bot| async move {
        let mut events = bot.subscribe::<AutoEatEvent>();
        bot.wait_ticks(5).await;
        let start = bot.pose().pos;
        bot.set_controls(Controls {
            forward: true,
            ..Controls::NONE
        });
        bot.chat("/hunger 16"); // bread does not fit yet
        bot.wait_ticks(40).await;
        bot.set_controls(Controls::NONE);
        assert!(events.try_next().is_none(), "no event while not hungry");
        assert!(bot.pose().pos.z > start.z + 3.0, "the walk was not stopped");
        assert!(!bot.get::<AutoEat>().unwrap().is_eating());
        Ok(())
    })
    .plugin(AutoEat::new());
    let (_, log) = support::run(setup, &mut ext, 30).await;
    ok(&ext);
    for p in [
        "block_place",
        "held_item_slot",
        "window_click",
        "close_window",
    ] {
        assert!(!log.packets.contains(&p), "{p} sent: {:?}", log.packets);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn gives_up_cleanly_without_food() {
    let setup = Setup::flat()
        .item(36, ROTTEN_FLESH, 5)
        .item(37, GOLDEN_APPLE, 1);
    let mut ext = Ext::new(|bot| async move {
        let mut events = bot.subscribe::<AutoEatEvent>();
        bot.wait_ticks(5).await;
        bot.chat("/hunger 4");
        assert_eq!(next(&bot, &mut events, 40).await?, AutoEatEvent::NoFoodLeft);
        // told once; the health changes do not repeat it
        bot.chat("/hunger 3");
        bot.chat("/health 15");
        assert!(next(&bot, &mut events, 60).await.is_err(), "reported once");
        Ok(())
    })
    .plugin(AutoEat::new());
    let (_, log) = support::run(setup, &mut ext, 30).await;
    ok(&ext);
    assert!(log.uses.is_empty(), "nothing eaten: {:?}", log.uses);
    assert!(log.held.is_empty() && log.clicks.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn golden_apple_at_low_health() {
    let setup = Setup::flat().item(36, BREAD, 3).item(40, GOLDEN_APPLE, 1);
    let mut ext = Ext::new(|bot| async move {
        let mut events = bot.subscribe::<AutoEatEvent>();
        bot.wait_ticks(5).await;
        bot.chat("/health 6");
        let (item, _) = ate(&bot, &mut events).await?;
        assert_eq!(item, "golden_apple");
        Ok(())
    })
    .plugin(AutoEat::new());
    let (_, log) = support::run(setup, &mut ext, 30).await;
    ok(&ext);
    assert_eq!(log.eaten, vec![GOLDEN_APPLE], "even at a full food bar");
}

/// The next golden apple waits until the regeneration of the last one is over: a second one
/// would add nothing to it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_golden_apple_per_regeneration() {
    let setup = Setup::flat().item(40, GOLDEN_APPLE, 5);
    let mut ext = Ext::new(|bot| async move {
        let mut events = bot.subscribe::<AutoEatEvent>();
        bot.wait_ticks(5).await;
        bot.chat("/health 6");
        ate(&bot, &mut events).await?;
        // hungry too: the apples wait, "no food left" would be wrong
        bot.chat("/hunger 10");
        let quiet = bot.timeout(80, events.recv()).await;
        assert!(matches!(quiet, Err(Error::Timeout)), "{quiet:?}");
        // the health stays low without another health packet
        bot.chat("/uneffect");
        ate(&bot, &mut events).await?;
        Ok(())
    })
    .plugin(AutoEat::new());
    let (_, log) = support::run(setup, &mut ext, 30).await;
    ok(&ext);
    assert_eq!(log.eaten, vec![GOLDEN_APPLE; 2]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn survives_death_and_reconnect() {
    let server = Server::start(Setup::flat().item(36, BREAD, 10)).await;
    let main = |bot: Bot| async move {
        let mut events = bot.subscribe::<AutoEatEvent>();
        bot.wait_ticks(5).await;
        bot.chat("/hunger 12");
        ate(&bot, &mut events).await?;
        bot.chat("/die");
        bot.wait_until(|ctx| ctx.is_dead()).await.ok();
        bot.wait_until(|ctx| !ctx.is_dead()).await?;
        bot.wait_ticks(5).await;
        bot.chat("/hunger 12");
        ate(&bot, &mut events).await?;
        Ok(())
    };
    let mut ext = Ext::new(main).auto_respawn(true).plugin(AutoEat::new());
    server.run(&mut ext, 40).await;
    ok(&ext);
    // the same plugin in a new session
    server.run(&mut ext, 40).await;
    ok(&ext);
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let log = server.log.get();
    assert_eq!(log.sessions, 2);
    assert_eq!(log.eaten, vec![BREAD; 4]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_that_cancels_eating_gets_few_tries() {
    let mut setup = Setup::flat().item(36, BREAD, 10);
    setup.cancel_eating = true;
    let mut ext = Ext::new(|bot| async move {
        let mut events = bot.subscribe::<AutoEatEvent>();
        bot.wait_ticks(5).await;
        bot.chat("/hunger 10");
        let mut failed = 0;
        let end = bot.tick() + 400;
        while bot.tick() < end {
            match next(&bot, &mut events, end - bot.tick()).await {
                Ok(AutoEatEvent::Failed(_)) => failed += 1,
                Ok(_) => {}
                Err(_) => break,
            }
        }
        assert!(failed >= 2, "{failed} failures");
        Ok(())
    })
    .plugin(AutoEat::new().retry_after(20));
    let (_, log) = support::run(setup, &mut ext, 40).await;
    ok(&ext);
    // tries: 100 ticks each (the use never ends), pauses 20, 40, 80, ...
    assert!(
        (2..=4).contains(&log.uses.len()),
        "{} uses in 400 ticks: {:?}",
        log.uses.len(),
        log.uses
    );
    assert!(log.eaten.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn looks_away_from_a_chest() {
    // the crosshair (eyes at y 65.62, looking south) is on a chest
    let setup = Setup::flat().block([8, 65, 9], CHEST).item(36, BREAD, 3);
    let mut ext = Ext::new(|bot| async move {
        let mut events = bot.subscribe::<AutoEatEvent>();
        bot.wait_ticks(5).await;
        let before = bot.sent().pitch;
        let b = bot.clone();
        let lowest = bot.spawn(async move {
            let mut low = f32::MAX;
            loop {
                low = low.min(b.sent().pitch);
                if low < -80.0 {
                    return low;
                }
                b.next_tick().await;
            }
        });
        bot.chat("/hunger 15");
        ate(&bot, &mut events).await?;
        assert!(bot.timeout(1, lowest).await.is_ok(), "it looked up");
        // and turns back to the aim it found
        bot.wait_ticks(30).await;
        let after = bot.sent().pitch;
        assert!((after - before).abs() <= 1.0, "{before} -> {after}");
        Ok(())
    })
    .plugin(AutoEat::new());
    let (_, log) = support::run(setup, &mut ext, 30).await;
    ok(&ext);
    assert_eq!(log.eaten, vec![BREAD]);
    assert!(log.look.1.abs() <= 1.0, "looked back: {:?}", log.look);
}

/// 1.8 still water.
const WATER: u16 = 9 << 4;

/// Hungry in the water: it does not ask for the controls until the player stands on dry
/// ground.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn waits_out_of_the_water_before_it_eats() {
    let setup = Setup::flat()
        .block([8, 64, 8], WATER)
        .block([8, 65, 8], WATER)
        .item(36, BREAD, 3);
    let mut ext = Ext::new(|bot| async move {
        let mut events = bot.subscribe::<AutoEatEvent>();
        bot.wait_ticks(5).await;
        bot.chat("/hunger 10");
        assert!(
            next(&bot, &mut events, 40).await.is_err(),
            "nothing while in the water"
        );
        bot.chat("/tp");
        ate(&bot, &mut events).await?;
        Ok(())
    })
    .plugin(AutoEat::new());
    let (_, log) = support::run(setup, &mut ext, 30).await;
    ok(&ext);
    assert!(log.eaten.contains(&BREAD), "{:?}", log.eaten);
}

/// 1.8 cobweb.
const WEB: u16 = 30 << 4;

/// Hungry while sinking through a column of cobwebs (in the air, slowed to a twentieth): the
/// web holds the player, so it eats there instead of waiting for the ground.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn eats_while_held_in_a_cobweb() {
    let mut setup = Setup::flat().item(36, BREAD, 3);
    for y in 64..=72 {
        setup = setup.block([8, y, 8], WEB);
    }
    setup.spawn = [8.5, 70.0, 8.5];
    let mut ext = Ext::new(|bot| async move {
        let mut events = bot.subscribe::<AutoEatEvent>();
        bot.wait_ticks(5).await;
        bot.chat("/hunger 10");
        ate(&bot, &mut events).await?;
        let p = bot.pose();
        assert!(!p.on_ground && p.pos.y > 68.0, "{p:?}");
        Ok(())
    })
    .plugin(AutoEat::new());
    let (_, log) = support::run(setup, &mut ext, 30).await;
    ok(&ext);
    assert_eq!(log.eaten, vec![BREAD]);
}

/// Waiting at HIGH for a holder that never reaches a safe moment (HIGH never forces), the
/// health falls to the low mark: it asks again at URGENT and gets the controls by force
/// after the limit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn low_health_while_waiting_asks_again_urgently() {
    let setup = Setup::flat().item(36, BREAD, 3);
    let mut ext = Ext::new(|bot| async move {
        let mut events = bot.subscribe::<AutoEatEvent>();
        bot.wait_ticks(5).await;
        // the main task's own lease that never passes a checkpoint
        let lease = bot.acquire(ghast_ext::Control::MOVE).await?;
        bot.chat("/hunger 10");
        bot.wait_ticks(30).await;
        assert!(lease.is_held(), "HIGH does not force");
        assert!(events.try_next().is_none());
        bot.chat("/health 8");
        let t = bot.tick();
        ate(&bot, &mut events).await?;
        assert!(!lease.is_held());
        assert!(bot.tick() - t < 80, "forced after the limit");
        Ok(())
    })
    .yield_limit(10)
    .plugin(AutoEat::new());
    let (_, log) = support::run(setup, &mut ext, 30).await;
    ok(&ext);
    assert!(log.eaten.contains(&BREAD), "{:?}", log.eaten);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pause_resume_eat_now_and_creative() {
    let setup = Setup::flat().item(36, BREAD, 10);
    let mut ext = Ext::new(|bot| async move {
        let mut events = bot.subscribe::<AutoEatEvent>();
        let eat: Arc<AutoEat> = bot.get::<AutoEat>().unwrap();
        bot.wait_ticks(5).await;
        eat.pause();
        bot.chat("/hunger 10");
        assert!(next(&bot, &mut events, 40).await.is_err(), "paused");
        eat.resume();
        ate(&bot, &mut events).await?;
        // bread at 15: fits, so it eats again at once
        ate(&bot, &mut events).await?;
        // 20 now; at 19 nothing happens, until asked
        bot.chat("/hunger 19");
        assert!(next(&bot, &mut events, 20).await.is_err());
        eat.eat_now();
        ate(&bot, &mut events).await?;
        // creative: never
        bot.chat("/creative");
        bot.chat("/hunger 2");
        assert!(next(&bot, &mut events, 40).await.is_err(), "creative");
        bot.chat("/survival");
        ate(&bot, &mut events).await?;
        Ok(())
    })
    .plugin(AutoEat::new());
    let (_, log) = support::run(setup, &mut ext, 60).await;
    ok(&ext);
    assert_eq!(log.eaten.len(), 4);
}

/// A failed meal (the server never finishes it) leaves the right button released and the
/// held slot as it was, also when the food came from the main inventory.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_meal_restores_the_slot_and_the_button() {
    let mut setup = Setup::flat().item(36, STONE_SWORD, 1).item(20, BREAD, 4);
    setup.cancel_eating = true;
    let mut ext = Ext::new(|bot| async move {
        let mut events = bot.subscribe::<AutoEatEvent>();
        bot.wait_ticks(5).await;
        bot.chat("/hunger 10");
        loop {
            match next(&bot, &mut events, 300).await? {
                AutoEatEvent::Failed(_) => break,
                AutoEatEvent::Started { .. } => {}
                other => panic!("{other:?}"),
            }
        }
        bot.next_tick().await;
        let (slot, right) = bot
            .with(|ctx| (ctx.held_slot(), ctx.buttons().right))
            .await?;
        assert_eq!(slot, 0, "the sword's slot again");
        assert!(!right, "the button is released");
        assert!(!bot.get::<AutoEat>().unwrap().is_eating());
        Ok(())
    })
    .plugin(AutoEat::new().retry_after(400));
    let (_, log) = support::run(setup, &mut ext, 40).await;
    ok(&ext);
    assert_eq!(log.held.last(), Some(&0), "{:?}", log.held);
}

/// The chest of the fake server (a chest block, right-clicked opens window 1).
const CHEST_AT: [i32; 3] = [8, 64, 10];

/// Cobblestone (1.8 item id 4).
const COBBLE: i16 = 4;

/// Not at low health: no eating while the main task's chest is open (no forced take of its
/// window); the meal comes once the chest is closed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn waits_while_a_window_is_open() {
    let mut setup = Setup::flat().block(CHEST_AT, CHEST).item(36, BREAD, 5);
    setup.chest = Some(CHEST_AT);
    let mut ext = Ext::new(|bot| async move {
        let mut events = bot.subscribe::<AutoEatEvent>();
        bot.wait_ticks(5).await;
        let [x, y, z] = CHEST_AT;
        bot.open_container(ghast_client::BlockPos::new(x, y, z))
            .await?;
        bot.chat("/hunger 10");
        // twice the yield limit: nothing happens, the chest stays open
        assert!(next(&bot, &mut events, 90).await.is_err(), "no eating");
        assert!(bot.open_window().is_some(), "the chest is still open");
        bot.close_window().await?;
        ate(&bot, &mut events).await?;
        Ok(())
    })
    .plugin(AutoEat::new());
    let (_, log) = support::run(setup, &mut ext, 40).await;
    ok(&ext);
    assert_eq!(log.eaten, vec![BREAD]);
    let close = log.packets.iter().position(|p| *p == "close_window");
    let used = log.packets.iter().rposition(|p| *p == "block_place");
    assert!(close < used, "ate after the close: {:?}", log.packets);
    assert_eq!(
        log.packets.iter().filter(|p| **p == "close_window").count(),
        1,
        "only the main task closed it"
    );
}

/// At low health AutoEat takes the window by force in the middle of the main task's
/// `move_items` (a stack on the cursor), puts the stack back, closes the window and eats;
/// the main task's move fails as if the server had closed the window, and no item is lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn low_health_closes_the_window_in_the_middle_of_a_move() {
    let mut setup = Setup::flat()
        .block(CHEST_AT, CHEST)
        .item(36, BREAD, 5)
        .item(9, COBBLE, 64);
    setup.chest = Some(CHEST_AT);
    let mut ext = Ext::new(|bot| async move {
        let mut events = bot.subscribe::<AutoEatEvent>();
        bot.wait_ticks(5).await;
        let [x, y, z] = CHEST_AT;
        bot.open_container(ghast_client::BlockPos::new(x, y, z))
            .await?;
        // player main 9 (chest window slot 27) -> main 10 (slot 28), one item a click
        let b = bot.clone();
        let mv = bot.spawn(async move { b.move_items(27, 28, 40).await });
        bot.wait_ticks(6).await;
        bot.chat("/health 6");
        bot.chat("/hunger 10");
        let r = mv.await?;
        assert_eq!(
            r,
            Err(Error::Click(ClickError::NoScreen)),
            "the move ends like after a server's close"
        );
        ate(&bot, &mut events).await?;
        let (count, cursor, gui) = bot
            .with(|ctx| {
                let inv = ctx.inventory();
                (
                    inv.count(|s| s.id() == i32::from(COBBLE)),
                    inv.cursor().is_some(),
                    inv.gui_open(),
                )
            })
            .await?;
        assert_eq!(count, 64, "no cobblestone lost");
        assert!(!cursor && !gui);
        Ok(())
    })
    .plugin(AutoEat::new())
    .yield_limit(5);
    let (_, log) = support::run(setup, &mut ext, 40).await;
    ok(&ext);
    // at low health it eats while the food level is below 20
    assert!(!log.eaten.is_empty() && log.eaten.iter().all(|&e| e == BREAD));
    let moves = log.clicks.iter().filter(|c| c.0 == 1 && c.2 == 1).count();
    assert!(
        moves < 40,
        "taken in the middle of the move: {moves} right clicks"
    );
}

/// The same during a `deposit` (shift-clicks, no cursor): every stack it moved is in the
/// chest, the rest in the inventory.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn low_health_closes_the_window_in_the_middle_of_a_deposit() {
    let mut setup = Setup::flat().block(CHEST_AT, CHEST).item(36, BREAD, 5);
    for k in 9..27 {
        setup = setup.item(k, COBBLE, 64);
    }
    setup.chest = Some(CHEST_AT);
    let left = Arc::new(std::sync::Mutex::new(None));
    let l = left.clone();
    let mut ext = Ext::new(move |bot| {
        let l = l.clone();
        async move {
            let mut events = bot.subscribe::<AutoEatEvent>();
            bot.wait_ticks(5).await;
            let [x, y, z] = CHEST_AT;
            bot.open_container(ghast_client::BlockPos::new(x, y, z))
                .await?;
            let b = bot.clone();
            let dep = bot.spawn(async move { b.deposit("cobblestone", None).await });
            bot.wait_ticks(4).await;
            bot.chat("/health 6");
            bot.chat("/hunger 10");
            let r = dep.await?;
            assert_eq!(
                r,
                Err(Error::NoWindow),
                "the deposit ends like after a server's close"
            );
            ate(&bot, &mut events).await?;
            *l.lock().unwrap() = Some(bot.count("cobblestone").await?);
            Ok(())
        }
    })
    .plugin(AutoEat::new())
    .yield_limit(5);
    let (_, log) = support::run(setup, &mut ext, 40).await;
    ok(&ext);
    assert!(!log.eaten.is_empty() && log.eaten.iter().all(|&e| e == BREAD));
    let shifts = log.clicks.iter().filter(|c| c.0 == 1 && c.3 == 1).count();
    assert!((1..18).contains(&shifts), "{shifts} shift-clicks");
    let left = left.lock().unwrap().expect("counted");
    assert_eq!(
        left,
        64 * (18 - shifts as i32),
        "each shift-click moved one stack, the rest stayed"
    );
}

/// A session that ends in the middle of a meal: `is_eating` does not stay true.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_ending_in_a_meal_ends_the_meal() {
    let eat: Arc<std::sync::Mutex<Option<Arc<AutoEat>>>> = Arc::default();
    let out = eat.clone();
    let mut ext = Ext::new(move |bot| {
        let out = out.clone();
        async move {
            let mut events = bot.subscribe::<AutoEatEvent>();
            let eat = bot.get::<AutoEat>().unwrap();
            *out.lock().unwrap() = Some(eat.clone());
            bot.wait_ticks(5).await;
            bot.chat("/hunger 10");
            let e = next(&bot, &mut events, 100).await?;
            assert!(matches!(e, AutoEatEvent::Started { .. }), "{e:?}");
            bot.wait_ticks(5).await;
            assert!(eat.is_eating());
            Ok(())
        }
    })
    .plugin(AutoEat::new());
    support::run(Setup::flat().item(36, BREAD, 3), &mut ext, 30).await;
    ok(&ext);
    assert!(!eat.lock().unwrap().as_ref().unwrap().is_eating());
}

/// A full hotbar and food only in the main inventory: the held tool makes room for the food,
/// and is back in the hand after the meal.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_full_hotbar_gets_its_held_tool_back() {
    let mut setup = Setup::flat().item(36, STONE_SWORD, 1).item(20, BREAD, 3);
    for slot in 37..45 {
        setup = setup.item(slot, ROTTEN_FLESH, 1);
    }
    let mut ext = Ext::new(|bot| async move {
        let mut events = bot.subscribe::<AutoEatEvent>();
        bot.wait_ticks(5).await;
        bot.chat("/hunger 15");
        assert_eq!(ate(&bot, &mut events).await?, ("bread", 20));
        // the main task gets the hands once the plugin is done
        let hands = bot.acquire(ghast_ext::Control::HANDS).await?;
        let held = hands
            .with(|ctx| {
                ctx.inventory()
                    .held()
                    .map(ghast_client::inventory::Stack::id)
            })
            .await?;
        assert_eq!(held, Some(i32::from(STONE_SWORD)));
        assert!(bot.open_window().is_none());
        assert_eq!(bot.count("bread").await?, 2);
        Ok(())
    })
    .plugin(AutoEat::new());
    support::run(setup, &mut ext, 30).await;
    ok(&ext);
}
