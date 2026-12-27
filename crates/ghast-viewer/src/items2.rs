//! An item stack as wire revision 2 has it (`docs/protocol.md`, `Item` in `protocol2.ts`): what is
//! drawn or named in a tooltip, in one shape for every version, and nothing else of its data. The
//! library reads the data ([`ItemLook`]); here it is chosen and cut to size.

use ghast_inventory::look::Rarity;
use ghast_inventory::{Inventory, ItemLook, Stack, TradeOffer, Version as Inv};
use ghast_protocol::nbt::Tag;
use serde_json::{Map, Value, json};

use crate::limits;
use crate::tiles::num;

/// What an item needs of the session besides itself.
pub(crate) struct Items<'a> {
    pub(crate) version: Inv,
    /// Knows the names of the server's registries.
    pub(crate) inventory: Option<&'a Inventory>,
    /// The served path of a skin by its URL (`None`: not here yet).
    pub(crate) skin: &'a mut dyn FnMut(&str) -> Option<String>,
}

/// Whether there is something in a slot.
pub(crate) fn there(stack: Option<&Stack>) -> Option<&Stack> {
    stack.filter(|s| s.id() > 0 && s.count() > 0)
}

/// What the tooltip leaves out.
#[derive(Default)]
struct Hidden {
    all: bool,
    enchantments: bool,
    stored: bool,
    effects: bool,
    unbreakable: bool,
}

impl Items<'_> {
    /// The item of a slot, `null` for an empty one.
    pub(crate) fn slot(&mut self, stack: Option<&Stack>) -> Value {
        there(stack).map_or(Value::Null, |s| self.item(s))
    }

    fn id(&self, st: &Stack) -> String {
        st.item_name(self.version)
            .map_or_else(|| format!("#{}", st.id()), |n| format!("minecraft:{n}"))
    }

    pub(crate) fn item(&mut self, st: &Stack) -> Value {
        let v = self.version;
        let legacy = matches!(v, Inv::V1_8 | Inv::V1_12);
        let mut j = Map::new();
        let mut put = |key: &str, value: Value| {
            j.insert(key.into(), value);
        };
        put("id", self.id(st).into());
        if st.count() != 1 {
            put("count", st.count().into());
        }
        // most stacks are plain
        let plain = match st.data() {
            ghast_inventory::ItemData::None => true,
            ghast_inventory::ItemData::Nbt(n) => n.is_end(),
            #[allow(unreachable_patterns)] // (a build without 26.x)
            _ => false,
        };
        let look = match self.inventory {
            Some(inv) => inv.look(st),
            None => ItemLook::new(st, v),
        };
        let wear = look.wear();
        // (before 1.13 the damage may say which kind it is)
        let damage = if legacy {
            i32::from(st.damage())
        } else {
            wear.map_or(0, |w| w.damage)
        };
        if damage != 0 {
            put("damage", damage.into());
        }
        if let Some(w) = wear {
            put("max", w.max.into());
        }
        let rarity = match look.rarity() {
            Rarity::Uncommon => 1,
            Rarity::Rare => 2,
            Rarity::Epic => 3,
            _ => 0,
        };
        if rarity > 0 {
            put("rarity", rarity.into());
        }
        if let Some(g) = look.glint() {
            put("glint", g.into());
        }
        if let Some(map) = look.map_id() {
            put("map", map.into());
        }
        if plain {
            return Value::Object(j);
        }

        let hidden = hidden(st, v);
        if hidden.all {
            put("quiet", true.into());
        }
        let ench: Vec<Value> = (look.enchantments().iter())
            .filter(|e| {
                !(if e.stored {
                    hidden.stored
                } else {
                    hidden.enchantments
                })
            })
            .take(limits::ENCHANTMENTS)
            .map(|e| json!([limits::name(&e.name), e.level]))
            .collect();
        if !ench.is_empty() {
            put("ench", ench.into());
        }
        if look.unbreakable() && !hidden.unbreakable {
            put("unbreakable", true.into());
        }
        if let Some(dye) = look.dye() {
            put("dye", dye.into());
        }
        if let Some(t) = look.trim() {
            let trim = json!({
                "material": limits::name(&t.material),
                "pattern": limits::name(&t.pattern),
            });
            put("trim", trim);
        }
        if let Some(m) = look.model() {
            put("model", limits::name(&m).into());
        }
        if let Some(c) = look.custom_model_data() {
            put("cmd", custom_model(&c));
        }
        if let Some(p) = look.potion() {
            if let Some(brew) = &p.potion {
                put("brew", limits::name(brew).into());
            }
            if let Some(c) = p.color {
                put("potion", c.into());
            }
            if !p.effects.is_empty() && !hidden.effects {
                let effects: Vec<Value> = (p.effects.iter().take(limits::ENCHANTMENTS))
                    .map(|e| json!([effect_name(e.id), e.amplifier, e.duration]))
                    .collect();
                put("effects", effects.into());
            }
        }
        if let Some(raw) = look.profile().and_then(|p| p.textures)
            && let Some(url) = crate::skins::parse_textures(&raw).and_then(|t| t.skin)
            && let Some(path) = (self.skin)(&url)
        {
            put("skin", path.into());
        }
        if let Some(b) = look.banner() {
            let layers: Vec<Value> = (b.layers.iter().take(limits::LAYERS))
                .map(|l| json!([limits::name(&l.pattern), l.dye]))
                .collect();
            let mut banner = json!({ "patterns": layers });
            if let Some(base) = b.base {
                banner["base"] = base.into();
            }
            put("banner", banner);
        }
        if let Some(inside) = look.bundle().filter(|b| !b.is_empty()) {
            let inside: Vec<Value> = (inside.iter().take(limits::ENCHANTMENTS))
                .map(|s| json!({"id": self.id(s), "count": s.count()}))
                .collect();
            put("bundle", inside.into());
        }
        if let Some(loaded) = look.charged_projectiles().first() {
            put("charged", self.id(loaded).into());
        }
        if let Some(f) = crate::fireworks::read(st, v) {
            if !f.bursts.is_empty() {
                put("fireworks", f.bursts.into());
            }
            if let Some(n) = f.flight {
                put("flight", n.into());
            }
        }
        if let Some(n) = look.custom_name() {
            put("name", limits::text(n.to_value(), limits::SHORT));
        }
        let title = look.item_name().map(|n| n.to_value());
        if let Some(t) = title.or_else(|| Some(look.book_title()?.into())) {
            put("title", limits::text(t, limits::SHORT));
        }
        let mut left = limits::LORE_CHARS;
        let lore: Vec<Value> = (look.lore().iter().take(limits::LORE))
            .map(|l| {
                let line = limits::text(l.to_value(), left.min(limits::SHORT));
                left = left.saturating_sub(limits::weight(&line));
                line
            })
            .collect();
        if !lore.is_empty() {
            put("lore", lore.into());
        }
        let whole = Value::Object(j);
        if limits::weight(&whole) <= limits::ITEM_BYTES {
            return whole;
        }
        // (styles of every letter: nobody reads that)
        let mut cut = whole;
        if let Some(o) = cut.as_object_mut() {
            o.remove("lore");
        }
        cut
    }

    /// A villager's trade; the first price as it is now, with demand and reputation.
    pub(crate) fn offer(&mut self, o: &TradeOffer) -> Value {
        let mut j = Map::new();
        if let Some(first) = there(o.first.as_ref()) {
            let n = first.count();
            let more = (n.wrapping_mul(o.demand) as f32 * o.price_multiplier).floor() as i32;
            let now = n
                .saturating_add(more.max(0))
                .saturating_add(o.special_price);
            let now = now.clamp(1, first.max_stack_size(self.version).max(1));
            j.insert("buy".into(), self.item(&first.with_count(now)));
        }
        if let Some(second) = there(o.second.as_ref()) {
            j.insert("buy2".into(), self.item(second));
        }
        if let Some(sold) = there(o.result.as_ref()) {
            j.insert("sell".into(), self.item(sold));
        }
        if o.disabled() {
            j.insert("out".into(), true.into());
        }
        Value::Object(j)
    }
}

/// What the item's `HideFlags`, on 26.x its `tooltip_display`, hides.
fn hidden(st: &Stack, v: Inv) -> Hidden {
    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    if let Some(c) = st.components() {
        use ghast_inventory::modern::component_id;
        let read = || -> Option<Hidden> {
            let b = c.get(component_id(v, "tooltip_display")?)?;
            let mut r = ghast_protocol::Reader::new(&b);
            if v == Inv::V26_4 {
                // (whether long lines are broken)
                r.read_bool().ok()?;
            }
            let mut h = Hidden {
                all: r.read_bool().ok()?,
                ..Hidden::default()
            };
            for _ in 0..r.read_varint().ok()?.min(256) {
                let ty = Some(r.read_varint().ok()?);
                h.enchantments |= ty == component_id(v, "enchantments");
                h.stored |= ty == component_id(v, "stored_enchantments");
                h.effects |= ty == component_id(v, "potion_contents");
                h.unbreakable |= ty == component_id(v, "unbreakable");
            }
            Some(h)
        };
        return read().unwrap_or_default();
    }
    let _ = v;
    let flags = st.nbt().and_then(|n| match n.parse().ok()??.tag {
        Tag::Compound(c) => Some(num(c.get("HideFlags"))),
        _ => None,
    });
    let flags = flags.unwrap_or(0);
    Hidden {
        all: false,
        enchantments: flags & 1 != 0,
        stored: flags & 32 != 0,
        effects: flags & 32 != 0,
        unbreakable: flags & 4 != 0,
    }
}

/// Custom model data: 1.14's one number as a number, the lists of 26.x where they have anything.
fn custom_model(c: &ghast_inventory::look::CustomModelData) -> Value {
    let most = limits::ENCHANTMENTS;
    if let ([n], [], [], []) = (&c.floats[..], &c.flags[..], &c.strings[..], &c.colors[..]) {
        return limits::finite(*n, 0.0).into();
    }
    let mut j = Map::new();
    if !c.floats.is_empty() {
        let list = c.floats.iter().take(most);
        let list: Vec<Value> = list.map(|&f| limits::finite(f, 0.0).into()).collect();
        j.insert("floats".into(), list.into());
    }
    if !c.flags.is_empty() {
        j.insert("flags".into(), json!(&c.flags[..c.flags.len().min(most)]));
    }
    if !c.strings.is_empty() {
        let list = c.strings.iter().take(most);
        let list: Vec<&str> = list.map(|s| limits::name(s)).collect();
        j.insert("strings".into(), json!(list));
    }
    if !c.colors.is_empty() {
        let list = c.colors.iter().take(most).map(|c| c & 0xff_ffff);
        j.insert("colors".into(), list.collect());
    }
    j.into()
}

/// The names of effects by their number, from 1 on (the same in every version).
const EFFECTS: [&str; 41] = [
    "speed",
    "slowness",
    "haste",
    "mining_fatigue",
    "strength",
    "instant_health",
    "instant_damage",
    "jump_boost",
    "nausea",
    "regeneration",
    "resistance",
    "fire_resistance",
    "water_breathing",
    "invisibility",
    "blindness",
    "night_vision",
    "hunger",
    "weakness",
    "poison",
    "wither",
    "health_boost",
    "absorption",
    "saturation",
    "glowing",
    "levitation",
    "luck",
    "unluck",
    "slow_falling",
    "conduit_power",
    "dolphins_grace",
    "bad_omen",
    "hero_of_the_village",
    "darkness",
    "trial_omen",
    "raid_omen",
    "wind_charged",
    "weaving",
    "oozing",
    "infested",
    "breath_of_the_nautilus",
    "freezing",
];

/// `minecraft:speed` for 1.
pub(crate) fn effect_name(id: i32) -> String {
    let i = usize::try_from(i64::from(id) - 1).ok();
    match i.and_then(|i| EFFECTS.get(i)) {
        Some(n) => format!("minecraft:{n}"),
        None => format!("#{id}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ghast_protocol::nbt::{Compound, List, NamedTag, RawNbt};

    /// `{"textures":{"SKIN":{"url":"http://t/1"}}}`
    const TEXTURES: &str = "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHA6Ly90LzEifX19";

    fn text(s: &str) -> Tag {
        Tag::String(s.into())
    }

    fn map(l: Vec<(&str, Tag)>) -> Tag {
        Tag::Compound(Compound(
            l.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
        ))
    }

    fn many(items: Vec<Tag>) -> Tag {
        let elem_type = items.first().map_or(0, Tag::type_id);
        Tag::List(List { elem_type, items })
    }

    fn id(v: Inv, name: &str) -> i32 {
        (1..3000)
            .find(|&i| Stack::new(i, 1, 0).item_name(v) == Some(name))
            .unwrap_or_else(|| panic!("{v:?} {name}"))
    }

    fn read(v: Inv, st: &Stack) -> Value {
        let inventory = Inventory::new(v).unwrap();
        Items {
            version: v,
            inventory: Some(&inventory),
            skin: &mut |url| (url == "http://t/1").then(|| "skins/a.png".into()),
        }
        .slot(Some(st))
    }

    fn tagged(v: Inv, name: &str, tag: Vec<(&str, Tag)>) -> Value {
        let root = NamedTag {
            name: String::new(),
            tag: map(tag),
        };
        let nbt = RawNbt::from_named(&root).unwrap();
        read(v, &Stack::new(id(v, name), 1, 0).with_nbt(Some(nbt)))
    }

    #[test]
    fn plain_stacks_say_little() {
        assert_eq!(
            read(Inv::V1_8, &Stack::new(351, 3, 4)),
            json!({"id": "minecraft:dye", "count": 3, "damage": 4})
        );
        assert_eq!(
            read(Inv::V1_12, &Stack::new(276, 1, 5)),
            json!({"id": "minecraft:diamond_sword", "damage": 5, "max": 1561})
        );
        // the damage of a map is its number
        assert_eq!(
            read(Inv::V1_12, &Stack::new(358, 1, 7)),
            json!({"id": "minecraft:filled_map", "damage": 7, "map": 7})
        );
        assert_eq!(read(Inv::V1_8, &Stack::new(1, 0, 0)), Value::Null);
        assert_eq!(read(Inv::V1_8, &Stack::new(9999, 1, 0))["id"], "#9999");
        // glitters by its own (the page knows): nothing said; its name is coloured
        let star = Stack::new(id(Inv::V1_16_5, "nether_star"), 1, 0);
        let want = json!({"id": "minecraft:nether_star", "rarity": 1});
        assert_eq!(read(Inv::V1_16_5, &star), want);
    }

    #[test]
    fn tags_of_the_older_versions() {
        let ench = |id: Tag| many(vec![map(vec![("id", id), ("lvl", Tag::Short(3))])]);
        let boots = tagged(
            Inv::V1_8,
            "leather_boots",
            vec![
                ("display", map(vec![("color", Tag::Int(0x10_2030))])),
                ("ench", ench(Tag::Short(0))),
                ("HideFlags", Tag::Int(1)),
                ("Unbreakable", Tag::Byte(1)),
            ],
        );
        // glitters, but nobody is told why
        assert_eq!(
            boots,
            json!({
                "id": "minecraft:leather_boots", "rarity": 2, "glint": true,
                "dye": 0x10_2030, "unbreakable": true,
            })
        );
        let sword = tagged(
            Inv::V1_16_5,
            "diamond_sword",
            vec![
                ("Enchantments", ench(text("minecraft:sharpness"))),
                ("CustomModelData", Tag::Int(7)),
                ("Damage", Tag::Int(9)),
                (
                    "display",
                    map(vec![
                        ("Name", text(r#"{"text":"Fang","color":"red"}"#)),
                        ("Lore", many(vec![text(r#"{"text":"old"}"#)])),
                    ]),
                ),
            ],
        );
        assert_eq!(
            sword,
            json!({
                "id": "minecraft:diamond_sword", "damage": 9, "max": 1561, "rarity": 2,
                "glint": true, "ench": [["minecraft:sharpness", 3]], "cmd": 7.0,
                "name": {"text": "Fang", "color": "red"}, "lore": [{"text": "old"}],
            })
        );
        let head = map(vec![(
            "Properties",
            map(vec![(
                "textures",
                many(vec![map(vec![("Value", text(TEXTURES))])]),
            )]),
        )]);
        let head = tagged(Inv::V1_16_5, "player_head", vec![("SkullOwner", head)]);
        assert_eq!(head["skin"], "skins/a.png");
        let potion = tagged(
            Inv::V1_12,
            "potion",
            vec![
                ("Potion", text("minecraft:swiftness")),
                ("CustomPotionColor", Tag::Int(0xff)),
            ],
        );
        assert_eq!(
            (&potion["brew"], &potion["potion"], &potion["glint"]),
            (&json!("minecraft:swiftness"), &json!(0xff), &json!(true))
        );
        let pattern = map(vec![("Pattern", text("bs")), ("Color", Tag::Int(1))]);
        let shield = map(vec![
            ("Base", Tag::Int(0)),
            ("Patterns", many(vec![pattern])),
        ]);
        let shield = tagged(Inv::V1_16_5, "shield", vec![("BlockEntityTag", shield)]);
        assert_eq!(
            shield["banner"],
            json!({"base": "white", "patterns": [["stripe_bottom", "orange"]]})
        );
    }

    /// What it does is read in `fireworks.rs`.
    #[test]
    fn a_rocket_says_what_it_does() {
        let burst = map(vec![("Colors", Tag::IntArray(vec![255]))]);
        let c = map(vec![
            ("Flight", Tag::Byte(1)),
            ("Explosions", many(vec![burst])),
        ]);
        assert_eq!(
            tagged(Inv::V1_8, "fireworks", vec![("Fireworks", c)]),
            json!({"id": "minecraft:fireworks", "flight": 1,
                "fireworks": [{"shape": "small_ball", "colors": [255]}]})
        );
    }

    /// 26.x: components, with a tooltip that hides them.
    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    #[test]
    fn components_of_26() {
        use ghast_inventory::ItemData;
        use ghast_inventory::modern::component_id;
        use ghast_protocol::types::slot::v775::ComponentPatch;
        type Parts = fn(&[(i32, &[u8])], &[i32]) -> ComponentPatch;
        let all: [(Inv, Parts); 4] = [
            (Inv::V26_1, ComponentPatch::from_parts),
            (Inv::V26_2, ComponentPatch::from_parts_776),
            (Inv::V26_3, ComponentPatch::from_parts_777),
            (Inv::V26_4, ComponentPatch::from_parts_778),
        ];
        for (v, patch) in all.into_iter().filter(|(v, _)| v.is_enabled()) {
            let c = |name| component_id(v, name).unwrap();
            let dyed = 0x10_2030i32.to_be_bytes();
            let model = b"\x07a:horned";
            let name = b"\x08\x00\x02Bo";
            // (a component id above 127 would take two bytes; 26.4 begins with another switch)
            let first = usize::from(v != Inv::V26_4);
            let hidden = [1, 0, 1, u8::try_from(c("unbreakable")).unwrap()];
            let parts = [
                (c("dyed_color"), &dyed[..]),
                (c("item_model"), &model[..8]),
                (c("custom_name"), &name[..]),
                (c("enchantment_glint_override"), &[1][..]),
                (c("unbreakable"), &[][..]),
                (c("tooltip_display"), &hidden[first..]),
            ];
            let st = Stack::new(id(v, "leather_boots"), 1, 0)
                .with_data(ItemData::Components(Box::new(patch(&parts, &[]))));
            assert_eq!(
                read(v, &st),
                json!({
                    "id": "minecraft:leather_boots", "glint": true, "dye": 0x10_2030,
                    "model": "a:horne", "name": "Bo",
                }),
                "{v:?}"
            );
            let quiet = patch(&[(c("tooltip_display"), &[0, 1, 0][first..])], &[]);
            let st = st.with_data(ItemData::Components(Box::new(quiet)));
            assert_eq!(read(v, &st)["quiet"], true, "{v:?}");
        }
    }

    #[test]
    fn prices_follow_demand() {
        let v = Inv::V1_16_5;
        let inventory = Inventory::new(v).unwrap();
        let mut items = Items {
            version: v,
            inventory: Some(&inventory),
            skin: &mut |_| None,
        };
        let emerald = Stack::new(id(v, "emerald"), 10, 0);
        let mut o = TradeOffer::new(Some(emerald), None, Some(Stack::new(1, 1, 0)), 3, 3);
        (o.demand, o.price_multiplier, o.special_price) = (4, 0.2, -3);
        // 10 + floor(10 · 4 · 0.2) - 3
        let j = items.offer(&o);
        assert_eq!((&j["buy"]["count"], &j["out"]), (&json!(15), &json!(true)));
        o.special_price = -100;
        assert!(
            items.offer(&o)["buy"].get("count").is_none(),
            "one at least"
        );
    }
}
