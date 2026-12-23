//! [`super::open_ground`] against the physics it stands in for: wherever it says yes, running
//! the physics ([`Controller::safe_run`]) gives exactly `(true, true)`.

use std::cell::Cell;

use super::*;
use crate::class::state_count;
use crate::world::MemorySource;

/// xorshift64*.
pub(crate) struct Rng(pub(crate) u64);

impl Rng {
    pub(crate) fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    pub(crate) fn below(&mut self, n: u64) -> u64 {
        (self.next() >> 16) % n
    }
    pub(crate) fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
    pub(crate) fn range(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * ((self.next() >> 11) as f64 / (1u64 << 53) as f64)
    }
    pub(crate) fn keys(&mut self) -> Keys {
        let b = self.next() >> 20;
        Keys {
            forward: b & 1 != 0,
            back: b & 6 == 0,
            left: b & 0x18 == 0,
            right: b & 0x60 == 0,
            sprint: b & 0x80 != 0,
            jump: b & 0xf00 == 0,
            sneak: b & 0xf000 == 0,
        }
    }
}

/// A world with a border and columns that are not loaded.
pub(crate) struct Limited {
    pub(crate) blocks: MemorySource,
    pub(crate) border: Option<ghast_physics::WorldBorder>,
    /// No column at or beyond this x.
    pub(crate) end: i32,
}

impl BlockSource for Limited {
    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        (x < self.end)
            .then(|| self.blocks.raw_block(x, y, z))
            .flatten()
    }
    fn is_column_loaded(&self, cx: i32, _: i32) -> bool {
        cx * 16 < self.end
    }
    fn world_border(&self) -> Option<ghast_physics::WorldBorder> {
        self.border
    }
}

/// Calls compared, the shortcut's yeses, and the physics' `(true, true)`s.
#[derive(Default)]
struct Tally {
    all: Cell<u32>,
    quick: Cell<u32>,
    clean: Cell<u32>,
}

fn compare<P: Physics, S: BlockSource>(
    c: &Controller,
    view: &SourceView<'_, P, S>,
    obs: &Observation,
    keys: Keys,
    look: (f32, f32),
    tally: &Tally,
    place: &dyn std::fmt::Debug,
) -> bool {
    let quick = open_ground::<P, S>(view, obs, &c.live, keys, look);
    let slow = c.safe_run::<P, S>(view, obs, keys, look, false);
    assert!(
        !quick || slow == (true, true),
        "{:?}, {place:?}: {slow:?} at {obs:?}, {keys:?}, look {look:?}",
        P::VERSION
    );
    tally.all.set(tally.all.get() + 1);
    tally.quick.set(tally.quick.get() + u32::from(quick));
    tally
        .clean
        .set(tally.clean.get() + u32::from(slow == (true, true)));
    quick
}

/// A controller on a short path along +x from (0, 64, 0), whose columns do not matter to most
/// of the ground the tests use.
fn controller(version: Version) -> Controller {
    let mut w = MemorySource::new();
    w.fill([-2, 63, -2], [6, 63, 2], crate::sim::stone_raw(version));
    let path = Pathfinder::new(crate::Config::default())
        .plan(version, &w, [0, 64, 0], &crate::Goal::Block([4, 64, 0]))
        .unwrap();
    Controller::new(path, ControllerConfig::default())
}

fn walking(pos: [f64; 3], vel: [f64; 3], yaw: f32, sprinting: bool) -> Observation {
    Observation {
        pos,
        vel,
        on_ground: true,
        yaw,
        pitch: 0.0,
        sprinting,
        food: 20,
    }
}

/// Real walks over random ground: mostly full cubes with the odd block of any kind in the
/// floor, at the feet and at the head, unloaded ground, a border; random keys (jumps and sneaks
/// too) and turns, `change` altering the live player (speed, effects, flight, pose, ...) now and
/// then. Every tick is compared for several key choices.
fn walks<P: Physics>(change: fn(&mut P::State, &mut Rng), rounds: u64) {
    let v = P::VERSION;
    let states = state_count(v) as u64;
    let tbl = table(v);
    let firm: Vec<u32> = (0..states as u32)
        .filter(|&r| tbl.classes[tbl.index(r) as usize].has(flag::FIRM))
        .collect();
    assert!(firm.len() > 50, "{v:?}: {} firm states", firm.len());
    let mut c = controller(v);
    let tally = Tally::default();
    for round in 0..rounds {
        let mut r = Rng((round + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        // How rare the odd blocks are (never in some rounds).
        let odd = [12, 40, 150, u64::MAX][r.below(4) as usize];
        let (ox, oz) = if r.one_in(2) {
            (0, 0)
        } else {
            (r.below(4000) as i32 - 2000, r.below(4000) as i32 - 2000)
        };
        let mut blocks = MemorySource::new();
        let cube = firm[r.below(firm.len() as u64) as usize];
        for x in ox - 9..=ox + 9 {
            for z in oz - 9..=oz + 9 {
                let below = if r.one_in(odd) {
                    r.below(states) as u32
                } else if r.one_in(4) {
                    firm[r.below(firm.len() as u64) as usize]
                } else {
                    cube
                };
                blocks.set([x, 63, z], below);
                blocks.set([x, 62, z], cube);
                for y in [64, 65, 66] {
                    if r.one_in(odd.saturating_mul(2)) {
                        blocks.set([x, y, z], r.below(states) as u32);
                    }
                }
            }
        }
        let world = Limited {
            blocks,
            border: r.one_in(4).then(|| ghast_physics::WorldBorder {
                center_x: f64::from(ox),
                center_z: f64::from(oz),
                size: r.range(3.0, 14.0),
            }),
            end: if r.one_in(5) { ox + 3 } else { i32::MAX },
        };
        let view = SourceView::<P, Limited>::new(&world);
        let start = [
            f64::from(ox) + r.range(-1.0, 1.0),
            64.0,
            f64::from(oz) + r.range(-1.0, 1.0),
        ];
        let mut yaw = r.range(-400.0, 400.0) as f32;
        let mut s = P::new_state(start, yaw, 0.0);
        let changing = r.one_in(2);
        if changing {
            change(&mut s, &mut r);
        }
        c.live = Live::default();
        let mut held = r.keys();
        for tick in 0..60 {
            if changing && r.one_in(25) {
                change(&mut s, &mut r);
            }
            if r.one_in(6) {
                held = r.keys();
            }
            yaw += r.range(-14.0, 14.0) as f32;
            P::feed(&mut c.live, &s);
            if tick > 0 {
                P::carry(&mut c.live, &s);
            }
            let mut obs = P::observe(&s);
            if obs.on_ground && r.one_in(20) {
                // Pushed (knockback, an entity).
                obs.vel[0] += r.range(-0.6, 0.6);
                obs.vel[2] += r.range(-0.6, 0.6);
            }
            for k in [held, r.keys(), r.keys()] {
                compare(&c, &view, &obs, k, (yaw, 0.0), &tally, &(round, tick));
            }
            P::tick(&mut s, held, yaw, 0.0, &view);
        }
    }
    let (all, quick, clean) = (tally.all.get(), tally.quick.get(), tally.clean.get());
    println!("{v:?}: {all} compared, {clean} clean, {quick} without the physics");
    assert!(
        u64::from(quick) > rounds * 20,
        "{v:?}: only {quick} of {all}"
    );
    assert!(quick < all && clean < all);
}

/// Block states of the version (the first of each class, and one in `nth` of the others) as the
/// whole floor, and in one cell on stone: ahead at the feet or the head, above the head, behind
/// and at both sides. A yes is right for each, and stone and air get one.
fn states<P: Physics>(nth: u32) {
    let v = P::VERSION;
    let (stone, tbl) = (crate::sim::stone_raw(v), table(v));
    let c = controller(v);
    let tally = Tally::default();
    let mut r = Rng(0x5eed);
    let mut yes = [0u32; 9];
    let mut seen = vec![false; tbl.classes.len()];
    for raw in 0..state_count(v) as u32 {
        let known = std::mem::replace(&mut seen[tbl.index(raw) as usize], true);
        if known && raw != stone && raw % nth != 0 {
            continue;
        }
        let cells = [
            [0, 63, 10],
            [1, 64, 10],
            [1, 65, 10],
            [0, 66, 10],
            [-1, 65, 10],
            [0, 64, 9],
            [0, 65, 9],
            [0, 64, 11],
            [0, 65, 11],
        ];
        // Beside the way only what reaches out of its cell matters: those, and some others.
        let juts = tbl.classes[tbl.index(raw) as usize].has(flag::JUTS);
        let n = if juts || !known || raw % 16 == 0 {
            9
        } else {
            3
        };
        for (layer, at) in cells.into_iter().take(n).enumerate() {
            let y = at[1];
            let mut w = MemorySource::new();
            w.fill([-3, 63, 7], [3, 63, 13], stone);
            if y == 63 {
                w.fill([-3, 63, 7], [3, 63, 13], raw);
            } else {
                w.set(at, raw);
            }
            let view = SourceView::<P, MemorySource>::new(&w);
            // Toward +x, into the cell.
            let pos = [r.range(0.31, 0.69), 64.0, r.range(10.31, 10.69)];
            let sprint = r.one_in(2);
            let obs = walking(pos, [r.range(0.0, 0.2), -0.078_4, 0.0], -90.0, sprint);
            let k = Keys {
                forward: true,
                sprint,
                ..Keys::NONE
            };
            let q = compare(&c, &view, &obs, k, (-90.0, 0.0), &tally, &(raw, at));
            yes[layer] += u32::from(q);
            assert!(q || raw != if y == 63 { stone } else { 0 }, "{v:?} {at:?}");
        }
    }
    println!("{v:?}: yes for {yes:?} states by cell");
    assert!(yes.iter().all(|&n| n > 20), "{v:?}: {yes:?}");
}

/// Changes of a legacy live player (they reach the look-ahead through [`Live`]).
macro_rules! legacy_change {
    ($name:ident, $p:ty, |$s:ident, $r:ident| $more:expr) => {
        pub(crate) fn $name($s: &mut <$p as Physics>::State, $r: &mut Rng) {
            match $r.below(5) {
                0 => $s.movement_speed_base = $r.range(0.0, 0.5),
                1 => {
                    let (a, op) = ($r.range(-0.9, 1.5), $r.below(3) as u8);
                    $s.speed_modifiers.insert(u128::from($r.next()), a, op);
                }
                2 => $s.food_level = $r.below(12) as i32,
                3 => $s.effects.blindness = $r.one_in(2),
                _ => $more,
            }
        }
    };
}

legacy_change!(change_18, P18, |s, r| s.effects.jump_boost =
    Some(r.below(4) as i32));
legacy_change!(change_12, P12, |s, r| s.effects.levitation =
    r.one_in(2).then(|| r.below(4) as i32));
legacy_change!(change_16, P16, |s, r| if r.one_in(2) {
    s.effects.levitation = r.one_in(2).then(|| r.below(4) as i32);
} else {
    s.effects.slow_falling = r.one_in(2);
});

#[cfg(ghast_modern)]
pub(crate) fn change_modern(s: &mut ghast_physics::modern::PlayerState, r: &mut Rng) {
    use ghast_physics::modern::{ModifierId, Pose};
    match r.below(15) {
        0 => s.attributes.movement_speed.set_base(r.range(0.0, 0.5)),
        1 => {
            let id = ModifierId::new(["a", "b", "c"][r.below(3) as usize]);
            let (a, op) = (r.range(-0.9, 1.5), r.below(3) as u8);
            s.attributes.movement_speed.add(id, a, op);
        }
        2 => s.food_level = r.below(12) as i32,
        3 => s.effects.levitation = r.one_in(2).then(|| r.below(4) as i32),
        4 => s.effects.slow_falling = r.one_in(2),
        5 => s.attributes.gravity.set_base(r.range(-0.1, 0.6)),
        6 => {
            s.attributes.scale.set_base(r.range(0.5, 2.0));
            s.scale_dirty = true;
        }
        7 => s.abilities.allow_flying = true,
        8 => s.abilities.flying = r.one_in(2),
        9 => s.options.auto_jump = r.one_in(2),
        10 => s.stuck_multiplier = [0.25, 0.05, 0.25],
        11 => s.pose = [Pose::Swimming, Pose::Crouching, Pose::Standing][r.below(3) as usize],
        12 => s.spectator = r.one_in(3),
        13 => {
            s.supporting_block = r.one_in(2).then(|| {
                let d = |r: &mut Rng| r.below(5) as i32 - 2;
                let (x, z) = (s.pos[0].floor() as i32, s.pos[2].floor() as i32);
                [x + d(r), 63, z + d(r)]
            });
        }
        _ => s.attributes.movement_efficiency.set_base(r.range(0.0, 1.0)),
    }
}

macro_rules! versions {
    ($($(#[$c:meta])? $walks:ident, $states:ident, $long:ident: $p:ty, $change:path;)*) => {
        $(
            $(#[$c])?
            #[test]
            fn $walks() {
                walks::<$p>($change, 100);
            }
            $(#[$c])?
            #[test]
            fn $states() {
                states::<$p>(16);
            }
            $(#[$c])?
            #[test]
            #[ignore = "the long run: every block state, more walks"]
            fn $long() {
                states::<$p>(1);
                walks::<$p>($change, 1000);
            }
        )*
    };
}

versions! {
    open_ground_walks_1_8, open_ground_states_1_8, open_ground_long_1_8: P18, change_18;
    open_ground_walks_1_12, open_ground_states_1_12, open_ground_long_1_12: P12, change_12;
    open_ground_walks_1_16, open_ground_states_1_16, open_ground_long_1_16: P16, change_16;
    #[cfg(feature = "v26_1")]
    open_ground_walks_26_1, open_ground_states_26_1, open_ground_long_26_1: P26, change_modern;
    #[cfg(feature = "v26_2")]
    open_ground_walks_26_2, open_ground_states_26_2, open_ground_long_26_2: P262, change_modern;
    #[cfg(feature = "v26_3")]
    open_ground_walks_26_3, open_ground_states_26_3, open_ground_long_26_3: P263, change_modern;
    #[cfg(feature = "v26_4")]
    open_ground_walks_26_4, open_ground_states_26_4, open_ground_long_26_4: P264, change_modern;
}
