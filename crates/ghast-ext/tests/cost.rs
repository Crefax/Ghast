//! What the helpers cost inside the ticks: heap allocations made while the executor ticks
//! (the fake server runs between the ticks and is not counted) for one `look` and one `dig`,
//! next to the same number of idle ticks. Without plugins the control leases must add
//! nothing that needs the heap per call. Prints the numbers (`--nocapture`).
#![cfg(feature = "v1_8")]

mod fake;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use fake::Setup;
use fake::legacy::P18;
use ghast_client::{Behavior, BlockPos, Interests, TickContext, TickView};
use ghast_ext::Ext;

/// Counts the allocations made while [`ON`] is set.
struct Counting;

static ON: AtomicBool = AtomicBool::new(false);
static ALLOCS: AtomicU64 = AtomicU64::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if ON.load(Ordering::Relaxed) {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: forwarded unchanged.
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // SAFETY: forwarded unchanged.
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        if ON.load(Ordering::Relaxed) {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: forwarded unchanged.
        unsafe { System.realloc(p, l, n) }
    }
}

#[global_allocator]
static A: Counting = Counting;

/// An [`Ext`] whose ticks are counted.
struct Measured(Ext);

impl Behavior for Measured {
    fn name(&self) -> &str {
        Behavior::name(&self.0)
    }
    fn interests(&self) -> Interests {
        Behavior::interests(&self.0)
    }
    fn raw_packets(&self, version: ghast_client::GameVersion) -> std::borrow::Cow<'static, [i32]> {
        Behavior::raw_packets(&self.0, version)
    }
    fn start(&mut self, ctx: &mut TickContext<'_>) {
        Behavior::start(&mut self.0, ctx);
    }
    fn tick(&mut self, ctx: &mut TickContext<'_>) {
        ON.store(true, Ordering::Relaxed);
        Behavior::tick(&mut self.0, ctx);
        ON.store(false, Ordering::Relaxed);
    }
    fn running(&self) -> bool {
        Behavior::running(&self.0)
    }
    fn after_tick(&mut self, view: &TickView<'_>) {
        Behavior::after_tick(&mut self.0, view);
    }
    fn stop(&mut self, reason: &str) {
        Behavior::stop(&mut self.0, reason);
    }
}

/// (allocations, ticks) of the idle window and of `look` + `dig`.
type Costs = Arc<Mutex<Option<((u64, u64), (u64, u64))>>>;

fn scenario(costs: Costs) -> Ext {
    Ext::new(move |bot| {
        let costs = costs.clone();
        async move {
            let pos = BlockPos::new(8, 64, 10);
            bot.wait_ticks(10).await;
            let (a, t) = (ALLOCS.load(Ordering::Relaxed), bot.tick());
            bot.wait_ticks(20).await;
            let idle = (ALLOCS.load(Ordering::Relaxed) - a, bot.tick() - t);
            let (a, t) = (ALLOCS.load(Ordering::Relaxed), bot.tick());
            bot.look(90.0, 30.0).await?;
            bot.dig(pos).await?;
            let work = (ALLOCS.load(Ordering::Relaxed) - a, bot.tick() - t);
            *costs.lock().unwrap() = Some((idle, work));
            bot.wait_ticks(2).await;
            Ok(())
        }
    })
}

#[cfg(feature = "plugins")]
struct Idle;

#[cfg(feature = "plugins")]
impl ghast_ext::Plugin for Idle {
    fn name(&self) -> &str {
        "idle"
    }
}

#[tokio::test]
async fn look_and_dig_cost() {
    let mut runs = vec![("no plugin", false)];
    if cfg!(feature = "plugins") {
        runs.push(("an idle plugin", true));
    }
    for (label, plugin) in runs {
        let costs: Costs = Arc::default();
        let ext = scenario(costs.clone());
        #[cfg(feature = "plugins")]
        let ext = if plugin { ext.plugin(Idle) } else { ext };
        let _ = plugin;
        let mut m = Measured(ext);
        let setup = Setup::flat().block([8, 64, 10], "dirt");
        fake::run_behavior::<P18, _>(setup, &mut m, 30).await;
        assert!(matches!(m.0.result(), Some(Ok(()))), "{:?}", m.0.result());
        let ((ia, it), (wa, wt)) = costs.lock().unwrap().expect("measured");
        let per_tick = ia as f64 / it as f64;
        println!(
            "{label}: idle {ia} allocations in {it} ticks ({per_tick:.1}/tick); look + dig \
             {wa} allocations in {wt} ticks ({:.0} above idle)",
            wa as f64 - per_tick * wt as f64
        );
    }
}
