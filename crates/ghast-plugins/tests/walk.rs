//! AutoEat interrupts a walk of the main task (`goto`): the walk pauses at a safe point, the
//! bot eats standing, and the walk goes on and arrives. Against the in-process 1.8 fake server.

mod support;

use std::sync::{Arc, Mutex};

use ghast_ext::pathfinder::Goal;
use ghast_ext::{Ext, WhenDone};
use ghast_plugins::AutoEat;
use ghast_plugins::auto_eat::AutoEatEvent;
use support::{BREAD, Setup};

/// What happened, the tick and the bot's x and z then.
type Mark = (&'static str, u64, f64, f64);

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_walk_pauses_for_eating_and_arrives() {
    let setup = Setup::flat().item(36, BREAD, 5);
    // (tick, x, z) when eating started and when it ended
    let marks: Arc<Mutex<Vec<Mark>>> = Arc::default();
    let m = marks.clone();
    let mut ext = Ext::new(move |bot| {
        let marks = m.clone();
        async move {
            bot.wait_ticks(5).await;
            {
                let b = bot.clone();
                let _watch = bot.spawn(async move {
                    let mut events = b.subscribe::<AutoEatEvent>();
                    while let Some(ev) = events.recv().await {
                        let label = match ev {
                            AutoEatEvent::Started { .. } => "started",
                            AutoEatEvent::Ate { .. } => "ate",
                            _ => "other",
                        };
                        let p = b.pose().pos;
                        marks.lock().unwrap().push((label, b.tick(), p.x, p.z));
                    }
                });
                // hungry a second into the walk (one bread: 12 + 5 = 17, a second would not
                // fit)
                let b = bot.clone();
                let _hunger = bot.spawn(async move {
                    b.wait_ticks(20).await;
                    b.chat("/hunger 12");
                });
            }
            let start = bot.tick();
            bot.goto(Goal::Xz { x: 28, z: 8 }).await?;
            let p = bot.pose().pos;
            assert!(
                (p.x - 28.5).abs() < 0.8 && (p.z - 8.5).abs() < 0.8,
                "arrived: {p:?}"
            );
            assert!(bot.tick() - start > 32, "the walk took the meal's time too");
            Ok(())
        }
    })
    .when_done(WhenDone::Disconnect)
    .plugin(AutoEat::new());
    let (_, log) = support::run(setup, &mut ext, 40).await;
    assert!(matches!(ext.result(), Some(Ok(()))), "{:?}", ext.result());
    assert_eq!(log.eaten, vec![BREAD]);
    let marks = marks.lock().unwrap().clone();
    let started = marks.iter().find(|m| m.0 == "started").expect("started");
    let ate = marks.iter().find(|m| m.0 == "ate").expect("ate");
    assert!(ate.1 >= started.1 + 32, "{marks:?}");
    assert!(
        started.2 > 9.5 && started.2 < 27.0,
        "it ate on the way: {marks:?}"
    );
    let moved = ((ate.2 - started.2).powi(2) + (ate.3 - started.3).powi(2)).sqrt();
    assert!(
        moved < 0.6,
        "it stood while eating: moved {moved:.3} ({marks:?})"
    );
}
