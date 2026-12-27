//! Entity data by name ([`Entity::named_data`]): what the server's data indices mean is another
//! table for every version and entity type, so whoever draws or logs entities reads them here.
//!
//! The names are those of 26.x's own fields (as minecraft-data has them) on every version. For
//! 26.x they come from the game (`generated/data_names.rs`, from the oracle's dump of each jar);
//! the tables of 1.8.9, 1.12.2 and 1.16.5 below are written by hand from what those clients do with
//! each value, and turn it into the form 26.x has where the two differ (a negative age is `baby`).
//! What 26.x keeps elsewhere has a name of its own there: `saddled`, `chest`, `profession`, `angry`,
//! `boat_type`, `cat_type`, `horse_type`, `horse_armor`, `carpet_color`, `skeleton_type`,
//! `arms_raised`, `aggressive`, `elder`, `zombie_villager`.

use ghast_protocol::chat::Component;
use uuid::Uuid;

use crate::entity::{Entity, Era, MetaValue};

/// One value of [`Entity::named_data`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum DataValue<'a> {
    /// An optional value the server took back.
    Unset,
    /// A switch.
    Bool(bool),
    /// A number, or a byte of flags.
    Int(i64),
    /// A fraction.
    Float(f32),
    /// A string that is no text to show (a command).
    Str(&'a str),
    /// A text ([`Component::to_json`] reads it as JSON on every version).
    Text(Component),
    /// Rotations in degrees, a vector (3) or a quaternion (4: x, y, z, w).
    Floats(&'a [f32]),
    /// A block position.
    Pos([i32; 3]),
    /// An entity's UUID.
    Uuid(Uuid),
    /// A block state id of the version (1.8.9, 1.12.2: `id << 4 | meta`).
    Block(u32),
    /// An item: [`MetaValue::Item`], on 26.x [`MetaValue::Stack`] (which holds `None` for an empty
    /// one).
    Item(&'a MetaValue),
    /// An entry of one of the server's registries by its index (26.x): the registry's name
    /// (`minecraft:wolf_variant`) and the index.
    Registry(&'static str, i32),
    /// A constant of the game: `sleeping`, `left`, `light_blue`, `minecraft:tabby`.
    Name(&'static str),
    /// A villager's looks (1.16.5 and 26.x), without the namespace.
    Villager {
        /// Where it is from (`plains`).
        kind: &'static str,
        /// What it does (`none`, `farmer`).
        profession: &'static str,
        /// Its level, 1 – 5.
        level: i32,
    },
    /// A value without a form here (particles, a profile, a painting's variant …), as the
    /// tracker keeps it.
    Raw(&'a MetaValue),
}

/// The dye colours by id (wool's order).
const DYES: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

/// `minecraft:villager_type` and `minecraft:villager_profession` (built into the game).
const VILLAGER_TYPES: [&str; 7] = [
    "desert", "jungle", "plains", "savanna", "snow", "swamp", "taiga",
];
const PROFESSIONS: [&str; 15] = [
    "none",
    "armorer",
    "butcher",
    "cartographer",
    "cleric",
    "farmer",
    "fisherman",
    "fletcher",
    "leatherworker",
    "librarian",
    "mason",
    "nitwit",
    "shepherd",
    "toolsmith",
    "weaponsmith",
];

/// The entry `i` of a table, the first one for an index it does not have (as the client's id maps
/// read them).
fn pick(table: &[&'static str], i: i32) -> &'static str {
    let i = usize::try_from(i).ok().filter(|&i| i < table.len());
    table[i.unwrap_or(0)]
}

fn villager([kind, profession, level]: [i32; 3]) -> DataValue<'static> {
    DataValue::Villager {
        kind: pick(&VILLAGER_TYPES, kind),
        profession: pick(&PROFESSIONS, profession),
        level,
    }
}

/// The entity data of one entity, being named.
struct Named<'a> {
    e: &'a Entity,
    /// 1.16.5: the type's name.
    ty: &'static str,
    out: Vec<(&'static str, DataValue<'a>)>,
}

/// The name of a 1.16.5 type (`""`: none).
fn type_1_16_5(e: &Entity) -> &'static str {
    #[cfg(feature = "v1_16_5")]
    if e.era == Era::V1_16 {
        return crate::v1_16_5::info(e.entity_type()).map_or("", |t| t.name);
    }
    let _ = e;
    ""
}

impl Entity {
    /// The entity data the server sent, by name: what differs from the type's defaults, and what
    /// went back to them later (with [`crate::Config::metadata`]; empty without it). The names and
    /// the forms are the same on every version, see [`DataValue`]:
    ///
    /// | | |
    /// |---|---|
    /// | all | `shared_flags`, `air_supply`, `custom_name`, `custom_name_visible`, `silent`, `no_gravity`, `pose`, `ticks_frozen` |
    /// | living | `living_entity_flags`, `health`, `effect_color` (to 1.16.5), `effect_particles` (26.x), `effect_ambience`, `arrow_count`, `stinger_count`, `sleeping_pos` |
    /// | some | `baby`, `size`, `variant`, `wool`, `flags`, `item`, … : the game's own field names |
    ///
    /// Made anew on each call, which costs more than a look at the raw [`Entity::metadata`]: ask
    /// when [`crate::Event::Metadata`] says that it changed.
    #[must_use]
    pub fn named_data(&self) -> Vec<(&'static str, DataValue<'_>)> {
        let mut n = Named {
            e: self,
            ty: type_1_16_5(self),
            out: Vec::with_capacity(self.metadata().len() + 2),
        };
        for (i, v) in self.metadata().iter() {
            match self.era {
                Era::V1_8 => n.v1_8(i, v),
                Era::V1_12 => n.v1_12(i, v),
                Era::V1_16 => n.v1_16_5(i, v),
                _ => n.modern(i, v),
            }
        }
        n.out
    }
}

/// The colour byte or number of a wolf's collar before 1.13: dye numbers run the other way.
fn old_dye(v: &MetaValue) -> DataValue<'static> {
    DataValue::Int(15 - (int(v) & 15))
}

fn int(v: &MetaValue) -> i64 {
    match *v {
        MetaValue::Byte(b) => b.into(),
        MetaValue::Short(s) => s.into(),
        MetaValue::Int(i)
        | MetaValue::VarInt(i)
        | MetaValue::Direction(i)
        | MetaValue::BlockState(i)
        | MetaValue::Pose(i)
        | MetaValue::OptVarInt(i) => i.into(),
        MetaValue::Long(l) => l,
        MetaValue::Bool(b) => b.into(),
        MetaValue::Float(f) => f as i64,
        _ => 0,
    }
}

/// A block state as 1.8.9 and 1.12.2 send it (`id + (meta << 12)`).
fn old_block(v: i64) -> DataValue<'static> {
    match (v & 0xfff, v >> 12 & 15) {
        (0, _) => DataValue::Unset,
        (id, meta) => DataValue::Block((id << 4 | meta) as u32),
    }
}

/// A parrot on a shoulder before 26.x: the entity's NBT, of which the colour shows.
fn shoulder(v: &MetaValue) -> DataValue<'static> {
    use ghast_protocol::nbt::{RawNbt, Tag};
    let MetaValue::Nbt(b) = v else {
        return DataValue::Unset;
    };
    let tree = RawNbt::from_bytes(b.clone()).and_then(|n| n.parse());
    let Ok(Some(tree)) = tree else {
        return DataValue::Unset;
    };
    let get = |k: &str| tree.tag.as_compound().and_then(|c| c.get(k));
    match (get("id"), get("Variant")) {
        (Some(Tag::String(id)), variant) if id.ends_with("parrot") => match variant {
            Some(Tag::Int(v)) => DataValue::Int((*v).into()),
            _ => DataValue::Int(0),
        },
        _ => DataValue::Unset,
    }
}

impl<'a> Named<'a> {
    fn put(&mut self, name: &'static str, v: DataValue<'a>) {
        self.out.push((name, v));
    }

    fn int(&mut self, name: &'static str, v: &MetaValue) {
        self.put(name, DataValue::Int(int(v)));
    }

    /// A switch: a boolean, or a byte that is not 0.
    fn switch(&mut self, name: &'static str, v: &MetaValue) {
        self.put(name, DataValue::Bool(int(v) != 0));
    }

    fn bit(&mut self, name: &'static str, v: &MetaValue, bit: i64) {
        self.put(name, DataValue::Bool(int(v) & bit != 0));
    }

    /// A value whose form says what it is.
    fn plain(&mut self, name: &'static str, v: &'a MetaValue) {
        let v = match v {
            MetaValue::Bool(b) => DataValue::Bool(*b),
            MetaValue::Float(f) => DataValue::Float(*f),
            MetaValue::String(s) => DataValue::Str(s),
            MetaValue::Chat(s) => DataValue::Text(Component::from_json(&**s)),
            MetaValue::OptChat(s) => match s {
                Some(s) => DataValue::Text(Component::from_json(&**s)),
                None => DataValue::Unset,
            },
            MetaValue::Component(b) | MetaValue::OptComponent(Some(b)) => {
                match ghast_protocol::nbt::AnonNbt::from_bytes(b.clone()) {
                    Ok(n) => DataValue::Text(Component::from_nbt(n)),
                    Err(_) => DataValue::Unset,
                }
            }
            MetaValue::OptComponent(None) => DataValue::Unset,
            MetaValue::Item(_) => DataValue::Item(v),
            #[cfg(any(
                feature = "v26_1",
                feature = "v26_2",
                feature = "v26_3",
                feature = "v26_4"
            ))]
            MetaValue::Stack(_) => DataValue::Item(v),
            MetaValue::Rotation(r) | MetaValue::Vector3(r) => DataValue::Floats(r),
            MetaValue::Quaternion(q) => DataValue::Floats(q),
            MetaValue::BlockPos(p) | MetaValue::OptBlockPos(Some(p)) => DataValue::Pos(*p),
            MetaValue::OptBlockPos(None) | MetaValue::OptUuid(None) => DataValue::Unset,
            MetaValue::OptUuid(Some(u)) => DataValue::Uuid(*u),
            MetaValue::BlockState(0) | MetaValue::OptVarInt(0) => DataValue::Unset,
            MetaValue::BlockState(s) => DataValue::Block(*s as u32),
            MetaValue::OptVarInt(i) => DataValue::Int(i64::from(*i) - 1),
            MetaValue::VillagerData(d) => villager(*d),
            MetaValue::Nbt(_)
            | MetaValue::Particle(_)
            | MetaValue::Enum(..)
            | MetaValue::Raw(..) => DataValue::Raw(v),
            _ => DataValue::Int(int(v)),
        };
        self.put(name, v);
    }

    /// A pre-1.13 name or text: a string with formatting codes, none when it is empty.
    fn old_text(&mut self, name: &'static str, v: &'a MetaValue) {
        let v = match v {
            MetaValue::String(s) if !s.is_empty() => DataValue::Text(Component::from_text(&**s)),
            _ => DataValue::Unset,
        };
        self.put(name, v);
    }

    /// Fields that follow each other from index `from` on, each in its own form.
    fn list(&mut self, i: u8, from: u8, names: &[&'static str], v: &'a MetaValue) {
        if let Some(name) = (i.checked_sub(from)).and_then(|k| names.get(usize::from(k))) {
            self.plain(name, v);
        }
    }

    /// The first six of every entity from 1.9 on. `false`: another one.
    fn shared(&mut self, i: u8, v: &'a MetaValue) -> bool {
        match i {
            0 => self.int("shared_flags", v),
            1 => self.int("air_supply", v),
            2 if self.e.era == Era::V1_12 => self.old_text("custom_name", v),
            2 => self.plain("custom_name", v),
            3 => self.switch("custom_name_visible", v),
            4 => self.switch("silent", v),
            5 => self.switch("no_gravity", v),
            _ => return false,
        }
        true
    }

    /// An armor stand's flags and rotations from index `from` on.
    fn stand(&mut self, i: u8, from: u8, v: &'a MetaValue) {
        self.list(i, from, &STAND, v);
    }

    /// A minecart's block from index `from` on (state, height, shown): the block counts only while
    /// it is shown.
    fn cart_block(&mut self, i: u8, from: u8, v: &'a MetaValue) {
        let shown = |e: &Entity| e.metadata().get(from + 2).is_some_and(|v| int(v) != 0);
        if i == from + 1 {
            self.int("display_offset", v);
        } else if i == from + 2 {
            let state = self.e.metadata().get(from).map_or(0, int);
            let v = match (shown(self.e), self.e.era) {
                (false, _) => DataValue::Unset,
                (true, Era::V1_16) => DataValue::Block(state as u32),
                (true, _) => match old_block(state) {
                    DataValue::Unset => DataValue::Block(0),
                    v => v,
                },
            };
            self.put("custom_display_block", v);
        }
        // (the state itself is told with the switch, which every shown block has)
    }

    // ---- 1.8.9: numbers the classes chose, by the mob and object ids of the spawn packets ----

    fn v1_8(&mut self, i: u8, v: &'a MetaValue) {
        use crate::entity::EntityType as T;
        let ty = self.e.entity_type();
        let living = matches!(ty, T::Player | T::LegacyMob(_) | T::LegacyObject(78));
        match i {
            0 => return self.int("shared_flags", v),
            1 => return self.int("air_supply", v),
            2 => return self.old_text("custom_name", v),
            3 => return self.switch("custom_name_visible", v),
            4 => return self.switch("silent", v),
            6 if living => return self.plain("health", v),
            7 if living => return self.int("effect_color", v),
            8 if living => return self.switch("effect_ambience", v),
            9 if living => return self.int("arrow_count", v),
            _ => {}
        }
        match (ty, i) {
            (T::Player, 10) => self.int("player_mode_customisation", v),
            (T::Player, 17) => self.plain("player_absorption", v),
            (T::Player, 18) => self.int("score", v),
            (T::LegacyObject(78), _) => self.stand(i, 10, v),
            (T::LegacyMob(_), 15) => self.int("mob_flags", v),
            // a zombie's child switch; every other mob's index 12 is its age
            (T::LegacyMob(54 | 57), 12) => self.switch("baby", v),
            (T::LegacyMob(54 | 57), 13) => self.switch("zombie_villager", v),
            (T::LegacyMob(54 | 57), 14) => self.switch("converting", v),
            (T::LegacyMob(_), 12) => self.put("baby", DataValue::Bool(int(v) < 0)),
            (T::LegacyMob(50), 16) => self.int("swell_dir", v),
            (T::LegacyMob(50), 17) => self.switch("is_powered", v),
            (T::LegacyMob(50), 18) => self.switch("is_ignited", v),
            (T::LegacyMob(51), 13) => self.int("skeleton_type", v),
            (T::LegacyMob(55 | 62), 16) => self.int("size", v),
            (T::LegacyMob(56), 16) => self.switch("is_charging", v),
            (T::LegacyMob(58), 16) => self.put("carry_state", old_block(int(v) & 0xffff)),
            (T::LegacyMob(58), 18) => self.switch("creepy", v),
            (T::LegacyMob(52 | 59 | 61 | 65 | 99), 16) => self.int("flags", v),
            (T::LegacyMob(64), 17) => self.int("target_a", v),
            (T::LegacyMob(64), 18) => self.int("target_b", v),
            (T::LegacyMob(64), 19) => self.int("target_c", v),
            (T::LegacyMob(64), 20) => self.int("inv", v),
            (T::LegacyMob(66), 21) => self.switch("using_item", v),
            (T::LegacyMob(68), 16) => {
                self.bit("moving", v, 2);
                self.bit("elder", v, 4);
            }
            (T::LegacyMob(68), 17) => self.int("attack_target", v),
            (T::LegacyMob(90), 16) => self.bit("saddled", v, 1),
            (T::LegacyMob(91), 16) => self.int("wool", v),
            (T::LegacyMob(95 | 98), 16) => {
                self.int("flags", v);
                self.bit("angry", v, 2);
            }
            (T::LegacyMob(95), 19) => self.switch("interested", v),
            (T::LegacyMob(95), 20) => self.put("collar_color", old_dye(v)),
            (T::LegacyMob(98), 18) => self.int("cat_type", v),
            (T::LegacyMob(100), 16) => {
                // One bit for the chest in between: the later ones are 26.x's twice.
                let f = int(v);
                self.put("flags", DataValue::Int(f & 2 | (f & 0xf0) >> 1));
                self.bit("saddled", v, 4);
                self.bit("chest", v, 8);
            }
            (T::LegacyMob(100), 19) => self.int("horse_type", v),
            (T::LegacyMob(100), 20) => self.int("type_variant", v),
            (T::LegacyMob(100), 22) => self.int("horse_armor", v),
            (T::LegacyMob(101), 18) => self.int("type", v),
            (T::LegacyMob(120), 16) => self.int("profession", v),
            (T::LegacyObject(1 | 10), 17) => self.int("hurt", v),
            (T::LegacyObject(1 | 10), 18) => self.int("hurtdir", v),
            (T::LegacyObject(1 | 10), 19) => self.plain("damage", v),
            (T::LegacyObject(10), 16) => self.switch("fuel", v),
            (T::LegacyObject(10), 20..=22) => self.cart_block(i, 20, v),
            (T::LegacyObject(10), 23) => self.plain("command_name", v),
            (T::LegacyObject(10), 24) => self.old_json("last_output", v),
            (T::LegacyObject(2), 10) => self.plain("item", v),
            (T::LegacyObject(60), 16) => self.int("flags", v),
            (T::LegacyObject(66), 10) => self.switch("dangerous", v),
            (T::LegacyObject(71), 8) => self.plain("item", v),
            (T::LegacyObject(71), 9) => self.int("rotation", v),
            (T::LegacyObject(76), 8) => self.plain("fireworks_item", v),
            _ => {}
        }
    }

    /// A component in a string (a command block minecart's last output).
    fn old_json(&mut self, name: &'static str, v: &'a MetaValue) {
        let v = match v {
            MetaValue::String(s) if !s.is_empty() => DataValue::Text(Component::from_json(&**s)),
            _ => DataValue::Unset,
        };
        self.put(name, v);
    }

    // ---- 1.12.2: indices count up along the class chain ----

    fn v1_12(&mut self, i: u8, v: &'a MetaValue) {
        use crate::entity::EntityType as T;
        if self.shared(i, v) {
            return;
        }
        let ty = self.e.entity_type();
        let stand = matches!(ty, T::LegacyObject(78) | T::LegacyMob(30));
        if stand || matches!(ty, T::Player | T::LegacyMob(_)) {
            match i {
                6 => return self.int("living_entity_flags", v),
                7 => return self.plain("health", v),
                8 => return self.int("effect_color", v),
                9 => return self.switch("effect_ambience", v),
                10 => return self.int("arrow_count", v),
                _ => {}
            }
        }
        if stand {
            return self.stand(i, 11, v);
        }
        match (ty, i) {
            (T::Player, 11) => self.plain("player_absorption", v),
            (T::Player, 12) => self.int("score", v),
            (T::Player, 13) => self.int("player_mode_customisation", v),
            (T::Player, 14) => self.arm(v),
            (T::Player, 15) => self.put("shoulder_parrot_left", shoulder(v)),
            (T::Player, 16) => self.put("shoulder_parrot_right", shoulder(v)),
            (T::LegacyMob(_), 11) => self.int("mob_flags", v),
            (T::LegacyMob(m), _) => self.mob_1_12(m, i, v),
            (T::LegacyObject(o), _) => self.object_1_12(o, i, v),
            _ => {}
        }
    }

    fn arm(&mut self, v: &MetaValue) {
        self.put(
            "player_main_hand",
            DataValue::Name(pick(&["left", "right"], int(v) as i32)),
        );
    }

    /// A 1.12.2 mob (its registry id) after the 12 entries all have.
    fn mob_1_12(&mut self, m: u8, i: u8, v: &'a MetaValue) {
        /// Animals and villagers: `PassiveEntity`'s child switch first.
        const AGEABLE: [u8; 17] = [
            28, 29, 31, 32, 90, 91, 92, 93, 95, 96, 98, 100, 101, 102, 103, 105, 120,
        ];
        let horse = matches!(m, 28 | 29 | 31 | 32 | 100 | 103);
        match (m, i) {
            (97, 12) => self.int("pumpkin", v),
            (_, 12) if AGEABLE.contains(&m) => self.switch("baby", v),
            (_, 13) if horse => {
                self.int("flags", v);
                self.bit("saddled", v, 4);
            }
            (_, 14) if horse => self.plain("owneruuid", v),
            (100, 15) => self.int("type_variant", v),
            (100, 16) => self.int("horse_armor", v),
            (31 | 32 | 103, 15) => self.switch("chest", v),
            (103, 16) => self.int("strength", v),
            (103, 17) => self.carpet(v),
            (103, 18) => self.int("variant", v),
            (90, 13) => self.switch("saddled", v),
            (90, 14) => self.int("boost_time", v),
            (91, 13) => self.int("wool", v),
            (101, 13) => self.int("type", v),
            (102, 13) => self.switch("standing", v),
            (120, 13) => self.int("profession", v),
            (95 | 98 | 105, 13) => {
                self.int("flags", v);
                if m == 95 {
                    self.bit("angry", v, 2);
                }
            }
            (95 | 98 | 105, 14) => self.plain("owneruuid", v),
            (95, 16) => self.switch("interested", v),
            (95, 17) => self.put("collar_color", old_dye(v)),
            (98, 15) => self.int("cat_type", v),
            (105, 15) => self.int("variant", v),
            (50, 12) => self.int("swell_dir", v),
            (50, 13) => self.switch("is_powered", v),
            (50, 14) => self.switch("is_ignited", v),
            (5 | 6 | 51, 12) => self.switch("arms_raised", v),
            (52 | 59 | 61 | 65 | 99 | 35, 12) => self.int("flags", v),
            (55 | 62, 12) => self.int("size", v),
            (56, 12) => self.switch("is_charging", v),
            (58, 12) => self.put("carry_state", old_block(int(v))),
            (58, 13) => self.switch("creepy", v),
            (63, 12) => self.int("phase", v),
            (4 | 68, 12) => self.switch("moving", v),
            (4 | 68, 13) => self.int("attack_target", v),
            (64, 12..=15) => self.list(i, 12, &WITHER, v),
            (66, 12) => self.switch("using_item", v),
            (69, 12) => self.int("attach_face", v),
            (69, 14) => self.int("peek", v),
            (69, 15) => self.int("color", v),
            (23 | 27 | 54 | 57, 12) => self.switch("baby", v),
            (23 | 27 | 54 | 57, 13) => self.int("special_type", v),
            (23 | 27 | 54 | 57, 14) => self.switch("arms_raised", v),
            (27, 15) => self.switch("converting", v),
            (27, 16) => self.int("profession", v),
            (34 | 36 | 37, 12) => self.bit("aggressive", v, 1),
            (34 | 37, 13) => self.int("spell_casting", v),
            _ => {}
        }
    }

    fn object_1_12(&mut self, o: u8, i: u8, v: &'a MetaValue) {
        match (o, i) {
            (1, 6..=8 | 10 | 11) => self.list(
                i,
                6,
                &[
                    "hurt",
                    "hurtdir",
                    "damage",
                    "",
                    "paddle_left",
                    "paddle_right",
                ],
                v,
            ),
            (1, 9) => self.boat(v),
            (2, 6) => self.plain("item", v),
            (3, 6) => self.plain("radius", v),
            (3, 7) => self.int("effect_color", v),
            (3, 8) => self.switch("waiting", v),
            (3, 9) => self.int("particle", v),
            (10, 6..=8) => self.list(i, 6, &["hurt", "hurtdir", "damage"], v),
            (10, 9..=11) => self.cart_block(i, 9, v),
            // (the minecart's type is its spawn data: 2 with a furnace, 6 with a command block)
            (10, 12) if self.e.data() == 2 => self.switch("fuel", v),
            (10, 12) => self.plain("command_name", v),
            (10, 13) => self.plain("last_output", v),
            (50, 6) => self.int("fuse", v),
            (51, 6) => self.plain("beam_target", v),
            (51, 7) => self.switch("show_bottom", v),
            (60 | 91, 6) => self.int("flags", v),
            (60, 7) => self.int("effect_color", v),
            (66, 6) => self.switch("dangerous", v),
            (70, 6) => self.plain("start_pos", v),
            (71, 6) => self.plain("item", v),
            (71, 7) => self.int("rotation", v),
            (73, 6) => self.plain("item_stack", v),
            (76, 6) => self.plain("fireworks_item", v),
            (76, 7) => self.rider(v),
            (90, 6) => self.int("hooked_entity", v),
            _ => {}
        }
    }

    /// 1.12.2: who a firework pulls along, 0 for nobody.
    fn rider(&mut self, v: &MetaValue) {
        let v = match int(v) {
            0 => DataValue::Unset,
            id => DataValue::Int(id),
        };
        self.put("attached_to_target", v);
    }

    fn boat(&mut self, v: &MetaValue) {
        const WOODS: [&str; 6] = ["oak", "spruce", "birch", "jungle", "acacia", "dark_oak"];
        self.put("boat_type", DataValue::Name(pick(&WOODS, int(v) as i32)));
    }

    /// A llama's carpet: a dye, or −1 for none.
    fn carpet(&mut self, v: &MetaValue) {
        let v = match int(v) {
            d @ 0..16 => DataValue::Int(d),
            _ => DataValue::Unset,
        };
        self.put("carpet_color", v);
    }

    // ---- 1.16.5: by the type's name ----

    fn v1_16_5(&mut self, i: u8, v: &'a MetaValue) {
        const POSES: [&str; 7] = [
            "standing",
            "fall_flying",
            "sleeping",
            "swimming",
            "spin_attack",
            "crouching",
            "dying",
        ];
        if self.shared(i, v) {
            return;
        }
        if i == 6 {
            return self.put("pose", DataValue::Name(pick(&POSES, int(v) as i32)));
        }
        let name = self.ty;
        if self.e.living {
            match i {
                7 => return self.int("living_entity_flags", v),
                8 => return self.plain("health", v),
                9 => return self.int("effect_color", v),
                10 => return self.switch("effect_ambience", v),
                11 => return self.int("arrow_count", v),
                12 => return self.int("stinger_count", v),
                13 => return self.plain("sleeping_pos", v),
                _ => {}
            }
        }
        match name {
            "player" => match i {
                14 => self.plain("player_absorption", v),
                15 => self.int("score", v),
                16 => self.int("player_mode_customisation", v),
                17 => self.arm(v),
                18 => self.put("shoulder_parrot_left", shoulder(v)),
                19 => self.put("shoulder_parrot_right", shoulder(v)),
                _ => {}
            },
            "armor_stand" => self.stand(i, 14, v),
            _ if self.e.living && i == 14 => self.int("mob_flags", v),
            _ if self.e.living => self.mob_1_16_5(name, i, v),
            _ => self.object_1_16_5(name, i, v),
        }
    }

    /// A 1.16.5 mob after the 15 entries all have.
    fn mob_1_16_5(&mut self, name: &str, i: u8, v: &'a MetaValue) {
        const RAIDERS: &[&str] = &[
            "evoker",
            "illusioner",
            "pillager",
            "ravager",
            "vindicator",
            "witch",
        ];
        const AGEABLE: &[&str] = &[
            "bee",
            "cat",
            "chicken",
            "cow",
            "donkey",
            "fox",
            "hoglin",
            "horse",
            "llama",
            "mooshroom",
            "mule",
            "ocelot",
            "panda",
            "parrot",
            "pig",
            "polar_bear",
            "rabbit",
            "sheep",
            "skeleton_horse",
            "strider",
            "trader_llama",
            "turtle",
            "villager",
            "wandering_trader",
            "wolf",
            "zombie_horse",
        ];
        const CATS: [&str; 11] = [
            "minecraft:tabby",
            "minecraft:black",
            "minecraft:red",
            "minecraft:siamese",
            "minecraft:british_shorthair",
            "minecraft:calico",
            "minecraft:persian",
            "minecraft:ragdoll",
            "minecraft:white",
            "minecraft:jellie",
            "minecraft:all_black",
        ];
        if i == 15 && AGEABLE.contains(&name) {
            return self.switch("baby", v);
        }
        if i == 15 && RAIDERS.contains(&name) {
            return self.switch("is_celebrating", v);
        }
        match (name, i) {
            ("horse" | "donkey" | "mule" | "llama" | "trader_llama", 16)
            | ("skeleton_horse" | "zombie_horse", 16) => {
                self.int("flags", v);
                self.bit("saddled", v, 4);
            }
            ("horse" | "donkey" | "mule" | "llama" | "trader_llama", 17)
            | ("skeleton_horse" | "zombie_horse" | "cat" | "parrot" | "wolf", 17) => {
                self.plain("owneruuid", v);
            }
            ("horse", 18) => self.int("type_variant", v),
            ("donkey" | "mule" | "llama" | "trader_llama", 18) => self.switch("chest", v),
            ("llama" | "trader_llama", 19) => self.int("strength", v),
            ("llama" | "trader_llama", 20) => self.carpet(v),
            ("llama" | "trader_llama", 21) => self.int("variant", v),
            ("bat" | "blaze" | "cave_spider" | "iron_golem" | "spider" | "vex", 15)
            | ("bee" | "cat" | "parrot" | "wolf", 16)
            | ("fox", 17)
            | ("panda", 21) => self.int("flags", v),
            // 26.x sends until when; here it is how long still.
            ("bee", 17) | ("wolf", 20) => self.put("angry", DataValue::Bool(int(v) > 0)),
            ("cat", 18) => self.put("variant", DataValue::Name(pick(&CATS, int(v) as i32))),
            ("cat", 19) => self.switch("is_lying", v),
            ("cat", 20) => self.switch("relax_state_one", v),
            ("cat", 21) | ("wolf", 19) => self.int("collar_color", v),
            ("wolf", 18) => self.switch("interested", v),
            ("parrot", 18) => self.int("variant", v),
            ("creeper", 15..=17) => {
                self.list(i, 15, &["swell_dir", "is_powered", "is_ignited"], v);
            }
            ("dolphin", 15..=17) => {
                self.list(i, 15, &["treasure_pos", "got_fish", "moistness_level"], v);
            }
            ("ender_dragon", 15) => self.int("phase", v),
            ("enderman", 15..=17) => {
                self.list(i, 15, &["carry_state", "creepy", "stared_at"], v);
            }
            ("cod" | "salmon" | "pufferfish" | "tropical_fish", 15) => {
                self.switch("from_bucket", v);
            }
            ("pufferfish", 16) => self.int("puff_state", v),
            ("tropical_fish", 16) => self.int("type_variant", v),
            ("fox", 16) | ("rabbit", 16) => self.int("type", v),
            ("fox", 18 | 19) => self.list(i, 18, &["trusted_0", "trusted_1"], v),
            ("ghast", 15) => self.switch("is_charging", v),
            ("guardian" | "elder_guardian", 15 | 16) => {
                self.list(i, 15, &["moving", "attack_target"], v);
            }
            ("hoglin", 16) | ("piglin" | "piglin_brute", 15) => {
                self.switch("immune_to_zombification", v);
            }
            ("piglin", 16) | ("zoglin", 15) => self.switch("baby", v),
            ("piglin", 17) | ("pillager", 16) => self.switch("is_charging_crossbow", v),
            ("piglin", 18) => self.switch("is_dancing", v),
            ("evoker" | "illusioner", 16) => self.int("spell_casting", v),
            ("witch", 16) => self.switch("using_item", v),
            ("villager" | "wandering_trader" | "panda", 16) => self.int("unhappy_counter", v),
            ("villager", 17) => self.plain("villager_data", v),
            ("mooshroom", 16) => {
                let brown = matches!(v, MetaValue::String(s) if &**s == "brown");
                self.put("type", DataValue::Int(brown.into()));
            }
            ("ocelot", 16) => self.switch("trusting", v),
            ("panda", 17..=20) => self.list(
                i,
                17,
                &["sneeze_counter", "eat_counter", "main_gene", "hidden_gene"],
                v,
            ),
            ("phantom" | "slime" | "magma_cube", 15) => self.int("size", v),
            ("pig", 16) | ("strider", 18) => self.switch("saddled", v),
            ("pig", 17) | ("strider", 16) => self.int("boost_time", v),
            ("strider", 17) => self.switch("suffocating", v),
            ("polar_bear", 16) => self.switch("standing", v),
            ("sheep", 16) => self.int("wool", v),
            ("shulker", 15) => self.int("attach_face", v),
            ("shulker", 17) => self.int("peek", v),
            ("shulker", 18) => self.int("color", v),
            ("snow_golem", 15) => self.int("pumpkin", v),
            ("turtle", 16..=18) => {
                self.list(i, 16, &["home_pos", "has_egg", "laying_egg"], v);
            }
            ("wither", 15..=18) => self.list(i, 15, &WITHER, v),
            ("zombie" | "husk" | "drowned" | "zombie_villager" | "zombified_piglin", 15) => {
                self.switch("baby", v);
            }
            ("zombie" | "husk" | "drowned" | "zombie_villager" | "zombified_piglin", 16) => {
                self.int("special_type", v);
            }
            ("zombie" | "husk" | "drowned" | "zombie_villager" | "zombified_piglin", 17) => {
                self.switch("drowned_conversion", v);
            }
            ("zombie_villager", 18) => self.switch("converting", v),
            ("zombie_villager", 19) => self.plain("villager_data", v),
            _ => {}
        }
    }

    fn object_1_16_5(&mut self, name: &str, i: u8, v: &'a MetaValue) {
        match (name, i) {
            ("area_effect_cloud", _) => {
                self.list(i, 7, &["radius", "effect_color", "waiting", "particle"], v);
            }
            ("boat", 10) => self.boat(v),
            ("boat", 7..=13) => self.list(
                i,
                7,
                &[
                    "hurt",
                    "hurtdir",
                    "damage",
                    "",
                    "paddle_left",
                    "paddle_right",
                    "bubble_time",
                ],
                v,
            ),
            (_, 7..=9) if name.ends_with("minecart") => {
                self.list(i, 7, &["hurt", "hurtdir", "damage"], v);
            }
            (_, 10..=12) if name.ends_with("minecart") => self.cart_block(i, 10, v),
            ("furnace_minecart", 13) => self.switch("fuel", v),
            ("command_block_minecart", 13 | 14) => {
                self.list(i, 13, &["command_name", "last_output"], v);
            }
            ("end_crystal", 7 | 8) => self.list(i, 7, &["beam_target", "show_bottom"], v),
            ("falling_block", 7) => self.plain("start_pos", v),
            ("firework_rocket", 7..=9) => {
                let names = ["fireworks_item", "attached_to_target", "shot_at_angle"];
                self.list(i, 7, &names, v);
            }
            ("fishing_bobber", 7 | 8) => self.list(i, 7, &["hooked_entity", "biting"], v),
            ("item", 7) => self.plain("item", v),
            ("item_frame", 7 | 8) => self.list(i, 7, &["item", "rotation"], v),
            ("arrow" | "spectral_arrow" | "trident", 7) => self.int("flags", v),
            ("arrow" | "spectral_arrow" | "trident", 8) => self.int("pierce_level", v),
            ("arrow", 9) => self.int("effect_color", v),
            ("trident", 9 | 10) => self.list(i, 9, &["loyalty", "foil"], v),
            ("tnt", 7) => self.int("fuse", v),
            ("wither_skull", 7) => self.switch("dangerous", v),
            (
                "egg" | "ender_pearl" | "experience_bottle" | "eye_of_ender" | "fireball"
                | "potion" | "small_fireball" | "snowball",
                7,
            ) => self.plain("item_stack", v),
            _ => {}
        }
    }

    // ---- 26.x: the game's own names ----

    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    fn modern(&mut self, i: u8, v: &'a MetaValue) {
        let Some(name) = modern_field(self.e, i) else {
            return;
        };
        match v {
            MetaValue::Pose(p) => {
                let poses = &ghast_data::modern::POSES;
                self.put("pose", DataValue::Name(pick(poses, *p)));
            }
            MetaValue::Enum(serializer, id) => {
                let v = match constant(*serializer) {
                    Some(Constant::Registry(r)) => DataValue::Registry(r, *id),
                    Some(Constant::Names(n)) => DataValue::Name(pick(n, *id)),
                    None => DataValue::Raw(v),
                };
                self.put(name, v);
            }
            // An optional block state: 0 is none.
            MetaValue::Raw(15, b) => {
                let state = ghast_protocol::Reader::new(b).read_varint().unwrap_or(0);
                let v = match state {
                    0 => DataValue::Unset,
                    s => DataValue::Block(s as u32),
                };
                self.put(name, v);
            }
            _ => self.plain(name, v),
        }
    }

    #[cfg(not(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    )))]
    fn modern(&mut self, _: u8, _: &'a MetaValue) {}
}

const STAND: [&str; 7] = [
    "client_flags",
    "head_pose",
    "body_pose",
    "left_arm_pose",
    "right_arm_pose",
    "left_leg_pose",
    "right_leg_pose",
];
const WITHER: [&str; 4] = ["target_a", "target_b", "target_c", "inv"];

/// What the number of a 26.x [`MetaValue::Enum`] stands for, by its serializer.
#[cfg(any(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
enum Constant {
    /// An index into a registry the server sent.
    Registry(&'static str),
    /// One of the game's own constants.
    Names(&'static [&'static str]),
}

/// (Checked against the serializers' names in the jars: `tests/data_names.rs`.)
#[cfg(any(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
fn constant(serializer: u8) -> Option<Constant> {
    use Constant::{Names, Registry};
    Some(match serializer {
        21 => Registry("minecraft:cat_variant"),
        22 => Registry("minecraft:cat_sound_variant"),
        23 => Registry("minecraft:cow_variant"),
        24 => Registry("minecraft:cow_sound_variant"),
        25 => Registry("minecraft:wolf_variant"),
        26 => Registry("minecraft:wolf_sound_variant"),
        27 => Registry("minecraft:frog_variant"),
        28 => Registry("minecraft:pig_variant"),
        29 => Registry("minecraft:pig_sound_variant"),
        30 => Registry("minecraft:chicken_variant"),
        31 => Registry("minecraft:chicken_sound_variant"),
        32 => Registry("minecraft:zombie_nautilus_variant"),
        35 => Names(&[
            "idling",
            "feeling_happy",
            "scenting",
            "sniffing",
            "searching",
            "digging",
            "rising",
        ]),
        36 => Names(&["idle", "rolling", "scared", "unrolling"]),
        37 => Names(&[
            "idle",
            "getting_item",
            "getting_no_item",
            "dropping_item",
            "dropping_no_item",
        ]),
        38 => Names(&["unaffected", "exposed", "weathered", "oxidized"]),
        42 => Names(&["left", "right"]),
        43 => Names(&DYES),
        _ => return None,
    })
}

/// The name of data index `i` of a 26.x entity.
#[cfg(any(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
fn modern_field(e: &Entity, i: u8) -> Option<&'static str> {
    use crate::generated::data_names as g;
    let types: &[u8] = match e.era {
        #[cfg(feature = "v26_1")]
        Era::V26 => &g::V26_1,
        #[cfg(feature = "v26_2")]
        Era::V26_2 => &g::V26_2,
        #[cfg(feature = "v26_3")]
        Era::V26_3 => &g::V26_3,
        #[cfg(feature = "v26_4")]
        Era::V26_4 => &g::V26_4,
        _ => return None,
    };
    let ty = match e.entity_type() {
        crate::entity::EntityType::Registry(t) => t,
        // (the tracker's own class for players)
        _ => e.m.td?.id,
    };
    let list = usize::from(*types.get(usize::from(ty))?);
    let span = |ends: &'static [u16], k: usize| {
        let from = if k == 0 { 0 } else { ends[k - 1] };
        usize::from(from)..usize::from(ends[k])
    };
    let field = *g::FIELDS
        .get(span(&g::LIST_ENDS, list))?
        .get(usize::from(i))?;
    g::NAMES.get(span(&g::NAME_ENDS, usize::from(field)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::EntityType;

    fn entity(era: Era, ty: EntityType, data: Vec<(u8, MetaValue)>) -> Entity {
        let mut e = Entity::new(1, ty);
        e.era = era;
        if era == Era::V1_16 {
            e.living = !matches!(ty, EntityType::Registry(6 | 37 | 39 | 48));
        }
        for (i, v) in data {
            e.meta.set(i, v);
        }
        e
    }

    fn named(e: &Entity) -> Vec<(&'static str, String)> {
        let show = |v: DataValue<'_>| match v {
            DataValue::Text(c) => c.to_json(),
            v => format!("{v:?}"),
        };
        (e.named_data().into_iter())
            .map(|(n, v)| (n, show(v)))
            .collect()
    }

    /// The same mob says the same on every old version, however its data looks.
    #[test]
    fn old_versions_speak_the_new_names() {
        use MetaValue as V;
        // A tamed, sitting baby wolf with a red collar.
        let dye = |v: &str| ("collar_color", v.to_owned());
        let baby = ("baby", "Bool(true)".to_owned());
        let flags = ("flags", "Int(5)".to_owned());
        let e = entity(
            Era::V1_8,
            EntityType::LegacyMob(95),
            vec![(12, V::Byte(-1)), (16, V::Byte(5)), (20, V::Byte(1))],
        );
        let angry = ("angry", "Bool(false)".to_owned());
        assert_eq!(
            named(&e),
            [baby.clone(), flags.clone(), angry.clone(), dye("Int(14)")]
        );
        let e = entity(
            Era::V1_12,
            EntityType::LegacyMob(95),
            vec![(12, V::Bool(true)), (13, V::Byte(5)), (17, V::VarInt(1))],
        );
        assert_eq!(
            named(&e),
            [baby.clone(), flags.clone(), angry, dye("Int(14)")]
        );
        #[cfg(feature = "v1_16_5")]
        {
            let e = entity(
                Era::V1_16,
                EntityType::Registry(wolf_1_16()),
                vec![(15, V::Bool(true)), (16, V::Byte(5)), (19, V::VarInt(14))],
            );
            assert_eq!(named(&e), [baby, flags, dye("Int(14)")]);
        }
    }

    #[cfg(feature = "v1_16_5")]
    fn wolf_1_16() -> u16 {
        (0..200)
            .find(|&i| {
                crate::v1_16_5::info(EntityType::Registry(i)).is_some_and(|t| t.name == "wolf")
            })
            .unwrap()
    }

    #[test]
    fn values_of_1_8() {
        use MetaValue as V;
        // An enderman with grass (2), a horse with a saddle that rears, a chest minecart whose
        // block is not shown, a name.
        let e = entity(
            Era::V1_8,
            EntityType::LegacyMob(58),
            vec![(16, V::Short(2 | 3 << 12)), (2, V::String("§cE".into()))],
        );
        let n = named(&e);
        assert_eq!(n[0], ("carry_state", format!("Block({})", 2 << 4 | 3)));
        assert_eq!(n[1], ("custom_name", "\"§cE\"".to_owned()));
        let e = entity(
            Era::V1_8,
            EntityType::LegacyMob(100),
            vec![(16, V::Int(2 | 4 | 64))],
        );
        assert_eq!(
            named(&e),
            [
                ("flags", "Int(34)".to_owned()),
                ("saddled", "Bool(true)".to_owned()),
                ("chest", "Bool(false)".to_owned()),
            ]
        );
        for (shown, want) in [(0, "Unset"), (1, "Block(864)")] {
            let e = entity(
                Era::V1_8,
                EntityType::LegacyObject(10),
                vec![(20, V::Int(54)), (22, V::Byte(shown))],
            );
            assert_eq!(named(&e), [("custom_display_block", want.to_owned())]);
        }
    }

    /// Any value at any index of any type gives names or nothing, never a panic.
    #[test]
    fn odd_values_are_taken() {
        use MetaValue as V;
        let values = [
            V::Byte(-128),
            V::Short(-1),
            V::Int(i32::MIN),
            V::VarInt(i32::MAX),
            V::Float(f32::NAN),
            V::String("x".into()),
            V::Chat("{".into()),
            V::OptChat(None),
            V::Item(None),
            V::Bool(true),
            V::Rotation([0.0; 3]),
            V::OptBlockPos(None),
            V::BlockState(-1),
            V::OptVarInt(i32::MIN),
            V::Pose(-5),
            V::Nbt(bytes::Bytes::from_static(&[10, 0, 0])),
            V::VillagerData([-1, 99, 0]),
            V::Enum(200, -1),
            V::Raw(15, bytes::Bytes::new()),
            V::Component(bytes::Bytes::new()),
        ];
        let types = |era| {
            let old =
                (0..=255).flat_map(|t| [EntityType::LegacyMob(t), EntityType::LegacyObject(t)]);
            let new = (0..300).map(EntityType::Registry);
            let all: Vec<EntityType> = match era {
                Era::V1_8 | Era::V1_12 => old.chain([EntityType::Player]).collect(),
                _ => new.chain([EntityType::Player]).collect(),
            };
            all
        };
        for era in [Era::V1_8, Era::V1_12, Era::V1_16, Era::V26_4] {
            for ty in types(era) {
                for v in &values {
                    let mut e = entity(era, ty, (0..40).map(|i| (i, v.clone())).collect());
                    let _ = e.named_data();
                    e.living = !e.living;
                    for (n, _) in e.named_data() {
                        assert!(!n.is_empty(), "{era:?} {ty:?} {v:?}");
                    }
                }
            }
        }
    }
}
