//! The 26.1 click simulation: what the vanilla 26.1 client does with a click
//! (`AbstractContainerMenu.doClick` with every `ContainerInput`, quick-craft drags included),
//! the slot rules of every menu a server can open (`Slot` and its subclasses, the containers'
//! `setItem` / `removeItem` / `setChanged`), each menu's quick move and the client-side result
//! updates some menus make (smithing, stonecutter, cartography, grindstone when its result is
//! empty, crafting results taken with their remainders), bundles and creative mode.
//!
//! The simulation works on the same [`Model`] as the older versions but follows the 26.1
//! control flow, which differs in many places (slot-dependent stack limits, `safeInsert` /
//! `tryRemove`, quick-move loops, drags, bundles). Whatever depends on data the client gets
//! from elsewhere (villager offers, anvil and loom results, the player's experience when it is
//! unknown) returns [`Unpredictable`]; the caller then sends the click without a prediction.
//!
//! Proven against the real client's click handling on every menu type
//! (`tests/oracle_clicks_26_1.rs`).

use bytes::{BufMut, Bytes, BytesMut};
use ghast_protocol::codec::{McWrite, Reader};

use crate::data26::{Data26, Holders, Reg};
use crate::item26::{self as v, Equip};
use crate::merchant::Active;
use crate::sim::{Loc, Model, OUTSIDE, Unpredictable};
use crate::stack::{ItemData, Stack};
use crate::tables::Mv;
use crate::tables::kind as c;

mod click;
mod items;
mod quick_move;
mod results;
mod slots;
#[cfg(test)]
mod tests;

use self::items::*;
pub(crate) use self::items::{fastutil_order, read_template};

type R<T> = Result<T, Unpredictable>;

/// The menus a 26.1 server opens with `open_screen` (`minecraft:menu` registry order), plus
/// window 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    /// `InventoryMenu` (window 0).
    Player,
    /// `ChestMenu` with this many rows.
    Chest(u8),
    /// `DispenserMenu`.
    Dispenser,
    /// `CrafterMenu`: 9 grid slots, the player's 36, then a result slot (index 45).
    Crafter,
    Anvil,
    Beacon,
    /// `AbstractFurnaceMenu`: furnace, blast furnace, smoker (their inputs differ).
    Furnace(Oven),
    Brewing,
    Crafting,
    Enchanting,
    Grindstone,
    Hopper,
    /// `LecternMenu`: one slot, no player inventory.
    Lectern,
    Loom,
    Merchant,
    Shulker,
    Smithing,
    Cartography,
    Stonecutter,
    /// A horse / donkey / llama / camel / nautilus screen (`horse_screen_open`) with this many
    /// inventory columns: saddle, body armor, `columns * 3` chest slots, the player's 36.
    Mount(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Oven {
    Furnace,
    Blast,
    Smoker,
}

impl Kind {
    /// The menu of `open_screen`'s `minecraft:menu` registry id (by name: 26.4 inserted
    /// `jukebox` at 8, moving every later id).
    pub(crate) fn from_menu(mv: Mv, menu: i32) -> Option<Kind> {
        let name = mv.name(crate::tables::Names::Menu, usize::try_from(menu).ok()?)?;
        Some(match name {
            "generic_9x1" => Kind::Chest(1),
            "generic_9x2" => Kind::Chest(2),
            "generic_9x3" => Kind::Chest(3),
            "generic_9x4" => Kind::Chest(4),
            "generic_9x5" => Kind::Chest(5),
            "generic_9x6" => Kind::Chest(6),
            "generic_3x3" => Kind::Dispenser,
            "crafter_3x3" => Kind::Crafter,
            // 26.4 `JukeboxMenu extends ChestMenu` (3 rows, plain slots)
            "jukebox" => Kind::Chest(3),
            "anvil" => Kind::Anvil,
            "beacon" => Kind::Beacon,
            "blast_furnace" => Kind::Furnace(Oven::Blast),
            "brewing_stand" => Kind::Brewing,
            "crafting" => Kind::Crafting,
            "enchantment" => Kind::Enchanting,
            "furnace" => Kind::Furnace(Oven::Furnace),
            "grindstone" => Kind::Grindstone,
            "hopper" => Kind::Hopper,
            "lectern" => Kind::Lectern,
            "loom" => Kind::Loom,
            "merchant" => Kind::Merchant,
            "shulker_box" => Kind::Shulker,
            "smithing" => Kind::Smithing,
            "smoker" => Kind::Furnace(Oven::Smoker),
            "cartography_table" => Kind::Cartography,
            "stonecutter" => Kind::Stonecutter,
            _ => return None,
        })
    }

    /// Container slots before the player's 36 (all of them for the lectern).
    pub(crate) fn head(self) -> usize {
        match self {
            Kind::Player => 0,
            Kind::Chest(r) => usize::from(r) * 9,
            Kind::Dispenser | Kind::Crafter => 9,
            Kind::Anvil | Kind::Grindstone | Kind::Merchant | Kind::Cartography => 3,
            Kind::Furnace(_) => 3,
            Kind::Beacon | Kind::Lectern => 1,
            Kind::Brewing | Kind::Hopper => 5,
            Kind::Crafting => 10,
            Kind::Enchanting | Kind::Stonecutter => 2,
            Kind::Loom | Kind::Smithing => 4,
            Kind::Shulker => 27,
            Kind::Mount(c) => 2 + usize::from(c) * 3,
        }
    }

    /// Whether the server's menu changes screen slot `i` by itself, apart from clicks: result
    /// slots (crafting, smithing, anvil, …, filled when the inputs change), the furnace's fuel
    /// (burnt, a bucket left behind) and output, the brewing stand's bottles, the hopper's
    /// slots (items flow in and out).
    pub(crate) fn menu_slot(self, i: usize) -> bool {
        match self {
            Kind::Player | Kind::Crafting => i == 0,
            Kind::Crafter => i == 45,
            Kind::Furnace(_) => i == 1 || i == 2,
            Kind::Brewing => i < 3,
            Kind::Anvil | Kind::Grindstone | Kind::Cartography | Kind::Merchant => i == 2,
            Kind::Smithing | Kind::Loom => i == 3,
            Kind::Stonecutter => i == 1,
            Kind::Hopper => i < 5,
            _ => false,
        }
    }

    /// Whether screen slot `i` is a result only the server computes: a click that takes results
    /// until none is left ends after one batch on the client.
    pub(crate) fn server_result(self, i: usize) -> bool {
        matches!(
            self,
            Kind::Player | Kind::Crafting | Kind::Smithing | Kind::Stonecutter | Kind::Cartography
        ) && self.menu_slot(i)
    }

    /// Whether Paper (CraftBukkit) sends the menu's whole contents from inside its own code (26.1 –
    /// 26.3: `createResult`, `clickMenuButton`), in the middle of a click too.
    pub(crate) fn resends_contents(self) -> bool {
        matches!(
            self,
            Kind::Anvil | Kind::Grindstone | Kind::Loom | Kind::Stonecutter
        )
    }

    /// Screen slots.
    pub(crate) fn len(self) -> usize {
        match self {
            Kind::Player => 46,
            Kind::Lectern => 1,
            Kind::Crafter => 46,
            k => k.head() + 36,
        }
    }

    /// Where screen slot `i` keeps its stack.
    pub(crate) fn loc(self, i: usize) -> Option<Loc> {
        if i >= self.len() {
            return None;
        }
        Some(match self {
            Kind::Player => match i {
                0 => Loc::CraftResult,
                1..=4 => Loc::Craft(i - 1),
                5..=8 => Loc::Player(39 - (i - 5)),
                9..=35 => Loc::Player(i),
                36..=44 => Loc::Player(i - 36),
                _ => Loc::Player(40),
            },
            Kind::Lectern => Loc::Container(0),
            k => {
                let n = k.head();
                if i < n {
                    Loc::Container(i)
                } else if i < n + 27 {
                    Loc::Player(i - n + 9)
                } else if i < n + 36 {
                    Loc::Player(i - n - 27)
                } else {
                    Loc::Container(n + i - n - 36)
                }
            }
        })
    }

    /// The container's stack cap applied by `setItem` (`SimpleContainer` / `MerchantContainer`
    /// `limitSize(min(getMaxStackSize(), stack max))`); `None` for containers that store as is
    /// (player inventory, crafting grids, result containers).
    pub(crate) fn cap(self, l: Loc) -> Option<i32> {
        let Loc::Container(k) = l else {
            return None;
        };
        match (self, k) {
            (Kind::Crafting | Kind::Crafter, _) => None,
            (Kind::Beacon, _) => Some(1),
            // the mount's equipment slot containers store as is
            (Kind::Mount(_), 0 | 1) => None,
            (Kind::Anvil | Kind::Grindstone | Kind::Cartography, 2) => None,
            (Kind::Smithing, 3) | (Kind::Stonecutter, 1) => None,
            _ => Some(99),
        }
    }
}

/// What a slot is (`Slot` subclass and the container it reads).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ty {
    /// Player inventory slot (main, hotbar) or window 0's offhand.
    Inv,
    /// Window 0 armor slot: 0 head … 3 feet.
    Armor(u8),
    /// Crafting `ResultSlot` (window 0 slot 0, crafting table slot 0).
    Result,
    /// Crafting grid (`TransientCraftingContainer`).
    Grid,
    /// `CrafterSlot` (index into the lock flags).
    CrafterGrid,
    /// `NonInteractiveResultSlot` (crafter result).
    Fixed,
    /// Plain `Slot` over a `SimpleContainer` (chests, hopper, dispenser, lectern, furnace input).
    Plain,
    Shulker,
    FurnaceFuel,
    FurnaceResult,
    Potion,
    BrewIngredient,
    BrewFuel,
    EnchantItem,
    Lapis,
    Payment,
    /// Anvil / smithing input `k`.
    CombinerIn(u8),
    CombinerResult,
    GrindIn,
    GrindResult,
    CutterIn,
    CutterResult,
    LoomBanner,
    LoomDye,
    LoomPattern,
    LoomResult,
    MapIn,
    MapExtra,
    MapResult,
    TradeIn,
    TradeResult,
    /// Mount saddle / body armor (`ArmorSlot` over the entity's equipment).
    MountSaddle,
    MountBody,
}

fn ty(kind: Kind, i: usize) -> Ty {
    if kind == Kind::Player && (5..=8).contains(&i) {
        return Ty::Armor((i - 5) as u8);
    }
    let l = kind.loc(i);
    match l {
        Some(Loc::Player(_)) | None => return Ty::Inv,
        Some(Loc::Craft(_)) => return Ty::Grid,
        Some(Loc::CraftResult) => return Ty::Result,
        Some(Loc::Container(_)) => {}
    }
    let Some(Loc::Container(k)) = l else {
        return Ty::Inv;
    };
    match kind {
        Kind::Player => Ty::Inv,
        Kind::Chest(_) | Kind::Dispenser | Kind::Hopper | Kind::Lectern => Ty::Plain,
        Kind::Shulker => Ty::Shulker,
        Kind::Crafter => {
            if k < 9 {
                Ty::CrafterGrid
            } else {
                Ty::Fixed
            }
        }
        Kind::Crafting => {
            if k == 0 {
                Ty::Result
            } else {
                Ty::Grid
            }
        }
        Kind::Furnace(_) => match k {
            0 => Ty::Plain,
            1 => Ty::FurnaceFuel,
            _ => Ty::FurnaceResult,
        },
        Kind::Brewing => match k {
            0..=2 => Ty::Potion,
            3 => Ty::BrewIngredient,
            _ => Ty::BrewFuel,
        },
        Kind::Enchanting => {
            if k == 0 {
                Ty::EnchantItem
            } else {
                Ty::Lapis
            }
        }
        Kind::Beacon => Ty::Payment,
        Kind::Anvil => {
            if k < 2 {
                Ty::CombinerIn(k as u8)
            } else {
                Ty::CombinerResult
            }
        }
        Kind::Smithing => {
            if k < 3 {
                Ty::CombinerIn(k as u8)
            } else {
                Ty::CombinerResult
            }
        }
        Kind::Grindstone => {
            if k < 2 {
                Ty::GrindIn
            } else {
                Ty::GrindResult
            }
        }
        Kind::Stonecutter => {
            if k == 0 {
                Ty::CutterIn
            } else {
                Ty::CutterResult
            }
        }
        Kind::Loom => match k {
            0 => Ty::LoomBanner,
            1 => Ty::LoomDye,
            2 => Ty::LoomPattern,
            _ => Ty::LoomResult,
        },
        Kind::Cartography => match k {
            0 => Ty::MapIn,
            1 => Ty::MapExtra,
            _ => Ty::MapResult,
        },
        Kind::Merchant => {
            if k < 2 {
                Ty::TradeIn
            } else {
                Ty::TradeResult
            }
        }
        Kind::Mount(_) => match k {
            0 => Ty::MountSaddle,
            1 => Ty::MountBody,
            _ => Ty::Plain,
        },
    }
}

/// A quick-craft (drag) in progress: `AbstractContainerMenu.quickcraftStatus`,
/// `quickcraftType` and `quickcraftSlots`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Drag {
    status: u8,
    ty: u8,
    slots: Vec<u16>,
}

impl Drag {
    /// `resetQuickCraft`.
    pub(crate) fn reset(&mut self) {
        self.status = 0;
        self.slots.clear();
    }
}

/// What the client knows from elsewhere: the server's recipe item sets, its game mode and
/// experience level, the open menu's data slots.
#[derive(Debug, Clone)]
pub(crate) struct World26 {
    /// `RecipePropertySet`s from `update_recipes` (sorted item ids).
    pub furnace_input: Vec<i32>,
    pub blast_input: Vec<i32>,
    pub smoker_input: Vec<i32>,
    pub smithing_base: Vec<i32>,
    pub smithing_template: Vec<i32>,
    pub smithing_addition: Vec<i32>,
    /// 26.3 `brewing_reagent` / `brewing_input` property sets (empty before 26.3).
    pub brewing_reagent: Vec<i32>,
    pub brewing_input: Vec<i32>,
    /// Stonecutter recipe inputs (sorted item ids); `None` when one names a tag.
    pub cutter_inputs: Option<Vec<i32>>,
    /// Each stonecutter recipe's input item ids, in the server's order (the recipe buttons
    /// of an input are the recipes whose input holds it); `None` when unknown (one names a
    /// tag, or the item sets came without them).
    pub cutter_recipes: Option<Vec<Box<[i32]>>>,
    /// `hasInfiniteMaterials()` (abilities: instant build) and `isCreative()`.
    pub creative: bool,
    /// `experienceLevel`, if the server sent it.
    pub xp_level: Option<i32>,
    /// `minecraft:binding_curse` registry id (the `prevent_armor_change` enchantment).
    pub binding_curse: Option<i32>,
    /// `player.canDropItems()` (the drop spam throttle is below its threshold).
    pub can_drop: bool,
}

impl Default for World26 {
    fn default() -> Self {
        World26 {
            furnace_input: Vec::new(),
            blast_input: Vec::new(),
            smoker_input: Vec::new(),
            smithing_base: Vec::new(),
            smithing_template: Vec::new(),
            smithing_addition: Vec::new(),
            brewing_reagent: Vec::new(),
            brewing_input: Vec::new(),
            cutter_inputs: Some(Vec::new()),
            cutter_recipes: Some(Vec::new()),
            creative: false,
            xp_level: None,
            binding_curse: None,
            can_drop: true,
        }
    }
}

fn has(set: &[i32], id: i32) -> bool {
    set.binary_search(&id).is_ok()
}

/// Per-screen state the client keeps between clicks.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Screen26 {
    /// Drag in progress.
    pub drag: Drag,
    /// Stonecutter: the item of `StonecutterMenu.input` (0 = empty).
    pub cutter_input: i32,
    /// Stonecutter: `selectedRecipeIndex` (`None`: -1, nothing selected).
    pub cutter_selected: Option<i32>,
    /// Anvil: the client's `cost` data slot (set by the server, and by `createResult`).
    pub anvil_cost: i32,
    /// Crafter: locked slots (data slots 0..9 = 1).
    pub crafter_locked: u16,
    /// Anvil: `itemName` (set by the screen from the first slot, and by
    /// [`crate::Inventory::anvil_rename_modern`]).
    pub anvil_name: Option<String>,
    /// Anvil: the first slot as the screen last saw it (the menu's `lastSlots`).
    pub anvil_seen: Option<Stack>,
    /// Anvil: `repairItemCountCost` and `onlyRenaming` of the last `createResult`.
    pub anvil_repair_count: i32,
    pub anvil_only_renaming: bool,
    /// Loom: `selectablePatterns` (banner pattern registry ids) and `selectedBannerPatternIndex`.
    pub loom_patterns: Vec<i32>,
    pub loom_selected: i32,
    /// Merchant: the offers of `merchant_offers`, `selectionHint`, `activeOffer`.
    pub offers: Vec<Offer>,
    /// Merchant: the same offers in the public form ([`crate::Inventory::trade_offers`]),
    /// kept in step with `offers` (uses counted on the client).
    pub offers_pub: Vec<crate::merchant::TradeOffer>,
    pub trade_hint: i32,
    pub trade_active: Option<Active<Offer>>,
    /// Mount: entity type registry id and `canUseSlot(SADDLE)` / `canUseSlot(BODY)`.
    pub mount_type: i32,
    pub mount_saddle: bool,
    pub mount_body: bool,
}

/// One `ItemCost` of a villager offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Cost {
    pub item: i32,
    pub count: i32,
    /// `DataComponentExactPredicate`: components the stack must have with these values.
    pub components: Vec<(i32, Bytes)>,
}

/// A villager offer as the client holds it (`MerchantOffer`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Offer {
    pub cost_a: Cost,
    pub cost_b: Option<Cost>,
    pub result: Option<Stack>,
    pub uses: i32,
    pub max_uses: i32,
    /// The villager experience the trade gives.
    pub xp: i32,
    pub special: i32,
    pub multiplier_bits: u32,
    pub demand: i32,
}

impl Cost {
    /// `ItemCost.itemStack()`: the item with the predicate's components as its patch.
    fn stack(&self, mv: Mv) -> Stack {
        let mut st = Stack::new(self.item, self.count, 0);
        if !self.components.is_empty() {
            let parts: Vec<(i32, &[u8])> = self
                .components
                .iter()
                .map(|(t, b)| (*t, b.as_ref()))
                .collect();
            st.data = ItemData::Components(Box::new(mv.patch_from_parts(&parts, &[])));
        }
        st
    }
}

impl Offer {
    /// The public form of the offer: the payments are the base costs (before demand and the
    /// special price), carrying the components their predicate requires.
    pub(crate) fn public(&self, mv: Mv) -> crate::merchant::TradeOffer {
        crate::merchant::TradeOffer {
            first: Some(self.cost_a.stack(mv)),
            second: self.cost_b.as_ref().map(|c| c.stack(mv)),
            result: self.result.clone(),
            uses: self.uses,
            max_uses: self.max_uses,
            xp: self.xp,
            special_price: self.special,
            price_multiplier: f32::from_bits(self.multiplier_bits),
            demand: self.demand,
        }
    }
}

/// Parses a `merchant_offers` body: the container id and its offers.
pub(crate) fn parse_offers(mv: Mv, body: &Bytes) -> Option<(i32, Vec<Offer>)> {
    let mut r = Reader::new(body);
    let window = r.read_varint().ok()?;
    let cost = |r: &mut Reader<'_>| -> Option<Cost> {
        let item = r.read_varint().ok()?;
        let count = r.read_varint().ok()?;
        let n = r.read_varint().ok()?;
        let mut components = Vec::new();
        for _ in 0..n.max(0) {
            let mut v = r.clone();
            let ty = v.read_varint().ok()?;
            let start = v.position();
            mv.skip_component(r).ok()?;
            components.push((ty, body.slice(start..r.position())));
        }
        Some(Cost {
            item,
            count,
            components,
        })
    };
    let n = r.read_varint().ok()?;
    let mut offers = Vec::new();
    for _ in 0..n.max(0) {
        let cost_a = cost(&mut r)?;
        let result = mv.read_stack(&mut r).ok()?.map(Stack::from_v775);
        let cost_b = if r.read_bool().ok()? {
            Some(cost(&mut r)?)
        } else {
            None
        };
        let out_of_stock = r.read_bool().ok()?;
        let uses = r.read_i32().ok()?;
        let max_uses = r.read_i32().ok()?;
        let xp = r.read_i32().ok()?;
        let special = r.read_i32().ok()?;
        let multiplier_bits = r.read_f32().ok()?.to_bits();
        let demand = r.read_i32().ok()?;
        offers.push(Offer {
            cost_a,
            cost_b,
            result,
            // `setToOutOfStock`: uses = maxUses
            uses: if out_of_stock { max_uses } else { uses },
            max_uses,
            xp,
            special,
            multiplier_bits,
            demand,
        });
    }
    Some((window, offers))
}

/// One click being simulated.
pub(crate) struct Sim26<'a> {
    pub kind: Kind,
    pub m: &'a mut Model,
    pub s: &'a mut Screen26,
    pub w: &'a World26,
    /// Tags and enchantment definitions (parsed before a click in a menu that reads them).
    pub d: &'a Data26,
    /// Registry names (banner patterns).
    pub reg: &'a v::HashRegistries,
    /// The version's tables.
    pub mv: Mv,
    /// `ServerboundSwingPacket`s the click makes the client send first (each drop swings).
    pub swings: u8,
    /// Experience levels the click spent (taking an anvil result).
    pub xp_spent: i32,
}

/// Fraction arithmetic of `org.apache.commons.lang3.math.Fraction` (reduced, positive
/// denominators), for bundle weights. Where that class throws (a result beyond `int`, a
/// division by zero) there is no prediction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Frac(i32, i32);

impl Frac {
    const ZERO: Frac = Frac(0, 1);
    const ONE: Frac = Frac(1, 1);
    fn new(n: i64, d: i64) -> R<Frac> {
        if d == 0 {
            return Err(Unpredictable);
        }
        let g = gcd(n.abs(), d.abs()) * d.signum();
        match (i32::try_from(n / g), i32::try_from(d / g)) {
            (Ok(n), Ok(d)) => Ok(Frac(n, d)),
            _ => Err(Unpredictable),
        }
    }
    /// `n / d + sign * (n2 / d2)`: products of two `i32` and their sum stay inside `i128`.
    fn sum(self, o: Frac, sign: i128) -> R<Frac> {
        let wide = |a: i32, b: i32| i128::from(a) * i128::from(b);
        let n = wide(self.0, o.1) + sign * wide(o.0, self.1);
        match i64::try_from(n) {
            Ok(n) => Frac::new(n, i64::from(self.1) * i64::from(o.1)),
            Err(_) => Err(Unpredictable),
        }
    }
    fn add(self, o: Frac) -> R<Frac> {
        self.sum(o, 1)
    }
    fn sub(self, o: Frac) -> R<Frac> {
        self.sum(o, -1)
    }
    fn mul(self, k: i32) -> R<Frac> {
        Frac::new(i64::from(self.0) * i64::from(k), i64::from(self.1))
    }
    /// `divideBy(o).intValue()` (truncates toward zero).
    fn div_int(self, o: Frac) -> R<i32> {
        let f = Frac::new(
            i64::from(self.0) * i64::from(o.1),
            i64::from(self.1) * i64::from(o.0),
        )?;
        Ok(f.0 / f.1)
    }
}

fn gcd(a: i64, b: i64) -> i64 {
    if b == 0 { a } else { gcd(b, a % b) }
}
