//! Entities in revision 2: `SPAWN2`, `META` and `EQUIP2`, and the bot itself under [`SELF`].

use std::collections::HashSet;
use std::sync::Arc;

use ghast_client::connect::Socks5Proxy;
use ghast_client::entity_items;
#[allow(unused_imports)] // (a build without 26.x)
use ghast_entity::EQUIPMENT_SLOTS;
use ghast_entity::{Entities, Entity, EntityClass, EntityType, EquipmentSlot, Metadata};
use ghast_inventory::{Stack, Version as Inv};
use serde_json::{Map, Value, json};

use super::entities::{Known, write_states};
use super::{BotView, Feed};
use crate::entities::{name_of_in, object_info, pitch_rad, yaw_rad};
use crate::items2::{self, Items};
use crate::limits;
use crate::meta2;
use crate::protocol::{SELF, Writer, eflag};
use crate::protocol2 as p2;
use crate::skins::SkinStore;
use crate::version::Version;

/// What the page was told about an entity, in revision 2.
#[derive(Debug, Clone)]
pub(super) struct Being {
    ty: String,
    data: i32,
    /// The state its `META`s make.
    meta: Value,
    /// Its last `EQUIP2`.
    worn: Value,
    /// Shown another way (lightning): the page does not know it.
    pub(super) silent: bool,
}

impl Being {
    /// `SPAWN2` with where it is now, and what it looks like.
    pub(super) fn write(&self, w: &mut Writer, id: u32, k: &Known) {
        if self.silent {
            return;
        }
        p2::Spawn {
            id,
            kind: k.kind,
            ty: self.ty.clone(),
            uuid: k.uuid,
            pos: k.pos,
            rot: [yaw_rad(k.rot[0]), pitch_rad(k.rot[1]), yaw_rad(k.rot[2])],
            size: [k.size.0, k.size.1],
            data: self.data,
        }
        .write(w);
        for (ty, state) in [(p2::s::META, &self.meta), (p2::s::EQUIP2, &self.worn)] {
            if state.as_object().is_some_and(|o| !o.is_empty()) {
                p2::write_entity_json(w, ty, id, state);
            }
        }
    }

    /// A player whose name the page does not have.
    pub(super) fn nameless(&self) -> bool {
        self.meta.get("name").is_none()
    }

    /// Names it.
    pub(super) fn name(&mut self, name: &str) {
        self.meta["name"] = limits::name(name).into();
    }

    /// It looks like this now (`None`: as before). A player keeps its name when the tab list has
    /// none any more.
    pub(super) fn update(
        &mut self,
        w: &mut Writer,
        id: u32,
        meta: Option<Value>,
        worn: Option<Value>,
    ) {
        if let Some(mut meta) = meta {
            if let (Some(name), Some(now)) = (self.meta.get("name"), meta.as_object_mut()) {
                now.entry("name").or_insert_with(|| name.clone());
            }
            if let Some(patch) = p2::diff(&self.meta, &meta, &[]) {
                p2::write_entity_json(w, p2::s::META, id, &patch);
                self.meta = meta;
            }
        }
        if let Some(worn) = worn.filter(|w| *w != self.worn) {
            p2::write_entity_json(w, p2::s::EQUIP2, id, &worn);
            self.worn = worn;
        }
    }
}

/// What the page was told about the bot, and what that was made of. The page keeps the bot over a
/// `RESET`: the first messages of a session say everything (`clear`; clothes also when naked).
#[derive(Debug, Clone, Default)]
pub(super) struct Own {
    /// The state of its `META`, and its `ESTATE`.
    looks: Option<(Value, u64)>,
    seen: Option<OwnSeen>,
    /// Its last `EQUIP2`.
    worn: Option<Value>,
    stacks: [Option<Stack>; 6],
}

#[derive(Debug, Clone, PartialEq)]
struct OwnSeen {
    metadata: Metadata,
    /// Vehicle, leash, wings, bed.
    rest: (Option<i32>, Option<i32>, bool, Option<[i32; 3]>),
}

impl Own {
    pub(super) fn snapshot(&self, w: &mut Writer) {
        if let Some((meta, estate)) = &self.looks {
            p2::write_entity_json(w, p2::s::META, SELF, &p2::snapshot(meta));
            write_states(w, &[(SELF, *estate)]);
        }
        if let Some(worn) = &self.worn {
            p2::write_entity_json(w, p2::s::EQUIP2, SELF, worn);
        }
    }
}

/// Reads what entities of a session look like.
pub(super) struct Reader<'a> {
    pub(super) version: &'static Version,
    pub(super) me: i32,
    pub(super) view: &'a dyn BotView,
    pub(super) skins: &'a Arc<SkinStore>,
    pub(super) proxy: Option<&'a Socks5Proxy>,
    /// Skins of heads among the items that are on their way.
    pub(super) waits: &'a mut HashSet<String>,
}

impl Reader<'_> {
    /// Calls `read` with the readers of items.
    pub(super) fn items<T>(&mut self, read: impl FnOnce(&mut Items<'_>) -> T) -> T {
        let (view, skins, proxy) = (self.view, self.skins, self.proxy);
        let waits = &mut *self.waits;
        read(&mut Items {
            version: self.version.items,
            inventory: view.inventory(),
            skin: &mut |url| {
                let path = skins.ready(url);
                if path.is_none() && skins.wait_for(url, proxy) {
                    waits.insert(url.to_string());
                }
                path
            },
        })
    }

    pub(super) fn being(&mut self, e: &Entity, ents: &Entities, bed: Option<[i32; 3]>) -> Being {
        let ty = self.type_name(e);
        Being {
            silent: ty == "minecraft:lightning_bolt",
            ty,
            data: self.data(e),
            meta: self.meta(e, ents, bed),
            worn: self.worn(e),
        }
    }

    /// The type as `SPAWN2` names it.
    fn type_name(&self, e: &Entity) -> String {
        if self.version.items == Inv::V1_8 {
            return name_of_in(e, None);
        }
        if e.class() == EntityClass::Player {
            return "minecraft:player".into();
        }
        // (1.12: which minecart it is says the data)
        if e.entity_type() == EntityType::LegacyObject(10) {
            let kind = usize::try_from(e.data()).ok().and_then(|i| CARTS.get(i));
            return format!("minecraft:{}minecart", kind.unwrap_or(&""));
        }
        (self.version.entity)(e.entity_type())
            .map_or_else(String::new, |i| format!("minecraft:{}", i.name))
    }

    pub(super) fn size(&self, e: &Entity) -> (f32, f32) {
        (e.size())
            .or_else(|| object_info(e).map(|o| (o.width, o.height)))
            .or_else(|| {
                let i = (self.version.entity)(e.entity_type())?;
                Some((i.width?, i.height?))
            })
            .unwrap_or((0.6, 1.8))
    }

    /// The spawn packet's data in the same words for every version: a falling block's state, the
    /// side (0 down, 1 up, 2 north, 3 south, 4 west, 5 east) a hanging thing looks to.
    fn data(&self, e: &Entity) -> i32 {
        let data = e.data();
        if let Some(side) = e.frame_facing() {
            return i32::from(side);
        }
        let old = matches!(self.version.items, Inv::V1_8 | Inv::V1_12 | Inv::V1_16_5);
        if e.class() == EntityClass::Painting && old {
            return [3, 4, 2, 5][(data & 3) as usize];
        }
        if e.entity_type() == EntityType::LegacyObject(70) {
            return ((data & 0xfff) << 4) | ((data >> 12) & 15);
        }
        data
    }

    /// The state of `META`.
    pub(super) fn meta(&mut self, e: &Entity, ents: &Entities, bed: Option<[i32; 3]>) -> Value {
        let mut m = Map::new();
        if e.is_player()
            && let Some(name) = ents.player_name(e.id())
        {
            m.insert("name".into(), limits::name(name).into());
        }
        let kind = (self.version.entity)(e.entity_type()).map_or("player", |i| i.name);
        self.items(|items| meta2::fields(&mut m, kind, e, items));
        // (a rocket that pulls the bot, a guardian that aims at it)
        for key in ["attached_to_target", "attack_target"] {
            if let Some(id) = m.get_mut(key)
                && id.as_i64() == Some(self.me.into())
            {
                *id = SELF.into();
            }
        }
        if e.is_baby() {
            m.insert("baby".into(), true.into());
        }
        if let Some(holder) = e.leash_holder() {
            m.insert("leash_holder".into(), self.id(holder).into());
        }
        // (who came second sits behind)
        let mount = e.vehicle().and_then(|id| ents.get(id));
        let seat = mount.and_then(|m| m.passengers().iter().position(|&p| p == e.id()));
        if let Some(seat) = seat.filter(|&s| s > 0) {
            m.insert("seat".into(), seat.into());
        }
        if let Some(at) = bed {
            m.insert("sleeping_pos".into(), json!(at));
        }
        Value::Object(m)
    }

    fn id(&self, id: i32) -> u32 {
        if id == self.me { SELF } else { id as u32 }
    }

    /// The `EQUIP2` of an entity.
    pub(super) fn worn(&mut self, e: &Entity) -> Value {
        let names = [
            "main", "off", "feet", "legs", "chest", "head", "body", "saddle",
        ];
        let worn: Vec<_> = (names.into_iter().zip(EquipmentSlot::ALL.iter().copied()))
            .filter_map(|(name, slot)| Some((name, entity_items::equipment(e, slot)?)))
            .collect();
        self.equipment(worn.iter().map(|(n, s)| (*n, s)))
    }

    fn equipment<'n, 's>(&mut self, worn: impl Iterator<Item = (&'n str, &'s Stack)>) -> Value {
        let mut m = Map::new();
        self.items(|items| {
            for (name, stack) in worn {
                if let Some(s) = items2::there(Some(stack)) {
                    m.insert(name.into(), items.item(s));
                }
            }
        });
        Value::Object(m)
    }

    /// Its `ESTATE`: flags that mean the same on every version, and what it rides.
    pub(super) fn estate(&self, e: &Entity, in_bed: bool) -> u64 {
        let flags = (self.version.flags)(e);
        let mut out = flags & (eflag::FIRE | eflag::SNEAK | eflag::SPRINT | eflag::INVISIBLE);
        // (from 1.9 on the use of an item has a byte of its own, and these two came)
        let uses = match self.version.hands {
            None => flags & eflag::USE != 0,
            Some(index) => {
                out |= flags & (eflag::GLOW | eflag::GLIDE);
                meta2::uses_item(e, index)
            }
        };
        if uses {
            out |= eflag::USE;
        }
        if in_bed || meta2::sleeps(e) {
            out |= eflag::SLEEP;
        }
        let vehicle = e.vehicle().map_or(0, |v| self.id(v).wrapping_add(1));
        u64::from(out) | (u64::from(vehicle) << 8)
    }
}

/// 1.12's minecarts by the data of their spawn.
const CARTS: [&str; 7] = [
    "",
    "chest_",
    "furnace_",
    "tnt_",
    "spawner_",
    "hopper_",
    "commandblock_",
];

/// The data components of what an entity wears (26.x), to see that they changed.
#[derive(Debug, Clone, Default)]
pub(super) struct Finery {
    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    parts: [Option<Box<ghast_protocol::types::slot::v775::ComponentPatch>>; EQUIPMENT_SLOTS],
}

impl Finery {
    /// Notes what `e` wears now; whether that is something else.
    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    pub(super) fn changed(&mut self, e: &Entity) -> bool {
        let mut other = false;
        let slots = EquipmentSlot::ALL.iter().copied();
        for (had, slot) in self.parts.iter_mut().zip(slots) {
            let now = e.equipment_components(slot);
            if had.as_deref() != now {
                *had = now.map(|c| Box::new(c.clone()));
                other = true;
            }
        }
        other
    }

    #[cfg(not(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    )))]
    pub(super) fn changed(&mut self, _: &Entity) -> bool {
        false
    }
}

impl Feed {
    /// The bot as an entity: what its picture from behind needs besides `POSE` and `SKIN`.
    pub(super) fn own_being(&mut self, v: &dyn BotView) {
        let Some(version) = self.version else { return };
        let ents = v.entities();
        let me = ents.and_then(Entities::me);
        let mut reader = Reader {
            version,
            me: self.self_id,
            view: v,
            skins: &self.skins,
            proxy: self.skin_proxy.as_ref(),
            waits: &mut self.item_waits,
        };
        let (gliding, bed) = (v.gliding(), v.sleeping());
        let rest = (
            me.and_then(Entity::vehicle),
            me.and_then(Entity::leash_holder),
            gliding,
            bed,
        );
        let none = Metadata::default();
        let metadata = me.map_or(&none, Entity::metadata);
        if (self.own.seen.as_ref()).is_none_or(|s| s.rest != rest || s.metadata != *metadata) {
            let mut meta = match (me, ents) {
                (Some(e), Some(ents)) => reader.meta(e, ents, bed),
                _ => json!({}),
            };
            // what the client knows before the server says it
            let pose = match meta.get("pose") {
                _ if bed.is_some() => Some("sleeping"),
                _ if gliding => Some("fall_flying"),
                Some(p) if p == "fall_flying" || p == "sleeping" => None,
                Some(p) => p.as_str(),
                None => None,
            }
            .map(str::to_string);
            if let Some(m) = meta.as_object_mut() {
                match pose {
                    Some(p) => m.insert("pose".into(), p.into()),
                    None => m.remove("pose"),
                };
                if let Some(at) = bed {
                    m.insert("sleeping_pos".into(), json!(at));
                }
            }
            let estate = match me {
                Some(e) => reader.estate(e, bed.is_some()),
                None if bed.is_some() => u64::from(eflag::SLEEP),
                None => 0,
            };
            let w = &mut self.reliable;
            let patch = match &self.own.looks {
                Some((old, _)) => p2::diff(old, &meta, &[]),
                None => Some(p2::snapshot(&meta)),
            };
            if let Some(patch) = patch {
                p2::write_entity_json(w, p2::s::META, SELF, &patch);
            }
            if self.own.looks.as_ref().is_none_or(|l| l.1 != estate) {
                write_states(w, &[(SELF, estate)]);
            }
            self.own.looks = Some((meta, estate));
            self.own.seen = Some(OwnSeen {
                metadata: metadata.clone(),
                rest,
            });
        }
        let now = v.inventory().map_or([None; 6], |inv| {
            [
                inv.held(),
                inv.offhand(),
                inv.armor(3),
                inv.armor(2),
                inv.armor(1),
                inv.armor(0),
            ]
        });
        let changed = (self.own.stacks.iter().zip(&now)).any(|(had, now)| had.as_ref() != *now);
        if changed || self.items_again || self.own.worn.is_none() {
            self.own.stacks = now.map(|s| s.cloned());
            let slots = ["main", "off", "feet", "legs", "chest", "head"];
            let worn = (slots.into_iter().zip(now)).filter_map(|(n, s)| Some((n, s?)));
            let worn = reader.equipment(worn);
            if self.own.worn.as_ref() != Some(&worn) {
                p2::write_entity_json(&mut self.reliable, p2::s::EQUIP2, SELF, &worn);
                self.own.worn = Some(worn);
            }
        }
    }
}
