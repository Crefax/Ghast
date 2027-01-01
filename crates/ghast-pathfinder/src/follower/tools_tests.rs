//! The follower's hotbar: the best tool selected before a dig (never during one), digs priced
//! by the tools, blocks to build with taken from the hotbar in slot order, a plan never placing
//! more blocks than the hotbar holds.

use super::sim_io::{SimIo, SimKit, run};
use super::{FollowConfig, FollowStatus, Follower};
use crate::Goal;
use crate::physics::{P18, P264, Physics};
use crate::plan::{Config, DigCost, Pathfinder};
use crate::world::BlockSource;

/// Test items: a pickaxe, dirt, cobblestone and a valuable block.
const PICK: u16 = 2;
const DIRT: u16 = 3;
const COBBLE: u16 = 4;
const GOLD: u16 = 7;

#[derive(Clone, Copy)]
struct Ids {
    stone: u32,
    planks: u32,
    bedrock: u32,
}

const IDS_1_8: Ids = Ids {
    stone: 1 << 4,
    planks: 5 << 4,
    bedrock: 7 << 4,
};

fn ids_26_4() -> Ids {
    let id = |s: &str| u32::from(ghast_data::v26_4::BlockState::parse(s).unwrap().id());
    Ids {
        stone: id("stone"),
        planks: id("oak_planks"),
        bedrock: id("bedrock"),
    }
}

/// Break ticks: stone 23 with the pickaxe, 150 by hand (not harvestable); planks 60 with
/// anything.
fn ticks(ids: Ids, item: u16, raw: u32) -> Option<f64> {
    if raw == ids.stone {
        Some(if item == PICK { 23.0 } else { 150.0 })
    } else if raw == ids.planks {
        Some(60.0)
    } else {
        None
    }
}

fn ticks_1_8(item: u16, raw: u32) -> Option<f64> {
    ticks(IDS_1_8, item, raw)
}

fn ticks_26_4(item: u16, raw: u32) -> Option<f64> {
    ticks(ids_26_4(), item, raw)
}

fn block(item: u16) -> Option<&'static str> {
    match item {
        DIRT => Some("dirt"),
        COBBLE => Some("cobblestone"),
        GOLD => Some("gold_block"),
        _ => None,
    }
}

/// A stone floor; a bedrock wall at x = 3 across the loaded terrain with two stone blocks on
/// the line z = 0 and two planks at z = 3.
fn wall<W>(ids: Ids, mut fill: impl FnMut([i32; 3], [i32; 3], u32) -> W) {
    fill([-32, 63, -32], [31, 63, 31], ids.stone);
    fill([3, 64, -32], [3, 80, 31], ids.bedrock);
    fill([3, 64, 0], [3, 65, 0], ids.stone);
    fill([3, 64, 3], [3, 65, 3], ids.planks);
}

fn dig_cfg() -> Config {
    Config::default().with_dig(Some(DigCost::default()))
}

/// Runs to the far side of [`wall`] with `slots`; returns the kit and where the digs were.
fn dig_run<P: Physics, W: BlockSource>(
    w: &W,
    slots: &[(u16, u32)],
    ticks: fn(u16, u32) -> Option<f64>,
    follow: FollowConfig,
) -> (SimKit, Vec<i32>) {
    let mut io = SimIo::<P, _>::new(w, [0.5, 64.0, 0.5]);
    io.kit = Some(SimKit::new(slots, ticks, block));
    let f = Follower::new(Pathfinder::new(dig_cfg()), follow);
    let status = run(&mut io, f, Goal::Block([6, 64, 0]), 3000);
    assert_eq!(
        status,
        FollowStatus::Arrived,
        "{:?} {:?}",
        P::VERSION,
        io.feet()
    );
    let mut zs: Vec<i32> = io.world.set.keys().map(|p| p[2]).collect();
    zs.sort_unstable();
    zs.dedup();
    (io.kit.take().expect("kit"), zs)
}

fn tools<P: Physics, W: BlockSource>(w: &W, ticks: fn(u16, u32) -> Option<f64>) {
    let v = P::VERSION;
    // A pickaxe in slot 4: selected once, before the first dig; the stone on the line.
    let (k, zs) = dig_run::<P, W>(
        w,
        &[(DIRT, 16), (0, 0), (0, 0), (0, 0), (PICK, 1)],
        ticks,
        FollowConfig::default(),
    );
    assert_eq!(zs, [0], "{v:?}: dug through");
    assert_eq!(k.selects, [4], "{v:?}");
    assert_eq!(k.dug_with, [4, 4], "{v:?}");
    assert_eq!(k.mid_dig, 0, "{v:?}");
    // No pickaxe: the planks to the side, with the held item (no switch: nothing is faster).
    let (k, zs) = dig_run::<P, W>(w, &[(DIRT, 16)], ticks, FollowConfig::default());
    assert_eq!(zs, [3], "{v:?}: dug through");
    assert!(k.selects.is_empty(), "{v:?}: {:?}", k.selects);
    assert_eq!(k.dug_with, [0, 0], "{v:?}");
    // Tools off: the linear estimate takes the stone, dug with the held dirt.
    let off = FollowConfig::default().with_tools(false);
    let (k, zs) = dig_run::<P, W>(
        w,
        &[(DIRT, 16), (0, 0), (0, 0), (0, 0), (PICK, 1)],
        ticks,
        off,
    );
    assert_eq!(zs, [0], "{v:?}: dug through");
    assert!(k.selects.is_empty(), "{v:?}");
    assert_eq!(k.dug_with, [0, 0], "{v:?}");
}

#[test]
fn best_tool_before_each_dig() {
    let mut w = super::sim_io::flat(2);
    wall(IDS_1_8, |a, b, r| w.fill_raw(a, b, r as u16));
    tools::<P18, _>(&w, ticks_1_8);
    let mut m = ghast_physics::modern::memory_world_26_4();
    m.load_chunks(-2, -2, 2, 2);
    wall(ids_26_4(), |a, b, r| m.fill_raw(a, b, r as u16));
    tools::<P264, _>(&m, ticks_26_4);
}

/// A five-wide gap over the void, the goal behind it.
fn gap<W>(stone: u32, mut fill: impl FnMut([i32; 3], [i32; 3], u32) -> W) {
    fill([-8, 63, -8], [1, 63, 8], stone);
    fill([7, 63, -8], [14, 63, 8], stone);
}

/// Bridges the gap holding `slots` (slot 0 selected): the status, the kit and the places.
fn bridge_run<P: Physics, W: BlockSource>(
    w: &W,
    slots: &[(u16, u32)],
) -> (FollowStatus, SimKit, u32) {
    let cfg = Config::default().with_place(Some(20.0)).with_parkour(false);
    let mut io = SimIo::<P, _>::new(w, [0.5, 64.0, 0.5]);
    io.kit = Some(SimKit::new(slots, |_, _| None, block));
    let f = Follower::new(Pathfinder::new(cfg), FollowConfig::default());
    let status = run(&mut io, f, Goal::Block([9, 64, 0]), 3000);
    assert_eq!(io.overlapping, 0, "{:?}", P::VERSION);
    let places = io.places;
    (status, io.kit.take().expect("kit"), places)
}

fn bridges<P: Physics, W: BlockSource>(w: &W) {
    let v = P::VERSION;
    // A pickaxe held, 3 cobblestone and 5 dirt: cobblestone first, then dirt.
    let (s, k, places) = bridge_run::<P, W>(
        w,
        &[(PICK, 1), (0, 0), (COBBLE, 3), (0, 0), (0, 0), (DIRT, 5)],
    );
    assert_eq!(s, FollowStatus::Arrived, "{v:?}");
    assert_eq!(places, 5, "{v:?}");
    assert_eq!(k.selects, [2, 5], "{v:?}");
    assert_eq!(k.bad_places, 0, "{v:?}");
    assert_eq!((k.hotbar[2].1, k.hotbar[5].1), (0, 3), "{v:?}");
    // A held full cube is used first whatever its name, then the throwaway blocks.
    let (s, k, places) = bridge_run::<P, W>(w, &[(GOLD, 2), (COBBLE, 3)]);
    assert_eq!(s, FollowStatus::Arrived, "{v:?}");
    assert_eq!(places, 5, "{v:?}");
    assert_eq!(k.selects, [1], "{v:?}");
    // Three blocks only: no bridge is planned, nothing clicked with the pickaxe.
    let (s, k, places) = bridge_run::<P, W>(w, &[(PICK, 1), (COBBLE, 3)]);
    assert_ne!(s, FollowStatus::Arrived, "{v:?}");
    assert!(places <= 3, "{v:?}: {places}");
    assert_eq!(k.bad_places, 0, "{v:?}");
}

#[test]
fn bridge_with_the_hotbar_blocks() {
    let mut w = ghast_physics::v1_8::memory_world();
    w.load_chunks(-2, -2, 2, 2);
    gap(IDS_1_8.stone, |a, b, r| w.fill_raw(a, b, r as u16));
    bridges::<P18, _>(&w);
    let mut m = ghast_physics::modern::memory_world_26_4();
    m.load_chunks(-2, -2, 2, 2);
    gap(ids_26_4().stone, |a, b, r| m.fill_raw(a, b, r as u16));
    bridges::<P264, _>(&m);
}

/// Drives `f` to `goal`: the status and the ticks.
fn drive<P: Physics, W: BlockSource>(
    io: &mut SimIo<'_, P, W>,
    f: &mut Follower,
    goal: Goal,
    max: u32,
) -> (FollowStatus, u32) {
    f.goto(goal);
    let mut status = FollowStatus::Moving;
    let mut ticks = 0;
    for _ in 0..max {
        status = f.step(io);
        ticks += 1;
        if status != FollowStatus::Moving {
            break;
        }
        io.advance();
    }
    (status, ticks)
}

/// The stone on the line through [`wall`] is protected (the server puts it back after every
/// dig): dug at most twice, then the way through the planks.
fn protected_dig<P: Physics, W: BlockSource>(w: &W) {
    // The answer after the prediction's ack (26.x), and a block change one tick after the
    // break, while the controller still wants the block (the held button on it goes on).
    protected_dig_after::<P, W>(w, 4, 3);
    protected_dig_after::<P, W>(w, 0, 1);
}

fn protected_dig_after<P: Physics, W: BlockSource>(w: &W, ack: u32, back: u32) {
    let v = P::VERSION;
    let mut io = SimIo::<P, _>::new(w, [0.5, 64.0, 0.5]);
    io.ack_delay = ack;
    io.refuse_delay = back;
    io.protected = vec![[3, 64, 0], [3, 65, 0]];
    let mut f = Follower::new(Pathfinder::new(dig_cfg()), FollowConfig::default());
    let (s, ticks) = drive(&mut io, &mut f, Goal::Block([6, 64, 0]), 4000);
    assert_eq!(
        s,
        FollowStatus::Arrived,
        "{v:?}: {:?} {:?}",
        io.feet(),
        f.stats()
    );
    assert!(f.stats().refused >= 1, "{v:?}: {:?}", f.stats());
    // Two digs of a protected block at most (each counted per block), then the planks.
    assert!(io.digs <= 2 * 2 + 2, "{v:?} back {back}: {} digs", io.digs);
    assert!(ticks < 2000, "{v:?}: {ticks} ticks");
    assert_eq!(io.early_starts, 0, "{v:?} back {back}");
}

/// A tunnel of five stone blocks two high dug with a pickaxe: every dig starts no sooner after
/// the last finish than a held button allows (the client's hit delay); instant blocks go one
/// after the other without it.
fn cadence<P: Physics, W: BlockSource>(w: &W, instant: bool) -> (u32, u32) {
    let v = P::VERSION;
    let mut io = SimIo::<P, _>::new(w, [0.5, 64.0, 0.5]);
    let t: fn(u16, u32) -> Option<f64> = if instant {
        |_, _| Some(1.0)
    } else {
        |item, _| Some(if item == PICK { 23.0 } else { 150.0 })
    };
    io.kit = Some(SimKit::new(&[(PICK, 1)], t, block));
    let mut f = Follower::new(Pathfinder::new(dig_cfg()), FollowConfig::default());
    let (s, ticks) = drive(&mut io, &mut f, Goal::Block([8, 64, 0]), 4000);
    assert_eq!(s, FollowStatus::Arrived, "{v:?}: {:?}", f.stats());
    assert_eq!(io.digs, 10, "{v:?}");
    assert_eq!(io.early_starts, 0, "{v:?} instant {instant}");
    (ticks, io.starts)
}

/// Stone floor, bedrock around a corridor at z = 0 filled with stone from x = 2 to 6.
fn tunnel<W>(ids: Ids, mut fill: impl FnMut([i32; 3], [i32; 3], u32) -> W) {
    fill([-32, 63, -32], [31, 63, 31], ids.stone);
    fill([-4, 64, -2], [12, 66, 2], ids.bedrock);
    fill([-1, 64, 0], [9, 65, 0], 0);
    fill([2, 64, 0], [6, 65, 0], ids.stone);
}

/// Up a staircase through solid stone by hand (150 ticks a block): each step up digs three
/// blocks, longer than the default 400 work ticks; the step's limit follows the break ticks,
/// so no step is given up as stuck.
fn hand_stairs<P: Physics, W: BlockSource>(w: &W) {
    let v = P::VERSION;
    let mut io = SimIo::<P, _>::new(w, [0.5, 64.0, 0.5]);
    io.kit = Some(SimKit::new(
        &[(DIRT, 1)],
        |_, raw| Some(if raw == 0 { 0.0 } else { 150.0 }),
        block,
    ));
    let mut f = Follower::new(Pathfinder::new(dig_cfg()), FollowConfig::default());
    let (s, ticks) = drive(&mut io, &mut f, Goal::Block([1, 65, 0]), 6000);
    assert_eq!(s, FollowStatus::Arrived, "{v:?}: {:?}", f.stats());
    assert_eq!(f.stats().replans, 0, "{v:?}: {:?} {ticks}", f.stats());
}

/// A pocket at the origin in three layers of stone (air above them: the jump arc's room).
fn solid<W>(ids: Ids, mut fill: impl FnMut([i32; 3], [i32; 3], u32) -> W) {
    fill([-32, 63, -32], [31, 63, 31], ids.stone);
    fill([-3, 64, -3], [8, 66, 3], ids.stone);
    fill([0, 64, 0], [0, 65, 0], 0);
}

#[test]
fn long_digs_are_not_stuck() {
    let mut w = super::sim_io::flat(2);
    solid(IDS_1_8, |a, b, r| w.fill_raw(a, b, r as u16));
    hand_stairs::<P18, _>(&w);
    let mut m = ghast_physics::modern::memory_world_26_4();
    m.load_chunks(-2, -2, 2, 2);
    solid(ids_26_4(), |a, b, r| m.fill_raw(a, b, r as u16));
    hand_stairs::<P264, _>(&m);
}

#[test]
fn digs_wait_the_hit_delay() {
    let mut w = super::sim_io::flat(2);
    tunnel(IDS_1_8, |a, b, r| w.fill_raw(a, b, r as u16));
    let (slow, _) = cadence::<P18, _>(&w, false);
    let (fast, starts) = cadence::<P18, _>(&w, true);
    assert_eq!(starts, 10);
    assert!(fast < slow, "{fast} {slow}");
    let mut m = ghast_physics::modern::memory_world_26_4();
    m.load_chunks(-2, -2, 2, 2);
    tunnel(ids_26_4(), |a, b, r| m.fill_raw(a, b, r as u16));
    cadence::<P264, _>(&m, false);
    cadence::<P264, _>(&m, true);
}

#[test]
fn refused_digs_are_avoided() {
    let mut w = super::sim_io::flat(2);
    wall(IDS_1_8, |a, b, r| w.fill_raw(a, b, r as u16));
    protected_dig::<P18, _>(&w);
    let mut m = ghast_physics::modern::memory_world_26_4();
    m.load_chunks(-2, -2, 2, 2);
    wall(ids_26_4(), |a, b, r| m.fill_raw(a, b, r as u16));
    protected_dig::<P264, _>(&m);
}

/// The first bridge cell on the line over a three-wide gap is protected (places into it are
/// sent, nothing appears): placed into twice at most, then a bridge beside it.
fn protected_place<P: Physics, W: BlockSource>(w: &W) {
    let v = P::VERSION;
    let cfg = Config::default().with_place(Some(20.0)).with_parkour(false);
    let mut io = SimIo::<P, _>::new(w, [0.5, 64.0, 0.5]);
    io.protected = vec![[2, 63, 0]];
    let mut f = Follower::new(Pathfinder::new(cfg), FollowConfig::default());
    let (s, ticks) = drive(&mut io, &mut f, Goal::Block([7, 64, 0]), 4000);
    assert_eq!(
        s,
        FollowStatus::Arrived,
        "{v:?}: {:?} {:?}",
        io.feet(),
        f.stats()
    );
    assert!(f.stats().refused >= 1, "{v:?}: {:?}", f.stats());
    assert!(io.places <= 2 + 4, "{v:?}: {} places", io.places);
    assert!(ticks < 2000, "{v:?}: {ticks} ticks");
}

#[test]
fn refused_places_are_avoided() {
    let mut w = ghast_physics::v1_8::memory_world();
    w.load_chunks(-2, -2, 2, 2);
    w.fill_raw([-8, 63, -8], [1, 63, 8], IDS_1_8.stone as u16);
    w.fill_raw([5, 63, -8], [12, 63, 8], IDS_1_8.stone as u16);
    protected_place::<P18, _>(&w);
    let stone = ids_26_4().stone as u16;
    let mut m = ghast_physics::modern::memory_world_26_4();
    m.load_chunks(-2, -2, 2, 2);
    m.fill_raw([-8, 63, -8], [1, 63, 8], stone);
    m.fill_raw([5, 63, -8], [12, 63, 8], stone);
    protected_place::<P264, _>(&m);
}

/// A block that opens under a right click: nothing can be placed on top of it without sneaking.
fn over_a_container<P: Physics>() {
    let v = P::VERSION;
    let raw = |name: &str| v.block_state(name).unwrap();
    let (stone, table) = (raw("stone"), raw("crafting_table"));
    let cfg = Config::default().with_place(Some(1.0)).with_parkour(false);
    let go = |w: &crate::MemorySource, goal: [i32; 3]| {
        let mut io = SimIo::<P, _>::new(w, [0.5, 64.0, 0.5]);
        io.activates = vec![table];
        let f = Follower::new(Pathfinder::new(cfg.clone()), FollowConfig::default());
        let status = run(&mut io, f, Goal::Block(goal), 1500);
        assert_eq!(
            status,
            FollowStatus::Arrived,
            "{v:?} {goal:?}: {:?}",
            io.feet()
        );
        assert_eq!(io.activated, 0, "{v:?} {goal:?}: a click on the table");
        io.places
    };
    // Towering up from it: the tower stands beside it.
    let mut w = crate::MemorySource::new();
    w.fill([-8, 63, -8], [8, 63, 8], stone);
    w.set([0, 63, 0], table);
    assert!(go(&w, [0, 67, 0]) > 0, "{v:?}");
    // Bridging from it, over the void: sneaking, a click places the block.
    let mut w = crate::MemorySource::new();
    w.fill([-2, 63, 0], [2, 63, 0], table);
    w.fill([5, 63, 0], [8, 63, 0], stone);
    assert!(go(&w, [6, 64, 0]) >= 2, "{v:?}");
    // Filling the hole above it, in a passage one block wide and two high.
    let mut w = crate::MemorySource::new();
    w.fill([-3, 61, -2], [9, 67, 2], stone);
    w.fill([-2, 64, 0], [8, 65, 0], 0);
    w.set([3, 63, 0], 0);
    w.set([3, 62, 0], table);
    go(&w, [6, 64, 0]);
}

#[test]
fn nothing_is_placed_on_a_block_that_opens() {
    over_a_container::<P18>();
    over_a_container::<P264>();
}
