//! What the 1.12.2 client does with one hand's right click on a block
//! (`ClientPlayerInteractionManager.interactBlock`, `method_13842`, and the held item's `use`):
//! whether the `block_place` packet is written, whether the click succeeds (the client then
//! swings; otherwise it uses the main hand's item in the air, then tries the off hand), the
//! blocks the client sets and the stack's count after. `None` where these rules do not decide
//! it. Proven against the real client (oracle `place.jsonl.gz`, `tests/oracle_place_1_12.rs`).
//!
//! Directions are vanilla's ids (0 down, 1 up, 2 north, 3 south, 4 west, 5 east); states are
//! raw `id << 4 | meta`. Not all of the 1.8.9 rules are ported yet: the rest answers `None`.

use super::{BlockState, Face, FaceShape, StateFlags};

pub use crate::place::{Click, Extra, Held, Mode, Outcome};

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

fn face_of(d: u8) -> Face {
    [
        Face::Down,
        Face::Up,
        Face::North,
        Face::South,
        Face::West,
        Face::East,
    ][usize::from(d.min(5))]
}

/// `Entity.getHorizontalDirection` as a direction id (2 north, 3 south, 4 west, 5 east).
fn horizontal(c: &Click) -> u8 {
    let i = ((c.yaw * 4.0 / 360.0) as f64 + 0.5).floor() as i32 & 3;
    [3, 4, 2, 5][i as usize]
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
    fn state(&self, p: [i32; 3]) -> Option<BlockState> {
        BlockState::from_raw(self.raw(p))
    }
    fn material(&self, p: [i32; 3]) -> Option<super::Material> {
        self.state(p).map(|s| s.block().material())
    }
    fn material_is(&self, p: [i32; 3], name: &str) -> bool {
        self.material(p).is_some_and(|m| m.name == name)
    }
    fn replaceable_material(&self, p: [i32; 3]) -> bool {
        self.material(p).is_some_and(|m| m.replaceable)
    }
    fn solid_material(&self, p: [i32; 3]) -> bool {
        self.material(p).is_some_and(|m| m.solid)
    }
    fn flag(&self, p: [i32; 3], f: StateFlags) -> bool {
        self.state(p).is_some_and(|s| s.flags().contains(f))
    }
    /// `BlockState.isTopSolid` (`method_11739`).
    fn top_solid(&self, p: [i32; 3]) -> bool {
        self.flag(p, StateFlags::TOP_SOLID)
    }
    /// `getBlockFaceShape(world, p, d) == SOLID`.
    fn face_solid(&self, p: [i32; 3], d: u8) -> bool {
        self.state(p)
            .is_some_and(|s| s.face_shape(face_of(d)) == FaceShape::Solid)
    }
}

/// `Block.isExceptionBlockForAttaching` (`method_14308`).
fn attach_exception(id: u16) -> bool {
    matches!(
        id,
        219..=234 | 18 | 161 | 96 | 167 | 138 | 118 | 20 | 89 | 79 | 169 | 95
    )
}

/// `Block.isExceptBlockForAttachWithPiston` (`method_14309`).
fn attach_exception_piston(id: u16) -> bool {
    attach_exception(id) || matches!(id, 33 | 29 | 34)
}

/// `emitsRedstonePower` of the blocks with a solid face.
fn power_source(id: u16) -> bool {
    matches!(id, 152 | 218)
}

/// `AbstractButtonBlock.canHoldButton(p, d)` (also levers).
fn holds_button(w: &View<'_>, p: [i32; 3], d: u8) -> bool {
    let s = offset(p, d ^ 1);
    let id = w.id(s);
    let solid = w.face_solid(s, d);
    if d == 1 {
        id == 154 || (!attach_exception(id) && solid)
    } else {
        !attach_exception_piston(id) && solid
    }
}

/// `TorchBlock.canBePlacedAt(p, d)`.
fn torch_at(w: &View<'_>, p: [i32; 3], d: u8) -> bool {
    let s = offset(p, d ^ 1);
    let id = w.id(s);
    match d {
        1 => {
            let lantern = matches!(id, 209 | 91);
            if w.top_solid(s) {
                !lantern
            } else {
                matches!(id, 85 | 113 | 188..=192 | 20 | 139 | 95) && !lantern
            }
        }
        0 => false,
        _ => !attach_exception_piston(id) && w.face_solid(s, d),
    }
}

/// `LadderBlock.method_14333(q, d)`: the block at `q` holds a ladder placed towards `d`.
fn holds_ladder(w: &View<'_>, q: [i32; 3], d: u8) -> bool {
    let id = w.id(q);
    !attach_exception_piston(id) && w.face_solid(q, d) && !power_source(id)
}

/// `Block.isReplaceable` (`method_8638`) of the clicked block.
fn clicked_replaceable(w: &View<'_>, p: [i32; 3]) -> Option<bool> {
    Some(match w.id(p) {
        0 | 31 | 32 | 106 => true,
        78 => w.meta(p) == 0,
        175 => {
            // the plant's kind is the lower half's (a lone upper half: the default sunflower)
            let lower = if w.meta(p) & 8 != 0 {
                if w.id(offset(p, 0)) == 175 {
                    w.meta(offset(p, 0))
                } else {
                    0
                }
            } else {
                w.meta(p)
            };
            matches!(lower & 7, 2 | 3)
        }
        _ => false,
    })
}

/// The clicked block's client-side `use` with the hand's stack `held` (`Some(true)`: it takes
/// the click), `None` where it reads what is not modelled (an unknown hunger, block entities, op
/// rights).
fn activated(id: u16, meta: u16, held: Option<Held>, mode: Mode, extra: Extra) -> Option<bool> {
    let modify = matches!(mode, Mode::Survival | Mode::Creative);
    Some(match id {
        // screens, containers, beds, signs, note blocks, the dragon egg, beacons, buttons,
        // levers, wooden doors, trapdoors and gates
        23
        | 25
        | 26
        | 54
        | 58
        | 61
        | 62
        | 63
        | 64
        | 68
        | 69
        | 77
        | 96
        | 107
        | 116
        | 117
        | 122
        | 130
        | 138
        | 143
        | 145
        | 146
        | 154
        | 158
        | 183..=187
        | 193..=197
        | 219..=234 => true,
        // iron doors and trapdoors
        71 | 167 => false,
        // repeaters, comparators, daylight detectors: a player who may modify the world
        93 | 94 | 149 | 150 | 151 | 178 => modify,
        // fences take a lead or an empty hand
        85 | 113 | 188..=192 => held.is_none_or(|h| h.id == 420),
        // a jukebox with a record ejects it
        84 => meta & 1 != 0,
        // cake: a bite when the player may eat (`canConsume(false)`), else an empty hand takes it
        // too; unknown hunger: only an empty hand or creative (never eats) are decided
        92 => match extra.can_eat() {
            Some(eats) => eats || held.is_none(),
            None if held.is_none() => true,
            None if matches!(mode, Mode::Creative) => false,
            None => return None,
        },
        // cauldrons (`CauldronBlock.use`): an empty hand, buckets and bottles, a water potion, a
        // banner while there is water; anything else falls through
        118 => match held {
            None => true,
            Some(h) => match h.id {
                325 | 326 | 374 => true,
                // a potion without NBT is no water potion
                373 if h.nbt => return None,
                425 => meta & 3 > 0,
                _ => false,
            },
        },
        // TNT lit by flint and steel or a fire charge changes the stack before the packet
        46 if held.is_some_and(|h| h.id == 259 || h.id == 385) => return None,
        // flower pots read their block entity; command and structure blocks the op rights
        140 => return None,
        137 | 210 | 211 | 255 => {
            if mode == Mode::Creative {
                return None;
            }
            false
        }
        _ => false,
    })
}

/// `Block.canBePlacedAdjacent(p, face)` of `block` (the block's own placement rules; the
/// default: the spot's material is replaceable), `None` when not modelled.
fn can_replace(w: &View<'_>, block: u16, p: [i32; 3], face: u8) -> Option<bool> {
    let below = offset(p, 0);
    let here = w.replaceable_material(p);
    let plant_soil = |q: [i32; 3]| matches!(w.id(q), 2 | 3 | 60);
    Some(match block {
        // plants on grass, dirt or farmland; dead bushes on sand, terracotta or dirt
        6 | 31 | 37 | 38 => here && plant_soil(below),
        32 => here && matches!(w.id(below), 12 | 172 | 159 | 3),
        // mushrooms: on mycelium or podzol; else a full block below and the light (not modelled)
        39 | 40 => {
            if !here {
                false
            } else if w.id(below) == 110 || (w.id(below) == 3 && w.meta(below) == 2) {
                true
            } else if !w.flag(below, StateFlags::FULL_BLOCK) {
                false
            } else {
                return None;
            }
        }
        // torches: any side or the top to hang on
        50 | 75 | 76 => here && [1, 2, 3, 4, 5].iter().any(|&d| torch_at(w, p, d)),
        // levers and buttons: the clicked face's block
        69 | 77 | 143 => holds_button(w, p, face),
        // ladders: any horizontal neighbour, checked with the clicked face
        65 => [4, 5, 2, 3]
            .iter()
            .any(|&d| holds_ladder(w, offset(p, d), face)),
        // rails, repeaters, comparators, flower pots, pumpkins: a solid top below
        27 | 28 | 66 | 157 => w.top_solid(below),
        93 | 149 | 140 | 86 | 91 => here && w.top_solid(below),
        // redstone wire
        55 => w.top_solid(below) || w.id(below) == 89,
        // pressure plates: a solid top or a fence below
        70 | 72 | 147 | 148 => w.top_solid(below) || matches!(w.id(below), 85 | 113 | 188..=192),
        // carpet: anything but air below; cake and fence gates: a solid material below
        171 => here && w.id(below) != 0,
        92 => here && w.solid_material(below),
        107 | 183..=187 => w.solid_material(below) && here,
        // cactus: no solid or lava side, on cactus or on sand without a fluid above
        81 => {
            here && [2, 3, 4, 5].iter().all(|&d| {
                let q = offset(p, d);
                !w.solid_material(q) && !w.material_is(q, "lava")
            }) && (w.id(below) == 81
                || (w.id(below) == 12 && !w.material(offset(p, 1)).is_some_and(|m| m.liquid)))
        }
        // lily pads: on still water (the water block, any level) or ice
        111 => here && (w.id(below) == 9 || w.material_is(below, "ice")),
        // double plants: a plant's ground below and air above
        175 => here && plant_soil(below) && w.id(offset(p, 1)) == 0,
        // vines: a side face, a solid face behind; above air, a vine or a solid bottom
        106 => {
            if face < 2 {
                false
            } else {
                let on = |q: [i32; 3], d: u8| {
                    w.face_solid(q, d)
                        && !matches!(w.id(q), 219..=234 | 138 | 118 | 20 | 95 | 33 | 29 | 34 | 96)
                };
                let up = offset(p, 1);
                on(offset(p, face ^ 1), face) && (matches!(w.id(up), 0 | 106) || on(up, 1))
            }
        }
        // tripwire hooks: a side face against a solid face that is no power source
        131 => {
            let s = offset(p, face ^ 1);
            face >= 2
                && !attach_exception_piston(w.id(s))
                && w.face_solid(s, face)
                && !power_source(w.id(s))
        }
        // trapdoors and end rods go anywhere replaceable
        96 | 167 | 198 => true,
        // snow layers: not on ice or barriers; on a solid top face, leaves or a full layer
        78 => {
            let id = w.id(below);
            !matches!(id, 79 | 174 | 166)
                && (w.face_solid(below, 1)
                    || w.material_is(below, "foliage")
                    || (id == 78 && w.meta(below) == 7))
        }
        // standing banners: no cactus beside
        176 => {
            here && [2, 3, 4, 5]
                .iter()
                .all(|&d| !w.material_is(offset(p, d), "cactus"))
        }
        // chests: at most one chest of the kind beside, and that one not double already
        54 | 146 => here && chest_fits(w, block, p),
        // sugar cane: on sugar cane, or on grass, dirt or sand beside water
        83 => {
            let id = w.id(below);
            id == 83
                || (matches!(id, 2 | 3 | 12)
                    && [2, 3, 4, 5].iter().any(|&d| {
                        let q = offset(below, d);
                        w.material_is(q, "water") || w.id(q) == 212
                    }))
        }
        // the blocks with own rules not ported yet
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
        | 94
        | 104
        | 105
        | 115
        | 118
        | 122
        | 127
        | 132
        | 141
        | 142
        | 144
        | 150
        | 177
        | 193..=197
        | 199
        | 200
        | 207
        | 209
        | 211
        | 217 => return None,
        _ => here,
    })
}

/// `ChestBlock.canBePlacedAtPos` beside chests of the same kind: at most one of them, and that
/// one with no chest of the kind beside it.
fn chest_fits(w: &View<'_>, block: u16, p: [i32; 3]) -> bool {
    let mut n = 0;
    for d in [4u8, 5, 2, 3] {
        let q = offset(p, d);
        if w.id(q) == block {
            if [2u8, 3, 4, 5].iter().any(|&e| w.id(offset(q, e)) == block) {
                return false;
            }
            n += 1;
        }
    }
    n <= 1
}

/// The default state's collision box at `p` overlaps the player (`hasEntityIn`); `None` when
/// the box depends on the neighbours and the player is near the cell.
fn blocked_by_player(block: u16, p: [i32; 3], player: &crate::Aabb) -> Option<bool> {
    let b = super::Block::from_id(u8::try_from(block).ok()?)?;
    let (x, y, z) = (f64::from(p[0]), f64::from(p[1]), f64::from(p[2]));
    if b.shape_dependency() != crate::ShapeDependency::None || matches!(block, 54 | 146) {
        let near = player.max_x > x
            && player.min_x < x + 1.0
            && player.max_y > y
            && player.min_y < y + 1.5
            && player.max_z > z
            && player.min_z < z + 1.0;
        return if near { None } else { Some(false) };
    }
    // the default state's box (a facing block's default may be no registered meta: the first
    // registered one)
    let state = (0..16)
        .map(|m| b.with_meta(m))
        .find(|s| s.is_registered())?;
    Some(state.shape().iter().any(|s| {
        player.max_x > x + s.min_x
            && player.min_x < x + s.max_x
            && player.max_y > y + s.min_y
            && player.min_y < y + s.max_y
            && player.max_z > z + s.min_z
            && player.min_z < z + s.max_z
    }))
}

/// `World.mayPlace(block, p, false, face, null)` (`method_8493`).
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
    if blocked_by_player(block, p, player)? {
        return Some(false);
    }
    // an anvil also goes on decorations
    if block == 145 && w.material_is(p, "decoration") {
        return Some(true);
    }
    if !w.replaceable_material(p) {
        return Some(false);
    }
    can_replace(w, block, p, face)
}

/// The state `block` is placed with from data `meta` at `p` (`getStateFromData`, then
/// `onPlaced`), when it is a single block known here.
fn placed_state(w: &View<'_>, c: &Click, block: u16, meta: u16) -> Option<u16> {
    let axis = match c.face {
        0 | 1 => 0,
        4 | 5 => 4,
        _ => 8,
    };
    Some(match block {
        b if simple_state(b) => b << 4 | if variants(b) { meta } else { 0 },
        // logs (acacia / dark oak: two variants), the variant with the clicked face's axis
        17 => 17 << 4 | (meta & 3) | axis,
        162 if meta & 3 <= 1 => 162 << 4 | (meta & 3) | axis,
        // hay, purpur pillars, bone blocks: the axis only
        170 | 202 | 216 => block << 4 | axis,
        // carpet: its colour
        171 => 171 << 4 | meta,
        // pumpkins and jack o'lanterns face the player
        86 | 91 => block << 4 | horizontal_index(horizontal(c) ^ 1),
        // fence gates face the player's facing
        107 | 183..=187 => block << 4 | horizontal_index(horizontal(c)),
        // rails, plates: their plain state (rails' shape is the server's)
        27 | 28 | 66 | 157 | 70 | 72 | 147 | 148 => block << 4,
        // cactus, mushrooms, lily pads
        81 | 39 | 40 | 111 => block << 4,
        _ => {
            let _ = w;
            return None;
        }
    })
}

/// What the 1.12.2 client does with one hand's right click `c` (`c.held`: that hand's stack;
/// `off_hand_empty` with `c.held` empty: both hands are empty, for the sneaking rule).
#[must_use]
pub fn right_click(c: &Click, off_hand_empty: bool, at: &dyn Fn([i32; 3]) -> u16) -> Outcome {
    right_click_with(c, off_hand_empty, Extra::default(), at)
}

/// [`right_click`] with what the rules read besides the click (`extra`: the hunger for cake).
#[must_use]
pub fn right_click_with(
    c: &Click,
    off_hand_empty: bool,
    extra: Extra,
    at: &dyn Fn([i32; 3]) -> u16,
) -> Outcome {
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
    if !c.sneaking || (c.held.is_none() && off_hand_empty) {
        match activated(clicked, w.meta(c.pos), c.held, c.mode, extra) {
            Some(true) => {
                let toggled = crate::place::toggled(
                    c.pos,
                    w.raw(c.pos),
                    || w.raw(offset(c.pos, 0)),
                    horizontal_index(horizontal(c)),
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
                    return out;
                }
                // what the client itself changes: a cake bite (the last one removes it); a
                // cauldron changes nothing on the client
                let placed = match clicked {
                    92 => extra.can_eat().map(|eats| {
                        let bites = w.meta(c.pos) & 7;
                        match (eats, bites) {
                            (false, _) => Vec::new(),
                            (true, 6..) => vec![(c.pos, 0)],
                            (true, b) => vec![(c.pos, 92 << 4 | (b + 1))],
                        }
                    }),
                    118 => Some(Vec::new()),
                    _ => None,
                };
                if placed.is_some() {
                    out.placed = placed;
                    out.count_after = c.held.map(|h| h.count);
                }
                return out;
            }
            Some(false) => {}
            None => return out,
        }
    }
    let Some(h) = c.held else {
        out.block_packet = Some(true);
        out.used = Some(false);
        out.placed = Some(Vec::new());
        return out;
    };
    if h.id >= 256 {
        out.block_packet = Some(true);
        if !own_use(h.id) {
            out.used = Some(false);
            return out;
        }
        return item_use(&w, c, h, out);
    }
    let block = h.id;
    // slabs, snow layers, banners' own placements: not ported yet
    if matches!(block, 44 | 126 | 182 | 205 | 78) {
        return out;
    }
    // `canPlaceItemBlock` (snow layers take the face as up)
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
    out.block_packet = Some(can);
    if !can {
        out.used = Some(false);
        out.placed = Some(Vec::new());
        out.count_after = Some(h.count);
        return out;
    }
    // command and structure blocks: FAIL for a player who may not use them (creative: the op
    // rights decide, not modelled)
    if matches!(block, 137 | 210 | 211 | 255) {
        if c.mode == Mode::Creative {
            return out;
        }
        out.used = Some(false);
        out.placed = Some(Vec::new());
        out.count_after = Some(h.count);
        return out;
    }
    // `use`: the clicked block decides again (no snow special)
    let p = match clicked_replaceable(&w, c.pos) {
        Some(true) => c.pos,
        Some(false) => offset(c.pos, c.face),
        None => return out,
    };
    // an empty stack; adventure mode without CanPlaceOn (`canModify`)
    if h.count <= 0 || (c.mode == Mode::Adventure && !h.nbt) {
        out.used = Some(false);
        out.placed = Some(Vec::new());
        out.count_after = Some(h.count);
        return out;
    }
    if c.mode == Mode::Adventure {
        return out;
    }
    let Some(can) = can_place(&w, block, p, c.face, &c.player) else {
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
    let meta = (h.damage as u16) & 15;
    let Some(state) = placed_state(&w, c, block, meta) else {
        return out;
    };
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

/// The use on a block of the items with their own (`own_use`), where modelled; `out` has the
/// block packet already (these are no block items: no `canPlaceItemBlock` before it).
fn item_use(w: &View<'_>, c: &Click, h: Held, mut out: Outcome) -> Outcome {
    // `canModify`: adventure mode without CanPlaceOn fails, with it: not modelled
    let modify = match c.mode {
        Mode::Survival | Mode::Creative => Some(true),
        _ if h.nbt => None,
        _ => Some(false),
    };
    let clicked = w.id(c.pos);
    let keep = |n: i32| if c.mode == Mode::Creative { h.count } else { n };
    // `used`; `placed` / `count`: the click's whole effect when it succeeded
    let done = |mut o: Outcome, used: bool, placed: Vec<([i32; 3], u16)>, count: i32| {
        o.used = Some(used);
        if used {
            o.placed = Some(placed);
            o.count_after = Some(count);
        }
        o
    };
    let fail = |o: Outcome| done(o, false, Vec::new(), h.count);
    let spot = |p: [i32; 3], face: u8| match clicked_replaceable(w, p) {
        Some(true) => Some(p),
        Some(false) => Some(offset(p, face)),
        None => None,
    };
    // the banner is a block item: `canPlaceItemBlock` of the standing banner first
    if h.id == 425 {
        let p = if clicked == 78 {
            c.pos
        } else {
            let Some(p) = spot(c.pos, c.face) else {
                return Outcome::default();
            };
            p
        };
        let Some(can) = can_place(w, 176, p, 1, &c.player) else {
            return Outcome::default();
        };
        out.block_packet = Some(can);
        if !can {
            return fail(out);
        }
    }
    match h.id {
        // banners: like signs (the standing banner's rule: no cactus beside)
        425 => {
            let rep = clicked_replaceable(w, c.pos) == Some(true);
            if c.face == 0 || !(w.solid_material(c.pos) || rep) || (rep && c.face != 1) {
                return fail(out);
            }
            let Some(m) = modify else { return out };
            let p = offset(c.pos, c.face);
            let ok = can_replace(w, 176, p, c.face);
            match ok {
                None => out,
                Some(ok) => done(out, m && ok, Vec::new(), h.count),
            }
        }
        // beds, spawn eggs, fire charges, fireworks: SUCCESS on the client at once (the server
        // does the rest)
        355 | 383 | 385 | 401 => done(out, true, Vec::new(), h.count),
        // leads on fences, records into an empty jukebox (else PASS)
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
        // minecarts on rails (the client takes one off the stack)
        328 | 342 | 343 | 407 | 408 | 422 => {
            let rail = matches!(clicked, 27 | 28 | 66 | 157);
            done(out, rail, Vec::new(), keep(h.count - 1))
        }
        // the eye of ender into an end portal frame without one
        381 => match modify {
            None => out,
            Some(m) => done(
                out,
                m && clicked == 120 && w.meta(c.pos) & 4 == 0,
                Vec::new(),
                h.count,
            ),
        },
        // flint and steel: SUCCESS for a player who may modify (the fire it sets is checked by
        // the fire block at once: not modelled)
        259 => match modify {
            None => out,
            Some(false) => fail(out),
            Some(true) => {
                out.used = Some(true);
                out
            }
        },
        // seeds and crops on their soil's top with air above
        295 | 361 | 362 | 372 | 391 | 392 | 435 => {
            let Some(m) = modify else { return out };
            let (soil, crop) = match h.id {
                295 => (60, 59),
                361 => (60, 104),
                362 => (60, 105),
                372 => (88, 115),
                391 => (60, 141),
                392 => (60, 142),
                _ => (60, 207),
            };
            let up = offset(c.pos, 1);
            if m && c.face == 1 && clicked == soil && w.id(up) == 0 {
                done(out, true, vec![(up, crop << 4)], keep(h.count - 1))
            } else {
                fail(out)
            }
        }
        // redstone dust: `mayPlace` of the block already there, then the wire's support
        331 => {
            let Some(m) = modify else { return out };
            let Some(p) = spot(c.pos, c.face) else {
                return out;
            };
            if !m {
                return fail(out);
            }
            let Some(may) = can_place(w, w.id(p), p, c.face, &c.player) else {
                return out;
            };
            let below = offset(p, 0);
            if may && (w.top_solid(below) || w.id(below) == 89) {
                done(out, true, vec![(p, 55 << 4)], keep(h.count - 1))
            } else {
                fail(out)
            }
        }
        // signs: on a solid block's top or side (a replaceable spot: its top only), into a
        // replaceable spot with no cactus beside; the client only answers
        323 => {
            let rep = clicked_replaceable(w, c.pos) == Some(true);
            let solid = w.solid_material(c.pos);
            if c.face == 0 || !(solid || rep) || (rep && c.face != 1) {
                return fail(out);
            }
            let Some(m) = modify else { return out };
            let p = offset(c.pos, c.face);
            let cactus = [2, 3, 4, 5]
                .iter()
                .any(|&d| w.material_is(offset(p, d), "cactus"));
            done(
                out,
                m && !cactus && w.replaceable_material(p),
                Vec::new(),
                h.count,
            )
        }
        // skulls: not on a bottom face; a solid block or a replaceable spot; the client only
        // answers
        397 => {
            if c.face == 0 {
                return fail(out);
            }
            let p = match clicked_replaceable(w, c.pos) {
                Some(true) => c.pos,
                Some(false) => {
                    if !w.solid_material(c.pos) {
                        return fail(out);
                    }
                    offset(c.pos, c.face)
                }
                None => return out,
            };
            let Some(m) = modify else { return out };
            done(out, m && w.replaceable_material(p), Vec::new(), h.count)
        }
        // armor stands: not on a bottom face, two free blocks, no entity there (the player is
        // the one entity known here)
        416 => {
            if c.face == 0 {
                return fail(out);
            }
            let Some(p) = spot(c.pos, c.face) else {
                return out;
            };
            let Some(m) = modify else { return out };
            if !m {
                return fail(out);
            }
            let free = |q: [i32; 3]| w.id(q) == 0 || clicked_replaceable(w, q) == Some(true);
            if !free(p) || !free(offset(p, 1)) {
                return fail(out);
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
                return fail(out);
            }
            // other entities in the box are not known here
            out
        }
        // hoes till grass, paths and dirt (coarse dirt to dirt) with air above (the block
        // changes on the server)
        290..=294 => {
            let Some(m) = modify else { return out };
            if !m {
                return fail(out);
            }
            let tills = c.face != 0
                && w.id(offset(c.pos, 1)) == 0
                && (matches!(clicked, 2 | 208) || (clicked == 3 && w.meta(c.pos) <= 1));
            if tills {
                out.used = Some(true);
                out
            } else {
                fail(out)
            }
        }
        // doors on a top face: the door's spot (a replaceable spot or the one above), a solid
        // top below and room for both halves (the hinge from the neighbours: not modelled)
        324 | 330 | 427..=431 => {
            if c.face != 1 {
                return fail(out);
            }
            let Some(m) = modify else { return out };
            let p = match clicked_replaceable(w, c.pos) {
                Some(true) => c.pos,
                Some(false) => offset(c.pos, 1),
                None => return out,
            };
            let ok = m
                && p[1] < 255
                && w.top_solid(offset(p, 0))
                && w.replaceable_material(p)
                && w.replaceable_material(offset(p, 1));
            if ok {
                out.used = Some(true);
                out.count_after = Some(keep(h.count - 1));
                out
            } else {
                fail(out)
            }
        }
        // `PlaceableItem`: sugar cane, cake, repeaters, brewing stands, cauldrons, flower pots,
        // comparators
        338 | 354 | 356 | 379 | 380 | 390 | 404 => {
            let block = match h.id {
                338 => 83,
                354 => 92,
                356 => 93,
                379 => 117,
                380 => 118,
                390 => 140,
                _ => 149,
            };
            let Some(p) = spot(c.pos, c.face) else {
                return out;
            };
            let Some(m) = modify else { return out };
            if h.count <= 0 || !m {
                return fail(out);
            }
            let Some(can) = can_place(w, block, p, c.face, &c.player) else {
                return out;
            };
            if !can {
                return fail(out);
            }
            let state = match block {
                93 | 149 => block << 4 | horizontal_index(horizontal(c) ^ 1),
                83 => {
                    out.used = Some(true);
                    return out;
                }
                b => b << 4,
            };
            done(out, true, vec![(p, state)], keep(h.count - 1))
        }
        _ => out,
    }
}

/// Blocks placed as `id << 4 | data` with nothing else changing: single-state full cubes and
/// their data variants.
fn simple_state(block: u16) -> bool {
    const SIMPLE: &[u16] = &[
        1, 3, 4, 5, 7, 12, 13, 14, 15, 16, 19, 20, 21, 22, 24, 25, 35, 41, 42, 45, 47, 48, 49, 56,
        57, 73, 79, 80, 82, 87, 88, 89, 95, 97, 98, 103, 112, 121, 123, 129, 133, 152, 159, 165,
        168, 169, 172, 173, 174, 179, 201, 206, 213, 214, 215, 251, 252,
    ];
    SIMPLE.contains(&block)
}

/// The items (ids 256 and up) whose class has its own use on a block (the oracle's `use`
/// facts); every other item's use passes.
#[must_use]
pub fn own_use(item: u16) -> bool {
    matches!(
        item,
        256 | 259 | 269 | 273 | 277 | 284 | 287 | 290..=295 | 321 | 323 | 324 | 328 | 330
            | 331 | 338 | 342 | 343 | 351 | 354 | 355 | 356 | 361 | 362 | 372 | 379 | 380 | 381
            | 383 | 385 | 389 | 390 | 391 | 392 | 397 | 401 | 404 | 407 | 408 | 416 | 420 | 422
            | 425..=431 | 435 | 2256..=2267
    )
}

/// Items whose use in the air (after a click on a block that did not succeed) is not proven by
/// the air-use oracle: the writable book (its screen needs a window). Nothing after such a use is
/// predicted.
#[must_use]
pub fn air_use_unknown(item: u16) -> bool {
    item == 386
}

/// Block items whose data is the block's metadata (`getMeta(damage) == damage`).
#[must_use]
pub fn variants(item: u16) -> bool {
    matches!(
        item,
        1 | 2
            | 3
            | 5
            | 6
            | 12
            | 17
            | 19
            | 24
            | 31
            | 35
            | 37
            | 38
            | 44
            | 78
            | 95
            | 97
            | 98
            | 106
            | 111
            | 126
            | 139
            | 155
            | 159
            | 160
            | 162
            | 168
            | 171
            | 175
            | 179
            | 182
            | 251
            | 252
    )
}
