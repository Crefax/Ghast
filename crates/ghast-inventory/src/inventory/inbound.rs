//! The server's inventory packets: held slot, open / close window, window items, set slot
//! (legacy and 26.x), cursor, player inventory, recipes, window properties and confirms.

use super::*;

impl Inventory {
    // ------------------------------------------------------------------ inbound

    /// `held_item_slot` from the server.
    pub fn on_held_slot(&mut self, slot: i8) {
        if (0..9).contains(&slot) {
            self.m.selected = slot as u8;
            self.m.player.touch();
        }
    }

    /// `open_window`: the server opened a window of this kind (`None`: a type the vanilla
    /// client has no screen for; ignored). Any open screen is closed client-side first.
    pub fn on_open_window(&mut self, id: i32, kind: Option<WindowKind>, title: ByteString) {
        let Some(kind) = kind else { return };
        // The same window opened again (plugins change its title that way) is still the one the
        // server reads clicks of.
        if self.pending.is_none_or(|p| p.window_id != id) {
            self.end_unread_click();
        }
        if self.open_id() != id {
            self.cursor_owed = true;
        }
        // action numbers start over
        self.given_up = None;
        if self.screen != ScreenState::None {
            self.close_screen();
        }
        // 26.x: the new menu carries nothing; window 0 keeps its stack until this one is closed
        #[cfg(modern)]
        if self.version.is_modern() {
            self.cursor_player = self.m.cursor.take();
            self.events.cursor_changed |= self.cursor_player.is_some();
        }
        let n = kind.container_len(self.version);
        self.m.container = vec![None; n];
        self.m.merchant = (kind == WindowKind::Merchant
            && crate::menus::modelled(self.version, kind))
        .then(Box::default);
        self.m.mount = None;
        self.m.furnace = 0;
        self.m.station = crate::station::Station::of(self.version, kind).map(Box::new);
        self.m.container_result_known = true;
        self.m.container_fresh = true;
        self.screen = ScreenState::Window(Window {
            id,
            kind,
            title,
            action: 0,
            properties: Vec::new(),
            received: false,
            menu: -1,
            #[cfg(modern)]
            styled: None,
        });
        self.events.opened = Some(id);
        self.events.window_changed = true;
    }

    /// `close_window` from the server (closes whatever is open, whatever the id).
    pub fn on_close_window(&mut self) {
        // window 0 never closes on the server: its clicks are still read
        if self.pending.is_some_and(|p| p.window_id != 0) {
            self.end_unread_click();
        }
        if self.screen != ScreenState::None {
            let was_window = matches!(self.screen, ScreenState::Window(_));
            self.close_screen();
            if was_window {
                self.events.closed = true;
            }
        }
    }

    /// Legacy: the server changed windows with a click in flight, so no confirm comes. Either it
    /// had not read the click yet and drops it (another window id), or a plugin changed the
    /// window during the click, after which CraftBukkit 1.12 / 1.16.5 answers nothing (1.8.8 may
    /// still send a confirm for the old window; nobody waits for it). A confirm always leaves
    /// before a later window.
    fn end_unread_click(&mut self) {
        if !self.version.is_modern() {
            self.resolve_pending(ClickOutcome::TimedOut);
        }
    }

    /// Legacy: the server sent the cursor with a click in flight. It does so only as part of a
    /// correction: with a window's contents (its opening, a rejected click, a plugin's
    /// `updateInventory`), or as CraftBukkit's whole answer to a click a plugin cancelled, which
    /// gets no confirm. The packet does not say which, so the click is given up only when no
    /// confirm follows: one that was read before the click has it a round trip behind, the
    /// resend before a crafting click's confirm has it right behind.
    fn cursor_with_click_in_flight(&mut self) {
        if std::mem::take(&mut self.cursor_owed) {
            return;
        }
        let Some(p) = &mut self.pending else {
            self.resends = RESENDS_TICKS;
            return;
        };
        let age = p.age;
        let r = p.resent.get_or_insert(Resent {
            first: age,
            last: age,
            single: true,
        });
        r.single &= age <= r.last + 1;
        r.last = age;
    }

    /// Ends the click in flight (if any) with `outcome`.
    pub(super) fn resolve_pending(&mut self, outcome: ClickOutcome) {
        self.settling = None;
        if let Some(p) = self.pending.take() {
            self.events.clicks.push(ClickResult {
                window_id: p.window_id,
                action: p.action,
                outcome,
            });
        }
    }

    pub(super) fn open_id(&self) -> i32 {
        match &self.screen {
            ScreenState::Window(w) => w.id,
            _ => 0,
        }
    }

    /// `window_items`: replaces the window's slots (`window_id` as received, unsigned byte).
    pub fn on_window_items(
        &mut self,
        window_id: i32,
        items: impl IntoIterator<Item = Option<Stack>>,
    ) {
        // One loop per version: the per-slot normalising and clamping rules are constants
        // inside it, so the legacy hot path carries no version tests.
        let items = items.into_iter();
        match self.version {
            Version::V1_8 => self.window_items_as::<V18, _>(window_id, items),
            Version::V1_12 => self.window_items_as::<V112, _>(window_id, items),
            Version::V1_16_5 => self.window_items_as::<V1165, _>(window_id, items),
            Version::V26_1 => self.window_items_as::<V261, _>(window_id, items),
            #[cfg(feature = "v26_2")]
            Version::V26_2 => self.window_items_as::<V262, _>(window_id, items),
            // no inventory exists for a disabled version
            #[cfg(not(feature = "v26_2"))]
            Version::V26_2 => {}
            #[cfg(feature = "v26_3")]
            Version::V26_3 => self.window_items_as::<V263, _>(window_id, items),
            #[cfg(not(feature = "v26_3"))]
            Version::V26_3 => {}
            #[cfg(feature = "v26_4")]
            Version::V26_4 => self.window_items_as::<V264, _>(window_id, items),
            #[cfg(not(feature = "v26_4"))]
            Version::V26_4 => {}
        }
    }

    /// `window_items` straight from the 1.8 / 1.12 wire slots: a slot equal to the stored stack
    /// is compared without being converted (no NBT refcount traffic for unchanged slots, the
    /// common case of a refreshed shop window).
    #[cfg(any(feature = "v1_8", feature = "v1_12"))]
    pub(crate) fn on_window_items_legacy(
        &mut self,
        window_id: i32,
        items: &[ghast_protocol::types::slot::legacy::Slot],
    ) {
        match self.version {
            Version::V1_8 => self.window_items_as::<V18, _>(window_id, items.iter()),
            Version::V1_12 => self.window_items_as::<V112, _>(window_id, items.iter()),
            // not reached: the legacy packets belong to 1.8 / 1.12 connections
            _ => self.on_window_items(
                window_id,
                items.iter().cloned().map(crate::stack::from_legacy_slot),
            ),
        }
    }

    #[inline]
    pub(super) fn window_items_as<const V: u8, W: Incoming>(
        &mut self,
        window_id: i32,
        items: impl Iterator<Item = W>,
    ) {
        let lay = if window_id == 0 {
            Layout::new(self.version, Screen::Player)
        } else if window_id == self.open_id() {
            self.layout()
        } else {
            return;
        };
        let mut player = false;
        let mut window = false;
        let mut touched_grid = false;
        // a workstation sees its slots set one by one
        let before = (lay.screen != Screen::Player && self.m.station.is_some())
            .then(|| self.m.container.clone());
        for (i, s) in items.enumerate() {
            let Some(l) = lay.loc(i) else { break };
            if let Some(k) = hand_writes_index(l) {
                self.hotbar_writes[k] = self.hotbar_writes[k].wrapping_add(1);
            }
            touched_grid |= is_grid(lay, l);
            let clamps = if V == V261 || V == V262 || V == V263 || V == V264 {
                lay.clamps_26(l)
            } else {
                lay.clamps(l)
            };
            let slot = self.m.at_mut(l);
            if s.settle::<V>(slot, clamps) {
                match l {
                    Loc::Container(_) => window = true,
                    _ => player = true,
                }
            }
        }
        if lay.screen == Screen::Player {
            self.m.craft_result_known = true;
            self.m.craft_fresh = true;
        } else {
            self.m.container_result_known = true;
            self.m.container_fresh = true;
        }
        // villager screen: every slot set marked the trading inventory dirty
        if lay.screen != Screen::Player && self.m.merchant.is_some() {
            crate::merchant::update(self.version, &mut self.m);
        }
        // workstation: the inputs were set (the menu looked its result up), then the result
        // slot got the packet's stack
        if let Some(before) = before {
            self.station_window_items(before);
        }
        // 1.16.5 beacon: the payment inventory caps at 1 (one check per packet, not per slot)
        if V == V1165 && window && lay.screen == Screen::Container(WindowKind::Beacon) {
            lay.clamp_menu(Loc::Container(0), self.m.at_mut(Loc::Container(0)));
        }
        // 1.8: setting the grid slots made the client compute the result itself
        if V == V18 && touched_grid {
            crate::sim::recompute_1_8(&mut self.m, lay);
        }
        self.events.player_changed |= player;
        self.events.window_changed |= window;
        if lay.screen == Screen::Player {
            self.events.player_synced = true;
        } else {
            self.events.window_synced = true;
            if let ScreenState::Window(w) = &mut self.screen {
                w.received = true;
            }
        }
        if self.resync.is_some_and(|(w, _)| w == window_id) {
            self.resync = None;
        }
    }

    /// `set_slot` (`window_id` as received, signed byte): -1 sets the cursor, 1.12 / 1.16.5 -2 a
    /// `PlayerInventory` index, window 0 slots 36..45 always reach window 0, others only the
    /// current screen.
    pub fn on_set_slot(&mut self, window_id: i32, slot: i16, item: Option<Stack>) {
        if window_id == -1 && !self.version.is_modern() {
            self.cursor_with_click_in_flight();
        }
        if self.creative_items_ignore_legacy(window_id, slot) {
            return;
        }
        let item = self.normalize(item);
        if window_id == -1 {
            if self.m.cursor != item {
                self.m.cursor = item;
                self.events.cursor_changed = true;
            }
            return;
        }
        let loc = if window_id == -2 && self.version != Version::V1_8 {
            usize::try_from(slot)
                .ok()
                .filter(|&k| k < 41)
                .map(Loc::Player)
        } else if window_id == 0 && (36..45).contains(&slot) {
            Layout::new(self.version, Screen::Player).loc(slot as usize)
        } else if window_id == self.open_id() {
            usize::try_from(slot)
                .ok()
                .and_then(|i| self.layout().loc(i))
        } else {
            None
        };
        let Some(l) = loc else { return };
        if let Some(k) = hand_writes_index(l) {
            self.hotbar_writes[k] = self.hotbar_writes[k].wrapping_add(1);
        }
        let mut item = item;
        if self.layout().clamps(l) {
            crate::sim::clamp_v(self.version, &mut item);
            self.layout().clamp_menu(l, &mut item);
        }
        let crafting_table = matches!(
            self.layout().screen,
            Screen::Container(WindowKind::Crafting)
        );
        let anvil = !self.version.is_modern()
            && !matches!(
                self.version,
                Version::V1_16_5 | Version::V1_12 | Version::V1_8
            )
            && matches!(self.layout().screen, Screen::Container(WindowKind::Anvil));
        match l {
            Loc::CraftResult => {
                self.m.craft_result_known = true;
                self.m.craft_fresh = true;
            }
            Loc::Container(0) if crafting_table => {
                self.m.container_result_known = true;
                self.m.container_fresh = true;
            }
            // the server's anvil output; an input set by the server makes the client compute it
            Loc::Container(2) if anvil => self.m.container_result_known = true,
            Loc::Container(0 | 1) if anvil => {
                let first = if l == Loc::Container(0) {
                    item.is_none()
                } else {
                    self.m.container.first().is_none_or(Option::is_none)
                };
                if first {
                    if let Some(out) = self.m.container.get_mut(2) {
                        *out = None;
                    }
                    self.m.container_result_known = true;
                } else {
                    self.m.container_result_known = false;
                }
            }
            // 1.12: a grid slot changed under the result the client holds
            Loc::Craft(_) if self.version == Version::V1_12 => self.m.craft_fresh = false,
            Loc::Container(1..=9) if crafting_table && self.version == Version::V1_12 => {
                self.m.container_fresh = false;
            }
            _ => {}
        }
        let s = self.m.at_mut(l);
        if *s != item {
            *s = item;
            match l {
                Loc::Container(_) => self.events.window_changed = true,
                _ => self.events.player_changed = true,
            }
        }
        if self.version == Version::V1_8 {
            // the slot's screen: window 0 for its hotbar slots, else the current one
            let lay = if window_id == 0 && (36..45).contains(&slot) {
                Layout::new(self.version, Screen::Player)
            } else {
                self.layout()
            };
            if is_grid(lay, l) {
                crate::sim::recompute_1_8(&mut self.m, lay);
            }
        }
        // villager screen: `Slot.setStack` marks the trading inventory dirty
        if matches!(l, Loc::Container(0..=2)) && self.m.merchant.is_some() {
            crate::merchant::update(self.version, &mut self.m);
        }
        if let Loc::Container(k) = l {
            self.station_inbound(Some(k));
        }
    }

    /// 26.x: the settling click a container packet for `window_id` (`None`: the cursor or a
    /// player inventory index) can contradict.
    ///
    /// 26.x has no confirm. The server applies the click, takes the client's changed slots and
    /// cursor as what the client holds, and sends `container_set_slot` / `set_cursor_item` only
    /// where its own result differs (`container_set_content` instead when the click's state id
    /// was stale; the click is applied all the same). The menu's own work arrives the same way a
    /// tick later: a crafting or smithing result, fuel burning in a furnace. So only an update
    /// that contradicts the prediction rejects the click (see [`Inventory::reject_if_modern`]).
    #[inline]
    pub(super) fn watching_modern(&self, window_id: Option<i32>) -> Option<PendingClick> {
        self.pending.filter(|p| {
            p.predicted
                && self.version.is_modern()
                && window_id.is_none_or(|w| w == p.window_id || w == 0)
                // a doubtful click is judged as a whole ([`Inventory::weigh_modern`])
                && self.settling.as_ref().is_none_or(|s| s.doubt.is_none())
        })
    }

    /// 26.x: compares the slots and the cursor as they are now with what the settling click
    /// predicted ([`Settling`]): a contradiction begins or keeps a doubt, none ends it. After
    /// whole contents (`contents`), and after every packet while the click is doubtful.
    fn weigh_modern(&mut self, contents: bool) {
        let (Some(p), Some(s)) = (self.pending, self.settling.as_deref()) else {
            return;
        };
        // (the click's window is gone: what the server said last of it counts)
        if (!contents && s.doubt.is_none()) || p.window_id != self.open_id() {
            return;
        }
        let wrong = self.m.cursor != s.cursor
            || s.slots.iter().any(|(l, was)| {
                let now = self.m.at(*l);
                if p.repeats {
                    contradicts_batch(*l, was, now)
                } else {
                    contradicts(was, now)
                }
            });
        let doubt = wrong.then(|| s.doubt.unwrap_or(p.age));
        if let Some(s) = self.settling.as_deref_mut() {
            s.doubt = doubt;
        }
    }

    /// 26.x: rejects the settling click `p` when the server's stack `now` at `l` contradicts
    /// what the slot held (`was`: the prediction, or an earlier correction of it).
    #[inline]
    pub(super) fn reject_if_modern(
        &mut self,
        p: PendingClick,
        l: Loc,
        was: &Option<Stack>,
        now: &Option<Stack>,
    ) {
        let watched = watch_bit(l).is_some_and(|b| p.watch >> b & 1 == 1);
        let differs = if p.repeats {
            contradicts_batch(l, was, now)
        } else {
            contradicts(was, now)
        };
        if watched && differs {
            self.reject_pending_modern();
        }
    }

    /// 26.x: the settling click is resolved as rejected.
    pub(super) fn reject_pending_modern(&mut self) {
        self.resolve_pending(ClickOutcome::Rejected);
    }

    /// 26.1 `container_set_content` (vanilla `initializeContents`): window 0 or the open
    /// container's slots, its carried stack and its state id. Window 0's carried stack only
    /// shows while no container is open (the client keeps one per menu): it is there once the
    /// container closes.
    pub fn on_window_items_modern(
        &mut self,
        window_id: i32,
        state_id: i32,
        items: impl IntoIterator<Item = Option<Stack>>,
        carried: Option<Stack>,
    ) {
        let current = window_id == self.open_id();
        if window_id != 0 && !current {
            return;
        }
        // the watched slots before the packet (a handful: what the settling click changed)
        // in some menus whole contents are weighed with what follows them instead
        let weighed = self.settling.is_some();
        let watched = self.watching_modern(Some(window_id)).filter(|_| !weighed);
        let watched = watched.map(|p| {
            let mut was = Vec::new();
            let mut bits = p.watch;
            while bits != 0 {
                let l = watch_loc(bits.trailing_zeros());
                bits &= bits - 1;
                was.push((l, self.m.at(l).clone()));
            }
            (p, was)
        });
        #[cfg(modern)]
        let old = (window_id != 0 && self.hooks_modern()).then(|| self.m.container.clone());
        self.on_window_items(window_id, items);
        if let Some((p, was)) = watched {
            for (l, was) in was {
                if self.pending.is_none() {
                    break;
                }
                let now = self.m.at(l).clone();
                self.reject_if_modern(p, l, &was, &now);
            }
        }
        if window_id == 0 {
            self.state_player = state_id;
        } else {
            self.state_window = state_id;
            #[cfg(modern)]
            if let Some(old) = old {
                let n = old.len();
                self.inbound_modern(old, 0..n);
            }
        }
        if current && weighed {
            let carried = self.normalize(carried.map(Stack::detached));
            self.put_cursor(carried);
        } else if current {
            self.on_set_cursor(carried.map(Stack::detached));
        } else {
            #[cfg(modern)]
            let carried = self.normalize(carried.map(Stack::detached));
            #[cfg(modern)]
            if carried != self.cursor_player {
                // a click of window 0 still settles: its cursor was another
                if self.watching_modern(None).is_some_and(|p| p.window_id == 0) {
                    self.reject_pending_modern();
                }
                self.cursor_player = carried;
            }
        }
        if weighed {
            self.weigh_modern(true);
        }
    }

    /// 26.1 `container_set_slot`: window 0 slots always reach window 0 (any slot), the open
    /// container's only that container; the menu's state id follows.
    pub fn on_set_slot_modern(
        &mut self,
        window_id: i32,
        state_id: i32,
        slot: i16,
        item: Option<Stack>,
    ) {
        let item = self.normalize(item);
        let lay = if window_id == 0 {
            Layout::new(self.version, Screen::Player)
        } else if window_id == self.open_id() {
            self.layout()
        } else {
            return;
        };
        if window_id == 0 {
            self.state_player = state_id;
        } else {
            self.state_window = state_id;
        }
        let Some(l) = usize::try_from(slot).ok().and_then(|i| lay.loc(i)) else {
            return;
        };
        let watched = self
            .watching_modern(Some(window_id))
            .map(|p| (p, self.m.at(l).clone()));
        let mut item = item;
        if lay.clamps_26(l) {
            crate::sim::clamp_v(self.version, &mut item);
        }
        match l {
            Loc::CraftResult => self.m.craft_result_known = true,
            Loc::Container(0) if lay.screen == Screen::Container(WindowKind::Crafting) => {
                self.m.container_result_known = true;
            }
            _ => {}
        }
        #[cfg(modern)]
        let old = (matches!(l, Loc::Container(_)) && self.hooks_modern())
            .then(|| self.m.container.clone());
        if let Some((p, was)) = watched {
            self.reject_if_modern(p, l, &was, &item);
        }
        let s = self.m.at_mut(l);
        if *s != item {
            *s = item;
            match l {
                Loc::Container(_) => self.events.window_changed = true,
                _ => self.events.player_changed = true,
            }
        }
        #[cfg(modern)]
        if let (Loc::Container(k), Some(old)) = (l, old)
            && window_id != 0
        {
            self.inbound_modern(old, k..k + 1);
        }
        self.weigh_modern(false);
        // the creative screen broadcasts window 0 after every server slot
        #[cfg(modern)]
        if window_id == 0 && self.creative_screen {
            let mut out = std::mem::take(&mut self.creative_echo);
            self.creative_broadcast(&mut out);
            self.creative_echo = out;
        }
    }

    /// 26.1 `set_cursor_item`: the open menu's carried stack.
    pub fn on_set_cursor(&mut self, item: Option<Stack>) {
        let item = self.normalize(item);
        if self.version.is_modern() {
            // any other cursor than the predicted one: the server's click did something else
            if self.watching_modern(None).is_some() && self.m.cursor != item {
                self.reject_pending_modern();
            }
            // the creative screen keeps its own cursor
            #[cfg(modern)]
            if self.creative_screen {
                return;
            }
        }
        self.put_cursor(item);
        self.weigh_modern(false);
    }

    fn put_cursor(&mut self, item: Option<Stack>) {
        if self.m.cursor != item {
            self.m.cursor = item;
            self.events.cursor_changed = true;
        }
    }

    /// 26.1 `set_player_inventory`: a `PlayerInventory` index (0..=40; the body armor and saddle
    /// slots 41 and 42 are not kept).
    pub fn on_set_player_inventory(&mut self, slot: i32, item: Option<Stack>) {
        let item = self.normalize(item);
        let Some(k) = usize::try_from(slot).ok().filter(|&k| k < 41) else {
            return;
        };
        if let Some(p) = self.watching_modern(None) {
            let was = self.m.player[k].clone();
            self.reject_if_modern(p, Loc::Player(k), &was, &item);
        }
        if self.m.player[k] != item {
            self.m.player[k] = item;
            self.events.player_changed = true;
        }
        self.weigh_modern(false);
    }

    /// The crafting recipes the server declared (1.16.5; 1.8 clients know theirs).
    #[must_use]
    pub fn recipes(&self) -> &RecipeBook {
        &self.book
    }

    /// Forgets the server's recipes and item tags (1.16.5): what reads them is refused again
    /// until they are sent anew (ghast-client calls this when `Interests::RECIPES` is
    /// switched off).
    pub fn clear_server_data(&mut self) {
        self.book = RecipeBook::default();
        self.tags16 = None;
    }

    /// 1.16.5 `declare_recipes`: replaces the client's recipes (the remainders of a taken
    /// crafting result, a furnace's shift-click, the smithing table, the stonecutter; until a
    /// declared book arrives those are refused as unpredictable).
    pub fn on_declare_recipes(&mut self, book: RecipeBook) {
        self.book = book;
    }

    /// `craft_progress_bar` (window property).
    pub fn on_window_property(&mut self, window_id: i32, property: i16, value: i16) {
        #[cfg(modern)]
        let kind = match &self.screen {
            ScreenState::Window(w) if self.version.is_modern() => {
                crate::sim26::Kind::from_menu(self.mv(), w.menu)
            }
            _ => None,
        };
        if let ScreenState::Window(w) = &mut self.screen
            && w.id == window_id
        {
            self.events.property_changed = true;
            match w.properties.iter_mut().find(|p| p.0 == property) {
                Some(p) => p.1 = value,
                None => w.properties.push((property, value)),
            }
            // 1.16.5 anvil: the level cost
            if property == 0
                && let Some(crate::station::Station::Anvil(a)) = self.m.station.as_deref_mut()
            {
                a.cost = i32::from(value);
            }
            // 1.16.5 stonecutter / loom: the selected recipe / pattern (no result update)
            if property == 0
                && let Some(
                    crate::station::Station::Stonecutter { selected, .. }
                    | crate::station::Station::Loom { selected },
                ) = self.m.station.as_deref_mut()
            {
                *selected = i32::from(value);
            }
            #[cfg(modern)]
            match kind {
                // anvil: the cost data slot
                Some(crate::sim26::Kind::Anvil) if property == 0 => {
                    self.s26[1].anvil_cost = i32::from(value)
                }
                // loom: the selected pattern
                Some(crate::sim26::Kind::Loom) if property == 0 => {
                    self.s26[1].loom_selected = i32::from(value)
                }
                // stonecutter: the selected recipe
                Some(crate::sim26::Kind::Stonecutter) if property == 0 => {
                    self.s26[1].cutter_selected = (value >= 0).then_some(i32::from(value))
                }
                // crafter: slot locks
                Some(crate::sim26::Kind::Crafter) if (0..9).contains(&property) => {
                    let bit = 1u16 << property;
                    if value == 1 {
                        self.s26[1].crafter_locked |= bit;
                    } else {
                        self.s26[1].crafter_locked &= !bit;
                    }
                }
                _ => {}
            }
        }
    }

    /// `transaction` (window confirm) from the server. Returns the answer to send now, exactly
    /// when vanilla answers (not accepted, and the window is 0 or the open one); resolves the
    /// pending click when it is its confirm. Route every confirm through here and answer
    /// nowhere else, so each is answered exactly once.
    pub fn on_transaction(
        &mut self,
        window_id: i8,
        action: i16,
        accepted: bool,
    ) -> Option<Outgoing> {
        let w = i32::from(window_id);
        let known = w == 0 || w == self.open_id();
        if let Some(p) = self.pending
            && p.window_id == w
            && p.action == action
        {
            self.trips.push(p.age);
            // a rejection is followed by the window's contents and the cursor; the contents of a
            // window that is no longer open are dropped, so nothing waits for them
            self.cursor_owed = !accepted;
            if !accepted && known {
                self.resync = Some((w, 0));
            }
            self.resolve_pending(if accepted {
                ClickOutcome::Accepted
            } else {
                ClickOutcome::Rejected
            });
        } else if let Some((gw, ga, age)) = self.given_up
            && (gw, ga) == (w, action)
        {
            self.given_up = None;
            self.trips.push(age);
            self.cursor_owed |= !accepted;
        }
        (known && !accepted).then_some(Outgoing::Confirm { window_id, action })
    }

    /// 1.12 / 1.16.5 drop empty stacks (1.16.5 also has no damage field); 1.8 keeps zero-count
    /// stacks.
    ///
    /// Works in place: moving an `Option<Stack>` through a `match` per slot cost the legacy
    /// `window_items` path measurably once `Stack` grew the 26.1 variant.
    #[inline]
    pub(super) fn normalize(&self, mut s: Option<Stack>) -> Option<Stack> {
        self.normalize_in_place(&mut s);
        s
    }

    #[inline]
    pub(super) fn normalize_in_place(&self, s: &mut Option<Stack>) {
        if self.version == Version::V1_8 {
            return;
        }
        if s.as_ref().is_some_and(|s| s.count <= 0 || s.id == 0) {
            *s = None;
        } else if self.version != Version::V1_12
            && let Some(st) = s
        {
            st.damage = 0;
        }
    }
}
