//! The 26.1 `AbstractContainerMenu.doClick`: every `ContainerInput` (pickup, swap, throw,
//! pickup-all, clone) and the quick-craft drags.

use super::*;

impl Sim26<'_> {
    // ---------------------------------------------------------- doClick

    /// `AbstractContainerMenu.doClick(slot, button, input)`.
    pub(crate) fn click(&mut self, slot: i16, button: i8, mode: u8) -> R<()> {
        let mv = self.mv;
        let carried_empty = self.m.cursor.is_none();
        if mode == 5 {
            return self.quick_craft(slot, button);
        }
        if self.s.drag.status != 0 {
            self.s.drag.reset();
            return Ok(());
        }
        let idx = usize::try_from(slot).ok().filter(|&i| i < self.len());
        match mode {
            0 | 1 if button == 0 || button == 1 => {
                if slot == OUTSIDE {
                    if let Some(c) = self.m.cursor.clone() {
                        if button == 0 {
                            self.drop_stack(Some(&c));
                            self.m.cursor = None;
                        } else {
                            let one = split(&mut self.m.cursor, 1);
                            self.drop_stack(one.as_ref());
                        }
                    }
                    return Ok(());
                }
                let Some(i) = idx else { return Ok(()) };
                if mode == 1 {
                    if !self.may_pickup(i)? {
                        return Ok(());
                    }
                    let mut clicked = self.quick_move(i)?;
                    let mut guard = 0;
                    while let Some(cl) = &clicked {
                        if self.get(i).is_none_or(|s| s.id != cl.id) {
                            break;
                        }
                        guard += 1;
                        if guard > 4096 {
                            return Err(Unpredictable);
                        }
                        clicked = self.quick_move(i)?;
                    }
                    Ok(())
                } else {
                    self.pickup(i, button == 0)
                }
            }
            2 if (0..9).contains(&button) || button == 40 => {
                let Some(i) = idx else { return Ok(()) };
                self.swap(i, button as usize)
            }
            3 if self.w.creative && carried_empty => {
                let Some(i) = idx else { return Ok(()) };
                if let Some(s) = self.get(i).cloned() {
                    let max = max_size(mv, &s);
                    self.m.cursor = norm(s.with_count(max));
                }
                Ok(())
            }
            4 if carried_empty => {
                let Some(i) = idx else { return Ok(()) };
                if !self.w.can_drop {
                    return Ok(());
                }
                let amount = if button == 0 {
                    1
                } else {
                    self.get(i).map_or(0, |s| s.count)
                };
                let mut st = self.safe_take(i, amount, i32::MAX)?;
                self.drop_stack(st.as_ref());
                if button == 1 {
                    let mut guard = 0;
                    while let Some(t) = &st {
                        if self.get(i).is_none_or(|s| s.id != t.id) {
                            break;
                        }
                        guard += 1;
                        if guard > 4096 {
                            return Err(Unpredictable);
                        }
                        st = self.safe_take(i, amount, i32::MAX)?;
                        self.drop_stack(st.as_ref());
                    }
                }
                Ok(())
            }
            6 => {
                let Some(i) = idx else { return Ok(()) };
                self.pickup_all(i, button)
            }
            _ => Ok(()),
        }
    }

    pub(super) fn pickup(&mut self, i: usize, primary: bool) -> R<()> {
        let mv = self.mv;
        if !self.click_override(i, primary)? {
            let clicked = self.get(i).cloned();
            let carried = self.m.cursor.clone();
            match (clicked, carried) {
                (None, None) => {}
                (None, Some(_)) => {
                    let amount = if primary {
                        self.m.cursor.as_ref().map_or(0, |c| c.count)
                    } else {
                        1
                    };
                    let mut cur = self.m.cursor.take();
                    self.safe_insert(i, &mut cur, amount)?;
                    self.m.cursor = cur;
                }
                (Some(cl), carried) => {
                    if self.may_pickup(i)? {
                        match carried {
                            None => {
                                let amount = if primary {
                                    cl.count
                                } else {
                                    (cl.count + 1) / 2
                                };
                                if let Some(t) = self.try_remove(i, amount, i32::MAX)? {
                                    self.m.cursor = Some(t.clone());
                                    self.on_take(i, Some(&t))?;
                                }
                            }
                            Some(ca) => {
                                if self.may_place(i, &ca)? {
                                    if same(&cl, &ca) {
                                        let amount = if primary { ca.count } else { 1 };
                                        let mut cur = self.m.cursor.take();
                                        self.safe_insert(i, &mut cur, amount)?;
                                        self.m.cursor = cur;
                                    } else if ca.count <= self.max_for(i, &ca) {
                                        self.m.cursor = Some(cl);
                                        self.set(i, Some(ca))?;
                                    }
                                } else if same(&cl, &ca) {
                                    let room = max_size(mv, &ca) - ca.count;
                                    if let Some(t) = self.try_remove(i, cl.count, room)? {
                                        if let Some(c) = &mut self.m.cursor {
                                            c.count += t.count;
                                        }
                                        self.on_take(i, Some(&t))?;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        self.changed(i)
    }

    /// `tryItemClickBehaviourOverride`: bundles.
    pub(super) fn click_override(&mut self, i: usize, primary: bool) -> R<bool> {
        let mv = self.mv;
        // the carried stack stacked on the slot (BundleItem.overrideStackedOnOther)
        if let Some(carried) = self.m.cursor.clone()
            && is_bundle(mv, &carried)
            && let Some(mut b) = Bundle::of(mv, &carried)?
        {
            let other = self.get(i).cloned();
            if primary && other.is_some() {
                let other = other.unwrap_or_else(|| carried.clone());
                if fact(mv, other.id, v::FITS_CONTAINER) {
                    let max = b.max_to_add(weight(mv, &other, 0)?)?;
                    let mut taken = self.safe_take(i, other.count, max)?;
                    b.try_insert(&mut taken)?;
                }
                if let Some(c) = &mut self.m.cursor {
                    b.store(c);
                }
                self.menu_changed()?;
                return Ok(true);
            }
            if !primary && other.is_none() {
                if let Some(one) = b.remove_one()? {
                    let mut one = Some(one);
                    self.safe_insert(i, &mut one, i32::MAX)?;
                    if one.as_ref().is_some_and(|s| s.count > 0) {
                        b.try_insert(&mut one)?;
                    }
                }
                if let Some(c) = &mut self.m.cursor {
                    b.store(c);
                }
                self.menu_changed()?;
                return Ok(true);
            }
        }
        // a bundle in the slot (BundleItem.overrideOtherStackedOnMe)
        let Some(clicked) = self.get(i).cloned() else {
            return Ok(false);
        };
        if !is_bundle(mv, &clicked) || (primary && self.m.cursor.is_none()) {
            return Ok(false);
        }
        let Some(mut b) = Bundle::of(mv, &clicked)? else {
            return Ok(false);
        };
        if primary && self.m.cursor.is_some() {
            if self.allow_modification(i)? {
                let mut cur = self.m.cursor.take();
                b.try_insert(&mut cur)?;
                self.m.cursor = cur;
            }
            if let Some(s) = self.slot_mut(i) {
                b.store(s);
            }
            self.menu_changed()?;
            return Ok(true);
        }
        if !primary && self.m.cursor.is_none() {
            if self.allow_modification(i)?
                && let Some(one) = b.remove_one()?
            {
                self.m.cursor = Some(one);
            }
            if let Some(s) = self.slot_mut(i) {
                b.store(s);
            }
            self.menu_changed()?;
            return Ok(true);
        }
        Ok(false)
    }

    pub(super) fn swap(&mut self, i: usize, k: usize) -> R<()> {
        let source = self.m.player[k].clone();
        let target = self.get(i).cloned();
        let alias = self.loc(i) == Loc::Player(k);
        match (source, target) {
            (None, None) => {}
            (None, Some(t)) => {
                if self.may_pickup(i)? {
                    self.m.player[k] = Some(t.clone());
                    self.set(i, None)?;
                    self.on_take(i, Some(&t))?;
                }
            }
            (Some(mut s), None) => {
                if self.may_place(i, &s)? {
                    let max = self.max_for(i, &s);
                    if s.count > max {
                        let part = s.with_count(max);
                        s.count -= max;
                        self.m.player[k] = Some(s);
                        self.set(i, Some(part))?;
                    } else {
                        self.m.player[k] = None;
                        self.set(i, Some(s))?;
                    }
                }
            }
            (Some(mut s), Some(t)) => {
                if self.may_pickup(i)? && self.may_place(i, &s)? {
                    let max = self.max_for(i, &s);
                    if s.count > max {
                        let part = s.with_count(max);
                        s.count -= max;
                        if alias {
                            // source and target are one object: the slot gets the split part,
                            // the rest (the object) goes into the inventory
                            self.set(i, Some(part))?;
                            self.on_take(i, Some(&s))?;
                            let mut rest = Some(s);
                            if !self.inv_add(&mut rest)? {
                                self.drop_stack(rest.as_ref());
                            }
                        } else {
                            self.m.player[k] = Some(s);
                            self.set(i, Some(part))?;
                            self.on_take(i, Some(&t))?;
                            let mut t = Some(t);
                            if !self.inv_add(&mut t)? {
                                self.drop_stack(t.as_ref());
                            }
                        }
                    } else {
                        self.m.player[k] = Some(t.clone());
                        self.set(i, Some(s))?;
                        self.on_take(i, Some(&t))?;
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn pickup_all(&mut self, i: usize, button: i8) -> R<()> {
        let mv = self.mv;
        if self.m.cursor.is_none() {
            return Ok(());
        }
        if self.get(i).is_some() && self.may_pickup(i)? {
            return Ok(());
        }
        let len = self.len();
        for pass in 0..2 {
            let order: Vec<usize> = if button == 0 {
                (0..len).collect()
            } else {
                (0..len).rev().collect()
            };
            for x in order {
                let Some(c) = self.m.cursor.clone() else {
                    break;
                };
                if c.count >= max_size(mv, &c) {
                    break;
                }
                let Some(t) = self.get(x).cloned() else {
                    continue;
                };
                if !(same(&t, &c) && t.count <= max_size(mv, &c)) {
                    continue;
                }
                if !self.may_pickup(x)? || !self.pick_all_ok(x) {
                    continue;
                }
                if pass != 0 || t.count != max_size(mv, &t) {
                    let room = max_size(mv, &c) - c.count;
                    if let Some(r) = self.safe_take(x, t.count, room)?
                        && let Some(cur) = &mut self.m.cursor
                    {
                        cur.count += r.count;
                    }
                }
            }
        }
        Ok(())
    }

    /// `canTakeItemForPickAll`.
    pub(super) fn pick_all_ok(&self, x: usize) -> bool {
        match self.kind {
            Kind::Merchant => false,
            Kind::Player | Kind::Crafting => self.ty(x) != Ty::Result,
            Kind::Smithing => self.ty(x) != Ty::CombinerResult,
            Kind::Stonecutter => self.ty(x) != Ty::CutterResult,
            Kind::Cartography => self.ty(x) != Ty::MapResult,
            _ => true,
        }
    }

    // ---------------------------------------------------------- QUICK_CRAFT

    pub(super) fn quick_craft(&mut self, slot: i16, button: i8) -> R<()> {
        let mv = self.mv;
        let b = button as u8;
        let expected = self.s.drag.status;
        let status = b & 3;
        self.s.drag.status = status;
        if (expected != 1 || status != 2) && expected != status {
            self.s.drag.reset();
            return Ok(());
        }
        if self.m.cursor.is_none() {
            self.s.drag.reset();
            return Ok(());
        }
        match status {
            0 => {
                let ty = (b >> 2) & 3;
                self.s.drag.ty = ty;
                if ty == 0 || ty == 1 || (ty == 2 && self.w.creative) {
                    self.s.drag.status = 1;
                    self.s.drag.slots.clear();
                } else {
                    self.s.drag.reset();
                }
                Ok(())
            }
            1 => {
                let Some(i) = usize::try_from(slot).ok().filter(|&i| i < self.len()) else {
                    // the real client fails here (index out of range); the GUI never sends it
                    return Err(Unpredictable);
                };
                let Some(c) = self.m.cursor.clone() else {
                    return Ok(());
                };
                let n = self.s.drag.slots.len();
                if self.quick_replace(i, &c)
                    && self.may_place(i, &c)?
                    && (self.s.drag.ty == 2 || c.count > n as i32)
                    && !self.s.drag.slots.contains(&(i as u16))
                {
                    self.s.drag.slots.push(i as u16);
                }
                Ok(())
            }
            2 => {
                let slots = std::mem::take(&mut self.s.drag.slots);
                let ty = self.s.drag.ty;
                if !slots.is_empty() {
                    if slots.len() == 1 {
                        let i = slots[0];
                        self.s.drag.reset();
                        return self.click(i as i16, ty as i8, 0);
                    }
                    let Some(source) = self.m.cursor.clone() else {
                        self.s.drag.reset();
                        return Ok(());
                    };
                    let mut remaining = source.count;
                    for &i in &slots {
                        let i = usize::from(i);
                        let Some(c) = self.m.cursor.clone() else {
                            break;
                        };
                        if self.quick_replace(i, &c)
                            && self.may_place(i, &c)?
                            && (ty == 2 || c.count >= slots.len() as i32)
                        {
                            let carry = self.get(i).map_or(0, |s| s.count);
                            let max = max_size(mv, &source).min(self.max_for(i, &source));
                            let place = match ty {
                                0 => source.count / slots.len() as i32,
                                1 => 1,
                                2 => max_size(mv, &source),
                                _ => source.count,
                            };
                            let new = (place + carry).min(max);
                            remaining -= new - carry;
                            self.set(i, norm(source.with_count(new)))?;
                        }
                    }
                    self.m.cursor = norm(source.with_count(remaining));
                }
                self.s.drag.reset();
                Ok(())
            }
            _ => {
                self.s.drag.reset();
                Ok(())
            }
        }
    }

    /// `canItemQuickReplace(slot, stack, true)`.
    pub(super) fn quick_replace(&self, i: usize, s: &Stack) -> bool {
        let mv = self.mv;
        match self.get(i) {
            None => true,
            Some(t) => same(s, t) && t.count <= max_size(mv, s),
        }
    }
}
