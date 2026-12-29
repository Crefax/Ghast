//! Pausing the follower for someone else and resuming it: [`Follower::can_pause`] says yes only
//! when letting go of every key leaves the player at rest on safe ground (checked here against
//! the simulated client's own player, run on with the keys released), a pause releases the
//! controls and touches none while it lasts, and a resume plans on from wherever the player is,
//! with what the follower learned kept. [`Follower::stop`] at the same moments: it lets go of
//! everything, and the next goal is reached from there. On 1.8.9, 1.16.5 and 26.4.

use std::time::{Duration, Instant};

use ghast_physics::Keys;

use super::sim_io::SimIo;
use super::{FollowConfig, FollowError, FollowStatus, Follower, Io, touches_hazard};
use crate::class::flag;
use crate::physics::{P16, P18, P264, Physics, SourceView};
use crate::plan::{Config, Pathfinder};
use crate::world::BlockSource;
use crate::{Budget, Goal};

#[derive(Clone, Copy)]
struct Ids {
    stone: u16,
    dirt: u16,
    lava: u16,
    water: u16,
    /// A ladder on the west face of the block east of it (facing west).
    ladder: u16,
}

const IDS_1_8: Ids = Ids {
    stone: 1 << 4,
    dirt: 3 << 4,
    lava: 11 << 4,
    water: 9 << 4,
    ladder: (65 << 4) | 4,
};

fn ids_1_16_5() -> Ids {
    use ghast_data::v1_16_5::{Block, Property};
    let id = |s: &str| Block::from_name(s).unwrap().default_state().id();
    Ids {
        stone: id("stone"),
        dirt: id("dirt"),
        lava: id("lava"),
        water: id("water"),
        ladder: Block::from_name("ladder")
            .unwrap()
            .default_state()
            .with(Property::from_name("facing").unwrap(), "west")
            .unwrap()
            .id(),
    }
}

fn ids_26_4() -> Ids {
    let id = |s: &str| ghast_data::v26_4::BlockState::parse(s).unwrap().id();
    Ids {
        stone: id("stone"),
        dirt: id("dirt"),
        lava: id("lava"),
        water: id("water"),
        ladder: id("ladder[facing=west]"),
    }
}

/// A `fill_raw` of a world.
type Fill<'a> = &'a mut dyn FnMut([i32; 3], [i32; 3], u16);

/// Runs `f18`, `f16` and `f26` on a 1.8.9, a 1.16.5 and a 26.4 world (chunks -2..=2, empty),
/// each filled by `build`.
fn each(
    build: impl Fn(Ids, Fill<'_>),
    f18: impl FnOnce(&ghast_physics::v1_8::MemoryWorld),
    f16: impl FnOnce(&ghast_physics::v1_16_5::MemoryWorld),
    f26: impl FnOnce(&ghast_physics::modern::MemoryWorld264),
) {
    let mut w = ghast_physics::v1_8::memory_world();
    w.load_chunks(-2, -2, 2, 2);
    build(IDS_1_8, &mut |a, b, r| w.fill_raw(a, b, r));
    f18(&w);
    let mut w = ghast_physics::v1_16_5::memory_world();
    w.load_chunks(-2, -2, 2, 2);
    build(ids_1_16_5(), &mut |a, b, r| w.fill_raw(a, b, r));
    f16(&w);
    let mut w = ghast_physics::modern::memory_world_26_4();
    w.load_chunks(-2, -2, 2, 2);
    build(ids_26_4(), &mut |a, b, r| w.fill_raw(a, b, r));
    f26(&w);
}

/// `$f::<P, _>(world, version name, args...)` on every version of [`each`].
macro_rules! on_all {
    ($build:expr, $f:ident $(, $arg:expr)*) => {
        each(
            $build,
            |w| $f::<P18, _>(w, "1.8.9" $(, $arg)*),
            |w| $f::<P16, _>(w, "1.16.5" $(, $arg)*),
            |w| $f::<P264, _>(w, "26.4" $(, $arg)*),
        )
    };
}

/// The simulated client's own player run on with every key released for 60 ticks: at rest
/// on the ground at the end, never more than 0.6 below its highest point, never in lava or a
/// hazard block, its eyes out of water at rest.
fn really_safe<P: Physics, W: BlockSource>(io: &SimIo<'_, P, W>) -> bool {
    let view = SourceView::<P, _>::new(&io.world);
    let t = crate::class::table(P::VERSION);
    let mut s = io.state;
    let o0 = P::observe(&s);
    let mut top = o0.pos[1];
    for _ in 0..60 {
        P::tick(&mut s, Keys::NONE, o0.yaw, o0.pitch, &view);
        let o = P::observe(&s);
        top = top.max(o.pos[1]);
        if top - o.pos[1] > 0.6 + 1e-9 || touches_hazard(t, &io.world, o.pos) {
            return false;
        }
    }
    let o = P::observe(&s);
    let eyes = [
        o.pos[0].floor() as i32,
        (o.pos[1] + 1.62).floor() as i32,
        o.pos[2].floor() as i32,
    ];
    o.on_ground && o.vel[0].hypot(o.vel[2]) < 0.003 && !io.class(eyes).has(flag::WATER)
}

/// The feet block of the simulated player.
fn feet_block<P: Physics, W: BlockSource>(io: &SimIo<'_, P, W>) -> [i32; 3] {
    let p = io.feet();
    [
        p[0].floor() as i32,
        p[1].floor() as i32,
        p[2].floor() as i32,
    ]
}

/// How a run asks for the pause.
#[derive(Clone, Copy, Default)]
struct Opts {
    /// [`Follower::set_braking`] once the pause is wanted.
    brake: bool,
    /// Pause at once when wanted, whatever [`Follower::can_pause`] says.
    force: bool,
    /// Ticks the pause lasts.
    hold: u32,
    /// [`FollowConfig::with_max_busy_ticks`].
    busy_limit: Option<u32>,
    /// The pathfinder's configuration: dig, place, parkour off.
    dig: bool,
    place: bool,
}

/// What a run saw.
#[derive(Debug, Default)]
struct Report {
    status: Option<FollowStatus>,
    /// Tick the pause began.
    paused_at: Option<u32>,
    /// Tick the pause was first wanted.
    wanted_at: Option<u32>,
    /// The player sprinted when the pause was wanted.
    sprinting: bool,
    /// Ticks in a state the scenario forbids pausing in.
    forbidden: u32,
    /// Ticks [`Follower::can_pause`] said yes.
    yes: u32,
    asks: u32,
    cost: Duration,
    worst: Duration,
    hurts: u32,
}

/// Follows `goal` from `start`, asking [`Follower::can_pause`] before every tick: every yes
/// must be [`really_safe`], and no yes may come while `forbid` holds. Once `want` holds, it
/// pauses at the first yes (or at once with [`Opts::force`]) for [`Opts::hold`] ticks, during
/// which the follower must touch no control (and the player must stay put unless forced),
/// calls `during` at the pause's start, then resumes.
#[allow(clippy::too_many_arguments)]
fn run<P: Physics, W: BlockSource>(
    w: &W,
    name: &str,
    start: [f64; 3],
    goal: Goal,
    opts: Opts,
    mut want: impl FnMut(&SimIo<'_, P, W>, &Follower) -> bool,
    mut forbid: impl FnMut(&SimIo<'_, P, W>, &Follower) -> bool,
    mut during: impl FnMut(&mut SimIo<'_, P, W>),
) -> Report {
    let mut cfg = Config::default();
    if opts.dig {
        cfg = cfg.with_dig(Some(crate::DigCost {
            base: 8.0,
            ticks_per_hardness: 30.0,
            max_hardness: 1.0,
        }));
    }
    if opts.place {
        cfg = cfg.with_place(Some(20.0)).with_parkour(false);
    }
    let fcfg = FollowConfig::default()
        .with_budget(Budget::nodes(20_000))
        .with_max_busy_ticks(opts.busy_limit);
    let mut f = Follower::new(Pathfinder::new(cfg), fcfg);
    f.goto(goal);
    let mut io = SimIo::<P, W>::new(w, start);
    let mut r = Report::default();
    let mut status = FollowStatus::Moving;
    for tick in 0..4000u32 {
        let t0 = Instant::now();
        let yes = f.can_pause_io(&io);
        let dt = t0.elapsed();
        r.cost += dt;
        r.worst = r.worst.max(dt);
        r.asks += 1;
        if yes {
            r.yes += 1;
            assert!(
                really_safe(&io),
                "{name}: may pause at tick {tick}, but letting go is not safe: {:?} vel {:?}",
                io.feet(),
                io.observation().vel
            );
        }
        if forbid(&io, &f) {
            r.forbidden += 1;
            assert!(
                !yes,
                "{name}: may pause at tick {tick} in a forbidden state: {:?}",
                io.feet()
            );
        }
        if r.paused_at.is_none() && r.wanted_at.is_none() && want(&io, &f) {
            r.wanted_at = Some(tick);
            r.sprinting = io.observation().sprinting;
            if opts.brake {
                f.set_braking(true);
            }
        }
        if r.wanted_at.is_some() && r.paused_at.is_none() && (yes || opts.force) {
            r.paused_at = Some(tick);
            let at = io.observation();
            let hurts = io.hurts;
            f.pause_io(&mut io);
            assert!(f.is_paused(), "{name}");
            assert_eq!(io.keys, Keys::NONE, "{name}: keys held after the pause");
            assert!(!io.left_button(), "{name}: button held after the pause");
            during(&mut io);
            for _ in 0..opts.hold {
                let s = f.step(&mut io);
                assert_eq!(s, FollowStatus::Moving, "{name}: paused tick");
                assert_eq!(io.keys, Keys::NONE, "{name}: a paused tick set keys");
                assert!(
                    !io.left_button(),
                    "{name}: a paused tick pressed the button"
                );
                io.advance();
            }
            if !opts.force {
                let o = io.observation();
                // At rest where it let go (or a little lower: it let go stepping up a slab
                // or out of the water, say).
                assert!(
                    o.on_ground
                        && o.vel[0].hypot(o.vel[2]) < 0.003
                        && (at.pos[1] - o.pos[1]).abs() <= 0.6 + 1e-9,
                    "{name}: the paused player did not stay put: {:?} -> {:?}",
                    at.pos,
                    o.pos
                );
                assert_eq!(io.hurts, hurts, "{name}: hurt while paused");
            }
            f.resume();
            assert!(!f.is_paused() && !f.braking(), "{name}");
        }
        status = f.step(&mut io);
        if status != FollowStatus::Moving {
            break;
        }
        io.advance();
    }
    r.status = Some(status);
    r.hurts = io.hurts;
    eprintln!(
        "{name}: {status:?}, wanted at {:?}, paused at {:?}, {} yes of {} asks, {} forbidden, \
         ask {:?} mean / {:?} worst, {:?}",
        r.wanted_at,
        r.paused_at,
        r.yes,
        r.asks,
        r.forbidden,
        r.cost / r.asks.max(1),
        r.worst,
        f.stats()
    );
    r
}

fn never<P: Physics, W: BlockSource>(_: &SimIo<'_, P, W>, _: &Follower) -> bool {
    false
}

fn nothing<P: Physics, W: BlockSource>(_: &mut SimIo<'_, P, W>) {}

fn arrived(name: &str, r: &Report) {
    assert_eq!(r.status, Some(FollowStatus::Arrived), "{name}: {r:?}");
    assert_eq!(r.hurts, 0, "{name}: hurt on the way");
}

/// A stone floor (y 63) over x -8..=40, z -6..=6.
fn flat_course(ids: Ids, fill: Fill<'_>) {
    fill([-8, 63, -6], [40, 63, 6], ids.stone);
}

/// Sprinting on flat ground: the pause comes at once (the slide stays on the floor) and lasts
/// 400 ticks with a busy limit of 20; meanwhile the player is moved and a wall goes up across
/// the way. The resumed follower plans from where the player is and arrives.
fn flat_sprint<P: Physics, W: BlockSource>(w: &W, version: &str) {
    let name = format!("{version} flat");
    let stone = match version {
        "1.8.9" => IDS_1_8.stone,
        "1.16.5" => ids_1_16_5().stone,
        _ => ids_26_4().stone,
    };
    let opts = Opts {
        hold: 400,
        busy_limit: Some(20),
        ..Opts::default()
    };
    let r = run::<P, W>(
        w,
        &name,
        [0.5, 64.0, 0.5],
        Goal::Block([36, 64, 0]),
        opts,
        |io, _| io.feet()[0] > 8.0,
        never,
        |io| {
            for z in -6..=4 {
                io.world.set.insert([20, 64, z], u32::from(stone));
                io.world.set.insert([20, 65, z], u32::from(stone));
            }
            let o = io.observation();
            io.state = P::new_state([3.5, 64.0, -3.5], o.yaw, o.pitch);
            // Someone else opens a window meanwhile, longer than the busy limit.
            io.busy_at = Some((io.ticks..io.ticks + 300, super::Busy::Window));
        },
    );
    arrived(&name, &r);
    assert!(
        r.sprinting,
        "{name}: not sprinting when the pause was wanted"
    );
    assert!(
        r.paused_at.unwrap() <= r.wanted_at.unwrap() + 1,
        "{name}: {r:?}"
    );
}

#[test]
fn pause_while_sprinting_on_flat_ground() {
    on_all!(flat_course, flat_sprint);
}

/// A start platform (x -8..=0, z -3..=3), a one-wide bridge (x 1..=24, z 0) over nothing, and
/// an end platform (x 25..=32); with `lava`, the bridge is a walkway between two rows of lava
/// at the floor's height instead.
fn bridge_course(lava: bool) -> impl Fn(Ids, Fill<'_>) {
    move |ids, fill| {
        fill([-8, 63, -3], [0, 63, 3], ids.stone);
        fill([1, 63, 0], [24, 63, 0], ids.stone);
        fill([25, 63, -3], [32, 63, 3], ids.stone);
        if lava {
            fill([1, 62, -1], [24, 62, 1], ids.stone);
            fill([1, 63, -1], [24, 63, -1], ids.lava);
            fill([1, 63, 1], [24, 63, 1], ids.lava);
        }
    }
}

/// On the bridge: a pause wanted from x 4 on comes only at a moment after which the player
/// really stays on the bridge (or not before the end); with the brake it comes within a few
/// ticks and the player stands on the bridge. Both arrive.
fn bridge<P: Physics, W: BlockSource>(w: &W, version: &str, lava: bool) {
    for brake in [false, true] {
        let name = format!("{version} bridge lava {lava} brake {brake}");
        let opts = Opts {
            brake,
            hold: 60,
            ..Opts::default()
        };
        let r = run::<P, W>(
            w,
            &name,
            [-2.5, 64.0, 0.5],
            Goal::Block([29, 64, 0]),
            opts,
            |io, _| (4.0..20.0).contains(&io.feet()[0]),
            never,
            nothing,
        );
        arrived(&name, &r);
        if brake {
            let (a, p) = (r.wanted_at.unwrap(), r.paused_at.expect("paused"));
            assert!(p <= a + 40, "{name}: braking took {} ticks", p - a);
        }
    }
}

#[test]
fn pause_on_a_one_wide_bridge() {
    on_all!(bridge_course(false), bridge, false);
}

#[test]
fn pause_beside_lava() {
    on_all!(bridge_course(true), bridge, true);
}

/// A one-wide bridge over nothing with a right-angle turn: east along z 0 (x 1..=10), then
/// south along x 10 (z 1..=10) to an end platform.
fn corner_course(ids: Ids, fill: Fill<'_>) {
    fill([-8, 63, -3], [0, 63, 3], ids.stone);
    fill([1, 63, 0], [10, 63, 0], ids.stone);
    fill([10, 63, 1], [10, 63, 10], ids.stone);
    fill([7, 63, 11], [13, 63, 16], ids.stone);
}

/// Toward the corner the player runs at the bridge's end: letting go there slides it off, so
/// the pause waits (and never comes at an unsafe moment); with the brake it comes within a
/// few ticks, sneaking to a stop at the edge.
fn corner<P: Physics, W: BlockSource>(w: &W, version: &str) {
    for brake in [false, true] {
        let name = format!("{version} corner brake {brake}");
        let r = run::<P, W>(
            w,
            &name,
            [-2.5, 64.0, 0.5],
            Goal::Block([10, 64, 14]),
            Opts {
                brake,
                hold: 60,
                ..Opts::default()
            },
            |io, _| io.feet()[0] > 7.0 && io.feet()[2] < 0.9,
            never,
            nothing,
        );
        arrived(&name, &r);
        let (a, p) = (r.wanted_at.unwrap(), r.paused_at.expect("paused"));
        if brake {
            assert!(p <= a + 40, "{name}: braking took {} ticks", p - a);
        }
    }
}

#[test]
fn brake_before_a_corner() {
    on_all!(corner_course, corner);
}

/// The brake on its own, without a pause: a sprinting player is stopped (sneak held, no
/// movement key, the follower still moving toward its goal), then the brake comes off and the
/// walk goes on to the goal.
fn brake_alone<P: Physics, W: BlockSource>(w: &W, version: &str) {
    let name = format!("{version} brake alone");
    let mut f = Follower::new(
        Pathfinder::new(Config::default()),
        FollowConfig::default().with_budget(Budget::nodes(20_000)),
    );
    f.goto(Goal::Block([36, 64, 0]));
    let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
    while io.feet()[0] < 8.0 {
        assert_eq!(f.step(&mut io), FollowStatus::Moving, "{name}");
        io.advance();
        assert!(io.ticks < 200, "{name}: no progress");
    }
    assert!(io.observation().sprinting, "{name}: not sprinting");
    f.set_braking(true);
    for _ in 0..30 {
        assert_eq!(f.step(&mut io), FollowStatus::Moving, "{name}");
        io.advance();
    }
    assert!(f.hold.braked, "{name}: not held");
    let sneak = Keys {
        sneak: true,
        ..Keys::NONE
    };
    assert_eq!(io.keys, sneak, "{name}: keys while held");
    let o = io.observation();
    assert!(
        o.on_ground && o.vel[0].hypot(o.vel[2]) < 0.003,
        "{name}: not at rest: {o:?}"
    );
    assert!(f.can_pause_io(&io), "{name}");
    let plans = f.plans();
    f.set_braking(false);
    let mut status = FollowStatus::Moving;
    for _ in 0..1000 {
        status = f.step(&mut io);
        if status != FollowStatus::Moving {
            break;
        }
        io.advance();
    }
    assert_eq!(status, FollowStatus::Arrived, "{name}: {:?}", io.feet());
    assert!(f.plans() > plans, "{name}: no fresh plan after the brake");
}

#[test]
fn brake_without_a_pause() {
    on_all!(flat_course, brake_alone);
}

/// A corridor (floor z -1..=1, walls at z ±2) with a gap of `GAP` over lava at x 10.., the
/// floor going on past it; goal (20, 64, 0).
const GAP: i32 = 2;

fn gap_course(ids: Ids, fill: Fill<'_>) {
    fill([-8, 63, -3], [30, 63, 3], ids.stone);
    fill([-8, 56, -2], [30, 67, -2], ids.stone);
    fill([-8, 56, 2], [30, 67, 2], ids.stone);
    fill([10, 55, -1], [9 + GAP, 63, 1], 0);
    fill([10, 55, -1], [9 + GAP, 55, 1], ids.lava);
}

/// A gap jump: no pause from the run-up to the landing (refused while the jump is under way
/// or the player is in the air over the gap); one wanted at the run-up comes after the landing.
fn gap_jump<P: Physics, W: BlockSource>(w: &W, version: &str) {
    let name = format!("{version} gap jump");
    let jumping = |_: &SimIo<'_, P, W>, f: &Follower| {
        f.path().is_some_and(|p| {
            f.ctrl().is_some_and(|c| {
                p.steps
                    .get(c.reached() + 1)
                    .is_some_and(|s| matches!(s.kind, crate::moves::MoveKind::Parkour { .. }))
            })
        })
    };
    let over_gap = |io: &SimIo<'_, P, W>| {
        let x = io.feet()[0];
        !io.observation().on_ground && (9.7..=10.3 + f64::from(GAP)).contains(&x)
    };
    // With the brake, it is held from the run-up on: the jump is finished first.
    for brake in [false, true] {
        let name = format!("{name} brake {brake}");
        let r = run::<P, W>(
            w,
            &name,
            [0.5, 64.0, 0.5],
            Goal::Block([20, 64, 0]),
            Opts {
                hold: 20,
                brake,
                ..Opts::default()
            },
            |io, f| jumping(io, f),
            |io, f| jumping(io, f) || over_gap(io),
            nothing,
        );
        arrived(&name, &r);
        assert!(r.forbidden > 0, "{name}: no gap jump seen");
        let p = r.paused_at.expect("paused");
        assert!(p > r.wanted_at.unwrap(), "{name}: {r:?}");
    }
}

#[test]
fn no_pause_during_a_gap_jump() {
    on_all!(gap_course, gap_jump);
}

/// A floor (z -2..=2) cut by a dirt wall at x 5 (y 64..=66), nothing beside it: the way is
/// dug through.
fn dig_course(ids: Ids, fill: Fill<'_>) {
    fill([-8, 63, -2], [16, 63, 2], ids.stone);
    fill([5, 64, -2], [5, 66, 2], ids.dirt);
}

/// Digging: no pause while the button is held or a dig is under way; one wanted at the first
/// dig comes after the wall is open, and the walk goes on through it.
fn dig<P: Physics, W: BlockSource>(w: &W, version: &str) {
    let name = format!("{version} dig");
    let digging = |io: &SimIo<'_, P, W>, f: &Follower| {
        io.left_button() || f.hands.digging || f.hands.dig_at.is_some()
    };
    let r = run::<P, W>(
        w,
        &name,
        [0.5, 64.0, 0.5],
        Goal::Block([10, 64, 0]),
        Opts {
            dig: true,
            hold: 20,
            ..Opts::default()
        },
        digging,
        digging,
        nothing,
    );
    arrived(&name, &r);
    assert!(r.forbidden > 5, "{name}: no dig seen: {r:?}");
    assert!(r.paused_at.is_some(), "{name}: {r:?}");
}

#[test]
fn no_pause_during_a_dig() {
    on_all!(dig_course, dig);
}

/// Two floors (x -8..=1 and 5..=12) with a gap of three over nothing between them: bridged.
fn place_course(ids: Ids, fill: Fill<'_>) {
    fill([-8, 63, -8], [1, 63, 8], ids.stone);
    fill([5, 63, -8], [12, 63, 8], ids.stone);
}

/// Bridging: no pause while a place waits for its answer or a place job is under way; one
/// wanted at the first place comes at a safe moment, and the bridge is finished after it.
fn place<P: Physics, W: BlockSource>(w: &W, version: &str) {
    let name = format!("{version} place");
    let placing = |_: &SimIo<'_, P, W>, f: &Follower| {
        f.hands.place_wait > 0
            || f.ctrl()
                .is_some_and(|c| c.progress() == crate::control::Progress::Working)
    };
    let r = run::<P, W>(
        w,
        &name,
        [0.5, 64.0, 0.5],
        Goal::Block([7, 64, 0]),
        Opts {
            place: true,
            hold: 20,
            ..Opts::default()
        },
        |_, f| f.hands.place_wait > 0,
        placing,
        nothing,
    );
    arrived(&name, &r);
    assert!(r.forbidden > 0, "{name}: no place seen: {r:?}");
    assert!(r.paused_at.is_some(), "{name}: {r:?}");
}

#[test]
fn no_pause_during_a_placement() {
    on_all!(place_course, place);
}

/// A floor, a 6-high tower (x 3..=5, z -1..=1) with a ladder on its west face (x 2, one block
/// higher than the tower); the goal is on top of it.
fn ladder_course(ids: Ids, fill: Fill<'_>) {
    fill([-8, 63, -8], [12, 63, 8], ids.stone);
    fill([3, 64, -1], [5, 69, 1], ids.stone);
    fill([2, 64, 0], [2, 70, 0], ids.ladder);
}

/// Climbing a ladder: no pause while on it higher than a step above the floor (letting go
/// slides down); one wanted on the ladder comes on top.
fn ladder<P: Physics, W: BlockSource>(w: &W, version: &str) {
    let name = format!("{version} ladder");
    let climbing = |io: &SimIo<'_, P, W>, _: &Follower| {
        !io.observation().on_ground && io.class(feet_block(io)).has(flag::CLIMB)
    };
    let r = run::<P, W>(
        w,
        &name,
        [-3.5, 64.0, 0.5],
        Goal::Block([4, 70, 0]),
        Opts {
            hold: 20,
            ..Opts::default()
        },
        climbing,
        |io, f| climbing(io, f) && io.feet()[1] > 64.7,
        nothing,
    );
    arrived(&name, &r);
    assert!(r.forbidden > 0, "{name}: no climb seen: {r:?}");
    assert!(
        r.paused_at.is_some_and(|p| p > r.wanted_at.unwrap()),
        "{name}: {r:?}"
    );
}

#[test]
fn no_pause_on_a_ladder() {
    on_all!(ladder_course, ladder);
}

/// A 6-deep pool across the whole floor (x 3..=12): swum.
fn water_course(ids: Ids, fill: Fill<'_>) {
    fill([-8, 56, -4], [30, 63, 4], ids.stone);
    fill([3, 58, -4], [12, 63, 4], ids.water);
}

/// Swimming: no pause in deep water (letting go sinks); one wanted in the water comes on the
/// far shore.
fn water<P: Physics, W: BlockSource>(w: &W, version: &str) {
    let name = format!("{version} water");
    let swimming = |io: &SimIo<'_, P, W>, _: &Follower| {
        let [x, y, z] = feet_block(io);
        !io.observation().on_ground
            && io.class([x, y, z]).has(flag::WATER)
            && io.class([x, y - 1, z]).has(flag::WATER)
    };
    let r = run::<P, W>(
        w,
        &name,
        [0.5, 64.0, 0.5],
        Goal::Block([20, 64, 0]),
        Opts {
            hold: 20,
            ..Opts::default()
        },
        swimming,
        swimming,
        nothing,
    );
    arrived(&name, &r);
    assert!(r.forbidden > 0, "{name}: no swim seen: {r:?}");
    assert!(
        r.paused_at.is_some_and(|p| p > r.wanted_at.unwrap()),
        "{name}: {r:?}"
    );
}

#[test]
fn no_pause_in_deep_water() {
    on_all!(water_course, water);
}

/// A step up (x 5.., y 64) on a floor: a jump up on the way.
fn step_course(ids: Ids, fill: Fill<'_>) {
    fill([-8, 63, -4], [30, 63, 4], ids.stone);
    fill([5, 64, -4], [30, 64, 4], ids.stone);
}

/// A pause forced in mid-air (the jump up): the player falls or lands wherever the physics
/// takes it; the resumed follower waits for the landing and arrives.
fn forced<P: Physics, W: BlockSource>(w: &W, version: &str) {
    let name = format!("{version} forced in mid-air");
    let r = run::<P, W>(
        w,
        &name,
        [0.5, 64.0, 0.5],
        Goal::Block([14, 65, 0]),
        Opts {
            force: true,
            hold: 3,
            ..Opts::default()
        },
        |io, _| !io.observation().on_ground,
        never,
        nothing,
    );
    arrived(&name, &r);
    assert!(r.paused_at.is_some(), "{name}: {r:?}");
}

#[test]
fn forced_pause_in_mid_air() {
    on_all!(step_course, forced);
}

/// A move banned by setbacks before the pause stays banned after it: the resumed follower
/// does not try it again.
fn ban<P: Physics, W: BlockSource>(w: &W, version: &str) {
    let name = format!("{version} ban kept");
    let m = ([3, 64, 0], [4, 64, 0]);
    let fcfg = FollowConfig::default().with_budget(Budget::nodes(20_000));
    let mut f = Follower::new(Pathfinder::new(Config::default()), fcfg);
    f.goto(Goal::Block([12, 64, 0]));
    let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
    io.setback_on = Some(m);
    let mut status = FollowStatus::Moving;
    let mut paused = false;
    let mut paths = 0;
    for _ in 0..2000 {
        if paused && let Some(p) = f.path() {
            paths += 1;
            assert!(
                !p.steps.windows(2).any(|s| (s[0].pos, s[1].pos) == m),
                "{name}: a path after the pause takes the banned move"
            );
        }
        if !paused && f.trip.banned.contains(&m) && f.can_pause_io(&io) {
            paused = true;
            f.pause_io(&mut io);
            for _ in 0..30 {
                f.step(&mut io);
                io.advance();
            }
            f.resume();
            assert!(f.trip.banned.contains(&m), "{name}: the ban was lost");
        }
        status = f.step(&mut io);
        if status != FollowStatus::Moving {
            break;
        }
        io.advance();
    }
    eprintln!(
        "{name}: {status:?}, {} setbacks, {:?}",
        io.setbacks,
        f.stats()
    );
    assert_eq!(status, FollowStatus::Arrived, "{name}: {:?}", io.feet());
    assert!(paused, "{name}: the move was never banned");
    assert!(paths > 0, "{name}: no path after the pause");
}

#[test]
fn bans_outlive_a_pause() {
    on_all!(flat_course, ban);
}

/// A death while paused fails the goal without touching the controls.
fn death<P: Physics, W: BlockSource>(w: &W, version: &str) {
    let name = format!("{version} death");
    let mut f = Follower::new(
        Pathfinder::new(Config::default()),
        FollowConfig::default().with_budget(Budget::nodes(20_000)),
    );
    f.goto(Goal::Block([30, 64, 0]));
    let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
    for _ in 0..10 {
        f.step(&mut io);
        io.advance();
    }
    f.pause_io(&mut io);
    let marker = Keys {
        sneak: true,
        ..Keys::NONE
    };
    io.keys = marker;
    assert_eq!(f.step(&mut io), FollowStatus::Moving, "{name}");
    assert_eq!(io.keys, marker, "{name}: a paused tick set keys");
    io.dead = true;
    assert_eq!(
        f.step(&mut io),
        FollowStatus::Failed(FollowError::Interrupted),
        "{name}"
    );
    assert_eq!(
        io.keys, marker,
        "{name}: the failure released another's keys"
    );
}

#[test]
fn death_while_paused() {
    on_all!(flat_course, death);
}

/// Controls taken by force (the hand-over released them): [`Follower::pause_released`] writes
/// nothing, the other owner's keys stay as it set them, and the resumed follower arrives.
fn taken<P: Physics, W: BlockSource>(w: &W, version: &str) {
    let name = format!("{version} taken");
    let mut f = Follower::new(
        Pathfinder::new(Config::default()),
        FollowConfig::default().with_budget(Budget::nodes(20_000)),
    );
    f.goto(Goal::Block([30, 64, 0]));
    let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
    for _ in 0..15 {
        f.step(&mut io);
        io.advance();
    }
    // The other owner: sneaks in place.
    let marker = Keys {
        sneak: true,
        ..Keys::NONE
    };
    io.keys = marker;
    f.pause_released();
    assert!(f.is_paused(), "{name}");
    for _ in 0..40 {
        assert_eq!(f.step(&mut io), FollowStatus::Moving, "{name}");
        assert_eq!(io.keys, marker, "{name}: a paused tick set keys");
        io.advance();
    }
    f.resume();
    let mut status = FollowStatus::Moving;
    for _ in 0..1000 {
        status = f.step(&mut io);
        if status != FollowStatus::Moving {
            break;
        }
        io.advance();
    }
    assert_eq!(status, FollowStatus::Arrived, "{name}: {:?}", io.feet());
}

#[test]
fn pause_after_the_controls_were_taken() {
    on_all!(flat_course, taken);
}

/// How a stopped follower gets its next goal.
#[derive(Clone, Copy, Debug)]
enum Next {
    Goto,
    Retarget,
}

/// Follows `goal` from (0, 64, 0) until `when` holds (it may brake or pause the follower
/// first), stops the follower there, lets five ticks pass and sends it to `next`: stopped, it
/// holds nothing and does nothing; it arrives at `next` unhurt.
fn stopped<P: Physics, W: BlockSource>(
    w: &W,
    name: &str,
    (cfg, budget): (Config, Budget),
    (goal, next, how): (Goal, Goal, Next),
    mut when: impl FnMut(&mut SimIo<'_, P, W>, &mut Follower) -> bool,
) {
    let name = format!("{name} {how:?}");
    let mut f = Follower::new(
        Pathfinder::new(cfg),
        FollowConfig::default().with_budget(budget),
    );
    let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
    f.goto(goal);
    while !when(&mut io, &mut f) {
        assert_eq!(f.step(&mut io), FollowStatus::Moving, "{name}");
        io.advance();
        assert!(io.ticks < 1000, "{name}: no moment to stop at");
    }
    f.stop_io(&mut io);
    assert!(
        f.goal().is_none()
            && f.path().is_none()
            && !f.is_planning()
            && !f.is_paused()
            && !f.braking(),
        "{name}: {f:?}"
    );
    for _ in 0..5 {
        assert_eq!(io.keys, Keys::NONE, "{name}: keys held after the stop");
        assert!(!io.left_button(), "{name}: button held after the stop");
        assert_eq!(f.step(&mut io), FollowStatus::Idle, "{name}");
        io.advance();
    }
    match how {
        Next::Goto => f.goto(next),
        Next::Retarget => f.retarget(next),
    }
    let mut status = FollowStatus::Moving;
    for _ in 0..2000 {
        status = f.step(&mut io);
        if status != FollowStatus::Moving {
            break;
        }
        io.advance();
    }
    assert_eq!(status, FollowStatus::Arrived, "{name}: {:?}", io.feet());
    assert_eq!(io.hurts, 0, "{name}: hurt on the way");
}

const ONE_TICK: Budget = Budget::nodes(20_000);

/// Stopped while planning (standing, then walking meanwhile), in mid-walk, braking, held by the
/// brake and paused; the next goal lies back past the start.
fn stop_walking<P: Physics, W: BlockSource>(w: &W, version: &str) {
    let goals = |how| (Goal::Block([36, 64, 0]), Goal::Block([-4, 64, 3]), how);
    for how in [Next::Goto, Next::Retarget] {
        let slow = (Config::default(), Budget::nodes(4));
        let name = format!("{version} stop planning");
        stopped::<P, W>(w, &name, slow.clone(), goals(how), |io, f| {
            io.ticks == 2 && f.is_planning()
        });
        let name = format!("{version} stop walking while planning");
        stopped::<P, W>(w, &name, slow, goals(how), |_, f| {
            f.is_planning() && f.steps_done() > 1
        });
        let quick = (Config::default(), ONE_TICK);
        let name = format!("{version} stop in mid-walk");
        stopped::<P, W>(w, &name, quick.clone(), goals(how), |io, _| {
            io.feet()[0] > 8.0
        });
        let name = format!("{version} stop braking");
        stopped::<P, W>(w, &name, quick.clone(), goals(how), |io, f| {
            f.set_braking(io.feet()[0] > 8.0);
            f.braking()
        });
        let name = format!("{version} stop held by the brake");
        stopped::<P, W>(w, &name, quick.clone(), goals(how), |io, f| {
            if io.feet()[0] > 8.0 {
                f.set_braking(true);
            }
            f.hold.braked
        });
        let name = format!("{version} stop paused");
        stopped::<P, W>(w, &name, quick, goals(how), |io, f| {
            if io.feet()[0] > 8.0 {
                f.pause_io(io);
            }
            f.is_paused()
        });
    }
}

#[test]
fn stop_on_the_way_and_go_elsewhere() {
    on_all!(flat_course, stop_walking);
}

/// Stopped with a dig half done and right after the first block broke; the next goal is behind
/// the same wall, or on this side of it.
fn stop_digging<P: Physics, W: BlockSource>(w: &W, version: &str) {
    let cfg = Config::default().with_dig(Some(crate::DigCost {
        base: 8.0,
        ticks_per_hardness: 30.0,
        max_hardness: 1.0,
    }));
    for how in [Next::Goto, Next::Retarget] {
        for next in [[10, 64, 0], [-4, 64, 1]] {
            let goals = (Goal::Block([10, 64, 0]), Goal::Block(next), how);
            let name = format!("{version} stop digging, on to {next:?}");
            let mut held = 0;
            stopped::<P, W>(w, &name, (cfg.clone(), ONE_TICK), goals.clone(), |_, f| {
                held += u32::from(f.hands.dig_at.is_some());
                held > 5
            });
            let name = format!("{version} stop after a dig, on to {next:?}");
            stopped::<P, W>(w, &name, (cfg.clone(), ONE_TICK), goals, |io, _| {
                io.digs == 1
            });
        }
    }
}

#[test]
fn stop_in_the_middle_of_a_dig() {
    on_all!(dig_course, stop_digging);
}

/// Stopped while a place waits for its answer; the next goal needs the rest of the bridge, or
/// none.
fn stop_placing<P: Physics, W: BlockSource>(w: &W, version: &str) {
    let cfg = Config::default().with_place(Some(20.0)).with_parkour(false);
    for how in [Next::Goto, Next::Retarget] {
        for next in [[7, 64, 0], [-4, 64, 1]] {
            let goals = (Goal::Block([7, 64, 0]), Goal::Block(next), how);
            let name = format!("{version} stop placing, on to {next:?}");
            stopped::<P, W>(w, &name, (cfg.clone(), ONE_TICK), goals, |_, f| {
                f.hands.place_wait > 0
            });
        }
    }
}

#[test]
fn stop_in_the_middle_of_a_place() {
    on_all!(place_course, stop_placing);
}

/// A block breaks on the very tick the goal changes: seen a tick later, it is no try of a new goal
/// on that block; a retarget goes on counting.
fn dig_of_the_goal_before<P: Physics, W: BlockSource>(w: &W, version: &str) {
    let cfg = Config::default().with_dig(Some(crate::DigCost {
        base: 8.0,
        ticks_per_hardness: 30.0,
        max_hardness: 1.0,
    }));
    for how in [Next::Goto, Next::Retarget] {
        let name = format!("{version} {how:?}");
        let mut f = Follower::new(
            Pathfinder::new(cfg.clone()),
            FollowConfig::default().with_budget(ONE_TICK),
        );
        let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
        f.goto(Goal::Block([10, 64, 0]));
        while io.digs == 0 {
            f.step(&mut io);
            io.advance();
            assert!(io.ticks < 1000, "{name}: no dig");
        }
        let next = Goal::Block([11, 64, 0]);
        match how {
            Next::Goto => f.goto(next),
            Next::Retarget => f.retarget(next),
        }
        f.step(&mut io);
        let tries: Vec<u32> = f.trip.undone.values().copied().collect();
        match how {
            Next::Goto => assert!(tries.is_empty(), "{name}: {tries:?}"),
            Next::Retarget => assert_eq!(tries, [1], "{name}"),
        }
    }
}

#[test]
fn a_new_goal_does_not_count_the_digs_of_the_one_before() {
    on_all!(dig_course, dig_of_the_goal_before);
}

/// Retargeted in the middle of a dig, or on the very tick its block broke, to a goal without
/// digs: the break is counted, and the way there may be paused again.
fn retarget_away_from_a_dig<P: Physics, W: BlockSource>(w: &W, version: &str) {
    let cfg = Config::default().with_dig(Some(crate::DigCost {
        base: 8.0,
        ticks_per_hardness: 30.0,
        max_hardness: 1.0,
    }));
    for broken in [0, 1] {
        let name = format!("{version} {broken} broken");
        let mut f = Follower::new(
            Pathfinder::new(cfg.clone()),
            FollowConfig::default().with_budget(ONE_TICK),
        );
        let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
        f.goto(Goal::Block([10, 64, 0]));
        let mut held = 0;
        while io.digs < broken || held <= 5 {
            f.step(&mut io);
            io.advance();
            held += u32::from(f.hands.dig_at.is_some());
            assert!(io.ticks < 1000, "{name}: no dig");
        }
        assert_eq!(io.digs, broken, "{name}");
        f.retarget(Goal::Block([-4, 64, 1]));
        let (mut status, mut yes) = (FollowStatus::Moving, 0);
        while status == FollowStatus::Moving {
            status = f.step(&mut io);
            yes += u32::from(status == FollowStatus::Moving && f.can_pause_io(&io));
            io.advance();
            assert!(io.ticks < 1000, "{name}: no end");
        }
        assert_eq!(status, FollowStatus::Arrived, "{name}");
        assert!(yes > 5, "{name}: could be paused on {yes} ticks");
        let tries: u32 = f.trip.undone.values().sum();
        assert_eq!((tries, io.digs), (broken, broken), "{name}");
    }
}

#[test]
fn a_dig_left_by_a_retarget_does_not_keep_from_pausing() {
    on_all!(dig_course, retarget_away_from_a_dig);
}
