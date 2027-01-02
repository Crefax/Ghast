//! Stack and component helpers of the 26.1 click simulation: stack limits and comparisons,
//! equipment and enchantment facts, bundle contents and weights, component reads and writes,
//! trade cost tests and fastutil's hash order.

use super::*;

// ------------------------------------------------------------------ item helpers

pub(super) fn max_size(mv: Mv, s: &Stack) -> i32 {
    v::max_stack_size(mv, s)
}

/// `ItemStack.isSameItemSameComponents`.
pub(super) fn same(a: &Stack, b: &Stack) -> bool {
    a.id == b.id && a.data_eq(b)
}

pub(super) fn is_damaged(mv: Mv, s: &Stack) -> bool {
    v::is_damageable(mv, s) && v::damage_value(mv, s) > 0
}

pub(super) fn stackable(mv: Mv, s: &Stack) -> bool {
    max_size(mv, s) > 1 && !is_damaged(mv, s)
}

pub(super) fn norm(s: Stack) -> Option<Stack> {
    (s.count > 0 && s.id != 0).then_some(s)
}

/// `split(n)`: takes up to `n` off `s` (which may become empty).
pub(super) fn split(s: &mut Option<Stack>, n: i32) -> Option<Stack> {
    let st = s.as_mut()?;
    let k = n.min(st.count);
    let out = st.with_count(k);
    st.count -= k;
    if st.count <= 0 {
        *s = None;
    }
    norm(out)
}

/// The equippable slot (`getEquipmentSlotForItem` ignores `allowed_entities`) and whether a
/// player may wear it (`canBeEquippedBy`).
pub(super) fn equip(mv: Mv, s: &Stack) -> R<(Equip, bool)> {
    match v::patched(mv, s, c::EQUIPPABLE) {
        Some(Some(b)) => patched_equip(mv, &b).ok_or(Unpredictable),
        Some(None) => Ok((Equip::None, true)),
        None => {
            Ok(v::row(mv, s.id).map_or((Equip::None, true), |d| (d.equip, !d.equip_restricted)))
        }
    }
}

pub(super) fn patched_equip(mv: Mv, b: &Bytes) -> Option<(Equip, bool)> {
    let mut r = Reader::new(b);
    let slot = r.read_varint().ok()?;
    v::skip_equip_sound(mv, &mut r)?;
    for _ in 0..2 {
        if r.read_bool().ok()? {
            r.read_string().ok()?;
        }
    }
    let player = if r.read_bool().ok()? {
        // HolderSet: 0 + tag name (unknown contents) or n + 1 ids
        let n = r.read_varint().ok()?;
        if n == 0 {
            return None;
        }
        let me = v::entity_type_id(mv, "player")?;
        let mut found = false;
        for _ in 0..n - 1 {
            found |= r.read_varint().ok()? == me;
        }
        found
    } else {
        true
    };
    let e = match slot {
        0 => Equip::MainHand,
        1 => Equip::Feet,
        2 => Equip::Legs,
        3 => Equip::Chest,
        4 => Equip::Head,
        5 => Equip::Offhand,
        6 => Equip::Body,
        7 => Equip::Saddle,
        _ => return None,
    };
    Some((e, player))
}

/// `isEquippableInSlot(stack, armor slot a)` for the player.
pub(super) fn wears(mv: Mv, s: &Stack, a: u8) -> R<bool> {
    let (e, player) = equip(mv, s)?;
    Ok(player && e.armor_index() == Some(a))
}

/// `EnchantmentHelper.has(stack, PREVENT_ARMOR_CHANGE)`: the binding curse.
pub(super) fn bound(mv: Mv, s: &Stack, curse: Option<i32>) -> R<bool> {
    let Some(list) = v::enchantments(mv, s, false) else {
        return Ok(false);
    };
    if list.is_empty() {
        return Ok(false);
    }
    let id = curse.ok_or(Unpredictable)?;
    Ok(list.iter().any(|&(e, level)| e == id && level > 0))
}

/// `EnchantmentHelper.hasAnyEnchantments`.
pub(super) fn enchanted(mv: Mv, s: &Stack) -> bool {
    v::enchantments(mv, s, false).is_some_and(|l| !l.is_empty())
        || v::enchantments(mv, s, true).is_some_and(|l| !l.is_empty())
}

pub(super) fn has_component(mv: Mv, s: &Stack, ty: i32, default: bool) -> bool {
    match v::patched(mv, s, ty) {
        Some(x) => x.is_some(),
        None => default,
    }
}

pub(super) fn fact(mv: Mv, id: i32, bit: u16) -> bool {
    v::menu_facts(mv, id) & bit != 0
}

// ------------------------------------------------------------------ bundles

/// One `ItemStackTemplate` of a `bundle_contents` list.
pub(crate) fn read_template(mv: Mv, r: &mut Reader<'_>) -> Option<Stack> {
    let id = r.read_varint().ok()?;
    let count = r.read_varint().ok()?;
    let added = r.read_varint().ok()?;
    let removed = r.read_varint().ok()?;
    let p = mv.read_patch(r, added, removed).ok()?;
    Some(Stack {
        id,
        count,
        damage: 0,
        data: if p.is_empty() {
            ItemData::None
        } else {
            ItemData::Components(Box::new(p))
        },
    })
}

pub(super) fn write_template(s: &Stack, w: &mut BytesMut) {
    w.put_varint(s.id);
    w.put_varint(s.count);
    match s.components() {
        Some(p) => {
            w.put_varint(p.added_len() as i32);
            w.put_varint(p.removed_len() as i32);
            w.put_slice(p.as_bytes());
        }
        None => {
            w.put_varint(0);
            w.put_varint(0);
        }
    }
}

/// `bundle_contents` of a stack: `Ok(None)` when it has none (not a bundle).
pub(super) fn bundle_items(mv: Mv, s: &Stack) -> R<Option<Vec<Stack>>> {
    let bytes = match v::patched(mv, s, c::BUNDLE_CONTENTS) {
        Some(Some(b)) => b,
        Some(None) => return Ok(None),
        None => {
            return Ok(v::row(mv, s.id).is_some_and(|d| d.bundle).then(Vec::new));
        }
    };
    let mut r = Reader::new(&bytes);
    let n = r.read_varint().map_err(|_| Unpredictable)?;
    let mut out = Vec::new();
    for _ in 0..n.max(0) {
        out.push(read_template(mv, &mut r).ok_or(Unpredictable)?);
    }
    Ok(Some(out))
}

/// `BundleContents.getWeight(item)`.
pub(super) fn weight(mv: Mv, s: &Stack, depth: u32) -> R<Frac> {
    if depth > 16 {
        return Err(Unpredictable);
    }
    if let Some(items) = bundle_items(mv, s)? {
        return items_weight(mv, &items, depth + 1)?.add(Frac::new(1, 16)?);
    }
    let bees = match v::patched(mv, s, c::BEES) {
        Some(Some(b)) => Reader::new(&b).read_varint().map_err(|_| Unpredictable)? > 0,
        _ => false,
    };
    if bees {
        return Ok(Frac::ONE);
    }
    Frac::new(1, i64::from(max_size(mv, s).max(1)))
}

pub(super) fn items_weight(mv: Mv, items: &[Stack], depth: u32) -> R<Frac> {
    let mut w = Frac::ZERO;
    for s in items {
        w = w.add(weight(mv, s, depth)?.mul(s.count)?)?;
    }
    Ok(w)
}

/// `BundleContents.Mutable`.
pub(super) struct Bundle {
    items: Vec<Stack>,
    weight: Frac,
    mv: Mv,
}

impl Bundle {
    pub(super) fn of(mv: Mv, s: &Stack) -> R<Option<Bundle>> {
        let Some(items) = bundle_items(mv, s)? else {
            return Ok(None);
        };
        let weight = items_weight(mv, &items, 0)?;
        Ok(Some(Bundle { items, weight, mv }))
    }

    pub(super) fn max_to_add(&self, w: Frac) -> R<i32> {
        Ok(Frac::ONE.sub(self.weight)?.div_int(w)?.max(0))
    }

    /// `tryInsert`: moves what fits off `add`; returns the amount.
    pub(super) fn try_insert(&mut self, add: &mut Option<Stack>) -> R<i32> {
        let mv = self.mv;
        let Some(st) = add.as_ref() else { return Ok(0) };
        if !fact(mv, st.id, v::FITS_CONTAINER) {
            return Ok(0);
        }
        let w = weight(mv, st, 0)?;
        let n = st.count.min(self.max_to_add(w)?);
        if n == 0 {
            return Ok(0);
        }
        self.weight = self.weight.add(w.mul(n)?)?;
        let idx = if stackable(mv, st) {
            self.items.iter().position(|x| same(x, st))
        } else {
            None
        };
        match idx {
            Some(i) => {
                let old = self.items.remove(i);
                let merged = old.with_count(old.count.wrapping_add(n));
                let _ = split(add, n);
                self.items.insert(0, merged);
            }
            None => {
                let part = split(add, n).ok_or(Unpredictable)?;
                self.items.insert(0, part);
            }
        }
        Ok(n)
    }

    /// `removeOne` (no item selected: the first one).
    pub(super) fn remove_one(&mut self) -> R<Option<Stack>> {
        let mv = self.mv;
        if self.items.is_empty() {
            return Ok(None);
        }
        let s = self.items.remove(0);
        self.weight = self.weight.sub(weight(mv, &s, 0)?.mul(s.count)?)?;
        Ok(Some(s))
    }

    /// The stack with this content (`set(BUNDLE_CONTENTS, …)`: an empty list is the default
    /// of a bundle item and leaves the patch).
    pub(super) fn store(&self, s: &mut Stack) {
        let mv = self.mv;
        let mut w = BytesMut::new();
        w.put_varint(self.items.len() as i32);
        for t in &self.items {
            write_template(t, &mut w);
        }
        let value = w.freeze();
        let default_empty = v::row(mv, s.id).is_some_and(|d| d.bundle);
        let keep_default = default_empty && self.items.is_empty();
        set_component(
            mv,
            s,
            c::BUNDLE_CONTENTS,
            if keep_default { None } else { Some(&value) },
        );
    }
}

/// Replaces component `ty` in the stack's patch: `Some(value)` sets it, `None` drops the
/// patch entry (the item default applies again).
pub(super) fn set_component(mv: Mv, s: &mut Stack, ty: i32, value: Option<&[u8]>) {
    let p = patch_with(mv, s, ty, value, false);
    s.data = if p.is_empty() {
        ItemData::None
    } else {
        ItemData::Components(Box::new(p))
    };
}

/// A patched `equippable`: its slot and `allowed_entities`.
pub(super) fn equip_allowed(mv: Mv, b: &Bytes) -> Option<(Equip, Option<Holders>)> {
    let mut r = Reader::new(b);
    let slot = r.read_varint().ok()?;
    v::skip_equip_sound(mv, &mut r)?;
    for _ in 0..2 {
        if r.read_bool().ok()? {
            r.read_string().ok()?;
        }
    }
    let allowed = if r.read_bool().ok()? {
        let n = r.read_varint().ok()?;
        if n == 0 {
            Some(Holders::Tag(r.read_string().ok()?.to_string()))
        } else {
            let mut ids = Vec::new();
            for _ in 0..n - 1 {
                ids.push(r.read_varint().ok()?);
            }
            Some(Holders::Ids(ids))
        }
    } else {
        None
    };
    let e = match slot {
        0 => Equip::MainHand,
        1 => Equip::Feet,
        2 => Equip::Legs,
        3 => Equip::Chest,
        4 => Equip::Head,
        5 => Equip::Offhand,
        6 => Equip::Body,
        7 => Equip::Saddle,
        _ => return None,
    };
    Some((e, allowed))
}

/// `ItemCost.test`: the item and the predicate's components.
pub(super) fn cost_test(mv: Mv, cost: &Cost, s: &Stack) -> R<bool> {
    if s.id != cost.item {
        return Ok(false);
    }
    for (ty, want) in &cost.components {
        let have = value(mv, s, mv.kind(*ty))?;
        if have.as_deref() != Some(want.as_ref()) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `MerchantOffer.getModifiedCostCount(costA)`.
pub(super) fn modified_cost(mv: Mv, o: &Offer) -> R<i32> {
    let base = o.cost_a.count;
    let m = f32::from_bits(o.multiplier_bits);
    // (Java ints: they wrap)
    let demand_diff = (base.wrapping_mul(o.demand) as f32 * m).floor().max(0.0) as i32;
    let mut st = Stack::new(o.cost_a.item, 1, 0);
    if !o.cost_a.components.is_empty() {
        let parts: Vec<(i32, &[u8])> = o
            .cost_a
            .components
            .iter()
            .map(|(t, b)| (*t, b.as_ref()))
            .collect();
        st.data = ItemData::Components(Box::new(mv.patch_from_parts(&parts, &[])));
    }
    let cost = base.wrapping_add(demand_diff).wrapping_add(o.special);
    Ok(cost.clamp(1, max_size(mv, &st).max(1)))
}

/// The value of component `ty` (patch, else the item default for the types whose defaults are
/// known): `Ok(None)` when absent.
pub(super) fn value(mv: Mv, s: &Stack, ty: i32) -> R<Option<Bytes>> {
    match v::patched(mv, s, ty) {
        Some(x) => Ok(x),
        None => default_value(mv, s.id, ty)
            .ok_or(Unpredictable)
            .map(|d| d.map(Bytes::from)),
    }
}

/// The item default of component `ty` as wire bytes (`Some(None)`: the item has none; `None`:
/// not known here).
pub(super) fn default_value(mv: Mv, id: i32, ty: i32) -> Option<Option<Vec<u8>>> {
    let d = v::row(mv, id)?;
    let varint = |v: i32| {
        let mut w = BytesMut::new();
        w.put_varint(v);
        w.to_vec()
    };
    Some(match ty {
        c::ENCHANTMENTS | c::REPAIR_COST => Some(vec![0]),
        c::STORED_ENCHANTMENTS => (d.name(mv) == "enchanted_book").then(|| vec![0]),
        c::DAMAGE => d.damage.then(|| vec![0]),
        c::MAX_DAMAGE => (d.max_damage > 0).then(|| varint(i32::from(d.max_damage))),
        c::BANNER_PATTERNS => (fact(mv, id, v::BANNER) || d.name(mv) == "shield").then(|| vec![0]),
        c::DYE => (d.dye != 255).then(|| varint(i32::from(d.dye))),
        c::CUSTOM_NAME => None,
        _ => return None,
    })
}

/// `ItemStack.set(ty, value)` / `remove(ty)` with the patch normalised like
/// `PatchedDataComponentMap`: a value equal to the item default leaves the patch, removing a
/// component the item has by default marks it removed.
pub(super) fn put(mv: Mv, s: &mut Stack, ty: i32, value: Option<&[u8]>) -> R<()> {
    let def = default_value(mv, s.id, ty).ok_or(Unpredictable)?;
    let ty = mv.wire(ty);
    let mut added: Vec<(i32, Bytes)> = Vec::new();
    let mut removed: Vec<i32> = Vec::new();
    if let Some(p) = s.components() {
        for (t, b) in p.iter() {
            if t != ty && !added.iter().any(|(x, _)| *x == t) {
                added.push((t, b));
            }
        }
        removed.extend(p.removed().filter(|&t| t != ty));
    }
    match (value, &def) {
        (Some(v), Some(d)) if v == d.as_slice() => {}
        (Some(v), _) => added.push((ty, Bytes::copy_from_slice(v))),
        (None, Some(_)) => removed.push(ty),
        (None, None) => {}
    }
    let parts: Vec<(i32, &[u8])> = added.iter().map(|(t, b)| (*t, b.as_ref())).collect();
    let p = mv.patch_from_parts(&parts, &removed);
    s.data = if p.is_empty() {
        ItemData::None
    } else {
        ItemData::Components(Box::new(p))
    };
    Ok(())
}

pub(super) fn put_varint(mv: Mv, s: &mut Stack, ty: i32, v: i32) -> R<()> {
    let mut w = BytesMut::new();
    w.put_varint(v);
    put(mv, s, ty, Some(&w))
}

/// `setDamageValue`: clamped to `0..=max_damage`.
pub(super) fn set_damage(mv: Mv, s: &mut Stack, d: i32) {
    let d = v::clamp_damage(d, v::max_damage(mv, s).unwrap_or(0));
    let _ = put_varint(mv, s, c::DAMAGE, d);
}

/// `repair_cost` (default 0).
pub(super) fn repair_cost(mv: Mv, s: &Stack) -> i32 {
    match v::patched(mv, s, c::REPAIR_COST) {
        Some(Some(b)) => Reader::new(&b).read_varint().unwrap_or(0),
        _ => 0,
    }
}

/// `EnchantmentHelper.getComponentType`: stored enchantments on an enchanted book.
pub(super) fn ench_type(mv: Mv, s: &Stack) -> i32 {
    if is_item(mv, s, "enchanted_book") {
        c::STORED_ENCHANTMENTS
    } else {
        c::ENCHANTMENTS
    }
}

/// `getEnchantmentsForCrafting`.
pub(super) fn enchantments_of(mv: Mv, s: &Stack) -> Vec<(i32, i32)> {
    v::enchantments(mv, s, ench_type(mv, s) == c::STORED_ENCHANTMENTS).unwrap_or_default()
}

/// `EnchantmentHelper.setEnchantments` (written in registry id order).
pub(super) fn set_enchantments(mv: Mv, s: &mut Stack, e: &[(i32, i32)]) -> R<()> {
    let mut e: Vec<(i32, i32)> = e.iter().copied().filter(|x| x.1 > 0).collect();
    e.sort_unstable();
    let mut w = BytesMut::new();
    w.put_varint(e.len() as i32);
    for (id, l) in e {
        w.put_varint(id);
        w.put_varint(l);
    }
    let ty = ench_type(mv, s);
    put(mv, s, ty, Some(&w))
}

/// `transmuteCopy(item)`: the patch onto another item (entries equal to its defaults leave).
pub(super) fn transmute(mv: Mv, s: &Stack, item: i32) -> R<Stack> {
    let mut out = Stack::new(item, s.count, 0);
    if let Some(p) = s.components() {
        for (t, b) in p.iter() {
            let t = mv.kind(t);
            let def = default_value(mv, item, t);
            if def
                .as_ref()
                .is_some_and(|d| d.as_deref() == Some(b.as_ref()))
            {
                continue;
            }
            put_raw(mv, &mut out, t, Some(&b));
        }
        for t in p.removed().map(|t| mv.kind(t)) {
            if default_value(mv, item, t).is_none_or(|d| d.is_some()) {
                put_raw(mv, &mut out, t, None);
            }
        }
    }
    Ok(out)
}

/// Replaces component `ty` in the stack's patch: `Some(value)` sets it, `None` records it as
/// removed. The stack always keeps a patch (even an empty one).
pub(super) fn put_raw(mv: Mv, s: &mut Stack, ty: i32, value: Option<&[u8]>) {
    s.data = ItemData::Components(Box::new(patch_with(mv, s, ty, value, true)));
}

/// The stack's patch with every entry for component `ty` (its added value and its removal)
/// replaced: `Some(value)` adds `value`; `None` adds nothing, or a removal with `mark_removed`.
fn patch_with(
    mv: Mv,
    s: &Stack,
    ty: i32,
    value: Option<&[u8]>,
    mark_removed: bool,
) -> ghast_protocol::types::slot::v775::ComponentPatch {
    let ty = mv.wire(ty);
    let mut added: Vec<(i32, Bytes)> = Vec::new();
    let mut removed: Vec<i32> = Vec::new();
    if let Some(p) = s.components() {
        added.extend(p.iter().filter(|(t, _)| *t != ty));
        removed.extend(p.removed().filter(|&t| t != ty));
    }
    match value {
        Some(v) => added.push((ty, Bytes::copy_from_slice(v))),
        None if mark_removed => removed.push(ty),
        None => {}
    }
    let parts: Vec<(i32, &[u8])> = added.iter().map(|(t, b)| (*t, b.as_ref())).collect();
    mv.patch_from_parts(&parts, &removed)
}

/// The plain text of the `custom_name` (`getHoverName().getString()` when the stack is named). A
/// translation reads as vanilla shows one of a key it does not know (its fallback, else the key):
/// there is no language table here.
pub(super) fn hover_name(mv: Mv, s: &Stack) -> Option<String> {
    struct NoLanguage;
    impl ghast_protocol::chat::Translate for NoLanguage {
        fn translate(&self, _: &str) -> Option<&str> {
            None
        }
    }
    let b = v::patched(mv, s, c::CUSTOM_NAME)??;
    let n = ghast_protocol::nbt::AnonNbt::read(&mut Reader::new(&b)).ok()?;
    Some(ghast_protocol::chat::nbt_to_plain_text_with(
        &n,
        &NoLanguage,
    ))
}

/// A holder set component value: 0 + tag name, or n + 1 registry ids.
pub(super) fn read_holders(b: &Bytes) -> Option<Holders> {
    let mut r = Reader::new(b);
    let n = r.read_varint().ok()?;
    if n == 0 {
        let t = r.read_string().ok()?;
        return Some(Holders::Tag(t.to_string()));
    }
    let mut ids = Vec::new();
    for _ in 0..n - 1 {
        ids.push(r.read_varint().ok()?);
    }
    Some(Holders::Ids(ids))
}

/// `banner_patterns`: the layer count and the layers' bytes.
pub(super) fn banner_layers(mv: Mv, s: &Stack) -> R<(i32, Bytes)> {
    let b = value(mv, s, c::BANNER_PATTERNS)?.unwrap_or_else(|| Bytes::from_static(&[0]));
    let mut r = Reader::new(&b);
    let n = r.read_varint().map_err(|_| Unpredictable)?;
    Ok((n, b.slice(r.position()..)))
}

/// A `BundleItem` (only those override clicks; any item's `bundle_contents` counts for weights).
pub(super) fn is_bundle(mv: Mv, s: &Stack) -> bool {
    v::row(mv, s.id).is_some_and(|d| d.bundle)
}

pub(super) fn is_item(mv: Mv, s: &Stack, name: &str) -> bool {
    v::row(mv, s.id).is_some_and(|d| d.name(mv) == name)
}

/// Brewing `PotionSlot.mayPlaceItem`.
pub(super) fn potion_slot(mv: Mv, s: &Stack) -> bool {
    is_item(mv, s, "potion")
        || is_item(mv, s, "splash_potion")
        || is_item(mv, s, "lingering_potion")
        || is_item(mv, s, "glass_bottle")
}

/// Loom `isDyeItem`: the tag and a `dye` component.
pub(super) fn loom_dye(mv: Mv, s: &Stack) -> bool {
    fact(mv, s.id, v::LOOM_DYE_TAG) && has_component(mv, s, c::DYE, fact(mv, s.id, v::HAS_DYE))
}

/// Loom `isPatternItem`: the tag and a `provides_banner_patterns` component.
pub(super) fn loom_pattern(mv: Mv, s: &Stack) -> bool {
    fact(mv, s.id, v::LOOM_PATTERN_TAG)
        && has_component(
            mv,
            s,
            c::PROVIDES_BANNER_PATTERNS,
            fact(mv, s.id, v::HAS_PATTERNS),
        )
}

/// The order `Int2ObjectOpenHashMap` (fastutil, default capacity) iterates keys inserted in
/// this order: the client's `changedSlots` map is written in it.
pub(crate) fn fastutil_order(keys: &[i32]) -> Vec<i32> {
    fn mix(x: i32) -> u32 {
        let h = (x as u32).wrapping_mul(0x9E37_79B9);
        h ^ (h >> 16)
    }
    fn array_size(expected: usize) -> usize {
        // HashCommon.arraySize(expected, 0.75)
        let need = (expected as f64 / 0.75).ceil() as usize;
        need.next_power_of_two().max(2)
    }
    let mut n = 32usize;
    let mut table: Vec<i32> = vec![0; n];
    let mut has_zero = false;
    let mut size = 0usize;
    let max_fill = |n: usize| ((n as f64 * 0.75).ceil() as usize).min(n - 1);
    let insert = |table: &mut Vec<i32>, n: usize, k: i32| {
        let mask = n - 1;
        let mut pos = (mix(k) as usize) & mask;
        while table[pos] != 0 {
            pos = (pos + 1) & mask;
        }
        table[pos] = k;
    };
    for &k in keys {
        if k == 0 {
            if !has_zero {
                has_zero = true;
                size += 1;
            }
        } else {
            insert(&mut table, n, k);
            size += 1;
        }
        if size > max_fill(n) {
            // rehash(arraySize(size + 1)): old positions in descending order
            let new_n = array_size(size + 1);
            let mut nt = vec![0; new_n];
            for i in (0..n).rev() {
                if table[i] != 0 {
                    insert(&mut nt, new_n, table[i]);
                }
            }
            table = nt;
            n = new_n;
        }
    }
    let mut out = Vec::with_capacity(keys.len());
    if has_zero {
        out.push(0);
    }
    for i in (0..n).rev() {
        if table[i] != 0 {
            out.push(table[i]);
        }
    }
    out
}
