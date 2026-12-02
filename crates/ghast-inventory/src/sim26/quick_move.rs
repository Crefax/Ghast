//! The 26.1 `quickMoveStack` of every menu (shift-click) and `moveItemStackTo`.

use super::*;

impl Sim26<'_> {
    // ---------------------------------------------------------- quickMoveStack

    /// `moveItemStackTo(slot i's own stack, start, end, backwards)`; the source stack is
    /// changed in place (it is the slot's object in vanilla).
    pub(super) fn move_to(&mut self, src: usize, start: usize, end: usize, back: bool) -> R<bool> {
        let mv = self.mv;
        let order: Vec<usize> = if back {
            (start..end).rev().collect()
        } else {
            (start..end).collect()
        };
        let mut moved = false;
        let src_loc = self.loc(src);
        let Some(st) = self.m.at(src_loc).clone() else {
            return Ok(false);
        };
        if stackable(mv, &st) {
            for &d in &order {
                let Some(st) = self.m.at(src_loc).clone() else {
                    break;
                };
                let Some(t) = self.get(d).cloned() else {
                    continue;
                };
                if !same(&st, &t) {
                    continue;
                }
                let total = t.count + st.count;
                let max = self.max_for(d, &t);
                if total <= max {
                    *self.m.at_mut(src_loc) = None;
                    if let Some(x) = self.slot_mut(d) {
                        x.count = total;
                    }
                    self.changed(d)?;
                    moved = true;
                } else if t.count < max {
                    if let Some(x) = self.m.at_mut(src_loc) {
                        x.count -= max - t.count;
                    }
                    if let Some(x) = self.slot_mut(d) {
                        x.count = max;
                    }
                    self.changed(d)?;
                    moved = true;
                }
            }
        }
        if let Some(st) = self.m.at(src_loc).clone() {
            for &d in &order {
                if self.get(d).is_some() || !self.may_place(d, &st)? {
                    continue;
                }
                let max = self.max_for(d, &st);
                let part = split(self.m.at_mut(src_loc), st.count.min(max));
                self.set(d, part)?;
                self.changed(d)?;
                moved = true;
                break;
            }
        }
        Ok(moved)
    }

    /// The menu's `quickMoveStack(slot)`: returns the clicked copy (or `None` = EMPTY).
    pub(super) fn quick_move(&mut self, i: usize) -> R<Option<Stack>> {
        let mv = self.mv;
        let Some(clicked) = self.get(i).cloned() else {
            return Ok(None);
        };
        let src = self.loc(i);
        let mut drop_rest = false;
        let ok = match self.kind {
            Kind::Player => {
                let (e, _) = equip(mv, &clicked)?;
                if i == 0 {
                    drop_rest = true;
                    self.move_to(i, 9, 45, true)?
                } else if (1..9).contains(&i) {
                    self.move_to(i, 9, 45, false)?
                } else if let Some(a) = e.armor_index()
                    && self.get(5 + usize::from(a)).is_none()
                {
                    let p = 5 + usize::from(a);
                    self.move_to(i, p, p + 1, false)?
                } else if e == Equip::Offhand && self.get(45).is_none() {
                    self.move_to(i, 45, 46, false)?
                } else if (9..36).contains(&i) {
                    self.move_to(i, 36, 45, false)?
                } else if (36..45).contains(&i) {
                    self.move_to(i, 9, 36, false)?
                } else {
                    self.move_to(i, 9, 45, false)?
                }
            }
            Kind::Chest(_) | Kind::Hopper | Kind::Shulker => {
                let n = self.kind.head();
                if i < n {
                    self.move_to(i, n, n + 36, true)?
                } else {
                    self.move_to(i, 0, n, false)?
                }
            }
            Kind::Dispenser => {
                if i < 9 {
                    self.move_to(i, 9, 45, true)?
                } else {
                    self.move_to(i, 0, 9, false)?
                }
            }
            Kind::Crafter => {
                if i < 9 {
                    self.move_to(i, 9, 45, true)?
                } else {
                    self.move_to(i, 0, 9, false)?
                }
            }
            Kind::Crafting => {
                if i == 0 {
                    drop_rest = true;
                    self.move_to(i, 10, 46, true)?
                } else if (10..46).contains(&i) {
                    self.move_to(i, 1, 10, false)?
                        || if i < 37 {
                            self.move_to(i, 37, 46, false)?
                        } else {
                            self.move_to(i, 10, 37, false)?
                        }
                } else {
                    self.move_to(i, 10, 46, false)?
                }
            }
            Kind::Furnace(o) => {
                if i == 2 {
                    self.move_to(i, 3, 39, true)?
                } else if i != 1 && i != 0 {
                    let set = match o {
                        Oven::Furnace => &self.w.furnace_input,
                        Oven::Blast => &self.w.blast_input,
                        Oven::Smoker => &self.w.smoker_input,
                    };
                    if has(set, clicked.id) {
                        self.move_to(i, 0, 1, false)?
                    } else if self.fuel(&clicked) {
                        self.move_to(i, 1, 2, false)?
                    } else if (3..30).contains(&i) {
                        self.move_to(i, 30, 39, false)?
                    } else if (30..39).contains(&i) {
                        self.move_to(i, 3, 30, false)?
                    } else {
                        true
                    }
                } else {
                    self.move_to(i, 3, 39, false)?
                }
            }
            Kind::Brewing => {
                if i > 4 {
                    if self.brew_fuel(&clicked) {
                        if self.move_to(i, 4, 5, false)? {
                            false
                        } else if self.brew_ingredient(&clicked) {
                            // `ingredientSlot.mayPlace(stack) && !moveItemStackTo(3, 4)`: EMPTY
                            self.move_to(i, 3, 4, false)?
                        } else {
                            true
                        }
                    } else if self.brew_ingredient(&clicked) {
                        self.move_to(i, 3, 4, false)?
                    } else if self.potion_input(&clicked) {
                        self.move_to(i, 0, 3, false)?
                    } else if (5..32).contains(&i) {
                        self.move_to(i, 32, 41, false)?
                    } else if (32..41).contains(&i) {
                        self.move_to(i, 5, 32, false)?
                    } else {
                        self.move_to(i, 5, 41, false)?
                    }
                } else {
                    self.move_to(i, 5, 41, true)?
                }
            }
            Kind::Enchanting => {
                if i == 0 || i == 1 {
                    self.move_to(i, 2, 38, true)?
                } else if is_item(mv, &clicked, "lapis_lazuli") {
                    self.move_to(i, 1, 2, true)?
                } else {
                    if self.get(0).is_some() || !self.may_place(0, &clicked)? {
                        return Ok(None);
                    }
                    let one = split(self.m.at_mut(src), 1);
                    self.set(0, one)?;
                    true
                }
            }
            Kind::Beacon => {
                if i == 0 {
                    self.move_to(i, 1, 37, true)?
                } else if self.get(0).is_none()
                    && self.may_place(0, &clicked)?
                    && clicked.count == 1
                {
                    self.move_to(i, 0, 1, false)?
                } else if (1..28).contains(&i) {
                    self.move_to(i, 28, 37, false)?
                } else if (28..37).contains(&i) {
                    self.move_to(i, 1, 28, false)?
                } else {
                    self.move_to(i, 1, 37, false)?
                }
            }
            Kind::Anvil | Kind::Smithing => {
                let r = if self.kind == Kind::Anvil { 2 } else { 3 };
                let (inv, inv_end, use_end) = (r + 1, r + 28, r + 37);
                if i == r {
                    self.move_to(i, inv, use_end, true)?
                } else if i < r {
                    self.move_to(i, inv, use_end, false)?
                } else if self.combiner_accepts(&clicked) && (inv..use_end).contains(&i) {
                    self.move_to(i, 0, r, false)?
                } else if (inv..inv_end).contains(&i) {
                    self.move_to(i, inv_end, use_end, false)?
                } else if (inv_end..use_end).contains(&i) {
                    self.move_to(i, inv, inv_end, false)?
                } else {
                    true
                }
            }
            Kind::Grindstone => {
                if i == 2 {
                    self.move_to(i, 3, 39, true)?
                } else if i != 0 && i != 1 {
                    if self.c(0).is_some() && self.c(1).is_some() {
                        if (3..30).contains(&i) {
                            self.move_to(i, 30, 39, false)?
                        } else if (30..39).contains(&i) {
                            self.move_to(i, 3, 30, false)?
                        } else {
                            true
                        }
                    } else {
                        self.move_to(i, 0, 2, false)?
                    }
                } else {
                    self.move_to(i, 3, 39, false)?
                }
            }
            Kind::Stonecutter => {
                if i == 1 {
                    drop_rest = true;
                    self.move_to(i, 2, 38, true)?
                } else if i == 0 {
                    self.move_to(i, 2, 38, false)?
                } else if self.cutter_accepts(clicked.id)? {
                    self.move_to(i, 0, 1, false)?
                } else if (2..29).contains(&i) {
                    self.move_to(i, 29, 38, false)?
                } else if (29..38).contains(&i) {
                    self.move_to(i, 2, 29, false)?
                } else {
                    true
                }
            }
            Kind::Loom => {
                if i == 3 {
                    self.move_to(i, 4, 40, true)?
                } else if i > 3 {
                    if fact(mv, clicked.id, v::BANNER) {
                        self.move_to(i, 0, 1, false)?
                    } else if loom_dye(mv, &clicked) {
                        self.move_to(i, 1, 2, false)?
                    } else if loom_pattern(mv, &clicked) {
                        self.move_to(i, 2, 3, false)?
                    } else if (4..31).contains(&i) {
                        self.move_to(i, 31, 40, false)?
                    } else if (31..40).contains(&i) {
                        self.move_to(i, 4, 31, false)?
                    } else {
                        true
                    }
                } else {
                    self.move_to(i, 4, 40, false)?
                }
            }
            Kind::Cartography => {
                if i == 2 {
                    self.move_to(i, 3, 39, true)?
                } else if i != 1 && i != 0 {
                    if has_component(mv, &clicked, c::MAP_ID, false) {
                        self.move_to(i, 0, 1, false)?
                    } else if !is_item(mv, &clicked, "paper")
                        && !is_item(mv, &clicked, "map")
                        && !is_item(mv, &clicked, "glass_pane")
                    {
                        if (3..30).contains(&i) {
                            self.move_to(i, 30, 39, false)?
                        } else if (30..39).contains(&i) {
                            self.move_to(i, 3, 30, false)?
                        } else {
                            true
                        }
                    } else {
                        self.move_to(i, 1, 2, false)?
                    }
                } else {
                    self.move_to(i, 3, 39, false)?
                }
            }
            Kind::Merchant => {
                if i == 2 {
                    self.move_to(i, 3, 39, true)?
                } else if i != 0 && i != 1 {
                    if (3..30).contains(&i) {
                        self.move_to(i, 30, 39, false)?
                    } else if (30..39).contains(&i) {
                        self.move_to(i, 3, 30, false)?
                    } else {
                        true
                    }
                } else {
                    self.move_to(i, 3, 39, false)?
                }
            }
            Kind::Lectern => return Ok(None),
            Kind::Mount(cols) => {
                let pcs = 2 + usize::from(cols) * 3;
                let len = self.len();
                let moved = if i < pcs {
                    self.move_to(i, pcs, len, true)?
                } else if self.may_place(1, &clicked)? && self.get(1).is_none() {
                    self.move_to(i, 1, 2, false)?
                } else if self.may_place(0, &clicked)? && self.get(0).is_none() {
                    self.move_to(i, 0, 1, false)?
                } else if cols == 0 || !self.move_to(i, 2, pcs, false)? {
                    let (pce, phe) = (pcs + 27, pcs + 36);
                    if (pce..phe).contains(&i) {
                        let _ = self.move_to(i, pcs, pce, false)?;
                    } else if (pcs..pce).contains(&i) {
                        let _ = self.move_to(i, pce, phe, false)?;
                    }
                    return Ok(None);
                } else {
                    true
                };
                if !moved {
                    return Ok(None);
                }
                // no unchanged-count check, no onTake
                if self.m.at(src).is_none() {
                    self.set(i, None)?;
                } else {
                    self.changed(i)?;
                }
                return Ok(Some(clicked));
            }
        };
        if !ok {
            return Ok(None);
        }
        // the slot's stack after the moves (vanilla: the same object, maybe emptied)
        let left = self.m.at(src).clone();
        let left_count = left.as_ref().map_or(0, |s| s.count);
        if left.is_none() {
            self.set(i, None)?;
        } else {
            self.changed(i)?;
        }
        if left_count == clicked.count {
            return Ok(None);
        }
        let arg = if self.kind == Kind::Brewing {
            Some(clicked.clone())
        } else {
            left.clone()
        };
        self.on_take(i, arg.as_ref())?;
        if drop_rest {
            self.drop_stack(left.as_ref());
        }
        Ok(Some(clicked))
    }

    /// `ItemCombinerMenu.canMoveIntoInputSlots` (smithing checks its property sets).
    pub(super) fn combiner_accepts(&self, s: &Stack) -> bool {
        match self.kind {
            Kind::Smithing => {
                (has(&self.w.smithing_template, s.id) && self.c(0).is_none())
                    || (has(&self.w.smithing_base, s.id) && self.c(1).is_none())
                    || (has(&self.w.smithing_addition, s.id) && self.c(2).is_none())
            }
            _ => true,
        }
    }

    /// `stonecutterRecipes().acceptsInput(stack)`.
    pub(super) fn cutter_accepts(&self, id: i32) -> R<bool> {
        match &self.w.cutter_inputs {
            Some(set) => Ok(has(set, id)),
            None => Err(Unpredictable),
        }
    }
}
