//! The crosshair: which entities the pick can hit (`Entity.collides`, the 1.8 – 1.16.5
//! targeting margin), the per-tick list of pickable entities in vanilla's search order, the
//! pick's rotation and eye height, and the post-look check that holds a turn which would take
//! the crosshair off a block dug or placed this tick.

use super::*;

/// The hotbar slot before the behaviour's slot change of a tick: vanilla's crosshair pick of
/// that tick reads it (it picks before the hotbar keys).
#[derive(Debug)]
#[cfg_attr(not(ghast_modern), allow(dead_code))]
pub(super) struct SlotBefore {
    /// The tick of the last slot change (`u64::MAX`: none; a sentinel, so the plain tick's pick
    /// gate is one compare).
    tick: u64,
    /// The slot selected before it.
    slot: u8,
}

impl SlotBefore {
    pub(super) fn new() -> Self {
        SlotBefore {
            tick: u64::MAX,
            slot: 0,
        }
    }

    /// The slot changes in tick `tick`, from `before` (only the tick's first change counts).
    pub(super) fn note(&mut self, tick: u64, before: u8) {
        if self.tick != tick {
            self.tick = tick;
            self.slot = before;
        }
    }

    /// Whether the slot changed in tick `tick`.
    #[inline]
    pub(super) fn changed_at(&self, tick: u64) -> bool {
        self.tick == tick
    }

    /// The slot before the change in tick `tick`, if there was one.
    #[cfg(ghast_modern)]
    pub(super) fn at(&self, tick: u64) -> Option<u8> {
        self.changed_at(tick).then_some(self.slot)
    }
}

/// Whether rays hit the entity (`Entity.collides`): living entities, players,
/// paintings and the solid objects (boats, minecarts, TNT, falling blocks, item frames, armor
/// stands, leash knots, end crystals); not items, orbs, projectiles.
fn collidable(e: &ghast_entity::Entity) -> bool {
    use ghast_entity::{EntityClass, EntityType};
    match e.class() {
        EntityClass::Player | EntityClass::Mob | EntityClass::Painting => true,
        EntityClass::Item | EntityClass::ExperienceOrb => false,
        EntityClass::Object => match e.entity_type() {
            // 63: the large fireball (`EntityFireball.canBeCollidedWith`; small fireballs and
            // wither skulls are not).
            // `ArmorStandEntity.collides`: not a marker (its box is empty, but 1.8.9 would
            // still grow it by the margin).
            EntityType::LegacyObject(78) => e.size().is_none_or(|(w, _)| w > 0.0),
            EntityType::LegacyObject(t) => {
                matches!(t, 1 | 10 | 50 | 51 | 63 | 70 | 71 | 77)
            }
            #[cfg(feature = "v1_16_5")]
            EntityType::Registry(_) => {
                ghast_entity::v1_16_5::info(e.entity_type()).is_some_and(|i| {
                    matches!(
                        i.name,
                        "boat"
                            | "fireball"
                            | "tnt"
                            | "end_crystal"
                            | "falling_block"
                            | "item_frame"
                            | "leash_knot"
                            | "armor_stand"
                            | "shulker_bullet"
                    ) || i.name.contains("minecart")
                })
            }
            _ => false,
        },
        // A class added for a newer version: not targetable until it is classified here.
        _ => false,
    }
}

/// 1.8 – 1.16.5: whether the crosshair pick can hit `e` (rays hit it, not a spectator) and its
/// targeting margin from the type's size table.
pub(crate) fn legacy_pick_margin(
    ents: &ghast_entity::Entities,
    e: &ghast_entity::Entity,
) -> Option<f32> {
    let spectator = e.is_player()
        && ents
            .player_info(&e.uuid())
            .is_some_and(|p| p.game_mode == 3);
    (collidable(e) && !spectator).then(|| e.targeting_margin())
}

/// The pick a list is filled for, as far as it bounds the entities the ray can meet: the
/// fields of the [`PickQuery`] that follows.
pub(super) struct PickAim {
    /// The eyes.
    pub(super) eyes: Vec3,
    /// The pick's `(yaw, pitch)`.
    pub(super) rotation: (f32, f32),
    /// The look vector of `rotation`.
    pub(super) look: Vec3,
    /// The player's box ([`pick_box`]).
    pub(super) player_bb: ghast_physics::math::Aabb,
    /// How far an entity can be hit ([`super::items::entity_reach`]).
    pub(super) reach: f64,
    /// An item's own ray ([`Sim::attack_range_crosshair`]: another start, look and length)
    /// may read the list too: it keeps every entity in the radius.
    pub(super) item_ray: bool,
}

impl PickAim {
    /// A box around the entity search box of every version's pick (vanilla
    /// `getBoundingBox().expandTowards(look * reach).inflate(1.0)`): each version's own look
    /// vector and reach stay inside it. The versions' look vectors come from the same float
    /// sine table by slightly different sums, less than 0.001 apart in the yaws and pitches
    /// allowed here; any other look (NaN too) has no box.
    fn area(&self, w: &(impl Sim + ?Sized)) -> Option<ghast_physics::math::Aabb> {
        let (yaw, pitch) = self.rotation;
        if self.item_ray || !(yaw.abs() <= 1e5 && pitch.abs() <= 1e3) {
            return None;
        }
        // Creative picks entities to 6 blocks before 1.20.5; the ray runs to the longer of the
        // two ranges.
        let d = self.reach.max(w.block_interaction_range()).max(6.0);
        let m = 0.01 + d * 0.001;
        let l = self.look;
        let b = ghast_physics::pick::search_box(&self.player_bb, [l.x * d, l.y * d, l.z * d]);
        Some(ghast_physics::math::Aabb::new(
            b.min_x - m,
            b.min_y - m,
            b.min_z - m,
            b.max_x + m,
            b.max_y + m,
            b.max_z + m,
        ))
    }
}

/// Whether the box `b` meets `area` (`Box.intersects`, as the picks test their search box: a
/// NaN never meets it).
#[inline]
fn meets(b: &[f64; 6], area: &ghast_physics::math::Aabb) -> bool {
    b[0] < area.max_x
        && b[3] > area.min_x
        && b[1] < area.max_y
        && b[4] > area.min_y
        && b[2] < area.max_z
        && b[5] > area.min_z
}

#[cfg(test)]
thread_local! {
    /// Test switch: lists keep every entity in the radius (the reference of the area test).
    pub(super) static WHOLE_LISTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Test count: entities in the radius left out for the area.
    pub(super) static LEFT_OUT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The pickable entities near the eyes as the oracle-proven crosshair pick takes them, with
/// each one's id and position alongside (empty without an entity tracker).
#[derive(Debug, Default)]
pub(super) struct PickList {
    pub(super) entities: Vec<ghast_physics::pick::PickEntity>,
    pub(super) ids: Vec<(i32, Vec3)>,
    /// 1.8 / 1.12: each entry's `Entity::search_order` (the pick visits them in that order).
    pub(super) order: Vec<(i32, i32, i32, u32)>,
}

impl PickList {
    /// Fills the list: tracked entities within the entity reach (at least 3 blocks; 26.x:
    /// `reach`, up to 64, see [`super::items::entity_reach`]) and 13 blocks of `eyes` (vanilla's
    /// search box only drops entities the ray cannot hit; the 13 blocks are for the entity's own
    /// size) that the version's pick can hit ([`Sim::pick_margin`]), not ourselves. Of those,
    /// only the ones whose box meets the pick's entity search box ([`PickAim::area`]): every
    /// version's pick begins by skipping the others. `aim` is only built with an entity
    /// tracker.
    #[inline]
    pub(super) fn fill(
        &mut self,
        w: &(impl Sim + ?Sized),
        caps: &Capabilities,
        aim: impl FnOnce() -> PickAim,
    ) {
        self.entities.clear();
        self.ids.clear();
        self.order.clear();
        if let Some(ents) = w.entities() {
            self.fill_from(w, ents, caps, &aim());
        }
    }

    #[inline(never)]
    fn fill_from(
        &mut self,
        w: &(impl Sim + ?Sized),
        ents: &ghast_entity::Entities,
        caps: &Capabilities,
        aim: &PickAim,
    ) {
        use ghast_entity::Entity;
        let eyes = aim.eyes;
        // (16 blocks unless the server raised the reach; a NaN counts as 3)
        let radius = aim.reach.max(3.0) + 13.0;
        let radius = radius * radius;
        let area = aim.area(w);
        #[cfg(test)]
        let area = area.filter(|_| !WHOLE_LISTS.get());
        // A pickable entity without a search order was left out: the list stays unsorted, as
        // it does with that entity in it.
        let mut unordered = false;
        #[cfg(test)]
        let mut left_out = 0;
        let me = ents.self_id();
        let root = |mut id: i32| {
            for _ in 0..16 {
                match ents.get(id).and_then(Entity::vehicle) {
                    Some(v) => id = v,
                    None => break,
                }
            }
            id
        };
        let riding = ents.me().and_then(Entity::vehicle);
        let my_root = me.map(root);
        for e in ents.iter() {
            // The drawn position and box: what vanilla's pick tests (interpolated with the
            // tracker's client view, else the server position).
            let p = e.drawn_position();
            let d = [p[0] - eyes.x, p[1] - eyes.y, p[2] - eyes.z];
            if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] > radius {
                continue;
            }
            let Some(b) = e.drawn_bounding_box() else {
                continue;
            };
            if let Some(a) = &area
                && !meets(&b, a)
            {
                unordered = unordered || w.search_order(e).is_none() && w.pick_margin(e).is_some();
                #[cfg(test)]
                {
                    left_out += 1;
                }
                continue;
            }
            let Some(pick_radius) = w.pick_margin(e) else {
                continue;
            };
            // 1.8: the vehicle we sit on; 1.9+: anything with our root vehicle.
            let same_root_vehicle = if caps.entity_pick_root_vehicle {
                my_root.is_some_and(|r| root(e.id()) == r)
            } else {
                riding == Some(e.id())
            };
            self.entities.push(ghast_physics::pick::PickEntity {
                bb: ghast_physics::math::Aabb::new(b[0], b[1], b[2], b[3], b[4], b[5]),
                pick_radius,
                same_root_vehicle,
            });
            self.ids.push((e.id(), Vec3::new(p[0], p[1], p[2])));
            if let Some(o) = w.search_order(e) {
                self.order.push(o);
            }
        }
        #[cfg(test)]
        LEFT_OUT.set(LEFT_OUT.get() + left_out);
        // The vanilla search order (chunks, sections, list order), not the store's: an eye
        // inside one box and a ray through another pick by it.
        if self.entities.len() > 1 && self.order.len() == self.entities.len() && !unordered {
            self.sort();
        }
    }

    #[cold]
    #[inline(never)]
    fn sort(&mut self) {
        let mut idx: Vec<usize> = (0..self.entities.len()).collect();
        idx.sort_unstable_by_key(|&i| self.order[i]);
        self.entities = idx.iter().map(|&i| self.entities[i]).collect();
        self.ids = idx.iter().map(|&i| self.ids[i]).collect();
    }

    /// The pick result as the hands take it: the block (none when an entity is in front or
    /// beyond the 3-block limit) and the entity.
    pub(super) fn split(
        &self,
        t: Crosshair,
        eyes: Vec3,
    ) -> (Option<BlockHit>, Option<hands::EntityHit>) {
        match t {
            Crosshair::Block(b) => (b, None),
            Crosshair::Entity { index, hit } => {
                let (id, entity_pos) = self.ids[index];
                let d = [hit.x - eyes.x, hit.y - eyes.y, hit.z - eyes.z];
                let distance = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                (
                    None,
                    Some(hands::EntityHit {
                        id,
                        hit,
                        entity_pos,
                        distance,
                        interact: [(hands::Interact::NotHandled, hands::InteractEffect::None); 2],
                    }),
                )
            }
        }
    }
}

/// The player's box at `pos` for the pick's entity search (standing 0.6 x 1.8: the search
/// box only filters out entities the ray cannot reach, so the pose's exact box is not needed).
pub(super) fn pick_box(pos: Vec3) -> ghast_physics::math::Aabb {
    let h = f64::from(0.6f32 / 2.0);
    ghast_physics::math::Aabb::new(
        pos.x - h,
        pos.y,
        pos.z - h,
        pos.x + h,
        pos.y + f64::from(1.8f32),
        pos.z + h,
    )
}

/// Whether the look `yaw`/`pitch` still points at every block dug or placed this tick (its
/// full cube, from the sent and the current feet, standing or sneaking eyes, with the old or the
/// new yaw) — the post-look check that keeps Grim's RotationPlace check satisfied — and is the
/// current look when the behaviour attacked or interacted with an entity this tick.
/// The scan for this tick's actions is inline (most ticks have none), the check itself out of
/// line ([`held_look_ok`]).
#[inline]
pub(super) fn post_look_ok(c: &Core, world: &(impl Sim + ?Sized), yaw: f32, pitch: f32) -> bool {
    // Most ticks have no action: nothing to hold for.
    let (mut action, mut use_item) = (false, false);
    for o in &c.out {
        match o {
            // An attack or interact: the movement packet after it carries the pick's look.
            Outbound::UseEntity { .. } => return (yaw, pitch) == (c.pose.yaw, c.pose.pitch),
            Outbound::Dig {
                status: crate::common::DigStatus::Start | crate::common::DigStatus::Finish,
                ..
            }
            | Outbound::Place { .. }
            | Outbound::PlaceInside { .. } => action = true,
            Outbound::UseItem { .. } => use_item = true,
            _ => {}
        }
    }
    if !action && !use_item {
        return true;
    }
    held_look_ok(c, world, yaw, pitch, use_item)
}

/// [`post_look_ok`] on a tick with a dig, a place or an item use.
#[inline(never)]
fn held_look_ok(
    c: &Core,
    world: &(impl Sim + ?Sized),
    yaw: f32,
    pitch: f32,
    use_item: bool,
) -> bool {
    let looks = [
        hands::look_vector(c.pose.yaw, pitch),
        hands::look_vector(yaw, pitch),
    ];
    let heights = [c.opts.caps.eye_height, c.opts.caps.sneak_eye_height];
    // A plain item use (no block) must not pick a block with the new look either: Grim
    // re-checks it like a place.
    if use_item && (yaw, pitch) != (c.pose.yaw, c.pose.pitch) {
        let rotations = [(c.pose.yaw, pitch), (yaw, pitch)];
        let picks = [c.sent.pos, c.pose.pos].iter().any(|o| {
            heights.iter().any(|h| {
                let eyes = Vec3::new(o.x, o.y + *h, o.z);
                rotations.iter().zip(&looks).any(|(r, l)| {
                    let t = world.crosshair_target(&PickQuery {
                        eyes,
                        rotation: *r,
                        look: *l,
                        held: None,
                        now: false,
                        creative: c.game_mode == GameMode::Creative,
                        player_bb: pick_box(*o),
                        entities: &[],
                    });
                    matches!(t, Crosshair::Block(Some(_)))
                })
            })
        });
        if picks {
            return false;
        }
    }
    c.out
        .iter()
        .filter_map(|o| match o {
            Outbound::Dig {
                status: crate::common::DigStatus::Start | crate::common::DigStatus::Finish,
                pos,
                ..
            }
            | Outbound::Place { pos, .. }
            | Outbound::PlaceInside { pos, .. } => Some(*pos),
            _ => None,
        })
        .all(|t| {
            [c.sent.pos, c.pose.pos].iter().all(|o| {
                heights.iter().any(|h| {
                    let eyes = Vec3::new(o.x, o.y + *h, o.z);
                    looks
                        .iter()
                        .any(|l| hands::ray_hits_cube(eyes, *l, t, ACTION_LOOK_REACH))
                })
            })
        })
}

/// The rotation of the key handling's crosshair pick: this tick's look, on 1.8 (and for a
/// 1.16.5 passenger, [`Sim::pick_with_head_yaw`]) with the head yaw of the last movement step
/// ([`Capabilities::pick_head_yaw`]).
#[inline]
pub(super) fn pick_rotation(c: &Core, sim: &(impl Sim + ?Sized)) -> (f32, f32) {
    // `None` unless the version can pick with it ([`Sim::keeps_head_yaw`]).
    match c.head_yaw {
        Some(y) if c.opts.caps.pick_head_yaw || sim.pick_with_head_yaw() => (y, c.pose.pitch),
        _ => (c.pose.yaw, c.pose.pitch),
    }
}

/// The eye height of the crosshair pick: the pose's (1.12: gliding 0.4; 1.16.5: swimming,
/// gliding or a riptide spin 0.4, crouching 1.27) when the version's sim knows it, else the
/// standing / sneaking height.
#[inline]
pub(super) fn pick_eye_height(
    sim: &(impl Sim + ?Sized),
    caps: &Capabilities,
    sneaking: bool,
) -> f64 {
    sim.eye_height().unwrap_or(if sneaking {
        caps.sneak_eye_height
    } else {
        caps.eye_height
    })
}

/// [`pick_eye_height`] of a player known to be awake ([`Sim::awake_eye_height`]): the tick's
/// key handling outside [`super::Core::rare`].
#[inline]
pub(super) fn awake_eye_height(
    sim: &(impl Sim + ?Sized),
    caps: &Capabilities,
    sneaking: bool,
) -> f64 {
    sim.awake_eye_height().unwrap_or(if sneaking {
        caps.sneak_eye_height
    } else {
        caps.eye_height
    })
}

/// Reach of the post-look check (6 blocks).
pub(super) const ACTION_LOOK_REACH: f64 = 6.0;
