//! Physics-exact path planning and following for the ghast Minecraft Java Edition bot library.
//!
//! - [`Pathfinder`]: A* over feet blocks. Moves: walk (incl. step-ups onto slabs and partial
//!   blocks), diagonal, jump up, drop down (configurable maximum fall), gap jumps (up to 3
//!   blocks, also one up or down; each validated in the physics), swimming, ladder / vine
//!   climbing, doors and fence gates (opened with a click), and optionally digging (also
//!   straight down) and placing (filling holes, bridging gaps, towering up). Costs are
//!   ticks **measured with `ghast-physics`** (see [`Costs`]). Unknown (unloaded) blocks are
//!   never treated as air: they are impassable, and a goal beyond them yields a partial path.
//! - [`Controller`]: turns a path into per-tick keys and aim. It picks the keys by simulating
//!   the vanilla-exact physics one tick ahead, and turns in whole mouse counts exactly like the
//!   client does, so a simulated run and a live run make the same decisions.
//! - [`simulate`]: runs a path with the controller in `ghast-physics`; the validation tests use
//!   it to check every move type on random terrain, and [`Pathfinder::plan_verified`] uses it
//!   to repair a plan before the bot moves.
//! - `Follower` (feature `client`, default): a `ghast_client::Behavior` helper that plans,
//!   follows, replans on deviations, teleports and blocked moves, all through `TickContext`.
//!
//! ```
//! use ghast_pathfinder::{Config, Goal, MemorySource, Pathfinder, Version};
//!
//! for &v in Version::ALL {
//!     let stone = v.block_state("stone").unwrap();
//!     let mut world = MemorySource::new();
//!     world.fill([-20, 63, -20], [20, 63, 20], stone); // stone floor
//!     world.fill([3, 64, -5], [3, 64, 5], stone); // a low wall to jump over
//!     let pf = Pathfinder::new(Config::default());
//!     let path = pf.plan(v, &world, [0, 64, 0], &Goal::Block([8, 64, 0])).unwrap();
//!     assert!(!path.partial);
//!     assert_eq!(path.steps.last().unwrap().pos, [8, 64, 0]);
//! }
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs, unnameable_types)]
// Without a version feature the crate builds (nothing can be planned: `Version` has no
// variant and `Version::from_game` is always `None`) but the per-version machinery is unused.
#![cfg_attr(
    not(any(
        feature = "v1_8",
        feature = "v1_12_2",
        feature = "v1_16_5",
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    )),
    allow(
        dead_code,
        unused_imports,
        unused_variables,
        unused_mut,
        unreachable_code
    )
)]

mod class;
mod clock;
mod constraints;
mod control;
mod cost;
mod door;
#[cfg(feature = "client")]
mod follower;
mod glide;
mod goal;
mod jump;
mod moves;
mod physics;
mod plan;
mod sight;
mod sim;
mod world;

pub use constraints::{Area, Constraints};
pub use control::{Command, Controller, ControllerConfig, Progress};
pub use cost::Costs;
#[cfg(feature = "client")]
pub use follower::{FollowConfig, FollowError, FollowStats, FollowStatus, Follower};
pub use goal::{CustomGoal, Goal};
pub use moves::{MoveKind, NodeKind};
pub use physics::Observation;
pub use plan::{Budget, Config, DigCost, Path, Pathfinder, Place, PlanError, Search, Step};
pub use sim::{SimOutcome, SimReport, Simulation, simulate};
pub use world::{BlockSource, MemorySource};

/// The protocol version whose blocks and physics a plan uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Version {
    /// 1.8.9 (protocol 47).
    #[cfg(feature = "v1_8")]
    V1_8,
    /// 1.12.2 (protocol 340).
    #[cfg(feature = "v1_12_2")]
    V1_12,
    /// 1.16.5 (protocol 754).
    #[cfg(feature = "v1_16_5")]
    V1_16_5,
    /// 26.1 – 26.1.2 (protocol 775): the modern physics core (`ghast_physics::modern`, rule set
    /// `V26_1`). Attributes, effects and the build height come from the live player when the
    /// caller provides it ([`Controller::set_modern_player`], [`Simulation::with_modern_player`];
    /// the `Follower` does it every tick), vanilla defaults otherwise.
    #[cfg(feature = "v26_1")]
    V26_1,
    /// 26.2 (protocol 776): the modern core with the `V26_2` rule set (collision restitution),
    /// live player state as for 26.1.
    #[cfg(feature = "v26_2")]
    V26_2,
    /// 26.3 (protocol 777): the modern core with the `V26_3` rule set (26.2 plus the 26.3 rule
    /// items: closed-interval liquid scan, bounce threshold, camera-height eye fluid, signs
    /// blocking flow), live player state as for 26.1.
    #[cfg(feature = "v26_3")]
    V26_3,
    /// 26.4 (protocol 778) and 26.4.1 (protocol 779): the modern core with the `V26_4` rule set
    /// (26.3 plus the 26.4 rule items: rounded sin / cos table, one current per liquid, the new
    /// fall-distance flow), live player state as for 26.1.
    #[cfg(feature = "v26_4")]
    V26_4,
}

impl Version {
    /// Every version of this build (its version features), oldest first.
    ///
    /// ```
    /// for v in ghast_pathfinder::Version::ALL {
    ///     println!("{v:?}");
    /// }
    /// ```
    pub const ALL: &'static [Version] = &[
        #[cfg(feature = "v1_8")]
        Version::V1_8,
        #[cfg(feature = "v1_12_2")]
        Version::V1_12,
        #[cfg(feature = "v1_16_5")]
        Version::V1_16_5,
        #[cfg(feature = "v26_1")]
        Version::V26_1,
        #[cfg(feature = "v26_2")]
        Version::V26_2,
        #[cfg(feature = "v26_3")]
        Version::V26_3,
        #[cfg(feature = "v26_4")]
        Version::V26_4,
    ];

    /// The raw default state of the block with the registry name `name` (no namespace; 1.8.9
    /// and 1.12.2 use their own names, e.g. `"web"`), as [`BlockSource::raw_block`] gives it:
    /// `None` for a name the version does not know.
    ///
    /// ```
    /// for &v in ghast_pathfinder::Version::ALL {
    ///     assert_eq!(v.block_state("air"), Some(0));
    ///     assert!(v.block_state("stone").is_some_and(|s| s != 0));
    ///     assert_eq!(v.block_state("no_such_block"), None);
    /// }
    /// ```
    #[must_use]
    pub fn block_state(self, name: &str) -> Option<u32> {
        class::block_named(self, name)
    }

    /// Builds the version's one-time tables now: the block class table and the move costs
    /// measured in the physics. Both are built lazily by the first plan of the process
    /// otherwise, which then costs a few milliseconds more (about 5 ms on 1.8.9 and 26.1 in a
    /// release build) inside a tick. Call it once at start-up, before the first tick of the
    /// first bot of this version; later calls (and plans) reuse the tables. Thread-safe.
    ///
    /// ```
    /// for &v in ghast_pathfinder::Version::ALL {
    ///     v.warm_up();
    /// }
    /// ```
    pub fn warm_up(self) {
        let _ = class::table(self);
        let _ = Costs::of(self);
    }

    /// The planner's version for a client version: `None` when the planner does not support it
    /// or its feature is off.
    #[cfg(feature = "client")]
    #[must_use]
    pub fn from_game(v: ghast_client::GameVersion) -> Option<Version> {
        use ghast_client::version::PhysicsRules as R;
        // By rule set: sub-versions (1.12.1, 1.16.2, ...) move by their row's rules.
        match v.caps().physics {
            #[cfg(feature = "v1_8")]
            R::V1_8 => Some(Version::V1_8),
            #[cfg(feature = "v1_12_2")]
            R::V1_12 => Some(Version::V1_12),
            #[cfg(feature = "v1_16_5")]
            R::V1_16_5 => Some(Version::V1_16_5),
            #[cfg(feature = "v26_1")]
            R::Modern26_1 => Some(Version::V26_1),
            #[cfg(feature = "v26_2")]
            R::Modern26_2 => Some(Version::V26_2),
            #[cfg(feature = "v26_3")]
            R::Modern26_3 => Some(Version::V26_3),
            #[cfg(feature = "v26_4")]
            R::Modern26_4 => Some(Version::V26_4),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests_util {
    use crate::Version;

    /// Every version this build supports.
    pub(crate) fn versions() -> Vec<Version> {
        vec![
            #[cfg(feature = "v1_8")]
            Version::V1_8,
            #[cfg(feature = "v1_12_2")]
            Version::V1_12,
            #[cfg(feature = "v1_16_5")]
            Version::V1_16_5,
            #[cfg(feature = "v26_1")]
            Version::V26_1,
            #[cfg(feature = "v26_2")]
            Version::V26_2,
            #[cfg(feature = "v26_3")]
            Version::V26_3,
            #[cfg(feature = "v26_4")]
            Version::V26_4,
        ]
    }

    /// After `warm_up` the tables are the ones a plan uses (built once, then reused).
    #[test]
    fn warm_up_builds_the_tables_once() {
        for v in versions() {
            v.warm_up();
            let (table, costs) = (crate::class::table(v), crate::Costs::of(v));
            v.warm_up();
            assert!(std::ptr::eq(table, crate::class::table(v)), "{v:?}");
            assert!(std::ptr::eq(costs, crate::Costs::of(v)), "{v:?}");
            assert!(costs.walk_speed > 0.0, "{v:?}");
        }
    }
}

/// The public types keep the auto traits they had in 0.6.4 (a behaviour holding a follower
/// may run under `catch_unwind`).
#[cfg(test)]
mod auto_trait_tests {
    use std::panic::{RefUnwindSafe, UnwindSafe};

    fn auto<T: Send + Sync + UnwindSafe + RefUnwindSafe>() {}

    #[test]
    fn public_types_stay_unwind_safe() {
        auto::<crate::Goal>();
        auto::<crate::Config>();
        auto::<crate::Pathfinder>();
        auto::<crate::Search>();
        auto::<crate::Controller>();
        auto::<crate::Simulation>();
        #[cfg(feature = "client")]
        auto::<crate::Follower>();
    }
}

#[cfg(all(test, feature = "client", feature = "v1_12_2", feature = "v1_16_5"))]
mod from_game_tests {
    use crate::Version;
    use ghast_client::GameVersion;

    #[test]
    fn sub_versions_plan_with_their_row() {
        assert_eq!(
            Version::from_game(GameVersion::V1_12_1),
            Some(Version::V1_12)
        );
        assert_eq!(
            Version::from_game(GameVersion::V1_16_2),
            Some(Version::V1_16_5)
        );
        assert_eq!(
            Version::from_game(GameVersion::V1_16_3),
            Some(Version::V1_16_5)
        );
        #[cfg(feature = "v26_4")]
        assert_eq!(
            Version::from_game(GameVersion::V26_4_1),
            Some(Version::V26_4)
        );
    }
}

/// The README's Rust code blocks, checked by `cargo test --doc` (they use 1.8).
#[cfg(all(doctest, feature = "v1_8"))]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;
