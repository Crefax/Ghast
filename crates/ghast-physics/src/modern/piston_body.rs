// The body of one modern rule set's piston module (included by `piston.rs` with `ver` = the
// version's data module, `R` = its rule set, `FACTS` / `UPDATE` = its per-block tables).

use super::super::boat::move_boat_by_shulker;
use super::super::collide::model_offset;
use super::super::mount::move_mount_by_shulker;
use super::super::moving::{MovingShapes, Part, union as union_shape};
use super::super::piston_facts::UPDATE_CLASSES;
use super::super::piston_shapes::SOURCE_SHAPES;
use super::super::player::{move_player_by_piston, move_player_by_shulker, tick_among_moving};
use super::super::rules::Rules;
use super::super::rules::shared::state_flags as sf;
use super::super::{LevelInfo, PlayerExt, PlayerState, Surroundings};
use super::{
    CLIENT_HOLD, FACING_NAMES, Facing, MAX_DEPTH, PUSH_LIMIT, UPDATE_SHAPE_ORDER, axis, axis_index,
    bool_str, clockwise, counter_clockwise, hash_map_order, intersect, offset, opposite,
    piston_budget, reach, search_finds, step, stretch, union,
};
use crate::input::{Packets, TickInput};
use crate::math::{Aabb, BoxOps};
use crate::shulker_lid::{self, Anim};
use crate::world::{BlockView, WorldBorder};
use ver::{Block, BlockState, Property};

fn facing_of(s: BlockState) -> Option<Facing> {
    let v = s.get(Property::Facing)?;
    FACING_NAMES
        .iter()
        .position(|n| *n == v)
        .map(|i| i as Facing)
}

fn with(s: BlockState, p: Property, v: &str) -> BlockState {
    s.with(p, v).unwrap_or(s)
}

fn is_piston(b: Block) -> bool {
    b == Block::PISTON || b == Block::STICKY_PISTON
}

fn is_sticky_block(b: Block) -> bool {
    b == Block::SLIME_BLOCK || b == Block::HONEY_BLOCK
}

/// `PistonStructureResolver.canStickToEachOther`.
fn stuck(a: Block, b: Block) -> bool {
    if (a == Block::HONEY_BLOCK && b == Block::SLIME_BLOCK)
        || (a == Block::SLIME_BLOCK && b == Block::HONEY_BLOCK)
    {
        return false;
    }
    is_sticky_block(a) || is_sticky_block(b)
}

/// `PushReaction` of a block (the oracle's `piston_facts`, the same for every state).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Reaction {
    Normal,
    Destroy,
    Block,
    Ignore,
    PushOnly,
}

fn reaction(b: Block) -> Reaction {
    match FACTS[usize::from(b.id())] & 7 {
        1 => Reaction::Destroy,
        2 => Reaction::Block,
        3 => Reaction::Ignore,
        4 => Reaction::PushOnly,
        _ => Reaction::Normal,
    }
}

/// Destroy time -1.
fn unbreakable(b: Block) -> bool {
    FACTS[usize::from(b.id())] & 8 != 0
}

fn has_block_entity(b: Block) -> bool {
    FACTS[usize::from(b.id())] & 16 != 0
}

/// The class whose `updateShape` the block runs.
fn update_class(b: Block) -> &'static str {
    UPDATE_CLASSES[usize::from(UPDATE[usize::from(b.id())])]
}

/// What a block's `updateShape` does on the client (by the class that declares it; the
/// oracle's `piston_facts`, field `shape_update`; read on the 26.1 classes).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// The state stays (or becomes air, which a neighbour update drops; or only ticks are
    /// scheduled, which do nothing on the client).
    Inert,
    /// `FenceBlock`: horizontal connections.
    Fence,
    /// `IronBarsBlock` (iron and copper bars, glass panes): horizontal connections.
    Bars,
    /// `WallBlock`: side heights and the post.
    Wall,
    /// `StairBlock`: the corner shape.
    Stairs,
    /// `FenceGateBlock`: `in_wall`.
    Gate,
    /// `SnowyBlock` (grass block, podzol, mycelium): `snowy`.
    Snowy,
    /// `CarpetBlock`: air over air.
    Carpet,
    /// `BaseCoralPlantTypeBlock` (dead corals and coral fans): air without a sturdy top below.
    DeadCoral,
    /// `BaseCoralWallFanBlock`: air without a sturdy side behind.
    DeadWallFan,
    /// `HugeMushroomBlock`: the face towards a block of its own kind turns off.
    Mushroom,
    /// `ChestBlock` (chests and trapped chests; copper chests have their own rule, `Other`): a
    /// double chest whose other half's cell changed becomes single, a single one joins a double
    /// chest's half next to it.
    Chest,
    /// `ChorusPlantBlock`: connections to chorus plants and flowers (and end stone below) while
    /// it can stay (else only a tick is scheduled).
    ChorusPlant,
    /// Changes the client's world in a way not modelled (doors, beds, copper chests, redstone
    /// wire, vines, fire, note blocks, ...).
    Other,
}

fn kind(b: Block) -> Kind {
    match update_class(b) {
        "FenceBlock" => Kind::Fence,
        "IronBarsBlock" => Kind::Bars,
        "WallBlock" => Kind::Wall,
        "StairBlock" => Kind::Stairs,
        "FenceGateBlock" => Kind::Gate,
        "SnowyBlock" => Kind::Snowy,
        "CarpetBlock" => Kind::Carpet,
        "BaseCoralPlantTypeBlock" => Kind::DeadCoral,
        "BaseCoralWallFanBlock" => Kind::DeadWallFan,
        "HugeMushroomBlock" => Kind::Mushroom,
        "ChestBlock" => Kind::Chest,
        "ChorusPlantBlock" => Kind::ChorusPlant,
        // The state stays, becomes air or only ticks are scheduled (read on the 26.1 classes).
        "BlockBehaviour"
        | "AmethystClusterBlock"
        // 26.4: the amethyst clusters and the ice crystal (the same rule as 26.1's
        // `AmethystClusterBlock`).
        | "AbstractCrystalClusterBlock"
        | "BannerBlock"
        | "BarrierBlock"
        | "BasePressurePlateBlock"
        | "BaseRailBlock"
        | "BaseTorchBlock"
        | "BeehiveBlock"
        | "BigDripleafStemBlock"
        | "BrushableBlock"
        | "BubbleColumnBlock"
        | "CactusBlock"
        | "CakeBlock"
        | "CandleBlock"
        | "CandleCakeBlock"
        | "CeilingHangingSignBlock"
        | "ChainBlock"
        | "ChorusFlowerBlock"
        | "CocoaBlock"
        | "ComparatorBlock"
        | "ConduitBlock"
        | "CopperGolemStatueBlock"
        | "CoralBlock"
        | "CoralFanBlock"
        | "CoralPlantBlock"
        | "CoralWallFanBlock"
        | "CreakingHeartBlock"
        | "DecoratedPotBlock"
        | "DirtPathBlock"
        | "PathBlock"
        | "DoublePlantBlock"
        | "DriedGhastBlock"
        | "EnderChestBlock"
        | "FaceAttachedHorizontalDirectionalBlock"
        | "FallingBlock"
        | "FarmlandBlock"
        | "FlowerPotBlock"
        | "FrogspawnBlock"
        | "HangingRootsBlock"
        | "HeavyCoreBlock"
        | "LadderBlock"
        | "LanternBlock"
        | "LeavesBlock"
        | "LightBlock"
        | "LightningRodBlock"
        | "LiquidBlock"
        | "MangrovePropaguleBlock"
        | "MangroveRootsBlock"
        | "NetherPortalBlock"
        | "ObserverBlock"
        | "PistonHeadBlock"
        | "RedstoneWallTorchBlock"
        | "ScaffoldingBlock"
        | "SculkSensorBlock"
        | "SculkShriekerBlock"
        | "SeaPickleBlock"
        | "SeagrassBlock"
        | "ShelfBlock"
        | "ShelfMushroomBlock"
        | "SlabBlock"
        | "SmallDripleafBlock"
        | "SnowLayerBlock"
        | "SporeBlossomBlock"
        | "StandingSignBlock"
        | "SugarCaneBlock"
        | "TrapDoorBlock"
        | "TripWireHookBlock"
        | "VegetationBlock"
        | "WallBannerBlock"
        | "WallHangingSignBlock"
        | "WallSignBlock"
        | "WallTorchBlock"
        | "WaterloggedTransparentBlock" => Kind::Inert,
        _ => Kind::Other,
    }
}

fn tag(b: Block, bit: u8) -> bool {
    TAGS[usize::from(b.id())] & bit != 0
}

fn is_wall(b: Block) -> bool {
    kind(b) == Kind::Wall
}

fn is_stairs(s: BlockState) -> bool {
    kind(s.block()) == Kind::Stairs
}

/// The side property of a horizontal direction.
/// The connection property of a face (`PipeBlock.PROPERTY_BY_DIRECTION`).
fn face_property(d: Facing) -> Property {
    match d {
        0 => Property::Down,
        1 => Property::Up,
        _ => side_property(d),
    }
}

/// `ChestBlock.getConnectedDirection`: the direction of a double chest's other half (a single
/// chest's counter-clockwise side).
fn chest_partner(s: BlockState) -> Option<Facing> {
    let f = facing_of(s)?;
    Some(if s.get(Property::Type) == Some("left") {
        clockwise(f)
    } else {
        counter_clockwise(f)
    })
}

/// `ChestBlock.updateShape` (`n`: the neighbour in direction `dir`; `chestCanConnectTo` is
/// the same block).
fn chest_update(s: BlockState, dir: Facing, n: BlockState) -> BlockState {
    if n.block() == s.block() && dir >= 2 {
        let t = n.get(Property::Type);
        if s.get(Property::Type) == Some("single")
            && t != Some("single")
            && facing_of(s) == facing_of(n)
            && chest_partner(n) == Some(opposite(dir))
        {
            let other = if t == Some("left") { "right" } else { "left" };
            return with(s, Property::Type, other);
        }
        s
    } else if chest_partner(s) == Some(dir) {
        with(s, Property::Type, "single")
    } else {
        s
    }
}

fn side_property(d: Facing) -> Property {
    match d {
        2 => Property::North,
        3 => Property::South,
        4 => Property::West,
        _ => Property::East,
    }
}

/// Wall side properties in vanilla's argument order (north, east, south, west).
const WALL_SIDES: [Property; 4] = [
    Property::North,
    Property::East,
    Property::South,
    Property::West,
];

/// `FenceGateBlock.connectsToDirection`.
fn gate_connects(n: BlockState, side: Facing) -> bool {
    kind(n.block()) == Kind::Gate && facing_of(n).is_some_and(|f| axis(f) == axis(clockwise(side)))
}

/// `FenceBlock.connectsTo`.
fn fence_connects(fence: Block, n: BlockState, solid: bool, side: Facing) -> bool {
    let b = n.block();
    let same = tag(b, 2) && tag(b, 4) == tag(fence, 4);
    (!tag(b, 16) && solid) || same || gate_connects(n, side)
}

/// `IronBarsBlock.attachsTo`.
fn bars_connect(n: BlockState, solid: bool) -> bool {
    let b = n.block();
    (!tag(b, 16) && solid) || kind(b) == Kind::Bars || tag(b, 1)
}

/// `WallBlock.connectsTo`.
fn wall_connects(n: BlockState, solid: bool, side: Facing) -> bool {
    let b = n.block();
    tag(b, 1) || (!tag(b, 16) && solid) || kind(b) == Kind::Bars || gate_connects(n, side)
}

/// The moving-piston state of a facing (`type` sticky for a sticky piston's own parts).
fn moving_state(facing: Facing, sticky: bool) -> BlockState {
    let s = with(
        Block::MOVING_PISTON.default_state(),
        Property::Facing,
        FACING_NAMES[facing as usize],
    );
    if sticky {
        with(s, Property::Type, "sticky")
    } else {
        s
    }
}

/// One moving block (vanilla's piston block entity at a moving-piston block).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MovingBlock {
    /// Where the block entity is (the moving block's destination).
    pub pos: [i32; 3],
    /// The block that is moving (`movedState`); it is placed at `pos` when the move ends.
    pub pushed: BlockState,
    /// The piston's facing (`direction`).
    pub facing: Facing,
    /// Moving away from the piston.
    pub extending: bool,
    /// The piston's own part: the head going out, or the base of a retracting piston.
    pub source: bool,
    /// Progress `0..=1` after the last tick.
    pub progress: f32,
    /// Progress before the last tick (`progressO`).
    pub last_progress: f32,
    /// Client ticks the finished block has waited (`deathTicks`; it is placed after 5).
    pub hold: u8,
}

impl MovingBlock {
    /// `getMovementDirection`.
    fn moves(&self) -> Facing {
        if self.extending {
            self.facing
        } else {
            opposite(self.facing)
        }
    }

    /// `getExtendedProgress`.
    fn shift(&self, p: f32) -> f32 {
        if self.extending { p - 1.0 } else { 1.0 - p }
    }

    /// `getCollisionRelatedBlockState`: what pushes (a retracting base pushes with its head).
    fn head_state(&self) -> BlockState {
        if !self.extending && self.source && is_piston(self.pushed.block()) {
            let f = facing_of(self.pushed).unwrap_or(self.facing);
            let mut h = with(
                Block::PISTON_HEAD.default_state(),
                Property::Facing,
                FACING_NAMES[f as usize],
            );
            h = with(
                h,
                Property::Short,
                if self.progress > 0.25 {
                    "true"
                } else {
                    "false"
                },
            );
            if self.pushed.block() == Block::STICKY_PISTON {
                h = with(h, Property::Type, "sticky");
            }
            h
        } else {
            self.pushed
        }
    }

    /// `moveByPositionAndProgress(pos, box)`.
    fn place(&self, b: &Aabb) -> Aabb {
        let d = f64::from(self.shift(self.progress));
        let o = offset(self.facing);
        b.offset(
            f64::from(self.pos[0]) + d * f64::from(o[0]),
            f64::from(self.pos[1]) + d * f64::from(o[1]),
            f64::from(self.pos[2]) + d * f64::from(o[2]),
        )
    }
}

/// The context-free collision shape of a state at a block position (`getCollisionShape(level,
/// pos)`), block-local: `None` for the empty shape, `Some(boxes)` in `toAabbs` order.
fn local_boxes(s: BlockState, pos: [i32; 3]) -> Option<Vec<Aabb>> {
    let p = R::phys(s);
    let f = p.flags();
    if f & sf::FULL_CUBE != 0 {
        return Some(vec![Aabb::new(0.0, 0.0, 0.0, 1.0, 1.0, 1.0)]);
    }
    let shape = if f & sf::CONTEXT != 0 {
        // Scaffolding / powder snow with the empty context: the table shape decides.
        s.voxel_shape()
    } else if f & sf::EMPTY != 0 {
        return None;
    } else {
        s.voxel_shape()
    };
    if shape.empty {
        return None;
    }
    let k = if f & sf::OFFSET != 0 {
        model_offset(R::offset(s), pos[0], pos[2])
    } else {
        [0.0; 3]
    };
    Some(
        shape
            .boxes
            .iter()
            .map(|b| {
                if f & sf::OFFSET != 0 {
                    Aabb::new(
                        b.min_x + k[0],
                        b.min_y + k[1],
                        b.min_z + k[2],
                        b.max_x + k[0],
                        b.max_y + k[1],
                        b.max_z + k[2],
                    )
                } else {
                    *b
                }
            })
            .collect(),
    )
}

/// The hull of boxes (`VoxelShape.bounds`).
fn hull(boxes: &[Aabb]) -> Aabb {
    let mut h = boxes[0];
    for b in &boxes[1..] {
        h = union(&h, b);
    }
    h
}

/// World changes in the order the client makes them: `(position, new state)`.
pub type Edits = Vec<([i32; 3], BlockState)>;

/// The moving blocks of a client level in vanilla's ticking order (the level's block-entity
/// ticker list: a block entity replacing a live one at the same position takes over its place),
/// and the player's piston move budget of the current game tick.
///
/// It also holds the shulker box lids that are not at rest (the block entity's animation, see
/// [`Pistons::block_event`]): an opening, open or closing lid stretches its block's shape and an
/// opening one pushes what is in its way, so the level then has "moving blocks" too.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pistons {
    /// Ticker slots; `None`: the slot's block entity was removed (dropped at the next tick).
    slots: Vec<Option<MovingBlock>>,
    /// Shulker box block entities whose lid is not at rest, in the order their events came.
    lids: Vec<Lid>,
    /// Some slot or lid exists: the one field the plain tick reads ([`Pistons::sync`] keeps it
    /// after every change of `slots` / `lids`).
    active: bool,
    delta: [f64; 3],
    delta_time: i64,
    unmodelled: bool,
    /// A piston move took the player into another entity section since the last
    /// [`Pistons::take_player_resectioned`].
    player_resectioned: bool,
}

impl Pistons {
    /// No moving blocks.
    #[must_use]
    pub const fn new() -> Pistons {
        Pistons {
            slots: Vec::new(),
            lids: Vec::new(),
            active: false,
            delta: [0.0; 3],
            delta_time: 0,
            unmodelled: false,
            player_resectioned: false,
        }
    }

    /// `true` when nothing moves and no shulker box lid is out (the plain tick applies).
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        !self.active
    }

    /// Recomputes [`Pistons::active`] after `slots` or `lids` changed.
    #[inline]
    fn sync(&mut self) {
        self.active = !self.slots.is_empty() || !self.lids.is_empty();
    }

    /// The shulker box lids that are not at rest (in the order their first events came).
    pub fn lids(&self) -> impl Iterator<Item = ShulkerLid> + '_ {
        self.lids.iter().map(|l| ShulkerLid {
            pos: l.pos,
            stage: l.anim.stage as u8,
            progress: l.anim.progress,
            last_progress: l.anim.last,
        })
    }

    /// `true` (once: the call clears it) when a block event or moving-block tick since the last
    /// call made the client do something this model does not cover (a shape update of a block
    /// whose `updateShape` may change its state, a vacated-cell order the model cannot predict,
    /// a waterlogged block left behind): the client's world may then hold other states than this
    /// model's until the server's block updates arrive.
    pub fn take_unmodelled(&mut self) -> bool {
        std::mem::take(&mut self.unmodelled)
    }

    /// `true` (once: the call clears it) when a piston move since the last call took the player
    /// into another entity section, even if a later move took it back: the client's section
    /// lists then hold it last (they list their entities in the order they entered them).
    pub fn take_player_resectioned(&mut self) -> bool {
        std::mem::take(&mut self.player_resectioned)
    }

    /// The live moving blocks in ticking order.
    pub fn iter(&self) -> impl Iterator<Item = &MovingBlock> {
        self.slots.iter().flatten()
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

    /// `true` when a shulker box lid's next block-entity tick (this tick's, not run yet) opens
    /// it over `bb`: its `moveCollidedEntities` area meets `bb`, so the lid moves what is in
    /// `bb` (`Entity.move(SHULKER_BOX, ..)`).
    #[must_use]
    pub fn lid_reaches<W: BlockView<State = BlockState>>(&self, world: &W, bb: &Aabb) -> bool {
        self.lids.iter().any(|l| {
            let s = world.block(l.pos[0], l.pos[1], l.pos[2]);
            let mut a = l.anim;
            s.block() == l.block
                && a.tick_modern()
                && facing_of(s).is_some_and(|f| {
                    shulker_lid::lid_push(f, a.last, a.progress, l.pos)
                        .0
                        .intersects(bb)
                })
        })
    }

    /// This tick's shulker box lid pushes of the vehicle the client moves itself (a boat or a
    /// mount the player controls), run before this tick's [`Pistons::tick_blocks`] /
    /// [`Pistons::tick_blocks_among`] (which step the lids for real): in the lids' order, each lid
    /// whose step's swept area meets the vehicle's box (`moveCollidedEntities`) moves it by the
    /// area's size plus 0.01 with `Entity.move(SHULKER_BOX, ..)`: block collisions with the
    /// moving blocks and the lids as far as they have stepped, the entity boxes `colliders`, its
    /// flags, fall check and motion cut. The rider follows at the vehicle's next tick
    /// (`positionRider`). Returns `true` when a lid moved it.
    ///
    /// Vanilla moves the entities one lid finds in `Level.getEntities` order; this moves the
    /// vehicle before the other entities of the same lid (it matters only when they collide with
    /// each other in that move).
    #[cold]
    #[inline(never)]
    pub fn push_own_vehicle<W: BlockView<State = BlockState>>(
        &self,
        world: &W,
        level: &LevelInfo,
        mut vehicle: super::OwnVehicle<'_>,
        colliders: &[Aabb],
    ) -> bool {
        if self.lids.is_empty() {
            return false;
        }
        let border = world.world_border();
        // The lids as they step during this tick's `tickBlockEntities` (their shapes follow).
        let mut c = self.clone();
        let mut moved = false;
        for i in 0..c.lids.len() {
            let l = c.lids[i];
            let s = world.block(l.pos[0], l.pos[1], l.pos[2]);
            if s.block() != l.block {
                c.lids[i].anim = Anim::CLOSED;
                continue;
            }
            if !border.contains_block(l.pos[0], l.pos[2])
                || l.pos[1] < level.min_y
                || l.pos[1] >= level.min_y + level.height
            {
                continue;
            }
            let mut a = l.anim;
            let push = a.tick_modern();
            c.lids[i].anim = a;
            let Some(facing) = facing_of(s).filter(|_| push) else {
                continue;
            };
            let (b, d) = shulker_lid::lid_push(facing, a.last, a.progress, l.pos);
            let (pos, bb) = vehicle.pos_box();
            if !(search_finds(pos, &b) && bb.intersects(&b)) {
                continue;
            }
            let shapes = c.shapes(world, None);
            match &mut vehicle {
                super::OwnVehicle::Boat(v) => {
                    move_boat_by_shulker::<R, W>(v, colliders, world, &shapes, d);
                }
                super::OwnVehicle::Mount(v) => {
                    move_mount_by_shulker::<R, W>(v, colliders, world, &shapes, d);
                }
            }
            moved = true;
        }
        moved
    }

    /// The live moving block at a position.
    #[must_use]
    pub fn at(&self, pos: [i32; 3]) -> Option<&MovingBlock> {
        self.iter().find(|b| b.pos == pos)
    }

    fn index_at(&self, pos: [i32; 3]) -> Option<usize> {
        self.slots
            .iter()
            .position(|b| b.is_some_and(|b| b.pos == pos))
    }

    /// Forgets every moving block and lid (level unload, dimension change).
    pub fn clear(&mut self) {
        self.slots.clear();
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
        self.slots.retain(|b| b.is_some_and(|b| keep(&b)));
        self.sync();
    }

    /// A block at `pos` changed from `old` to `new` in the client level (a server block update):
    /// a moving-piston block replaced by another block loses its block entity, and so does a
    /// shulker box replaced by another block (another colour too: the new one is closed).
    pub fn block_changed(&mut self, pos: [i32; 3], old: BlockState, new: BlockState) {
        if old.block() == Block::MOVING_PISTON
            && new.block() != Block::MOVING_PISTON
            && let Some(i) = self.index_at(pos)
        {
            self.slots[i] = None;
        }
        if !self.lids.is_empty() && old.block() != new.block() {
            self.lids.retain(|l| l.pos != pos);
            self.sync();
        }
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
        self.slots
            .retain(|b| b.is_some_and(|b| !(b.pos[0] >> 4 == cx && b.pos[2] >> 4 == cz)));
        self.lids
            .retain(|b| !(b.pos[0] >> 4 == cx && b.pos[2] >> 4 == cz));
        self.sync();
    }

    /// `ShulkerBoxBlockEntity.triggerEvent(1, count)` of the box `block` at `pos`.
    #[cold]
    #[inline(never)]
    fn lid_event(&mut self, pos: [i32; 3], block: Block, count: u8) {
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
    }

    /// `setBlockEntity` of a new moving block: it takes the ticker slot of a live one at the
    /// same position, else it ticks last.
    fn add(&mut self, b: MovingBlock) {
        match self.index_at(b.pos) {
            Some(i) => self.slots[i] = Some(b),
            None => self.slots.push(Some(b)),
        }
        self.active = true;
    }

    /// `removeBlockEntity`.
    fn remove_at(&mut self, pos: [i32; 3]) {
        if let Some(i) = self.index_at(pos) {
            self.slots[i] = None;
        }
    }

    /// The block-event packet of a piston (`action` 0 extend, 1 retract, 2 retract without
    /// pulling; `data` the facing; the block at `pos` handles it, the packet's block is not
    /// read): runs the client's piston against `world` (build height from `level`) and appends
    /// the world changes to `edits` (apply them in order). `false`: ignored (no piston at `pos`).
    ///
    /// A shulker box at `pos` takes action 1 (its viewer count `data`): 1 starts its lid
    /// opening, 0 closing (`ShulkerBoxBlockEntity.triggerEvent`). The lid's neighbour shape
    /// updates at the start and end of a move (`doNeighborUpdates`) are not run: the box's
    /// faces are full whether its lid is in or out, so they leave every neighbour the server
    /// keeps consistent as it is (oracle case `shape_update_lid_walls`); only a neighbour whose
    /// state the server sent inconsistent would be corrected.
    pub fn block_event<W: BlockView<State = BlockState>>(
        &mut self,
        world: &W,
        level: &LevelInfo,
        pos: [i32; 3],
        action: u8,
        data: u8,
        edits: &mut Edits,
    ) -> bool {
        let inside = pos[1] >= level.min_y && pos[1] < level.min_y + level.height;
        let here = if inside {
            world.block(pos[0], pos[1], pos[2])
        } else {
            BlockState::AIR
        };
        if is_shulker_box(here.block()) {
            if action == 1 {
                self.lid_event(pos, here.block(), data);
                return true;
            }
            return false;
        }
        let start = edits.len();
        let mut ov = Overlay {
            w: world,
            level: *level,
            edits,
            start,
            pistons: self,
        };
        ov.on_event(pos, action, data)
    }

    /// The block-entity half of a client tick without the player (it rides: not pushed here).
    pub fn tick_blocks<W: BlockView<State = BlockState>>(
        &mut self,
        world: &W,
        level: &LevelInfo,
        time: i64,
        edits: &mut Edits,
    ) {
        if !self.is_empty() {
            let mut a = Actors {
                p: None,
                others: &mut [],
                player_rank: 0,
            };
            tick_moving(&mut a, world, level, time, self, edits);
        }
    }

    /// The block-entity half of a client tick (`Level.tickBlockEntities` after the entities):
    /// every moving block advances and pushes the player, whose piston moves collide with
    /// `around`'s entity boxes; finished blocks are placed (appended to `edits`). `time` is the
    /// client level's game time during this tick (it limits the piston movement per game tick).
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
            let level = p.level;
            let mut a = Actors {
                p: Some((p, x, around)),
                others: &mut [],
                player_rank: 0,
            };
            tick_moving(&mut a, world, &level, time, self, edits);
        }
    }

    /// The moving blocks' collision shapes as an entity pushed towards `pushing` sees them, and
    /// the shapes of the shulker boxes in `world` whose lid is out.
    fn shapes<W: BlockView<State = BlockState>>(
        &self,
        world: &W,
        pushing: Option<Facing>,
    ) -> MovingShapes {
        let mut out = MovingShapes::new();
        for m in self.iter() {
            add_shape(&mut out, m, pushing);
        }
        if !self.lids.is_empty() {
            self.add_lids(world, &mut out);
        }
        out
    }

    /// `ShulkerBoxBlock.getShape` of every box whose lid is out: the block entity's box for the
    /// facing of the block now at its position.
    #[cold]
    #[inline(never)]
    fn add_lids<W: BlockView<State = BlockState>>(&self, world: &W, out: &mut MovingShapes) {
        for l in &self.lids {
            let s = world.block(l.pos[0], l.pos[1], l.pos[2]);
            if s.block() != l.block {
                continue;
            }
            let Some(facing) = facing_of(s) else {
                continue;
            };
            let b = shulker_lid::lid_box(l.anim.shape_progress(), facing);
            if let Some(part) = union_shape(std::iter::once(b)) {
                out.push_lid(l.pos, part, l.anim.suffocates());
            }
        }
    }
}

/// A shulker box block (any colour).
fn is_shulker_box(b: Block) -> bool {
    b.name().ends_with("shulker_box")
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
    /// `AnimationStatus` ordinal: 0 closed, 1 opening, 2 opened, 3 closing.
    pub stage: u8,
    /// Progress `0..=1` after the last tick.
    pub progress: f32,
    /// Progress before the last tick.
    pub last_progress: f32,
}

/// `PistonMovingBlockEntity.getCollisionShape` of one block as an entity pushed towards
/// `pushing` sees it.
fn add_shape(out: &mut MovingShapes, m: &MovingBlock, pushing: Option<Facing>) {
    let base_shape = !m.extending && m.source && is_piston(m.pushed.block());
    if m.progress < 1.0 && pushing == Some(m.moves()) {
        // Only the retracting base's extended shape (the moving part is left out).
        if base_shape {
            let s = with(m.pushed, Property::Extended, "true");
            if let Some(boxes) = local_boxes(s, m.pos)
                && let Some(part) = union_shape(boxes.into_iter())
            {
                out.push(m.pos, part);
            }
        }
        return;
    }
    if m.source {
        // The piston's own parts: the vanilla shapes of the dump.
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
            if t.empty {
                return;
            }
            let full = t.sizes == [1, 1, 1] && t.cells == [1];
            out.push(m.pos, if full { Part::Cube } else { Part::Table(t) });
            return;
        }
    }
    let state = if m.source {
        let h = with(
            Block::PISTON_HEAD.default_state(),
            Property::Facing,
            FACING_NAMES[m.facing as usize],
        );
        let short = m.extending != (1.0 - m.progress < 0.25);
        with(h, Property::Short, if short { "true" } else { "false" })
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
    let Some(boxes) = local_boxes(state, m.pos) else {
        return;
    };
    let moved = boxes.into_iter().map(|b| {
        Aabb::new(
            b.min_x + d,
            b.min_y + e,
            b.min_z + g,
            b.max_x + d,
            b.max_y + e,
            b.max_z + g,
        )
    });
    // `Shapes.or(base, moved)`: with a base (not reached: sources come from the dump) the join.
    if let Some(part) = union_shape(moved) {
        out.push(m.pos, part);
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

    #[inline]
    fn build_height(&self) -> (i32, i32) {
        self.w.build_height()
    }
}

/// The world with the changes made since `start` on top, recording changes and keeping the
/// moving blocks in step with the client level's rules.
struct Overlay<'a, W> {
    w: &'a W,
    level: LevelInfo,
    edits: &'a mut Edits,
    start: usize,
    pistons: &'a mut Pistons,
}

impl<W: BlockView<State = BlockState>> Overlay<'_, W> {
    /// `Level.isInValidBounds`.
    fn valid(&self, p: [i32; 3]) -> bool {
        p[1] >= self.level.min_y
            && p[1] < self.level.min_y + self.level.height
            && (-30_000_000..30_000_000).contains(&p[0])
            && (-30_000_000..30_000_000).contains(&p[2])
    }

    fn get(&self, p: [i32; 3]) -> BlockState {
        if p[1] < self.level.min_y || p[1] >= self.level.min_y + self.level.height {
            return BlockState::AIR;
        }
        let v = Layered {
            w: self.w,
            edits: &self.edits[self.start..],
        };
        v.block(p[0], p[1], p[2])
    }

    /// The client level's `setBlock(p, s, flags, depth)`: unless flag 16 is set, the neighbours'
    /// shape updates follow (`neighborChanged` does nothing on the client).
    fn set(&mut self, p: [i32; 3], s: BlockState, flags: u32, depth: u32) {
        if !self.valid(p) || !self.w.is_chunk_loaded(p[0] >> 4, p[2] >> 4) {
            return;
        }
        let old = self.get(p);
        if old == s {
            return;
        }
        if old.block() != s.block() && old.block() == Block::MOVING_PISTON {
            // `LevelChunk.setBlockState`: a changed block loses its block entity.
            self.pistons.remove_at(p);
        }
        if !self.pistons.lids.is_empty() && old.block() != s.block() {
            // A shulker box destroyed or replaced: its lid goes with its block entity.
            self.pistons.lids.retain(|l| l.pos != p);
            self.pistons.sync();
        }
        self.edits.push((p, s));
        if flags & 16 == 0 && depth > 0 {
            // `updateIndirectNeighbourShapes` acts only for redstone wire.
            if old.block() == Block::REDSTONE_WIRE || s.block() == Block::REDSTONE_WIRE {
                self.pistons.unmodelled = true;
            }
            self.update_neighbours(p, s, flags & !33, depth - 1);
        }
    }

    /// `BlockState.updateNeighbourShapes`: every neighbour of `p` (in `UPDATE_SHAPE_ORDER`)
    /// recomputes its state for `s` (`Block.updateOrDestroy`: an air result is dropped on the
    /// client).
    fn update_neighbours(&mut self, p: [i32; 3], s: BlockState, flags: u32, depth: u32) {
        for d in UPDATE_SHAPE_ORDER {
            let q = step(p, d, 1);
            let n = self.get(q);
            if flags & 128 != 0 && n.block() == Block::REDSTONE_WIRE {
                continue;
            }
            let new = match self.shape_update(n, opposite(d), s, q, p) {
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

    /// `Block.updateFromNeighbourShapes(s, p)`: `s` recomputed against its six neighbours.
    fn neighbour_shapes(&mut self, s: BlockState, p: [i32; 3]) -> BlockState {
        let mut out = s;
        for d in UPDATE_SHAPE_ORDER {
            let q = step(p, d, 1);
            let n = self.get(q);
            out = match self.shape_update(out, d, n, p, q) {
                Ok(v) => v,
                Err(v) => {
                    self.pistons.unmodelled = true;
                    v
                }
            };
        }
        out
    }

    /// `state.updateShape(.., direction, neighbourState)` of `state` at `pos` whose neighbour in
    /// direction `dir` (at `npos`) is `n`: `Ok` with the new state where the model knows the
    /// block's rule, `Err(state)` (unchanged) where it does not. An air result is real for
    /// `updateFromNeighbourShapes` (a finished move places it) and dropped by neighbour updates.
    fn shape_update(
        &self,
        s: BlockState,
        dir: Facing,
        n: BlockState,
        pos: [i32; 3],
        npos: [i32; 3],
    ) -> Result<BlockState, BlockState> {
        let horizontal = dir >= 2;
        match kind(s.block()) {
            Kind::Inert => Ok(s),
            Kind::Other => Err(s),
            Kind::Fence if horizontal => {
                let solid = self.side_solid(npos, n, opposite(dir));
                let c = fence_connects(s.block(), n, solid, opposite(dir));
                Ok(with(s, side_property(dir), bool_str(c)))
            }
            Kind::Bars if horizontal => {
                let solid = self.side_solid(npos, n, opposite(dir));
                Ok(with(
                    s,
                    side_property(dir),
                    bool_str(bars_connect(n, solid)),
                ))
            }
            Kind::Gate => {
                let f = facing_of(s).ok_or(s)?;
                if axis(clockwise(f)) != axis(dir) {
                    return Ok(s);
                }
                let w =
                    is_wall(n.block()) || is_wall(self.get(step(pos, opposite(dir), 1)).block());
                Ok(with(s, Property::InWall, bool_str(w)))
            }
            Kind::Snowy if dir == 1 => Ok(with(s, Property::Snowy, bool_str(tag(n.block(), 32)))),
            Kind::Stairs if horizontal => Ok(with(s, Property::Shape, self.stair_shape(s, pos))),
            Kind::Carpet => Ok(if self.get(step(pos, 0, 1)).is_air() {
                BlockState::AIR
            } else {
                s
            }),
            Kind::DeadCoral if dir == 0 => {
                let below = step(pos, 0, 1);
                Ok(if self.side_solid(below, self.get(below), 1) {
                    s
                } else {
                    BlockState::AIR
                })
            }
            Kind::DeadWallFan => {
                let f = facing_of(s).ok_or(s)?;
                if opposite(dir) != f {
                    return Ok(s);
                }
                let behind = step(pos, opposite(f), 1);
                Ok(if self.side_solid(behind, self.get(behind), f) {
                    s
                } else {
                    BlockState::AIR
                })
            }
            Kind::Mushroom => Ok(if n.block() == s.block() {
                // `HugeMushroomBlock.PROPERTY_BY_DIRECTION`: all six faces (up and down too).
                with(s, face_property(dir), "false")
            } else {
                s
            }),
            Kind::Chest => Ok(chest_update(s, dir, n)),
            Kind::ChorusPlant => {
                if !self.chorus_can_stay(pos) {
                    // Only a scheduled tick (nothing on the client).
                    return Ok(s);
                }
                let b = n.block();
                let c = b == Block::CHORUS_PLANT
                    || b == Block::CHORUS_FLOWER
                    || (dir == 0 && b == Block::END_STONE);
                Ok(with(s, face_property(dir), bool_str(c)))
            }
            Kind::Wall if dir != 0 => {
                let mut c = [false; 4];
                for (k, p) in WALL_SIDES.iter().enumerate() {
                    c[k] = s.get(*p) != Some("none");
                }
                let above = if dir == 1 {
                    (npos, n)
                } else {
                    let k = WALL_SIDES
                        .iter()
                        .position(|w| *w == side_property(dir))
                        .expect("horizontal");
                    let solid = self.side_solid(npos, n, opposite(dir));
                    c[k] = wall_connects(n, solid, opposite(dir));
                    let up = step(pos, 1, 1);
                    (up, self.get(up))
                };
                Ok(self.wall_state(s, above.0, above.1, c))
            }
            _ => Ok(s),
        }
    }

    /// `ChorusPlantBlock.canSurvive` at `pos` (`SUPPORTS_CHORUS_PLANT` is end stone alone on
    /// 26.1 – 26.4).
    fn chorus_can_stay(&self, pos: [i32; 3]) -> bool {
        let below = self.get(step(pos, 0, 1));
        let vertical = !self.get(step(pos, 1, 1)).is_air() && !below.is_air();
        for d in [2, 3, 4, 5] {
            let q = step(pos, d, 1);
            if self.get(q).block() == Block::CHORUS_PLANT {
                if vertical {
                    return false;
                }
                let b = self.get(step(q, 0, 1)).block();
                if b == Block::CHORUS_PLANT || b == Block::END_STONE {
                    return true;
                }
            }
        }
        let b = below.block();
        b == Block::CHORUS_PLANT || b == Block::END_STONE
    }

    /// The collision shape of the moving block at `p` (none without a live block entity).
    fn moving_part(&self, p: [i32; 3]) -> Option<Part> {
        let m = self.pistons.at(p)?;
        let mut out = MovingShapes::new();
        add_shape(&mut out, m, None);
        out.at(p).next().cloned()
    }

    /// `isFaceSturdy(level, p, face)` of the state `s` at `p`: the block's support shape covers
    /// the whole face (a moving block's current shape; for the up and down faces the collision
    /// shape stands for the support shape).
    fn side_solid(&self, p: [i32; 3], s: BlockState, face: Facing) -> bool {
        if s.block() == Block::MOVING_PISTON {
            return self.moving_part(p).is_some_and(|part| {
                super::face_covers(&super::part_view(&part), face, [0.0, 0.0, 1.0, 1.0], true)
            });
        }
        let ph = R::phys(s);
        match face {
            2 => ph.flags() & sf::STURDY_NORTH != 0,
            5 => ph.flags() & (sf::STURDY_NORTH << 1) != 0,
            3 => ph.flags() & (sf::STURDY_NORTH << 2) != 0,
            4 => ph.flags() & (sf::STURDY_NORTH << 3) != 0,
            _ => {
                if ph.flags() & sf::FULL_CUBE != 0 {
                    return true;
                }
                if ph.flags() & sf::EMPTY != 0 && ph.flags() & sf::CONTEXT == 0 {
                    return false;
                }
                let r = s.voxel_shape();
                !r.empty
                    && super::face_covers(&super::table_view(r), face, [0.0, 0.0, 1.0, 1.0], true)
            }
        }
    }

    /// Whether the down face of the collision shape of `s` at `p` covers the footprint
    /// `[x0, z0, x1, z1]` (`WallBlock.isCovered`).
    fn down_face_covers(&self, p: [i32; 3], s: BlockState, rect: [f64; 4]) -> bool {
        if s.block() == Block::MOVING_PISTON {
            return self
                .moving_part(p)
                .is_some_and(|part| super::face_covers(&super::part_view(&part), 0, rect, false));
        }
        let ph = R::phys(s);
        if ph.flags() & sf::FULL_CUBE != 0 {
            return true;
        }
        if ph.flags() & sf::EMPTY != 0 && ph.flags() & sf::CONTEXT == 0 {
            return false;
        }
        let r = s.voxel_shape();
        !r.empty && super::face_covers(&super::table_view(r), 0, rect, false)
    }

    /// `WallBlock.updateShape(level, state, topPos, topNeighbour, n, e, s, w)`.
    fn wall_state(
        &self,
        s: BlockState,
        above_pos: [i32; 3],
        above: BlockState,
        c: [bool; 4],
    ) -> BlockState {
        let mut out = s;
        let mut tall = [false; 4];
        for k in 0..4 {
            let value = if c[k] {
                tall[k] = self.down_face_covers(
                    above_pos,
                    above,
                    super::sixteenths(super::TALL_SIDES[k]),
                );
                if tall[k] { "tall" } else { "low" }
            } else {
                "none"
            };
            out = with(out, WALL_SIDES[k], value);
        }
        let up = if is_wall(above.block()) && above.get(Property::Up) == Some("true") {
            true
        } else {
            let [n, e, so, w] = c.map(|x| !x);
            if (n && so && w && e) || n != so || w != e {
                true
            } else if (tall[0] && tall[2]) || (tall[1] && tall[3]) {
                false
            } else {
                tag(above.block(), 8)
                    || self.down_face_covers(above_pos, above, super::sixteenths(super::TALL_POST))
            }
        };
        with(out, Property::Up, bool_str(up))
    }

    /// `StairBlock.getStairsShape`.
    fn stair_shape(&self, s: BlockState, pos: [i32; 3]) -> &'static str {
        let half = s.get(Property::Half);
        let Some(f) = facing_of(s) else {
            return "straight";
        };
        let different = |d: Facing| {
            let o = self.get(step(pos, d, 1));
            !is_stairs(o) || facing_of(o) != Some(f) || o.get(Property::Half) != half
        };
        let front = self.get(step(pos, f, 1));
        if is_stairs(front)
            && front.get(Property::Half) == half
            && let Some(d2) = facing_of(front)
            && axis(d2) != axis(f)
            && different(opposite(d2))
        {
            return if d2 == counter_clockwise(f) {
                "outer_left"
            } else {
                "outer_right"
            };
        }
        let back = self.get(step(pos, opposite(f), 1));
        if is_stairs(back)
            && back.get(Property::Half) == half
            && let Some(d3) = facing_of(back)
            && axis(d3) != axis(f)
            && different(d3)
        {
            return if d3 == counter_clockwise(f) {
                "inner_left"
            } else {
                "inner_right"
            };
        }
        "straight"
    }

    /// `Level.removeBlock(p, false)`: the fluid's block (air here) with flags 3.
    fn remove(&mut self, p: [i32; 3]) {
        let s = self.get(p);
        if R::phys(s).fluid() != 0 {
            // A waterlogged block or a fluid leaves its fluid: not modelled.
            self.pistons.unmodelled = true;
        }
        self.set(p, BlockState::AIR, 3, MAX_DEPTH);
    }

    /// `level.setBlockEntity(new PistonMovingBlockEntity(..))` at a moving-piston block.
    fn add_moving(
        &mut self,
        pos: [i32; 3],
        pushed: BlockState,
        facing: Facing,
        extending: bool,
        source: bool,
    ) {
        if !self.valid(pos) || self.get(pos).block() != Block::MOVING_PISTON {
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
        });
    }

    /// `PistonMovingBlockEntity.finalTick` on the client (it always runs there): a source
    /// leaves air, a moved block its neighbour-updated state.
    fn finish(&mut self, pos: [i32; 3]) {
        let Some(i) = self.pistons.index_at(pos) else {
            return;
        };
        let Some(b) = self.pistons.slots[i] else {
            return;
        };
        self.pistons.slots[i] = None;
        if self.get(b.pos).block() == Block::MOVING_PISTON {
            let s = if b.source {
                BlockState::AIR
            } else {
                self.neighbour_shapes(b.pushed, b.pos)
            };
            self.set(b.pos, s, 3, MAX_DEPTH);
        }
    }

    /// `PistonBaseBlock.triggerEvent` on the client.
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
                self.set(pos, with(state, Property::Extended, "true"), 67, MAX_DEPTH);
            }
            1 | 2 => {
                if self.pistons.index_at(step(pos, facing, 1)).is_some() {
                    self.finish(step(pos, facing, 1));
                }
                let moving = moving_state(facing, sticky);
                self.set(pos, moving, 276, MAX_DEPTH);
                let base = with(
                    state.block().default_state(),
                    Property::Facing,
                    FACING_NAMES[(data & 7) as usize % 6],
                );
                self.add_moving(pos, base, facing, false, true);
                self.update_neighbours(pos, moving, 2, MAX_DEPTH);
                if sticky {
                    let p2 = step(pos, facing, 2);
                    let b = self.get(p2);
                    let mut piece = false;
                    if b.block() == Block::MOVING_PISTON
                        && let Some(i) = self.pistons.index_at(p2)
                        && let Some(m) = self.pistons.slots[i]
                        && m.facing == facing
                        && m.extending
                    {
                        self.finish(p2);
                        piece = true;
                    }
                    if !piece {
                        if action != 1
                            || b.is_air()
                            || !self.pushable(b, p2, opposite(facing), false, facing)
                            || (reaction(b.block()) != Reaction::Normal && !is_piston(b.block()))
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

    /// `PistonBaseBlock.isPushable`.
    fn pushable(
        &self,
        b: BlockState,
        p: [i32; 3],
        dir: Facing,
        can_break: bool,
        piston: Facing,
    ) -> bool {
        let max_y = self.level.min_y + self.level.height - 1;
        if p[1] < self.level.min_y
            || p[1] > max_y
            || !self.w.world_border().contains_block(p[0], p[2])
        {
            return false;
        }
        if b.is_air() {
            return true;
        }
        let blk = b.block();
        if blk == Block::OBSIDIAN
            || blk == Block::CRYING_OBSIDIAN
            || blk == Block::RESPAWN_ANCHOR
            || blk == Block::REINFORCED_DEEPSLATE
        {
            return false;
        }
        if (dir == 0 && p[1] == self.level.min_y) || (dir == 1 && p[1] == max_y) {
            return false;
        }
        if is_piston(blk) {
            if b.get(Property::Extended) == Some("true") {
                return false;
            }
        } else {
            if unbreakable(blk) {
                return false;
            }
            match reaction(blk) {
                Reaction::Block => return false,
                Reaction::Destroy => return can_break,
                Reaction::PushOnly => return dir == piston,
                Reaction::Normal | Reaction::Ignore => {}
            }
        }
        !has_block_entity(blk)
    }

    /// `PistonBaseBlock.moveBlocks`.
    fn move_blocks(&mut self, pos: [i32; 3], facing: Facing, extend: bool, sticky: bool) -> bool {
        let arm = step(pos, facing, 1);
        if !extend && self.get(arm).block() == Block::PISTON_HEAD {
            self.set(arm, BlockState::AIR, 276, MAX_DEPTH);
        }
        let mut h = Resolver::new(pos, facing, extend);
        if !h.resolve(self) {
            return false;
        }
        let states: Vec<BlockState> = h.push.iter().map(|&m| self.get(m)).collect();
        // `deleteAfterMove`: the pushed blocks' old positions not refilled, with their states.
        let mut vacated: Vec<([i32; 3], BlockState)> =
            h.push.iter().copied().zip(states.iter().copied()).collect();
        let dir = if extend { facing } else { opposite(facing) };
        for &b in h.destroy.iter().rev() {
            self.set(b, BlockState::AIR, 18, MAX_DEPTH);
        }
        for (k, &m) in h.push.iter().enumerate().rev() {
            let dst = step(m, dir, 1);
            vacated.retain(|v| v.0 != dst);
            self.set(dst, moving_state(facing, false), 324, MAX_DEPTH);
            self.add_moving(dst, states[k], facing, extend, false);
        }
        if extend {
            vacated.retain(|v| v.0 != arm);
            self.set(arm, moving_state(facing, sticky), 324, MAX_DEPTH);
            let mut head = with(
                Block::PISTON_HEAD.default_state(),
                Property::Facing,
                FACING_NAMES[facing as usize],
            );
            if sticky {
                head = with(head, Property::Type, "sticky");
            }
            self.add_moving(arm, head, facing, true, true);
        }
        // Vanilla keeps the vacated cells in a `HashMap<BlockPos, BlockState>` and walks it in
        // its iteration order: first all become air (no updates), then each one's neighbours.
        let order = hash_map_order(&h.push, &vacated).unwrap_or_else(|| {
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
            self.update_neighbours(vacated[k].0, BlockState::AIR, 2, MAX_DEPTH);
        }
        for &b in &h.destroy {
            if self.get(b).block() == Block::REDSTONE_WIRE {
                self.pistons.unmodelled = true;
            }
        }
        true
    }
}

/// `PistonStructureResolver`.
struct Resolver {
    from: [i32; 3],
    start: [i32; 3],
    motion: Facing,
    piston: Facing,
    extend: bool,
    push: Vec<[i32; 3]>,
    destroy: Vec<[i32; 3]>,
}

impl Resolver {
    fn new(pos: [i32; 3], facing: Facing, extend: bool) -> Resolver {
        let (motion, start) = if extend {
            (facing, step(pos, facing, 1))
        } else {
            (opposite(facing), step(pos, facing, 2))
        };
        Resolver {
            from: pos,
            start,
            motion,
            piston: facing,
            extend,
            push: Vec::new(),
            destroy: Vec::new(),
        }
    }

    fn resolve<W: BlockView<State = BlockState>>(&mut self, ov: &Overlay<'_, W>) -> bool {
        self.push.clear();
        self.destroy.clear();
        let b = ov.get(self.start);
        if !ov.pushable(b, self.start, self.motion, false, self.piston) {
            if self.extend && reaction(b.block()) == Reaction::Destroy {
                self.destroy.push(self.start);
                return true;
            }
            return false;
        }
        if !self.line(ov, self.start, self.motion) {
            return false;
        }
        let mut i = 0;
        while i < self.push.len() {
            let p = self.push[i];
            if is_sticky_block(ov.get(p).block()) && !self.branches(ov, p) {
                return false;
            }
            i += 1;
        }
        true
    }

    /// `addBlockLine`.
    fn line<W: BlockView<State = BlockState>>(
        &mut self,
        ov: &Overlay<'_, W>,
        start: [i32; 3],
        dir: Facing,
    ) -> bool {
        let mut b = ov.get(start);
        if b.is_air()
            || !ov.pushable(b, start, self.motion, false, dir)
            || start == self.from
            || self.push.contains(&start)
        {
            return true;
        }
        let back = opposite(self.motion);
        let mut count = 1usize;
        if count + self.push.len() > PUSH_LIMIT {
            return false;
        }
        while is_sticky_block(b.block()) {
            let bp = step(start, back, count as i32);
            let prev = b.block();
            b = ov.get(bp);
            if b.is_air()
                || !stuck(prev, b.block())
                || !ov.pushable(b, bp, self.motion, false, back)
                || bp == self.from
            {
                break;
            }
            count += 1;
            if count + self.push.len() > PUSH_LIMIT {
                return false;
            }
        }
        let mut added = 0usize;
        for k in (0..count).rev() {
            self.push.push(step(start, back, k as i32));
            added += 1;
        }
        let mut i = 1;
        loop {
            let bp = step(start, self.motion, i);
            if let Some(c) = self.push.iter().position(|&p| p == bp) {
                self.reorder(added, c);
                for j in 0..=c + added {
                    let p = self.push[j];
                    if is_sticky_block(ov.get(p).block()) && !self.branches(ov, p) {
                        return false;
                    }
                }
                return true;
            }
            let b = ov.get(bp);
            if b.is_air() {
                return true;
            }
            if !ov.pushable(b, bp, self.motion, true, self.motion) || bp == self.from {
                return false;
            }
            if reaction(b.block()) == Reaction::Destroy {
                self.destroy.push(bp);
                return true;
            }
            if self.push.len() >= PUSH_LIMIT {
                return false;
            }
            self.push.push(bp);
            added += 1;
            i += 1;
        }
    }

    /// `reorderListAtCollision`.
    fn reorder(&mut self, added: usize, at: usize) {
        let n = self.push.len();
        let mut v = Vec::with_capacity(n);
        v.extend_from_slice(&self.push[..at]);
        v.extend_from_slice(&self.push[n - added..]);
        v.extend_from_slice(&self.push[at..n - added]);
        self.push = v;
    }

    /// `addBranchingBlocks`.
    fn branches<W: BlockView<State = BlockState>>(
        &mut self,
        ov: &Overlay<'_, W>,
        pos: [i32; 3],
    ) -> bool {
        let s = ov.get(pos).block();
        for d in 0..6 {
            if axis(d) != axis(self.motion) {
                let q = step(pos, d, 1);
                if stuck(ov.get(q).block(), s) && !self.line(ov, q, d) {
                    return false;
                }
            }
        }
        true
    }
}

/// One client tick with moving blocks: the player's tick (its collisions see the moving blocks'
/// shapes), then every moving block ticks in order and pushes the player; blocks that finish are
/// placed (appended to `edits`). `time` is the client level's game time during this tick.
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
    send_after_pistons(p, out);
}

/// The movement packets of a tick run with [`tick_player_among_pistons`], where the rule set sends
/// them after the level's entities and block entities ticked (26.3:
/// `Minecraft.tick` -> `LocalPlayer.sendChanges`): call it after
/// [`Pistons::tick_after_entities`] (or `tick_after_entities_among`). Earlier rule sets sent them
/// in the player's tick: then it does nothing.
pub fn send_after_pistons(p: &mut PlayerState, out: &mut Packets) {
    if R::SEND_AFTER_ENTITIES {
        super::super::player::send_changes::<R>(p, out);
    }
}

/// The player's half of [`tick_with_pistons`]: its tick with the moving blocks' shapes. Vanilla
/// ticks every other entity after it and the moving blocks last: run those, then
/// [`Pistons::tick_after_entities`], then [`send_after_pistons`] (the packets, for a rule set
/// that sends them after the level ticked).
pub fn tick_player_among_pistons<W: BlockView<State = BlockState>>(
    p: &mut PlayerState,
    x: &mut PlayerExt,
    around: &Surroundings<'_>,
    input: &TickInput,
    world: &W,
    pistons: &Pistons,
    out: &mut Packets,
) {
    let shapes = pistons.shapes(world, None);
    tick_among_moving::<R, W>(p, x, around, input, world, &shapes, out);
}

/// Another entity of the client level as the moving blocks see it
/// ([`Pistons::tick_after_entities_among`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PistonEntity {
    /// Its box (updated by the pushes: `local` moved to the new position).
    pub bb: Aabb,
    /// Its position (`position()`).
    pub pos: [f64; 3],
    /// Its box relative to its position (`makeBoundingBox(position)` is `local` moved there:
    /// `(-w, 0, -w, w, h, w)` with `w` half the width as a float, for most entities).
    pub local: Aabb,
    /// `Shulker.setPos`: a shulker that rides nothing snaps to the centre of its block
    /// (`floor(x) + 0.5`, `floor(y + 0.5)`, `floor(z) + 0.5`).
    pub snaps: bool,
    /// `onGround()` on the client (a honey block drags only what stands on it; a vertical piston
    /// move sets it).
    pub on_ground: bool,
    /// `getOnPos`-style supporting block (`mainSupportingBlockPos`), if known: a honey block
    /// drags what it supports.
    pub supported_by: Option<[i32; 3]>,
    /// `maxUpStep()`.
    pub step_height: f32,
    /// `getPistonPushReaction` is not `IGNORE` and it is not a spectator: pistons move it.
    pub moved: bool,
    /// `getPistonPushReaction` is `NORMAL` (a honey block drags only those).
    pub normal: bool,
    /// `canBeCollidedWith` (boats, minecarts, live shulkers): every entity's moves stop at it.
    pub collidable: bool,
    /// `isPushable` (live, non-climbing living entities, boats, minecarts).
    pub pushable: bool,
    /// Its moves stop at pushable entities too (`AbstractBoat.canVehicleCollide`: boats,
    /// minecarts).
    pub hits_pushable: bool,
    /// The state its piston moves carry from tick to tick.
    pub carry: PistonCarry,
    /// Set when a piston move took it into another entity section (even if a later move took it
    /// back): its section then lists it last. The caller clears it.
    pub resectioned: bool,
}

/// What the moving blocks read of an entity type (a fresh client instance of it; the oracle's
/// `piston_entities` dump): for building [`PistonEntity`]s.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EntityFacts {
    /// `maxUpStep()` (the step height attribute of living entities; 0 for most others).
    pub step_height: f32,
    /// Push reaction `IGNORE` (area effect clouds, displays, interactions, markers, ...; an
    /// armor stand that is a marker too, which the instance does not show).
    pub ignored: bool,
    /// `isPushable()` of the instance (living entities: also not on a climbable; boats,
    /// minecarts).
    pub pushable: bool,
    /// `canBeCollidedWith` (boats, rafts, shulkers while alive).
    pub collidable: bool,
    /// Attached to a block (item frames, paintings, leash knots): its `move` does nothing on the
    /// client, so pistons do not move its copy.
    pub attached: bool,
    /// A living entity.
    pub living: bool,
}

/// The piston facts of an entity type by registry name (`None`: no client instance, e.g. the
/// player, whose facts are the player's own).
#[must_use]
pub fn entity_facts(name: &str) -> Option<EntityFacts> {
    let i = ENTITIES.binary_search_by(|e| e.0.cmp(name)).ok()?;
    let (_, step_height, b) = ENTITIES[i];
    Some(EntityFacts {
        step_height,
        ignored: b & 1 != 0,
        pushable: b & 2 != 0,
        collidable: b & 4 != 0,
        attached: b & 8 != 0,
        living: b & 16 != 0,
    })
}

/// The entity section of a position (`SectionPos.of(blockPosition())`).
fn section_of(p: [f64; 3]) -> [i32; 3] {
    let f = |v: f64| crate::math::floor(v) >> 4;
    [f(p[0]), f(p[1]), f(p[2])]
}

/// The player's place among the others ([`Pistons::tick_after_entities_among`]): how many of
/// them come before it in `Level.getEntities` order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlayerPlace {
    /// The number of others before the player.
    pub rank: usize,
}

/// What an entity's piston moves carry over: the per-game-tick budget (`pistonDeltas`,
/// `pistonDeltasGameTime`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PistonCarry {
    delta: [f64; 3],
    delta_time: i64,
}

/// The entities a moving block can push: the player (absent while it rides) and the others.
struct Actors<'a, 'b, 'c> {
    p: Option<PlayerRef<'a, 'b>>,
    others: &'c mut [PistonEntity],
    player_rank: usize,
}

/// One of [`Actors`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Actor {
    Player,
    Other(usize),
}

impl Actors<'_, '_, '_> {
    /// Every actor in `getEntities` order.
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

    fn pos(&self, a: Actor) -> [f64; 3] {
        match a {
            Actor::Player => self.p.as_ref().expect("player").0.pos,
            Actor::Other(k) => self.others[k].pos,
        }
    }
}

impl Pistons {
    /// [`Pistons::tick_after_entities`] with the other entities of the client level, which the
    /// moving blocks move too (vanilla moves their client copies: `Entity.move` with the piston
    /// move type, their own step height, collisions and per-game-tick budget). `others` is in
    /// `Level.getEntities` order (entity sections, then the order entities entered them);
    /// `player` is the player's place in it. Their boxes, positions and ground state are
    /// updated in place. The player's piston moves collide with `around`'s entity boxes
    /// (entities not in `others`) and the collidable `others` as they are at that moment.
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
            let level = p.level;
            let mut a = Actors {
                p: Some((p, x, around)),
                others,
                player_rank: player.rank,
            };
            tick_moving(&mut a, world, &level, time, self, edits);
        }
    }

    /// [`Pistons::tick_blocks`] with the other entities of the client level, which the moving
    /// blocks push as in [`Pistons::tick_after_entities_among`]; the player (riding) is not
    /// pushed.
    pub fn tick_blocks_among<W: BlockView<State = BlockState>>(
        &mut self,
        world: &W,
        level: &LevelInfo,
        others: &mut [PistonEntity],
        time: i64,
        edits: &mut Edits,
    ) {
        if !self.is_empty() {
            let mut a = Actors {
                p: None,
                others,
                player_rank: 0,
            };
            tick_moving(&mut a, world, level, time, self, edits);
        }
    }
}

type PlayerRef<'a, 'b> = (&'a mut PlayerState, &'a mut PlayerExt, &'a Surroundings<'b>);

/// The block-entity half of the tick.
fn tick_moving<W: BlockView<State = BlockState>>(
    actors: &mut Actors<'_, '_, '_>,
    world: &W,
    level: &LevelInfo,
    time: i64,
    pistons: &mut Pistons,
    edits: &mut Edits,
) {
    if !pistons.lids.is_empty() {
        tick_lids(actors, world, level, time, pistons);
    }
    let border = world.world_border();
    let start = edits.len();
    // Removed slots are dropped as the ticker list is walked (`Level.tickBlockEntities`).
    pistons.slots.retain(Option::is_some);
    pistons.sync();
    let mut i = 0;
    while i < pistons.slots.len() {
        let Some(b) = pistons.slots[i] else {
            i += 1;
            continue;
        };
        i += 1;
        // `LevelChunk.isTicking` (inside the border) and a moving-piston block at the position.
        let here = Layered {
            w: world,
            edits: &edits[start..],
        };
        if !border.contains_block(b.pos[0], b.pos[2])
            || b.pos[1] < level.min_y
            || b.pos[1] >= level.min_y + level.height
            || here.block(b.pos[0], b.pos[1], b.pos[2]).block() != Block::MOVING_PISTON
        {
            continue;
        }
        let Some(m) = pistons.slots[i - 1].as_mut() else {
            continue;
        };
        m.last_progress = m.progress;
        if m.last_progress >= 1.0 {
            if m.hold < CLIENT_HOLD {
                m.hold += 1;
                continue;
            }
            let m = *m;
            pistons.slots[i - 1] = None;
            let mut ov = Overlay {
                w: world,
                level: *level,
                edits,
                start,
                pistons,
            };
            if ov.get(m.pos).block() == Block::MOVING_PISTON {
                let s = ov.neighbour_shapes(m.pushed, m.pos);
                if s.is_air() {
                    // Placed without updates; the break that follows is server-only.
                    ov.set(m.pos, m.pushed, 340, MAX_DEPTH);
                } else {
                    let s = if s.get(Property::Waterlogged) == Some("true") {
                        with(s, Property::Waterlogged, "false")
                    } else {
                        s
                    };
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
                let mut cx = PushCx {
                    a: actors,
                    world: &view,
                    level: *level,
                    time,
                    pistons,
                };
                cx.push(&m, f);
                cx.honey(&m, f);
            }
            if let Some(m) = pistons.slots[i - 1].as_mut() {
                m.progress = f;
                if m.progress >= 1.0 {
                    m.progress = 1.0;
                }
            }
        }
    }
}

/// The shulker box lids' block-entity ticks (before the moving blocks': a box that arrived with
/// its chunk was in the ticking list before any piston moved; a box placed after a moving block
/// started is not ordered this way).
#[cold]
#[inline(never)]
fn tick_lids<W: BlockView<State = BlockState>>(
    actors: &mut Actors<'_, '_, '_>,
    world: &W,
    level: &LevelInfo,
    time: i64,
    pistons: &mut Pistons,
) {
    let border = world.world_border();
    let pushes = actors.p.is_some() || !actors.others.is_empty();
    let view = Layered {
        w: world,
        edits: &[],
    };
    let mut i = 0;
    while i < pistons.lids.len() {
        let l = pistons.lids[i];
        i += 1;
        let s = view.block(l.pos[0], l.pos[1], l.pos[2]);
        if s.block() != l.block {
            // The block was replaced: its block entity is gone (a new one is closed).
            pistons.lids[i - 1].anim = Anim::CLOSED;
            continue;
        }
        // `LevelChunk.isTicking`: inside the border and the build height.
        if !border.contains_block(l.pos[0], l.pos[2])
            || l.pos[1] < level.min_y
            || l.pos[1] >= level.min_y + level.height
        {
            continue;
        }
        let mut a = l.anim;
        let push = a.tick_modern();
        pistons.lids[i - 1].anim = a;
        if push
            && pushes
            && let Some(facing) = facing_of(s)
        {
            let mut cx = PushCx {
                a: actors,
                world: &view,
                level: *level,
                time,
                pistons,
            };
            cx.lid_push(l.pos, facing, a.last, a.progress);
        }
    }
    pistons.lids.retain(|l| !l.anim.at_rest());
    pistons.sync();
}

/// The entities while a moving block pushes them.
struct PushCx<'a, 'b, 'c, 'd, W> {
    a: &'a mut Actors<'b, 'c, 'd>,
    world: &'a W,
    level: LevelInfo,
    time: i64,
    pistons: &'a mut Pistons,
}

impl<W: BlockView<State = BlockState>> PushCx<'_, '_, '_, '_, W> {
    /// Pistons move this actor and a search finds it (`Level.getEntities(null, q)`: no
    /// spectators, the sections of `q`, a strict box overlap).
    fn found(&self, a: Actor, q: &Aabb) -> bool {
        let movable = match a {
            Actor::Player => !self.a.p.as_ref().expect("player").0.spectator,
            Actor::Other(k) => self.a.others[k].moved,
        };
        movable && search_finds(self.a.pos(a), q) && self.a.bb(a).intersects(q)
    }

    /// `moveCollidedEntities(level, pos, f, self)`: the entities in the swept area (listed
    /// first, then moved one by one with their boxes as they are then).
    fn push(&mut self, m: &MovingBlock, f: f32) {
        let dir = m.moves();
        let d = f64::from(f - m.progress);
        let Some(boxes) = local_boxes(m.head_state(), m.pos) else {
            return;
        };
        let bx = m.place(&hull(&boxes));
        let query = union(&stretch(&bx, dir, d), &bx);
        let list: Vec<Actor> = self.a.order().filter(|&a| self.found(a, &query)).collect();
        let slime = m.pushed.block() == Block::SLIME_BLOCK;
        for a in list {
            if slime && a == Actor::Player {
                // Other entities get the velocity too, which their client copies never use.
                let k = axis_index(dir);
                self.a.p.as_mut().expect("player").0.vel[k] = f64::from(offset(dir)[k]);
            }
            let mut h: f64 = 0.0;
            for b in &boxes {
                let b3 = stretch(&m.place(b), dir, d);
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

    /// `fixEntityWithinPistonBase`: a retracting head pulls back what overlaps its cell.
    fn pull_back(&mut self, a: Actor, m: &MovingBlock, dir: Facing, amount: f64) {
        let bb = self.a.bb(a);
        let cell = Aabb::new(
            f64::from(m.pos[0]),
            f64::from(m.pos[1]),
            f64::from(m.pos[2]),
            f64::from(m.pos[0]) + 1.0,
            f64::from(m.pos[1]) + 1.0,
            f64::from(m.pos[2]) + 1.0,
        );
        if !bb.intersects(&cell) {
            return;
        }
        let back = opposite(dir);
        let d = reach(&cell, back, &bb) + 0.01;
        let e = reach(&cell, back, &intersect(&bb, &cell)) + 0.01;
        if (d - e).abs() < 0.01 {
            let d = d.min(amount) + 0.01;
            self.move_by_piston(a, dir, back, d);
        }
    }

    /// `moveStuckEntities(f)`: a honey block moved sideways drags what stands on it.
    fn honey(&mut self, m: &MovingBlock, f: f32) {
        if m.pushed.block() != Block::HONEY_BLOCK {
            return;
        }
        let dir = m.moves();
        if axis(dir) == 0 {
            return;
        }
        let top = local_boxes(m.pushed, m.pos).map_or(f64::NEG_INFINITY, |b| {
            b.iter().map(|b| b.max_y).fold(f64::NEG_INFINITY, f64::max)
        });
        let bx = m.place(&Aabb::new(0.0, top, 0.0, 1.0, 1.500_001_000_000_000_1, 1.0));
        let e = f64::from(f - m.progress);
        // `Level.getEntities(null, box, matchesStickyCritera)`: spectators too (they are never
        // on the ground), sections of the box, a strict overlap.
        let stands = |bb: &Aabb, pos: [f64; 3], on_ground: bool, supported: Option<[i32; 3]>| {
            on_ground
                && bb.intersects(&bx)
                && (supported == Some(m.pos)
                    || (pos[0] >= bx.min_x
                        && pos[0] <= bx.max_x
                        && pos[2] >= bx.min_z
                        && pos[2] <= bx.max_z))
        };
        let list: Vec<Actor> = self
            .a
            .order()
            .filter(|&a| {
                search_finds(self.a.pos(a), &bx)
                    && match a {
                        Actor::Player => {
                            let p = &*self.a.p.as_ref().expect("player").0;
                            stands(&p.bb, p.pos, p.on_ground, p.supporting_block)
                        }
                        Actor::Other(k) => {
                            let o = &self.a.others[k];
                            o.normal && stands(&o.bb, o.pos, o.on_ground, o.supported_by)
                        }
                    }
            })
            .collect();
        for a in list {
            self.move_by_piston(a, dir, dir, e);
        }
    }

    /// `moveEntityByPiston`: `entity.move(PISTON, e * dir)` with the per-game-tick limit
    /// (`pushing`: the direction the collision query leaves out).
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

    /// 26.x `ShulkerBoxBlockEntity.moveCollidedEntities` of the box at `pos` (facing `facing`)
    /// whose lid stepped from `from` to `to`: the entities in the swept area (listed first) each
    /// move by the area's size plus 0.01 with `Entity.move(SHULKER_BOX, ..)` (no budget, no edge
    /// back-off; a shulker's client copy would teleport and is left alone).
    fn lid_push(&mut self, pos: [i32; 3], facing: Facing, from: f32, to: f32) {
        let (b, d) = shulker_lid::lid_push(facing, from, to, pos);
        let list: Vec<Actor> = self.a.order().filter(|&a| self.found(a, &b)).collect();
        for a in list {
            match a {
                Actor::Player => self.move_player(None, d),
                Actor::Other(k) => {
                    if !self.a.others[k].snaps {
                        self.move_other(k, None, d);
                    }
                }
            }
        }
    }

    /// The entity boxes `mover`'s move over `q` collides with (`getEntityCollisions`), in
    /// search order: collidable ones, and for a boat or minecart also pushable ones.
    fn colliders(&self, mover: Actor, q: &Aabb) -> Vec<Aabb> {
        let hits_pushable = match mover {
            Actor::Player => false,
            Actor::Other(k) => self.a.others[k].hits_pushable,
        };
        let q = q.grow(1.0e-7, 1.0e-7, 1.0e-7);
        self.a
            .order()
            .filter(|&b| {
                b != mover && search_finds(self.a.pos(b), &q) && self.a.bb(b).intersects(&q)
            })
            .filter(|&b| match b {
                Actor::Player => {
                    let p = &*self.a.p.as_ref().expect("player").0;
                    hits_pushable && !p.spectator && !self.player_climbing()
                }
                Actor::Other(j) => {
                    let t = &self.a.others[j];
                    t.collidable || (hits_pushable && t.pushable)
                }
            })
            .map(|b| self.a.bb(b))
            .collect()
    }

    /// `onClimbable()` of the player (a climbing player is not pushable).
    fn player_climbing(&self) -> bool {
        let p = &*self.a.p.as_ref().expect("player").0;
        super::super::on_climbable::<R, W>(p, self.world)
    }

    /// The player's move by a piston (`pushing`: its direction, within the per-game-tick budget)
    /// or a shulker box lid (`None`).
    fn move_player(&mut self, pushing: Option<Facing>, d: [f64; 3]) {
        let time = self.time;
        let shapes = self.pistons.shapes(self.world, pushing);
        let swept = {
            let p = &*self.a.p.as_ref().expect("player").0;
            let mv = |b: &Aabb| b.stretch(d[0], d[1], d[2]);
            mv(&p.bb)
        };
        let others = if self.a.others.iter().any(|o| o.collidable) {
            self.colliders(Actor::Player, &swept)
        } else {
            Vec::new()
        };
        let pistons = &mut *self.pistons;
        let (p, x, around) = self.a.p.as_mut().expect("player");
        if p.no_physics {
            p.set_pos(p.pos[0] + d[0], p.pos[1] + d[1], p.pos[2] + d[2]);
            p.horizontal_collision = false;
            p.vertical_collision = false;
            p.vertical_collision_below = false;
            p.minor_horizontal_collision = false;
            return;
        }
        let before = section_of(p.pos);
        let ents: std::borrow::Cow<'_, [Aabb]> = if others.is_empty() {
            std::borrow::Cow::Borrowed(around.entities)
        } else {
            let mut ents = around.entities.to_vec();
            ents.extend(others);
            std::borrow::Cow::Owned(ents)
        };
        if pushing.is_some() {
            let Some(d) = piston_budget(&mut pistons.delta, &mut pistons.delta_time, time, d)
            else {
                return;
            };
            move_player_by_piston::<R, W>(p, x, &ents, self.world, &shapes, d);
        } else {
            move_player_by_shulker::<R, W>(p, x, &ents, self.world, &shapes, d);
        }
        if section_of(p.pos) != before {
            pistons.player_resectioned = true;
        }
    }

    /// `Entity.move(PISTON, d)` of another entity's client copy: its own budget, step height and
    /// collisions; the box is rebuilt from the new position; the ground state changes only with
    /// a vertical move (the client does not simulate it).
    fn move_other(&mut self, k: usize, pushing: Option<Facing>, d: [f64; 3]) {
        let time = self.time;
        let o = self.a.others[k];
        let mut carry = o.carry;
        let m = if pushing.is_some() {
            let Some(m) = piston_budget(&mut carry.delta, &mut carry.delta_time, time, d) else {
                self.a.others[k].carry = carry;
                return;
            };
            m
        } else {
            d
        };
        let q = o.bb.stretch(m[0], m[1], m[2]);
        let ents = self.colliders(Actor::Other(k), &q);
        let shapes = self.pistons.shapes(self.world, pushing);
        let mv = super::super::player::collide_other::<R, W>(
            self.world,
            &self.level,
            o.pos,
            &o.bb,
            m,
            o.on_ground,
            o.step_height,
            &ents,
            &shapes,
        );
        let t = &mut self.a.others[k];
        t.carry = carry;
        let len = mv[0] * mv[0] + mv[1] * mv[1] + mv[2] * mv[2];
        let dl = m[0] * m[0] + m[1] * m[1] + m[2] * m[2];
        if len > 1.0e-7 || dl - len < 1.0e-7 {
            let n = [t.pos[0] + mv[0], t.pos[1] + mv[1], t.pos[2] + mv[2]];
            t.pos = if t.snaps {
                let f = crate::math::floor;
                [
                    f64::from(f(n[0])) + 0.5,
                    f64::from(f(n[1] + 0.5)),
                    f64::from(f(n[2])) + 0.5,
                ]
            } else {
                n
            };
            t.bb = t.local.offset(t.pos[0], t.pos[1], t.pos[2]);
            if section_of(t.pos) != section_of(o.pos) {
                t.resectioned = true;
            }
        }
        if m[1].abs() > 0.0 {
            t.on_ground = m[1] != mv[1] && m[1] < 0.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn golden(file: &str) -> Vec<serde_json::Value> {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/golden")
            .join(GOLDEN)
            .join(file);
        let mut text = String::new();
        flate2::read::GzDecoder::new(std::fs::File::open(path).expect("golden"))
            .read_to_string(&mut text)
            .expect("gzip");
        text.lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn points(v: &serde_json::Value) -> Vec<f64> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|p| p[0].as_f64().unwrap())
            .collect()
    }

    /// A built shape as the dump writes it: points per axis and the filled-cell string.
    fn dumped(part: &Part) -> ([Vec<f64>; 3], String) {
        let v = super::super::part_view(part);
        let pts: [Vec<f64>; 3] =
            std::array::from_fn(|a| (0..=v.axes[a].cells()).map(|i| v.axes[a].get(i)).collect());
        let mut filled = String::new();
        for x in 0..v.axes[0].cells() {
            for y in 0..v.axes[1].cells() {
                for z in 0..v.axes[2].cells() {
                    filled.push(if v.filled(x as isize, y as isize, z as isize) {
                        '1'
                    } else {
                        '0'
                    });
                }
            }
        }
        (pts, filled)
    }

    /// Moved multi-box blocks collide with the grid vanilla's re-simplified join builds
    /// (`moving_shapes.jsonl.gz`: every distinct movable multi-box shape, each facing, extending or
    /// retracting, progress 0, 0.5 and 1), and the piston's own parts with the dumped shapes.
    #[test]
    fn moving_shapes_match_oracle_dump() {
        let mut n = 0;
        for (file, source) in [
            ("moving_shapes.jsonl.gz", false),
            ("piston_shapes.jsonl.gz", true),
        ] {
            for v in golden(file) {
                let facing = v["facing"].as_u64().unwrap() as Facing;
                let progress = v["progress"][0].as_f64().unwrap() as f32;
                let (pushed, extending) = if source {
                    let f = FACING_NAMES[facing as usize];
                    match v["kind"].as_str().unwrap() {
                        "head" => (
                            with(Block::PISTON_HEAD.default_state(), Property::Facing, f),
                            true,
                        ),
                        "base" => (
                            with(Block::PISTON.default_state(), Property::Facing, f),
                            false,
                        ),
                        _ => (
                            with(Block::STICKY_PISTON.default_state(), Property::Facing, f),
                            false,
                        ),
                    }
                } else {
                    (
                        BlockState::from_id(v["state"].as_u64().unwrap() as u16).unwrap(),
                        v["extending"].as_bool().unwrap(),
                    )
                };
                let m = MovingBlock {
                    pos: [0, 0, 0],
                    pushed,
                    facing,
                    extending,
                    source,
                    progress,
                    last_progress: progress,
                    hold: 0,
                };
                let mut out = MovingShapes::new();
                add_shape(&mut out, &m, None);
                let part = out.at([0, 0, 0]).next().expect("a shape");
                let (pts, filled) = dumped(part);
                let want = [
                    points(&v["points_x"]),
                    points(&v["points_y"]),
                    points(&v["points_z"]),
                ];
                assert_eq!(pts, want, "{v}");
                assert_eq!(filled, v["filled"].as_str().unwrap(), "{v}");
                n += 1;
            }
        }
        assert!(n > 2400);
    }

    /// The per-block tables equal the oracle's `piston_facts.jsonl.gz`.
    #[test]
    fn facts_match_oracle_dump() {
        let facts = golden("piston_facts.jsonl.gz");
        assert_eq!(facts.len(), ver::BLOCK_COUNT);
        for v in facts {
            let b = Block::from_id(v["block"].as_u64().unwrap() as u16).unwrap();
            assert_eq!(b.name(), v["name"].as_str().unwrap());
            let r = PISTON_CODES[v["piston"].as_u64().unwrap() as usize];
            assert_eq!(FACTS[usize::from(b.id())] & 7, r, "{}", b.name());
            assert_eq!(
                unbreakable(b),
                v["unbreakable"].as_bool().unwrap(),
                "{}",
                b.name()
            );
            assert_eq!(
                has_block_entity(b),
                v["block_entity"].as_bool().unwrap(),
                "{}",
                b.name()
            );
            assert_eq!(
                update_class(b),
                v["shape_update"].as_str().unwrap(),
                "{}",
                b.name()
            );
            let flag = |k: &str| v[k].as_bool().unwrap();
            assert_eq!(tag(b, 1), flag("walls"), "{}", b.name());
            assert_eq!(tag(b, 2), flag("fences"), "{}", b.name());
            assert_eq!(tag(b, 4), flag("wooden_fences"), "{}", b.name());
            assert_eq!(tag(b, 8), flag("wall_post_override"), "{}", b.name());
            assert_eq!(tag(b, 16), flag("cannot_connect"), "{}", b.name());
            assert_eq!(tag(b, 32), flag("snow"), "{}", b.name());
        }
    }
}
