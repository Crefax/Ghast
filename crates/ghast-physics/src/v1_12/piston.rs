//! Pistons on the 1.12.2 client: the blocks a piston moves, their collision while they travel,
//! and how they move the player.
//!
//! As on 1.8.9 the client runs the piston itself on a block-action packet (the same block
//! choice, plus push-only blocks such as glazed terracotta) and ticks the moving blocks after the
//! player. The 1.11+ block entity pushes differently: every tick it advances by 0.5, finds the
//! entities in the slab its leading faces sweep, and moves each by how far the moved boxes overlap
//! it (plus 0.01, at most the step) with the piston move type, which allows at most 0.51 per axis
//! per world tick and skips the sneak edge guard. A slime block also sets the velocity. A
//! retracting head pulls an entity it overlapped back with it. While a block moves, the entity
//! being pushed does not collide with blocks moving the same way; everyone else collides with
//! the moving block's boxes at its current progress (and a retracting base keeps its extended
//! box).
//!
//! [`Pistons`] holds the moving blocks in vanilla's ticking order; world changes are returned as
//! [`Edits`] (apply them in order). [`tick_with_pistons`] replaces the player tick while any
//! block moves; a world without moving blocks takes the plain tick.
//!
//! [`Pistons`] also holds the shulker box lids that are out (`ShulkerBoxBlockEntity`, opened and
//! closed by block actions, see [`Pistons::block_event`]): while a lid is not closed its block
//! collides as one box, the cube stretched along the facing by half the lid's progress, and a
//! moving lid pushes what is in its way (the overlap plus 0.01, an ordinary move without the
//! piston limit), as on 1.16.5.

use ghast_data::v1_12::{Block, BlockState};

use super::blocks::{
    BoxList, BoxSink, actual_shape, add_actual_collision_boxes, is_valid_pos, state_at,
};
use super::ext::PlayerExt;
use super::player::{Options, PlayerState, piston_move, tick_with_moving};
use crate::input::{Packets, TickInput};
use crate::math::{Aabb, BoxOps, sorted_box};
use crate::shulker_lid::{self, Anim};
use crate::world::{BlockView, WorldBorder};

/// Block id of the moving-piston block (`piston_extension`).
pub const MOVING_PISTON: u8 = 36;
/// Block ids of the shulker boxes (white to black).
const SHULKER_BOXES: std::ops::RangeInclusive<u8> = 219..=234;
/// No piston pushes the entity that moves (nothing is left out of its collisions).
const NO_PUSH: Facing = 6;

/// A shulker box block (any colour).
#[inline]
fn is_shulker_box(id: u8) -> bool {
    SHULKER_BOXES.contains(&id)
}

/// The block's collision depends on a block entity [`Pistons`] keeps (a moving-piston block or a
/// shulker box): the player's collision query asks [`Pistons::collision_into`] there.
#[inline(always)]
pub(super) fn has_entity_boxes(s: BlockState) -> bool {
    let id = s.block().id();
    id == MOVING_PISTON || is_shulker_box(id)
}
const STICKY_PISTON: u8 = 29;
const PISTON: u8 = 33;
const PISTON_HEAD: u8 = 34;
const OBSIDIAN: u8 = 49;
const SLIME: u8 = 165;
const PUSH_LIMIT: usize = 12;

/// A 1.12 direction id: 0 down, 1 up, 2 north, 3 south, 4 west, 5 east.
pub type Facing = u8;

/// Block offset of a direction id.
#[inline]
#[must_use]
pub const fn offset(f: Facing) -> [i32; 3] {
    match f {
        0 => [0, -1, 0],
        1 => [0, 1, 0],
        2 => [0, 0, -1],
        3 => [0, 0, 1],
        4 => [-1, 0, 0],
        _ => [1, 0, 0],
    }
}

#[inline]
const fn opposite(f: Facing) -> Facing {
    f ^ 1
}

/// Axis of a direction: 0 y, 1 z, 2 x.
#[inline]
const fn axis(f: Facing) -> u8 {
    f >> 1
}

/// Index into `[x, y, z]` of a direction's axis.
#[inline]
const fn axis_index(f: Facing) -> usize {
    [1, 2, 0][(f >> 1) as usize]
}

#[inline]
fn step(p: [i32; 3], f: Facing, n: i32) -> [i32; 3] {
    let o = offset(f);
    [p[0] + o[0] * n, p[1] + o[1] * n, p[2] + o[2] * n]
}

/// One moving block (vanilla's piston block entity at a moving-piston block).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MovingBlock {
    /// Where the block entity is (the moving block's destination).
    pub pos: [i32; 3],
    /// The block that is moving; it is placed at `pos` when the move ends.
    pub pushed: BlockState,
    /// The piston's facing.
    pub facing: Facing,
    /// Moving away from the piston.
    pub extending: bool,
    /// The piston's own part: the head going out, or the base of a retracting piston.
    pub source: bool,
    /// Progress `0..=1` after the last tick.
    pub progress: f32,
    /// Progress before the last tick.
    pub last_progress: f32,
    removed: bool,
    /// The neighbour-dependent part of the pushed block's actual state where it stood
    /// (`blocks::actual_shape`): 1.12 moves the actual state.
    actual: u8,
}

impl MovingBlock {
    /// The direction it moves in.
    fn moves(&self) -> Facing {
        if self.extending {
            self.facing
        } else {
            opposite(self.facing)
        }
    }

    /// `extending ? p - 1 : 1 - p`: the offset from `pos` at progress `p`, in blocks.
    fn shift(&self, p: f32) -> f32 {
        if self.extending { p - 1.0 } else { 1.0 - p }
    }

    /// What moves (`method_13759`): a retracting base moves its head.
    fn moving_shape(&self) -> Shape {
        if !self.extending && self.source {
            Shape::Head {
                facing: self.pushed.meta() & 7,
                short: false,
            }
        } else {
            Shape::State(self.pushed, self.actual)
        }
    }
}

/// A shape that moves: a block state, or a piston head (its `short` arm is not a meta bit).
#[derive(Clone, Copy)]
enum Shape {
    State(BlockState, u8),
    Head { facing: Facing, short: bool },
}

/// Piston head plate by facing.
const HEAD_PLATE: [[f64; 6]; 6] = [
    [0.0, 0.0, 0.0, 1.0, 0.25, 1.0],
    [0.0, 0.75, 0.0, 1.0, 1.0, 1.0],
    [0.0, 0.0, 0.0, 1.0, 1.0, 0.25],
    [0.0, 0.0, 0.75, 1.0, 1.0, 1.0],
    [0.0, 0.0, 0.0, 0.25, 1.0, 1.0],
    [0.75, 0.0, 0.0, 1.0, 1.0, 1.0],
];
/// Piston head arm by facing (full length).
const HEAD_ARM: [[f64; 6]; 6] = [
    [0.375, 0.25, 0.375, 0.625, 1.25, 0.625],
    [0.375, -0.25, 0.375, 0.625, 0.75, 0.625],
    [0.375, 0.375, 0.25, 0.625, 0.625, 1.25],
    [0.375, 0.375, -0.25, 0.625, 0.625, 0.75],
    [0.25, 0.375, 0.375, 1.25, 0.625, 0.625],
    [-0.25, 0.375, 0.375, 0.75, 0.625, 0.625],
];
/// Piston head arm by facing (short).
const HEAD_ARM_SHORT: [[f64; 6]; 6] = [
    [0.375, 0.25, 0.375, 0.625, 1.0, 0.625],
    [0.375, 0.0, 0.375, 0.625, 0.75, 0.625],
    [0.375, 0.375, 0.25, 0.625, 0.625, 1.0],
    [0.375, 0.375, 0.0, 0.625, 0.625, 0.75],
    [0.25, 0.375, 0.375, 1.0, 0.625, 0.625],
    [0.0, 0.375, 0.375, 0.75, 0.625, 0.625],
];

/// A local box placed at a block position (`Box.offset(BlockPos)`).
#[inline]
fn at(b: &[f64; 6], x: i32, y: i32, z: i32) -> Aabb {
    let (fx, fy, fz) = (f64::from(x), f64::from(y), f64::from(z));
    Aabb::new(
        b[0] + fx,
        b[1] + fy,
        b[2] + fz,
        b[3] + fx,
        b[4] + fy,
        b[5] + fz,
    )
}

/// Appends the boxes of `shape` at block `pos` that intersect `query` (vanilla
/// `appendCollisionBoxes`).
fn shape_boxes<W: BlockView<State = BlockState>>(
    w: &W,
    shape: Shape,
    pos: [i32; 3],
    query: Aabb,
    out: &mut BoxList,
) {
    match shape {
        Shape::Head { facing, short } => {
            let f = (facing as usize).min(5);
            let arm = if short {
                &HEAD_ARM_SHORT[f]
            } else {
                &HEAD_ARM[f]
            };
            for b in [&HEAD_PLATE[f], arm] {
                let w = at(b, pos[0], pos[1], pos[2]);
                if query.intersects(&w) {
                    out.push(w);
                }
            }
        }
        Shape::State(s, actual) => {
            let mut sink = BoxSink { query, out };
            add_actual_collision_boxes(w, pos[0], pos[1], pos[2], s, actual, &mut sink);
        }
    }
}

/// World changes in the order the client makes them: `(position, new state)`.
pub type Edits = Vec<([i32; 3], BlockState)>;

/// The moving blocks of a client world, in vanilla's ticking order, and the player's piston
/// move budget of the current world tick.
///
/// It also holds the shulker box lids that are not closed (see [`Pistons::block_event`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pistons {
    /// Some moving block or lid exists: the one field the plain tick reads ([`Pistons::sync`]
    /// keeps it after every change of `blocks` / `lids`).
    active: bool,
    blocks: Vec<MovingBlock>,
    lids: Vec<Lid>,
    /// Piston movement of the player so far in world tick `delta_time` (per axis x, y, z).
    delta: [f64; 3],
    delta_time: i64,
}

/// A shulker box block entity whose lid is not at rest.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lid {
    pos: [i32; 3],
    /// The shulker box block id (colour) the block entity belongs to.
    block: u8,
    anim: Anim,
}

/// A shulker box lid that is not at rest ([`Pistons::lids`]).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ShulkerLid {
    /// The box's block position.
    pub pos: [i32; 3],
    /// Animation stage ordinal: 0 closed, 1 opening, 2 opened, 3 closing.
    pub stage: u8,
    /// Progress `0..=1` after the last tick.
    pub progress: f32,
    /// Progress before the last tick.
    pub last_progress: f32,
}

impl Pistons {
    /// No moving blocks.
    #[must_use]
    pub const fn new() -> Pistons {
        Pistons {
            active: false,
            blocks: Vec::new(),
            lids: Vec::new(),
            delta: [0.0; 3],
            delta_time: 0,
        }
    }

    /// `true` when nothing moves and no shulker box lid is out (the plain tick applies).
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        !self.active
    }

    /// Recomputes [`Pistons::active`] after `blocks` or `lids` changed.
    #[inline]
    fn sync(&mut self) {
        self.active = !self.blocks.is_empty() || !self.lids.is_empty();
    }

    /// The shulker box lids that are not at rest, in ticking order.
    pub fn lids(&self) -> impl Iterator<Item = ShulkerLid> + '_ {
        self.lids.iter().map(|l| ShulkerLid {
            pos: l.pos,
            stage: l.anim.stage as u8,
            progress: l.anim.progress,
            last_progress: l.anim.last,
        })
    }

    /// The live moving blocks in ticking order.
    pub fn iter(&self) -> impl Iterator<Item = &MovingBlock> {
        self.blocks.iter().filter(|b| !b.removed)
    }

    /// `true` when a live moving block's cell, grown by one block, meets `bb`: a piston may
    /// move or push what is in `bb` this tick.
    #[must_use]
    pub fn touches(&self, bb: &Aabb) -> bool {
        self.iter().any(|m| {
            bb.intersects(&Aabb::new(
                f64::from(m.pos[0]) - 1.0,
                f64::from(m.pos[1]) - 1.0,
                f64::from(m.pos[2]) - 1.0,
                f64::from(m.pos[0]) + 2.0,
                f64::from(m.pos[1]) + 2.0,
                f64::from(m.pos[2]) + 2.0,
            ))
        })
    }

    /// The live moving block at a position.
    #[must_use]
    pub fn at(&self, pos: [i32; 3]) -> Option<&MovingBlock> {
        self.blocks.iter().find(|b| !b.removed && b.pos == pos)
    }

    fn index_at(&self, pos: [i32; 3]) -> Option<usize> {
        self.blocks.iter().position(|b| !b.removed && b.pos == pos)
    }

    /// Forgets every moving block and lid (world unload, dimension change).
    pub fn clear(&mut self) {
        self.blocks.clear();
        self.lids.clear();
        self.sync();
    }

    /// A new client player entity: its piston move budget starts over.
    pub fn reset_player(&mut self) {
        self.delta = [0.0; 3];
        self.delta_time = 0;
    }

    /// Keeps only the moving blocks for which `keep` is `true` (e.g. those whose world block is
    /// still a moving-piston block after a packet changed blocks).
    pub fn retain(&mut self, mut keep: impl FnMut(&MovingBlock) -> bool) {
        self.blocks.retain(|b| !b.removed && keep(b));
        self.sync();
    }

    /// A block at `pos` changed from `old` to `new` in the client world: a moving-piston block
    /// replaced by another block drops its moving block; a shulker box replaced by another
    /// block (another colour too) drops its lid (the client removes the block entity of a
    /// replaced block; a turned box keeps it).
    pub fn block_changed(&mut self, pos: [i32; 3], old: BlockState, new: BlockState) {
        if old.block().id() == MOVING_PISTON
            && new.block().id() != MOVING_PISTON
            && let Some(i) = self.index_at(pos)
        {
            self.blocks.remove(i);
        }
        if old.block() != new.block() && !self.lids.is_empty() {
            self.lids.retain(|l| l.pos != pos);
        }
        self.sync();
    }

    /// Server block updates (applied to `world`) replaced shulker boxes whose lid is not at rest:
    /// their block entities are gone, so a box put back later is a new, closed one. Call it after
    /// each block-update packet while [`Pistons::is_empty`] is `false` (the old states are not
    /// needed: a lid remembers its box).
    #[cold]
    #[inline(never)]
    pub fn drop_replaced_lids<W: BlockView<State = BlockState>>(&mut self, world: &W) {
        if self.lids.is_empty() {
            return;
        }
        self.lids
            .retain(|l| world.block(l.pos[0], l.pos[1], l.pos[2]).block().id() == l.block);
        self.sync();
    }

    /// The moving blocks and lids inside chunk column `(cx, cz)` are gone.
    pub fn chunk_replaced(&mut self, cx: i32, cz: i32) {
        self.blocks
            .retain(|b| !(b.pos[0] >> 4 == cx && b.pos[2] >> 4 == cz));
        self.lids
            .retain(|b| !(b.pos[0] >> 4 == cx && b.pos[2] >> 4 == cz));
        self.sync();
    }

    fn add(&mut self, mut b: MovingBlock) {
        if let Some(i) = self.index_at(b.pos) {
            self.blocks[i].removed = true;
        }
        b.removed = false;
        self.blocks.push(b);
        self.active = true;
    }

    fn drop_removed(&mut self) {
        self.blocks.retain(|b| !b.removed);
        self.sync();
    }

    #[cold]
    #[inline(never)]
    fn lid_event(&mut self, pos: [i32; 3], block: u8, count: u8) -> bool {
        let i = match self.lids.iter().position(|l| l.pos == pos) {
            Some(i) => {
                if self.lids[i].block != block {
                    // A replaced block: a new, closed block entity.
                    self.lids[i].block = block;
                    self.lids[i].anim = Anim::CLOSED;
                }
                i
            }
            None => {
                self.lids.push(Lid {
                    pos,
                    block,
                    anim: Anim::CLOSED,
                });
                self.lids.len() - 1
            }
        };
        self.lids[i].anim.viewers(count);
        if self.lids[i].anim.at_rest() {
            self.lids.remove(i);
        }
        self.sync();
        true
    }

    /// The shulker box at `pos` (state `s`) collides as its lid's box: replaces the cube the
    /// caller just added (if it met `query`) by the stretched box. `false`: no lid out there.
    #[cold]
    #[inline(never)]
    fn lid_into(&self, s: BlockState, pos: [i32; 3], query: &Aabb, out: &mut BoxList) -> bool {
        let Some(l) = self.lids.iter().find(|l| l.pos == pos) else {
            return false;
        };
        if s.block().id() != l.block {
            // Another block: its block entity is a new, closed one.
            return false;
        }
        let f = l.anim.shape_progress();
        if f == 0.0 {
            // The cube.
            return true;
        }
        let cube = at(&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0], pos[0], pos[1], pos[2]);
        if out.last() == Some(&cube) {
            out.pop();
        }
        let b = shulker_lid::bounding_box(f, s.meta() % 6);
        let b = at(
            &[b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z],
            pos[0],
            pos[1],
            pos[2],
        );
        if query.intersects(&b) {
            out.push(b);
        }
        true
    }

    /// The block-action packet of a piston (`block`: the packet's block id, which the 1.12
    /// client ignores: the block at `pos` handles it; `action` 0 extend / 1 retract, `data` the
    /// facing): runs the client's piston at `pos` against `world` and appends the world changes
    /// to `edits` (apply them in order). `false`: ignored (no piston at `pos`).
    ///
    /// A shulker box at `pos` takes action 1 (its viewer count `data`): 1 starts its lid
    /// opening, 0 closing (`ShulkerBoxBlockEntity.onBlockAction`), other counts change nothing.
    pub fn block_event<W: BlockView<State = BlockState>>(
        &mut self,
        world: &W,
        pos: [i32; 3],
        block: u8,
        action: u8,
        data: u8,
        edits: &mut Edits,
    ) -> bool {
        let s = world.block(pos[0], pos[1], pos[2]);
        if is_shulker_box(s.block().id()) {
            return action == 1 && self.lid_event(pos, s.block().id(), data);
        }
        let start = edits.len();
        let mut ov = Overlay {
            w: world,
            edits,
            start,
            pistons: self,
        };
        let r = ov.on_event(pos, block, action, data);
        self.drop_removed();
        r
    }

    /// The block-entity half of a client tick without the player (it rides: not pushed here).
    pub fn tick_blocks<W: BlockView<State = BlockState>>(
        &mut self,
        world: &W,
        time: i64,
        edits: &mut Edits,
    ) {
        if !self.is_empty() {
            let mut a = Actors {
                p: None,
                others: &mut [],
                player_rank: 0,
                player_section: None,
            };
            tick_moving(&mut a, world, time, self, edits);
        }
    }

    /// [`Pistons::tick_blocks`] with the other entities of the client world, which the moving
    /// blocks push as in [`Pistons::tick_after_entities_among`]; the player (riding) is not
    /// pushed.
    pub fn tick_blocks_among<W: BlockView<State = BlockState>>(
        &mut self,
        world: &W,
        others: &mut [PistonEntity],
        time: i64,
        edits: &mut Edits,
    ) {
        if !self.is_empty() {
            let mut a = Actors {
                p: None,
                others,
                player_rank: 0,
                player_section: None,
            };
            tick_moving(&mut a, world, time, self, edits);
        }
    }

    /// Adds the boxes of the moving block at `(x, y, z)` that intersect `query` to `out`
    /// (`PistonBlockEntity` collision while it moves). `pushing`: the direction the entity
    /// asking is being pushed in (blocks moving that way are left out). A shulker box with its
    /// lid out collides as the lid's box instead of the cube already in `out`.
    pub(super) fn collision_into<W: BlockView<State = BlockState>>(
        &self,
        w: &W,
        pos: [i32; 3],
        query: &Aabb,
        pushing: Option<Facing>,
        out: &mut BoxList,
    ) {
        if !self.lids.is_empty() && self.lid_into(w.block(pos[0], pos[1], pos[2]), pos, query, out)
        {
            return;
        }
        let Some(m) = self.at(pos) else {
            return;
        };
        if !m.extending && m.source {
            // The retracting base keeps its extended box.
            let base = BlockState::new(m.pushed.block(), m.pushed.meta() | 8);
            shape_boxes(w, Shape::State(base, 0), pos, *query, out);
        }
        // Progress is never NaN: `!(p < 1)` is `p >= 1`.
        if m.progress >= 1.0 || pushing != Some(m.moves()) {
            let shape = if m.source {
                Shape::Head {
                    facing: m.facing,
                    short: m.extending != (1.0 - m.progress < 0.25),
                }
            } else {
                Shape::State(m.pushed, m.actual)
            };
            let f = m.shift(m.progress);
            let o = offset(m.facing);
            let (d, e, g) = (
                f64::from(o[0] as f32 * f),
                f64::from(o[1] as f32 * f),
                f64::from(o[2] as f32 * f),
            );
            let n = out.len();
            shape_boxes(w, shape, pos, query.offset(-d, -e, -g), out);
            out.offset_from(n, d, e, g);
        }
    }
}

/// A world view with changes not yet applied on top (later changes win).
struct Layered<'a, W> {
    w: &'a W,
    edits: &'a [([i32; 3], BlockState)],
}

impl<W: BlockView<State = BlockState>> BlockView for Layered<'_, W> {
    type State = BlockState;

    #[inline]
    fn block(&self, x: i32, y: i32, z: i32) -> BlockState {
        for (p, s) in self.edits.iter().rev() {
            if *p == [x, y, z] {
                return *s;
            }
        }
        self.w.block(x, y, z)
    }

    #[inline]
    fn is_chunk_loaded(&self, cx: i32, cz: i32) -> bool {
        self.w.is_chunk_loaded(cx, cz)
    }

    #[inline]
    fn world_border(&self) -> WorldBorder {
        self.w.world_border()
    }
}

/// The world with the changes made since `start` on top, recording changes and keeping the
/// moving blocks in step with the client world's rules.
struct Overlay<'a, W> {
    w: &'a W,
    edits: &'a mut Edits,
    start: usize,
    pistons: &'a mut Pistons,
}

/// The piston behaviour of a block (oracle `piston_facts.jsonl.gz`; the same for every state of
/// a block in 1.12.2).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Behaviour {
    Normal,
    Destroy,
    Block,
    PushOnly,
}

fn behaviour(id: u8) -> Behaviour {
    match id {
        6
        | 8..=11
        | 18
        | 26
        | 30..=32
        | 37..=40
        | 50
        | 51
        | 55
        | 59
        | 64
        | 65
        | 69..=72
        | 75..=78
        | 81
        | 83
        | 86
        | 91..=94
        | 103..=106
        | 111
        | 115
        | 122
        | 127
        | 131
        | 132
        | 140..=144
        | 147..=150
        | 161
        | 175
        | 193..=197
        | 199
        | 200
        | 207
        | 217
        | 219..=234 => Behaviour::Destroy,
        29 | 33 | 34 | 36 | 90 | 119 | 145 | 166 | 209 => Behaviour::Block,
        235..=250 => Behaviour::PushOnly,
        _ => Behaviour::Normal,
    }
}

/// Hardness -1.
fn unbreakable(id: u8) -> bool {
    matches!(id, 7 | 36 | 90 | 119 | 120 | 137 | 166 | 209..=211 | 255)
}

/// Blocks with a block entity.
fn has_block_entity(id: u8) -> bool {
    matches!(
        id,
        23 | 25
            | 26
            | 36
            | 52
            | 54
            | 61..=63
            | 68
            | 84
            | 116
            | 117
            | 119
            | 130
            | 137
            | 138
            | 140
            | 144
            | 146
            | 149..=151
            | 154
            | 158
            | 176..=178
            | 209..=211
            | 219..=234
            | 255
    )
}

#[inline]
fn is_piston(id: u8) -> bool {
    id == PISTON || id == STICKY_PISTON
}

impl<W: BlockView<State = BlockState>> Overlay<'_, W> {
    #[inline]
    fn get(&self, p: [i32; 3]) -> BlockState {
        let v = Layered {
            w: self.w,
            edits: &self.edits[self.start..],
        };
        state_at(&v, p[0], p[1], p[2])
    }

    /// The client world's `setBlockState`.
    fn set(&mut self, p: [i32; 3], s: BlockState) {
        if !is_valid_pos(p[0], p[1], p[2]) || !self.w.is_chunk_loaded(p[0] >> 4, p[2] >> 4) {
            return;
        }
        let old = self.get(p);
        if old == s {
            return;
        }
        if old.block().id() == MOVING_PISTON
            && s.block().id() != MOVING_PISTON
            && let Some(i) = self.pistons.index_at(p)
        {
            self.pistons.blocks[i].removed = true;
        }
        self.edits.push((p, s));
    }

    fn add_moving(
        &mut self,
        pos: [i32; 3],
        pushed: BlockState,
        facing: Facing,
        extending: bool,
        source: bool,
        actual: u8,
    ) {
        if !is_valid_pos(pos[0], pos[1], pos[2])
            || !self.w.is_chunk_loaded(pos[0] >> 4, pos[2] >> 4)
        {
            return;
        }
        self.pistons.add(MovingBlock {
            pos,
            pushed,
            facing,
            extending,
            source,
            progress: 0.0,
            last_progress: 0.0,
            removed: false,
            actual,
        });
    }

    /// `PistonBlockEntity.finish`.
    fn finish(&mut self, i: usize) {
        let b = self.pistons.blocks[i];
        if b.last_progress < 1.0 {
            let m = &mut self.pistons.blocks[i];
            m.progress = 1.0;
            m.last_progress = 1.0;
            m.removed = true;
            if self.get(b.pos).block().id() == MOVING_PISTON {
                self.set(b.pos, b.pushed);
            }
        }
    }

    /// `World.addBlockAction` -> the world block's `onSyncedBlockEvent` (1.12 dispatches to the
    /// block at the position, not the packet's block): only a piston reacts.
    fn on_event(&mut self, pos: [i32; 3], _block: u8, action: u8, data: u8) -> bool {
        let state = self.get(pos);
        if !is_piston(state.block().id()) {
            return false;
        }
        let facing = state.meta() & 7;
        if facing > 5 {
            return false;
        }
        let sticky = state.block().id() == STICKY_PISTON;
        let moving = Block::from_id(MOVING_PISTON).expect("moving piston");
        match action {
            0 => {
                if !self.move_blocks(pos, facing, true, sticky) {
                    return true;
                }
                self.set(pos, BlockState::new(state.block(), state.meta() | 8));
            }
            1 => {
                if let Some(i) = self.pistons.index_at(step(pos, facing, 1)) {
                    self.finish(i);
                }
                self.set(
                    pos,
                    BlockState::new(moving, facing | if sticky { 8 } else { 0 }),
                );
                self.add_moving(
                    pos,
                    BlockState::new(state.block(), data & 15),
                    facing,
                    false,
                    true,
                    0,
                );
                if sticky {
                    let p2 = step(pos, facing, 2);
                    let b = self.get(p2);
                    let mut finished = false;
                    if b.block().id() == MOVING_PISTON
                        && let Some(i) = self.pistons.index_at(p2)
                        && self.pistons.blocks[i].facing == facing
                        && self.pistons.blocks[i].extending
                    {
                        self.finish(i);
                        finished = true;
                    }
                    let id = b.block().id();
                    if !finished
                        && !b.is_air()
                        && self.movable(b, p2, opposite(facing), false, facing)
                        && (behaviour(id) == Behaviour::Normal || is_piston(id))
                    {
                        self.move_blocks(pos, facing, false, sticky);
                    }
                } else {
                    self.set(step(pos, facing, 1), BlockState::AIR);
                }
            }
            _ => {}
        }
        true
    }

    /// `PistonBlock.isMovable` (`dir`: the way the block would move, `piston`: the piston's
    /// push direction for push-only blocks).
    fn movable(
        &self,
        b: BlockState,
        p: [i32; 3],
        dir: Facing,
        can_break: bool,
        piston: Facing,
    ) -> bool {
        let id = b.block().id();
        if id == OBSIDIAN || !self.w.world_border().contains_block(p[0], p[2]) {
            return false;
        }
        if p[1] < 0 || (dir == 0 && p[1] == 0) || p[1] > 255 || (dir == 1 && p[1] == 255) {
            return false;
        }
        if is_piston(id) {
            if b.meta() & 8 != 0 {
                return false;
            }
        } else {
            if unbreakable(id) {
                return false;
            }
            match behaviour(id) {
                Behaviour::Block => return false,
                Behaviour::Destroy => return can_break,
                Behaviour::PushOnly => return dir == piston,
                Behaviour::Normal => {}
            }
        }
        !has_block_entity(id)
    }

    /// `PistonBlock.move`.
    fn move_blocks(&mut self, pos: [i32; 3], facing: Facing, extend: bool, sticky: bool) -> bool {
        if !extend {
            self.set(step(pos, facing, 1), BlockState::AIR);
        }
        let mut h = Handler::new(pos, facing, extend);
        if !h.calculate(self) {
            return false;
        }
        let states: Vec<BlockState> = h.moved.iter().map(|&m| self.get(m)).collect();
        let actuals: Vec<u8> = {
            let v = Layered {
                w: self.w,
                edits: &self.edits[self.start..],
            };
            h.moved
                .iter()
                .zip(&states)
                .map(|(&m, &s)| actual_shape(&v, m[0], m[1], m[2], s))
                .collect()
        };
        let push = if extend { facing } else { opposite(facing) };
        for &b in h.broken.iter().rev() {
            self.set(b, BlockState::AIR);
        }
        let moving = Block::from_id(MOVING_PISTON).expect("moving piston");
        for (k, &m) in h.moved.iter().enumerate().rev() {
            self.set(m, BlockState::AIR);
            let dst = step(m, push, 1);
            self.set(dst, BlockState::new(moving, facing));
            self.add_moving(dst, states[k], facing, extend, false, actuals[k]);
        }
        if extend {
            let head_pos = step(pos, facing, 1);
            let t = if sticky { 8 } else { 0 };
            let head = Block::from_id(PISTON_HEAD).expect("piston head");
            self.set(head_pos, BlockState::new(moving, facing | t));
            self.add_moving(
                head_pos,
                BlockState::new(head, facing | t),
                facing,
                true,
                true,
                0,
            );
        }
        true
    }
}

/// `PistonHandler`.
struct Handler {
    from: [i32; 3],
    to: [i32; 3],
    dir: Facing,
    moved: Vec<[i32; 3]>,
    broken: Vec<[i32; 3]>,
}

impl Handler {
    fn new(pos: [i32; 3], facing: Facing, extend: bool) -> Handler {
        let (dir, to) = if extend {
            (facing, step(pos, facing, 1))
        } else {
            (opposite(facing), step(pos, facing, 2))
        };
        Handler {
            from: pos,
            to,
            dir,
            moved: Vec::new(),
            broken: Vec::new(),
        }
    }

    fn calculate<W: BlockView<State = BlockState>>(&mut self, ov: &Overlay<'_, W>) -> bool {
        self.moved.clear();
        self.broken.clear();
        let b = ov.get(self.to);
        if !ov.movable(b, self.to, self.dir, false, self.dir) {
            if behaviour(b.block().id()) == Behaviour::Destroy {
                self.broken.push(self.to);
                return true;
            }
            return false;
        }
        if !self.try_move(ov, self.to, self.dir) {
            return false;
        }
        let mut i = 0;
        while i < self.moved.len() {
            let p = self.moved[i];
            if ov.get(p).block().id() == SLIME && !self.move_adjacent(ov, p) {
                return false;
            }
            i += 1;
        }
        true
    }

    fn try_move<W: BlockView<State = BlockState>>(
        &mut self,
        ov: &Overlay<'_, W>,
        pos: [i32; 3],
        from_dir: Facing,
    ) -> bool {
        let mut b = ov.get(pos);
        if b.is_air()
            || !ov.movable(b, pos, self.dir, false, from_dir)
            || pos == self.from
            || self.moved.contains(&pos)
        {
            return true;
        }
        let back = opposite(self.dir);
        let mut i = 1usize;
        if i + self.moved.len() > PUSH_LIMIT {
            return false;
        }
        while b.block().id() == SLIME {
            let bp = step(pos, back, i as i32);
            b = ov.get(bp);
            if b.is_air() || !ov.movable(b, bp, self.dir, false, back) || bp == self.from {
                break;
            }
            i += 1;
            if i + self.moved.len() > PUSH_LIMIT {
                return false;
            }
        }
        let mut j = 0usize;
        for k in (0..i).rev() {
            self.moved.push(step(pos, back, k as i32));
            j += 1;
        }
        let mut l = 1;
        loop {
            let bp = step(pos, self.dir, l);
            if let Some(m) = self.moved.iter().position(|&p| p == bp) {
                self.reorder(j, m);
                for n in 0..=m + j {
                    let p = self.moved[n];
                    if ov.get(p).block().id() == SLIME && !self.move_adjacent(ov, p) {
                        return false;
                    }
                }
                return true;
            }
            let b = ov.get(bp);
            if b.is_air() {
                return true;
            }
            if !ov.movable(b, bp, self.dir, true, self.dir) || bp == self.from {
                return false;
            }
            if behaviour(b.block().id()) == Behaviour::Destroy {
                self.broken.push(bp);
                return true;
            }
            if self.moved.len() >= PUSH_LIMIT {
                return false;
            }
            self.moved.push(bp);
            j += 1;
            l += 1;
        }
    }

    fn reorder(&mut self, from: usize, to: usize) {
        let n = self.moved.len();
        let mut v = Vec::with_capacity(n);
        v.extend_from_slice(&self.moved[..to]);
        v.extend_from_slice(&self.moved[n - from..]);
        v.extend_from_slice(&self.moved[to..n - from]);
        self.moved = v;
    }

    fn move_adjacent<W: BlockView<State = BlockState>>(
        &mut self,
        ov: &Overlay<'_, W>,
        pos: [i32; 3],
    ) -> bool {
        for d in 0..6 {
            if axis(d) != axis(self.dir) && !self.try_move(ov, step(pos, d, 1), d) {
                return false;
            }
        }
        true
    }
}

/// The world seen through its own type, so the moving tick is compiled apart from the plain one.
pub(super) struct Distinct<'a, W>(pub(super) &'a W);

impl<W: BlockView<State = BlockState>> BlockView for Distinct<'_, W> {
    type State = BlockState;

    #[inline(always)]
    fn block(&self, x: i32, y: i32, z: i32) -> BlockState {
        self.0.block(x, y, z)
    }

    #[inline(always)]
    fn is_chunk_loaded(&self, cx: i32, cz: i32) -> bool {
        self.0.is_chunk_loaded(cx, cz)
    }

    #[inline(always)]
    fn world_border(&self) -> WorldBorder {
        self.0.world_border()
    }
}

/// One client tick with moving blocks: the player's tick (with its extension state and the
/// entity boxes `entities`, as [`super::tick_ext`]; moving blocks collide), then every moving
/// block ticks in order and pushes the player; blocks that finish are placed (appended to
/// `edits`). `time` is the client world's time during this tick (it limits the piston movement
/// per world tick). With no moving blocks the result is [`super::tick_ext`]'s.
#[allow(clippy::too_many_arguments)]
pub fn tick_with_pistons<W: BlockView<State = BlockState>>(
    p: &mut PlayerState,
    x: &mut PlayerExt,
    input: &TickInput,
    world: &W,
    options: &Options,
    entities: &[Aabb],
    pistons: &mut Pistons,
    time: i64,
    out: &mut Packets,
    edits: &mut Edits,
) {
    tick_player_among_pistons(p, x, input, world, options, entities, pistons, out);
    pistons.tick_after_entities(p, x, world, entities, time, edits);
}

/// The player's half of [`tick_with_pistons`]: its tick with the moving blocks' collision.
/// Vanilla ticks every other entity (their pushes, attached rockets) after it and the moving
/// blocks last: run those, then [`Pistons::tick_after_entities`].
#[allow(clippy::too_many_arguments)]
pub fn tick_player_among_pistons<W: BlockView<State = BlockState>>(
    p: &mut PlayerState,
    x: &mut PlayerExt,
    input: &TickInput,
    world: &W,
    options: &Options,
    entities: &[Aabb],
    pistons: &Pistons,
    out: &mut Packets,
) {
    let view = Distinct(world);
    tick_with_moving(p, x, input, &view, options, entities, pistons, out);
}

impl Pistons {
    /// The block-entity half of a client tick (`World.tickEntities` after all entities): every
    /// moving block advances and pushes the player; finished blocks are placed (appended to
    /// `edits`). `time` is the client world's time during this tick.
    /// `entities`: the boxes of the boats and live shulkers as they are then (after their
    /// ticks): the player's piston move collides with them, as its own move does.
    #[allow(clippy::too_many_arguments)]
    pub fn tick_after_entities<W: BlockView<State = BlockState>>(
        &mut self,
        p: &mut PlayerState,
        x: &mut PlayerExt,
        world: &W,
        entities: &[Aabb],
        time: i64,
        edits: &mut Edits,
    ) {
        if !self.is_empty() {
            let mut a = Actors {
                p: Some((p, x, entities)),
                others: &mut [],
                player_rank: 0,
                player_section: None,
            };
            tick_moving(&mut a, world, time, self, edits);
        }
    }

    /// [`Pistons::tick_after_entities`] with the other entities of the client world, which the
    /// moving blocks push too (vanilla moves them on the client: `Entity.move` with the piston
    /// move type, their own step height, collision boxes and per-world-tick budget). `others`
    /// is in `World.getEntitiesIn` order (chunk entity lists); `player` is the player's place in
    /// it and its entity section. Their boxes, positions and states are updated in place. The
    /// player's piston moves collide with `entities` (entities not in `others`) and the
    /// collidable `others` as they are at that moment. Searches find an entity by the section
    /// it is filed in ([`PistonEntity::section`]).
    #[allow(clippy::too_many_arguments)]
    pub fn tick_after_entities_among<W: BlockView<State = BlockState>>(
        &mut self,
        p: &mut PlayerState,
        x: &mut PlayerExt,
        world: &W,
        entities: &[Aabb],
        others: &mut [PistonEntity],
        player: PlayerPlace,
        time: i64,
        edits: &mut Edits,
    ) {
        if !self.is_empty() {
            let mut a = Actors {
                p: Some((p, x, entities)),
                others,
                player_rank: player.rank,
                player_section: Some(player.section),
            };
            tick_moving(&mut a, world, time, self, edits);
        }
    }
}

/// Another entity of the client world as the moving blocks see it
/// ([`Pistons::tick_after_entities_among`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PistonEntity {
    /// Its box (updated by the pushes).
    pub bb: Aabb,
    /// Its position (the box's bottom centre after a move).
    pub pos: [f64; 3],
    /// `onGround` on the client (a move sets it; the step-up reads it).
    pub on_ground: bool,
    /// `isInWeb` (a cobweb it touched slows its next move).
    pub in_web: bool,
    /// `stepHeight`.
    pub step_height: f32,
    /// `getPushReaction` is not `IGNORE` and it is not a spectator: pistons move it.
    pub moved: bool,
    /// `getCollisionBoundingBox` is not null (boats, live shulkers): every entity's moves stop
    /// at it.
    pub collidable: bool,
    /// `canBePushed` (live, non-climbing living entities, boats, minecarts).
    pub pushable: bool,
    /// Its moves stop at pushable entities too (`getCollisionBox(entity)`: boats, minecarts).
    pub hits_pushable: bool,
    /// The chunk entity list it is filed in: chunk x, section y (0..16), chunk z (where its
    /// last tick left it; a search finds it there).
    pub section: [i32; 3],
    /// The per-world-tick budget its moves carry from tick to tick.
    pub carry: PistonCarry,
}

/// The player's place among the others ([`Pistons::tick_after_entities_among`]): how many of
/// them come before it in `getEntitiesIn` order, and its entity section (chunk x, section y,
/// chunk z).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlayerPlace {
    /// The number of others before the player.
    pub rank: usize,
    /// Its chunk entity list.
    pub section: [i32; 3],
}

/// `true` when a search over `q` (`World.getEntitiesIn`: the chunks and entity lists of `q`
/// grown by 2) meets an entity filed in `section`.
#[must_use]
pub fn search_finds(section: [i32; 3], q: &Aabb) -> bool {
    let f = |v: f64| crate::math::floor(v / 16.0);
    let (x0, x1) = (f(q.min_x - 2.0), f(q.max_x + 2.0));
    let (z0, z1) = (f(q.min_z - 2.0), f(q.max_z + 2.0));
    let (y0, y1) = (f(q.min_y - 2.0).clamp(0, 15), f(q.max_y + 2.0).clamp(0, 15));
    (x0..=x1).contains(&section[0])
        && (y0..=y1).contains(&section[1])
        && (z0..=z1).contains(&section[2])
}

/// `pistonDeltas` / `pistonDeltasGameTime` of an entity.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PistonCarry {
    delta: [f64; 3],
    delta_time: i64,
}

type PlayerRef<'a, 'b> = (&'a mut PlayerState, &'a mut PlayerExt, &'b [Aabb]);

/// The entities a moving block can push: the player (absent while it rides) and the others.
struct Actors<'a, 'b, 'c> {
    p: Option<PlayerRef<'a, 'b>>,
    others: &'c mut [PistonEntity],
    player_rank: usize,
    /// The player's entity list (`None`: searches always find it).
    player_section: Option<[i32; 3]>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Actor {
    Player,
    Other(usize),
}

impl Actors<'_, '_, '_> {
    /// Every actor in `getEntitiesIn` order.
    fn order(&self) -> impl Iterator<Item = Actor> + use<> {
        let n = self.others.len();
        let rank = self.p.as_ref().map(|_| self.player_rank.min(n));
        (0..=n).filter_map(move |k| match rank {
            Some(r) if k == r => Some(Actor::Player),
            Some(r) if k > r => Some(Actor::Other(k - 1)),
            _ if k < n => Some(Actor::Other(k)),
            _ => None,
        })
    }

    fn bb(&self, a: Actor) -> Aabb {
        match a {
            Actor::Player => self.p.as_ref().expect("player").0.bb,
            Actor::Other(k) => self.others[k].bb,
        }
    }

    /// A search over `q` meets the actor's entity list.
    fn found(&self, a: Actor, q: &Aabb) -> bool {
        match a {
            Actor::Player => self.player_section.is_none_or(|s| search_finds(s, q)),
            Actor::Other(k) => search_finds(self.others[k].section, q),
        }
    }

    fn movable(&self, a: Actor) -> bool {
        match a {
            Actor::Player => !self.p.as_ref().expect("player").0.spectator,
            Actor::Other(k) => self.others[k].moved,
        }
    }
}

/// The block-entity half of the tick.
fn tick_moving<W: BlockView<State = BlockState>>(
    a: &mut Actors<'_, '_, '_>,
    world: &W,
    time: i64,
    pistons: &mut Pistons,
    edits: &mut Edits,
) {
    if !pistons.lids.is_empty() {
        tick_lids(a, world, time, pistons);
    }
    let border = world.world_border();
    let start = edits.len();
    let mut i = 0;
    while i < pistons.blocks.len() {
        let b = pistons.blocks[i];
        i += 1;
        if b.removed || !(0..256).contains(&b.pos[1]) || !border.contains_block(b.pos[0], b.pos[2])
        {
            continue;
        }
        let m = &mut pistons.blocks[i - 1];
        m.last_progress = m.progress;
        if m.last_progress >= 1.0 {
            m.removed = true;
            let m = *m;
            let mut ov = Overlay {
                w: world,
                edits,
                start,
                pistons,
            };
            if ov.get(m.pos).block().id() == MOVING_PISTON {
                ov.set(m.pos, m.pushed);
            }
        } else {
            let f = m.progress + 0.5;
            let m = *m;
            if a.p.is_some() || !a.others.is_empty() {
                let view = Layered {
                    w: world,
                    edits: &edits[start..],
                };
                push(a, &Distinct(&view), time, pistons, &m, f);
            }
            let m = &mut pistons.blocks[i - 1];
            m.progress = f;
            if m.progress >= 1.0 {
                m.progress = 1.0;
            }
        }
    }
    pistons.drop_removed();
}

/// The shulker box lids' block-entity ticks (before the moving blocks': the client creates a
/// shulker box's block entity when its chunk arrives, so it is earlier in the ticking list than
/// a piston's; a box placed after a moving piston started is not ordered this way). Each tick
/// moves the progress by 0.1; while the lid moves it pushes (the last opening step once more,
/// with the progress past 1).
#[cold]
#[inline(never)]
fn tick_lids<W: BlockView<State = BlockState>>(
    a: &mut Actors<'_, '_, '_>,
    world: &W,
    time: i64,
    pistons: &mut Pistons,
) {
    let border = world.world_border();
    let pushes = a.p.is_some() || !a.others.is_empty();
    // The same view type as the moving blocks' pushes (one compiled copy of the moves).
    let view = Layered {
        w: world,
        edits: &[],
    };
    let view = Distinct(&view);
    for i in 0..pistons.lids.len() {
        let l = pistons.lids[i];
        if world.block(l.pos[0], l.pos[1], l.pos[2]).block().id() != l.block {
            // The block was replaced: its block entity is gone (a new one is closed).
            pistons.lids[i].anim = Anim::CLOSED;
            continue;
        }
        if !(0..256).contains(&l.pos[1]) || !border.contains_block(l.pos[0], l.pos[2]) {
            continue;
        }
        let mut an = l.anim;
        let end = an.begin_tick();
        pistons.lids[i].anim = an;
        if end {
            if pushes {
                lid_push(a, &view, time, pistons, l.pos, an.shape_progress());
            }
            pistons.lids[i].anim.finish_open();
        }
        let an = pistons.lids[i].anim;
        if an.moving() && pushes {
            lid_push(a, &view, time, pistons, l.pos, an.shape_progress());
        }
    }
    pistons.lids.retain(|l| !l.anim.at_rest());
    pistons.sync();
}

/// `ShulkerBoxBlockEntity`'s push of the lid at `pos` (progress `f`): the entities in the lid's
/// way (`World.getEntitiesIn(null, box)`, listed first) move out along its facing by the overlap
/// plus 0.01, each with `Entity.move(SHULKER_BOX, ..)` (no sneak guard, no piston limit).
fn lid_push<W: BlockView<State = BlockState>>(
    a: &mut Actors<'_, '_, '_>,
    world: &W,
    time: i64,
    pistons: &mut Pistons,
    pos: [i32; 3],
    f: f32,
) {
    let s = world.block(pos[0], pos[1], pos[2]);
    if !is_shulker_box(s.block().id()) {
        return;
    }
    let facing = s.meta() % 6;
    let b = shulker_lid::push_box(f, facing, pos);
    let list: Vec<Actor> = a
        .order()
        .filter(|&x| a.movable(x) && a.found(x, &b) && a.bb(x).intersects(&b))
        .collect();
    for x in list {
        let d = shulker_lid::push_move(&b, facing, &a.bb(x));
        move_actor(a, x, world, time, pistons, None, d);
    }
}

/// The local boxes of a moving shape at the origin that intersect the unit cube.
fn origin_boxes<W: BlockView<State = BlockState>>(w: &W, shape: Shape, out: &mut BoxList) {
    shape_boxes(w, shape, [0, 0, 0], Aabb::FULL, out);
}

/// `method_13751`: the slab a face of `b` sweeps moving `d` towards `dir`.
fn swept_face(b: &Aabb, dir: Facing, d: f64) -> Aabb {
    let e = if dir & 1 == 1 { d } else { -d };
    let (f, g) = (e.min(0.0), e.max(0.0));
    match dir {
        4 => sorted_box(b.min_x + f, b.min_y, b.min_z, b.min_x + g, b.max_y, b.max_z),
        5 => sorted_box(b.max_x + f, b.min_y, b.min_z, b.max_x + g, b.max_y, b.max_z),
        0 => sorted_box(b.min_x, b.min_y + f, b.min_z, b.max_x, b.min_y + g, b.max_z),
        2 => sorted_box(b.min_x, b.min_y, b.min_z + f, b.max_x, b.max_y, b.min_z + g),
        3 => sorted_box(b.min_x, b.min_y, b.max_z + f, b.max_x, b.max_y, b.max_z + g),
        _ => sorted_box(b.min_x, b.max_y + f, b.min_z, b.max_x, b.max_y + g, b.max_z),
    }
}

/// `method_13752`: how far `b` reaches into `e` along `dir`.
fn reach(b: &Aabb, dir: Facing, e: &Aabb) -> f64 {
    let positive = dir & 1 == 1;
    match axis(dir) {
        2 => {
            if positive {
                b.max_x - e.min_x
            } else {
                e.max_x - b.min_x
            }
        }
        1 => {
            if positive {
                b.max_z - e.min_z
            } else {
                e.max_z - b.min_z
            }
        }
        _ => {
            if positive {
                b.max_y - e.min_y
            } else {
                e.max_y - b.min_y
            }
        }
    }
}

fn union(a: &Aabb, b: &Aabb) -> Aabb {
    Aabb::new(
        a.min_x.min(b.min_x),
        a.min_y.min(b.min_y),
        a.min_z.min(b.min_z),
        a.max_x.max(b.max_x),
        a.max_y.max(b.max_y),
        a.max_z.max(b.max_z),
    )
}

/// `method_13758(f)`: `f` is the progress after this tick (not yet clamped). The entities in the
/// swept area are listed first, then moved one by one with their boxes as they are then.
fn push<W: BlockView<State = BlockState>>(
    a: &mut Actors<'_, '_, '_>,
    world: &W,
    time: i64,
    pistons: &mut Pistons,
    m: &MovingBlock,
    f: f32,
) {
    let dir = m.moves();
    let d = f64::from(f - m.progress);
    let mut list = BoxList::new();
    origin_boxes(world, m.moving_shape(), &mut list);
    if list.is_empty() {
        return;
    }
    let o = offset(m.facing);
    let s = f64::from(m.shift(m.progress));
    let place = |b: &Aabb| {
        b.offset(
            f64::from(m.pos[0]) + s * f64::from(o[0]),
            f64::from(m.pos[1]) + s * f64::from(o[1]),
            f64::from(m.pos[2]) + s * f64::from(o[2]),
        )
    };
    let mut hull = Aabb::FULL;
    for b in list.as_slice() {
        hull = union(&hull, b);
    }
    let bx = place(&hull);
    let query = union(&swept_face(&bx, dir, d), &bx);
    let members: Vec<Actor> = a
        .order()
        .filter(|&x| a.movable(x) && a.found(x, &query) && a.bb(x).intersects(&query))
        .collect();
    let od = offset(dir);
    for x in members {
        if m.pushed.block().id() == SLIME
            && let Actor::Player = x
        {
            // Other entities get the velocity too, which their client copies never use.
            let k = axis_index(dir);
            a.p.as_mut().expect("player").0.vel[k] = f64::from(od[k]);
        }
        let mut e: f64 = 0.0;
        for b in list.as_slice() {
            let b2 = swept_face(&place(b), dir, d);
            let bb = a.bb(x);
            if b2.intersects(&bb) {
                e = e.max(reach(&b2, dir, &bb));
                if e >= d {
                    break;
                }
            }
        }
        #[allow(clippy::neg_cmp_op_on_partial_ord)]
        if !(e <= 0.0) {
            let e = e.min(d) + 0.01;
            move_by_piston(a, x, world, time, pistons, dir, dir, e);
            if !m.extending && m.source {
                pull_back(a, x, world, time, pistons, m, dir, d);
            }
        }
    }
}

/// `method_13754`: a retracting head pulls an entity that overlaps its base's cell back.
#[allow(clippy::too_many_arguments)]
fn pull_back<W: BlockView<State = BlockState>>(
    a: &mut Actors<'_, '_, '_>,
    x: Actor,
    world: &W,
    time: i64,
    pistons: &mut Pistons,
    m: &MovingBlock,
    dir: Facing,
    d: f64,
) {
    let bb = a.bb(x);
    let cell = Aabb::FULL.offset(
        f64::from(m.pos[0]),
        f64::from(m.pos[1]),
        f64::from(m.pos[2]),
    );
    if !bb.intersects(&cell) {
        return;
    }
    let back = opposite(dir);
    let e = reach(&cell, back, &bb) + 0.01;
    let inter = sorted_box(
        bb.min_x.max(cell.min_x),
        bb.min_y.max(cell.min_y),
        bb.min_z.max(cell.min_z),
        bb.max_x.min(cell.max_x),
        bb.max_y.min(cell.max_y),
        bb.max_z.min(cell.max_z),
    );
    let f = reach(&cell, back, &inter) + 0.01;
    if (e - f).abs() < 0.01 {
        let e = e.min(d) + 0.01;
        move_by_piston(a, x, world, time, pistons, back, dir, e);
    }
}

/// The per-world-tick limit of `Entity.move(PISTON, ..)`: only the first non-zero axis is
/// limited (a piston moves along one axis). `None`: nothing left to move.
fn piston_budget(
    delta: &mut [f64; 3],
    delta_time: &mut i64,
    time: i64,
    mut d: [f64; 3],
) -> Option<[f64; 3]> {
    if time != *delta_time {
        *delta = [0.0; 3];
        *delta_time = time;
    }
    let k = [0, 1, 2].into_iter().find(|&k| d[k] != 0.0)?;
    let v = (d[k] + delta[k]).clamp(-0.51, 0.51);
    d[k] = v - delta[k];
    delta[k] = v;
    if d[k].abs() <= f64::from(1.0e-5f32) {
        return None;
    }
    Some(d)
}

/// The push of a shulker whose shell opens, at the end of its client tick
/// (`ShulkerEntity.tick` with an attached block): when the opening grew (`open` after the tick,
/// `prev_open` before it) and the player (not a spectator) is in the shulker's new box `bb`, the
/// player moves away from the attached `face` (a direction id) by the growth
/// (`Entity.move(SHULKER, ..)`: collisions with blocks, `entities` and `pistons`' moving blocks,
/// no sneak edge guard, no piston budget). Call it in the client's entity tick order, after the
/// shulker's own push ([`push_by`](super::push_by)). Returns whether it moved the player.
#[allow(clippy::too_many_arguments)]
pub fn push_by_opening_shulker<W: BlockView<State = BlockState>>(
    p: &mut PlayerState,
    x: &mut PlayerExt,
    entities: &[Aabb],
    world: &W,
    pistons: &Pistons,
    bb: &Aabb,
    face: Facing,
    open: f32,
    prev_open: f32,
) -> bool {
    let peek = |f: f32| 0.5 - f64::from(crate::math::sin((0.5 + f) * std::f32::consts::PI)) * 0.5;
    let h = peek(open) - peek(prev_open);
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    if !(h > 0.0) || p.spectator || p.no_clip || !p.bb.intersects(bb) {
        return false;
    }
    let o = offset(opposite(face));
    let d = [
        h * f64::from(o[0]),
        h * f64::from(o[1]),
        h * f64::from(o[2]),
    ];
    // No piston pushes the player now: no moving block is left out of its collisions.
    piston_move(p, x, entities, &Distinct(world), pistons, 6, d);
    true
}

/// `entity.move(PISTON, e * dir)` with the per-world-tick limit (`pushing`: the thread-local
/// direction the collision query leaves out).
#[allow(clippy::too_many_arguments)]
fn move_by_piston<W: BlockView<State = BlockState>>(
    a: &mut Actors<'_, '_, '_>,
    who: Actor,
    world: &W,
    time: i64,
    pistons: &mut Pistons,
    dir: Facing,
    pushing: Facing,
    e: f64,
) {
    let o = offset(dir);
    let d = [
        e * f64::from(o[0]),
        e * f64::from(o[1]),
        e * f64::from(o[2]),
    ];
    move_actor(a, who, world, time, pistons, Some(pushing), d);
}

/// `entity.move(type, d)` of a pushed entity: `pushing` `Some`: the piston move type with the
/// per-world-tick limit (the direction is the thread-local one the collision query leaves
/// out); `None`: a shulker box lid's move (no limit, nothing left out).
fn move_actor<W: BlockView<State = BlockState>>(
    a: &mut Actors<'_, '_, '_>,
    who: Actor,
    world: &W,
    time: i64,
    pistons: &mut Pistons,
    pushing: Option<Facing>,
    d: [f64; 3],
) {
    let limited = pushing.is_some();
    let pushing = pushing.unwrap_or(NO_PUSH);
    match who {
        Actor::Player => {
            let collidable = a.others.iter().any(|o| o.collidable);
            let mut boxes: Vec<Aabb> = Vec::new();
            let (p, x, ents) = a.p.as_mut().expect("player");
            let ents: &[Aabb] = if collidable {
                // `getCollisionBoxes`: the entities in the lists of the swept box grown by 0.25.
                let q = p.bb.stretch(d[0], d[1], d[2]).grow(0.25, 0.25, 0.25);
                boxes.extend_from_slice(ents);
                boxes.extend(
                    a.others
                        .iter()
                        .filter(|o| o.collidable && search_finds(o.section, &q))
                        .map(|o| o.bb),
                );
                &boxes
            } else {
                ents
            };
            if p.no_clip || !limited {
                piston_move(p, x, ents, world, pistons, pushing, d);
                return;
            }
            let Some(d) = piston_budget(&mut pistons.delta, &mut pistons.delta_time, time, d)
            else {
                return;
            };
            piston_move(p, x, ents, world, pistons, pushing, d);
        }
        Actor::Other(k) => {
            let mut o = a.others[k];
            let d = if limited {
                let Some(d) = piston_budget(&mut o.carry.delta, &mut o.carry.delta_time, time, d)
                else {
                    a.others[k] = o;
                    return;
                };
                d
            } else {
                d
            };
            // `World.getCollisionBoxes(entity, ..)`: the others' collision boxes, and the
            // pushable ones' boxes for a boat or minecart, in query order.
            let player_pushable = a.p.as_ref().is_some_and(|(p, _, _)| {
                !p.spectator
                    && !super::player::climbing_at(
                        world,
                        crate::math::floor(p.pos[0]),
                        crate::math::floor(p.bb.min_y),
                        crate::math::floor(p.pos[2]),
                    )
            });
            let q = o.bb.stretch(d[0], d[1], d[2]).grow(0.25, 0.25, 0.25);
            let boxes: Vec<Aabb> = a
                .order()
                .filter(|&b| a.found(b, &q))
                .filter(|&b| match b {
                    Actor::Player => o.hits_pushable && player_pushable,
                    Actor::Other(j) => {
                        j != k && {
                            let t = &a.others[j];
                            t.collidable || (o.hits_pushable && t.pushable)
                        }
                    }
                })
                .map(|b| a.bb(b))
                .collect();
            super::player::other_piston_move(
                &mut o.bb,
                &mut o.pos,
                &mut o.on_ground,
                &mut o.in_web,
                o.step_height,
                &boxes,
                world,
                pistons,
                pushing,
                d,
            );
            a.others[k] = o;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    /// The handler's block tables equal the oracle's dump (`piston_facts.jsonl.gz`, per state).
    #[test]
    fn facts_match_oracle_dump() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/golden/1.12.2/piston_facts.jsonl.gz");
        let mut text = String::new();
        flate2::read::GzDecoder::new(std::fs::File::open(path).expect("facts"))
            .read_to_string(&mut text)
            .expect("gzip");
        let mut n = 0;
        for line in text.lines() {
            let v: serde_json::Value = serde_json::from_str(line).unwrap();
            let id = (v["raw"].as_u64().unwrap() >> 4) as u8;
            let b = match v["piston"].as_u64().unwrap() {
                0 => Behaviour::Normal,
                1 => Behaviour::Destroy,
                2 => Behaviour::Block,
                _ => Behaviour::PushOnly,
            };
            assert!(behaviour(id) == b, "behaviour of {id}");
            assert_eq!(
                unbreakable(id),
                v["unbreakable"].as_bool().unwrap(),
                "hardness of {id}"
            );
            assert_eq!(
                has_block_entity(id),
                v["block_entity"].as_bool().unwrap(),
                "block entity of {id}"
            );
            assert_eq!(id == 0, v["air"].as_bool().unwrap(), "air of {id}");
            n += 1;
        }
        assert!(n > 1000);
    }
}
