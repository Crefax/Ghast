//! What happens for a moment in a session of any version: blows, hurts, pickups, particles,
//! explosions, the world's events. The packets are read raw (the client keeps nothing of them)
//! and only while somebody watches.

use bytes::Bytes;
use ghast_inventory::Stack;
use ghast_protocol::types::PositionLayout;
use ghast_protocol::{BlockPos, Reader};
use serde_json::{Value, json};

use crate::limits::finite;
use crate::protocol::event;

/// What a packet says.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Moment {
    /// Something an entity does: an `EVENTS` code.
    Entity(i32, u8),
    /// Lies down in a bed, gets up again (to 1.12.2; later its pose says so).
    Bed(i32, BlockPos),
    Woke(i32),
    /// An item or orb flies to who picked it up.
    Picked {
        what: i32,
        by: i32,
    },
    Particles(Spray),
    /// `LevelRenderer.levelEvent`: its number, the block, a number.
    World(i32, BlockPos, i32),
    Explosion(Blast),
    /// A bolt (1.8.9, 1.12.2; later it is an entity).
    Lightning([f64; 3]),
}

/// Particles as the server wants them spread.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Spray {
    /// Without `minecraft:`, by its name in 1.13 and later.
    pub(crate) name: &'static str,
    pub(crate) at: [f64; 3],
    pub(crate) spread: [f32; 3],
    pub(crate) speed: [f32; 3],
    pub(crate) count: i32,
    /// 0: both by the bell curve, 1: the place evenly, 2: the speed evenly too (26.3 on).
    pub(crate) even: u8,
    /// Colour, block, size …
    pub(crate) data: Value,
    /// The item crumbs are of.
    pub(crate) item: Option<Stack>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Blast {
    pub(crate) at: [f64; 3],
    pub(crate) radius: f32,
    /// How many blocks it broke, and where, seen from `at` (26.x does not say).
    pub(crate) blocks: usize,
    pub(crate) offsets: Vec<[i8; 3]>,
    pub(crate) particle: Option<&'static str>,
}

/// Particles by their number before 1.13.
const OLD: [&str; 49] = [
    "poof",
    "explosion",
    "explosion_emitter",
    "firework",
    "bubble",
    "splash",
    "fishing",
    "underwater",
    "mycelium",
    "crit",
    "enchanted_hit",
    "smoke",
    "large_smoke",
    "effect",
    "instant_effect",
    "entity_effect",
    "ambient_entity_effect",
    "witch",
    "dripping_water",
    "dripping_lava",
    "angry_villager",
    "happy_villager",
    "mycelium",
    "note",
    "portal",
    "enchant",
    "flame",
    "lava",
    "footstep",
    "cloud",
    "dust",
    "item_snowball",
    "snow_shovel",
    "item_slime",
    "heart",
    "barrier",
    "item",
    "block",
    "block",
    "rain",
    "take",
    "elder_guardian",
    "dragon_breath",
    "end_rod",
    "damage_indicator",
    "sweep_attack",
    "falling_dust",
    "totem_of_undying",
    "spit",
];

/// 1.16.5's, by their number.
const V1_16: [&str; 72] = [
    "ambient_entity_effect",
    "angry_villager",
    "barrier",
    "block",
    "bubble",
    "cloud",
    "crit",
    "damage_indicator",
    "dragon_breath",
    "dripping_lava",
    "falling_lava",
    "landing_lava",
    "dripping_water",
    "falling_water",
    "dust",
    "effect",
    "elder_guardian",
    "enchanted_hit",
    "enchant",
    "end_rod",
    "entity_effect",
    "explosion_emitter",
    "explosion",
    "falling_dust",
    "firework",
    "fishing",
    "flame",
    "soul_fire_flame",
    "soul",
    "flash",
    "happy_villager",
    "composter",
    "heart",
    "instant_effect",
    "item",
    "item_slime",
    "item_snowball",
    "large_smoke",
    "lava",
    "mycelium",
    "note",
    "poof",
    "portal",
    "rain",
    "smoke",
    "sneeze",
    "spit",
    "squid_ink",
    "sweep_attack",
    "totem_of_undying",
    "underwater",
    "splash",
    "witch",
    "bubble_pop",
    "current_down",
    "bubble_column_up",
    "nautilus",
    "dolphin",
    "campfire_cosy_smoke",
    "campfire_signal_smoke",
    "dripping_honey",
    "falling_honey",
    "landing_honey",
    "falling_nectar",
    "ash",
    "crimson_spore",
    "warped_spore",
    "dripping_obsidian_tear",
    "falling_obsidian_tear",
    "landing_obsidian_tear",
    "reverse_portal",
    "white_ash",
];

/// A block state as the versions to 1.12.2 have it in these packets: the metadata above the id.
pub(crate) fn native(state: i32) -> i32 {
    ((state & 0xfff) << 4) | ((state >> 12) & 15)
}

/// `animate`: 0 a blow, 1 hurt, 2 out of bed, 3 a blow with the off hand, 4 and 5 a critical hit.
pub(crate) fn animation(body: &Bytes) -> Option<Moment> {
    let mut r = Reader::new(body);
    let id = r.read_varint().ok()?;
    Some(match r.read_u8().ok()? {
        0 => Moment::Entity(id, event::SWING),
        1 => Moment::Entity(id, event::HURT),
        2 => Moment::Woke(id),
        3 => Moment::Entity(id, event::OFF_HAND),
        4 => Moment::Entity(id, event::CRIT),
        5 => Moment::Entity(id, event::MAGIC_CRIT),
        _ => return None,
    })
}

/// `entity_event`: death, to 1.16.5 a hurt, and the game's own numbers. `hurts`: the numbers the
/// version's client takes for a hurt (2, later also one each for thorns, water, fire ...).
pub(crate) fn status(body: &Bytes, hurts: &[u8]) -> Option<Moment> {
    let mut r = Reader::new(body);
    let id = r.read_i32().ok()?;
    let code = match r.read_u8().ok()? {
        n if hurts.contains(&n) => event::HURT,
        3 => event::DEATH,
        n @ 0..128 => event::GAME + n,
        _ => return None,
    };
    Some(Moment::Entity(id, code))
}

/// 26.x: `damage_event`, sent for whatever is hurt. (`hurt_animation`, which revision 1 reads,
/// only tilts the view of a player who was hit from somewhere.)
#[cfg(any(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
pub(crate) fn hurt(body: &Bytes) -> Option<Moment> {
    let id = Reader::new(body).read_varint().ok()?;
    Some(Moment::Entity(id, event::HURT))
}

/// 26.3 on: `swing_animation` (entity, hand, kind, 0: none, duration).
#[cfg(any(feature = "v26_3", feature = "v26_4"))]
pub(crate) fn swing(body: &Bytes) -> Option<Moment> {
    let mut r = Reader::new(body);
    let id = r.read_varint().ok()?;
    let hand = r.read_varint().ok()?;
    let code = match hand {
        0 => event::SWING,
        _ => event::OFF_HAND,
    };
    (r.read_varint().ok()? != 0).then_some(Moment::Entity(id, code))
}

pub(crate) fn bed(body: &Bytes) -> Option<Moment> {
    let mut r = Reader::new(body);
    let id = r.read_varint().ok()?;
    let at = BlockPos::read(&mut r, PositionLayout::Xyz).ok()?;
    Some(Moment::Bed(id, at))
}

pub(crate) fn collect(body: &Bytes) -> Option<Moment> {
    let mut r = Reader::new(body);
    let what = r.read_varint().ok()?;
    let by = r.read_varint().ok()?;
    Some(Moment::Picked { what, by })
}

pub(crate) fn world_event(body: &Bytes, legacy: bool) -> Option<Moment> {
    let mut r = Reader::new(body);
    let event = r.read_i32().ok()?;
    let layout = if legacy {
        PositionLayout::Xyz
    } else {
        PositionLayout::Xzy
    };
    let at = BlockPos::read(&mut r, layout).ok()?;
    let data = r.read_i32().ok()?;
    // (a block that breaks)
    let data = if legacy && event == 2001 {
        native(data)
    } else {
        data
    };
    Some(Moment::World(event, at, data))
}

/// Lightning as `spawn_entity_weather`; `whole`: 1.8's coordinates in 1/32 blocks.
pub(crate) fn weather_entity(body: &Bytes, whole: bool) -> Option<Moment> {
    let mut r = Reader::new(body);
    r.read_varint().ok()?;
    if r.read_u8().ok()? != 1 {
        return None;
    }
    let mut at = [0.0; 3];
    for v in &mut at {
        *v = if whole {
            f64::from(r.read_i32().ok()?) / 32.0
        } else {
            r.read_f64().ok()?
        };
    }
    Some(Moment::Lightning(at))
}

/// To 1.16.5.
pub(crate) fn old_explosion(body: &Bytes) -> Option<Moment> {
    let mut r = Reader::new(body);
    let at = [
        f64::from(r.read_f32().ok()?),
        f64::from(r.read_f32().ok()?),
        f64::from(r.read_f32().ok()?),
    ];
    let radius = r.read_f32().ok()?;
    let blocks = usize::try_from(r.read_i32().ok()?).ok()?;
    let offsets: Vec<[i8; 3]> = (r.take(blocks.checked_mul(3)?).ok()?)
        .as_chunks::<3>()
        .0
        .iter()
        .map(|c| c.map(|b| b as i8))
        .collect();
    Some(Moment::Explosion(Blast {
        at,
        radius,
        blocks,
        offsets,
        // (as those clients choose it)
        particle: Some(if radius >= 2.0 {
            "explosion_emitter"
        } else {
            "explosion"
        }),
    }))
}

/// 1.8.9 and 1.12.2.
pub(crate) fn old_particles(body: &Bytes) -> Option<Moment> {
    let mut r = Reader::new(body);
    let id = r.read_i32().ok()?;
    let name = OLD.get(usize::try_from(id).ok()?)?;
    r.read_bool().ok()?;
    let mut f = || r.read_f32().ok();
    let at = [f()?, f()?, f()?].map(f64::from);
    let spread = [f()?, f()?, f()?];
    let speed = [f()?; 3];
    let count = r.read_i32().ok()?;
    let mut item = None;
    let data = match id {
        36 => {
            let (id, damage) = (r.read_varint().ok()?, r.read_varint().ok()?);
            item = Some(Stack::new(id, 1, damage as i16));
            json!({})
        }
        37 | 38 | 46 => json!({"block": native(r.read_varint().ok()?)}),
        _ => json!({}),
    };
    Some(Moment::Particles(Spray {
        name,
        at,
        spread,
        speed,
        count,
        even: 0,
        data,
        item,
    }))
}

pub(crate) fn particles_1_16(body: &Bytes) -> Option<Moment> {
    use ghast_protocol::Decode as _;
    let mut r = Reader::new(body);
    let id = r.read_i32().ok()?;
    let name = name_1_16(id)?;
    r.read_bool().ok()?;
    let at = [r.read_f64().ok()?, r.read_f64().ok()?, r.read_f64().ok()?];
    let mut f = || r.read_f32().ok();
    let spread = [f()?, f()?, f()?];
    let speed = [f()?; 3];
    let count = r.read_i32().ok()?;
    let mut item = None;
    let data = match name {
        "block" | "falling_dust" => json!({"block": r.read_varint().ok()?}),
        "dust" => {
            let mut f = || Some(finite(r.read_f32().ok()?, 1.0));
            let rgb = [f()?, f()?, f()?].map(|c| (c.clamp(0.0, 1.0) * 255.0) as u32);
            json!({"color": rgb[0] << 16 | rgb[1] << 8 | rgb[2], "scale": f()?})
        }
        "item" => {
            let slot = ghast_protocol::types::slot::modern::Slot::decode(&mut r).ok()?;
            item = ghast_inventory::from_modern_slot(slot);
            json!({})
        }
        _ => json!({}),
    };
    Some(Moment::Particles(Spray {
        name,
        at,
        spread,
        speed,
        count,
        even: 0,
        data,
        item,
    }))
}

/// The readers of a 26.x version, whose particles have types of their own.
#[allow(unused_macros)] // (a build without 26.x)
macro_rules! modern {
    ($v:ident, |$p:ident| $speed:expr, |$q:ident| $even:expr, $boom:expr) => {
        pub(crate) mod $v {
            use super::{Blast, Moment, Named, Spray, colour, rgb};
            use crate::limits::finite;
            use bytes::Bytes;
            use ghast_inventory::Stack;
            use ghast_protocol::$v::play::clientbound as cb;
            use ghast_protocol::$v::types::{Particle, ParticleData as D};
            use ghast_protocol::codec::decode_exact;
            use serde_json::{Value, json};

            fn data(p: &Particle) -> (Value, Option<Stack>) {
                use ghast_protocol::$v::types::ParticleDataVibrationPosition as Where;
                let j = match &p.data {
                    D::Block(s)
                    | D::BlockMarker(s)
                    | D::FallingDust(s)
                    | D::DustPillar(s)
                    | D::BlockCrumble(s) => json!({ "block": s }),
                    D::Dust(d) => json!({"color": rgb(d.color), "scale": finite(d.scale, 1.0)}),
                    D::DustColorTransition(d) => json!({
                        "color": rgb(d.from_color),
                        "to": rgb(d.to_color),
                        "scale": finite(d.scale, 1.0),
                    }),
                    D::EntityEffect(c) | D::TintedLeaves(c) | D::Flash(c) => colour(*c),
                    D::Item(i) => {
                        // (crumbs look like the plain item)
                        return (json!({}), Some(Stack::new(i.item_id, 1, 0)));
                    }
                    D::SculkCharge(roll) => json!({"roll": finite(*roll, 0.0)}),
                    D::Shriek(delay) => json!({ "delay": delay }),
                    D::Vibration(v) => {
                        let mut j = json!({"ticks": v.ticks});
                        match &v.position {
                            Where::Block(b) => {
                                let middle = |n: i32| f64::from(n) + 0.5;
                                j["target"] = json!([middle(b.x), middle(b.y), middle(b.z)]);
                            }
                            Where::Entity(e) => j["entity"] = e.entity_id.into(),
                            _ => {}
                        }
                        j
                    }
                    D::Trail(t) => json!({
                        "target": [t.target.x, t.target.y, t.target.z],
                        "color": rgb(t.color),
                        "ticks": t.duration,
                    }),
                    D::DragonBreath(d) => json!({"power": finite(d.power, 1.0)}),
                    D::Effect(d) => json!({"color": rgb(d.color), "power": finite(d.power, 1.0)}),
                    D::InstantEffect(d) => {
                        json!({"color": rgb(d.color), "power": finite(d.power, 1.0)})
                    }
                    _ => json!({}),
                };
                (j, None)
            }

            pub(crate) fn particles(body: &Bytes) -> Option<Moment> {
                let $p: cb::WorldParticles = decode_exact(body).ok()?;
                let speed = $speed;
                let $q = &$p;
                let even = $even;
                let (data, item) = data(&$p.particle);
                Some(Moment::Particles(Spray {
                    name: $p.particle.r#type.name()?,
                    at: [$p.x, $p.y, $p.z],
                    spread: [$p.offset_x, $p.offset_y, $p.offset_z],
                    speed,
                    count: $p.amount,
                    even,
                    data,
                    item,
                }))
            }

            /// A particle as metadata has it: its name with what it needs, and the item it is of.
            pub(crate) fn named(r: &mut ghast_protocol::Reader<'_>) -> Named {
                use ghast_protocol::Decode as _;
                let p = Particle::decode(r).ok()?;
                let (mut j, item) = data(&p);
                j["name"] = p.r#type.name()?.into();
                Some((j, item))
            }

            pub(crate) fn explosion(body: &Bytes) -> Option<Moment> {
                let e: cb::Explosion = decode_exact(body).ok()?;
                let particle: fn(&cb::Explosion) -> Option<&Particle> = $boom;
                Some(Moment::Explosion(Blast {
                    at: [e.center.x, e.center.y, e.center.z],
                    radius: e.radius,
                    blocks: usize::try_from(e.block_count).unwrap_or(0),
                    offsets: Vec::new(),
                    particle: particle(&e).and_then(|p| p.r#type.name()),
                }))
            }
        }
    };
}
#[cfg(feature = "v26_1")]
modern!(v26_1, |p| [p.velocity_offset; 3], |_q| 0, |e| Some(
    &e.explosion_particle
));
#[cfg(feature = "v26_2")]
modern!(v26_2, |p| [p.velocity_offset; 3], |_q| 0, |e| Some(
    &e.explosion_particle
));
#[cfg(feature = "v26_3")]
modern!(
    v26_3,
    |p| [
        p.velocity_offset_x,
        p.velocity_offset_y,
        p.velocity_offset_z
    ],
    |q| q.randomization.0.clamp(0, 2) as u8,
    |e| Some(&e.explosion_particle)
);
#[cfg(feature = "v26_4")]
modern!(
    v26_4,
    |p| [
        p.velocity_offset_x,
        p.velocity_offset_y,
        p.velocity_offset_z
    ],
    |q| q.randomization.0.clamp(0, 2) as u8,
    |e| e.explosion_particle.as_ref()
);

/// A particle in metadata: `{name, …}` with the fields of `SprayData`, and the item it is of.
type Named = Option<(Value, Option<Stack>)>;

/// What reads a particle in the metadata of version `v` (`None`: they have no data of their own).
fn in_metadata(v: ghast_inventory::Version) -> Option<fn(&mut Reader<'_>) -> Named> {
    match v {
        #[cfg(feature = "v26_1")]
        ghast_inventory::Version::V26_1 => Some(v26_1::named),
        #[cfg(feature = "v26_2")]
        ghast_inventory::Version::V26_2 => Some(v26_2::named),
        #[cfg(feature = "v26_3")]
        ghast_inventory::Version::V26_3 => Some(v26_3::named),
        #[cfg(feature = "v26_4")]
        ghast_inventory::Version::V26_4 => Some(v26_4::named),
        _ => None,
    }
}

/// The particles of a living entity's effects in `b`, metadata of version `v`; `None` when there are
/// none.
pub(crate) fn swirls(v: ghast_inventory::Version, b: &Bytes) -> Option<Value> {
    let named = in_metadata(v)?;
    let mut r = Reader::new(b);
    let n = usize::try_from(r.read_varint().ok()?).ok()?;
    let one = |_| Some(named(&mut r)?.0);
    let list = (0..n.min(crate::limits::SWIRLS)).map(one);
    let list = list.collect::<Option<Vec<Value>>>()?;
    (!list.is_empty()).then(|| list.into())
}

/// The particle a cloud is of, in `b`, metadata of version `v` (26.x).
pub(crate) fn particle(v: ghast_inventory::Version, b: &Bytes) -> Named {
    in_metadata(v)?(&mut Reader::new(b))
}

/// The name of a particle of 1.16.5.
pub(crate) fn name_1_16(id: i32) -> Option<&'static str> {
    V1_16.get(usize::try_from(id).ok()?).copied()
}

#[allow(dead_code)] // (a build without 26.x)
fn rgb(argb: i32) -> i32 {
    argb & 0xff_ffff
}

/// A colour with how much of it one sees.
#[allow(dead_code)]
fn colour(argb: i32) -> Value {
    let alpha = (argb as u32) >> 24;
    let mut j = json!({"color": rgb(argb)});
    if alpha != 255 {
        j["alpha"] = (f64::from(alpha) / 255.0).into();
    }
    j
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::version::Version;
    use ghast_client::GameVersion as G;

    fn all() -> Vec<(G, &'static Version)> {
        [
            G::V1_8_9,
            G::V1_12_2,
            G::V1_16_5,
            G::V26_1,
            G::V26_2,
            G::V26_3,
            G::V26_4_1,
        ]
        .into_iter()
        .filter_map(|v| Some((v, crate::version::of(v)?)))
        .collect()
    }

    fn old(game: G) -> bool {
        matches!(game, G::V1_8_9 | G::V1_12_2)
    }

    /// The moment of a packet of `v`, among all it asks for: exactly one of them reads this body so.
    fn found(v: &Version, body: &[u8], want: &Moment) -> usize {
        let body = Bytes::copy_from_slice(body);
        let reads = |&&id: &&i32| (v.moment)(id, &body).as_ref() == Some(want);
        v.raw_fx.iter().filter(reads).count()
    }

    #[test]
    fn what_entities_do() {
        for (game, v) in all() {
            // entity 300 strikes, with the off hand, is hit hard
            for (n, code) in [
                (0, event::SWING),
                (3, event::OFF_HAND),
                (4, event::CRIT),
                (5, event::MAGIC_CRIT),
            ] {
                let want = Moment::Entity(300, code);
                assert!(found(v, &[0xac, 2, n], &want) >= 1, "{game:?} {n}");
            }
            // dies, does something of its own, is hurt
            // (33 by thorns, 36 under water, 37 by fire, 44 by a berry bush)
            let hurts: &[u8] = match game {
                G::V1_8_9 => &[2],
                G::V1_12_2 => &[2, 33, 36, 37],
                G::V1_16_5 => &[2, 33, 36, 37, 44],
                _ => &[],
            };
            for n in [2, 3, 10, 33, 35, 36, 37, 44] {
                let code = match n {
                    3 => event::DEATH,
                    n if hurts.contains(&n) => event::HURT,
                    n => event::GAME + n,
                };
                let want = Moment::Entity(300, code);
                assert_eq!(found(v, &[0, 0, 1, 44, n], &want), 1, "{game:?} {n}");
            }
            if hurts.is_empty() {
                // `damage_event`: the source's type, who did it, with what, where
                let want = Moment::Entity(300, event::HURT);
                assert_eq!(found(v, &[0xac, 2, 9, 0, 0, 0], &want), 1, "{game:?}");
            }
            let picked = Moment::Picked { what: 300, by: 7 };
            assert_eq!(found(v, &[0xac, 2, 7, 1], &picked), 1, "{game:?}");
        }
    }

    #[test]
    fn world_events_and_explosions() {
        let at = BlockPos::new(-3, 70, 20);
        for (game, v) in all() {
            let layout = if old(game) {
                PositionLayout::Xyz
            } else {
                PositionLayout::Xzy
            };
            // a block breaks: granite, as each version writes it
            let (sent, native) = if old(game) {
                (1 | 1 << 12, 1 << 4 | 1)
            } else {
                (2, 2)
            };
            let mut b = 2001i32.to_be_bytes().to_vec();
            b.extend(at.pack(layout).unwrap().to_be_bytes());
            b.extend(i32::to_be_bytes(sent));
            b.push(0);
            assert_eq!(
                found(v, &b, &Moment::World(2001, at, native)),
                1,
                "{game:?}"
            );
        }
        for (game, v) in all() {
            if !old(game) && game != G::V1_16_5 {
                continue;
            }
            let mut b = Vec::new();
            for f in [1.5f32, 64.0, -2.5, 3.0] {
                b.extend(f.to_be_bytes());
            }
            b.extend(2i32.to_be_bytes());
            b.extend([1, 0xff, 2, 0, 0, 0]);
            b.extend([0; 12]);
            let want = Moment::Explosion(Blast {
                at: [1.5, 64.0, -2.5],
                radius: 3.0,
                blocks: 2,
                offsets: vec![[1, -1, 2], [0, 0, 0]],
                particle: Some("explosion_emitter"),
            });
            assert_eq!(found(v, &b, &want), 1, "{game:?}");
            // cut short, and with more blocks than there are bytes
            assert_eq!(found(v, &b[..20], &want), 0);
            b[16..20].copy_from_slice(&i32::MAX.to_be_bytes());
            assert_eq!(found(v, &b, &want), 0);
        }
    }

    #[test]
    fn particles_of_the_older_versions() {
        let spray = |name, data, item| {
            Moment::Particles(Spray {
                name,
                at: [1.5, 64.0, -2.5],
                spread: [0.5, 0.25, 0.5],
                speed: [0.125; 3],
                count: 9,
                even: 0,
                data,
                item,
            })
        };
        let body = |game: G, id: i32, data: &[u8]| {
            let mut b = id.to_be_bytes().to_vec();
            b.push(1);
            for v in [1.5f64, 64.0, -2.5] {
                if old(game) {
                    b.extend((v as f32).to_be_bytes());
                } else {
                    b.extend(v.to_be_bytes());
                }
            }
            for v in [0.5f32, 0.25, 0.5, 0.125] {
                b.extend(v.to_be_bytes());
            }
            b.extend(9i32.to_be_bytes());
            b.extend(data);
            b
        };
        for (game, v) in all() {
            if old(game) {
                // 1 | 1 << 12: granite
                let block = spray("block", json!({"block": 17}), None);
                assert_eq!(found(v, &body(game, 37, &[0x81, 0x20]), &block), 1);
                let item = spray("item", json!({}), Some(Stack::new(276, 1, 5)));
                assert_eq!(found(v, &body(game, 36, &[0x94, 2, 5]), &item), 1);
                let flame = spray("flame", json!({}), None);
                assert_eq!(found(v, &body(game, 26, &[]), &flame), 1);
                assert_eq!(found(v, &body(game, 999, &[]), &flame), 0, "unknown");
            } else if game == G::V1_16_5 {
                let block = spray("block", json!({"block": 2}), None);
                assert_eq!(found(v, &body(game, 3, &[2]), &block), 1);
                let red: Vec<u8> = [1.0f32, 0.5, 0.0, 2.0]
                    .iter()
                    .flat_map(|f| f.to_be_bytes())
                    .collect();
                let dust = spray("dust", json!({"color": 0xff_7f00, "scale": 2.0}), None);
                assert_eq!(found(v, &body(game, 14, &red), &dust), 1);
            }
        }
    }

    /// 26.x, whose particles have types: bytes of its own encoders.
    #[allow(unused_macros)] // (a build without 26.x)
    macro_rules! modern_test {
        ($name:ident, $v:ident, $g:ident, $even:expr, { $($speed:tt)* }) => {
            #[test]
            fn $name() {
                use ghast_protocol::$v::play::clientbound as cb;
                use ghast_protocol::$v::types::{Particle, ParticleData as D, ParticleType as T};
                use ghast_protocol::codec::encode_to_bytes;
                let v = crate::version::of(G::$g).unwrap();
                let dust = ghast_protocol::$v::types::ParticleDataDust {
                    color: 0xff_8000,
                    scale: 2.0,
                };
                for (ty, data, name, want) in [
                    (T::BLOCK, D::Block(2), "block", json!({"block": 2})),
                    (T::FLAME, D::Other, "flame", json!({})),
                    (T::DUST, D::Dust(dust), "dust", json!({"color": 0xff_8000, "scale": 2.0})),
                    (
                        T::ENTITY_EFFECT,
                        D::EntityEffect(0x3300_00ff),
                        "entity_effect",
                        json!({"color": 0xff, "alpha": 0.2}),
                    ),
                ] {
                    let p = cb::WorldParticles {
                        long_distance: false,
                        always_show: false,
                        x: 1.5,
                        y: 64.0,
                        z: -2.5,
                        offset_x: 0.5,
                        offset_y: 0.25,
                        offset_z: 0.5,
                        $($speed)*
                        amount: 9,
                        particle: Particle { r#type: ty, data },
                    };
                    let want = Moment::Particles(Spray {
                        name,
                        at: [1.5, 64.0, -2.5],
                        spread: [0.5, 0.25, 0.5],
                        speed: [0.125; 3],
                        count: 9,
                        even: $even,
                        data: want,
                        item: None,
                    });
                    let body = encode_to_bytes(&p).unwrap();
                    assert_eq!(found(v, &body, &want), 1, "{name}");
                }
            }
        };
    }
    #[cfg(feature = "v26_1")]
    modern_test!(particles_of_26_1, v26_1, V26_1, 0, { velocity_offset: 0.125, });
    #[cfg(feature = "v26_2")]
    modern_test!(particles_of_26_2, v26_2, V26_2, 0, { velocity_offset: 0.125, });
    #[cfg(feature = "v26_3")]
    modern_test!(particles_of_26_3, v26_3, V26_3, 2, {
        velocity_offset_x: 0.125,
        velocity_offset_y: 0.125,
        velocity_offset_z: 0.125,
        randomization: cb::WorldParticlesRandomization::new(2),
    });
    #[cfg(feature = "v26_4")]
    modern_test!(particles_of_26_4, v26_4, V26_4_1, 1, {
        velocity_offset_x: 0.125,
        velocity_offset_y: 0.125,
        velocity_offset_z: 0.125,
        randomization: cb::WorldParticlesRandomization::new(1),
    });
}
