//! 26.x item uses in the air (`MultiPlayerGameMode.useItem` after its packet: `ItemStack.use` on
//! the client) for the items whose `use` reads more than the held-item flags: their own block ray
//! (`Item.getPlayerPOVHitResult`: from the eyes along the look to the block interaction range,
//! outline shapes, a fluid mode), the ammunition, the stack's components. A `Success` ends the
//! use key's turn with the swing (26.3: no swing packet), `CONSUME` without it; `FAIL` and `PASS`
//! hand the turn to the next hand.
//!
//! Decided here (26.1 – 26.3 read from the client jars; the entity click replays prove them):
//!
//! - spawn eggs (`SpawnEggItem.use`): a block on the ray (fluids: sources only) succeeds, else
//!   pass. 26.3 also fails for a type that cannot spawn (a hostile mob in peaceful): the client's
//!   difficulty is not tracked, so a non-peaceful world is assumed;
//! - filled buckets (water, lava, the mob buckets: `BucketItem.use`, ray without fluids): no
//!   block passes; adventure fails; a fluid poured into air succeeds and the hand's stack becomes
//!   an empty bucket outside creative (`ItemUtils.createFilledResult`). The fluid the client sets
//!   is left to the server's block update;
//! - the empty bucket (ray with sources): a source, a waterlogged block, a bubble column or powder
//!   snow succeeds and the bucket is full on the client, anything else fails; the block itself is
//!   left to the server;
//! - glass bottles (ray with sources) succeed on water; the bottle is left to the server, so is
//!   the dragon's breath (counted as none near);
//! - lily pads and frogspawn (`PlaceOnWaterBlockItem.use`, ray with sources): placed above the
//!   water the ray hits; the block is left to the server, the item is used up;
//! - boats and rafts (`BoatItem.use`, ray with every fluid): no block passes, so does an eye
//!   inside a pickable entity's box; a boat box (at the hit point) free of blocks, the border and
//!   the boats / shulkers around succeeds, else fails;
//! - bundles (start using, success), books (the screen; success), empty maps (success), the
//!   fishing rod (success), knowledge books (one used up outside creative; no recipes: fail);
//! - goat horns (`InstrumentItem.use`): an instrument (the stack's, else the item's default)
//!   starts using (`CONSUME`; the horn's own cooldown is the engine's), none fails;
//! - the eye of ender (`EnderEyeItem.use`, ray without fluids): an end portal frame passes,
//!   anything else ends the turn without a client swing (`SUCCESS_SERVER`); the brush has no
//!   `use` (pass);
//! - bows and crossbows (`BowItem.use` / `CrossbowItem.use`): with ammunition (an arrow in a hand
//!   or the inventory, a crossbow also a firework in a hand) or in creative: start using
//!   (`CONSUME`), else fail.
//!
//! Not decided (`AirAnswer::Unknown`: nothing after the use is predicted): a fluid on the ray of
//! a spawn egg or a boat, a bucket poured anywhere but into air or into a block that holds water,
//! a stack with `can_place_on` in adventure, a charged crossbow (its shot changes the stack), a
//! boat box that meets a happy ghast.

use super::*;
use crate::sim::predict::{AirAnswer, AirQuery, AirResult, AirUse, HandChange};
use ghast_physics::pick::BlockHit;

fn known(result: AirResult, starts: bool, hand: HandChange) -> AirAnswer {
    AirAnswer::Known(AirUse {
        result,
        starts,
        blocks: Some(Vec::new()),
        hand,
    })
}

const PASS: AirAnswer = AirAnswer::Known(AirUse {
    result: AirResult::Pass,
    starts: false,
    blocks: None,
    hand: HandChange::Keep,
});

/// The buckets with a fluid (`BucketItem` with content): water for all but lava.
const WATER_BUCKETS: &[&str] = &[
    "water_bucket",
    "cod_bucket",
    "salmon_bucket",
    "pufferfish_bucket",
    "tropical_fish_bucket",
    "axolotl_bucket",
    "tadpole_bucket",
    "sulfur_cube_bucket",
];

/// The fluid mode of an item's ray.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fluids {
    /// `ClipContext.Fluid.NONE`.
    None,
    /// `ClipContext.Fluid.SOURCE_ONLY`.
    Source,
    /// `SOURCE_ONLY` / `ANY`: a fluid on the ray is not modelled.
    Stop,
}

/// The ray shape of a source (`FlowingFluid.getShape`: `box(0, 0, 0, 1, 8 / 9, 1)`, the shape the
/// client keeps per fluid state when it first sees one from its surface).
static SOURCE: ghast_data::SelectionShape = {
    const TOP: f64 = (8.0f32 / 9.0) as f64;
    ghast_data::SelectionShape {
        cube: false,
        sizes: [1, 1, 1],
        xs: &[0.0, 1.0],
        ys: &[0.0, TOP],
        zs: &[0.0, 1.0],
        cells: &[1],
        empty: false,
        boxes: &[ghast_data::Aabb::new(0.0, 0.0, 0.0, 1.0, TOP, 1.0)],
    }
};

/// The fluid of a state is a source (amount 8, not falling).
fn is_source(s: BlockState) -> bool {
    s.phys().fluid() & 0x1f == 8
}

/// The fluid of a state is water, of any amount.
fn is_water(s: BlockState) -> bool {
    s.phys().fluid() >> 6 == 1
}

impl ModernSim {
    /// [`Sim::air_use`] of 26.x.
    pub(super) fn air_use_26(&self, q: &AirQuery<'_>) -> AirAnswer {
        let Some(name) = super::inv::item_name(q.stack.id()) else {
            return AirAnswer::Flags;
        };
        let creative = q.creative;
        match name {
            _ if name.ends_with("_spawn_egg") => match self.item_ray(q, Fluids::Stop) {
                None => AirAnswer::Unknown,
                Some(h) if h.is_block() => known(AirResult::Success, false, HandChange::Keep),
                Some(_) => PASS,
            },
            "bucket" => self.empty_bucket(q),
            "glass_bottle" => match self.item_ray(q, Fluids::Source) {
                // (the water bottle comes with the server's slot update)
                Some(h) if h.is_block() && is_water(self.state_at(h.pos)) => {
                    known(AirResult::Success, false, HandChange::Keep)
                }
                _ => PASS,
            },
            "lily_pad" | "frogspawn" => self.on_water(q, name),
            "lava_bucket" => self.bucket(q, false),
            _ if WATER_BUCKETS.contains(&name) => self.bucket(q, true),
            _ if name.ends_with("_boat") || name.ends_with("_raft") => self.boat(q, name),
            _ if name == "bundle" || name.ends_with("_bundle") => {
                known(AirResult::Success, true, HandChange::Keep)
            }
            "written_book" | "writable_book" | "map" | "fishing_rod" => {
                known(AirResult::Success, false, HandChange::Keep)
            }
            "knowledge_book" => {
                // The recipes component (a list: its count first; the item's default is empty).
                let ty = super::proto::types::SlotComponentType::RECIPES.0;
                let recipes = q
                    .stack
                    .components()
                    .and_then(|c| c.get(ty))
                    .is_some_and(|v| {
                        ghast_protocol::Reader::new(&v)
                            .read_varint()
                            .is_ok_and(|n| n > 0)
                    });
                let hand = if creative {
                    HandChange::Keep
                } else {
                    HandChange::UseOne
                };
                let result = if recipes {
                    AirResult::Success
                } else {
                    AirResult::Pass
                };
                known(result, false, hand)
            }
            // InstrumentItem.use: an instrument starts the use (`CONSUME`; its cooldown is the
            // engine's), none fails.
            "goat_horn" => match crate::cooldown::instrument_seconds(q.inv, q.stack) {
                Some(_) => known(AirResult::Consume, true, HandChange::Keep),
                None => known(AirResult::Pass, false, HandChange::Keep),
            },
            // BrushItem has no `use` of its own (it brushes through `useOn`): `Item.use` passes,
            // whatever its use duration says.
            "brush" => PASS,
            // EnderEyeItem.use: an end portal frame on the ray (no fluids) passes; anything else
            // is `SUCCESS_SERVER` (no client swing; the server throws the eye or keeps it).
            "ender_eye" => {
                let Some(hit) = self.item_ray(q, Fluids::None) else {
                    return AirAnswer::Unknown;
                };
                let frame = hit.is_block() && {
                    let [x, y, z] = hit.pos;
                    ghast_physics::BlockView::block(&self.world, x, y, z)
                        .block()
                        .name()
                        == "end_portal_frame"
                };
                if frame {
                    PASS
                } else {
                    known(AirResult::Consume, false, HandChange::Keep)
                }
            }
            "bow" => {
                let ammo = creative || ammunition(q.inv, false);
                ammo_use(ammo)
            }
            "crossbow" => {
                if charged(q.stack) {
                    return AirAnswer::Unknown;
                }
                // Player.getProjectile: creative finds an arrow when nothing else is there.
                ammo_use(creative || ammunition(q.inv, true))
            }
            _ => AirAnswer::Flags,
        }
    }

    /// `Item.getPlayerPOVHitResult`: the eyes (`getEyePosition()`: the position, not lerped),
    /// along the look to the block interaction range, outline shapes (the main hand's block
    /// form for its own outline). `None`: `fluids` is [`Fluids::Stop`] and a fluid lies on the
    /// ray before the first block hit.
    fn item_ray(&self, q: &AirQuery<'_>, fluids: Fluids) -> Option<BlockHit> {
        use super::pick;
        let p = &self.player;
        let eye = [p.pos[0], p.pos[1] + f64::from(p.dims.eye_height), p.pos[2]];
        let view = pick::view_vector(q.yaw, q.pitch);
        let range = self.ranges[0].value();
        let to = [
            eye[0] + view[0] * range,
            eye[1] + view[1] * range,
            eye[2] + view[2] * range,
        ];
        let held_block = q
            .inv
            .held()
            .and_then(|s| u16::try_from(s.id()).ok())
            .and_then(super::data::Item::from_id)
            .and_then(super::data::Item::block);
        let hit = ghast_physics::pick::traverse(eye, to, |pos| {
            let state = ghast_physics::BlockView::block(&self.world, pos[0], pos[1], pos[2]);
            if fluids == Fluids::Stop && state.phys().fluid() != 0 {
                return Some(None);
            }
            let (o, i) = pick::shapes(state, pos, held_block);
            let block = if o.shape.empty {
                None
            } else {
                ghast_physics::pick::clip_block(&o, &i, eye, to, pos)
            };
            if fluids != Fluids::Source || !is_source(state) {
                return block.map(Some);
            }
            // the nearer one, the block on a tie
            let source = ghast_physics::pick::PlacedShape::fixed(&SOURCE);
            let fluid = ghast_physics::pick::clip_shape(&source, eye, to, pos);
            let far = |h: &Option<BlockHit>| {
                h.as_ref().map_or(f64::MAX, |h| {
                    let d: [f64; 3] = std::array::from_fn(|k| eye[k] - h.location[k]);
                    d[0] * d[0] + d[1] * d[1] + d[2] * d[2]
                })
            };
            if far(&block) <= far(&fluid) {
                block
            } else {
                fluid
            }
            .map(Some)
        });
        match hit {
            Some(Some(h)) => Some(h),
            Some(None) => None,
            None => Some(BlockHit::miss(
                to,
                ghast_physics::pick::Direction::approximate_nearest(
                    eye[0] - to[0],
                    eye[1] - to[1],
                    eye[2] - to[2],
                ),
            )),
        }
    }

    fn state_at(&self, p: [i32; 3]) -> BlockState {
        ghast_physics::BlockView::block(&self.world, p[0], p[1], p[2])
    }

    /// `BucketItem.use` of the empty bucket: a source, a waterlogged block, a bubble column or
    /// powder snow fills it (`BucketPickup.pickupBlock`), anything else fails.
    fn empty_bucket(&self, q: &AirQuery<'_>) -> AirAnswer {
        let Some(hit) = self.item_ray(q, Fluids::Source) else {
            return AirAnswer::Unknown;
        };
        if !hit.is_block() {
            return PASS;
        }
        // Player.mayUseItemAt, as [`ModernSim::bucket`]
        if q.game_mode == crate::common::GameMode::Adventure {
            let ty = super::proto::types::SlotComponentType::CAN_PLACE_ON.0;
            if q.stack.components().is_some_and(|c| c.get(ty).is_some()) {
                return AirAnswer::Unknown;
            }
            return PASS;
        }
        let s = self.state_at(hit.pos);
        let logged = s.get(super::data::Property::Waterlogged) == Some("true");
        let filled = match s.block().name() {
            "water" if is_source(s) => "water_bucket",
            "lava" if is_source(s) => "lava_bucket",
            "bubble_column" => "water_bucket",
            "powder_snow" => "powder_snow_bucket",
            "barrier" if !q.creative => return PASS,
            _ if logged => "water_bucket",
            _ => return PASS,
        };
        let Some(filled) = super::data::Item::from_name(filled) else {
            return AirAnswer::Unknown;
        };
        // (the block is left to the server's update, as a poured bucket's)
        AirAnswer::Known(AirUse {
            result: AirResult::Success,
            starts: false,
            blocks: None,
            hand: HandChange::Exchange {
                output: ghast_inventory::Stack::new(i32::from(filled.id()), 1, 0),
                creative_keeps: true,
            },
        })
    }

    /// `PlaceOnWaterBlockItem.use`: the block goes above where the item's own ray ends, over a
    /// source (a lily pad over ice too) and not into a fluid; else the use fails.
    fn on_water(&self, q: &AirQuery<'_>, name: &str) -> AirAnswer {
        use super::block_use::replaceable;
        let Some(hit) = self.item_ray(q, Fluids::Source) else {
            return AirAnswer::Unknown;
        };
        let mut spot = offset(hit.pos, 1);
        if !replaceable(self.state_at(spot)) {
            spot = offset(spot, hit.face as usize);
            if !replaceable(self.state_at(spot)) {
                return PASS;
            }
        }
        let below = self.state_at(offset(spot, 0));
        let ice = name == "lily_pad" && matches!(below.block().name(), "ice" | "frosted_ice");
        let holds = ice || (is_water(below) && is_source(below));
        if !holds || self.state_at(spot).phys().fluid() != 0 {
            return PASS;
        }
        // BlockItem.canPlace: nobody in the pad's box (frogspawn has none)
        if name == "lily_pad" {
            let at = BlockPos::new(spot[0], spot[1], spot[2]);
            let pad = super::data::Block::LILY_PAD.default_state();
            if super::blocks::holds_player(pad, at, &self.player) {
                return PASS;
            }
            if self.entity_in_cell(at) {
                return AirAnswer::Unknown;
            }
        }
        AirAnswer::Known(AirUse {
            result: AirResult::Success,
            starts: false,
            blocks: None,
            hand: if q.creative {
                HandChange::Keep
            } else {
                HandChange::UseOne
            },
        })
    }

    /// `BucketItem.use` of a filled bucket (`water`: its content is water).
    fn bucket(&self, q: &AirQuery<'_>, water: bool) -> AirAnswer {
        let Some(hit) = self.item_ray(q, Fluids::None) else {
            return AirAnswer::Unknown;
        };
        if !hit.is_block() {
            return PASS;
        }
        // Player.mayUseItemAt: abilities.mayBuild (not in adventure) or the stack's can_place_on.
        if q.game_mode == crate::common::GameMode::Adventure {
            let ty = super::proto::types::SlotComponentType::CAN_PLACE_ON.0;
            if q.stack.components().is_some_and(|c| c.get(ty).is_some()) {
                return AirAnswer::Unknown;
            }
            return PASS;
        }
        let state_at = |p: [i32; 3]| ghast_physics::BlockView::block(&self.world, p[0], p[1], p[2]);
        let clicked = state_at(hit.pos);
        // A block that holds water (`LiquidBlockContainer`) takes it in place: not modelled.
        if water && holds_water(clicked) {
            return AirAnswer::Unknown;
        }
        let place = offset(hit.pos, hit.face as usize);
        // emptyContents into air: the fluid is set (or boils away), always a success.
        if !state_at(place).is_air() {
            return AirAnswer::Unknown;
        }
        let hand = if q.creative {
            HandChange::Keep
        } else {
            let bucket = super::data::Item::from_name("bucket").map_or(0, |i| i32::from(i.id()));
            HandChange::Exchange {
                output: ghast_inventory::Stack::new(bucket, 1, 0),
                creative_keeps: false,
            }
        };
        AirAnswer::Known(AirUse {
            result: AirResult::Success,
            starts: false,
            blocks: None,
            hand,
        })
    }

    /// `BoatItem.use`.
    fn boat(&self, q: &AirQuery<'_>, name: &str) -> AirAnswer {
        let Some(hit) = self.item_ray(q, Fluids::Stop) else {
            return AirAnswer::Unknown;
        };
        if !hit.is_block() {
            return PASS;
        }
        let p = &self.player;
        let eye = [p.pos[0], p.pos[1] + f64::from(p.dims.eye_height), p.pos[2]];
        let own = self.own.id;
        let tracked = self.entities.as_ref();
        // An eye inside a pickable entity's box (grown by its pick radius) passes. (The search
        // box around the look only drops entities whose box cannot hold the eye.)
        if let Some(t) = tracked {
            let inside = t.iter().any(|e| {
                e.id() != own
                    && t.pickable(e)
                    && e.bounding_box().is_some_and(|b| {
                        let r = f64::from(super::entity::pick_radius(e));
                        eye[0] >= b[0] - r
                            && eye[0] < b[3] + r
                            && eye[1] >= b[1] - r
                            && eye[1] < b[4] + r
                            && eye[2] >= b[2] - r
                            && eye[2] < b[5] + r
                    })
            });
            if inside {
                return PASS;
            }
        }
        // The boat at the hit point (setInitialPos): its type's box.
        let Some(dims) = super::data::entities::entity_by_name(name)
            .and_then(|i| super::data::entities::entity_type(i.id))
            .and_then(|t| t.size)
            .and_then(|s| s.default_dimensions())
        else {
            return AirAnswer::Unknown;
        };
        let [x, y, z] = hit.location;
        let b = dims.bounding_box(x, y, z);
        let bb = [b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z];
        let free = modern::no_block_collision::<Rules, _>(
            &self.world,
            &self.player.level,
            hit.location,
            bb,
            &modern::CollisionContext {
                feet_y: y,
                ..Default::default()
            },
        );
        if !free {
            return known(AirResult::Pass, false, HandChange::Keep);
        }
        // Level.noCollision's entity part: a boat collides with what it may collide with
        // (`AbstractBoat.canCollideWith`: `canBeCollidedWith` or `isPushable`) when the boxes
        // overlap. Our own player is pushable unless it climbs.
        let meets = |o: [f64; 6]| {
            o[0] < bb[3]
                && o[3] > bb[0]
                && o[1] < bb[4]
                && o[4] > bb[1]
                && o[2] < bb[5]
                && o[5] > bb[2]
        };
        let b = &p.bb;
        if meets([b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z])
            && !modern::on_climbable_ext::<Rules, _>(p, &self.ext, &self.world)
        {
            return known(AirResult::Pass, false, HandChange::Keep);
        }
        if let Some(t) = tracked {
            let mut unknown = false;
            for e in t.iter() {
                if e.id() == own || !e.bounding_box().is_some_and(meets) {
                    continue;
                }
                let feet_air = || {
                    let q = e.position();
                    self.world
                        .block_state(
                            q[0].floor() as i32,
                            q[1].floor() as i32,
                            q[2].floor() as i32,
                        )
                        .is_none_or(|s| s.is_air())
                };
                match boat_collides(t, e, feet_air) {
                    Some(true) => return known(AirResult::Pass, false, HandChange::Keep),
                    Some(false) => {}
                    None => unknown = true,
                }
            }
            if unknown {
                return AirAnswer::Unknown;
            }
        }
        known(AirResult::Success, false, HandChange::Keep)
    }
}

/// Whether a new boat collides with tracked entity `e` (`canBeCollidedWith(boat) ||
/// isPushable()`): boats, rafts and minecarts always; living entities while alive, not
/// spectators, not climbing (a block at the feet other than air is not decided), horses not
/// ridden, wardens not digging or emerging; bats and armor stands never. `None`: not decided
/// (a happy ghast, a creaking).
fn boat_collides(
    t: &super::entity::Tracker,
    e: &ghast_entity::Entity,
    feet_air: impl FnOnce() -> bool,
) -> Option<bool> {
    let ty = super::entity::entity_type(e)?;
    let name = ty.name;
    if name.ends_with("_boat") || name.ends_with("_raft") || name.ends_with("minecart") {
        return Some(true);
    }
    if matches!(name, "happy_ghast" | "creaking") {
        return None;
    }
    if !ty.is_living() || matches!(name, "bat" | "armor_stand") {
        return Some(false);
    }
    if !super::entity::alive(e) || t.is_spectator(e) {
        return Some(false);
    }
    let horse = matches!(
        name,
        "horse"
            | "donkey"
            | "mule"
            | "skeleton_horse"
            | "zombie_horse"
            | "camel"
            | "camel_husk"
            | "llama"
            | "trader_llama"
    );
    if horse && !e.passengers().is_empty() {
        return Some(false);
    }
    // Warden.isDiggingOrEmerging: the emerging (13) and digging (14) poses.
    if name == "warden" && matches!(super::entity::pose(e), 13 | 14) {
        return Some(false);
    }
    // onClimbable reads the block at the feet: only air is decided here.
    if !feet_air() {
        return None;
    }
    Some(true)
}

/// `BowItem.use` / `CrossbowItem.use` without a charge: ammunition starts the use (`CONSUME`),
/// none fails.
fn ammo_use(ammo: bool) -> AirAnswer {
    if ammo {
        known(AirResult::Consume, true, HandChange::Keep)
    } else {
        known(AirResult::Pass, false, HandChange::Keep)
    }
}

/// `Player.getProjectile` finds something (besides creative's arrow): an arrow (`#arrows`) in
/// a hand or anywhere in the inventory; a crossbow (`crossbow`) also takes a firework rocket in a
/// hand.
pub(super) fn ammunition(inv: &ghast_inventory::Inventory, crossbow: bool) -> bool {
    let name = |s: &ghast_inventory::Stack| super::inv::item_name(s.id()).unwrap_or("");
    let arrow = |n: &str| matches!(n, "arrow" | "spectral_arrow" | "tipped_arrow");
    let held = [inv.offhand(), inv.held()]
        .into_iter()
        .flatten()
        .any(|s| arrow(name(s)) || (crossbow && name(s) == "firework_rocket"));
    held || (0..64).any(|k| inv.player(k).is_some_and(|s| arrow(name(s))))
}

/// `CrossbowItem.isCharged`: the stack's `charged_projectiles` holds something.
pub(super) fn charged(s: &ghast_inventory::Stack) -> bool {
    let ty = super::proto::types::SlotComponentType::CHARGED_PROJECTILES.0;
    s.components().and_then(|c| c.get(ty)).is_some_and(|v| {
        ghast_protocol::Reader::new(&v)
            .read_varint()
            .is_ok_and(|n| n > 0)
    })
}

/// `CrossbowItem.getChargeDuration`: `floor(max(0, 1.25 s + Quick Charge's
/// crossbow_charge_time) * 20)` ticks, the effect as vanilla defines it (`AddValue` of
/// `LevelBasedValue.perLevel(-0.25)`: 25, 20, 15, 10, 5, then 0 ticks). A server data pack that
/// redefines the enchantment is not read.
pub(super) fn crossbow_charge_ticks(
    inv: &ghast_inventory::Inventory,
    s: &ghast_inventory::Stack,
) -> Option<u32> {
    let level = inv.enchantment_level(s, "quick_charge");
    if level == 0 {
        return Some(25);
    }
    // LevelBasedValue.Linear: base + per level above the first * (level - 1), in floats.
    let add = -0.25f32 + -0.25f32 * (level - 1) as f32;
    let secs = (1.25f32 + add).max(0.0);
    Some((secs * 20.0).floor() as u32)
}

/// `LiquidBlockContainer` (a water bucket pours into the block itself): the waterloggable
/// blocks, kelp and seagrass.
fn holds_water(s: BlockState) -> bool {
    s.get(super::data::Property::Waterlogged).is_some()
        || matches!(
            s.block().name(),
            "kelp" | "kelp_plant" | "seagrass" | "tall_seagrass"
        )
}

fn offset(p: [i32; 3], face: usize) -> [i32; 3] {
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
