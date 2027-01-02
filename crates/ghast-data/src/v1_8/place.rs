//! What the 1.8.9 client does with a right click on a block (`ClientPlayerInteractionManager
//! .onRightClick` and the held item's `use` on the client world), as far as it is decided by the
//! clicked block, its neighbours and the held stack: whether the `block_place` packet is written,
//! whether the click "succeeded" (the client then swings the arm; otherwise it falls back to using
//! the item in the air), which blocks the client sets and the stack's count after.
//!
//! Every answer is an `Option`: `None` where these rules do not decide it (the caller keeps its
//! own behaviour, the server's block update decides the block). Proven against the real client
//! (oracle `place.jsonl.gz`, `tests/oracle_place.rs`).
//!
//! Directions are vanilla's ids: 0 down, 1 up, 2 north (-z), 3 south (+z), 4 west (-x), 5 east
//! (+x). States are raw `id << 4 | meta`.

use super::{Block, BlockState};

pub use crate::place::{Click, Held, Mode, Outcome};

impl Click {
    /// `PistonBlock.getDirectionFromEntity` for a block at `p`: up or down when the player is
    /// close and its eyes are above or below, else the direction facing the player.
    fn facing_from_player(&self, p: [i32; 3]) -> u8 {
        let x = (self.player.min_x + self.player.max_x) / 2.0;
        let z = (self.player.min_z + self.player.max_z) / 2.0;
        let near = |a: f64, b: i32| ((a as f32) - b as f32).abs() < 2.0;
        if near(x, p[0]) && near(z, p[2]) {
            let eye = if self.sneaking { 1.62f32 - 0.08 } else { 1.62 };
            let d = self.player.min_y + f64::from(eye);
            if d - f64::from(p[1]) > 2.0 {
                return 1;
            }
            if f64::from(p[1]) - d > 0.0 {
                return 0;
            }
        }
        opposite(self.horizontal())
    }

    /// `Entity.getHorizontalDirection` as a direction id (2 north, 3 south, 4 west, 5 east).
    fn horizontal(&self) -> u8 {
        let i = ((self.yaw * 4.0 / 360.0) as f64 + 0.5).floor() as i32 & 3;
        [3, 4, 2, 5][i as usize]
    }
}

/// A horizontal direction id as a horizontal index (0 south, 1 west, 2 north, 3 east).
fn horizontal_index(d: u8) -> u16 {
    match d {
        3 => 0,
        4 => 1,
        2 => 2,
        _ => 3,
    }
}

/// The opposite direction id.
fn opposite(d: u8) -> u8 {
    d ^ 1
}

fn offset(p: [i32; 3], face: u8) -> [i32; 3] {
    let [x, y, z] = p;
    match face {
        0 => [x, y - 1, z],
        1 => [x, y + 1, z],
        2 => [x, y, z - 1],
        3 => [x, y, z + 1],
        4 => [x - 1, y, z],
        _ => [x + 1, y, z],
    }
}

fn block_of(raw: u16) -> Option<Block> {
    BlockState::from_raw(raw).map(BlockState::block)
}

/// The world around the click.
struct View<'a> {
    at: &'a dyn Fn([i32; 3]) -> u16,
}

impl View<'_> {
    fn raw(&self, p: [i32; 3]) -> u16 {
        (self.at)(p)
    }
    fn id(&self, p: [i32; 3]) -> u16 {
        self.raw(p) >> 4
    }
    fn meta(&self, p: [i32; 3]) -> u16 {
        self.raw(p) & 15
    }
    fn props(&self, p: [i32; 3]) -> Option<&'static super::VanillaProps> {
        block_of(self.raw(p)).map(Block::vanilla)
    }
    fn replaceable_material(&self, p: [i32; 3]) -> bool {
        self.props(p).is_some_and(|v| v.material.replaceable)
    }
    /// `World.isOpaque` (1.8: a solid top for torches, rails, plates, wire).
    fn opaque_top(&self, p: [i32; 3]) -> bool {
        let (id, meta) = (self.id(p), self.meta(p));
        let Some(v) = self.props(p) else { return false };
        if v.material.opaque && v.render_as_normal_block {
            return true;
        }
        match id {
            // stairs: the top half
            53 | 67 | 108 | 109 | 114 | 128 | 134 | 135 | 136 | 156 | 163 | 164 | 180 => {
                meta & 4 != 0
            }
            // single slabs: the top half
            44 | 126 | 182 => meta & 8 != 0,
            // hopper
            154 => true,
            // a snow layer of 7
            78 => meta == 6,
            _ => false,
        }
    }
}

/// `Block.isReplaceable(world, pos)` of the clicked block (the block goes into it).
fn clicked_replaceable(w: &View<'_>, p: [i32; 3]) -> Option<bool> {
    Some(match w.id(p) {
        0 | 31 | 32 | 106 => true,
        78 => w.meta(p) == 0,
        175 => {
            // the plant's kind is the lower half's (grass and fern are replaceable)
            let lower = if w.meta(p) & 8 != 0 {
                if w.id(offset(p, 0)) == 175 {
                    w.meta(offset(p, 0))
                } else {
                    0 // the default variant: sunflower
                }
            } else {
                w.meta(p)
            };
            matches!(lower & 7, 2 | 3)
        }
        _ => false,
    })
}

/// The clicked block's client-side `onUse`: `Some(true)` when it takes the click (no placement
/// then), `None` where its answer depends on what is not modelled (block entities).
fn activated(id: u16, meta: u16, held: Option<Held>, mode: Mode) -> Option<bool> {
    let modify = matches!(mode, Mode::Survival | Mode::Creative);
    Some(match id {
        // fences take leads; signs, beds, screens and containers answer at once on the client;
        // doors, trapdoors and gates toggle (iron ones decline but still take the click);
        // levers, buttons, cake, the dragon egg, the anvil
        85
        | 113
        | 188..=192
        | 63
        | 68
        | 26
        | 23
        | 25
        | 54
        | 58
        | 61
        | 62
        | 116
        | 117
        | 118
        | 130
        | 138
        | 146
        | 154
        | 158
        | 64
        | 71
        | 193..=197
        | 96
        | 167
        | 107
        | 183..=187
        | 69
        | 77
        | 143
        | 92
        | 122
        | 145 => true,
        // repeaters, comparators, daylight detectors: only a player who may modify the world
        93 | 94 | 149 | 150 | 151 | 178 => modify,
        // a jukebox with a record ejects it
        84 if meta & 1 != 0 => true,
        // TNT lit by flint and steel or a fire charge: it takes the click, but it damages or
        // uses up the stack before the packet carries it (not modelled)
        46 if held.is_some_and(|h| h.id == 259 || h.id == 385) => return None,
        // command blocks and flower pots read their block entity
        137 | 140 => return None,
        _ => false,
    })
}

/// Items (ids 256 and up) whose class has its own use on a block (doors, beds, signs, seeds,
/// redstone, buckets of nothing: see the oracle's `use` facts); every other item's use is
/// `Item.use`'s `false`.
#[must_use]
pub fn own_use(item: u16) -> bool {
    matches!(
        item,
        259 | 287 | 290..=295 | 321 | 323 | 324 | 328 | 330 | 331 | 338 | 342 | 343 | 351 | 354
            | 355 | 356 | 361 | 362 | 372 | 379 | 380 | 381 | 383 | 385 | 389 | 390 | 391 | 392
            | 397 | 401 | 404 | 407 | 408 | 416 | 420 | 422 | 425 | 427..=431 | 2256..=2267
    )
}

/// `getMeta(damage)` of block item `item`: the metadata its block is placed with for the
/// stack's data value `damage` (checked against the jar for every block item).
#[must_use]
pub fn item_meta(item: u16, damage: i16) -> u16 {
    let d = (damage as u16) & 15;
    match item {
        // leaves: the decay-check bit
        18 | 161 => d | 4,
        // pistons
        29 | 33 => 7,
        // items whose data is the block's metadata
        1 | 2 | 3 | 5 | 6 | 12 | 17 | 19 | 24 | 31 | 35 | 37 | 38 | 44 | 78 | 95 | 97 | 98
        | 106 | 111 | 126 | 139 | 155 | 159 | 160 | 162 | 168 | 171 | 175 | 179 | 182 => d,
        145 => (d << 2) & 15,
        _ => 0,
    }
}

/// Whether `block` may go to `p` (`Block.canBeReplaced`, the block's own rules), `None` when
/// not modelled.
fn can_replace(w: &View<'_>, block: u16, p: [i32; 3], face: u8) -> Option<bool> {
    let below = offset(p, 0);
    let here_replaceable = w.replaceable_material(p);
    Some(match block {
        // plants on grass, dirt or farmland: flowers, saplings, tall grass, dead bush is on sand
        6 | 31 | 37 | 38 => here_replaceable && matches!(w.id(below), 2 | 3 | 60),
        32 => here_replaceable && matches!(w.id(below), 12 | 159 | 172 | 3),
        // mushrooms: on mycelium or podzol; else a full block below and the light (not modelled)
        39 | 40 => {
            if !here_replaceable {
                false
            } else if w.id(below) == 110 || (w.id(below) == 3 && w.meta(below) == 2) {
                true
            } else if !w.props(below).is_some_and(|v| v.full_block) {
                false
            } else {
                return None;
            }
        }
        // torches (also redstone torches): any side or the top to hang on, not only the face's
        50 | 75 | 76 => here_replaceable && [1, 2, 3, 4, 5].iter().any(|&d| torch_at(w, p, d)),
        // levers: like buttons
        69 => {
            let support = offset(p, face ^ 1);
            if face == 1 {
                w.opaque_top(support)
            } else {
                w.full_cube_at(support)
            }
        }
        // vines: on the face's block (up: the block above), a normal block
        106 => {
            let on = match face {
                0 => return Some(false),
                1 => offset(p, 1),
                f => offset(p, f ^ 1),
            };
            w.props(on).is_some_and(|v| v.normal_block)
        }
        // cactus: no solid side, on cactus or sand
        81 => {
            here_replaceable
                && [2, 3, 4, 5]
                    .iter()
                    .all(|&d| !w.props(offset(p, d)).is_some_and(|v| v.material.solid))
                && matches!(w.id(below), 81 | 12)
        }
        // lily pads: on (still) water
        111 => here_replaceable && w.id(below) == 9,
        // double plants: a plant's ground below and air above
        175 => here_replaceable && matches!(w.id(below), 2 | 3 | 60) && w.id(offset(p, 1)) == 0,
        // tripwire hooks: a side face against a full cube
        131 => face >= 2 && w.full_cube_at(offset(p, face ^ 1)),
        // snow layers: not on ice; on leaves, a snow layer of 7 or more, or a full, solid block
        78 => {
            let (id, meta) = (w.id(below), w.meta(below));
            here_replaceable
                && !matches!(id, 79 | 174)
                && (matches!(id, 18 | 161)
                    || (id == 78 && meta >= 6)
                    || w.props(below)
                        .is_some_and(|v| v.full_block && v.material.blocks_movement))
        }
        // standing banners: no cactus beside
        176 => here_replaceable && [2, 3, 4, 5].iter().all(|&d| w.id(offset(p, d)) != 81),
        // rails, redstone wire, plates, repeaters / comparators, carpet, cake, pumpkins
        27 | 28 | 66 | 157 => w.opaque_top(below),
        55 => w.opaque_top(below) || w.id(below) == 89,
        86 | 91 => here_replaceable && w.opaque_top(below),
        // chests: at most one chest of the kind beside, and that one not double already
        54 | 146 => here_replaceable && chest_fits(|q| w.id(q), block, p),
        // repeaters, comparators, flower pots: an opaque top below; cake: a solid material
        93 | 149 | 140 => here_replaceable && w.opaque_top(below),
        92 => here_replaceable && w.props(below).is_some_and(|v| v.material.solid),
        117 | 118 => here_replaceable,
        // pressure plates: an opaque top or a fence below
        70 | 72 | 147 | 148 => w.opaque_top(below) || matches!(w.id(below), 85 | 113 | 188..=192),
        // carpet: anything but air below
        171 => here_replaceable && w.id(below) != 0,
        // fence gates: a solid material below
        107 | 183..=187 => here_replaceable && w.props(below).is_some_and(|v| v.material.solid),
        // trapdoors: on a side face against an opaque cube, glowstone, a slab or stairs
        96 | 167 => {
            if face < 2 {
                false
            } else {
                let s = offset(p, face ^ 1);
                let id = w.id(s);
                w.normal_side(s)
                    || matches!(
                        id,
                        89 | 43
                            | 44
                            | 125
                            | 126
                            | 181
                            | 182
                            | 53
                            | 67
                            | 108
                            | 109
                            | 114
                            | 128
                            | 134
                            | 135
                            | 136
                            | 156
                            | 163
                            | 164
                            | 180
                    )
            }
        }
        // ladders: any horizontal neighbour with a full cube
        65 => [2, 3, 4, 5].iter().any(|&d| w.full_cube_at(offset(p, d))),
        // buttons: the clicked face's block (down: an opaque top)
        77 | 143 => {
            let support = offset(p, face ^ 1);
            if face == 1 {
                w.opaque_top(support)
            } else {
                w.full_cube_at(support)
            }
        }
        _ => {
            // the default: the material of the spot is replaceable
            let plain = !matches!(
                block,
                8..=11
                    | 26
                    | 34
                    | 36
                    | 51
                    | 59
                    | 63
                    | 64
                    | 68
                    | 71
                    | 83
                    | 92
                    | 93
                    | 94
                    | 104
                    | 105
                    | 115
                    | 118
                    | 122
                    | 127
                    | 132
                    | 140
                    | 141
                    | 142
                    | 144
                    | 149
                    | 150
                    | 177
                    | 54
                    | 146
            );
            if !plain {
                return None;
            }
            here_replaceable
        }
    })
}

impl View<'_> {
    /// `Block.isFullCube` of the block at `p`.
    fn full_cube_at(&self, p: [i32; 3]) -> bool {
        self.props(p).is_some_and(|v| v.full_cube)
    }

    /// `World.renderAsNormalBlock`: the side support of torches (an opaque material, rendered
    /// as a normal block).
    fn normal_side(&self, p: [i32; 3]) -> bool {
        self.props(p)
            .is_some_and(|v| v.material.opaque && v.render_as_normal_block)
    }
}

/// `TorchBlock.canBePlacedAt(p, d)`: a torch at `p` facing `d` hangs on something.
fn torch_at(w: &View<'_>, p: [i32; 3], d: u8) -> bool {
    let s = offset(p, d ^ 1);
    match d {
        1 => w.opaque_top(s) || matches!(w.id(s), 85 | 113 | 188..=192 | 20 | 95 | 139),
        0 => false,
        _ => w.normal_side(s),
    }
}

/// The block's collision box with its default state at `p` overlaps the player (`hasEntityIn`),
/// `None` when the box is not a plain one.
fn blocked_by_player(block: u16, p: [i32; 3], player: &crate::Aabb) -> Option<bool> {
    let b = Block::from_id(u8::try_from(block).ok()?)?;
    let (x, y, z) = (f64::from(p[0]), f64::from(p[1]), f64::from(p[2]));
    match block {
        // no collision box at all
        106 | 131 | 175 | 176 | 39 | 40 | 69 => return Some(false),
        // one snow layer: a flat box at the bottom
        78 => {
            return Some(
                player.max_x > x
                    && player.min_x < x + 1.0
                    && player.max_y > y
                    && player.min_y < y
                    && player.max_z > z
                    && player.min_z < z + 1.0,
            );
        }
        _ => {}
    }
    // ladders: `setBoundingBox` reads the state already at `p` (its box is last placement's)
    if b.shape_dependency() != crate::ShapeDependency::None || matches!(block, 65 | 145) {
        // the box depends on the neighbours: decided only when the player is clear of the
        // whole cell (up to the 1.5 of fences and walls)
        let near = player.max_x > x
            && player.min_x < x + 1.0
            && player.max_y > y
            && player.min_y < y + 1.5
            && player.max_z > z
            && player.min_z < z + 1.0;
        return if near { None } else { Some(false) };
    }
    // the default state's box (a facing block's default is no meta 0: the first registered one)
    let state = (0..16)
        .map(|m| b.with_meta(m))
        .find(|s| s.is_registered())?;
    let shape = state.shape();
    Some(shape.iter().any(|s| {
        player.max_x > x + s.min_x
            && player.min_x < x + s.max_x
            && player.max_y > y + s.min_y
            && player.min_y < y + s.max_y
            && player.max_z > z + s.min_z
            && player.min_z < z + s.max_z
    }))
}

/// `World.canBlockBePlaced(block, p, false, face, null, stack)`.
fn can_place(
    w: &View<'_>,
    block: u16,
    p: [i32; 3],
    face: u8,
    player: &crate::Aabb,
) -> Option<bool> {
    if !(0..256).contains(&p[1]) {
        return None;
    }
    // the spot's material must be replaceable (an anvil also goes on decorations)
    if !w.replaceable_material(p) {
        // `Material.DECORATION`: torches, levers, buttons, wire, ladders, rails, repeaters,
        // comparators, tripwire (hooks), skulls, flower pots
        let decoration = matches!(
            w.id(p),
            50 | 75
                | 76
                | 69
                | 77
                | 143
                | 55
                | 65
                | 27
                | 28
                | 66
                | 157
                | 93
                | 94
                | 149
                | 150
                | 131
                | 132
                | 144
                | 140
        );
        if block == 145 && decoration {
            return Some(!blocked_by_player(block, p, player)?);
        }
        return Some(false);
    }
    let ok = can_replace(w, block, p, face)?;
    if !ok {
        return Some(false);
    }
    // walls: `getCollisionBox` computes the box at the spot (the post, the arms towards the
    // blocks it connects to, 1.5 high)
    if block == 139 {
        let joins = |d: u8| {
            let q = offset(p, d);
            let id = w.id(q);
            id != 166
                && (id == 139
                    || matches!(id, 107 | 183..=187)
                    || (w.normal_side(q) && !matches!(id, 86 | 91 | 103)))
        };
        let (n, s_, wst, e) = (joins(2), joins(3), joins(4), joins(5));
        let (mut x0, mut x1, mut z0, mut z1) = (0.25, 0.75, 0.25, 0.75);
        if n {
            z0 = 0.0;
        }
        if s_ {
            z1 = 1.0;
        }
        if wst {
            x0 = 0.0;
        }
        if e {
            x1 = 1.0;
        }
        if n && s_ && !wst && !e {
            (x0, x1) = (0.3125, 0.6875);
        } else if !n && !s_ && wst && e {
            (z0, z1) = (0.3125, 0.6875);
        }
        let (x, y, z) = (f64::from(p[0]), f64::from(p[1]), f64::from(p[2]));
        let overlap = player.max_x > x + x0
            && player.min_x < x + x1
            && player.max_y > y
            && player.min_y < y + 1.5
            && player.max_z > z + z0
            && player.min_z < z + z1;
        return Some(!overlap);
    }
    Some(!blocked_by_player(block, p, player)?)
}

/// Blocks placed as `id << 4 | getMeta(damage)` with nothing else changing (the oracle checks
/// it): no facing, no half, no neighbour reaction.
fn simple_state(block: u16) -> bool {
    const SIMPLE: &[u16] = &[
        1, 2, 3, 4, 5, 7, 12, 13, 14, 15, 16, 19, 20, 21, 22, 24, 25, 30, 35, 41, 42, 45, 46, 47,
        48, 49, 56, 57, 58, 73, 79, 80, 82, 87, 88, 89, 95, 97, 98, 103, 110, 112, 121, 123, 129,
        133, 138, 152, 159, 165, 168, 169, 172, 173, 174, 179,
    ];
    SIMPLE.contains(&block)
}

/// What the 1.8.9 client does with `c` (see the module docs).
#[must_use]
pub fn right_click(c: &Click, at: &dyn Fn([i32; 3]) -> u16) -> Outcome {
    let w = View { at };
    let mut out = Outcome::default();
    if c.mode == Mode::Spectator {
        out.block_packet = Some(true);
        out.used = Some(true);
        out.placed = Some(Vec::new());
        out.count_after = c.held.map(|h| h.count);
        return out;
    }
    let clicked = w.id(c.pos);
    // the clicked block's `onUse` when not sneaking with a stack
    let may_activate = !c.sneaking || c.held.is_none();
    if may_activate {
        match activated(clicked, w.meta(c.pos), c.held, c.mode) {
            Some(true) => {
                let toggled = crate::place::toggled(
                    c.pos,
                    w.raw(c.pos),
                    || w.raw(offset(c.pos, 0)),
                    horizontal_index(c.horizontal()),
                );
                // (half a door declines: the stack's own use follows, not modelled)
                if toggled == Some(None) {
                    return out;
                }
                out.block_packet = Some(true);
                out.used = Some(true);
                if let Some(Some(set)) = toggled {
                    out.placed = Some(vec![set]);
                    out.count_after = c.held.map(|h| h.count);
                }
                return out;
            }
            Some(false) => {}
            None => return out,
        }
    }
    let Some(h) = c.held else {
        // no stack: the packet, then nothing
        out.block_packet = Some(true);
        out.used = Some(false);
        out.placed = Some(Vec::new());
        return out;
    };
    if h.id >= 256 {
        if !own_use(h.id) {
            // `Item.use` on a block: false; the client then uses the item in the air (buckets,
            // snowballs, boats, food...: not covered here, so no blocks or count)
            out.block_packet = Some(true);
            out.used = Some(false);
        }
        return item_use(&w, c, h, out);
    }
    let block = h.id;
    // `canPlaceItemBlock`: slabs have their own; snow layers take the face as up
    if matches!(block, 44 | 126 | 182) {
        return slab(&w, c, h, out);
    }
    let (p, face) = if clicked == 78 {
        (c.pos, 1)
    } else {
        match clicked_replaceable(&w, c.pos) {
            Some(true) => (c.pos, c.face),
            Some(false) => (offset(c.pos, c.face), c.face),
            None => return out,
        }
    };
    let Some(can) = can_place(&w, block, p, face, &c.player) else {
        return out;
    };
    if !can {
        out.block_packet = Some(false);
        out.used = Some(false);
        // the lily pad's use in the air places it on water along the look
        if block != 111 {
            out.placed = Some(Vec::new());
            out.count_after = Some(h.count);
        }
        return out;
    }
    out.block_packet = Some(true);
    if block == 78 {
        return snow_use(&w, c, h, out);
    }
    // `use`: the clicked block decides again without the snow special
    let p = match clicked_replaceable(&w, c.pos) {
        Some(true) => c.pos,
        Some(false) => offset(c.pos, c.face),
        None => return out,
    };
    if h.count <= 0 {
        out.used = Some(false);
        out.placed = Some(Vec::new());
        out.count_after = Some(h.count);
        return out;
    }
    if c.mode == Mode::Adventure {
        // `canModify`: no edit right, CanPlaceOn (NBT) not modelled
        if h.nbt {
            return out;
        }
        out.used = Some(false);
        out.placed = Some(Vec::new());
        out.count_after = Some(h.count);
        return out;
    }
    let Some(can) = can_place(&w, block, p, c.face, &c.player) else {
        return out;
    };
    out.used = Some(can);
    if !can {
        // the lily pad's use in the air places it on water along the look
        if block != 111 {
            out.placed = Some(Vec::new());
            out.count_after = Some(h.count);
        }
        return out;
    }
    if h.nbt {
        return out;
    }
    let meta = item_meta(h.id, h.damage);
    let axis = match c.face {
        0 | 1 => 0,
        4 | 5 => 4,
        _ => 8,
    };
    let state = match block {
        b if simple_state(b) => b << 4 | meta,
        // logs, hay: the variant with the clicked face's axis
        // (acacia and dark oak only: the jar throws for another variant)
        162 if meta & 3 > 1 => return out,
        17 | 162 => block << 4 | (meta & 3) | axis,
        170 => block << 4 | axis,
        // quartz: the pillar takes the axis (2 y, 3 x, 4 z), the others keep their data
        155 if meta == 2 => {
            155 << 4
                | match c.face {
                    0 | 1 => 2,
                    4 | 5 => 3,
                    _ => 4,
                }
        }
        155 => 155 << 4 | meta,
        // torches on the clicked face (the rules above only decide a supporting face)
        50 | 75 | 76 => {
            let meta = |d: u8| match d {
                1 => 5,
                5 => 1,
                4 => 2,
                3 => 3,
                _ => 4,
            };
            let facing = if torch_at(&w, p, c.face) {
                meta(c.face)
            } else {
                // the first side with a normal block behind (north, east, south, west), else up
                [2, 5, 3, 4]
                    .into_iter()
                    .find(|&d| w.normal_side(offset(p, d ^ 1)))
                    .map_or(5, meta)
            };
            block << 4 | facing
        }
        // levers on the clicked face (up and down: along the player's axis)
        69 => {
            let x_axis = matches!(c.horizontal(), 4 | 5);
            69 << 4
                | match c.face {
                    0 => {
                        if x_axis {
                            0
                        } else {
                            7
                        }
                    }
                    1 => {
                        if x_axis {
                            6
                        } else {
                            5
                        }
                    }
                    2 => 4,
                    3 => 3,
                    4 => 2,
                    _ => 1,
                }
        }
        // vines on the clicked side
        106 => {
            106 << 4
                | match c.face {
                    2 => 1,
                    3 => 4,
                    4 => 8,
                    5 => 2,
                    _ => 0,
                }
        }
        81 => 81 << 4,
        111 if meta == 0 => 111 << 4,
        39 | 40 => block << 4,
        // anvils: across the player's facing, the damage in the upper bits
        145 => {
            let d = match c.horizontal() {
                2 => 5,
                5 => 3,
                3 => 4,
                _ => 2,
            };
            145 << 4 | meta | horizontal_index(d)
        }
        // double plants: the upper half above (`onPlaced`)
        175 if meta & 8 == 0 => {
            out.placed = Some(vec![(p, 175 << 4 | meta), (offset(p, 1), 175 << 4 | 8 | 2)]);
            out.count_after = Some(if c.mode == Mode::Creative {
                h.count
            } else {
                h.count - 1
            });
            return out;
        }
        // fences, panes, iron bars, walls: their data alone (the shape is the neighbours')
        85 | 101 | 102 | 113 | 188..=192 => block << 4,
        139 | 160 => block << 4 | meta,
        // stairs face the player; the top half for a click under a face's middle
        53 | 67 | 108 | 109 | 114 | 128 | 134 | 135 | 136 | 156 | 163 | 164 | 180 => {
            let facing = match c.horizontal() {
                5 => 0,
                4 => 1,
                3 => 2,
                _ => 3,
            };
            let top = c.face == 0 || (c.face != 1 && c.cursor[1] > 0.5);
            block << 4 | facing | if top { 4 } else { 0 }
        }
        // a lone chest faces away from the player (`onPlaced`; beside another one both turn)
        54 | 146 if [2, 3, 4, 5].iter().all(|&d| w.id(offset(p, d)) != block) => {
            block << 4 | u16::from(opposite(c.horizontal()))
        }
        // furnaces and ender chests face away from the player (`onPlaced` sets it again)
        61 | 130 => block << 4 | u16::from(opposite(c.horizontal())),
        // pumpkins and jack o'lanterns: the same, as a horizontal index
        86 | 91 => {
            let index = match opposite(c.horizontal()) {
                3 => 0,
                4 => 1,
                2 => 2,
                _ => 3,
            };
            block << 4 | index
        }
        // rails (their shape is set by the server), plates, carpet
        27 | 28 | 66 | 157 | 70 | 72 | 147 | 148 => block << 4,
        171 => 171 << 4 | meta,
        // fence gates face the player; end portal frames away from it (no eye)
        107 | 183..=187 => block << 4 | horizontal_index(c.horizontal()),
        120 => 120 << 4 | horizontal_index(opposite(c.horizontal())),
        // trapdoors hang on the clicked side, the top half above the middle
        96 | 167 => {
            let facing = match c.face {
                2 => 0,
                3 => 1,
                4 => 2,
                5 => 3,
                _ => return out,
            };
            block << 4 | facing | if c.cursor[1] > 0.5 { 8 } else { 0 }
        }
        // hoppers point away from the face (never up)
        154 => {
            let d = if c.face == 0 { 0 } else { c.face ^ 1 };
            let d = if d == 1 { 0 } else { d };
            154 << 4 | u16::from(d)
        }
        // pistons, dispensers, droppers: towards the player (`getDirectionFromEntity`)
        29 | 33 | 23 | 158 => block << 4 | u16::from(c.facing_from_player(p)),
        // ladders on the clicked side's wall, else the first wall found
        65 => {
            let d = if c.face >= 2 && w.full_cube_at(offset(p, c.face ^ 1)) {
                c.face
            } else {
                match [2, 5, 3, 4]
                    .into_iter()
                    .find(|&d| w.full_cube_at(offset(p, d ^ 1)))
                {
                    Some(d) => d,
                    None => return out,
                }
            };
            65 << 4 | u16::from(d)
        }
        // buttons on the clicked face
        77 | 143 => {
            let m = match c.face {
                0 => 0,
                5 => 1,
                4 => 2,
                3 => 3,
                2 => 4,
                _ => 5,
            };
            block << 4 | m
        }
        _ => return out,
    };
    // a data value the block has no state for (an item from outside the creative tabs): the
    // server's block update decides
    if !BlockState::from_raw(state).is_some_and(BlockState::is_registered) {
        return out;
    }
    out.placed = Some(vec![(p, state)]);
    out.count_after = Some(if c.mode == Mode::Creative {
        h.count
    } else {
        h.count - 1
    });
    out
}

/// `SnowLayerItem.use`: one more layer on a snow layer, else the block item's use from the
/// spot it found (one more step along the face when that spot does not take it).
fn snow_use(w: &View<'_>, c: &Click, h: Held, mut out: Outcome) -> Outcome {
    if h.count == 0 {
        out.used = Some(false);
        out.placed = Some(Vec::new());
        out.count_after = Some(h.count);
        return out;
    }
    if c.mode == Mode::Adventure {
        return out;
    }
    let mut bp = c.pos;
    if c.face != 1 || w.id(c.pos) != 78 {
        match clicked_replaceable(w, c.pos) {
            Some(true) => {}
            Some(false) => bp = offset(c.pos, c.face),
            None => return out,
        }
    }
    let spend = |o: &mut Outcome, placed: Vec<([i32; 3], u16)>| {
        o.used = Some(true);
        o.placed = Some(placed);
        o.count_after = Some(if c.mode == Mode::Creative {
            h.count
        } else {
            h.count - 1
        });
    };
    if w.id(bp) == 78 && w.meta(bp) <= 6 {
        // the box of the higher layer must be free of the player
        let m = w.meta(bp);
        let (x, y, z) = (f64::from(bp[0]), f64::from(bp[1]), f64::from(bp[2]));
        let top = y + f64::from(m + 1) * 0.125;
        let pl = &c.player;
        let free = !(pl.max_x > x
            && pl.min_x < x + 1.0
            && pl.max_y > y
            && pl.min_y < top
            && pl.max_z > z
            && pl.min_z < z + 1.0);
        if free {
            spend(&mut out, vec![(bp, 78 << 4 | (m + 1))]);
            return out;
        }
    }
    // `BlockItem.use` from `bp`
    let p = match clicked_replaceable(w, bp) {
        Some(true) => bp,
        Some(false) => offset(bp, c.face),
        None => return out,
    };
    let Some(can) = can_place(w, 78, p, c.face, &c.player) else {
        return out;
    };
    if !can {
        out.used = Some(false);
        out.placed = Some(Vec::new());
        out.count_after = Some(h.count);
        return out;
    }
    if h.nbt {
        out.used = Some(true);
        return out;
    }
    spend(&mut out, vec![(p, 78 << 4 | (item_meta(78, h.damage) & 7))]);
    out
}

/// The use on a block of the items with their own (`own_use`), where modelled.
fn item_use(w: &View<'_>, c: &Click, h: Held, mut out: Outcome) -> Outcome {
    // the banner is a block item: `canPlaceItemBlock` of the standing banner, then its use
    // (on the client: `true` without placing)
    if h.id == 425 {
        let clicked = w.id(c.pos);
        let p = if clicked == 78 {
            c.pos
        } else {
            match clicked_replaceable(w, c.pos) {
                Some(true) => c.pos,
                Some(false) => offset(c.pos, c.face),
                None => return out,
            }
        };
        let Some(can) = can_place(w, 176, p, 1, &c.player) else {
            return out;
        };
        out.block_packet = Some(can);
        if !can {
            out.used = Some(false);
            return out;
        }
        if c.face == 0 || !w.props(c.pos).is_some_and(|v| v.material.solid) {
            out.used = Some(false);
            return out;
        }
        if c.mode == Mode::Adventure {
            return out;
        }
        let p = offset(c.pos, c.face);
        let Some(can) = can_place(w, 176, p, c.face, &c.player) else {
            return out;
        };
        out.used = Some(can);
        if can {
            out.placed = Some(Vec::new());
            out.count_after = Some(h.count);
        }
        return out;
    }
    out.block_packet = Some(true);
    let modify = matches!(c.mode, Mode::Survival | Mode::Creative);
    let clicked = w.id(c.pos);
    let keep = |n: i32| if c.mode == Mode::Creative { h.count } else { n };
    // the use returns `used`; `placed` / `count` are the click's whole effect when it succeeded
    let done = |mut o: Outcome, used: bool, placed: Vec<([i32; 3], u16)>, count: i32| {
        o.used = Some(used);
        if used {
            o.placed = Some(placed);
            o.count_after = Some(count);
        }
        o
    };
    match h.id {
        // spawn eggs and fire charges answer true on the client, the server does the rest
        383 | 385 => done(out, true, Vec::new(), h.count),
        // fireworks are launched by the server only (false on the client)
        401 => done(out, false, Vec::new(), h.count),
        // leads on fences, records into an empty jukebox
        420 => done(
            out,
            matches!(clicked, 85 | 113 | 188..=192),
            Vec::new(),
            h.count,
        ),
        2256..=2267 => done(
            out,
            clicked == 84 && w.meta(c.pos) & 1 == 0,
            Vec::new(),
            h.count,
        ),
        // the eye of ender into an end portal frame without one
        381 if modify => done(
            out,
            clicked == 120 && w.meta(c.pos) & 4 == 0,
            Vec::new(),
            h.count,
        ),
        // minecarts on rails (the client takes one off the stack)
        328 | 342 | 343 | 407 | 408 | 422 => {
            let rail = matches!(clicked, 27 | 28 | 66 | 157);
            done(out, rail, Vec::new(), keep(h.count - 1))
        }
        // seeds and crops on their soil's top with air above
        295 | 361 | 362 | 372 | 391 | 392 if modify => {
            let (soil, crop) = match h.id {
                295 => (60, 59),
                361 => (60, 104),
                362 => (60, 105),
                372 => (88, 115),
                391 => (60, 141),
                _ => (60, 142),
            };
            let up = offset(c.pos, 1);
            if c.face == 1 && clicked == soil && w.raw(up) == 0 && h.count > 0 {
                done(out, true, vec![(up, crop << 4)], keep(h.count - 1))
            } else {
                done(out, false, Vec::new(), h.count)
            }
        }
        // redstone dust into air or a fluid on an opaque top (or glowstone)
        331 if modify => {
            let p = match clicked_replaceable(w, c.pos) {
                Some(true) => c.pos,
                Some(false) => offset(c.pos, c.face),
                None => return out,
            };
            if !matches!(w.id(p), 0 | 8..=11) || !(0..256).contains(&p[1]) {
                return out;
            }
            let below = offset(p, 0);
            if w.opaque_top(below) || w.id(below) == 89 {
                done(out, true, vec![(p, 55 << 4)], keep(h.count - 1))
            } else {
                done(out, false, Vec::new(), h.count)
            }
        }
        // dyes: cocoa beans onto the side of a jungle log, bone meal (growth: not modelled),
        // the other colours do nothing
        351 if modify => match h.damage & 15 {
            15 => out,
            3 => {
                if clicked != 17 || w.meta(c.pos) & 3 != 3 || c.face < 2 {
                    return done(out, false, Vec::new(), h.count);
                }
                let p = offset(c.pos, c.face);
                if w.raw(p) == 0 {
                    // facing the log (`getStateFromData`: the opposite of the face)
                    let state = 127 << 4 | horizontal_index(opposite(c.face));
                    done(out, true, vec![(p, state)], keep(h.count - 1))
                } else {
                    done(out, true, Vec::new(), h.count)
                }
            }
            _ => done(out, false, Vec::new(), h.count),
        },
        // hoes till grass and dirt with air above (the client only plays the sound)
        290..=294 if modify => {
            let tills = c.face != 0
                && w.raw(offset(c.pos, 1)) == 0
                && (clicked == 2 || (clicked == 3 && w.meta(c.pos) <= 1));
            done(out, tills, Vec::new(), h.count)
        }
        // paintings and item frames go on side faces (the entity is the server's)
        321 | 389 if modify => {
            if c.face < 2 {
                done(out, false, Vec::new(), h.count)
            } else {
                out.used = Some(true);
                out.placed = Some(Vec::new());
                out
            }
        }
        // signs: on a solid block's top or side, into a replaceable spot with no cactus beside
        // (the client only answers; the server places it)
        323 if modify => {
            let solid = w.props(c.pos).is_some_and(|v| v.material.solid);
            if c.face == 0 || !solid {
                return done(out, false, Vec::new(), h.count);
            }
            let p = offset(c.pos, c.face);
            let cactus = [2, 3, 4, 5].iter().any(|&d| w.id(offset(p, d)) == 81);
            let ok = !cactus && w.replaceable_material(p);
            done(out, ok, Vec::new(), h.count)
        }
        // doors on a top face: both halves, the hinge from the blocks beside
        324 | 330 | 427..=431 if modify => {
            if c.face != 1 {
                return done(out, false, Vec::new(), h.count);
            }
            let block: u16 = match h.id {
                324 => 64,
                330 => 71,
                i => 193 + (i - 427),
            };
            let p = match clicked_replaceable(w, c.pos) {
                Some(true) => c.pos,
                Some(false) => offset(c.pos, 1),
                None => return out,
            };
            let up = offset(p, 1);
            let ok = p[1] < 255
                && w.opaque_top(offset(p, 0))
                && w.replaceable_material(p)
                && w.replaceable_material(up);
            if !ok {
                return done(out, false, Vec::new(), h.count);
            }
            // `Direction.fromRotation(yaw)`
            let facing =
                [3u8, 4, 2, 5][((f64::from(c.yaw) / 90.0 + 0.5).floor() as i32 & 3) as usize];
            let cw = |d: u8| match d {
                2 => 5,
                5 => 3,
                3 => 4,
                _ => 2,
            };
            let right = offset(p, cw(facing));
            let left = offset(p, opposite(cw(facing)));
            let full =
                |q: [i32; 3]| u8::from(w.full_cube_at(q)) + u8::from(w.full_cube_at(offset(q, 1)));
            let door = |q: [i32; 3]| w.id(q) == block || w.id(offset(q, 1)) == block;
            let hinge_right = (door(left) && !door(right)) || full(right) > full(left);
            let lower = block << 4 | horizontal_index(cw(facing));
            let upper = block << 4 | 8 | u16::from(hinge_right);
            done(out, true, vec![(p, lower), (up, upper)], keep(h.count - 1))
        }
        // beds answer true on the client (the server places them)
        355 => done(out, true, Vec::new(), h.count),
        // items that place a block without being block items (`PlaceableItem`): cake,
        // repeaters, comparators, brewing stands, cauldrons, flower pots
        354 | 356 | 379 | 380 | 390 | 404 if modify => {
            let block = match h.id {
                354 => 92,
                356 => 93,
                379 => 117,
                380 => 118,
                390 => 140,
                _ => 149,
            };
            let p = match clicked_replaceable(w, c.pos) {
                Some(true) => c.pos,
                Some(false) => offset(c.pos, c.face),
                None => return out,
            };
            if h.count <= 0 {
                return done(out, false, Vec::new(), h.count);
            }
            let Some(can) = can_place(w, block, p, c.face, &c.player) else {
                return out;
            };
            if !can {
                return done(out, false, Vec::new(), h.count);
            }
            let state = match block {
                93 | 149 => block << 4 | horizontal_index(opposite(c.horizontal())),
                b => b << 4,
            };
            done(out, true, vec![(p, state)], keep(h.count - 1))
        }
        // flint and steel: true for a player who may modify (the fire it sets is checked by the
        // fire block at once: not modelled; the stack's damage changes after the packet)
        259 if modify => {
            out.used = Some(true);
            out
        }
        // skulls: not on a bottom face; a replaceable spot or a solid block's face, then the
        // skull's spot replaceable (the client only answers)
        397 if modify => {
            if c.face == 0 {
                return done(out, false, Vec::new(), h.count);
            }
            let p = match clicked_replaceable(w, c.pos) {
                Some(true) => c.pos,
                Some(false) => {
                    if !w.props(c.pos).is_some_and(|v| v.material.solid) {
                        return done(out, false, Vec::new(), h.count);
                    }
                    offset(c.pos, c.face)
                }
                None => return out,
            };
            done(out, w.replaceable_material(p), Vec::new(), h.count)
        }
        // armor stands: not on a bottom face, two free blocks, no entity there (the player is
        // the one entity known here)
        416 if c.face == 0 => done(out, false, Vec::new(), h.count),
        416 if modify => {
            let p = match clicked_replaceable(w, c.pos) {
                Some(true) => c.pos,
                Some(false) => offset(c.pos, c.face),
                None => return out,
            };
            let free = |q: [i32; 3]| w.id(q) == 0 || clicked_replaceable(w, q) == Some(true);
            if !free(p) || !free(offset(p, 1)) {
                return done(out, false, Vec::new(), h.count);
            }
            let (x, y, z) = (f64::from(p[0]), f64::from(p[1]), f64::from(p[2]));
            let pl = &c.player;
            if pl.max_x > x
                && pl.min_x < x + 1.0
                && pl.max_y > y
                && pl.min_y < y + 2.0
                && pl.max_z > z
                && pl.min_z < z + 1.0
            {
                return done(out, false, Vec::new(), h.count);
            }
            // other entities in the box are not known here
            out
        }
        // a player who may not modify the world: the uses above that need it fail
        259 | 397 | 416 if c.mode == Mode::Adventure && !h.nbt => {
            done(out, false, Vec::new(), h.count)
        }
        _ => out,
    }
}

/// `ChestBlock.canBePlacedAtPos` beside chests of the same kind (`at`: block ids): at most
/// one of them, and that one with no chest of the kind beside it.
pub(crate) fn chest_fits(at: impl Fn([i32; 3]) -> u16, block: u16, p: [i32; 3]) -> bool {
    let mut n = 0;
    for d in [4u8, 5, 2, 3] {
        let q = offset(p, d);
        if at(q) == block {
            if [2u8, 3, 4, 5].iter().any(|&e| at(offset(q, e)) == block) {
                return false;
            }
            n += 1;
        }
    }
    n <= 1
}

/// The player's box overlaps the unit cube at `p` (`hasEntityIn` of a full block).
fn player_in_cube(player: &crate::Aabb, p: [i32; 3]) -> bool {
    let (x, y, z) = (f64::from(p[0]), f64::from(p[1]), f64::from(p[2]));
    player.max_x > x
        && player.min_x < x + 1.0
        && player.max_y > y
        && player.min_y < y + 1.0
        && player.max_z > z
        && player.min_z < z + 1.0
}

/// Slab items (`StoneSlabItem`): onto a matching half they make the double slab.
fn slab(w: &View<'_>, c: &Click, h: Held, mut out: Outcome) -> Outcome {
    let block = h.id;
    let double = match block {
        44 => 43,
        126 => 125,
        _ => 181,
    };
    let variant = (h.damage as u16) & 7;
    let same = |p: [i32; 3]| w.id(p) == block && w.meta(p) & 7 == variant;
    let joins_clicked = same(c.pos) && {
        let top = w.meta(c.pos) & 8 != 0;
        (c.face == 1 && !top) || (c.face == 0 && top)
    };
    let next = offset(c.pos, c.face);
    // `canPlaceItemBlock`
    let can = if joins_clicked || same(next) {
        true
    } else {
        let (p, face) = if w.id(c.pos) == 78 {
            (c.pos, 1)
        } else {
            match clicked_replaceable(w, c.pos) {
                Some(true) => (c.pos, c.face),
                Some(false) => (next, c.face),
                None => return out,
            }
        };
        match can_place(w, block, p, face, &c.player) {
            Some(b) => b,
            None => return out,
        }
    };
    out.block_packet = Some(can);
    if !can {
        out.used = Some(false);
        out.placed = Some(Vec::new());
        out.count_after = Some(h.count);
        return out;
    }
    if h.count <= 0 {
        out.used = Some(false);
        out.placed = Some(Vec::new());
        out.count_after = Some(h.count);
        return out;
    }
    if c.mode == Mode::Adventure {
        return out;
    }
    let keep = |n: i32| if c.mode == Mode::Creative { h.count } else { n };
    // the double slab (only with nothing in its cube; the click is taken either way)
    for (joins, p) in [(joins_clicked, c.pos), (!joins_clicked && same(next), next)] {
        if joins {
            out.used = Some(true);
            if player_in_cube(&c.player, p) {
                out.placed = Some(Vec::new());
                out.count_after = Some(h.count);
            } else {
                out.placed = Some(vec![(p, double << 4 | variant)]);
                out.count_after = Some(keep(h.count - 1));
            }
            return out;
        }
    }
    // a single slab: the half from the face and the hit
    let p = match clicked_replaceable(w, c.pos) {
        Some(true) => c.pos,
        Some(false) => next,
        None => return out,
    };
    let Some(can) = can_place(w, block, p, c.face, &c.player) else {
        return out;
    };
    out.used = Some(can);
    if !can {
        out.placed = Some(Vec::new());
        out.count_after = Some(h.count);
        return out;
    }
    if h.nbt {
        return out;
    }
    let top = c.face == 0 || (c.face != 1 && c.cursor[1] > 0.5);
    out.placed = Some(vec![(p, block << 4 | variant | if top { 8 } else { 0 })]);
    out.count_after = Some(keep(h.count - 1));
    out
}
