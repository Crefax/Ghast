//! Pistons on the 1.16.5 client: the blocks a piston moves, their collision shapes while they
//! travel, and how they move the player.
//!
//! The client runs the piston itself on a block-event packet (the block at the position handles
//! it; types 0 extend, 1 retract, 2 the server's fast retract that pulls nothing): the 1.16 block
//! choice (slime and honey are sticky, but not to each other), the moved blocks become
//! moving-piston blocks with a [`MovingBlock`], ticked after the player. Every tick a block
//! advances by 0.5 and moves each entity its shape sweeps by the overlap (plus 0.01, at most the
//! step) with the piston move type (at most 0.51 per axis per world tick, no sneak edge guard); a
//! slime block also sets the velocity, a honey block moved sideways drags what stands on it, a
//! retracting head pulls back what it overlapped. A finished block stays a moving block for 5
//! more client ticks before it is placed. While it moves its collision shape is the moved shape
//! offset by the progress (re-simplified into boxes, like vanilla's shape union), and the entity a
//! piston pushes ignores blocks moving its way.
//!
//! The client runs the 1.13+ shape updates of its writes too (`piston_updates`): connecting
//! neighbours (fences, panes, walls, stairs, fence gates, snowy grass, chests, mushroom blocks,
//! attached stems, campfires, chorus plants, concrete powder) recompute their state, a
//! finished move places the moved block's post-processed state; kinds of blocks the model does
//! not cover are reported by [`Pistons::take_unmodelled`].
//!
//! [`Pistons`] holds the moving blocks in vanilla's ticking order; world changes are returned as
//! [`Edits`] (apply them in order). [`tick_with_pistons`] replaces the player tick while any
//! block moves.

use ghast_data::v1_16_5::{Block, BlockState, Property};

use super::blocks::ShapeCtx;
use super::blocks::{Shape, collision_shape, is_shulker_box};
use super::collide::{BorderShape, Collider, WithMoving};
use super::fluid::V3;
use super::piston_shapes::SOURCE_SHAPES;
use super::piston_updates::{UpdateView, face_covers, neighbor_update, side};
use super::player::{PlayerState, PlayerStepCtx, piston_move, tick_with_moving};
use super::{PlayerExt, Surroundings};
use crate::input::{Packets, TickInput};
use crate::math::{Aabb, BoxOps, sorted_box};
use crate::shulker_lid::{self, Anim};
use crate::voxel::{Points, VoxelShape};
use crate::world::{BlockView, WorldBorder};

/// A direction id: 0 down, 1 up, 2 north, 3 south, 4 west, 5 east.
pub type Facing = u8;

const PUSH_LIMIT: usize = 12;
/// Client ticks a finished block keeps moving before it is placed.
const CLIENT_HOLD: u8 = 5;
/// `World.setBlockState`'s default maximum update depth.
const MAX_DEPTH: u32 = 512;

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

#[inline]
const fn axis(f: Facing) -> u8 {
    f >> 1
}

#[inline]
const fn axis_index(f: Facing) -> usize {
    [1, 2, 0][(f >> 1) as usize]
}

#[inline]
fn step(p: [i32; 3], f: Facing, n: i32) -> [i32; 3] {
    let o = offset(f);
    [p[0] + o[0] * n, p[1] + o[1] * n, p[2] + o[2] * n]
}

const FACING_NAMES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];

/// `true` for a block whose state follows its neighbours through shape updates
/// (`getStateForNeighborUpdate` changing a property: fences, panes, iron bars, walls, stairs,
/// fence gates in walls, snowy grass, chests, vines, redstone wire, rails, ...), or turns into
/// air without support (carpets, snow layers).
#[deprecated(
    since = "0.4.9",
    note = "the client's shape updates are modelled; see `Pistons::take_unmodelled`"
)]
#[must_use]
pub fn follows_neighbours(b: Block) -> bool {
    const SHAPED: [&str; 10] = [
        "north", "east", "south", "west", "up", "down", "shape", "in_wall", "snowy", "type",
    ];
    // Blocks that turn into air without support (`canPlaceAt` in their neighbour update).
    let name = b.name();
    name.ends_with("_carpet")
        || name == "snow"
        || name.ends_with("rail")
        || b.properties().any(|d| {
            let n = d.property.name();
            SHAPED.contains(&n) && (n != "type" || d.values.contains(&"left"))
        })
}

/// `true` when applying `edits` on top of `world` would make the client run shape updates
/// this model does not: a placed block that follows its neighbours, or a write next to one
/// (vanilla `setBlockState` flag 3 updates the neighbours' shapes on the client too, and a
/// finished move places `Block.postProcessState` of the pushed state). The client's world may
/// then hold other states than this model's until the server's block updates arrive.
///
/// Since 0.4.9 the edits a block event or tick returns include the client's shape updates; what
/// the model does not cover is reported by [`Pistons::take_unmodelled`].
#[deprecated(
    since = "0.4.9",
    note = "the edits include the client's shape updates; use `Pistons::take_unmodelled`"
)]
#[allow(deprecated)]
#[must_use]
pub fn edits_need_shape_updates<W: BlockView<State = BlockState>>(
    world: &W,
    edits: &[([i32; 3], BlockState)],
) -> bool {
    let v = Layered { w: world, edits };
    edits.iter().any(|&(p, s)| {
        follows_neighbours(s.block())
            || (0..6).any(|f| {
                let q = step(p, f, 1);
                follows_neighbours(v.block(q[0], q[1], q[2]).block())
            })
    })
}

fn prop(name: &str) -> Property {
    Property::from_name(name).expect("1.16.5 property")
}

pub(super) fn facing_of(s: BlockState) -> Option<Facing> {
    let v = s.get(prop("facing"))?;
    FACING_NAMES
        .iter()
        .position(|n| *n == v)
        .map(|i| i as Facing)
}

fn with(s: BlockState, p: &str, v: &str) -> BlockState {
    s.with(prop(p), v).expect("1.16.5 state property")
}

fn is_piston(b: Block) -> bool {
    b == Block::PISTON || b == Block::STICKY_PISTON
}

fn is_sticky_block(b: Block) -> bool {
    b == Block::SLIME_BLOCK || b == Block::HONEY_BLOCK
}

fn stuck(a: Block, b: Block) -> bool {
    if (a == Block::HONEY_BLOCK && b == Block::SLIME_BLOCK)
        || (a == Block::SLIME_BLOCK && b == Block::HONEY_BLOCK)
    {
        return false;
    }
    is_sticky_block(a) || is_sticky_block(b)
}

/// The piston behaviour of a block (oracle `piston_facts.jsonl.gz`, the same for all states).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Behaviour {
    Normal,
    Destroy,
    Block,
    PushOnly,
}

fn behaviour(id: u16) -> Behaviour {
    match id {
        19..=24
        | 26..=27
        | 59..=64
        | 75..=90
        | 94..=99
        | 119..=133
        | 141..=144
        | 148
        | 152
        | 161..=162
        | 171..=179
        | 181..=184
        | 187
        | 189
        | 192
        | 198..=199
        | 202..=205
        | 244..=249
        | 254
        | 258
        | 265
        | 267
        | 271..=272
        | 281..=325
        | 330..=332
        | 410..=415
        | 485..=489
        | 491..=492
        | 497
        | 507
        | 509..=525
        | 574..=575
        | 577
        | 593..=597
        | 603..=607
        | 613..=618
        | 621..=623
        | 626
        | 666
        | 677..=679
        | 682
        | 688
        | 690..=691
        | 697
        | 699..=703
        | 708..=709
        | 718..=721
        | 738..=741
        | 757..=758 => Behaviour::Destroy,
        93 | 100..=101 | 118 | 201 | 262 | 326..=328 | 378 | 499 | 673 | 742 => Behaviour::Block,
        526..=541 => Behaviour::PushOnly,
        _ => Behaviour::Normal,
    }
}

fn unbreakable(id: u16) -> bool {
    matches!(
        id,
        25 | 118 | 201 | 262..=263 | 277 | 378 | 499..=501 | 726..=727
    )
}

fn has_block_entity(id: u16) -> bool {
    matches!(
        id,
        70 | 75..=90
            | 118
            | 145
            | 147
            | 154..=160
            | 165..=170
            | 190
            | 259..=260
            | 262
            | 270
            | 277..=278
            | 314..=325
            | 329
            | 332..=333
            | 336
            | 342
            | 416..=447
            | 499..=501
            | 509..=525
            | 620
            | 668..=670
            | 674
            | 677
            | 680..=681
            | 722..=727
            | 730..=731
    )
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
    /// Client ticks the finished block has waited (it is placed after 5).
    pub hold: u8,
    removed: bool,
}

impl MovingBlock {
    fn moves(&self) -> Facing {
        if self.extending {
            self.facing
        } else {
            opposite(self.facing)
        }
    }

    fn shift(&self, p: f32) -> f32 {
        if self.extending { p - 1.0 } else { 1.0 - p }
    }

    /// `getHeadBlockState`: what pushes (a retracting base pushes with its head).
    fn head_state(&self) -> BlockState {
        if !self.extending && self.source && is_piston(self.pushed.block()) {
            let f = facing_of(self.pushed).unwrap_or(self.facing);
            let mut h = with(
                Block::PISTON_HEAD.default_state(),
                "facing",
                FACING_NAMES[f as usize],
            );
            h = with(
                h,
                "short",
                if self.progress > 0.25 {
                    "true"
                } else {
                    "false"
                },
            );
            if self.pushed.block() == Block::STICKY_PISTON {
                h = with(h, "type", "sticky");
            }
            h
        } else {
            self.pushed
        }
    }
}

/// World changes in the order the client makes them: `(position, new state)`.
pub type Edits = Vec<([i32; 3], BlockState)>;

/// The moving blocks of a client world, in vanilla's ticking order, and the player's piston
/// move budget of the current world tick.
///
/// It also holds the shulker box lids that are not closed (the block entity's animation, see
/// [`Pistons::block_event`]): an opening, open or closing lid stretches its block's collision
/// shape and pushes what is in its way, so the world then has "moving blocks" too.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pistons {
    /// Some moving block or lid exists: the one field the plain tick reads ([`Pistons::sync`]
    /// keeps it after every change of `blocks` / `lids`).
    active: bool,
    blocks: Vec<MovingBlock>,
    lids: Vec<Lid>,
    delta: [f64; 3],
    delta_time: i64,
    unmodelled: bool,
}

/// A shulker box block entity whose lid is not at rest.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lid {
    pos: [i32; 3],
    /// The shulker box block (colour) the block entity belongs to.
    block: Block,
    anim: Anim,
}

/// A shulker box lid that is not at rest ([`Pistons::lids`]).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ShulkerLid {
    /// The box's block position.
    pub pos: [i32; 3],
    /// `AnimationStage` ordinal: 0 closed, 1 opening, 2 opened, 3 closing.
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
            unmodelled: false,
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

    /// `true` (once: the call clears it) when a block event or moving-block tick since the last
    /// call made the client run a shape update this model does not cover (a neighbour that is
    /// redstone wire, a vine, fire, bamboo, ...; see the module docs): the client's
    /// world may then hold other states than this model's until the server's block updates
    /// arrive.
    pub fn take_unmodelled(&mut self) -> bool {
        std::mem::take(&mut self.unmodelled)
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

    /// Always `false` since 0.4.9. It flagged moving stairs / trapdoors next to the player,
    /// whose pushes differed from vanilla in rare cases: moved multi-box blocks now collide with
    /// vanilla's re-simplified union grid, which closed those cases.
    #[deprecated(
        since = "0.4.9",
        note = "moving multi-box blocks are modelled; always false"
    )]
    #[must_use]
    pub fn untracked_near(&self, _bb: &Aabb) -> bool {
        false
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

    /// Keeps only the moving blocks for which `keep` is `true`.
    pub fn retain(&mut self, mut keep: impl FnMut(&MovingBlock) -> bool) {
        self.blocks.retain(|b| !b.removed && keep(b));
        self.sync();
    }

    /// A block at `pos` changed from `old` to `new` in the client world: a moving-piston block
    /// replaced by another block drops its moving block.
    pub fn block_changed(&mut self, pos: [i32; 3], old: BlockState, new: BlockState) {
        if old.block() == Block::MOVING_PISTON
            && new.block() != Block::MOVING_PISTON
            && let Some(i) = self.index_at(pos)
        {
            self.blocks.remove(i);
        }
        if old.block() != new.block() {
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
            .retain(|l| world.block(l.pos[0], l.pos[1], l.pos[2]).block() == l.block);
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
    fn lid_event(&mut self, pos: [i32; 3], block: Block, count: u8) -> bool {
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

    /// The block-event packet of a piston (`action` 0 extend, 1 retract, 2 retract without
    /// pulling; `data` the facing; the block at `pos` handles it, the packet's block is not
    /// read): runs the client's piston against `world` and appends the world changes to `edits`
    /// (apply them in order). `false`: ignored (no piston at `pos`).
    ///
    /// A shulker box at `pos` takes action 1 (its viewer count `data`): 1 starts its lid
    /// opening, 0 closing (`ShulkerBoxBlockEntity.onSyncedBlockEvent`). The lid's neighbour
    /// shape updates at the start and end of a move are not run (no block's state depends on
    /// a shulker box's lid: its faces are full whether the lid is in or out; oracle case
    /// `shulker_box_lid_walls`).
    pub fn block_event<W: BlockView<State = BlockState>>(
        &mut self,
        world: &W,
        pos: [i32; 3],
        action: u8,
        data: u8,
        edits: &mut Edits,
    ) -> bool {
        let s = world.block(pos[0], pos[1], pos[2]);
        if is_shulker_box(s) {
            return action == 1 && self.lid_event(pos, s.block(), data);
        }
        let start = edits.len();
        let mut ov = Overlay {
            w: world,
            edits,
            start,
            pistons: self,
        };
        let r = ov.on_event(pos, action, data);
        self.drop_removed();
        r
    }

    /// The client world's `World.removeBlock(pos, false)` (flags 3: the neighbours' shape
    /// updates follow, as for a piston's writes) against `world`; appends the world changes to
    /// `edits` (apply them in order). A falling block removes its own block this way on its
    /// first client tick (`FallingBlockEntity.tick`). A waterlogged block (it leaves its fluid)
    /// and the neighbour kinds this model does not cover are reported by
    /// [`Pistons::take_unmodelled`]. Nothing happens in an unloaded column or outside the
    /// world's height.
    pub fn remove_block<W: BlockView<State = BlockState>>(
        &mut self,
        world: &W,
        pos: [i32; 3],
        edits: &mut Edits,
    ) {
        let start = edits.len();
        let mut ov = Overlay {
            w: world,
            edits,
            start,
            pistons: self,
        };
        ov.remove(pos);
        self.drop_removed();
    }

    /// The block-entity half of a client tick without the player (it rides: not pushed here).
    pub fn tick_blocks<W: BlockView<State = BlockState>>(
        &mut self,
        world: &W,
        time: i64,
        edits: &mut Edits,
    ) {
        if !self.is_empty() {
            let mut cx = Actors {
                p: None,
                others: &mut [],
                player_rank: 0,
                player_section: None,
            };
            tick_moving(&mut cx, world, time, self, edits);
        }
    }
}

/// The collision shapes of the moving blocks for one query context (`pushing`: the direction a
/// piston moves the asking entity in right now).
#[derive(Default)]
pub(crate) struct MovingShapes {
    shapes: Vec<([i32; 3], Placed)>,
    unions: Vec<UnionShape>,
    lids: Vec<LidShape>,
}

/// A shulker box lid's collision shapes (one per facing: the facing is read from the block
/// state the query meets) and whether its block suffocates.
pub(crate) struct LidShape {
    pos: [i32; 3],
    /// The shulker box block the lid belongs to (another block at `pos`: a new block entity).
    pub block: Block,
    /// Only a closed lid suffocates (`ShulkerBoxBlockEntity.suffocates`).
    pub suffocates: bool,
    /// `None`: the lid is in (progress 0), the block is the plain cube.
    shapes: Option<Box<[OwnedShape; 6]>>,
}

impl LidShape {
    /// The shape for a box facing `f` (`None`: the plain cube).
    #[inline]
    pub(crate) fn shape(&self, f: Facing) -> Option<VoxelShape<'_>> {
        self.shapes.as_ref().map(|s| s[f as usize].view())
    }
}

/// A moving block's shape: built here, a static block shape, or a dumped piston part.
#[derive(Clone, Copy)]
enum Placed {
    Owned(OwnedShape),
    Static(VoxelShape<'static>, bool),
    /// A multi-box shape: index into [`MovingShapes::unions`].
    Union(usize),
}

/// The shape `VoxelShapes.union(empty, shape.offset(..))` gives a moved block with more than
/// one box: the union simplifies, so the shifted shape's boxes are combined one by one into a
/// new grid. Every box adds its own boundaries (a box that fits a power-of-two grid adds that
/// whole grid, as `VoxelShapes.cuboid` makes it a simple shape); the merged grid can have
/// boundaries inside a box, which stop an entity that already overlaps the shape.
#[derive(Clone, Debug, Default, PartialEq)]
struct UnionShape {
    pts: [Vec<f64>; 3],
    cells: Vec<u64>,
}

impl UnionShape {
    /// The union of `boxes` (block-local); `None` when all are empty.
    fn of(boxes: impl Iterator<Item = Aabb> + Clone) -> Option<UnionShape> {
        const EPS: f64 = 1.0e-7;
        let lo = |b: &Aabb, a: usize| [b.min_x, b.min_y, b.min_z][a];
        let hi = |b: &Aabb, a: usize| [b.max_x, b.max_y, b.max_z][a];
        // `findRequiredBitResolution`.
        let res = |l: f64, h: f64| -> Option<u32> {
            if l < -EPS || h > 1.000_000_1 {
                return None;
            }
            (0..=3).find(|&i| {
                let k = f64::from(1u32 << i);
                let (d, e) = (l * k, h * k);
                (d - d.floor()).abs() < EPS && (e - e.floor()).abs() < EPS
            })
        };
        let mut pts: [Vec<f64>; 3] = Default::default();
        let mut used: Vec<Aabb> = Vec::new();
        for b in boxes {
            let r = [
                res(b.min_x, b.max_x),
                res(b.min_y, b.max_y),
                res(b.min_z, b.max_z),
            ];
            match r {
                [Some(0), Some(0), Some(0)] => {
                    // The full cube, or the empty shape (adds nothing to an OR).
                    let inside = (0..3).all(|a| 0.5 >= lo(&b, a) && 0.5 < hi(&b, a));
                    if !inside {
                        continue;
                    }
                    for p in &mut pts {
                        p.extend([0.0, 1.0]);
                    }
                }
                [Some(i), Some(j), Some(k)] => {
                    for (a, n) in [i, j, k].into_iter().enumerate() {
                        let n = 1u32 << n;
                        pts[a].extend((0..=n).map(|q| f64::from(q) / f64::from(n)));
                    }
                }
                _ => {
                    for (a, p) in pts.iter_mut().enumerate() {
                        p.extend([lo(&b, a), hi(&b, a)]);
                    }
                }
            }
            used.push(b);
        }
        if used.is_empty() {
            return None;
        }
        // The merge of ascending boundary lists (`SimplePairList`: a value within 1e-7 of the
        // last kept one collapses into it).
        for p in &mut pts {
            p.sort_by(f64::total_cmp);
            let mut kept: Vec<f64> = Vec::with_capacity(p.len());
            for &v in p.iter() {
                if kept.last().is_none_or(|&l| l < v - EPS) {
                    kept.push(v);
                }
            }
            *p = kept;
        }
        let index = |a: usize, v: f64, p: &[Vec<f64>; 3]| {
            p[a].iter().rposition(|&q| q <= v + EPS).unwrap_or(0)
        };
        let n = [pts[0].len() - 1, pts[1].len() - 1, pts[2].len() - 1];
        let mut cells = vec![0u64; (n[0] * n[1] * n[2]).div_ceil(64)];
        for b in &used {
            let r: [(usize, usize); 3] =
                std::array::from_fn(|a| (index(a, lo(b, a), &pts), index(a, hi(b, a), &pts)));
            for x in r[0].0..r[0].1 {
                for y in r[1].0..r[1].1 {
                    for z in r[2].0..r[2].1 {
                        let i = (x * n[1] + y) * n[2] + z;
                        cells[i / 64] |= 1 << (i % 64);
                    }
                }
            }
        }
        Some(UnionShape { pts, cells })
    }

    fn view(&self) -> VoxelShape<'_> {
        VoxelShape {
            axes: [
                Points::Explicit(&self.pts[0]),
                Points::Explicit(&self.pts[1]),
                Points::Explicit(&self.pts[2]),
            ],
            cells: &self.cells,
        }
    }
}

/// A single-box shape as `VoxelShapes.cuboid` builds it.
#[derive(Clone, Copy)]
struct OwnedShape {
    /// Simple (power-of-two grid) or explicit two-point axes.
    simple: Option<[u32; 3]>,
    pts: [[f64; 2]; 3],
    cells: [u64; 8],
    /// Vanilla's shared full cube (collision takes the box fast path).
    full: bool,
}

impl OwnedShape {
    fn view(&self) -> VoxelShape<'_> {
        let axes = match self.simple {
            Some(n) => [
                Points::Fractional(n[0]),
                Points::Fractional(n[1]),
                Points::Fractional(n[2]),
            ],
            None => [
                Points::Explicit(&self.pts[0]),
                Points::Explicit(&self.pts[1]),
                Points::Explicit(&self.pts[2]),
            ],
        };
        VoxelShape {
            axes,
            cells: &self.cells,
        }
    }

    /// `VoxelShapes.cuboid(box)`.
    fn cuboid(b: &Aabb) -> Option<OwnedShape> {
        let (x0, y0, z0, x1, y1, z1) = (b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z);
        let res = |lo: f64, hi: f64| -> Option<u32> {
            if lo < -1.0e-7 || hi > 1.000_000_1 {
                return None;
            }
            (0..=3).find(|&i| {
                let k = f64::from(1u32 << i);
                let (d, e) = (lo * k, hi * k);
                (d - d.floor()).abs() < 1.0e-7 && (e - e.floor()).abs() < 1.0e-7
            })
        };
        let mut s = OwnedShape {
            simple: None,
            pts: [[x0, x1], [y0, y1], [z0, z1]],
            cells: [0; 8],
            full: false,
        };
        match (res(x0, x1), res(y0, y1), res(z0, z1)) {
            (Some(0), Some(0), Some(0)) => {
                // `box.contains(0.5, 0.5, 0.5)` ? full cube : empty.
                let inside =
                    0.5 >= x0 && 0.5 < x1 && 0.5 >= y0 && 0.5 < y1 && 0.5 >= z0 && 0.5 < z1;
                if !inside {
                    return None;
                }
                s.simple = Some([1, 1, 1]);
                s.cells[0] = 1;
                s.full = true;
            }
            (Some(i), Some(j), Some(k)) => {
                let (l, m, n) = (1u32 << i, 1u32 << j, 1u32 << k);
                let r = |v: f64, k: u32| (v * f64::from(k)).round() as i64;
                let (o, p) = (r(x0, l), r(x1, l));
                let (q, rr) = (r(y0, m), r(y1, m));
                let (t, u) = (r(z0, n), r(z1, n));
                s.simple = Some([l, m, n]);
                for x in o..p {
                    for y in q..rr {
                        for z in t..u {
                            let idx = ((x as u32 * m + y as u32) * n + z as u32) as usize;
                            s.cells[idx / 64] |= 1 << (idx % 64);
                        }
                    }
                }
            }
            _ => s.cells[0] = 1,
        }
        Some(s)
    }
}

impl MovingShapes {
    /// The shapes of every live moving block as an entity pushed towards `pushing` sees them.
    pub(crate) fn of(pistons: &Pistons, pushing: Option<Facing>) -> MovingShapes {
        let mut out = MovingShapes::default();
        for m in pistons.iter() {
            out.add_block(m, pushing);
        }
        if !pistons.lids.is_empty() {
            out.add_lids(&pistons.lids);
        }
        out
    }

    #[cold]
    #[inline(never)]
    fn add_lids(&mut self, lids: &[Lid]) {
        for l in lids {
            let f = l.anim.shape_progress();
            // `VoxelShapes.cuboid` of the stretched box: the shared full cube at progress 0.
            let shapes = (f != 0.0).then(|| {
                Box::new(std::array::from_fn(|k| {
                    OwnedShape::cuboid(&shulker_lid::bounding_box(f, k as Facing))
                        .expect("a lid's box is not empty")
                }))
            });
            self.lids.push(LidShape {
                pos: l.pos,
                block: l.block,
                suffocates: l.anim.suffocates(),
                shapes,
            });
        }
    }

    /// The lid of the shulker box at `pos`, if it is not at rest.
    #[inline]
    pub(crate) fn lid_at(&self, pos: [i32; 3]) -> Option<&LidShape> {
        self.lids.iter().find(|l| l.pos == pos)
    }

    fn add_block(&mut self, m: &MovingBlock, pushing: Option<Facing>) {
        // `PistonBlockEntity.getCollisionShape`: the retracting base's extended shape, then (unless
        // it is the entity's pusher) the moved shape offset by the progress; the union is
        // re-simplified, which gives the grid boundaries of all parts.
        let excluded = m.progress < 1.0 && pushing == Some(m.moves());
        if excluded {
            if !m.extending
                && m.source
                && let Shape::Grid { shape, full_cube } = collision_shape(
                    with(m.pushed, "extended", "true"),
                    m.pos[0],
                    m.pos[1],
                    m.pos[2],
                    None,
                )
            {
                self.shapes.push((m.pos, Placed::Static(shape, full_cube)));
            }
            return;
        }
        if m.source {
            // The piston's own parts: the vanilla union shapes (oracle dump).
            let k = if m.extending {
                0
            } else if m.pushed.block() == Block::STICKY_PISTON {
                2
            } else {
                1
            };
            let pi = if m.progress == 0.0 {
                Some(0)
            } else if m.progress == 0.5 {
                Some(1)
            } else if m.progress == 1.0 {
                Some(2)
            } else {
                None
            };
            if let Some(pi) = pi {
                let t = &SOURCE_SHAPES[m.facing as usize][k][pi];
                let axes = if t.simple {
                    [
                        Points::Fractional(t.sizes[0] as u32),
                        Points::Fractional(t.sizes[1] as u32),
                        Points::Fractional(t.sizes[2] as u32),
                    ]
                } else {
                    [
                        Points::Explicit(t.xs),
                        Points::Explicit(t.ys),
                        Points::Explicit(t.zs),
                    ]
                };
                let full = t.simple && t.sizes == [1, 1, 1];
                let shape = VoxelShape {
                    axes,
                    cells: t.cells,
                };
                self.shapes.push((m.pos, Placed::Static(shape, full)));
                return;
            }
        }
        let state = if m.source {
            let mut h = with(
                Block::PISTON_HEAD.default_state(),
                "facing",
                FACING_NAMES[m.facing as usize],
            );
            let short = m.extending != (1.0 - m.progress < 0.25);
            h = with(h, "short", if short { "true" } else { "false" });
            h
        } else {
            m.pushed
        };
        let f = m.shift(m.progress);
        let o = offset(m.facing);
        let (d, e, g) = (
            f64::from(o[0] as f32 * f),
            f64::from(o[1] as f32 * f),
            f64::from(o[2] as f32 * f),
        );
        let boxes = state.collision().boxes;
        let shift = |b: &Aabb| {
            Aabb::new(
                b.min_x + d,
                b.min_y + e,
                b.min_z + g,
                b.max_x + d,
                b.max_y + e,
                b.max_z + g,
            )
        };
        if let [b] = boxes {
            if let Some(s) = OwnedShape::cuboid(&shift(b)) {
                self.shapes.push((m.pos, Placed::Owned(s)));
            }
        } else if let Some(u) = UnionShape::of(boxes.iter().map(shift)) {
            self.unions.push(u);
            self.shapes
                .push((m.pos, Placed::Union(self.unions.len() - 1)));
        }
    }

    /// The shapes at a block position: `(shape, full cube)`.
    pub(crate) fn at(&self, pos: [i32; 3]) -> impl Iterator<Item = (VoxelShape<'_>, bool)> {
        self.shapes
            .iter()
            .filter(move |(p, _)| *p == pos)
            .map(|(_, s)| match s {
                Placed::Owned(o) => (o.view(), o.full),
                Placed::Static(v, full) => (*v, *full),
                Placed::Union(i) => (self.unions[*i].view(), false),
            })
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

#[inline]
fn valid(p: [i32; 3]) -> bool {
    (0..256).contains(&p[1])
}

impl<W: BlockView<State = BlockState>> Overlay<'_, W> {
    fn get(&self, p: [i32; 3]) -> BlockState {
        if !valid(p) {
            return BlockState::AIR;
        }
        let v = Layered {
            w: self.w,
            edits: &self.edits[self.start..],
        };
        v.block(p[0], p[1], p[2])
    }

    /// The client world's `setBlockState(p, s, flags)` (maximum update depth `depth`): without
    /// flag 16 the neighbours' shape updates follow (`updateNeighbors`; `neighborUpdate`, flag
    /// 1, runs only on the server).
    fn set(&mut self, p: [i32; 3], s: BlockState, flags: u32, depth: u32) {
        if !valid(p) || !self.w.is_chunk_loaded(p[0] >> 4, p[2] >> 4) {
            return;
        }
        let old = self.get(p);
        if old == s {
            return;
        }
        if old.block() == Block::MOVING_PISTON
            && s.block() != Block::MOVING_PISTON
            && let Some(i) = self.pistons.index_at(p)
        {
            self.pistons.blocks[i].removed = true;
        }
        self.edits.push((p, s));
        if flags & 16 == 0 && depth > 0 {
            // `prepare` (old and new state) acts only for redstone wire.
            if old.block() == Block::REDSTONE_WIRE || s.block() == Block::REDSTONE_WIRE {
                self.pistons.unmodelled = true;
            }
            self.update_neighbors(p, s, flags & !33, depth - 1);
        }
    }

    /// `BlockState.updateNeighbors`: every neighbour of `p` recomputes its state for `s`
    /// (`Block.replace`: an air result is dropped on the client).
    fn update_neighbors(&mut self, p: [i32; 3], s: BlockState, flags: u32, depth: u32) {
        for d in 0..6 {
            let q = step(p, d, 1);
            let n = self.get(q);
            let new = match neighbor_update(self, n, opposite(d), s, q, p) {
                Ok(v) => v,
                Err(v) => {
                    self.pistons.unmodelled = true;
                    v
                }
            };
            if new != n && !new.is_air() {
                self.set(q, new, flags & !32, depth);
            }
        }
    }

    /// `Block.postProcessState`: `s` recomputed against its six neighbours at `p`.
    fn post_process(&mut self, s: BlockState, p: [i32; 3]) -> BlockState {
        let mut out = s;
        for d in 0..6 {
            let q = step(p, d, 1);
            let n = self.get(q);
            out = match neighbor_update(self, out, d, n, p, q) {
                Ok(v) => v,
                Err(v) => {
                    self.pistons.unmodelled = true;
                    v
                }
            };
        }
        out
    }

    /// `World.removeBlock(p, false)`: the fluid's block (air here) with flags 3.
    fn remove(&mut self, p: [i32; 3]) {
        let s = self.get(p);
        if s.fluid().is_some() {
            // A waterlogged block leaves water: not modelled.
            self.pistons.unmodelled = true;
        }
        self.set(p, BlockState::AIR, 3, MAX_DEPTH);
    }

    /// The collision shape of the moving block at `p` (none without a live block entity: an
    /// empty shape), as `f` sees it.
    fn with_moving_shape<T>(&self, p: [i32; 3], f: impl FnOnce(Option<&VoxelShape<'_>>) -> T) -> T {
        let Some(m) = self.pistons.at(p) else {
            return f(None);
        };
        let mut shapes = MovingShapes::default();
        shapes.add_block(m, None);
        let first = shapes.at(p).next().map(|v| v.0);
        f(first.as_ref())
    }

    fn add_moving(
        &mut self,
        pos: [i32; 3],
        pushed: BlockState,
        facing: Facing,
        extending: bool,
        source: bool,
    ) {
        if !valid(pos) || !self.w.is_chunk_loaded(pos[0] >> 4, pos[2] >> 4) {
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
            hold: 0,
            removed: false,
        });
    }

    /// `PistonBlockEntity.finish` on the client (always runs there): a source leaves air, a
    /// moved block its `postProcessState` (air too when it lost its support).
    fn finish(&mut self, i: usize) {
        let b = self.pistons.blocks[i];
        let m = &mut self.pistons.blocks[i];
        m.progress = 1.0;
        m.last_progress = 1.0;
        m.removed = true;
        if self.get(b.pos).block() == Block::MOVING_PISTON {
            let s = if b.source {
                BlockState::AIR
            } else {
                self.post_process(b.pushed, b.pos)
            };
            self.set(b.pos, s, 3, MAX_DEPTH);
        }
    }

    fn moving_state(facing: Facing, sticky: bool) -> BlockState {
        let s = with(
            Block::MOVING_PISTON.default_state(),
            "facing",
            FACING_NAMES[facing as usize],
        );
        if sticky { with(s, "type", "sticky") } else { s }
    }

    fn on_event(&mut self, pos: [i32; 3], action: u8, data: u8) -> bool {
        let state = self.get(pos);
        if !is_piston(state.block()) {
            return false;
        }
        let Some(facing) = facing_of(state) else {
            return false;
        };
        let sticky = state.block() == Block::STICKY_PISTON;
        match action {
            0 => {
                if !self.move_blocks(pos, facing, true, sticky) {
                    return true;
                }
                self.set(pos, with(state, "extended", "true"), 67, MAX_DEPTH);
            }
            1 | 2 => {
                if let Some(i) = self.pistons.index_at(step(pos, facing, 1)) {
                    self.finish(i);
                }
                let moving = Self::moving_state(facing, sticky);
                self.set(pos, moving, 20, MAX_DEPTH);
                let base = with(
                    state.block().default_state(),
                    "facing",
                    FACING_NAMES[(data & 7) as usize % 6],
                );
                self.add_moving(pos, base, facing, false, true);
                self.update_neighbors(pos, moving, 2, MAX_DEPTH);
                if sticky {
                    let p2 = step(pos, facing, 2);
                    let b = self.get(p2);
                    let mut finished = false;
                    if b.block() == Block::MOVING_PISTON
                        && let Some(i) = self.pistons.index_at(p2)
                        && self.pistons.blocks[i].facing == facing
                        && self.pistons.blocks[i].extending
                    {
                        self.finish(i);
                        finished = true;
                    }
                    if !finished {
                        let id = b.block().id();
                        if action != 1
                            || b.is_air()
                            || !self.movable(b, p2, opposite(facing), false, facing)
                            || (behaviour(id) != Behaviour::Normal && !is_piston(b.block()))
                        {
                            self.remove(step(pos, facing, 1));
                        } else {
                            self.move_blocks(pos, facing, false, sticky);
                        }
                    }
                } else {
                    self.remove(step(pos, facing, 1));
                }
            }
            _ => {}
        }
        true
    }

    /// `PistonBlock.isMovable`.
    fn movable(
        &self,
        b: BlockState,
        p: [i32; 3],
        dir: Facing,
        can_break: bool,
        piston: Facing,
    ) -> bool {
        if !valid(p) || !self.w.world_border().contains_block(p[0], p[2]) {
            return false;
        }
        if b.is_air() {
            return true;
        }
        let blk = b.block();
        if blk == Block::OBSIDIAN || blk == Block::CRYING_OBSIDIAN || blk == Block::RESPAWN_ANCHOR {
            return false;
        }
        if (dir == 0 && p[1] == 0) || (dir == 1 && p[1] == 255) {
            return false;
        }
        if is_piston(blk) {
            if b.get(prop("extended")) == Some("true") {
                return false;
            }
        } else {
            let id = blk.id();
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
        !has_block_entity(blk.id())
    }

    /// `PistonBlock.move`.
    fn move_blocks(&mut self, pos: [i32; 3], facing: Facing, extend: bool, sticky: bool) -> bool {
        let head_pos = step(pos, facing, 1);
        if !extend && self.get(head_pos).block() == Block::PISTON_HEAD {
            self.set(head_pos, BlockState::AIR, 20, MAX_DEPTH);
        }
        let mut h = Handler::new(pos, facing, extend);
        if !h.calculate(self) {
            return false;
        }
        let states: Vec<BlockState> = h.moved.iter().map(|&m| self.get(m)).collect();
        // The vacated cells (the moved blocks' old positions not refilled) with their states.
        let mut vacated: Vec<([i32; 3], BlockState)> = h
            .moved
            .iter()
            .copied()
            .zip(states.iter().copied())
            .collect();
        let push = if extend { facing } else { opposite(facing) };
        for &b in h.broken.iter().rev() {
            if self.get(b).block() == Block::REDSTONE_WIRE {
                // Its `prepare` after the move.
                self.pistons.unmodelled = true;
            }
            self.set(b, BlockState::AIR, 18, MAX_DEPTH);
        }
        for (k, &m) in h.moved.iter().enumerate().rev() {
            let dst = step(m, push, 1);
            vacated.retain(|v| v.0 != dst);
            self.set(dst, Self::moving_state(facing, false), 68, MAX_DEPTH);
            self.add_moving(dst, states[k], facing, extend, false);
        }
        if extend {
            vacated.retain(|v| v.0 != head_pos);
            self.set(head_pos, Self::moving_state(facing, sticky), 68, MAX_DEPTH);
            let mut head = with(
                Block::PISTON_HEAD.default_state(),
                "facing",
                FACING_NAMES[facing as usize],
            );
            if sticky {
                head = with(head, "type", "sticky");
            }
            self.add_moving(head_pos, head, facing, true, true);
        }
        // Vanilla keeps the vacated cells in a `HashMap<BlockPos, BlockState>` and walks it
        // in its iteration order: first all become air (no updates), then each one's
        // neighbours update.
        let order = hash_map_order(&h.moved, &vacated).unwrap_or_else(|| {
            self.pistons.unmodelled = true;
            (0..vacated.len()).collect()
        });
        for &k in &order {
            self.set(vacated[k].0, BlockState::AIR, 82, MAX_DEPTH);
        }
        for &k in &order {
            if vacated[k].1.block() == Block::REDSTONE_WIRE {
                self.pistons.unmodelled = true;
            }
            self.update_neighbors(vacated[k].0, BlockState::AIR, 2, MAX_DEPTH);
        }
        true
    }
}

impl<W: BlockView<State = BlockState>> UpdateView for Overlay<'_, W> {
    fn state(&self, p: [i32; 3]) -> BlockState {
        self.get(p)
    }

    fn side_solid(&self, p: [i32; 3], s: BlockState, face: Facing) -> Option<bool> {
        if s.block() == Block::MOVING_PISTON {
            // Dynamic bounds: the face of the block entity's current shape.
            return Some(self.with_moving_shape(p, |sh| {
                sh.is_some_and(|sh| face_covers(sh, face, [0.0, 0.0, 1.0, 1.0], true))
            }));
        }
        if s.has_dynamic_bounds() {
            return None;
        }
        Some(s.side_solid_full_square(side(face)))
    }

    fn down_face_covers(&self, p: [i32; 3], s: BlockState, rect: [f64; 4]) -> Option<bool> {
        if s.block() == Block::MOVING_PISTON {
            return Some(
                self.with_moving_shape(p, |sh| {
                    sh.is_some_and(|sh| face_covers(sh, 0, rect, false))
                }),
            );
        }
        if s.has_dynamic_bounds() {
            return None;
        }
        Some(match collision_shape(s, p[0], p[1], p[2], None) {
            Shape::Grid { shape, .. } => face_covers(&shape, 0, rect, false),
            Shape::Empty => false,
        })
    }
}

/// The order a `java.util.HashMap<BlockPos, _>` (16 buckets: at most 12 entries) walks the
/// `left` entries after `moved` were put in order: by bucket of the spread `BlockPos` hash,
/// then by insertion. Returns indices into `left`; `None` when a bucket would grow long enough
/// for the map to restructure itself.
fn hash_map_order(moved: &[[i32; 3]], left: &[([i32; 3], BlockState)]) -> Option<Vec<usize>> {
    let bucket = |p: [i32; 3]| {
        let h = (p[1].wrapping_add(p[2].wrapping_mul(31)))
            .wrapping_mul(31)
            .wrapping_add(p[0]);
        let spread = h ^ ((h as u32) >> 16) as i32;
        (spread & 15) as usize
    };
    let mut counts = [0usize; 16];
    for &p in moved {
        counts[bucket(p)] += 1;
    }
    if counts.iter().any(|&c| c >= 8) {
        return None;
    }
    let mut out = Vec::with_capacity(left.len());
    for b in 0..16 {
        for &p in moved {
            if bucket(p) == b
                && let Some(k) = left.iter().position(|v| v.0 == p)
            {
                out.push(k);
            }
        }
    }
    Some(out)
}

/// `PistonHandler`.
struct Handler {
    from: [i32; 3],
    to: [i32; 3],
    motion: Facing,
    piston: Facing,
    extend: bool,
    moved: Vec<[i32; 3]>,
    broken: Vec<[i32; 3]>,
}

impl Handler {
    fn new(pos: [i32; 3], facing: Facing, extend: bool) -> Handler {
        let (motion, to) = if extend {
            (facing, step(pos, facing, 1))
        } else {
            (opposite(facing), step(pos, facing, 2))
        };
        Handler {
            from: pos,
            to,
            motion,
            piston: facing,
            extend,
            moved: Vec::new(),
            broken: Vec::new(),
        }
    }

    fn calculate<W: BlockView<State = BlockState>>(&mut self, ov: &Overlay<'_, W>) -> bool {
        self.moved.clear();
        self.broken.clear();
        let b = ov.get(self.to);
        if !ov.movable(b, self.to, self.motion, false, self.piston) {
            if self.extend && behaviour(b.block().id()) == Behaviour::Destroy {
                self.broken.push(self.to);
                return true;
            }
            return false;
        }
        if !self.try_move(ov, self.to, self.motion) {
            return false;
        }
        let mut i = 0;
        while i < self.moved.len() {
            let p = self.moved[i];
            if is_sticky_block(ov.get(p).block()) && !self.move_adjacent(ov, p) {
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
        dir: Facing,
    ) -> bool {
        let mut b = ov.get(pos);
        if b.is_air()
            || !ov.movable(b, pos, self.motion, false, dir)
            || pos == self.from
            || self.moved.contains(&pos)
        {
            return true;
        }
        let back = opposite(self.motion);
        let mut i = 1usize;
        if i + self.moved.len() > PUSH_LIMIT {
            return false;
        }
        while is_sticky_block(b.block()) {
            let bp = step(pos, back, i as i32);
            let prev = b.block();
            b = ov.get(bp);
            if b.is_air()
                || !stuck(prev, b.block())
                || !ov.movable(b, bp, self.motion, false, back)
                || bp == self.from
            {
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
            let bp = step(pos, self.motion, l);
            if let Some(m) = self.moved.iter().position(|&p| p == bp) {
                self.reorder(j, m);
                for n in 0..=m + j {
                    let p = self.moved[n];
                    if is_sticky_block(ov.get(p).block()) && !self.move_adjacent(ov, p) {
                        return false;
                    }
                }
                return true;
            }
            let b = ov.get(bp);
            if b.is_air() {
                return true;
            }
            if !ov.movable(b, bp, self.motion, true, self.motion) || bp == self.from {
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
        let s = ov.get(pos).block();
        for d in 0..6 {
            if axis(d) != axis(self.motion) {
                let q = step(pos, d, 1);
                if stuck(ov.get(q).block(), s) && !self.try_move(ov, q, d) {
                    return false;
                }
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

/// One client tick with moving blocks: the player's tick (as [`super::tick_ext`], the moving
/// blocks' shapes collide), then every moving block ticks in order and pushes the player; blocks
/// that finish are placed (appended to `edits`). `time` is the client world's time during this
/// tick (it limits the piston movement per world tick).
#[allow(clippy::too_many_arguments)]
pub fn tick_with_pistons<W: BlockView<State = BlockState>>(
    p: &mut PlayerState,
    x: &mut PlayerExt,
    around: &Surroundings<'_>,
    input: &TickInput,
    world: &W,
    pistons: &mut Pistons,
    time: i64,
    out: &mut Packets,
    edits: &mut Edits,
) {
    tick_player_among_pistons(p, x, around, input, world, pistons, out);
    pistons.tick_after_entities(p, x, around, world, time, edits);
}

/// The player's half of [`tick_with_pistons`]: its tick with the moving blocks' shapes.
/// Vanilla ticks every other entity after it and the moving blocks last: run those, then
/// [`Pistons::tick_after_entities`].
pub fn tick_player_among_pistons<W: BlockView<State = BlockState>>(
    p: &mut PlayerState,
    x: &mut PlayerExt,
    around: &Surroundings<'_>,
    input: &TickInput,
    world: &W,
    pistons: &Pistons,
    out: &mut Packets,
) {
    let view = Distinct(world);
    let shapes = MovingShapes::of(pistons, None);
    tick_with_moving(p, x, around, input, &view, &shapes, out);
}

/// The push of a shulker whose shell opens, at the end of its client tick
/// (`ShulkerEntity.tick`): when the opening grew (`open` after the tick, `prev_open` before it,
/// both `openProgress`) and the player (not a spectator) is in the shulker's new box `bb`, the
/// player moves away from the attached `face` (a direction id) by the growth
/// (`Entity.move(SHULKER, ..)`: collisions, no sneak edge guard), its collisions against
/// `around`'s entity boxes and `pistons`' moving blocks and lids. Call it in the client's entity
/// tick order, after the shulker's own push ([`push_by`](super::push_by)). Returns whether it
/// moved the player.
#[allow(clippy::too_many_arguments)]
pub fn push_by_opening_shulker<W: BlockView<State = BlockState>>(
    p: &mut PlayerState,
    x: &mut PlayerExt,
    around: &Surroundings<'_>,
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
    let shapes = MovingShapes::of(pistons, None);
    let cx = PlayerStepCtx {
        x,
        around,
        shapes: &shapes,
    };
    piston_move(p, cx, &Distinct(world), d);
    true
}

impl Pistons {
    /// The block-entity half of a client tick (`ClientWorld.tickEntities` ends with the block
    /// entities): every moving block advances and pushes the player, whose piston moves collide
    /// with `around`'s entity boxes as they are then (after the entities' ticks); finished
    /// blocks are placed (appended to `edits`). `time` is the client world's time.
    pub fn tick_after_entities<W: BlockView<State = BlockState>>(
        &mut self,
        p: &mut PlayerState,
        x: &mut PlayerExt,
        around: &Surroundings<'_>,
        world: &W,
        time: i64,
        edits: &mut Edits,
    ) {
        if !self.is_empty() {
            let mut cx = Actors {
                p: Some((p, x, around)),
                others: &mut [],
                player_rank: 0,
                player_section: None,
            };
            tick_moving(&mut cx, world, time, self, edits);
        }
    }

    /// [`Pistons::tick_after_entities`] with the other entities of the client world, which the
    /// moving blocks push too (vanilla moves them on the client: `Entity.move` with the piston
    /// move type, their own step height, collisions and per-world-tick budget). `others` is in
    /// `World.getOtherEntities` order (chunk entity sections); `player` is the player's place in
    /// it and its entity section. Their boxes, positions and states are updated in place. The
    /// player's piston moves collide with `around`'s entity boxes (entities not in `others`) and
    /// the collidable `others` as they are at that moment. Searches find an entity by the
    /// section it is filed in ([`PistonEntity::section`]).
    #[allow(clippy::too_many_arguments)]
    pub fn tick_after_entities_among<W: BlockView<State = BlockState>>(
        &mut self,
        p: &mut PlayerState,
        x: &mut PlayerExt,
        around: &Surroundings<'_>,
        others: &mut [PistonEntity],
        player: PlayerPlace,
        world: &W,
        time: i64,
        edits: &mut Edits,
    ) {
        if !self.is_empty() {
            let mut cx = Actors {
                p: Some((p, x, around)),
                others,
                player_rank: player.rank,
                player_section: Some(player.section),
            };
            tick_moving(&mut cx, world, time, self, edits);
        }
    }

    /// [`Pistons::tick_blocks`] with the other entities of the client world, which the moving
    /// blocks push as in [`Pistons::tick_after_entities_among`]; the player (riding) is not
    /// pushed.
    pub fn tick_blocks_among<W: BlockView<State = BlockState>>(
        &mut self,
        others: &mut [PistonEntity],
        world: &W,
        time: i64,
        edits: &mut Edits,
    ) {
        if !self.is_empty() {
            let mut cx = Actors {
                p: None,
                others,
                player_rank: 0,
                player_section: None,
            };
            tick_moving(&mut cx, world, time, self, edits);
        }
    }
}

/// Another entity of the client world as the moving blocks see it
/// ([`Pistons::tick_after_entities_among`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PistonEntity {
    /// Its box (updated by the pushes).
    pub bb: Aabb,
    /// Its position (`getPos`; the box's bottom centre after a move).
    pub pos: [f64; 3],
    /// `isOnGround` on the client (a honey block drags only what stands on it; a move sets it).
    pub on_ground: bool,
    /// `stepHeight`.
    pub step_height: f32,
    /// `getPistonBehavior` is not `IGNORE` and it is not a spectator: pistons move it.
    pub moved: bool,
    /// `isCollidable` (boats, live shulkers): every entity's moves stop at it.
    pub collidable: bool,
    /// `isPushable` (live, non-climbing living entities, boats, minecarts).
    pub pushable: bool,
    /// Its moves stop at pushable entities too (`BoatEntity.method_30959`: boats, minecarts).
    pub hits_pushable: bool,
    /// A living entity (sweet berry bushes slow it).
    pub living: bool,
    /// The chunk entity section it is filed in: chunk x, section y (0..16), chunk z (where its
    /// last tick left it; a search finds it there).
    pub section: [i32; 3],
    /// The state its moves carry from tick to tick.
    pub carry: PistonCarry,
}

/// The player's place among the others ([`Pistons::tick_after_entities_among`]): how many of
/// them come before it in `getOtherEntities` order, and its entity section (chunk x, section y,
/// chunk z).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlayerPlace {
    /// The number of others before the player.
    pub rank: usize,
    /// Its chunk entity section.
    pub section: [i32; 3],
}

/// `true` when a search over `q` (`World.getOtherEntities`: the chunks and sections of `q`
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

/// What an entity's piston moves carry over: the per-world-tick budget
/// (`pistonMovementDelta` / `pistonMovementTick`) and the `movementMultiplier` a cobweb or a
/// sweet berry bush left for its next move.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PistonCarry {
    delta: [f64; 3],
    delta_time: i64,
    multiplier: [f64; 3],
}

impl PistonCarry {
    /// The block contacts of a boat's own client tick (`BoatEntity.tick` calls
    /// `checkBlockCollision` also when the client does not move it): a cobweb its box (shrunk by
    /// 0.001) touches slows its next piston move. Call it with the boat's box after its tick,
    /// before the tick's piston moves.
    pub fn boat_tick<W: BlockView<State = BlockState>>(&mut self, w: &W, bb: &Aabb) {
        let lo = |v: f64| crate::math::floor(v + 0.001);
        let hi = |v: f64| crate::math::floor(v - 0.001);
        for x in lo(bb.min_x)..=hi(bb.max_x) {
            for y in lo(bb.min_y)..=hi(bb.max_y) {
                for z in lo(bb.min_z)..=hi(bb.max_z) {
                    if w.block(x, y, z).block() == Block::COBWEB {
                        self.multiplier = [0.25, f64::from(0.05f32), 0.25];
                    }
                }
            }
        }
    }
}

/// The entities a moving block can push: the player (absent while it rides) and the others.
struct Actors<'a, 'b, 'c> {
    p: Option<PlayerRef<'a, 'b>>,
    others: &'c mut [PistonEntity],
    player_rank: usize,
    /// The player's entity section (`None`: searches always find it).
    player_section: Option<[i32; 3]>,
}

/// One of [`Actors`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Actor {
    Player,
    Other(usize),
}

impl Actors<'_, '_, '_> {
    /// Every actor in `getOtherEntities` order.
    fn order(&self) -> impl Iterator<Item = Actor> + use<> {
        let n = self.others.len();
        let rank = if self.p.is_some() {
            Some(self.player_rank.min(n))
        } else {
            None
        };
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

    /// A search over `q` meets the actor's entity section.
    fn found(&self, a: Actor, q: &Aabb) -> bool {
        match a {
            Actor::Player => self.player_section.is_none_or(|s| search_finds(s, q)),
            Actor::Other(k) => search_finds(self.others[k].section, q),
        }
    }
}

type PlayerRef<'a, 'b> = (&'a mut PlayerState, &'a mut PlayerExt, &'a Surroundings<'b>);

/// The block-entity half of the tick.
fn tick_moving<W: BlockView<State = BlockState>>(
    actors: &mut Actors<'_, '_, '_>,
    world: &W,
    time: i64,
    pistons: &mut Pistons,
    edits: &mut Edits,
) {
    if !pistons.lids.is_empty() {
        tick_lids(actors, world, time, pistons);
    }
    let border = world.world_border();
    let start = edits.len();
    let mut i = 0;
    while i < pistons.blocks.len() {
        let b = pistons.blocks[i];
        i += 1;
        if b.removed || !valid(b.pos) || !border.contains_block(b.pos[0], b.pos[2]) {
            continue;
        }
        let m = &mut pistons.blocks[i - 1];
        m.last_progress = m.progress;
        if m.last_progress >= 1.0 {
            if m.hold < CLIENT_HOLD {
                m.hold += 1;
                continue;
            }
            m.removed = true;
            let m = *m;
            let mut ov = Overlay {
                w: world,
                edits,
                start,
                pistons,
            };
            if ov.get(m.pos).block() == Block::MOVING_PISTON {
                let s = ov.post_process(m.pushed, m.pos);
                if s.is_air() {
                    // Placed without updates; the break that follows is server-only.
                    ov.set(m.pos, m.pushed, 84, MAX_DEPTH);
                } else {
                    let s = s.with(prop("waterlogged"), "false").unwrap_or(s);
                    ov.set(m.pos, s, 67, MAX_DEPTH);
                }
            }
        } else {
            let f = m.progress + 0.5;
            let m = *m;
            if actors.p.is_some() || !actors.others.is_empty() {
                let view = Layered {
                    w: world,
                    edits: &edits[start..],
                };
                let view = Distinct(&view);
                let mut cx = PushCx {
                    a: actors,
                    world: &view,
                    time,
                    pistons,
                };
                cx.push(&m, f);
                cx.honey(&m, f);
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
/// a piston's; a box placed after a moving piston started is not ordered this way).
#[cold]
#[inline(never)]
fn tick_lids<W: BlockView<State = BlockState>>(
    actors: &mut Actors<'_, '_, '_>,
    world: &W,
    time: i64,
    pistons: &mut Pistons,
) {
    let border = world.world_border();
    let pushes = actors.p.is_some() || !actors.others.is_empty();
    let view = Distinct(world);
    for i in 0..pistons.lids.len() {
        let l = pistons.lids[i];
        if world.block(l.pos[0], l.pos[1], l.pos[2]).block() != l.block {
            // The block was replaced: its block entity is gone (a new one is closed).
            pistons.lids[i].anim = Anim::CLOSED;
            continue;
        }
        if !valid(l.pos) || !border.contains_block(l.pos[0], l.pos[2]) {
            continue;
        }
        let mut a = l.anim;
        let end = a.begin_tick();
        pistons.lids[i].anim = a;
        let mut push = |pistons: &mut Pistons, f: f32| {
            if pushes {
                let mut cx = PushCx {
                    a: actors,
                    world: &view,
                    time,
                    pistons,
                };
                cx.lid_push(l.pos, f);
            }
        };
        if end {
            push(pistons, a.shape_progress());
            pistons.lids[i].anim.finish_open();
        }
        let a = pistons.lids[i].anim;
        if a.moving() {
            push(pistons, a.shape_progress());
        }
    }
    pistons.lids.retain(|l| !l.anim.at_rest());
}

/// `Boxes.stretch(box, dir, d)`.
fn stretch(b: &Aabb, dir: Facing, d: f64) -> Aabb {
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

/// `getIntersectionSize`: how far `b` reaches into `e` along `dir`.
fn reach(b: &Aabb, dir: Facing, e: &Aabb) -> f64 {
    match dir {
        5 => b.max_x - e.min_x,
        4 => e.max_x - b.min_x,
        0 => e.max_y - b.min_y,
        3 => b.max_z - e.min_z,
        2 => e.max_z - b.min_z,
        _ => b.max_y - e.min_y,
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

/// `adjustMovementForPiston`: the move `d` within the budget of the current world tick (`None`:
/// nothing left).
fn piston_budget(
    delta: &mut [f64; 3],
    delta_time: &mut i64,
    time: i64,
    d: [f64; 3],
) -> Option<[f64; 3]> {
    if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= 1.0e-7 {
        // A tiny movement passes unchanged.
        return Some(d);
    }
    if time != *delta_time {
        *delta = [0.0; 3];
        *delta_time = time;
    }
    let k = [0, 1, 2].into_iter().find(|&k| d[k] != 0.0)?;
    let v = (d[k] + delta[k]).clamp(-0.51, 0.51);
    let mv = v - delta[k];
    delta[k] = v;
    if mv.abs() <= f64::from(1.0e-5f32) {
        return None;
    }
    let mut out = [0.0; 3];
    out[k] = mv;
    Some(out)
}

/// The entities while a moving block pushes them.
struct PushCx<'a, 'b, 'c, 'd, W> {
    a: &'a mut Actors<'b, 'c, 'd>,
    world: &'a W,
    time: i64,
    pistons: &'a mut Pistons,
}

impl<W: BlockView<State = BlockState>> PushCx<'_, '_, '_, '_, W> {
    /// `offsetHeadBox`.
    fn place(m: &MovingBlock, b: &Aabb) -> Aabb {
        let d = f64::from(m.shift(m.progress));
        let o = offset(m.facing);
        b.offset(
            f64::from(m.pos[0]) + d * f64::from(o[0]),
            f64::from(m.pos[1]) + d * f64::from(o[1]),
            f64::from(m.pos[2]) + d * f64::from(o[2]),
        )
    }

    /// Pistons move this actor (not a spectator, not `IGNORE`).
    fn movable(&self, a: Actor) -> bool {
        match a {
            Actor::Player => !self.a.p.as_ref().expect("player").0.spectator,
            Actor::Other(k) => self.a.others[k].moved,
        }
    }

    /// `pushEntities(f)`: the entities in the swept area (listed first, then moved one by one
    /// with their boxes as they are then).
    fn push(&mut self, m: &MovingBlock, f: f32) {
        let dir = m.moves();
        let d = f64::from(f - m.progress);
        let boxes = m.head_state().collision().boxes;
        if boxes.is_empty() {
            return;
        }
        let mut hull = boxes[0];
        for b in &boxes[1..] {
            hull = union(&hull, b);
        }
        let bx = Self::place(m, &hull);
        let query = union(&stretch(&bx, dir, d), &bx);
        let list: Vec<Actor> = self
            .a
            .order()
            .filter(|&a| {
                self.movable(a) && self.a.found(a, &query) && self.a.bb(a).intersects(&query)
            })
            .collect();
        for a in list {
            if m.pushed.block() == Block::SLIME_BLOCK
                && let Actor::Player = a
            {
                // Other entities get the velocity too, which their client copies never use.
                let k = axis_index(dir);
                self.a.p.as_mut().expect("player").0.vel[k] = f64::from(offset(dir)[k]);
            }
            let mut h: f64 = 0.0;
            for b in boxes {
                let b3 = stretch(&Self::place(m, b), dir, d);
                let bb = self.a.bb(a);
                if b3.intersects(&bb) {
                    h = h.max(reach(&b3, dir, &bb));
                    if h >= d {
                        break;
                    }
                }
            }
            #[allow(clippy::neg_cmp_op_on_partial_ord)]
            if !(h <= 0.0) {
                let h = h.min(d) + 0.01;
                self.move_by_piston(a, dir, dir, h);
                if !m.extending && m.source {
                    self.pull_back(a, m, dir, d);
                }
            }
        }
    }

    /// `push(entity, direction, amount)`: a retracting head pulls back what overlaps its cell.
    fn pull_back(&mut self, a: Actor, m: &MovingBlock, dir: Facing, amount: f64) {
        let bb = self.a.bb(a);
        let cell = Aabb::FULL.offset(
            f64::from(m.pos[0]),
            f64::from(m.pos[1]),
            f64::from(m.pos[2]),
        );
        if !bb.intersects(&cell) {
            return;
        }
        let back = opposite(dir);
        let d = reach(&cell, back, &bb) + 0.01;
        let inter = sorted_box(
            bb.min_x.max(cell.min_x),
            bb.min_y.max(cell.min_y),
            bb.min_z.max(cell.min_z),
            bb.max_x.min(cell.max_x),
            bb.max_y.min(cell.max_y),
            bb.max_z.min(cell.max_z),
        );
        let e = reach(&cell, back, &inter) + 0.01;
        if (d - e).abs() < 0.01 {
            let d = d.min(amount) + 0.01;
            self.move_by_piston(a, dir, back, d);
        }
    }

    /// `method_23674(f)`: a honey block moved sideways drags what stands on it.
    fn honey(&mut self, m: &MovingBlock, f: f32) {
        if m.pushed.block() != Block::HONEY_BLOCK {
            return;
        }
        let dir = m.moves();
        if axis(dir) == 0 {
            return;
        }
        let top = m
            .pushed
            .collision()
            .boxes
            .iter()
            .map(|b| b.max_y)
            .fold(f64::NEG_INFINITY, f64::max);
        let bx = Self::place(
            m,
            &Aabb::new(0.0, top, 0.0, 1.0, 1.500_000_099_999_999_8, 1.0),
        );
        let e = f64::from(f - m.progress);
        let stands = |bb: &Aabb, pos: [f64; 3], on_ground: bool| {
            on_ground
                && bb.intersects(&bx)
                && pos[0] >= bx.min_x
                && pos[0] <= bx.max_x
                && pos[2] >= bx.min_z
                && pos[2] <= bx.max_z
        };
        let list: Vec<Actor> = self
            .a
            .order()
            .filter(|&a| {
                self.movable(a)
                    && self.a.found(a, &bx)
                    && match a {
                        Actor::Player => {
                            let p = &*self.a.p.as_ref().expect("player").0;
                            stands(&p.bb, p.pos, p.on_ground)
                        }
                        Actor::Other(k) => {
                            let o = &self.a.others[k];
                            stands(&o.bb, o.pos, o.on_ground)
                        }
                    }
            })
            .collect();
        for a in list {
            self.move_by_piston(a, dir, dir, e);
        }
    }

    /// `entity.move(PISTON, e * dir)` with the per-world-tick limit (`pushing`: the thread-local
    /// direction the collision query leaves out).
    fn move_by_piston(&mut self, a: Actor, pushing: Facing, dir: Facing, e: f64) {
        let o = offset(dir);
        let d = [
            e * f64::from(o[0]),
            e * f64::from(o[1]),
            e * f64::from(o[2]),
        ];
        match a {
            Actor::Player => self.move_player(Some(pushing), d),
            Actor::Other(k) => self.move_other(k, Some(pushing), d),
        }
    }

    /// `ShulkerBoxBlockEntity.pushEntities` of the lid at `pos` (progress `f`): the entities in
    /// the lid's way (listed first) move out along its facing by the overlap plus 0.01, each
    /// with `Entity.move(SHULKER_BOX, ..)` (no sneak guard, no piston budget).
    fn lid_push(&mut self, pos: [i32; 3], f: f32) {
        let s = self.world.block(pos[0], pos[1], pos[2]);
        if !is_shulker_box(s) {
            return;
        }
        let Some(facing) = facing_of(s) else {
            return;
        };
        let b = shulker_lid::push_box(f, facing, pos);
        let list: Vec<Actor> = self
            .a
            .order()
            .filter(|&a| self.movable(a) && self.a.found(a, &b) && self.a.bb(a).intersects(&b))
            .collect();
        for a in list {
            let d = shulker_lid::push_move(&b, facing, &self.a.bb(a));
            match a {
                Actor::Player => self.move_player(None, d),
                Actor::Other(k) => self.move_other(k, None, d),
            }
        }
    }

    /// The player's move by a piston (`pushing`: its direction, under the per-world-tick limit)
    /// or a shulker box lid (`None`).
    fn move_player(&mut self, pushing: Option<Facing>, d: [f64; 3]) {
        let time = self.time;
        let pistons = &mut *self.pistons;
        let (p, x, around) = self.a.p.as_mut().expect("player");
        if p.no_clip {
            return;
        }
        let d = if pushing.is_some() {
            let Some(d) = piston_budget(&mut pistons.delta, &mut pistons.delta_time, time, d)
            else {
                return;
            };
            d
        } else {
            d
        };
        let shapes = MovingShapes::of(pistons, pushing);
        // The collidable others as they are now, after `around`'s boxes.
        let mut boxes: Vec<Aabb>;
        let around = if self.a.others.iter().any(|o| o.collidable) {
            // `getEntityCollisions`: the entities in the sections of the swept box.
            let q = super::collide::stretch(&p.bb, V3::new(d[0], d[1], d[2]))
                .grow(1.0e-7, 1.0e-7, 1.0e-7);
            boxes = around.entities.to_vec();
            boxes.extend(
                self.a
                    .others
                    .iter()
                    .filter(|o| o.collidable && search_finds(o.section, &q))
                    .map(|o| o.bb),
            );
            Surroundings::new()
                .with_entities(&boxes)
                .with_others(around.others)
        } else {
            **around
        };
        let cx = PlayerStepCtx {
            x,
            around: &around,
            shapes: &shapes,
        };
        piston_move(p, cx, self.world, d);
    }

    /// `Entity.move(PISTON, d)` of another entity (no sneak guard; its own step height; the
    /// entities it collides with as they are now).
    fn move_other(&mut self, k: usize, pushing: Option<Facing>, d: [f64; 3]) {
        let time = self.time;
        let o = self.a.others[k];
        let mut carry = o.carry;
        let mut m = d;
        if pushing.is_some() {
            let Some(b) = piston_budget(&mut carry.delta, &mut carry.delta_time, time, d) else {
                self.a.others[k].carry = carry;
                return;
            };
            m = b;
        }
        let mm = carry.multiplier;
        if mm[0] * mm[0] + mm[1] * mm[1] + mm[2] * mm[2] > 1.0e-7 {
            m = [m[0] * mm[0], m[1] * mm[1], m[2] * mm[2]];
            carry.multiplier = [0.0; 3];
        }
        // `getEntityCollisions`: the entities it collides with, in query order.
        let player_pushable = self.a.p.as_ref().is_some_and(|(p, _, _)| {
            !p.spectator
                && !super::blocks::is_climbable_at(
                    self.world,
                    crate::math::floor(p.pos[0]),
                    crate::math::floor(p.pos[1]),
                    crate::math::floor(p.pos[2]),
                )
        });
        let q =
            super::collide::stretch(&o.bb, V3::new(m[0], m[1], m[2])).grow(1.0e-7, 1.0e-7, 1.0e-7);
        let boxes: Vec<Aabb> = self
            .a
            .order()
            .filter(|&b| self.a.found(b, &q))
            .filter(|&b| match b {
                Actor::Player => o.hits_pushable && player_pushable,
                Actor::Other(j) => {
                    j != k && {
                        let t = &self.a.others[j];
                        t.collidable || (o.hits_pushable && t.pushable)
                    }
                }
            })
            .map(|b| self.a.bb(b))
            .collect();
        let shapes = MovingShapes::of(self.pistons, pushing);
        let border = BorderShape::new(&self.world.world_border());
        let col = Collider {
            w: self.world,
            border: &border,
            ctx: ShapeCtx {
                min_y: o.pos[1],
                descending: false,
            },
            entities: WithMoving {
                ents: &boxes,
                shapes: &shapes,
            },
        };
        let mv = V3::new(m[0], m[1], m[2]);
        let v = col.adjust(mv, &o.bb, o.on_ground, o.step_height);
        let t = &mut self.a.others[k];
        if v.length_sq() > 1.0e-7 {
            t.bb = t.bb.offset(v.x, v.y, v.z);
            t.pos = [
                (t.bb.min_x + t.bb.max_x) / 2.0,
                t.bb.min_y,
                (t.bb.min_z + t.bb.max_z) / 2.0,
            ];
        }
        t.on_ground = mv.y != v.y && mv.y < 0.0;
        // `checkBlockCollision`: a cobweb or a sweet berry bush slows its next move.
        let c = t.bb;
        let lo = |v: f64| crate::math::floor(v + 0.001);
        let hi = |v: f64| crate::math::floor(v - 0.001);
        for x in lo(c.min_x)..=hi(c.max_x) {
            for y in lo(c.min_y)..=hi(c.max_y) {
                for z in lo(c.min_z)..=hi(c.max_z) {
                    let b = self.world.block(x, y, z).block();
                    if b == Block::COBWEB {
                        carry.multiplier = [0.25, f64::from(0.05f32), 0.25];
                    } else if b == Block::SWEET_BERRY_BUSH && t.living {
                        carry.multiplier = [f64::from(0.8f32), 0.75, f64::from(0.8f32)];
                    }
                }
            }
        }
        t.carry = carry;
    }
}

/// Adds what the client may know of the block `s` at `p` to random test shapes: mostly a lid in
/// any stage for a shulker box, a moving stone for a moving piston, nothing for other blocks.
#[cfg(test)]
pub(super) fn test_shapes(
    shapes: &mut MovingShapes,
    p: [i32; 3],
    s: BlockState,
    rnd: &mut impl FnMut(u64) -> u64,
) {
    if super::blocks::is_shulker_box(s) && rnd(3) != 0 {
        // Every stage a real animation reaches, the closing's last tick included.
        let mut anim = Anim::CLOSED;
        anim.viewers(1);
        let (open, close) = (rnd(14), rnd(14));
        for k in 0..open + close {
            if k == open {
                anim.viewers(0);
            }
            if anim.begin_tick() {
                anim.finish_open();
            }
        }
        // Sometimes the lid of another block that stood there.
        let block = if rnd(8) == 0 {
            Block::SHULKER_BOX
        } else {
            s.block()
        };
        shapes.add_lids(&[Lid {
            pos: p,
            block,
            anim,
        }]);
    } else if s.block() == Block::MOVING_PISTON {
        let progress = [0.0, 0.5, 1.0][rnd(3) as usize];
        shapes.add_block(
            &MovingBlock {
                pos: p,
                pushed: Block::STONE.default_state(),
                facing: rnd(6) as Facing,
                extending: rnd(2) == 0,
                source: false,
                progress,
                last_progress: progress,
                hold: 0,
                removed: false,
            },
            None,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    struct Cells(std::collections::HashMap<[i32; 3], BlockState>);

    impl BlockView for Cells {
        type State = BlockState;
        fn block(&self, x: i32, y: i32, z: i32) -> BlockState {
            self.0.get(&[x, y, z]).copied().unwrap_or(BlockState::AIR)
        }
        fn is_chunk_loaded(&self, _: i32, _: i32) -> bool {
            true
        }
    }

    /// `remove_block`: air at the cell, then the neighbours' shape updates (a fence and a pane
    /// that connected to the block lose that side); a waterlogged block is reported.
    #[test]
    fn remove_block_updates_neighbour_shapes() {
        let fence = with(Block::OAK_FENCE.default_state(), "west", "true");
        let pane = with(Block::GLASS_PANE.default_state(), "east", "true");
        let w = Cells(
            [
                ([0, 64, 0], Block::SAND.default_state()),
                ([1, 64, 0], fence),
                ([-1, 64, 0], pane),
            ]
            .into_iter()
            .collect(),
        );
        let mut p = Pistons::new();
        let mut edits = Edits::new();
        p.remove_block(&w, [0, 64, 0], &mut edits);
        assert!(!p.take_unmodelled());
        assert_eq!(edits.len(), 3, "{edits:?}");
        assert_eq!(edits[0], ([0, 64, 0], BlockState::AIR));
        let at = |q: [i32; 3]| edits.iter().find(|e| e.0 == q).unwrap().1;
        assert_eq!(at([1, 64, 0]).get(prop("west")), Some("false"));
        assert_eq!(at([-1, 64, 0]).get(prop("east")), Some("false"));

        let wet = with(Block::SCAFFOLDING.default_state(), "waterlogged", "true");
        let w = Cells([([0, 64, 0], wet)].into_iter().collect());
        edits.clear();
        p.remove_block(&w, [0, 64, 0], &mut edits);
        assert!(p.take_unmodelled());
    }

    /// The generated source-shape table equals the oracle's dump (`piston_shapes.jsonl.gz`).
    #[test]
    fn source_shapes_match_oracle_dump() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/golden/1.16.5/piston_shapes.jsonl.gz");
        let mut text = String::new();
        flate2::read::GzDecoder::new(std::fs::File::open(path).expect("shapes"))
            .read_to_string(&mut text)
            .expect("gzip");
        let bits = |v: &serde_json::Value| {
            f64::from_bits(u64::from_str_radix(v[1].as_str().unwrap(), 16).unwrap())
        };
        let mut n = 0;
        for line in text.lines() {
            let v: serde_json::Value = serde_json::from_str(line).unwrap();
            let f = v["facing"].as_u64().unwrap() as usize;
            let k = match v["kind"].as_str().unwrap() {
                "head" => 0,
                "base" => 1,
                _ => 2,
            };
            let p = match v["progress"][1].as_str().unwrap() {
                "00000000" => 0,
                "3f000000" => 1,
                _ => 2,
            };
            let t = &SOURCE_SHAPES[f][k][p];
            assert_eq!(t.simple, v["class"] == "simple");
            for (axis, pts) in [("x", t.xs), ("y", t.ys), ("z", t.zs)] {
                let want: Vec<u64> = v[format!("points_{axis}")]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|x| bits(x).to_bits())
                    .collect();
                let got: Vec<u64> = pts.iter().map(|x| x.to_bits()).collect();
                assert_eq!(got, want, "{line}");
            }
            for (i, c) in v["filled"].as_str().unwrap().chars().enumerate() {
                assert_eq!(t.cells[i / 64] >> (i % 64) & 1 == 1, c == '1', "{line}");
            }
            n += 1;
        }
        assert_eq!(n, 54);
    }

    /// Moved multi-box blocks collide with the grid vanilla's re-simplified union gives
    /// (`moving_shapes.jsonl.gz`: every distinct movable multi-box shape, each facing, both
    /// directions, progress 0 / 0.5 / 1).
    #[test]
    fn moving_shapes_match_oracle_dump() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/golden/1.16.5/moving_shapes.jsonl.gz");
        let mut text = String::new();
        flate2::read::GzDecoder::new(std::fs::File::open(path).expect("moving shapes"))
            .read_to_string(&mut text)
            .expect("gzip");
        let bits = |v: &serde_json::Value| u64::from_str_radix(v[1].as_str().unwrap(), 16).unwrap();
        let mut n = 0;
        for line in text.lines() {
            let v: serde_json::Value = serde_json::from_str(line).unwrap();
            let progress = f32::from_bits(bits(&v["progress"]) as u32);
            let m = MovingBlock {
                pos: [0, 0, 0],
                pushed: BlockState::from_id(v["state"].as_u64().unwrap() as u16).unwrap(),
                facing: v["facing"].as_u64().unwrap() as Facing,
                extending: v["extending"].as_bool().unwrap(),
                source: false,
                progress,
                last_progress: progress,
                hold: 0,
                removed: false,
            };
            let mut shapes = MovingShapes::default();
            shapes.add_block(&m, None);
            let got: Vec<_> = shapes.at([0, 0, 0]).collect();
            assert_eq!(got.len(), 1, "{line}");
            let shape = got[0].0;
            for (a, axis) in ["x", "y", "z"].into_iter().enumerate() {
                let want: Vec<u64> = v[format!("points_{axis}")]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(bits)
                    .collect();
                let p = shape.axes[a];
                let got: Vec<u64> = (0..=p.cells()).map(|i| p.get(i).to_bits()).collect();
                assert_eq!(got, want, "{axis}: {line}");
            }
            for (i, c) in v["filled"].as_str().unwrap().chars().enumerate() {
                assert_eq!(shape.cells[i / 64] >> (i % 64) & 1 == 1, c == '1', "{line}");
            }
            n += 1;
        }
        assert!(n > 2000);
    }

    /// The handler's block tables equal the oracle's dump (`piston_facts.jsonl.gz`, per block).
    #[test]
    fn facts_match_oracle_dump() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/golden/1.16.5/piston_facts.jsonl.gz");
        let mut text = String::new();
        flate2::read::GzDecoder::new(std::fs::File::open(path).expect("facts"))
            .read_to_string(&mut text)
            .expect("gzip");
        let mut n = 0;
        for line in text.lines() {
            let v: serde_json::Value = serde_json::from_str(line).unwrap();
            let id = v["block"].as_u64().unwrap() as u16;
            let b = match v["piston"].as_u64().unwrap() {
                0 => Behaviour::Normal,
                1 => Behaviour::Destroy,
                2 => Behaviour::Block,
                _ => Behaviour::PushOnly,
            };
            assert_eq!(behaviour(id), b, "behaviour of {id}");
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
            assert!(v["same_for_all_states"].as_bool().unwrap());
            let blk = Block::from_id(id).expect("block");
            assert_eq!(blk.name(), v["name"].as_str().unwrap());
            n += 1;
        }
        assert!(n > 700);
    }

    /// The push-out probe of a column, which reads the column's own cells only, against the
    /// whole collision cursor: random small worlds of suffocating blocks, shulker boxes with
    /// lids in every stage, moving pistons, fences, slabs and arbitrary states, across chunk
    /// borders with unloaded neighbours, at the build limits and at the world border.
    #[test]
    fn column_probe_equals_the_whole_cursor() {
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut rnd = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 16) % n
        };
        let states: Vec<BlockState> = (0..ghast_data::v1_16_5::STATE_COUNT as u16)
            .map(|i| BlockState::from_id(i).unwrap())
            .collect();
        let pick = |f: &dyn Fn(BlockState) -> bool| -> Vec<BlockState> {
            states.iter().copied().filter(|&s| f(s)).collect()
        };
        let pools = [
            pick(&|s| s.should_suffocate()),
            pick(&super::super::blocks::is_shulker_box),
            pick(&|s| s.block() == Block::MOVING_PISTON),
            pick(&|s| s.block().name().ends_with("fence") || s.block().name().ends_with("wall")),
            pick(&|s| s.block().name().ends_with("slab")),
            pick(&|s| s.exceeds_cube()),
            states.clone(),
        ];
        // Block positions of the corner of the 5×5×5 region (chunk corners included).
        let corners = [
            [-2, 62, -2],
            [14, 253, 30],
            [-19, -2, 100],
            [29_999_982, 70, 5],
        ];
        let (mut blocked, mut free, mut lids_out, mut unloaded, mut at_border) = (0, 0, 0, 0, 0);
        for round in 0..60_000 {
            let c = corners[rnd(4) as usize];
            let mut w = crate::world::MemoryWorld::new(|r| BlockState::from_id(r).unwrap());
            for cx in 0..2 {
                for cz in 0..2 {
                    let (x, z) = ((c[0] >> 4) + cx, (c[2] >> 4) + cz);
                    if rnd(5) != 0 {
                        w.load_chunks(x, z, x, z);
                    }
                }
            }
            let mut shapes = MovingShapes::default();
            let density = 1 + rnd(4);
            for i in 0..125 {
                if rnd(6) >= density {
                    continue;
                }
                let p = [c[0] + i % 5, c[1] + i / 25, c[2] + i / 5 % 5];
                let pool = &pools[rnd(pools.len() as u64) as usize];
                let s = pool[rnd(pool.len() as u64) as usize];
                w.set_raw(p[0], p[1], p[2], s.id());
                test_shapes(&mut shapes, p, s, &mut rnd);
            }
            let mut coord = |a: usize| {
                let frac = match rnd(4) {
                    0 => [0.0, 0.3, 0.5, 0.7][rnd(4) as usize],
                    1 => 1.0e-7 * rnd(4) as f64,
                    _ => rnd(1 << 30) as f64 / f64::from(1 << 30),
                };
                f64::from(c[a] + 1 + rnd(2) as i32) + frac
            };
            let pos = [coord(0), coord(1), coord(2)];
            let h = [f64::from(1.8f32), 1.5, f64::from(0.6f32)][rnd(3) as usize];
            let half = f64::from(0.6f32) / 2.0;
            let bb = Aabb::new(
                pos[0] - half,
                pos[1],
                pos[2] - half,
                pos[0] + half,
                pos[1] + h,
                pos[2] + half,
            );
            // Now and then a border whose east side touches the player or lies next to it.
            let border = if rnd(4) == 0 {
                let e = bb.max_x.ceil() + [-1.0, 0.0, 1.0][rnd(3) as usize];
                let bb_touch = rnd(2) == 0;
                crate::WorldBorder {
                    center_x: if bb_touch { bb.max_x } else { e } - 50.0,
                    center_z: pos[2],
                    size: 100.0,
                }
            } else {
                crate::WorldBorder::default()
            };
            let border = BorderShape::new(&border);
            let ctx = ShapeCtx {
                min_y: pos[1],
                descending: rnd(2) == 0,
            };
            let (x, z) = (
                crate::math::floor(pos[0]) + rnd(3) as i32 - 1,
                crate::math::floor(pos[2]) + rnd(3) as i32 - 1,
            );
            let moving = Collider {
                w: &w,
                border: &border,
                ctx,
                entities: WithMoving {
                    ents: &[],
                    shapes: &shapes,
                },
            };
            let plain = Collider {
                w: &w,
                border: &border,
                ctx,
                entities: super::super::collide::NoEntities,
            };
            let q = Collider::<crate::world::MemoryWorld<BlockState>, WithMoving<'_>>::column_probe(
                &bb, x, z,
            );
            let want = !moving.is_block_space_empty(&bb, &q);
            assert_eq!(moving.suffocates_in_column(&bb, &q), want, "round {round}");
            let want_plain = !plain.is_block_space_empty(&bb, &q);
            assert_eq!(
                plain.suffocates_in_column(&bb, &q),
                want_plain,
                "round {round}"
            );
            if want {
                blocked += 1;
            } else {
                free += 1;
            }
            // Only a lid can make the two worlds differ.
            lids_out += u32::from(want != want_plain);
            unloaded += u32::from(!w.is_chunk_loaded(x >> 4, z >> 4));
            // Without blocks, only the border can answer "blocked".
            let empty = Cells(std::collections::HashMap::new());
            let bare = Collider {
                w: &empty,
                border: &border,
                ctx,
                entities: super::super::collide::NoEntities,
            };
            let touches = bare.suffocates_in_column(&bb, &q);
            assert_eq!(
                touches,
                !bare.is_block_space_empty(&bb, &q),
                "round {round}"
            );
            at_border += u32::from(touches);
        }
        eprintln!(
            "{blocked} blocked, {free} free, {lids_out} by a lid, {unloaded} unloaded, \
             {at_border} at the border"
        );
        assert!(blocked > 5000 && free > 5000 && unloaded > 1000);
        assert!(lids_out > 100 && at_border > 100);
    }
}
