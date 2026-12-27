//! What makes one stack look or read differently from another of its item: colours, trims, models,
//! glint, a head's skin, banner patterns, potion, names and lore, on every version. NBT up to
//! 1.16.5, data components on 26.x (the stack's own over its item's), in one form for both.
//!
//! [`Inventory::look`](crate::Inventory::look) gives an [`ItemLook`]; each of its methods answers one
//! question and reads only what that needs (the NBT tree is built once). `None` always means that the
//! stack says nothing about it: the item's own look counts then.
//!
//! ```no_run
//! # fn f(inv: &ghast_inventory::Inventory) {
//! if let Some(stack) = inv.held() {
//!     let look = inv.look(stack);
//!     for e in look.enchantments() {
//!         println!("{} {}", e.name, e.level);
//!     }
//!     if let Some(name) = look.custom_name() {
//!         println!("{}", name.to_json());
//!     }
//! }
//! # }
//! ```

use ghast_protocol::chat::Component;
use ghast_protocol::nbt::{Compound, Tag};
use uuid::Uuid;

use crate::item::{self, Enchantment, EnchantmentId, ItemText};
use crate::rules::Version;
use crate::stack::{Stack, last, number};

#[cfg(modern)]
use crate::item26::{self, HashRegistries};
#[cfg(modern)]
use crate::tables::{Mv, Names, kind as c};
#[cfg(modern)]
use bytes::Bytes;
#[cfg(modern)]
use ghast_protocol::codec::Reader;

/// The dye colours by id, 0 – 15 (wool's order).
pub const DYES: &[&str] = &[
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

/// The banner patterns' codes to 1.20.4 and their names since.
const PATTERNS: [(&str, &str); 41] = [
    ("b", "base"),
    ("bl", "square_bottom_left"),
    ("bo", "border"),
    ("br", "square_bottom_right"),
    ("bri", "bricks"),
    ("bs", "stripe_bottom"),
    ("bt", "triangle_bottom"),
    ("bts", "triangles_bottom"),
    ("cbo", "curly_border"),
    ("cr", "cross"),
    ("cre", "creeper"),
    ("cs", "stripe_center"),
    ("dls", "stripe_downleft"),
    ("drs", "stripe_downright"),
    ("flo", "flower"),
    ("glb", "globe"),
    ("gra", "gradient"),
    ("gru", "gradient_up"),
    ("hh", "half_horizontal"),
    ("hhb", "half_horizontal_bottom"),
    ("ld", "diagonal_left"),
    ("ls", "stripe_left"),
    ("lud", "diagonal_up_left"),
    ("mc", "circle"),
    ("moj", "mojang"),
    ("mr", "rhombus"),
    ("ms", "stripe_middle"),
    ("pig", "piglin"),
    ("rd", "diagonal_up_right"),
    ("rs", "stripe_right"),
    ("rud", "diagonal_right"),
    ("sc", "straight_cross"),
    ("sku", "skull"),
    ("ss", "small_stripes"),
    ("tl", "square_top_left"),
    ("tr", "square_top_right"),
    ("ts", "stripe_top"),
    ("tt", "triangle_top"),
    ("tts", "triangles_top"),
    ("vh", "half_vertical"),
    ("vhr", "half_vertical_right"),
];

/// Most bytes one answer copies of registry names: the server chooses how long they are and how often
/// a stack has each. (A stack with every enchantment there is needs about 2000.)
const MAX_NAMES: usize = 1 << 16;

/// Takes a name, and a little for what stands beside it, off what is `left` of [`MAX_NAMES`].
fn fits(left: &mut usize, name: &str) -> bool {
    let rest = left.checked_sub(name.len() + 32);
    *left = rest.unwrap_or(0);
    rest.is_some()
}

/// An armor trim (26.x), both by their registry names (`minecraft:gold`, `minecraft:sentry`), or
/// the asset names of ones the stack defines itself.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Trim {
    /// `minecraft:trim_material`.
    pub material: String,
    /// `minecraft:trim_pattern`.
    pub pattern: String,
}

/// The numbers and strings a resource pack's item models choose by.
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
pub struct CustomModelData {
    /// The numbers; 1.16.5's one number is the only one here.
    pub floats: Vec<f32>,
    /// The switches.
    pub flags: Vec<bool>,
    /// The strings.
    pub strings: Vec<String>,
    /// The colours, `0xRRGGBB`.
    pub colors: Vec<i32>,
}

/// An enchantment on a stack.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct NamedEnchantment {
    /// Its name (`minecraft:sharpness`), on every version.
    pub name: String,
    /// Its level.
    pub level: i32,
    /// Kept in an enchanted book and not in effect.
    pub stored: bool,
}

/// Whose head a player head is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct Profile {
    /// The player's name.
    pub name: Option<String>,
    /// The player's UUID.
    pub id: Option<Uuid>,
    /// The base64 `textures` property (JSON with the skin's URL). Without it a client asks the
    /// session server by name or UUID.
    pub textures: Option<String>,
    /// 26.x: a skin texture that a resource pack has, in place of the profile's (`skin_patch`).
    pub skin: Option<String>,
}

/// A status effect of a potion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct PotionEffect {
    /// The effect in the classic numbers (1 speed …; 26.x: the registry id + 1, the same numbers).
    pub id: i32,
    /// Its level − 1.
    pub amplifier: i32,
    /// How long it lasts, in ticks.
    pub duration: i32,
}

/// What is in a potion, a tipped arrow or a lingering cloud's bottle.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct PotionContents {
    /// The potion (`minecraft:swiftness`; 1.9+: 1.8.9 has it in [`Stack::damage`]).
    pub potion: Option<String>,
    /// A colour of its own, `0xRRGGBB`.
    pub color: Option<u32>,
    /// Effects of its own, beside the potion's.
    pub effects: Vec<PotionEffect>,
}

/// The layers on a banner or shield.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct Banner {
    /// The cloth's dye: a shield's, and a banner's on 1.8.9 and 1.12.2 (later each colour is an
    /// item).
    pub base: Option<&'static str>,
    /// The layers from the bottom up.
    pub layers: Vec<BannerLayer>,
}

/// One layer of a [`Banner`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct BannerLayer {
    /// The pattern by its name since 1.20.5, on every version (`stripe_bottom`; a server's own with
    /// its namespace).
    pub pattern: String,
    /// Its dye, one of [`DYES`].
    pub dye: &'static str,
}

/// How rare an item is: the colour of its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[non_exhaustive]
pub enum Rarity {
    /// White.
    #[default]
    Common,
    /// Yellow.
    Uncommon,
    /// Aqua.
    Rare,
    /// Light purple.
    Epic,
}

/// The wear of a stack that wears.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Wear {
    /// Damage taken.
    pub damage: i32,
    /// The damage it breaks at.
    pub max: i32,
}

/// One stack's look ([`Inventory::look`](crate::Inventory::look)).
#[derive(Debug, Clone)]
pub struct ItemLook<'a> {
    stack: &'a Stack,
    v: Version,
    /// The NBT root (1.8 – 1.16.5).
    nbt: Option<Compound>,
    #[cfg(modern)]
    names: Option<&'a HashRegistries>,
}

impl ItemText {
    /// The text as a component, on every version (`to_json` reads it as JSON).
    #[must_use]
    pub fn to_component(&self) -> Component {
        match self {
            ItemText::Legacy(s) => Component::from_text(&**s),
            ItemText::Json(s) => Component::from_json(&**s),
            #[cfg(modern)]
            ItemText::Nbt(n) => Component::from_nbt(n.clone()),
        }
    }
}

impl<'a> ItemLook<'a> {
    /// The look of `stack` on version `v`, without the names the server gave its registries: on
    /// 26.x trims, banner patterns and enchantments are then missing where the stack names them by
    /// number. [`Inventory::look`](crate::Inventory::look) knows them.
    #[must_use]
    pub fn new(stack: &'a Stack, v: Version) -> Self {
        ItemLook {
            stack,
            v,
            nbt: item::root(stack),
            #[cfg(modern)]
            names: None,
        }
    }

    /// The same with the names of the server's registries.
    #[cfg(modern)]
    #[must_use]
    pub fn with_registries(mut self, names: &'a HashRegistries) -> Self {
        self.names = Some(names);
        self
    }

    /// The stack.
    #[must_use]
    pub fn stack(&self) -> &'a Stack {
        self.stack
    }

    #[cfg(modern)]
    fn mv(&self) -> Option<Mv> {
        Mv::of(self.v)
    }

    /// The stack's own value of a component (`None` too when it took the item's away).
    #[cfg(modern)]
    fn own(&self, kind: i32) -> Option<Bytes> {
        item26::patched(self.mv()?, self.stack, kind)?
    }

    /// Entry `id` of a server registry.
    #[cfg(modern)]
    fn entry(&self, registry: &str, id: i32) -> Option<&'a str> {
        let names = self.names?.names(registry)?;
        names.get(usize::try_from(id).ok()?).map(String::as_str)
    }

    fn tag(&self, key: &str) -> Option<&Tag> {
        last(self.nbt.as_ref()?, key)
    }

    fn int(&self, key: &str) -> Option<i64> {
        number(self.tag(key)?)
    }

    /// [`Stack::enchantments`] or [`Stack::stored_enchantments`] from the tree at hand.
    fn enchants(&self, stored: bool) -> Vec<Enchantment> {
        match &self.nbt {
            Some(root) => item::nbt_enchantments(root, self.v, stored),
            None if stored => self.stack.stored_enchantments(self.v),
            None => self.stack.enchantments(self.v),
        }
    }

    /// The dye of armour that takes one, `0xRRGGBB` (1.8 – 1.16.5 `display.color`, 26.x
    /// `dyed_color`).
    #[must_use]
    pub fn dye(&self) -> Option<u32> {
        #[cfg(modern)]
        if self.mv().is_some() {
            let b = self.own(c::DYED_COLOR)?;
            return Some(Reader::new(&b).read_i32().ok()? as u32 & 0xff_ffff);
        }
        let color = number(last(compound(self.tag("display")?)?, "color")?)?;
        Some(color as u32 & 0xff_ffff)
    }

    /// The armor trim (26.x).
    #[must_use]
    pub fn trim(&self) -> Option<Trim> {
        #[cfg(modern)]
        if let Some(mv) = self.mv() {
            use ghast_protocol::nbt::AnonNbt;
            let b = self.own(c::TRIM)?;
            let r = &mut Reader::new(&b);
            // A holder: 0 and the value itself, or a registry id + 1.
            let material = match r.read_varint().ok()? {
                0 => {
                    let name = r.read_string().ok()?.to_string();
                    if !mv.trim_material_is_a_palette() {
                        // the names worn on armour of its own material
                        for _ in 0..r.read_varint().ok()? {
                            r.read_string().ok()?;
                            r.read_string().ok()?;
                        }
                    }
                    AnonNbt::read(r).ok()?;
                    name
                }
                id => self.entry("minecraft:trim_material", id - 1)?.to_owned(),
            };
            let pattern = match r.read_varint().ok()? {
                0 => r.read_string().ok()?.to_string(),
                id => self.entry("minecraft:trim_pattern", id - 1)?.to_owned(),
            };
            return Some(Trim { material, pattern });
        }
        None
    }

    /// The item model in place of the item's own (26.x `item_model`).
    #[must_use]
    pub fn model(&self) -> Option<String> {
        #[cfg(modern)]
        if self.mv().is_some() {
            let b = self.own(c::ITEM_MODEL)?;
            return Some(Reader::new(&b).read_string().ok()?.to_string());
        }
        None
    }

    /// The custom model data (1.14+).
    #[must_use]
    pub fn custom_model_data(&self) -> Option<CustomModelData> {
        #[cfg(modern)]
        if self.mv().is_some() {
            let b = self.own(c::CUSTOM_MODEL_DATA)?;
            let r = &mut Reader::new(&b);
            return Some(CustomModelData {
                floats: list(r, |r| r.read_f32().ok())?,
                flags: list(r, |r| r.read_bool().ok())?,
                strings: list(r, |r| Some(r.read_string().ok()?.to_string()))?,
                colors: list(r, |r| r.read_i32().ok())?,
            });
        }
        if self.v != Version::V1_16_5 {
            return None;
        }
        Some(CustomModelData {
            floats: vec![self.int("CustomModelData")? as i32 as f32],
            ..CustomModelData::default()
        })
    }

    /// Whether this stack glitters because of what it is besides its item: `Some(true)` with
    /// enchantments in effect (an empty list does on 1.8.9, as in its client), with effects in a
    /// potion (to 1.16.5), with a lodestone in a compass, or when its data says so; `Some(false)`
    /// when its data says it does not. `None`: as the item does by itself (a nether star does).
    #[must_use]
    pub fn glint(&self) -> Option<bool> {
        #[cfg(modern)]
        if let Some(mv) = self.mv() {
            let enchanted = self
                .own(c::ENCHANTMENTS)
                .is_some_and(|b| Reader::new(&b).read_varint().is_ok_and(|n| n > 0));
            let glint = enchanted
                || (self.stack.item_name(self.v) == Some("compass")
                    && self.own(c::LODESTONE_TRACKER).is_some());
            return match item26::patched(mv, self.stack, c::ENCHANTMENT_GLINT_OVERRIDE) {
                Some(Some(b)) => Reader::new(&b).read_bool().ok(),
                // (the item's own is taken away)
                Some(None) => Some(glint),
                None => glint.then_some(true),
            };
        }
        let list = |key| match self.tag(key) {
            Some(Tag::List(l)) => Some(l.items.len()),
            _ => None,
        };
        let glint = match self.v {
            // (two of its items never look at the enchantments)
            Version::V1_8 => {
                list("ench").is_some()
                    && !matches!(
                        self.stack.item_name(self.v),
                        Some("golden_apple" | "potion")
                    )
            }
            Version::V1_12 => list("ench").is_some_and(|n| n > 0),
            _ => {
                list("Enchantments").is_some_and(|n| n > 0)
                    || (self.stack.item_name(self.v) == Some("compass")
                        && (self.tag("LodestonePos").is_some()
                            || self.tag("LodestoneDimension").is_some()))
            }
        };
        (glint || self.brewed()).then_some(true)
    }

    /// To 1.16.5: a potion that has effects.
    fn brewed(&self) -> bool {
        let name = self.stack.item_name(self.v);
        if !matches!(name, Some("potion" | "splash_potion" | "lingering_potion")) {
            return false;
        }
        let own = match self.tag("CustomPotionEffects") {
            Some(Tag::List(l)) => Some(!l.items.is_empty()),
            _ => None,
        };
        if self.v == Version::V1_8 {
            // Its own effects stand in for the potion's. The low four bits of the damage are the
            // potion; three of their values have no effect.
            return own.unwrap_or(!matches!(self.stack.damage & 15, 0 | 7 | 15));
        }
        if own == Some(true) {
            return true;
        }
        let potion = self.nbt.as_ref().and_then(|r| item::nbt_potion(r, self.v));
        let potion = potion.unwrap_or_default();
        !matches!(
            potion.strip_prefix("minecraft:").unwrap_or(&potion),
            "" | "empty" | "water" | "mundane" | "thick" | "awkward"
        )
    }

    /// The enchantments with their names, those in effect first, then an enchanted book's.
    /// Unknown ones (a number without a name) are left out, and what goes beyond 64 KB of names.
    #[must_use]
    pub fn enchantments(&self) -> Vec<NamedEnchantment> {
        #[cfg(modern)]
        let registry: &[String] = self.names.map_or(&[], HashRegistries::enchantments);
        #[cfg(not(modern))]
        let registry: &[String] = &[];
        let mut left = MAX_NAMES;
        let mut named = |stored: bool| -> Vec<NamedEnchantment> {
            let of = |e: Enchantment| {
                let (space, name) = match &e.id {
                    EnchantmentId::Name(n) if n.contains(':') => ("", n.as_str()),
                    EnchantmentId::Registry(_) => ("", e.id.name(registry)?),
                    id => ("minecraft:", id.plain_name(registry)?),
                };
                fits(&mut left, name).then(|| NamedEnchantment {
                    name: format!("{space}{name}"),
                    level: e.level,
                    stored,
                })
            };
            self.enchants(stored).into_iter().filter_map(of).collect()
        };
        let mut all = named(false);
        all.append(&mut named(true));
        all
    }

    /// Whose head it is (1.8 – 1.16.5 `SkullOwner`, 26.x `profile`).
    #[must_use]
    pub fn profile(&self) -> Option<Profile> {
        #[cfg(modern)]
        if self.mv().is_some() {
            return Profile::read_modern(&self.own(c::PROFILE)?);
        }
        let owner = match self.tag("SkullOwner")? {
            Tag::String(s) if !s.trim().is_empty() => {
                return Some(Profile {
                    name: Some(s.clone()),
                    ..Profile::default()
                });
            }
            t => compound(t)?,
        };
        let id = match last(owner, "Id") {
            Some(Tag::String(s)) => Uuid::parse_str(s).ok(),
            Some(Tag::IntArray(a)) => match a[..] {
                [a, b, c, d] => {
                    let of = |hi: i32, lo: i32| u64::from(hi as u32) << 32 | u64::from(lo as u32);
                    Some(Uuid::from_u64_pair(of(a, b), of(c, d)))
                }
                _ => None,
            },
            _ => None,
        };
        let textures = || {
            let all = last(compound(last(owner, "Properties")?)?, "textures")?;
            let Tag::List(l) = all else { return None };
            string(last(compound(l.items.first()?)?, "Value"))
        };
        Some(Profile {
            name: string(last(owner, "Name")),
            id,
            textures: textures(),
            skin: None,
        })
    }

    /// What is in the potion.
    #[must_use]
    pub fn potion(&self) -> Option<PotionContents> {
        #[cfg(modern)]
        if let Some(mv) = self.mv() {
            let b = self.own(c::POTION_CONTENTS)?;
            let r = &mut Reader::new(&b);
            let potion = if r.read_bool().ok()? {
                let id = usize::try_from(r.read_varint().ok()?).ok();
                id.and_then(|i| mv.name(Names::Potion, i))
                    .map(|n| format!("minecraft:{n}"))
            } else {
                None
            };
            let color = if r.read_bool().ok()? {
                Some(r.read_i32().ok()? as u32 & 0xff_ffff)
            } else {
                None
            };
            let effects = list(r, |r| {
                let id = r.read_varint().ok()?.saturating_add(1);
                let (amplifier, duration) = effect_detail(r)?;
                Some(PotionEffect {
                    id,
                    amplifier,
                    duration,
                })
            })?;
            return Some(PotionContents {
                potion,
                color,
                effects,
            });
        }
        let effects: Vec<PotionEffect> = match self.tag("CustomPotionEffects") {
            Some(Tag::List(l)) => (l.items.iter())
                .filter_map(|e| {
                    let e = compound(e)?;
                    let n = |k| last(e, k).and_then(number);
                    Some(PotionEffect {
                        // (bytes: above 127 they are negative)
                        id: (n("Id")? & 0xff) as i32,
                        amplifier: (n("Amplifier").unwrap_or(0) & 0xff) as i32,
                        duration: n("Duration").unwrap_or(0) as i32,
                    })
                })
                .collect(),
            _ => Vec::new(),
        };
        let color = self.int("CustomPotionColor");
        let p = PotionContents {
            potion: self.nbt.as_ref().and_then(|r| item::nbt_potion(r, self.v)),
            color: color.map(|c| c as u32 & 0xff_ffff),
            effects,
        };
        (p != PotionContents::default()).then_some(p)
    }

    /// The patterns on a banner or shield, and the cloth where the item does not say it.
    #[must_use]
    pub fn banner(&self) -> Option<Banner> {
        #[cfg(modern)]
        if self.mv().is_some() {
            let base = self.own(c::BASE_COLOR).and_then(|b| {
                let dye = Reader::new(&b).read_varint().ok()?;
                DYES.get(usize::try_from(dye).ok()?).copied()
            });
            let layers = self.own(c::BANNER_PATTERNS).and_then(|b| {
                let mut left = MAX_NAMES;
                let layers = list(&mut Reader::new(&b), |r| {
                    let pattern = match r.read_varint().ok()? {
                        0 => {
                            let asset = r.read_string().ok()?.to_string();
                            r.read_string().ok()?;
                            Some(asset)
                        }
                        id => (self.entry("minecraft:banner_pattern", id - 1))
                            .filter(|p| fits(&mut left, p))
                            .map(str::to_owned),
                    };
                    let dye = r.read_varint().ok()?;
                    // (a pattern of a registry that is not known here, and what goes beyond
                    // `MAX_NAMES`: left out)
                    Some(pattern.map(|p| {
                        let dye = usize::try_from(dye).ok().and_then(|d| DYES.get(d));
                        BannerLayer {
                            pattern: plain(&p).to_owned(),
                            dye: dye.unwrap_or(&DYES[0]),
                        }
                    }))
                })?;
                Some(layers.into_iter().flatten().collect::<Vec<_>>())
            });
            return (base.is_some() || layers.is_some()).then(|| Banner {
                base,
                layers: layers.unwrap_or_default(),
            });
        }
        let old = self.v != Version::V1_16_5;
        // Before 1.13 dye numbers count from black.
        let dye = |n: i64| DYES[(if old { 15 - (n & 15) } else { n & 15 }) as usize];
        let tag = self.tag("BlockEntityTag").and_then(compound);
        let get = |k| tag.and_then(|t| last(t, k));
        let is_banner = old && self.stack.item_name(self.v) == Some("banner");
        let base = match get("Base").and_then(number) {
            Some(b) => Some(dye(b)),
            None if is_banner => Some(dye(self.stack.damage.into())),
            None => None,
        };
        let layers: Vec<BannerLayer> = match get("Patterns") {
            Some(Tag::List(l)) => (l.items.iter())
                .filter_map(|p| {
                    let p = compound(p)?;
                    let code = string(last(p, "Pattern"))?;
                    let name = PATTERNS.iter().find(|(c, _)| *c == code);
                    let color = last(p, "Color").and_then(number).unwrap_or(0);
                    Some(BannerLayer {
                        pattern: name.map_or(code, |(_, n)| (*n).to_owned()),
                        dye: dye(color),
                    })
                })
                .collect(),
            _ => Vec::new(),
        };
        (base.is_some() || !layers.is_empty()).then_some(Banner { base, layers })
    }

    /// What is in a bundle (26.x), the top item first; `None` for a stack that is none or whose
    /// contents are the item's own (empty).
    #[must_use]
    pub fn bundle(&self) -> Option<Vec<Stack>> {
        #[cfg(modern)]
        if let Some(mv) = self.mv() {
            return templates(mv, &self.own(c::BUNDLE_CONTENTS)?);
        }
        None
    }

    /// What a crossbow is loaded with (1.14+; empty: not loaded).
    #[must_use]
    pub fn charged_projectiles(&self) -> Vec<Stack> {
        #[cfg(modern)]
        if let Some(mv) = self.mv() {
            let b = self.own(c::CHARGED_PROJECTILES);
            return b.and_then(|b| templates(mv, &b)).unwrap_or_default();
        }
        #[cfg(feature = "v1_16_5")]
        if self.v == Version::V1_16_5
            && self.int("Charged").is_some_and(|c| c as i8 != 0)
            && let Some(Tag::List(l)) = self.tag("ChargedProjectiles")
        {
            let stack = |t: &Tag| {
                use ghast_protocol::nbt::{NamedTag, RawNbt};
                let t = compound(t)?;
                let name = string(last(t, "id"))?;
                let id = ghast_data::v1_16_5::Item::from_name(plain(&name))?.id();
                let count = last(t, "Count").and_then(number).unwrap_or(0) as i8;
                let nbt = last(t, "tag").and_then(|tag| {
                    let tag = tag.clone();
                    RawNbt::from_named(&NamedTag {
                        name: String::new(),
                        tag,
                    })
                    .ok()
                });
                Some(Stack::new(id.into(), count.into(), 0).with_nbt(nbt))
            };
            return l.items.iter().filter_map(stack).collect();
        }
        Vec::new()
    }

    /// The map a filled map shows ([`Stack::map_id`]).
    #[must_use]
    pub fn map_id(&self) -> Option<i32> {
        self.stack.map_id(self.v)
    }

    /// The name an anvil or the server gave it (the client writes it in italics).
    #[must_use]
    pub fn custom_name(&self) -> Option<Component> {
        let name = match &self.nbt {
            Some(root) => item::nbt_name(root, self.v),
            None => self.stack.custom_name(self.v),
        };
        Some(name?.to_component())
    }

    /// 26.x: the name the server gave the item itself (`item_name`): it stands where the item's
    /// own name does, not in italics, and a custom name goes before it.
    #[must_use]
    pub fn item_name(&self) -> Option<Component> {
        #[cfg(modern)]
        if let Some(mv) = self.mv() {
            return item26::text(mv, self.stack, c::ITEM_NAME).map(Component::from_nbt);
        }
        None
    }

    /// The title of a written book: the client shows it as the book's name.
    #[must_use]
    pub fn book_title(&self) -> Option<String> {
        #[cfg(modern)]
        if self.mv().is_some() {
            // Filterable<String>: the title, then perhaps a filtered one.
            let b = self.own(c::WRITTEN_BOOK_CONTENT)?;
            let title = Reader::new(&b).read_string().ok()?.to_string();
            return (!title.trim().is_empty()).then_some(title);
        }
        if self.stack.item_name(self.v) != Some("written_book") {
            return None;
        }
        string(self.tag("title")).filter(|t| !t.is_empty())
    }

    /// The lore lines.
    #[must_use]
    pub fn lore(&self) -> Vec<Component> {
        let lines = match &self.nbt {
            Some(root) => item::nbt_lore(root, self.v),
            None => self.stack.lore(self.v),
        };
        lines.iter().map(ItemText::to_component).collect()
    }

    /// How rare it is, as the client colours its name: the item's own rarity (or the stack's, on
    /// 26.x), one or two steps up with enchantments.
    #[must_use]
    pub fn rarity(&self) -> Rarity {
        use Rarity::{Common, Epic, Rare, Uncommon};
        #[cfg(modern)]
        if let Some(mv) = self.mv() {
            let of = |r: i32| match r {
                1 => Uncommon,
                2 => Rare,
                3 => Epic,
                _ => Common,
            };
            let base = match item26::patched(mv, self.stack, c::RARITY) {
                Some(Some(b)) => of(Reader::new(&b).read_varint().unwrap_or(0)),
                Some(None) => Common,
                None => item26::row(mv, self.stack.id).map_or(Common, |d| of(d.rarity.into())),
            };
            let enchanted = self
                .own(c::ENCHANTMENTS)
                .is_some_and(|b| Reader::new(&b).read_varint().is_ok_and(|n| n > 0));
            return base.enchanted(enchanted);
        }
        let name = self.stack.item_name(self.v).unwrap_or("");
        let some = |key| matches!(self.tag(key), Some(Tag::List(l)) if !l.items.is_empty());
        if self.v == Version::V1_16_5 {
            return rarity_1_16_5(name).enchanted(some("Enchantments"));
        }
        // 1.8.9 and 1.12.2: four items have one of their own, which enchantments do not raise.
        match name {
            "golden_apple" if self.stack.damage == 0 => Rare,
            "golden_apple" => Epic,
            "enchanted_book" if some("StoredEnchantments") => Uncommon,
            n if n.starts_with("record_") => Rare,
            _ if some("ench") => Rare,
            // (an empty list counts on 1.8.9)
            _ if self.v == Version::V1_8 && matches!(self.tag("ench"), Some(Tag::List(_))) => Rare,
            _ => Common,
        }
    }

    /// It never wears ([`Stack::unbreakable`]; the tooltip says so).
    #[must_use]
    pub fn unbreakable(&self) -> bool {
        match &self.nbt {
            Some(_) => self.int("Unbreakable").is_some_and(|n| n as i8 != 0),
            None => self.stack.unbreakable(self.v),
        }
    }

    /// The wear, for a stack that wears (`None` for others and for an unbreakable one).
    #[must_use]
    pub fn wear(&self) -> Option<Wear> {
        let Some(_) = &self.nbt else {
            let wears = self.stack.is_damageable(self.v);
            return wears.then_some(Wear {
                damage: self.stack.damage_value(self.v),
                max: self.stack.max_damage(self.v)?,
            });
        };
        let max = self.stack.max_damage(self.v).filter(|&max| max > 0)?;
        let damage = match self.v {
            Version::V1_16_5 => self.int("Damage").unwrap_or(0) as i32,
            v => self.stack.damage_value(v),
        };
        (!self.unbreakable()).then_some(Wear { damage, max })
    }
}

impl Rarity {
    /// The rarity an enchanted item of this one has (1.13+).
    fn enchanted(self, yes: bool) -> Rarity {
        match self {
            Rarity::Common | Rarity::Uncommon if yes => Rarity::Rare,
            Rarity::Rare if yes => Rarity::Epic,
            r => r,
        }
    }
}

/// The items of 1.16.5 with a rarity of their own.
fn rarity_1_16_5(name: &str) -> Rarity {
    match name {
        "dragon_egg"
        | "command_block"
        | "repeating_command_block"
        | "chain_command_block"
        | "structure_block"
        | "jigsaw"
        | "enchanted_golden_apple"
        | "mojang_banner_pattern" => Rarity::Epic,
        "beacon" | "conduit" | "golden_apple" | "end_crystal" => Rarity::Rare,
        n if n.starts_with("music_disc_") => Rarity::Rare,
        "experience_bottle"
        | "skeleton_skull"
        | "wither_skeleton_skull"
        | "player_head"
        | "zombie_head"
        | "creeper_head"
        | "dragon_head"
        | "nether_star"
        | "enchanted_book"
        | "dragon_breath"
        | "elytra"
        | "totem_of_undying"
        | "heart_of_the_sea"
        | "creeper_banner_pattern"
        | "skull_banner_pattern" => Rarity::Uncommon,
        _ => Rarity::Common,
    }
}

impl Profile {
    /// A 26.x resolvable profile as the wire has it (the `profile` component, a mannequin's
    /// entity data). `None` when it does not read.
    #[cfg(modern)]
    #[must_use]
    pub fn read_modern(b: &Bytes) -> Option<Profile> {
        fn text(r: &mut Reader<'_>) -> Option<String> {
            Some(r.read_string().ok()?.to_string())
        }
        fn option<T>(
            r: &mut Reader<'_>,
            read: impl Fn(&mut Reader<'_>) -> Option<T>,
        ) -> Option<Option<T>> {
            Some(if r.read_bool().ok()? {
                Some(read(r)?)
            } else {
                None
            })
        }
        let r = &mut Reader::new(b);
        let (name, id) = match r.read_varint().ok()? {
            0 => (option(r, text)?, option(r, |r| r.read_uuid().ok())?),
            _ => {
                let id = r.read_uuid().ok()?;
                (Some(text(r)?), Some(id))
            }
        };
        let properties = list(r, |r| {
            let (key, value) = (r.read_string().ok()?, r.read_string().ok()?);
            option(r, text)?;
            Some((key, value))
        })?;
        Some(Profile {
            name,
            id,
            textures: (properties.into_iter())
                .find(|(k, _)| **k == *"textures")
                .map(|(_, v)| v.to_string()),
            skin: option(r, text)?,
        })
    }
}

fn compound(t: &Tag) -> Option<&Compound> {
    t.as_compound()
}

fn string(t: Option<&Tag>) -> Option<String> {
    match t? {
        Tag::String(s) => Some(s.clone()),
        _ => None,
    }
}

/// A name without `minecraft:`.
#[cfg(any(feature = "v1_16_5", modern))]
fn plain(name: &str) -> &str {
    name.strip_prefix("minecraft:").unwrap_or(name)
}

/// A counted list; `None` when an element does not read.
#[cfg(modern)]
fn list<T>(
    r: &mut Reader<'_>,
    mut read: impl FnMut(&mut Reader<'_>) -> Option<T>,
) -> Option<Vec<T>> {
    let n = r.read_varint().ok()?;
    // (an element takes a byte at least, so the input bounds the list)
    let n = r.check_count(i64::from(n), 1).ok()?;
    (0..n).map(|_| read(r)).collect()
}

/// A `MobEffectInstance.Details`: amplifier and duration (the hidden effects below it are read
/// over).
#[cfg(modern)]
fn effect_detail(r: &mut Reader<'_>) -> Option<(i32, i32)> {
    let mut first = None;
    loop {
        let here = (r.read_varint().ok()?, r.read_varint().ok()?);
        first.get_or_insert(here);
        for _ in 0..3 {
            r.read_bool().ok()?;
        }
        if !r.read_bool().ok()? {
            return first;
        }
    }
}

/// A list of `ItemStackTemplate`s.
#[cfg(modern)]
fn templates(mv: Mv, b: &Bytes) -> Option<Vec<Stack>> {
    list(&mut Reader::new(b), |r| crate::sim26::read_template(mv, r))
}
