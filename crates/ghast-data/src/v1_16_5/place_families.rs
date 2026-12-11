// Included by `place.rs`: the block items whose blocks have their own placement rules, decided
// for the click's result (`BlockItem.place`: the placement state, `canPlaceAt`, the collision
// with the player). The blocks they set are left to the server's update.

/// A block item class with its own placement rules modelled here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Family {
    /// `DoorBlock` (a `TallBlockItem`).
    Door,
    /// `BedBlock`.
    Bed,
    /// `AbstractRailBlock`.
    Rail,
    /// `TrapdoorBlock`.
    Trapdoor,
    /// `FenceGateBlock`.
    FenceGate,
    /// `TorchBlock` / `WallTorchBlock` (also the redstone torch).
    Torch,
    /// `SignBlock` / `WallSignBlock`, `BannerBlock` / `WallBannerBlock`.
    SignOrBanner,
    /// `SkullBlock` / `WallSkullBlock`.
    Skull,
    /// `WallMountedBlock`: levers and buttons.
    WallMounted,
    /// `TripwireHookBlock`.
    TripwireHook,
    /// `LadderBlock`.
    Ladder,
    /// `AbstractRedstoneGateBlock`: repeaters, comparators.
    RedstoneGate,
    /// `AbstractPressurePlateBlock`.
    PressurePlate,
    /// `RedstoneWireBlock` (the redstone item).
    RedstoneWire,
}

impl Family {
    fn of(item: &str) -> Option<Self> {
        Some(match item {
            i if i.ends_with("_door") => Self::Door,
            i if i.ends_with("_bed") => Self::Bed,
            "rail" | "powered_rail" | "detector_rail" | "activator_rail" => Self::Rail,
            i if i.ends_with("_trapdoor") => Self::Trapdoor,
            i if i.ends_with("_fence_gate") => Self::FenceGate,
            "torch" | "soul_torch" | "redstone_torch" => Self::Torch,
            i if i.ends_with("_sign") || i.ends_with("_banner") => Self::SignOrBanner,
            i if i.ends_with("_skull") || i.ends_with("_head") => Self::Skull,
            "lever" => Self::WallMounted,
            i if i.ends_with("_button") => Self::WallMounted,
            "tripwire_hook" => Self::TripwireHook,
            "ladder" => Self::Ladder,
            "repeater" | "comparator" => Self::RedstoneGate,
            i if i.ends_with("_pressure_plate") => Self::PressurePlate,
            "redstone" => Self::RedstoneWire,
            _ => return None,
        })
    }
}

/// A direction id as a [`super::Side`].
fn side(d: u8) -> super::Side {
    match d {
        0 => super::Side::Down,
        1 => super::Side::Up,
        2 => super::Side::North,
        3 => super::Side::South,
        4 => super::Side::West,
        _ => super::Side::East,
    }
}

/// A horizontal direction id's name as a `facing` value.
fn facing_name(d: u8) -> &'static str {
    match d {
        2 => "north",
        3 => "south",
        4 => "west",
        _ => "east",
    }
}

/// `Entity.getHorizontalFacing` (`Direction.fromRotation(yaw)`) as a direction id.
fn player_facing(yaw: f32) -> u8 {
    [3u8, 4, 2, 5][((f64::from(yaw) / 90.0 + 0.5).floor() as i64 & 3) as usize]
}

/// The up face of the block's sides shape (`getSidesShape(...).getFace(UP)`) as xz rectangles
/// `[x0, z0, x1, z1]`: the collision boxes crossing the top layer (leaves: none; snow: its
/// layers' height; soul sand: a full cube).
fn up_face(s: BlockState) -> Vec<[f64; 4]> {
    let n = name(s);
    if n.ends_with("_leaves") {
        return Vec::new();
    }
    if n == "soul_sand" {
        return vec![[0.0, 0.0, 1.0, 1.0]];
    }
    if n == "snow" {
        let full = super::Property::from_name("layers").and_then(|p| s.get(p)) == Some("8");
        return if full {
            vec![[0.0, 0.0, 1.0, 1.0]]
        } else {
            Vec::new()
        };
    }
    s.shape()
        .iter()
        .filter(|b| b.min_y <= 0.999_999_9 && 0.999_999_9 < b.max_y)
        .map(|b| [b.min_x, b.min_z, b.max_x, b.max_z])
        .collect()
}

/// The rectangles cover `region` except `hole` (`VoxelShapes.matchesAnywhere(face, region,
/// ONLY_SECOND)` is false).
fn covers(rects: &[[f64; 4]], region: [f64; 4], hole: Option<[f64; 4]>) -> bool {
    let mut xs = vec![region[0], region[2]];
    let mut zs = vec![region[1], region[3]];
    for r in rects.iter().chain(hole.iter()) {
        xs.extend([r[0], r[2]]);
        zs.extend([r[1], r[3]]);
    }
    xs.sort_by(f64::total_cmp);
    zs.sort_by(f64::total_cmp);
    xs.dedup();
    zs.dedup();
    let inside = |r: &[f64; 4], x: f64, z: f64| r[0] < x && x < r[2] && r[1] < z && z < r[3];
    for w in xs.windows(2) {
        for v in zs.windows(2) {
            let (x, z) = ((w[0] + w[1]) / 2.0, (v[0] + v[1]) / 2.0);
            if !inside(&region, x, z) || hole.is_some_and(|h| inside(&h, x, z)) {
                continue;
            }
            if !rects.iter().any(|r| inside(r, x, z)) {
                return false;
            }
        }
    }
    true
}

/// `Block.sideCoversSmallSquare(world, pos, UP)` (`SideShapeType.CENTER`).
fn top_center(s: BlockState) -> bool {
    covers(&up_face(s), [0.4375, 0.4375, 0.5625, 0.5625], None)
}

/// `Block.hasTopRim(world, pos)` (`SideShapeType.RIGID`).
fn top_rim(s: BlockState) -> bool {
    covers(
        &up_face(s),
        [0.0, 0.0, 1.0, 1.0],
        Some([0.125, 0.125, 0.875, 0.875]),
    )
}

/// The click's result for a block item of family `f` (see the file's header).
fn family_place(
    c: &Click,
    extra: Extra,
    f: Family,
    block: super::Block,
    h: Held,
    state: &dyn Fn([i32; 3]) -> Option<BlockState>,
) -> Outcome {
    let out = Outcome::default();
    let Some(item) = Item::from_id(h.id) else {
        return out;
    };
    let iname = item.info().name;
    if h.count <= 0 {
        return out;
    }
    let fail = || Outcome {
        result: Some(Use::Fail),
        placed: Some(Vec::new()),
        count_after: Some(h.count),
    };
    let success = || Outcome {
        result: Some(Use::Success),
        placed: None,
        count_after: Some(if c.mode == Mode::Creative {
            h.count
        } else {
            h.count - 1
        }),
    };
    let decide = |ok: Option<bool>| match ok {
        Some(true) => success(),
        Some(false) => fail(),
        None => Outcome::default(),
    };
    // `ItemPlacementContext`: the clicked block replaced, else the spot beside the face
    let Some(clicked) = state(c.pos) else {
        return out;
    };
    let Some(existing) = can_replace(clicked, iname) else {
        return out;
    };
    let p = if existing {
        c.pos
    } else {
        offset(c.pos, c.face)
    };
    if !(0..256).contains(&p[1]) {
        return out;
    }
    if !existing {
        match state(p).and_then(|t| can_replace(t, iname)) {
            None => return out,
            Some(false) => return fail(),
            Some(true) => {}
        }
    }
    // `World.canPlace` against the player for every candidate state: decided when all or none
    // of them overlap it
    let (x, y, z) = (f64::from(p[0]), f64::from(p[1]), f64::from(p[2]));
    let pl = &c.player;
    let hits = |st: BlockState| {
        st.shape().iter().any(|b| {
            pl.max_x > x + b.min_x
                && pl.min_x < x + b.max_x
                && pl.max_y > y + b.min_y
                && pl.min_y < y + b.max_y
                && pl.max_z > z + b.min_z
                && pl.min_z < z + b.max_z
        })
    };
    let clear = |states: &mut dyn Iterator<Item = BlockState>| -> Option<bool> {
        let (mut any, mut all, mut n) = (false, true, 0);
        for st in states {
            let h = hits(st);
            any |= h;
            all &= h;
            n += 1;
        }
        if n == 0 || any != all {
            None
        } else {
            Some(!any)
        }
    };
    let prop = |s: BlockState, p: &str| super::Property::from_name(p).and_then(|p| s.get(p));
    let at = |d: u8| state(offset(p, d));
    // a horizontal or any neighbour's face towards `p` is a full solid square
    let full_toward = |d: u8| at(d).map(|n| n.side_solid_full_square(side(d ^ 1)));
    let any_of = |ds: &[u8], f: &dyn Fn(u8) -> Option<bool>| -> Option<bool> {
        let mut r = Some(false);
        for &d in ds {
            match f(d) {
                Some(true) => return Some(true),
                Some(false) => {}
                None => r = None,
            }
        }
        r
    };
    let below = at(0);
    let ok = match f {
        Family::Door => {
            let Some(yaw) = extra.yaw else { return out };
            // the upper half's spot must take the door; the lower one stands on a full top
            if p[1] >= 255 {
                return fail();
            }
            match at(1).and_then(|u| can_replace(u, iname)) {
                None => return out,
                Some(false) => return fail(),
                Some(true) => {}
            }
            match below.map(|b| b.side_solid_full_square(super::Side::Up)) {
                None => return out,
                Some(false) => return fail(),
                Some(true) => {}
            }
            let facing = facing_name(player_facing(yaw));
            clear(&mut block.states().filter(|s| {
                prop(*s, "facing") == Some(facing) && prop(*s, "half") == Some("lower")
            }))
        }
        Family::Bed => {
            let Some(yaw) = extra.yaw else { return out };
            let d = player_facing(yaw);
            match state(offset(p, d)).and_then(|t| can_replace(t, iname)) {
                None => return out,
                Some(false) => return fail(),
                Some(true) => {}
            }
            let facing = facing_name(d);
            clear(&mut block.states().filter(|s| {
                prop(*s, "facing") == Some(facing) && prop(*s, "part") == Some("foot")
            }))
        }
        Family::Rail => below.map(top_rim),
        Family::RedstoneGate => {
            match below.map(top_rim) {
                None => return out,
                Some(false) => return fail(),
                Some(true) => {}
            }
            clear(&mut block.states())
        }
        Family::PressurePlate => below.map(|b| top_rim(b) || top_center(b)),
        Family::RedstoneWire => below.map(|b| {
            b.side_solid_full_square(super::Side::Up) || name(b) == "hopper"
        }),
        Family::Trapdoor => {
            let (facing, top) = if !existing && c.face >= 2 {
                (c.face, f64::from(c.cursor[1]) > 0.5)
            } else {
                let Some(yaw) = extra.yaw else { return out };
                (player_facing(yaw) ^ 1, c.face != 1)
            };
            let (facing, half) = (facing_name(facing), if top { "top" } else { "bottom" });
            clear(&mut block.states().filter(|s| {
                prop(*s, "facing") == Some(facing) && prop(*s, "half") == Some(half)
            }))
        }
        Family::FenceGate => {
            let Some(yaw) = extra.yaw else { return out };
            let facing = facing_name(player_facing(yaw));
            clear(&mut block.states().filter(|s| prop(*s, "facing") == Some(facing)))
        }
        // a wall torch on a full side, else a standing one on a top covering the centre
        Family::Torch => any_of(&[2, 3, 4, 5], &full_toward)
            .and_then(|w| if w { Some(true) } else { below.map(top_center) }),
        // a wall sign / banner on a solid material beside, else a standing one on one below
        Family::SignOrBanner => any_of(&[0, 2, 3, 4, 5], &|d| at(d).map(BlockState::material_solid)),
        // levers and buttons: a full face of any neighbour
        Family::WallMounted => any_of(&[0, 1, 2, 3, 4, 5], &full_toward),
        Family::TripwireHook => any_of(&[2, 3, 4, 5], &full_toward),
        Family::Ladder => {
            // not onto the face of a ladder that faces the clicked side
            if !existing && clicked.block() == block && prop(clicked, "facing") == Some(facing_name(c.face)) {
                return fail();
            }
            let mut valid = Vec::new();
            for d in [2u8, 3, 4, 5] {
                match full_toward(d) {
                    None => return out,
                    Some(true) => valid.push(facing_name(d ^ 1)),
                    Some(false) => {}
                }
            }
            if valid.is_empty() {
                return fail();
            }
            // the facing chosen follows the look order (not modelled): decided when every
            // candidate agrees
            clear(&mut block.states().filter(|s| {
                prop(*s, "facing").is_some_and(|f| valid.contains(&f))
                    && prop(*s, "waterlogged") != Some("true")
            }))
        }
        Family::Skull => {
            // the standing skull, or a wall skull facing away from a block that takes no
            // replacing; which one follows the look order (not modelled): decided when every
            // candidate agrees
            let mut walls = Vec::new();
            for d in [2u8, 3, 4, 5] {
                match at(d).and_then(|n| can_replace(n, iname)) {
                    None => return out,
                    Some(false) => walls.push(facing_name(d ^ 1)),
                    Some(true) => {}
                }
            }
            let wall = super::Block::from_name(&iname.replace("_skull", "_wall_skull").replace("_head", "_wall_head"));
            let Some(wall) = wall else { return out };
            let standing = clear(&mut block.states());
            let walled = if walls.is_empty() {
                standing
            } else {
                clear(&mut wall.states().filter(|s| {
                    prop(*s, "facing").is_some_and(|f| walls.contains(&f))
                }))
            };
            if standing == walled { standing } else { None }
        }
    };
    decide(ok)
}
