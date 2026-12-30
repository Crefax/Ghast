//! 1.21.4+ level loading (`LevelLoadTracker`, `player_loaded`): what the tick knows about the
//! level it waits for. The gate's tick is `tick.rs` (`level_gate`).

/// The level-load gate as the tick sees it: one compare per test instead of the capability and
/// the flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LevelGate {
    /// The version has no level-load gate
    /// ([`Capabilities::player_loaded_gate`](crate::version::Capabilities::player_loaded_gate)
    /// off).
    Off,
    /// `player_loaded` was not sent yet for the current level.
    Waiting,
    /// `player_loaded` was sent for the current level.
    Loaded,
}

/// The current level's loading.
#[derive(Debug)]
pub(super) struct LevelLoad {
    /// Whether `player_loaded` was sent for the level.
    pub(super) gate: LevelGate,
    /// The server said the level's chunks are coming (game event 13).
    pub(super) started: bool,
    /// Consecutive ticks the 3x3 columns around the player have been loaded (vanilla compiles
    /// the player's section only then, and sees it compiled a tick later at the earliest).
    pub(super) near_loaded: u8,
    /// Ticks spent waiting for the level (vanilla lets the player in after 30 s).
    pub(super) wait: u32,
}

impl LevelLoad {
    /// `gated`: the version waits for its levels.
    pub(super) fn new(gated: bool) -> Self {
        LevelLoad {
            gate: if gated {
                LevelGate::Waiting
            } else {
                LevelGate::Off
            },
            started: false,
            near_loaded: 0,
            wait: 0,
        }
    }

    /// A new level: it waits for its chunks again.
    pub(super) fn restart(&mut self) {
        *self = LevelLoad::new(self.gate != LevelGate::Off);
    }

    /// Counts a waiting tick (`near`: the nine columns around the player are loaded). Whether
    /// the player's section can be compiled by now, and whether the wait is over anyway.
    pub(super) fn count(&mut self, near: bool) -> (bool, bool) {
        self.wait += 1;
        self.near_loaded = if near {
            self.near_loaded.saturating_add(1)
        } else {
            0
        };
        (self.near_loaded >= 2, self.wait >= 600)
    }
}
