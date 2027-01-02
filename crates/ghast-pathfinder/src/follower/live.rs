//! The live player's state in a search and in a simulation.

use super::io::{Io, Kit};
use crate::control::ControllerConfig;
use crate::physics::Live;
use crate::plan::{Path, Search};
use crate::sim::Simulation;

/// Ticks a gap jump costs more while an item is in use (a meal takes 32): a way round a little
/// longer is taken instead, which a player that holds a shield up for good can walk.
const USE_TICKS: f64 = 40.0;

/// A search with the live player's movement limits: no sprinting when hungry, and on 26.x the
/// live attributes and effects.
pub(super) fn with_player<I: Io + ?Sized>(ctx: &I, search: Search, kit: &Kit) -> Search {
    let search = search
        .with_dig_table(kit.dig.clone())
        .with_creative(ctx.creative())
        .with_place_budget(kit.blocks);
    // Sprinting needs food above 6; a sprinting gap jump needs more (the controller's
    // `SPRINT_JUMP_FOOD`): offering one the controller refuses costs a replan at its edge.
    let food = ctx.observation().food;
    let search = if food <= 6 {
        search.without_sprint()
    } else if food <= crate::control::SPRINT_JUMP_FOOD {
        search.without_sprint_jumps()
    } else {
        search
    };
    // A gap jump waits for the end of a use: about a meal's time.
    let search = search.with_jump_wait(if ctx.using_item() { USE_TICKS } else { 0.0 });
    // Stretches under water as long as the live air lasts.
    let air = (!ctx.breathes_under_water()).then(|| {
        let max = crate::plan::MAX_AIR;
        (ctx.air_supply().unwrap_or(max).min(max), max)
    });
    let search = search.with_air_supply(air);
    #[cfg(ghast_modern)]
    if let Some(p) = ctx.modern_player() {
        return search.with_modern_player(p);
    }
    match legacy_limits(ctx) {
        Some(l) => search.with_limits(l),
        None => search,
    }
}

/// 1.8 – 1.16: the planner's limits of the live player (jump boost, speed, levitation, slow
/// falling); `None` when the caller cannot tell.
pub(super) fn legacy_limits<I: Io + ?Sized>(ctx: &I) -> Option<crate::plan::Limits> {
    let mut live = Live::default();
    ctx.legacy_live(&mut live);
    live.legacy_limits()
}

/// The verification of `path` from the live player: its pose, velocity, sprint and food (and
/// its movement state: 26.x all of it, 1.8 – 1.16 effects and movement speed), so the check
/// runs what the follower will run.
pub(super) fn new_sim<I: Io + ?Sized>(ctx: &I, path: &Path, cfg: &ControllerConfig) -> Simulation {
    let mut live = Live::default();
    #[cfg(ghast_modern)]
    if let Some(p) = ctx.modern_player() {
        live.set_modern(p);
    }
    ctx.legacy_live(&mut live);
    Simulation::from_player(path, cfg, &ctx.observation(), &live)
}
