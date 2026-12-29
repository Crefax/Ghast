//! Planning while the game goes on: a plan's stages and what is walked for it meanwhile.

use std::collections::HashSet;

use super::FollowError;
use super::state::Move;
use crate::plan::{Path, Search};
use crate::sim::Simulation;

/// The plan in progress and everything walked or checked for it. Dropped as a whole
/// ([`Follower::drop_plan`]).
///
/// [`Follower::drop_plan`]: super::Follower::drop_plan
#[derive(Clone, Debug, Default)]
pub(super) struct Plan {
    /// What is being worked on, spread over ticks; `None`: no plan in progress.
    pub(super) stage: Option<Stage>,
    /// The feet blocks of the way the running search expected after its last slice
    /// ([`Search::provisional`]): to the node it expands next, and to the node closest to the
    /// goal.
    pub(super) expected: Vec<[i32; 3]>,
    pub(super) expected_closest: Vec<[i32; 3]>,
    /// The check of a leg to walk while the search goes on (see [`Follower::propose`]).
    ///
    /// [`Follower::propose`]: super::Follower::propose
    pub(super) trial: Option<Box<Simulation>>,
    /// Moves a trial failed in the simulation for the running search (not offered again).
    pub(super) trial_bans: HashSet<Move>,
    /// A checked path waiting for the player to stand, swim or climb to replace the leg being
    /// walked, and whether it is the plan's final path (else a trial leg).
    pub(super) pending: Option<(Path, bool)>,
    /// Plan on from this step of the leg being walked (on the next tick).
    pub(super) anchor: Option<usize>,
    /// The plan failed while the player was on a move it has to finish
    /// ([`Follower::committed`]): the failure is reported once that move is done.
    ///
    /// [`Follower::committed`]: super::Follower::committed
    pub(super) fail_after: Option<FollowError>,
}

/// The stages of a plan: the search, then the simulated check.
#[derive(Clone, Debug)]
pub(super) enum Stage {
    Search {
        search: Box<Search>,
        /// Moves the verification failed (on top of the follower's own bans).
        bans: HashSet<Move>,
        attempt: u32,
        /// The previous attempt's path (followed if a later search fails) and whether its
        /// search was exhausted.
        last: Option<(Path, bool)>,
        /// A search for the way from the leg's end onto this finished path (and whether its
        /// search was exhausted), which went another way than the leg.
        join: Option<Box<(Path, bool)>>,
    },
    /// The search's path, to be joined onto the leg being walked and checked.
    Found {
        path: Path,
        bans: HashSet<Move>,
        attempt: u32,
        exhausted: bool,
    },
    Verify {
        sim: Box<Simulation>,
        bans: HashSet<Move>,
        attempt: u32,
        /// The search of the path was exhausted.
        exhausted: bool,
    },
}
