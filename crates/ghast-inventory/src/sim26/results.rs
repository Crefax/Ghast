//! The 26.1 menus' result hooks: anvil, grindstone, stonecutter, loom, cartography,
//! villager trades and crafting results, plus the player's `Inventory.add`.

use super::*;

/// The uses two merged items have left, with the anvil's or grindstone's bonus of `percent` of
/// `max` (Java `int`s: they wrap).
pub(super) fn merged_uses(left: [i32; 2], max: i32, percent: i32) -> i32 {
    left[0]
        .wrapping_add(left[1])
        .wrapping_add(max.wrapping_mul(percent) / 100)
}

impl Sim26<'_> {
    // ---------------------------------------------------------- menu result hooks

    /// `menu.slotsChanged(player inventory)` (a bundle click calls it): the menus whose
    /// `slotsChanged` ignores which container changed.
    pub(super) fn menu_changed(&mut self) -> R<()> {
        match self.kind {
            Kind::Loom => self.loom_changed(),
            Kind::Stonecutter => self.cutter_changed(),
            Kind::Cartography => {
                self.map_changed();
                Ok(())
            }
            Kind::Merchant => self.trade_update(),
            _ => Ok(()),
        }
    }

    /// Anvil `createResult` / smithing `createResult` (the client has no smithing recipes:
    /// always empty).
    pub(super) fn combiner_result(&mut self) -> R<()> {
        match self.kind {
            Kind::Smithing => {
                self.c_set_raw(3, None);
                Ok(())
            }
            _ => {
                // `slotsChanged` tells the screen first (`broadcastChanges`)
                self.anvil_listener();
                self.anvil_create()
            }
        }
    }

    /// `AnvilScreen.slotChanged` and `onNameChanged`: when the first slot holds another stack than
    /// the screen last saw, the name field gets its name, and the menu and the server hear of it:
    /// the custom name, or "" for an item without one (the field shows the item's own name then).
    fn anvil_listener(&mut self) {
        let item = self.c(0).cloned();
        let seen = match (&item, &self.s.anvil_seen) {
            (Some(a), Some(b)) => a.count == b.count && same(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        if seen {
            return;
        }
        self.s.anvil_seen.clone_from(&item);
        if let Some(item) = item {
            let name = hover_name(self.mv, &item).unwrap_or_default();
            if self.anvil_set_name(&name) {
                self.m.screen_out.push(crate::Outgoing::RenameItem(name));
            }
        }
    }

    /// `AnvilMenu.setItemName` up to its `createResult`: `false` when `name`, filtered, is the one
    /// it has already or longer than 50 characters (the menu keeps the name it has, and the screen
    /// sends nothing).
    pub(crate) fn anvil_set_name(&mut self, name: &str) -> bool {
        let name: String = name
            .chars()
            .filter(|&c| c != '\u{a7}' && c >= ' ' && c != '\u{7f}')
            .collect();
        if name.encode_utf16().count() > 50 || self.s.anvil_name.as_ref() == Some(&name) {
            return false;
        }
        self.s.anvil_name = Some(name);
        true
    }

    /// `AnvilMenu.createResult`.
    pub(crate) fn anvil_create(&mut self) -> R<()> {
        let mv = self.mv;
        self.s.anvil_only_renaming = false;
        self.s.anvil_cost = 1;
        let mut price: i64 = 0;
        let mut naming: i64 = 0;
        let input = match self.c(0).cloned() {
            Some(i) if has_component(mv, &i, ench_type(mv, &i), true) => i,
            _ => {
                self.c_set_raw(2, None);
                self.s.anvil_cost = 0;
                return Ok(());
            }
        };
        let creative = self.w.creative;
        let mut result = input.clone();
        let addition = self.c(1).cloned();
        let mut ench = enchantments_of(mv, &result);
        let mut tax: i64 = i64::from(repair_cost(mv, &input))
            + addition
                .as_ref()
                .map_or(0, |a| i64::from(repair_cost(mv, a)));
        self.s.anvil_repair_count = 0;
        if let Some(add) = &addition {
            let using_book = has_component(
                mv,
                add,
                c::STORED_ENCHANTMENTS,
                is_item(mv, add, "enchanted_book"),
            );
            if v::is_damageable(mv, &result) && self.valid_repair(&input, add)? {
                let quarter =
                    |s: &Stack| v::damage_value(mv, s).min(v::max_damage(mv, s).unwrap_or(0) / 4);
                let mut amount = quarter(&result);
                if amount <= 0 {
                    self.c_set_raw(2, None);
                    self.s.anvil_cost = 0;
                    return Ok(());
                }
                let mut count = 0;
                while amount > 0 && count < add.count {
                    let d = v::damage_value(mv, &result) - amount;
                    set_damage(mv, &mut result, d);
                    price += 1;
                    amount = quarter(&result);
                    count += 1;
                }
                self.s.anvil_repair_count = count;
            } else {
                if !using_book && (result.id != add.id || !v::is_damageable(mv, &result)) {
                    self.c_set_raw(2, None);
                    self.s.anvil_cost = 0;
                    return Ok(());
                }
                if v::is_damageable(mv, &result) && !using_book {
                    let max = |s: &Stack| v::max_damage(mv, s).unwrap_or(0);
                    let r1 = max(&input) - v::damage_value(mv, &input);
                    let r2 = max(add) - v::damage_value(mv, add);
                    let remaining = merged_uses([r1, r2], max(&result), 12);
                    let rd = max(&result).wrapping_sub(remaining).max(0);
                    if rd < v::damage_value(mv, &result) {
                        set_damage(mv, &mut result, rd);
                        price += 2;
                    }
                }
                let (mut any_ok, mut any_bad) = (false, false);
                for (e, lvl) in enchantments_of(mv, add) {
                    let current = ench.iter().find(|x| x.0 == e).map_or(0, |x| x.1);
                    let mut level = if current == lvl {
                        lvl.wrapping_add(1)
                    } else {
                        lvl.max(current)
                    };
                    let def = self.d.enchantment(e).ok_or(Unpredictable)?;
                    let mut ok = self
                        .d
                        .contains(Reg::Item, &def.supported, input.id)
                        .ok_or(Unpredictable)?;
                    if creative || is_item(mv, &input, "enchanted_book") {
                        ok = true;
                    }
                    for &(other, _) in &ench.clone() {
                        if other != e && !self.compatible(e, other)? {
                            ok = false;
                            price += 1;
                        }
                    }
                    if !ok {
                        any_bad = true;
                    } else {
                        any_ok = true;
                        level = level.min(def.max_level);
                        match ench.iter_mut().find(|x| x.0 == e) {
                            Some(x) => x.1 = level,
                            None => ench.push((e, level)),
                        }
                        let mut fee = i64::from(def.anvil_cost);
                        if using_book {
                            fee = (fee / 2).max(1);
                        }
                        price += fee * i64::from(level);
                        if input.count > 1 {
                            price = 40;
                        }
                    }
                }
                if any_bad && !any_ok {
                    self.c_set_raw(2, None);
                    self.s.anvil_cost = 0;
                    return Ok(());
                }
            }
        }
        match self.s.anvil_name.clone() {
            Some(n) if !crate::java::is_blank_26(&n) => {
                if hover_name(mv, &input).as_deref() != Some(n.as_str()) {
                    naming = 1;
                    price += 1;
                    let text = ghast_protocol::nbt::AnonNbt::from_tag(
                        &ghast_protocol::nbt::Tag::String(n.clone()),
                    )
                    .map_err(|_| Unpredictable)?;
                    put(mv, &mut result, c::CUSTOM_NAME, Some(text.as_bytes()))?;
                }
            }
            _ => {
                if has_component(mv, &input, c::CUSTOM_NAME, false) {
                    naming = 1;
                    price += 1;
                    put(mv, &mut result, c::CUSTOM_NAME, None)?;
                }
            }
        }
        let fin = if price <= 0 {
            0
        } else {
            (tax + price).clamp(0, i64::from(i32::MAX))
        };
        tax = fin;
        self.s.anvil_cost = tax as i32;
        let mut result = (price > 0).then_some(result);
        if naming == price && naming > 0 {
            if self.s.anvil_cost >= 40 {
                self.s.anvil_cost = 39;
            }
            self.s.anvil_only_renaming = true;
        }
        if self.s.anvil_cost >= 40 && !creative {
            result = None;
        }
        if let Some(r) = &mut result {
            let mut base = repair_cost(mv, r);
            let add_cost = addition.as_ref().map_or(0, |s| repair_cost(mv, s));
            if base < add_cost {
                base = add_cost;
            }
            if naming != price || naming == 0 {
                base = (i64::from(base) * 2 + 1).min(i64::from(i32::MAX)) as i32;
            }
            put_varint(mv, r, c::REPAIR_COST, base)?;
            set_enchantments(mv, r, &ench)?;
        }
        self.c_set_raw(2, result);
        Ok(())
    }

    /// `AnvilMenu.onTake`.
    pub(super) fn anvil_take(&mut self) -> R<()> {
        if !self.w.creative {
            self.xp_spent += self.s.anvil_cost;
        }
        let repair = self.s.anvil_repair_count;
        if repair > 0 {
            match self.c(1).cloned() {
                Some(mut a) if a.count > repair => {
                    a.count -= repair;
                    self.c_set(1, Some(a))?;
                }
                _ => self.c_set(1, None)?,
            }
        } else if !self.s.anvil_only_renaming {
            self.c_set(1, None)?;
        }
        self.s.anvil_cost = 0;
        self.c_set(0, None)
    }

    /// `ItemStack.isValidRepairItem`: the `repairable` component's items.
    pub(super) fn valid_repair(&self, input: &Stack, add: &Stack) -> R<bool> {
        let mv = self.mv;
        let set = match v::patched(mv, input, c::REPAIRABLE) {
            Some(Some(b)) => read_holders(&b).ok_or(Unpredictable)?,
            Some(None) => return Ok(false),
            None => {
                let spec = v::row(mv, input.id).map_or("", |d| d.repairable(mv));
                if spec.is_empty() {
                    return Ok(false);
                }
                crate::data26::holders_from_names(spec, |n| v::item_id(mv, n))
                    .ok_or(Unpredictable)?
            }
        };
        self.d
            .contains(Reg::Item, &set, add.id)
            .ok_or(Unpredictable)
    }

    /// `Enchantment.areCompatible`.
    pub(super) fn compatible(&self, a: i32, b: i32) -> R<bool> {
        let ea = self.d.enchantment(a).ok_or(Unpredictable)?;
        let eb = self.d.enchantment(b).ok_or(Unpredictable)?;
        let excl = |e: &crate::data26::Ench, x: i32| -> R<bool> {
            match &e.exclusive {
                None => Ok(false),
                Some(h) => self.d.contains(Reg::Enchantment, h, x).ok_or(Unpredictable),
            }
        };
        Ok(!excl(ea, b)? && !excl(eb, a)?)
    }

    pub(super) fn is_curse(&self, e: i32) -> R<bool> {
        self.d
            .tag(Reg::Enchantment, "minecraft:curse")
            .map(|t| t.contains(&e))
            .ok_or(Unpredictable)
    }

    /// Grindstone `createResult` (`computeResult`).
    pub(super) fn grind_result(&mut self) -> R<()> {
        let mv = self.mv;
        let (a, b) = (self.c(0).cloned(), self.c(1).cloned());
        let result = match (&a, &b) {
            (None, None) => None,
            _ if a.as_ref().is_some_and(|s| s.count > 1)
                || b.as_ref().is_some_and(|s| s.count > 1) =>
            {
                None
            }
            (Some(x), None) | (None, Some(x)) => {
                if enchanted(mv, x) {
                    Some(self.remove_non_curses(x.clone())?)
                } else {
                    None
                }
            }
            (Some(x), Some(y)) => self.grind_merge(x, y)?,
        };
        self.c_set_raw(2, result);
        Ok(())
    }

    pub(super) fn grind_merge(&self, input: &Stack, add: &Stack) -> R<Option<Stack>> {
        let mv = self.mv;
        if input.id != add.id {
            return Ok(None);
        }
        let max = |s: &Stack| v::max_damage(mv, s).unwrap_or(0);
        let durability = max(input).max(max(add));
        let r1 = max(input) - v::damage_value(mv, input);
        let r2 = max(add) - v::damage_value(mv, add);
        let remaining = merged_uses([r1, r2], durability, 5);
        let mut count = 1;
        if !v::is_damageable(mv, input) {
            let same_stack = input.count == add.count && input.id == add.id && input.data_eq(add);
            if max_size(mv, input) < 2 || !same_stack {
                return Ok(None);
            }
            count = 2;
        }
        let mut item = input.with_count(count);
        if v::is_damageable(mv, &item) {
            put_varint(mv, &mut item, c::MAX_DAMAGE, durability)?;
            set_damage(mv, &mut item, durability.wrapping_sub(remaining).max(0));
        }
        // mergeEnchantsFrom: non-curses upgraded, curses only when missing
        let mut ench = enchantments_of(mv, &item);
        for (e, l) in enchantments_of(mv, add) {
            let have = ench.iter().find(|x| x.0 == e).map_or(0, |x| x.1);
            if (!self.is_curse(e)? || have == 0) && l > 0 {
                match ench.iter_mut().find(|x| x.0 == e) {
                    Some(x) => x.1 = x.1.max(l),
                    None => ench.push((e, l)),
                }
            }
        }
        set_enchantments(mv, &mut item, &ench)?;
        Ok(Some(self.remove_non_curses(item)?))
    }

    /// `GrindstoneMenu.removeNonCursesFrom`.
    pub(super) fn remove_non_curses(&self, mut item: Stack) -> R<Stack> {
        let mv = self.mv;
        let mut kept = Vec::new();
        for (e, l) in enchantments_of(mv, &item) {
            if self.is_curse(e)? {
                kept.push((e, l));
            }
        }
        set_enchantments(mv, &mut item, &kept)?;
        if is_item(mv, &item, "enchanted_book") && kept.is_empty() {
            item = transmute(mv, &item, v::item_id(mv, "book").ok_or(Unpredictable)?)?;
        }
        let mut cost: i32 = 0;
        for _ in 0..kept.len() {
            cost = (i64::from(cost) * 2 + 1).min(i64::from(i32::MAX)) as i32;
        }
        put_varint(mv, &mut item, c::REPAIR_COST, cost)?;
        Ok(item)
    }

    /// Stonecutter `slotsChanged`: a new input item resets the recipe list and the result.
    pub(super) fn cutter_changed(&mut self) -> R<()> {
        let id = self.c(0).map_or(0, |s| s.id);
        if id != self.s.cutter_input {
            // `setupRecipeList`: no recipe selected, no result
            self.s.cutter_input = id;
            self.s.cutter_selected = None;
            self.c_set_raw(1, None);
        }
        Ok(())
    }

    /// Stonecutter `clickMenuButton(index)` on the client for a recipe of the input's list.
    /// Selecting the recipe that is already selected does nothing (`false`: nothing is sent);
    /// otherwise it is selected and its result set up, which the client cannot do (its
    /// recipes carry no result), so the result slot empties until the server sends it.
    pub(crate) fn cutter_button(&mut self, index: i32) -> R<bool> {
        if self.s.cutter_selected.unwrap_or(-1) == index {
            return Ok(false);
        }
        self.s.cutter_selected = Some(index);
        self.c_set_raw(1, None);
        Ok(true)
    }

    /// Loom `slotsChanged`.
    pub(super) fn loom_changed(&mut self) -> R<()> {
        let mv = self.mv;
        let (Some(banner), Some(_)) = (self.c(0).cloned(), self.c(1).cloned()) else {
            self.c_set_raw(3, None);
            self.s.loom_patterns.clear();
            self.s.loom_selected = -1;
            return Ok(());
        };
        let sel = self.s.loom_selected;
        let prev = std::mem::take(&mut self.s.loom_patterns);
        let valid = sel >= 0 && (sel as usize) < prev.len();
        self.s.loom_patterns = self.selectable_patterns()?;
        let display = if self.s.loom_patterns.len() == 1 {
            self.s.loom_selected = 0;
            Some(self.s.loom_patterns[0])
        } else if !valid {
            self.s.loom_selected = -1;
            None
        } else {
            let v = prev[sel as usize];
            match self.s.loom_patterns.iter().position(|&p| p == v) {
                Some(i) => {
                    self.s.loom_selected = i as i32;
                    Some(v)
                }
                None => {
                    self.s.loom_selected = -1;
                    None
                }
            }
        };
        match display {
            Some(p) => {
                if banner_layers(mv, &banner)?.0 >= 6 {
                    self.s.loom_selected = -1;
                    self.c_set_raw(3, None);
                } else {
                    self.loom_setup(p)?;
                }
            }
            None => self.c_set_raw(3, None),
        }
        Ok(())
    }

    /// `LoomMenu.getSelectablePatterns(pattern slot)`.
    pub(super) fn selectable_patterns(&self) -> R<Vec<i32>> {
        let mv = self.mv;
        let Some(p) = self.c(2) else {
            return self
                .d
                .tag(Reg::BannerPattern, "minecraft:no_item_required")
                .map(<[i32]>::to_vec)
                .ok_or(Unpredictable);
        };
        let set = match v::patched(mv, p, c::PROVIDES_BANNER_PATTERNS) {
            Some(Some(b)) => read_holders(&b).ok_or(Unpredictable)?,
            Some(None) => return Ok(Vec::new()),
            None => {
                let spec = v::row(mv, p.id).map_or("", |d| d.patterns(mv));
                if spec.is_empty() {
                    return Ok(Vec::new());
                }
                let names = self
                    .reg
                    .names("minecraft:banner_pattern")
                    .ok_or(Unpredictable)?;
                crate::data26::holders_from_names(spec, |n| {
                    names.iter().position(|x| x == n).map(|i| i as i32)
                })
                .ok_or(Unpredictable)?
            }
        };
        self.d
            .resolve(Reg::BannerPattern, &set)
            .ok_or(Unpredictable)
    }

    /// `LoomMenu.setupResultSlot(pattern)`.
    pub(super) fn loom_setup(&mut self, pattern: i32) -> R<()> {
        let mv = self.mv;
        let mut result = None;
        if let (Some(banner), Some(dye)) = (self.c(0).cloned(), self.c(1).cloned()) {
            let color = match v::patched(mv, &dye, c::DYE) {
                Some(Some(b)) => Reader::new(&b).read_varint().ok(),
                Some(None) => None,
                None => v::row(mv, dye.id)
                    .map(|d| d.dye)
                    .filter(|&d| d != 255)
                    .map(i32::from),
            };
            if let Some(color) = color {
                let mut r = banner.with_count(1);
                let (n, rest) = banner_layers(mv, &banner)?;
                let mut w = BytesMut::new();
                w.put_varint(n + 1);
                w.put_slice(&rest);
                w.put_varint(pattern + 1);
                w.put_varint(color);
                put(mv, &mut r, c::BANNER_PATTERNS, Some(&w))?;
                result = Some(r);
            }
        }
        self.c_set_raw(3, result);
        Ok(())
    }

    /// `LoomMenu.clickMenuButton`.
    pub(crate) fn loom_button(&mut self, id: i32) -> R<bool> {
        if id < 0 || id as usize >= self.s.loom_patterns.len() {
            return Ok(false);
        }
        self.s.loom_selected = id;
        let p = self.s.loom_patterns[id as usize];
        self.loom_setup(p)?;
        Ok(true)
    }

    /// Cartography `slotsChanged`: a result without both inputs is removed (the client never
    /// computes one: its container access is empty).
    pub(super) fn map_changed(&mut self) {
        let both = self.c(0).is_some() && self.c(1).is_some();
        if self.c(2).is_some() && !both {
            self.c_set_raw(2, None);
        }
    }

    /// `MerchantContainer.updateSellItem`.
    pub(super) fn trade_update(&mut self) -> R<()> {
        let mv = self.mv;
        self.s.trade_active = None;
        let (a, b) = if self.c(0).is_none() {
            (self.c(1).cloned(), None)
        } else {
            (self.c(0).cloned(), self.c(1).cloned())
        };
        if a.is_none() {
            self.c_set_raw(2, None);
            return Ok(());
        }
        if self.s.offers.is_empty() {
            return Ok(());
        }
        let hint = self.s.trade_hint;
        let mut o = self.recipe_for(a.as_ref(), b.as_ref(), hint)?;
        if o.is_none_or(|i| self.s.offers[i].uses >= self.s.offers[i].max_uses) {
            self.s.trade_active = o.map(Active::Listed);
            o = self.recipe_for(b.as_ref(), a.as_ref(), hint)?;
        }
        match o {
            Some(i) if self.s.offers[i].uses < self.s.offers[i].max_uses => {
                self.s.trade_active = Some(Active::Listed(i));
                let mut r = self.s.offers[i].result.clone();
                if let Some(st) = &mut r {
                    // MerchantContainer.setItem: limitSize
                    let max = 99.min(max_size(mv, st));
                    if st.count > max {
                        st.count = max;
                    }
                }
                self.c_set_raw(2, r);
            }
            _ => self.c_set_raw(2, None),
        }
        Ok(())
    }

    /// `MerchantOffers.getRecipeFor(a, b, hint)`.
    pub(super) fn recipe_for(
        &self,
        a: Option<&Stack>,
        b: Option<&Stack>,
        hint: i32,
    ) -> R<Option<usize>> {
        let n = self.s.offers.len();
        if hint > 0 && (hint as usize) < n {
            let i = hint as usize;
            return Ok(self.satisfied(&self.s.offers[i], a, b)?.then_some(i));
        }
        for (i, o) in self.s.offers.iter().enumerate() {
            if self.satisfied(o, a, b)? {
                return Ok(Some(i));
            }
        }
        Ok(None)
    }

    /// `MerchantContainer.getActiveOffer()`.
    pub(super) fn active_offer(&self) -> Option<&Offer> {
        self.s.trade_active.as_ref()?.get(&self.s.offers)
    }

    /// `MerchantOffer.satisfiedBy`.
    pub(super) fn satisfied(&self, o: &Offer, a: Option<&Stack>, b: Option<&Stack>) -> R<bool> {
        let mv = self.mv;
        let Some(a) = a else { return Ok(false) };
        if !cost_test(mv, &o.cost_a, a)? || a.count < modified_cost(mv, o)? {
            return Ok(false);
        }
        match &o.cost_b {
            None => Ok(b.is_none()),
            Some(cb) => match b {
                None => Ok(false),
                Some(b) => Ok(cost_test(mv, cb, b)? && b.count >= cb.count),
            },
        }
    }

    /// `MerchantResultSlot.onTake`.
    pub(super) fn trade_take(&mut self) -> R<()> {
        let Some(o) = self.active_offer() else {
            return Ok(());
        };
        let mut a = self.c(0).cloned();
        let mut b = self.c(1).cloned();
        let took = if self.offer_take(o, &mut a, &mut b)? {
            true
        } else {
            self.offer_take(o, &mut b, &mut a)?
        };
        if took {
            // ClientSideMerchant.notifyTrade (a use of a replaced offer shows nowhere: setting
            // the payment slots below forgets it)
            if let Some(Active::Listed(i)) = self.s.trade_active {
                self.s.offers[i].uses = self.s.offers[i].uses.wrapping_add(1);
                if let Some(p) = self.s.offers_pub.get_mut(i) {
                    p.uses = p.uses.wrapping_add(1);
                }
            }
            self.c_set(0, a)?;
            self.c_set(1, b)?;
        }
        Ok(())
    }

    pub(super) fn offer_take(
        &self,
        o: &Offer,
        a: &mut Option<Stack>,
        b: &mut Option<Stack>,
    ) -> R<bool> {
        let mv = self.mv;
        if !self.satisfied(o, a.as_ref(), b.as_ref())? {
            return Ok(false);
        }
        let ca = modified_cost(mv, o)?;
        let _ = split(a, ca);
        if let Some(cb) = &o.cost_b {
            let _ = split(b, cb.count);
        }
        Ok(true)
    }

    /// The villager screen picking trade `idx` (`setSelectionHint`, `tryMoveItems`).
    pub(crate) fn select_trade(&mut self, idx: i32) -> R<()> {
        self.s.trade_hint = idx;
        self.trade_update()?;
        if idx < 0 || idx as usize >= self.s.offers.len() {
            return Ok(());
        }
        for k in 0..2 {
            if self.c(k).is_some() {
                if !self.move_to(k, 3, 39, true)? {
                    return Ok(());
                }
                let left = self.c(k).cloned();
                self.c_set(k, left)?;
            }
        }
        if self.c(0).is_none() && self.c(1).is_none() {
            let o = self.s.offers[idx as usize].clone();
            self.move_to_payment(0, &o.cost_a)?;
            if let Some(cb) = &o.cost_b {
                self.move_to_payment(1, cb)?;
            }
        }
        Ok(())
    }

    /// `MerchantMenu.moveFromInventoryToPaymentSlot`.
    pub(super) fn move_to_payment(&mut self, k: usize, cost: &Cost) -> R<()> {
        let mv = self.mv;
        for i in 3..39 {
            let Some(inv) = self.get(i).cloned() else {
                continue;
            };
            if !cost_test(mv, cost, &inv)? {
                continue;
            }
            let cur = self.c(k).cloned();
            if cur.as_ref().is_none_or(|c| same(&inv, c)) {
                let max = max_size(mv, &inv);
                let have = cur.as_ref().map_or(0, |c| c.count);
                let mv = (max - have).min(inv.count);
                let pay = inv.with_count(have + mv);
                if let Some(x) = self.slot_mut(i) {
                    x.count -= mv;
                    if x.count <= 0 {
                        *self.slot_mut(i) = None;
                    }
                }
                self.c_set(k, norm(pay.clone()))?;
                if pay.count >= max {
                    break;
                }
            }
        }
        Ok(())
    }

    /// Crafting `ResultSlot.onTake`: one of each ingredient of the positioned input is used up
    /// and the items' crafting remainders replace them (the client has no recipes: vanilla's
    /// `defaultCraftingReminder`).
    pub(super) fn craft_take(&mut self, i: usize) -> R<()> {
        let mv = self.mv;
        let (grid, width): (Vec<Loc>, usize) = match self.loc(i) {
            Loc::CraftResult => ((0..4).map(Loc::Craft).collect(), 2),
            _ => ((1..10).map(Loc::Container).collect(), 3),
        };
        let filled = |m: &Model, k: usize| m.at(grid[k]).is_some();
        let (mut x0, mut y0, mut x1, mut y1) = (width, width, 0, 0);
        let mut any = false;
        for k in 0..grid.len() {
            if filled(self.m, k) {
                let (x, y) = (k % width, k / width);
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
                any = true;
            }
        }
        if !any {
            return Ok(());
        }
        let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
        let remainders: Vec<Option<Stack>> = (0..w * h)
            .map(|k| {
                let slot = x0 + k % w + (y0 + k / w) * width;
                self.m
                    .at(grid[slot])
                    .as_ref()
                    .and_then(|s| v::crafting_remainder(mv, s.id))
            })
            .collect();
        for y in 0..h {
            for x in 0..w {
                let slot = x + x0 + (y + y0) * width;
                let l = grid[slot];
                if self.m.at(l).is_some() {
                    let _ = split(self.m.at_mut(l), 1);
                }
                let Some(mut rep) = remainders[x + y * w].clone() else {
                    continue;
                };
                match self.m.at(l).clone() {
                    None => *self.m.at_mut(l) = Some(rep),
                    Some(cur) if same(&cur, &rep) => {
                        rep.count += cur.count;
                        *self.m.at_mut(l) = Some(rep);
                    }
                    Some(_) => {
                        let mut r = Some(rep);
                        if !self.inv_add(&mut r)? {
                            self.drop_stack(r.as_ref());
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// `player.drop(stack, …)` on the client: nothing but the arm swing (when not empty).
    pub(super) fn drop_stack(&mut self, s: Option<&Stack>) {
        if s.is_some() {
            self.swings = self.swings.saturating_add(1);
        }
    }

    // ---------------------------------------------------------- player Inventory.add

    /// `Inventory.add(stack)` (`slot = -1`): what does not fit stays in `st`.
    pub(super) fn inv_add(&mut self, st: &mut Option<Stack>) -> R<bool> {
        let mv = self.mv;
        let Some(s) = st.as_ref() else {
            return Ok(false);
        };
        if is_damaged(mv, s) {
            if let Some(k) = (0..36).find(|&k| self.m.player[k].is_none()) {
                self.m.player[k] = st.take();
                return Ok(true);
            }
            if self.w.creative {
                *st = None;
                return Ok(true);
            }
            return Ok(false);
        }
        let mut last;
        loop {
            last = st.as_ref().map_or(0, |s| s.count);
            let left = self.add_resource(st);
            if let Some(s) = st.as_mut() {
                s.count = left;
            }
            if left <= 0 {
                *st = None;
            }
            if !(st.is_some() && left < last) {
                break;
            }
        }
        let now = st.as_ref().map_or(0, |s| s.count);
        if now == last && self.w.creative {
            *st = None;
            return Ok(true);
        }
        Ok(now < last)
    }

    pub(super) fn has_room(&self, k: usize, s: &Stack) -> bool {
        let mv = self.mv;
        self.m.player[k]
            .as_ref()
            .is_some_and(|t| same(t, s) && stackable(mv, t) && t.count < 99.min(max_size(mv, t)))
    }

    /// `addResource(stack)`: one round; returns the count left.
    pub(super) fn add_resource(&mut self, st: &Option<Stack>) -> i32 {
        let mv = self.mv;
        let Some(s) = st else { return 0 };
        let sel = usize::from(self.m.selected.min(8));
        let slot = if self.has_room(sel, s) {
            Some(sel)
        } else if self.has_room(40, s) {
            Some(40)
        } else {
            (0..36).find(|&k| self.has_room(k, s))
        }
        .or_else(|| (0..36).find(|&k| self.m.player[k].is_none()));
        let Some(k) = slot else { return s.count };
        let count = s.count;
        // an empty slot gets a zero-count copy first, whose components are EMPTY's: max 1
        let (cur, max) = match &self.m.player[k] {
            None => (0, 1),
            Some(t) => (t.count, 99.min(max_size(mv, t))),
        };
        let add = count.min(max - cur);
        if add <= 0 {
            return count;
        }
        match &mut self.m.player[k] {
            Some(t) => t.count += add,
            None => self.m.player[k] = Some(s.with_count(add)),
        }
        count - add
    }
}
