//! A simulated client for the tests: drives the follower tick by tick in the physics.

use std::time::{Duration, Instant};

use ghast_physics::Keys;

use super::{FollowConfig, FollowStatus, Follower, Io};
use crate::physics::{Observation, Physics, SourceView};
use crate::plan::{Config, DigTicks, Pathfinder};
use crate::sim::Turner;
use crate::world::BlockSource;
use crate::{Goal, Version};

/// The world as the simulated client sees it: the test's world plus the blocks the player
/// dug, placed or clicked (doors).
pub(crate) struct Overlay<'w, W> {
    base: &'w W,
    pub(crate) set: std::collections::HashMap<[i32; 3], u32>,
}

impl<W: BlockSource> BlockSource for Overlay<'_, W> {
    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        match self.set.get(&[x, y, z]) {
            Some(&r) => Some(r),
            None => self.base.raw_block(x, y, z),
        }
    }

    fn is_column_loaded(&self, cx: i32, cz: i32) -> bool {
        self.base.is_column_loaded(cx, cz)
    }

    fn build_height(&self) -> Option<(i32, i32)> {
        self.base.build_height()
    }

    fn world_border(&self) -> Option<ghast_physics::WorldBorder> {
        self.base.world_border()
    }
}

/// Block changes: positions and raw states.
pub(crate) type BlockChanges = Vec<([i32; 3], u32)>;

/// How the server answers clicks on doors the client opens itself ([`SimIo::doors`]).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Doors {
    /// Ticks until the answer.
    pub(crate) answer: u32,
    /// It keeps them shut: the answer shuts the door, and a player who has come into it or
    /// through it is set back to where it clicked.
    pub(crate) refused: bool,
}

/// A door the client opened: ticks until the answer, where the player was, the blocks before.
type Opened = (u32, [f64; 3], BlockChanges);

/// A dig the client predicted, waiting for the server's answer in [`SimIo`].
struct Predicted {
    /// Ticks until the answer.
    left: u32,
    pos: [i32; 3],
    /// The block before the dig.
    before: u32,
    /// The player's position at the dig.
    at: [f64; 3],
    /// The server refuses the dig.
    refused: bool,
}

thread_local! {
    /// [`Digest`]s made on this thread (the test harness runs each test on its own).
    static DIGESTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// A running hash of everything the follower does to one [`SimIo`], what comes of it and
/// what the follower reports: the same before and after a change that must not alter
/// behaviour. Recorded only when the environment variable `GHAST_FOLLOWER_DIGEST` names a
/// file; dropped, it appends the line `<test> <number within the test> <ticks> <hash>`.
/// Planning time is a fake one ([`crate::clock`]), so every run gives the same lines.
/// The name is the thread's, so the tests must not run with `--test-threads=1` (the
/// harness then runs them all on the main thread).
struct Digest {
    file: Option<std::ffi::OsString>,
    number: u32,
    ticks: u32,
    hash: u64,
}

impl Digest {
    fn new() -> Digest {
        Digest {
            file: std::env::var_os("GHAST_FOLLOWER_DIGEST"),
            number: DIGESTS.replace(DIGESTS.get() + 1),
            ticks: 0,
            hash: 0xcbf2_9ce4_8422_2325,
        }
    }

    fn mix(&mut self, x: u64) {
        self.hash = (self.hash ^ x)
            .wrapping_mul(0x100_0000_01b3)
            .rotate_left(23);
    }
}

/// For the types that derive [`std::hash::Hash`].
impl std::hash::Hasher for Digest {
    fn finish(&self) -> u64 {
        self.hash
    }

    fn write(&mut self, bytes: &[u8]) {
        for c in bytes.chunks(8) {
            let mut b = [0; 8];
            b[..c.len()].copy_from_slice(c);
            self.mix(u64::from_le_bytes(b));
        }
    }
}

impl Drop for Digest {
    fn drop(&mut self) {
        use std::io::Write;
        let Some(file) = &self.file else {
            return;
        };
        let thread = std::thread::current();
        let line = format!(
            "{} {} {} {:016x}\n",
            thread.name().unwrap_or("?"),
            self.number,
            self.ticks,
            self.hash
        );
        // One write per line: tests run in parallel. A failure must not panic in a drop.
        let done = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(file)
            .and_then(|mut f| f.write_all(line.as_bytes()));
        if let Err(e) = done {
            eprintln!("follower digest: {e}");
        }
    }
}

/// A simulated client: the player in `ghast-physics`, turning in whole mouse counts. Digs,
/// places and clicks go through a crosshair ray from the pose of the previous tick (the
/// one the server has), within 4.5 blocks, like the real client: a dig breaks the block
/// after `5 + 30 × hardness` ticks, a place or a door click takes effect two ticks after it
/// was sent (the server's answer).
pub(crate) struct SimIo<'w, P: Physics, W: BlockSource> {
    pub(crate) world: Overlay<'w, W>,
    pub(crate) state: P::State,
    pub(super) turner: Turner,
    pub(super) aim: (f32, f32),
    pub(crate) keys: Keys,
    left: bool,
    digging: Option<([i32; 3], u32)>,
    /// Block changes on their way from the server: (ticks left, position, raw).
    pending: Vec<(u32, [i32; 3], u32)>,
    /// Ticks from a dig until the server answers the client's prediction of it (26.x
    /// `block_changed_ack`); 0: the client keeps no predictions (the default).
    pub(crate) ack_delay: u32,
    /// The digs (counted from 1) the server refuses: the answer puts the block back and,
    /// when it would hold the player, moves the player back to where it was dug from.
    pub(crate) refuse: Vec<u32>,
    /// A protected region: digs of these blocks are always refused (as [`SimIo::refuse`]),
    /// places into these cells are sent but nothing appears.
    pub(crate) protected: Vec<[i32; 3]>,
    /// Blocks the client may not dig (adventure mode): a dig on them makes no progress.
    pub(crate) forbidden: Vec<[i32; 3]>,
    /// After the dig numbered `.0`, the server teleports the player to `.2` `.1` ticks
    /// later.
    pub(crate) teleport: Option<(u32, u32, [f64; 3])>,
    /// Digs that broke a block.
    pub(crate) digs: u32,
    /// Predictions waiting for their answer.
    predicted: Vec<Predicted>,
    /// A teleport on its way: (ticks left, position).
    teleport_due: Option<(u32, [f64; 3])>,
    /// The server moved the player in the last [`SimIo::advance`].
    moved: bool,
    /// Places and clicks sent.
    pub(crate) places: u32,
    /// Places asked for while the new block's cell overlapped the player's box (a
    /// client's placed-block prediction would not apply; vanilla refuses them).
    pub(crate) overlapping: u32,
    pub(crate) clicks: u32,
    /// An anticheat that sets the player back to where it was whenever it makes this move
    /// (`from`, `to` feet blocks).
    pub(crate) setback_on: Option<([i32; 3], [i32; 3])>,
    /// Setbacks sent.
    pub(crate) setbacks: u32,
    /// A trap: once the player's feet block is `.0`, the blocks `.1` change at once (too
    /// late for any watching).
    pub(crate) trap: Option<([i32; 3], BlockChanges)>,
    /// Ticks ([`SimIo::advance`] calls, from 1) after which the player is hurt by
    /// something else (an attack).
    pub(crate) hurt_at: Vec<u32>,
    /// Hurt in the last [`SimIo::advance`]: a landing after a fall of more than 3, lava or
    /// a hazard block in the box, or [`SimIo::hurt_at`].
    hurt: bool,
    /// Ticks the player was hurt.
    pub(crate) hurts: u32,
    /// [`SimIo::advance`] calls.
    pub(crate) ticks: u32,
    /// Pushes (knockback): before the tick numbered `.0` (from 1) the velocity `.1` is
    /// added.
    pub(crate) push_at: Vec<(u32, [f64; 3])>,
    /// Pushed in the last [`SimIo::advance`].
    pushed: bool,
    /// The food level the client shows ([`SimIo::set_food`]).
    food: i32,
    /// The player is dead.
    pub(crate) dead: bool,
    /// The server moves of [`SimIo::teleport_in`] are respawns (or dimension changes).
    pub(crate) respawns: bool,
    /// A hotbar (`None`: the follower sees no items; digs take `5 + 30 × hardness` ticks
    /// and places put stone, as before items were modelled).
    pub(crate) kit: Option<SimKit>,
    /// The follower is not told the live player's effects and movement speed on 1.8 – 1.16
    /// ([`Io::legacy_live`] stores nothing: a client before it was).
    pub(crate) hide_live: bool,
    /// The air supply ([`Io::air_supply`]).
    pub(crate) air: i32,
    /// Water breathing ([`Io::breathes_under_water`]): the air stays.
    pub(crate) breathing: bool,
    /// The follower is not told the air (a client before it was).
    pub(crate) hide_air: bool,
    /// Drowning hurts (the air 20 ticks past 0).
    pub(crate) drowned: u32,
    /// The client's hit delay: 5 after a block broke under the held button, counted down
    /// by the held ticks on a block; a held button starts no dig while it runs, a press
    /// does (and its held ticks count it down before the dig makes progress).
    hit_delay: u32,
    /// The left button was held last tick (a press is a click).
    left_was: bool,
    /// The tick ([`SimIo::ticks`]) of the last block that broke under the held button.
    last_finish: Option<u32>,
    /// Dig starts (a press, or the held button on a new block).
    pub(crate) starts: u32,
    /// Dig starts sooner after the last finish than a held button allows (six ticks).
    pub(crate) early_starts: u32,
    /// Ticks a refused dig's block takes to come back (default 3; with
    /// [`SimIo::ack_delay`] the larger of both).
    pub(crate) refuse_delay: u32,
    /// Busy ([`Io::busy`]) while [`SimIo::ticks`] is in the range.
    pub(crate) busy_at: Option<(std::ops::Range<u32>, super::Busy)>,
    /// The live eye height ([`Io::eye_height`]): a pose that still reads sneaking (`None`:
    /// a standing player's).
    pub(crate) live_eyes: Option<f64>,
    /// Creative mode ([`Io::creative`]): a dig breaks its block at once and sets the hit delay.
    pub(crate) creative: bool,
    /// Ticks ([`SimIo::ticks`]) in which someone else's item is in use (a meal, a drawn bow).
    pub(crate) using: std::ops::Range<u32>,
    /// Raw states a right click activates (a container's) instead of placing the held block,
    /// unless the player sneaks.
    pub(crate) activates: Vec<u32>,
    /// Blocks of [`SimIo::activates`] clicked that way.
    pub(crate) activated: u32,
    /// The client opens doors with the click (`None`: with the server's answer, two ticks later).
    pub(crate) doors: Option<Doors>,
    opened: Option<Opened>,
    digest: Digest,
}

/// The simulated client's hotbar: items are the test's numbers (0 = empty).
pub(crate) struct SimKit {
    /// Item and count per slot.
    pub(crate) hotbar: [(u16, u32); 9],
    pub(crate) held: u8,
    /// Ticks to break the raw state with the item (0: the hand); `None` = never.
    pub(crate) ticks: fn(u16, u32) -> Option<f64>,
    /// The registry name of the full cube an item places (placed as stone), if any.
    pub(crate) block: fn(u16) -> Option<&'static str>,
    /// Slots selected, in order.
    pub(crate) selects: Vec<u8>,
    /// Slot changes while the left button was held on a block being dug.
    pub(crate) mid_dig: u32,
    /// The slot held when each block broke.
    pub(crate) dug_with: Vec<u8>,
    /// Right clicks on a face with an item that places no block.
    pub(crate) bad_places: u32,
}

impl SimKit {
    /// A hotbar holding `slots` (item, count) from slot 0, slot 0 selected.
    pub(crate) fn new(
        slots: &[(u16, u32)],
        ticks: fn(u16, u32) -> Option<f64>,
        block: fn(u16) -> Option<&'static str>,
    ) -> SimKit {
        let mut hotbar = [(0, 0); 9];
        hotbar[..slots.len()].copy_from_slice(slots);
        SimKit {
            hotbar,
            held: 0,
            ticks,
            block,
            selects: Vec::new(),
            mid_dig: 0,
            dug_with: Vec::new(),
            bad_places: 0,
        }
    }

    fn item(&self, slot: u8) -> u16 {
        let (id, n) = self.hotbar[usize::from(slot)];
        if n > 0 { id } else { 0 }
    }

    /// The fewest ticks any slot breaks `raw` in, and the slot (the held one on a tie).
    fn best(&self, raw: u32) -> Option<(u8, f64)> {
        let t = |k: u8| (self.ticks)(self.item(k), raw).unwrap_or(f64::INFINITY);
        let mut best = (self.held, t(self.held));
        for k in 0..9u8 {
            if t(k) < best.1 {
                best = (k, t(k));
            }
        }
        best.1.is_finite().then_some(best)
    }
}

impl<'w, P: Physics, W: BlockSource> SimIo<'w, P, W> {
    pub(crate) fn new(world: &'w W, feet: [f64; 3]) -> Self {
        let mut state = P::new_state(feet, 0.0, 0.0);
        let view = SourceView::<P, W>::new(world);
        for _ in 0..3 {
            P::tick(&mut state, Keys::NONE, 0.0, 0.0, &view);
        }
        SimIo {
            world: Overlay {
                base: world,
                set: std::collections::HashMap::new(),
            },
            state,
            turner: Turner::default(),
            aim: (0.0, 0.0),
            keys: Keys::NONE,
            left: false,
            digging: None,
            pending: Vec::new(),
            ack_delay: 0,
            refuse: Vec::new(),
            protected: Vec::new(),
            forbidden: Vec::new(),
            teleport: None,
            digs: 0,
            predicted: Vec::new(),
            teleport_due: None,
            moved: false,
            places: 0,
            overlapping: 0,
            clicks: 0,
            setback_on: None,
            setbacks: 0,
            trap: None,
            hurt_at: Vec::new(),
            hurt: false,
            hurts: 0,
            ticks: 0,
            push_at: Vec::new(),
            food: 20,
            dead: false,
            respawns: false,
            pushed: false,
            kit: None,
            hide_live: false,
            air: crate::plan::MAX_AIR,
            breathing: false,
            hide_air: false,
            drowned: 0,
            hit_delay: 0,
            left_was: false,
            last_finish: None,
            starts: 0,
            early_starts: 0,
            refuse_delay: 3,
            busy_at: None,
            live_eyes: None,
            creative: false,
            using: 0..0,
            activates: Vec::new(),
            activated: 0,
            doors: None,
            opened: None,
            digest: Digest::new(),
        }
    }

    /// Held ticks of progress `b` needs with the held item.
    fn dig_need(&self, b: [i32; 3]) -> u32 {
        if self.forbidden.contains(&b) {
            return u32::MAX;
        }
        match &self.kit {
            Some(k) => {
                let raw = self.world.raw_block(b[0], b[1], b[2]).unwrap_or(0);
                (k.ticks)(k.item(k.held), raw).map_or(u32::MAX, |t| t.ceil() as u32)
            }
            None => 5 + (f64::from(self.class(b).hardness.max(0.0)) * 30.0) as u32,
        }
    }

    /// A dig start on `b`; an instant block breaks at once (no hit delay). Whether it
    /// broke.
    fn start_dig(&mut self, b: [i32; 3]) -> bool {
        self.starts += 1;
        if self
            .last_finish
            .is_some_and(|f| self.ticks.wrapping_sub(f) < super::hands::HIT_DELAY + 1)
        {
            self.early_starts += 1;
        }
        self.digging = Some((b, 0));
        if self.creative {
            self.break_block(b);
            self.hit_delay = 5;
            self.last_finish = Some(self.ticks);
            return true;
        }
        if self.dig_need(b) <= 1 {
            self.break_block(b);
            return true;
        }
        false
    }

    /// `b` breaks (and the server's answer is scheduled).
    fn break_block(&mut self, b: [i32; 3]) {
        if let Some(k) = &mut self.kit {
            k.dug_with.push(k.held);
        }
        let before = self.world.raw_block(b[0], b[1], b[2]).unwrap_or(0);
        self.world.set.insert(b, 0);
        self.digging = None;
        self.digs += 1;
        let protected = self.protected.contains(&b);
        if self.ack_delay > 0 || protected {
            self.predicted.push(Predicted {
                left: self.ack_delay.max(self.refuse_delay),
                pos: b,
                before,
                at: P::observe(&self.state).pos,
                refused: protected || self.refuse.contains(&self.digs),
            });
        }
        if let Some((nth, delay, to)) = self.teleport
            && nth == self.digs
        {
            self.teleport_due = Some((delay, to));
        }
    }

    /// Runs this tick's movement with what the follower asked for.
    pub(crate) fn advance(&mut self) {
        self.record_input();
        self.run_tick();
        self.record_movement();
    }

    /// What the follower asked for, into the [`Digest`].
    fn record_input(&mut self) {
        if self.digest.file.is_none() {
            return;
        }
        let k = self.keys;
        let keys = [
            k.forward, k.back, k.left, k.right, k.jump, k.sneak, k.sprint, self.left,
        ];
        let keys = keys.iter().fold(0, |n, &b| n << 1 | u64::from(b));
        let slot = u64::from(self.held_slot());
        self.digest.ticks += 1;
        for x in [
            u64::from(self.aim.0.to_bits()),
            u64::from(self.aim.1.to_bits()),
            keys,
            slot,
            u64::from(self.places),
            u64::from(self.clicks),
            u64::from(self.digs),
            u64::from(self.starts),
        ] {
            self.digest.mix(x);
        }
    }

    /// Where the tick left the player, into the [`Digest`].
    fn record_movement(&mut self) {
        if self.digest.file.is_none() {
            return;
        }
        let o = P::observe(&self.state);
        for x in o.pos.into_iter().chain(o.vel) {
            self.digest.mix(x.to_bits());
        }
        self.digest.mix(u64::from(o.yaw.to_bits()));
        self.digest.mix(u64::from(o.pitch.to_bits()));
    }

    fn run_tick(&mut self) {
        // The digging hand first (the server judges it with the pose sent last tick).
        let target = self.ray().map(|(b, _)| b);
        let press = self.left && !self.left_was;
        self.left_was = self.left;
        match (self.left, target) {
            (true, Some(b)) => {
                // The press's click: a start (an instant block breaks at once).
                let broke = press && self.start_dig(b);
                // The held button: the hit delay first, then the dig's progress (a new
                // block under the crosshair is a start, without progress this tick).
                if broke {
                } else if self.hit_delay > 0 {
                    self.hit_delay -= 1;
                } else if let Some((d, n)) = self.digging.filter(|&(d, _)| d == b) {
                    if n + 1 >= self.dig_need(b) {
                        self.break_block(b);
                        self.hit_delay = 5;
                        self.last_finish = Some(self.ticks);
                    } else {
                        self.digging = Some((d, n + 1));
                    }
                } else {
                    self.start_dig(b);
                }
            }
            _ => self.digging = None,
        }
        for p in &mut self.pending {
            p.0 -= 1;
        }
        let (due, rest): (Vec<_>, Vec<_>) = self.pending.drain(..).partition(|p| p.0 == 0);
        self.pending = rest;
        for (_, pos, raw) in due {
            self.world.set.insert(pos, raw);
        }
        self.moved = false;
        if let Some((left, at, before)) = self.opened.take() {
            if left > 1 {
                self.opened = Some((left - 1, at, before));
            } else if self.doors.is_some_and(|d| d.refused) {
                let inside = before.iter().any(|(p, _)| self.overlaps_player(*p));
                let passed = Pathfinder::start_block(self.feet()) != Pathfinder::start_block(at);
                self.world.set.extend(before);
                if inside || passed {
                    self.setbacks += 1;
                    self.teleport_due = Some((1, at));
                }
            }
        }
        for p in &mut self.predicted {
            p.left -= 1;
        }
        let (due, rest): (Vec<_>, Vec<_>) = self.predicted.drain(..).partition(|p| p.left == 0);
        self.predicted = rest;
        for p in due.into_iter().filter(|p| p.refused) {
            self.world.set.insert(p.pos, p.before);
            // `absSnapTo`: no teleport packet, the client moves the player itself.
            if self.overlaps_player(p.pos) {
                let o = P::observe(&self.state);
                self.state = P::new_state(p.at, o.yaw, o.pitch);
            }
        }
        if let Some((left, to)) = &mut self.teleport_due {
            *left = left.saturating_sub(1);
            if *left == 0 {
                let o = P::observe(&self.state);
                self.state = P::new_state(*to, o.yaw, o.pitch);
                self.teleport_due = None;
                self.moved = true;
            }
        }
        let o = P::observe(&self.state);
        let look = self.turner.step(o.yaw, o.pitch, self.aim);
        self.pushed = false;
        if let Some(&(_, v)) = self.push_at.iter().find(|p| p.0 == self.ticks + 1) {
            let mut o = P::observe(&self.state);
            for (a, b) in o.vel.iter_mut().zip(v) {
                *a += b;
            }
            o.on_ground = o.on_ground && v[1] <= 0.0;
            self.state = P::from_observation(&o, &crate::physics::Live::default());
            self.pushed = true;
        }
        let mut view = SourceView::<P, Overlay<'w, W>>::new(&self.world);
        view.using_item = self.using.contains(&self.ticks);
        let fall = P::fall_distance(&self.state);
        P::tick(&mut self.state, self.keys, look.0, look.1, &view);
        self.ticks += 1;
        let now = P::observe(&self.state);
        let t = crate::class::table(P::VERSION);
        // Air: one tick less with the eyes in water, refilled by 4 out of it (1.13+;
        // 1.8 refills at once); 20 ticks past 0 the player drowns a little.
        let eyes = [
            now.pos[0].floor() as i32,
            (now.pos[1] + 1.62).floor() as i32,
            now.pos[2].floor() as i32,
        ];
        if !self.breathing && self.class(eyes).has(crate::class::flag::WATER) {
            self.air -= 1;
        } else {
            self.air = (self.air + 4).min(crate::plan::MAX_AIR);
        }
        let drowning = self.air <= -20;
        if drowning {
            self.air = 0;
            self.drowned += 1;
        }
        self.hurt = (now.on_ground && fall > 3.0)
            || super::touches_hazard(t, &self.world, now.pos)
            || self.hurt_at.contains(&self.ticks)
            || drowning;
        self.hurts += u32::from(self.hurt);
        if let Some((at, changes)) = &self.trap
            && crate::Pathfinder::start_block(now.pos) == *at
        {
            for &(p, raw) in changes {
                self.world.set.insert(p, raw);
            }
            self.trap = None;
        }
        if let Some(m) = self.setback_on
            && self.teleport_due.is_none()
            && (
                crate::Pathfinder::start_block(o.pos),
                crate::Pathfinder::start_block(self.feet()),
            ) == m
        {
            self.setbacks += 1;
            self.teleport_due = Some((1, o.pos));
        }
    }

    pub(crate) fn feet(&self) -> [f64; 3] {
        P::observe(&self.state).pos
    }

    /// The server teleports the player to `to` after `ticks` more ticks.
    pub(crate) fn teleport_in(&mut self, ticks: u32, to: [f64; 3]) {
        self.teleport_due = Some((ticks, to));
    }

    /// The server teleports the player to `to` in the packets before the next tick: the follower
    /// sees it there with the `on_ground` it had, which a teleport does not touch.
    pub(crate) fn teleport_now(&mut self, to: [f64; 3]) {
        let mut o = P::observe(&self.state);
        (o.pos, o.vel) = (to, [0.0; 3]);
        self.state = P::from_observation(&o, &crate::physics::Live::default());
        self.moved = true;
    }

    /// The player's food level from now on (at 6 or less it cannot sprint).
    pub(crate) fn set_food(&mut self, food: i32) {
        let mut o = P::observe(&self.state);
        o.food = food;
        self.state = P::from_observation(&o, &crate::physics::Live::default());
        self.food = food;
    }

    pub(crate) fn class(&self, p: [i32; 3]) -> crate::class::Class {
        let t = crate::class::table(P::VERSION);
        self.world
            .raw_block(p[0], p[1], p[2])
            .map_or(crate::class::Class::UNKNOWN, |r| {
                t.classes[t.index(r) as usize]
            })
    }

    /// The block the crosshair is on and the face it enters (as a unit offset), from the
    /// pose the server has; cells with any collision box count as whole cubes.
    pub(crate) fn ray(&self) -> Option<([i32; 3], [i32; 3])> {
        let o = P::observe(&self.state);
        let (yaw, pitch) = (
            f64::from(o.yaw).to_radians(),
            f64::from(o.pitch).to_radians(),
        );
        let d = [
            -yaw.sin() * pitch.cos(),
            -pitch.sin(),
            yaw.cos() * pitch.cos(),
        ];
        let e = [o.pos[0], o.pos[1] + 1.62, o.pos[2]];
        let mut c = [
            e[0].floor() as i32,
            e[1].floor() as i32,
            e[2].floor() as i32,
        ];
        let step = d.map(|v| if v > 0.0 { 1 } else { -1 });
        let mut tmax = [0.0f64; 3];
        let mut tdelta = [0.0f64; 3];
        for i in 0..3 {
            if d[i].abs() < 1e-12 {
                tmax[i] = f64::INFINITY;
                tdelta[i] = f64::INFINITY;
            } else {
                let next = if d[i] > 0.0 {
                    f64::from(c[i]) + 1.0
                } else {
                    f64::from(c[i])
                };
                tmax[i] = (next - e[i]) / d[i];
                tdelta[i] = 1.0 / d[i].abs();
            }
        }
        loop {
            let i = (0..3).min_by(|&a, &b| tmax[a].total_cmp(&tmax[b])).unwrap();
            if tmax[i] > 4.5 {
                return None;
            }
            c[i] += step[i];
            tmax[i] += tdelta[i];
            let k = self.class(c);
            if k.has(crate::class::flag::SOLID) {
                let mut face = [0; 3];
                face[i] = -step[i];
                return Some((c, face));
            }
        }
    }

    /// Whether a block at `p` would overlap the player's box.
    fn overlaps_player(&self, p: [i32; 3]) -> bool {
        let o = P::observe(&self.state).pos;
        let (x, y, z) = (f64::from(p[0]), f64::from(p[1]), f64::from(p[2]));
        o[0] + 0.3 > x
            && o[0] - 0.3 < x + 1.0
            && o[1] + 1.8 > y
            && o[1] < y + 1.0
            && o[2] + 0.3 > z
            && o[2] - 0.3 < z + 1.0
    }
}

impl<'w, P: Physics, W: BlockSource> Io for SimIo<'w, P, W> {
    type World<'a>
        = Overlay<'w, W>
    where
        Self: 'a;

    fn world(&self) -> &Overlay<'w, W> {
        &self.world
    }

    fn version(&self) -> Option<Version> {
        Some(P::VERSION)
    }

    fn observation(&self) -> Observation {
        let mut o = P::observe(&self.state);
        o.food = self.food;
        o
    }

    fn moved_by_server(&self) -> bool {
        self.moved
    }

    fn eye_height(&self) -> f64 {
        self.live_eyes.unwrap_or(crate::sight::EYE_HEIGHT)
    }

    fn respawned(&self) -> bool {
        self.moved && self.respawns
    }

    fn hurt(&self) -> bool {
        self.hurt
    }

    fn pushed(&self) -> bool {
        self.pushed
    }

    fn is_dead(&self) -> bool {
        self.dead
    }

    fn predictions_pending(&self) -> bool {
        // (1.16.5 and older have no answer to a click on a door)
        !self.predicted.is_empty() || self.opened.is_some() && P::as_modern(&self.state).is_some()
    }

    fn set_aim(&mut self, yaw: f32, pitch: f32) {
        self.aim = (yaw, pitch);
    }

    fn planned_look(&self) -> (f32, f32) {
        let o = P::observe(&self.state);
        let mut t = self.turner;
        t.step(o.yaw, o.pitch, self.aim)
    }

    fn set_keys(&mut self, keys: Keys) {
        self.keys = keys;
    }

    fn left_button(&self) -> bool {
        self.left
    }

    fn set_left_button(&mut self, on: bool) {
        self.left = on;
    }

    fn targets(&self, block: [i32; 3]) -> bool {
        self.ray().is_some_and(|(b, _)| b == block)
    }

    fn broken(&self) -> u64 {
        u64::from(self.digs)
    }

    fn hit_delay(&self) -> u32 {
        self.hit_delay
    }

    fn creative(&self) -> bool {
        self.creative
    }

    fn place_against(&mut self, against: [i32; 3], dir: [i32; 3]) -> bool {
        if self.ray() != Some((against, dir)) {
            return false;
        }
        let clicked = self.world.raw_block(against[0], against[1], against[2]);
        if !self.keys.sneak && clicked.is_some_and(|r| self.activates.contains(&r)) {
            self.activated += 1;
            return true;
        }
        let pos = [
            against[0] + dir[0],
            against[1] + dir[1],
            against[2] + dir[2],
        ];
        if self.overlaps_player(pos) {
            self.overlapping += 1;
            return false;
        }
        if !self.class(pos).has(crate::class::flag::REPLACEABLE) {
            return false;
        }
        if let Some(k) = &mut self.kit {
            if (k.block)(k.item(k.held)).is_none() {
                k.bad_places += 1;
                return false;
            }
            k.hotbar[usize::from(k.held)].1 -= 1;
        }
        self.places += 1;
        if !self.protected.contains(&pos) {
            self.pending
                .push((2, pos, crate::sim::stone_raw(P::VERSION)));
        }
        true
    }

    fn held_slot(&self) -> u8 {
        self.kit.as_ref().map_or(0, |k| k.held)
    }

    fn select_slot(&mut self, slot: u8) {
        let digging = self.left && self.digging.is_some();
        if let Some(k) = &mut self.kit
            && slot != k.held
        {
            k.mid_dig += u32::from(digging);
            k.held = slot;
            k.selects.push(slot);
        }
    }

    fn dig_ticks(
        &self,
        _version: Version,
        _max_hardness: f64,
        _cache: &mut super::ToolCache,
    ) -> Option<DigTicks> {
        let k = self.kit.as_ref()?;
        let (ticks, items) = (k.ticks, k.hotbar.map(|(id, n)| if n > 0 { id } else { 0 }));
        Some(DigTicks(std::sync::Arc::new(move |raw: u32| {
            std::iter::once(0)
                .chain(items)
                .filter_map(|i| ticks(i, raw))
                .reduce(f64::min)
        })))
    }

    fn dig_slot(&self, block: [i32; 3]) -> Option<u8> {
        let k = self.kit.as_ref()?;
        let raw = self.world.raw_block(block[0], block[1], block[2])?;
        k.best(raw).map(|b| b.0)
    }

    fn may_dig(&self, block: [i32; 3], _any: bool) -> bool {
        !self.forbidden.contains(&block)
    }

    fn build_slots(&self, _version: Version, throwaway: &[String]) -> Option<[u32; 9]> {
        let k = self.kit.as_ref()?;
        let mut out = [0; 9];
        for (s, n) in out.iter_mut().enumerate() {
            let (id, count) = k.hotbar[s];
            if let Some(name) = (k.block)(id)
                && (s == usize::from(k.held) || throwaway.iter().any(|t| t == name))
            {
                *n = count;
            }
        }
        Some(out)
    }

    fn activate(&mut self, block: [i32; 3]) -> bool {
        if self.ray().map(|(b, _)| b) != Some(block) {
            return false;
        }
        self.clicks += 1;
        if let Some(changes) = crate::door::toggle(P::VERSION, &self.world, block) {
            let Some(server) = self.doors else {
                for (p, raw) in changes {
                    self.pending.push((2, p, raw));
                }
                return true;
            };
            let at = P::observe(&self.state).pos;
            let mut before = Vec::new();
            for (p, raw) in changes {
                before.push((p, self.world.raw_block(p[0], p[1], p[2]).unwrap_or(0)));
                self.world.set.insert(p, raw);
            }
            self.opened = Some((server.answer, at, before));
        }
        true
    }

    fn modern_player(&self) -> Option<&ghast_physics::modern::PlayerState> {
        P::as_modern(&self.state)
    }

    /// A tick late at each end: a use starts and ends after the behaviours' tick.
    fn using_item(&self) -> bool {
        self.ticks > 0 && self.using.contains(&(self.ticks - 1))
    }

    fn safe_drop(&self) -> Option<f64> {
        if let Some(p) = P::as_modern(&self.state) {
            return crate::plan::Limits::safe_drop(p);
        }
        super::live::legacy_limits(self)?.max_fall
    }

    fn air_supply(&self) -> Option<i32> {
        (!self.hide_air).then_some(self.air)
    }

    fn breathes_under_water(&self) -> bool {
        self.breathing
    }

    fn busy(&self) -> Option<super::Busy> {
        self.busy_at
            .as_ref()
            .filter(|(r, _)| r.contains(&self.ticks))
            .map(|(_, b)| *b)
    }

    fn legacy_live(&self, live: &mut crate::physics::Live) {
        if !self.hide_live {
            P::feed(live, &self.state);
        }
    }

    fn stepped(&mut self, f: &Follower, status: FollowStatus) {
        use std::hash::Hash;
        if self.digest.file.is_none() {
            return;
        }
        let can_pause = f.can_pause_io(self);
        let d = &mut self.digest;
        status.hash(d);
        f.stats().hash(d);
        d.mix(f.steps_done() as u64);
        d.mix(f.path_changes());
        for b in [f.is_planning(), f.is_paused(), f.braking(), can_pause] {
            d.mix(u64::from(b));
        }
        match f.waypoint() {
            Some(p) => p.iter().for_each(|x| d.mix(x.to_bits())),
            None => d.mix(1),
        }
    }
}

/// How a drive went.
#[derive(Debug)]
pub(crate) struct Drive {
    pub(crate) status: FollowStatus,
    pub(crate) ticks: u32,
    /// Ticks the follower stood still planning.
    pub(crate) planning_ticks: u32,
    /// The longest follower tick (wall clock).
    pub(crate) worst_tick: Duration,
    pub(crate) plans: u64,
    pub(crate) end: [f64; 3],
}

/// Drives `follower` to `goal` from standing at `feet`, at most `max` ticks.
pub(crate) fn drive<P: Physics, W: BlockSource>(
    world: &W,
    feet: [f64; 3],
    mut follower: Follower,
    goal: Goal,
    max: u32,
) -> Drive {
    let mut io = SimIo::<P, W>::new(world, feet);
    drive_io(&mut io, &mut follower, goal, max)
}

/// [`drive`] with a prepared simulated client.
pub(crate) fn drive_io<P: Physics, W: BlockSource>(
    io: &mut SimIo<'_, P, W>,
    follower: &mut Follower,
    goal: Goal,
    max: u32,
) -> Drive {
    follower.goto(goal);
    let mut d = Drive {
        status: FollowStatus::Moving,
        ticks: 0,
        planning_ticks: 0,
        worst_tick: Duration::ZERO,
        plans: 0,
        end: io.feet(),
    };
    while d.ticks < max {
        let t0 = Instant::now();
        d.status = follower.step(io);
        // The first tick of a process also measures the move costs once.
        if d.ticks > 0 {
            d.worst_tick = d.worst_tick.max(t0.elapsed());
        }
        if follower.is_planning() {
            d.planning_ticks += 1;
        }
        d.ticks += 1;
        if d.status != FollowStatus::Moving {
            break;
        }
        io.advance();
    }
    d.plans = follower.plans();
    d.end = io.feet();
    d
}

pub(super) const STONE18: u16 = 1 << 4;

pub(super) fn rng(s: &mut u64) -> u64 {
    *s ^= *s << 13;
    *s ^= *s >> 7;
    *s ^= *s << 17;
    *s
}

/// A perfect maze (recursive backtracker) of `n` × `n` cells with `h`-high stone walls on
/// a stone floor at y = 63; grid (2n + 1)², corner (ox, oz). Cell (i, j) has its feet
/// block at (ox + 2i + 1, 64, oz + 2j + 1). Entrances: west of cell (0, 0), east of
/// cell (n - 1, n - 1).
pub(crate) fn maze<B: Copy>(
    w: &mut ghast_physics::MemoryWorld<B>,
    (ox, oz): (i32, i32),
    n: i32,
    h: i32,
    seed: u64,
) {
    let size = 2 * n + 1;
    w.fill_raw(
        [ox, 64, oz],
        [ox + size - 1, 63 + h, oz + size - 1],
        STONE18,
    );
    let carve = |w: &mut ghast_physics::MemoryWorld<B>, gx: i32, gz: i32| {
        w.fill_raw([ox + gx, 64, oz + gz], [ox + gx, 63 + h, oz + gz], 0);
    };
    let mut s = seed | 1;
    let mut seen = vec![false; (n * n) as usize];
    let mut stack = vec![(0, 0)];
    seen[0] = true;
    carve(w, 1, 1);
    while let Some(&(cx, cz)) = stack.last() {
        let nb: Vec<(i32, i32)> = [(1, 0), (-1, 0), (0, 1), (0, -1)]
            .iter()
            .map(|(dx, dz)| (cx + dx, cz + dz))
            .filter(|&(x, z)| x >= 0 && z >= 0 && x < n && z < n && !seen[(z * n + x) as usize])
            .collect();
        if nb.is_empty() {
            stack.pop();
            continue;
        }
        let (nx, nz) = nb[(rng(&mut s) % nb.len() as u64) as usize];
        seen[(nz * n + nx) as usize] = true;
        carve(w, 2 * nx + 1, 2 * nz + 1);
        carve(w, cx + nx + 1, cz + nz + 1);
        stack.push((nx, nz));
    }
    carve(w, 0, 1);
    carve(w, size - 1, size - 2);
}

/// A flat stone world over chunks -r..=r.
pub(crate) fn flat(r: i32) -> ghast_physics::v1_8::MemoryWorld {
    flat_in(ghast_physics::v1_8::memory_world(), r)
}

/// [`flat`] in a world of any version with 1.8 raw ids (1.8 and 1.12).
pub(crate) fn flat_in<B: Copy>(
    mut w: ghast_physics::MemoryWorld<B>,
    r: i32,
) -> ghast_physics::MemoryWorld<B> {
    w.load_chunks(-r, -r, r, r);
    w.fill_raw(
        [-16 * r, 63, -16 * r],
        [16 * r + 15, 63, 16 * r + 15],
        STONE18,
    );
    w
}

pub(super) fn follower() -> Follower {
    Follower::new(Pathfinder::new(Config::default()), FollowConfig::default())
}

/// Drives `follower` to `goal` from `feet`; at tick `at` the blocks of `change` are set
/// (raw states, as a server's block updates would). Returns the status, the plans and
/// the smallest distance from the player's centre to `near` after the change.
pub(crate) fn drive_changing<P: Physics, W: BlockSource>(
    world: &W,
    feet: [f64; 3],
    goal: Goal,
    at: u32,
    change: &[([i32; 3], u32)],
    near: [f64; 2],
) -> (FollowStatus, u64, u32, f64) {
    let mut io = SimIo::<P, W>::new(world, feet);
    let mut f = follower();
    f.goto(goal);
    let mut status = FollowStatus::Moving;
    let mut closest = f64::INFINITY;
    let mut plans_near = 0;
    for t in 0..3000 {
        if t == at {
            for &(p, raw) in change {
                io.world.set.insert(p, raw);
            }
        }
        status = f.step(&mut io);
        if status != FollowStatus::Moving {
            break;
        }
        io.advance();
        if t >= at {
            let p = io.feet();
            let d = (p[0] - near[0]).hypot(p[2] - near[1]);
            if d < 1.2 && closest >= 1.2 {
                plans_near = f.plans();
            }
            closest = closest.min(d);
        }
    }
    // The plans made before the player first came near the changed blocks.
    assert!(
        closest >= 1.2 || plans_near >= 2,
        "no replan before reaching the change"
    );
    let st = f.stats();
    assert_eq!(u64::from(st.plans), f.plans());
    assert_eq!((st.replans, st.world_replans), (0, st.plans - 1), "{st:?}");
    assert!(st.expanded > 0 && st.planning_ticks >= st.plans && st.steps > 0);
    (status, f.plans(), io.clicks, closest)
}

/// A 26.2 block's state id.
pub(crate) fn id262(spec: &str) -> u16 {
    ghast_data::v26_2::BlockState::parse(spec)
        .unwrap_or_else(|| panic!("{spec}"))
        .id()
}

/// Drives a follower in `io` to `goal` for at most `max` ticks.
pub(crate) fn run<P: Physics, W: BlockSource>(
    io: &mut SimIo<'_, P, W>,
    mut f: Follower,
    goal: Goal,
    max: u32,
) -> FollowStatus {
    f.goto(goal);
    let mut status = FollowStatus::Moving;
    for _ in 0..max {
        status = f.step(io);
        if status != FollowStatus::Moving {
            break;
        }
        io.advance();
    }
    status
}
