//! Doors the client opens with the click, before the server answers: a server that keeps them shut,
//! and the ordinary doors, gates and trapdoors beside it.

use super::sim_io::{Doors, SimIo};
use super::{FollowConfig, FollowStatus, Follower};
use crate::Goal;
use crate::physics::{P16, P18, P264, Physics};
use crate::plan::{Config, Pathfinder};
use crate::world::BlockSource;

/// What stands in the wall's opening.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Door,
    DoubleDoor,
    Gate,
    Trapdoor,
}

const KINDS: [Kind; 4] = [Kind::Door, Kind::DoubleDoor, Kind::Gate, Kind::Trapdoor];

/// Blocks by position, name and legacy `id << 4 | meta`.
type Put<'a> = &'a mut dyn FnMut([i32; 3], [i32; 3], &str, u16);

/// A floor, a wall at x 3 three high with the closed `kind` in it at z 0; with `gap`, also an
/// opening at z 12.
fn wall(kind: Kind, gap: bool, put: Put<'_>) {
    put([-32, 63, -32], [31, 63, 31], "stone", 1 << 4);
    put([3, 64, -32], [3, 66, 31], "stone", 1 << 4);
    if gap {
        put([3, 64, 12], [3, 65, 12], "air", 0);
    }
    let mut door = |z: i32, hinge: &str, upper: u16| {
        for (y, half, legacy) in [(64, "lower", 64 << 4), (65, "upper", 64 << 4 | upper)] {
            let s = format!("oak_door[facing=east,half={half},hinge={hinge},open=false]");
            put([3, y, z], [3, y, z], &s, legacy);
        }
    };
    match kind {
        Kind::Door => door(0, "left", 8),
        Kind::DoubleDoor => {
            door(0, "left", 8);
            door(1, "right", 9);
        }
        Kind::Gate => {
            let s = "oak_fence_gate[facing=east,open=false]";
            put([3, 64, 0], [3, 64, 0], s, 107 << 4 | 3);
            put([3, 65, 0], [3, 65, 0], "air", 0);
        }
        Kind::Trapdoor => {
            let s = "oak_trapdoor[facing=north,half=bottom,open=false]";
            put([3, 64, 0], [3, 64, 0], "air", 0);
            put([3, 65, 0], [3, 65, 0], s, 96 << 4);
        }
    }
}

/// The 1.16.5 state `name[property=value,...]`.
fn id16(s: &str) -> u16 {
    use ghast_data::v1_16_5::{Block, Property};
    let (name, props) = s.split_once('[').unwrap_or((s, "]"));
    let state = Block::from_name(name).unwrap().default_state();
    let props = props.trim_end_matches(']').split(',');
    let state = props
        .filter_map(|p| p.split_once('='))
        .fold(state, |st, (k, v)| {
            st.with(Property::from_name(k).unwrap(), v).unwrap()
        });
    state.id()
}

/// Runs `f` on a 1.8.9, a 1.16.5 and a 26.4 world with that wall.
macro_rules! every_version {
    ($kind:expr, $gap:expr, $f:ident $(, $arg:expr)*) => {{
        let mut w = ghast_physics::v1_8::memory_world();
        w.load_chunks(-2, -2, 2, 2);
        wall($kind, $gap, &mut |a, b, _, raw| w.fill_raw(a, b, raw));
        $f::<P18, _>(&w, $kind $(, $arg)*);
        let mut w = ghast_physics::v1_16_5::memory_world();
        w.load_chunks(-2, -2, 2, 2);
        wall($kind, $gap, &mut |a, b, s, _| w.fill_raw(a, b, id16(s)));
        $f::<P16, _>(&w, $kind $(, $arg)*);
        let mut w = ghast_physics::modern::memory_world_26_4();
        w.load_chunks(-2, -2, 2, 2);
        let id = |s: &str| ghast_data::v26_4::BlockState::parse(s).unwrap().id();
        wall($kind, $gap, &mut |a, b, s, _| w.fill_raw(a, b, id(s)));
        $f::<P264, _>(&w, $kind $(, $arg)*);
    }};
}

/// Walks through the opening (at most `max` ticks); `each` runs before every tick.
fn walk<'w, P: Physics, W: BlockSource>(
    w: &'w W,
    doors: Option<Doors>,
    max: u32,
    mut each: impl FnMut(&mut SimIo<'w, P, W>),
) -> (SimIo<'w, P, W>, Follower, FollowStatus) {
    let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
    f.goto(Goal::Block([7, 64, 0]));
    let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, -1.5]);
    io.doors = doors;
    let mut status = FollowStatus::Moving;
    while status == FollowStatus::Moving && io.ticks < max {
        each(&mut io);
        status = f.step(&mut io);
        io.advance();
    }
    (io, f, status)
}

/// A door the server keeps shut (a protected region) is clicked twice, a second apart, then the way
/// goes round it. Where the client knows that the answer is due the player does not walk into it.
#[test]
fn a_door_the_server_keeps_shut_is_given_up() {
    fn check<P: Physics, W: BlockSource>(w: &W, kind: Kind) {
        for answer in [2, 3, 12] {
            let refused = true;
            let mut clicks = Vec::new();
            let doors = Some(Doors { answer, refused });
            let (io, f, status) = walk::<P, W>(w, doors, 600, |io| {
                if clicks.len() < io.clicks as usize {
                    clicks.push(io.ticks);
                }
            });
            let what = format!(
                "{:?} {kind:?} answer {answer}: {status:?} tick {}, clicks {clicks:?}, {} setbacks, {:?}",
                P::VERSION,
                io.ticks,
                io.setbacks,
                f.stats()
            );
            assert_eq!(status, FollowStatus::Arrived, "{what}");
            assert!(clicks.len() == 2 && clicks[1] - clicks[0] > 20, "{what}");
            if P::as_modern(&io.state).is_some() {
                assert_eq!(io.setbacks, 0, "{what}");
            }
        }
    }
    for kind in [Kind::Door, Kind::Gate, Kind::Trapdoor] {
        every_version!(kind, true, check);
    }
}

/// An ordinary door is passed with one click, no slower than when it opened with the answer.
#[test]
fn an_ordinary_door_takes_no_longer() {
    fn check<P: Physics, W: BlockSource>(w: &W, kind: Kind) {
        let (before, _, status) = walk::<P, W>(w, None, 400, |_| {});
        assert_eq!(status, FollowStatus::Arrived);
        for answer in [1, 2] {
            let refused = false;
            let doors = Some(Doors { answer, refused });
            let (io, f, status) = walk::<P, W>(w, doors, 400, |_| {});
            let what = format!(
                "{:?} {kind:?} answer {answer}: {} ticks, were {}, {:?}",
                P::VERSION,
                io.ticks,
                before.ticks,
                f.stats()
            );
            assert_eq!((status, io.clicks), (FollowStatus::Arrived, 1), "{what}");
            assert!(io.ticks <= before.ticks && f.stats().replans == 0, "{what}");
        }
    }
    for kind in KINDS {
        every_version!(kind, false, check);
    }
}

/// Back and forth through a door that shuts behind the player each time, a new goal at every
/// crossing: every click let the player through, so none counts against the door.
#[test]
fn a_door_passed_again_and_again_is_no_refused_one() {
    fn check<P: Physics, W: BlockSource>(w: &W, kind: Kind) {
        for crossings in [3, 10] {
            let refused = false;
            let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
            // (through both leaves of a double door in turn)
            let goal = |n: u32| {
                let z = i32::from(kind == Kind::DoubleDoor && n % 4 > 1);
                Goal::Block([if n % 2 == 0 { 7 } else { -1 }, 64, z])
            };
            f.goto(goal(0));
            let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
            io.doors = Some(Doors { answer: 2, refused });
            let (mut n, mut status) = (0, FollowStatus::Moving);
            while n < crossings && status == FollowStatus::Moving && io.ticks < 1000 {
                status = f.step(&mut io);
                io.advance();
                let x = io.feet()[0];
                if if n % 2 == 0 { x > 4.4 } else { x < 2.6 } {
                    io.world.set.clear();
                    n += 1;
                    f.retarget(goal(n));
                }
            }
            let what = format!(
                "{:?} {kind:?}: {n} of {crossings}, {status:?} tick {}, {:?}",
                P::VERSION,
                io.ticks,
                f.stats()
            );
            assert_eq!((n, io.clicks), (crossings, crossings), "{what}");
            assert!(f.trip.refused_moves.is_empty(), "{what}");
            assert!(io.ticks < 80 * crossings, "{what}");
        }
    }
    for kind in KINDS {
        every_version!(kind, false, check);
    }
}

/// Somebody shuts the door again in front of the player: it is clicked once more.
#[test]
fn a_door_somebody_shuts_is_opened_again() {
    fn check<P: Physics, W: BlockSource>(w: &W, kind: Kind) {
        let refused = false;
        let doors = Some(Doors { answer: 1, refused });
        let mut shut = false;
        let (io, f, status) = walk::<P, W>(w, doors, 400, |io| {
            if io.clicks == 1 && !shut {
                shut = true;
                io.world.set.clear();
            }
        });
        let what = format!("{:?} {kind:?}: {:?}", P::VERSION, f.stats());
        assert_eq!((status, io.clicks), (FollowStatus::Arrived, 2), "{what}");
        assert_eq!(f.stats().replans, 0, "{what}");
    }
    for kind in KINDS {
        every_version!(kind, false, check);
    }
}
