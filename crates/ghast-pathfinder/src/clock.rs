//! The clock behind the time budgets: [`std::time::Instant`], and a fake one for the unit tests.

#[cfg(not(test))]
use std::time::Duration;

/// A moment to measure planning time from.
#[cfg(not(test))]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Clock(std::time::Instant);

#[cfg(not(test))]
impl Clock {
    #[inline(always)]
    pub(crate) fn now() -> Clock {
        Clock(std::time::Instant::now())
    }

    #[inline(always)]
    pub(crate) fn elapsed(&self) -> Duration {
        self.0.elapsed()
    }

    /// [`Clock::elapsed`], read by a search after each 64 nodes.
    #[inline(always)]
    pub(crate) fn after_nodes(&self) -> Duration {
        self.elapsed()
    }

    /// [`Clock::elapsed`], read by a simulation at each simulated tick.
    #[inline(always)]
    pub(crate) fn after_sim_tick(&self) -> Duration {
        self.elapsed()
    }
}

#[cfg(test)]
pub(crate) use fake::Clock;

/// Time stands still but for fixed amounts of measured work, so that plans are sliced over the
/// same ticks on every run and machine, however slow or busy. The real clock is used while the
/// environment variable `GHAST_TIMING` is set (and by the tests in `tests/`).
#[cfg(test)]
mod fake {
    use std::cell::Cell;
    use std::time::{Duration, Instant};

    /// 64 nodes: with the follower's default 5 ms a plan of a few thousand nodes takes several
    /// ticks (some 1200 nodes each, fewer than the budget's 2000).
    const NODES: Duration = Duration::from_micros(250);
    /// A simulated tick: some 190 fit in the default 5 ms (fewer than the 400 allowed).
    const SIM_TICK: Duration = Duration::from_micros(25);

    thread_local! {
        /// This thread's fake time; `None`: the real clock.
        static TIME: Cell<Option<Duration>> = Cell::new(
            std::env::var_os("GHAST_TIMING").is_none().then_some(Duration::ZERO),
        );
    }

    #[derive(Clone, Copy, Debug)]
    pub(crate) enum Clock {
        Real(Instant),
        Fake(Duration),
    }

    impl Clock {
        pub(crate) fn now() -> Clock {
            TIME.get()
                .map_or_else(|| Clock::Real(Instant::now()), Clock::Fake)
        }

        /// Reading the time does not advance it.
        pub(crate) fn elapsed(&self) -> Duration {
            match self {
                Clock::Real(t) => t.elapsed(),
                Clock::Fake(t) => TIME.get().unwrap_or_default().saturating_sub(*t),
            }
        }

        pub(crate) fn after_nodes(&self) -> Duration {
            self.after(NODES)
        }

        pub(crate) fn after_sim_tick(&self) -> Duration {
            self.after(SIM_TICK)
        }

        fn after(&self, work: Duration) -> Duration {
            TIME.set(TIME.get().map(|t| t + work));
            self.elapsed()
        }
    }
}
