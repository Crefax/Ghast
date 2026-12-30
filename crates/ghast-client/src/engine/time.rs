//! The world's time: the clocks and the server's tick rate, and what the client tick does with
//! them. The fields are private to this file, so every change goes through a method that keeps
//! [`LevelTime::mode`] right.

use crate::common::{Clocks, TickRate, TimeUpdate, WorldTime};

/// The level's clocks and tick rate as the server set them.
#[derive(Debug)]
pub(super) struct LevelTime {
    /// The world's clocks (`update_time`).
    clocks: Clocks,
    /// The network id of the dimension's day clock.
    day_clock: Option<i32>,
    /// The server's tick rate and freeze state (`ticking_state` / `ticking_step`).
    tick_rate: TickRate,
    /// The clock tick `tick_rate` and `clocks` call for ([`ClockMode::of`] of them).
    mode: ClockMode,
}

/// What the client tick does with the clocks, kept in one byte so the plain tick tests nothing
/// else: taken anew wherever the tick rate or the clocks' `known` change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClockMode {
    /// Running, no `update_time` yet: nothing moves.
    Idle,
    /// Running, the clocks known: they move on each tick.
    Run,
    /// Frozen or stepping (`/tick freeze`, `/tick step`): [`LevelTime::frozen_tick`].
    Frozen,
}

impl ClockMode {
    fn of(rate: &TickRate, clocks: &Clocks) -> Self {
        if rate.frozen || rate.frozen_steps > 0 {
            ClockMode::Frozen
        } else if clocks.known() {
            ClockMode::Run
        } else {
            ClockMode::Idle
        }
    }
}

impl LevelTime {
    pub(super) fn new() -> Self {
        LevelTime {
            clocks: Clocks::default(),
            day_clock: None,
            tick_rate: TickRate::default(),
            mode: ClockMode::Idle,
        }
    }

    /// `update_time`; `day_clock`: the dimension's day clock (26.x: by its world clock registry
    /// id).
    pub(super) fn update(&mut self, t: &TimeUpdate, day_clock: Option<i32>) {
        self.clocks.apply(t);
        self.day_clock = day_clock;
        self.settle();
    }

    /// A new client level has a new `TickRateManager` (the server sends its state with the level
    /// info). The clocks go on until the next `update_time`.
    pub(super) fn new_level(&mut self) {
        self.tick_rate = TickRate::default();
        self.settle();
    }

    /// `ticking_state` (`TickRateManager.setTickRate`: at least 1).
    pub(super) fn set_rate(&mut self, rate: f32, frozen: bool) {
        self.tick_rate.rate = rate.max(1.0);
        self.tick_rate.frozen = frozen;
        self.settle();
    }

    /// `ticking_step`: the frozen ticks still to run.
    pub(super) fn set_steps(&mut self, steps: i32) {
        self.tick_rate.frozen_steps = steps;
        self.settle();
    }

    /// Keeps [`LevelTime::mode`]: the end of every change.
    fn settle(&mut self) {
        self.mode = ClockMode::of(&self.tick_rate, &self.clocks);
    }

    /// `TickRateManager.tick`, then `ClientLevel.tickTime`: the game time and the clocks move on
    /// between updates, unless the server froze the game (`/tick freeze`, no steps left). One
    /// byte decides on the plain tick ([`ClockMode`]); a freeze takes the cold path.
    #[inline(always)]
    pub(super) fn tick(&mut self) {
        debug_assert_eq!(self.mode, ClockMode::of(&self.tick_rate, &self.clocks));
        if self.mode != ClockMode::Idle {
            if self.mode == ClockMode::Run {
                self.clocks.tick();
            } else {
                self.frozen_tick();
            }
        }
    }

    /// The clock tick while the game is frozen or stepping: `TickRateManager.tick` (a step
    /// counted down), then the clocks when the tick runs.
    #[cold]
    #[inline(never)]
    fn frozen_tick(&mut self) {
        if self.tick_rate.tick() {
            self.clocks.tick();
        }
        self.settle();
    }

    /// The game time and the dimension's time of day (`None` before the first `update_time`).
    pub(super) fn world_time(&self) -> Option<WorldTime> {
        self.clocks.world_time(self.day_clock)
    }

    /// The game time of the last `update_time` as sent.
    pub(super) fn server_age(&self) -> Option<i64> {
        self.clocks.server_age()
    }

    /// The server's tick rate and freeze state.
    pub(super) fn tick_rate(&self) -> TickRate {
        self.tick_rate
    }
}
