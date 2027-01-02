//! Items: matching by name, equipping, window clicks, containers.

use std::sync::Arc;

use ghast_client::inventory::{Click, ClickError, ClickOutcome, Stack, WindowKind};
#[cfg(any(
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
use ghast_client::version::DataSet;
use ghast_client::{BlockPos, ClickRefused, GameVersion, TickContext};

use crate::control::{Control, Hold, Keys, retry};
use crate::executor::{Leftover, Mark};
use crate::{Bot, Error};

/// Ticks a click may wait for its turn (still look, previous confirm, same-tick rules).
const CLICK_WAIT: u64 = 100;

/// What an item helper looks for: a registry name, an item id of the session's version,
/// or a predicate on the stack.
#[derive(Clone)]
#[non_exhaustive]
pub enum ItemMatch {
    /// A registry name (`"diamond_pickaxe"`, `"minecraft:bread"`), resolved per version.
    Name(String),
    /// An item id of the session's version.
    Id(i32),
    /// A predicate.
    Pred(Arc<dyn Fn(&Stack) -> bool + Send + Sync>),
}

impl std::fmt::Debug for ItemMatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ItemMatch::Name(n) => f.debug_tuple("Name").field(n).finish(),
            ItemMatch::Id(i) => f.debug_tuple("Id").field(i).finish(),
            ItemMatch::Pred(_) => f.write_str("Pred(..)"),
        }
    }
}

impl std::fmt::Display for ItemMatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ItemMatch::Name(n) => f.write_str(n),
            ItemMatch::Id(i) => write!(f, "item id {i}"),
            ItemMatch::Pred(_) => f.write_str("matching item"),
        }
    }
}

impl From<&str> for ItemMatch {
    fn from(n: &str) -> Self {
        ItemMatch::Name(n.to_owned())
    }
}

impl From<String> for ItemMatch {
    fn from(n: String) -> Self {
        ItemMatch::Name(n)
    }
}

impl From<i32> for ItemMatch {
    fn from(id: i32) -> Self {
        ItemMatch::Id(id)
    }
}

impl<F: Fn(&Stack) -> bool + Send + Sync + 'static> From<F> for ItemMatch {
    fn from(f: F) -> Self {
        ItemMatch::Pred(Arc::new(f))
    }
}

/// The item id of a registry name in `version`.
///
/// ```
/// use ghast_client::GameVersion;
/// # #[cfg(feature = "v1_8")]
/// assert_eq!(ghast_ext::item_id(GameVersion::V1_8_9, "diamond_pickaxe"), Some(278));
/// # #[cfg(feature = "v1_16_5")]
/// assert!(ghast_ext::item_id(GameVersion::V1_16_5, "minecraft:diamond_pickaxe").is_some());
/// for &v in ghast_ext::VERSIONS {
///     assert!(ghast_ext::item_id(v, "minecraft:diamond_pickaxe").is_some());
///     assert_eq!(ghast_ext::item_id(v, "no_such_item"), None);
/// }
/// ```
#[must_use]
pub fn item_id(version: GameVersion, name: &str) -> Option<i32> {
    let n = name.strip_prefix("minecraft:").unwrap_or(name);
    // By data set: sub-versions (1.12.1, 1.16.2, ...) share their row's tables.
    match version.caps().data {
        #[cfg(feature = "v1_8")]
        DataSet::V1_8 => ghast_data::v1_8::Item::from_name(n).map(|i| i32::from(i.id())),
        #[cfg(feature = "v1_12_2")]
        DataSet::V1_12 => ghast_data::v1_12::Item::from_name(n).map(|i| i32::from(i.id())),
        #[cfg(feature = "v1_16_5")]
        DataSet::V1_16_5 => ghast_data::v1_16_5::Item::from_name(n).map(|i| i32::from(i.id())),
        #[cfg(feature = "v26_1")]
        DataSet::V26_1 => ghast_data::v26_1::Item::from_name(n).map(|i| i32::from(i.id())),
        #[cfg(feature = "v26_2")]
        DataSet::V26_2 => ghast_data::v26_2::Item::from_name(n).map(|i| i32::from(i.id())),
        #[cfg(feature = "v26_3")]
        DataSet::V26_3 => ghast_data::v26_3::Item::from_name(n).map(|i| i32::from(i.id())),
        #[cfg(feature = "v26_4")]
        DataSet::V26_4 => ghast_data::v26_4::Item::from_name(n).map(|i| i32::from(i.id())),
        _ => None,
    }
}

/// The registry name of an item id in `version` (`""` when unknown).
///
/// ```
/// use ghast_client::GameVersion;
/// # #[cfg(feature = "v1_8")]
/// assert_eq!(ghast_ext::item_name(GameVersion::V1_8_9, 278), "diamond_pickaxe");
/// for &v in ghast_ext::VERSIONS {
///     let id = ghast_ext::item_id(v, "bread").unwrap();
///     assert_eq!(ghast_ext::item_name(v, id), "bread");
///     assert_eq!(ghast_ext::item_name(v, -1), "");
/// }
/// ```
#[must_use]
pub fn item_name(version: GameVersion, id: i32) -> &'static str {
    let Ok(id) = u16::try_from(id) else {
        return "";
    };
    // By data set: sub-versions (1.12.1, 1.16.2, ...) share their row's tables.
    match version.caps().data {
        #[cfg(feature = "v1_8")]
        DataSet::V1_8 => ghast_data::v1_8::Item::from_id(id).map_or("", |i| i.info().name),
        #[cfg(feature = "v1_12_2")]
        DataSet::V1_12 => ghast_data::v1_12::Item::from_id(id).map_or("", |i| i.info().name),
        #[cfg(feature = "v1_16_5")]
        DataSet::V1_16_5 => ghast_data::v1_16_5::Item::from_id(id).map_or("", |i| i.info().name),
        #[cfg(feature = "v26_1")]
        DataSet::V26_1 => ghast_data::v26_1::Item::from_id(id).map_or("", |i| i.name()),
        #[cfg(feature = "v26_2")]
        DataSet::V26_2 => ghast_data::v26_2::Item::from_id(id).map_or("", |i| i.name()),
        #[cfg(feature = "v26_3")]
        DataSet::V26_3 => ghast_data::v26_3::Item::from_id(id).map_or("", |i| i.name()),
        #[cfg(feature = "v26_4")]
        DataSet::V26_4 => ghast_data::v26_4::Item::from_id(id).map_or("", |i| i.name()),
        _ => "",
    }
}

/// A resolved [`ItemMatch`].
#[derive(Clone)]
pub(crate) struct Matcher(ItemMatchInner);

#[derive(Clone)]
enum ItemMatchInner {
    Id(i32),
    Pred(Arc<dyn Fn(&Stack) -> bool + Send + Sync>),
}

impl Matcher {
    pub(crate) fn resolve(m: &ItemMatch, version: GameVersion) -> Result<Matcher, Error> {
        Ok(Matcher(match m {
            ItemMatch::Name(n) => ItemMatchInner::Id(
                item_id(version, n).ok_or_else(|| Error::UnknownItem(n.clone()))?,
            ),
            ItemMatch::Id(i) => ItemMatchInner::Id(*i),
            ItemMatch::Pred(p) => ItemMatchInner::Pred(p.clone()),
        }))
    }

    pub(crate) fn matches(&self, s: &Stack) -> bool {
        if s.count() <= 0 && s.id() <= 0 {
            return false;
        }
        match &self.0 {
            ItemMatchInner::Id(i) => s.id() == *i,
            ItemMatchInner::Pred(p) => p(s),
        }
    }
}

/// An open container window ([`Bot::open_container`]).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Container {
    /// Window id.
    pub id: i32,
    /// Window kind.
    pub kind: WindowKind,
    /// Number of container slots (before the player's 36).
    pub slots: usize,
}

/// The `PlayerInventory` index (0–8 hotbar, 9–35 main) of the first matching stack in the
/// hotbar or main inventory, hotbar first.
fn find_player(ctx: &TickContext<'_>, m: &Matcher) -> Option<usize> {
    (0..36).find(|&k| ctx.inventory().player(k).is_some_and(|s| m.matches(s)))
}

impl Bot {
    /// The window-0 slots / counts are read in the tick: total count of matching items in
    /// the player inventory (hotbar, main, armour, off hand).
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// let n = bot.count("cobblestone").await?;
    /// # Ok(()) }
    /// ```
    pub async fn count(&self, item: impl Into<ItemMatch>) -> Result<i32, Error> {
        let item = item.into();
        self.with(move |ctx| {
            let m = Matcher::resolve(&item, ctx.version())?;
            Ok(ctx.inventory().count(|s| m.matches(s)))
        })
        .await?
    }

    /// The `PlayerInventory` index (0–8 hotbar, 9–35 main) of the first matching stack,
    /// hotbar first, and a copy of the stack.
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// if let Some((index, stack)) = bot.find_item("bread").await? {
    ///     println!("{} bread in slot {index}", stack.count());
    /// }
    /// # Ok(()) }
    /// ```
    pub async fn find_item(
        &self,
        item: impl Into<ItemMatch>,
    ) -> Result<Option<(usize, Stack)>, Error> {
        let item = item.into();
        self.with(move |ctx| {
            let m = Matcher::resolve(&item, ctx.version())?;
            Ok(
                find_player(ctx, &m)
                    .and_then(|k| ctx.inventory().player(k).map(|s| (k, s.clone()))),
            )
        })
        .await?
    }

    /// The held stack (a copy).
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// let held = bot.held_item().await?;
    /// # Ok(()) }
    /// ```
    pub async fn held_item(&self) -> Result<Option<Stack>, Error> {
        self.with(|ctx| ctx.inventory().held().cloned()).await
    }

    /// Selects hotbar slot `slot` (0 … 8) in this tick.
    ///
    /// ```no_run
    /// # fn f(bot: ghast_ext::Bot) {
    /// bot.select_slot(2);
    /// # }
    /// ```
    pub fn select_slot(&self, slot: u8) {
        self.act_or_defer(Keys::Slot(slot));
    }

    /// Holds a matching item: selects it when it is in the hotbar; otherwise swaps it from
    /// the main inventory into the hotbar (an empty hotbar slot, else the held one) with a
    /// number-key click in the inventory screen (opened and closed again unless a container
    /// is open), then selects it. Returns the hotbar slot.
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// bot.equip("diamond_pickaxe").await?;
    /// bot.equip(|s: &ghast_client::inventory::Stack| s.id() == 278).await?;
    /// # Ok(()) }
    /// ```
    pub async fn equip(&self, item: impl Into<ItemMatch>) -> Result<u8, Error> {
        let item = item.into();
        let h = self.hold(Control::HANDS).await?;
        let mut screen = OwnScreen::new(self);
        retry!(h, self.equip_in(&h, item.clone(), &mut screen).await)
    }

    /// [`Bot::equip`] inside a hold on HANDS (WINDOW is taken as well when the item must come
    /// from the main inventory). `screen`: the inventory screen this helper opened is open.
    pub(crate) async fn equip_in(
        &self,
        h: &Hold,
        item: ItemMatch,
        screen: &mut OwnScreen,
    ) -> Result<u8, Error> {
        self.close_own_screen(h, screen).await?;
        let label = item.to_string();
        let found = h
            .with(move |ctx| -> Result<Option<(usize, u8)>, Error> {
                let m = Matcher::resolve(&item, ctx.version())?;
                let Some(k) = find_player(ctx, &m) else {
                    return Ok(None);
                };
                if k < 9 {
                    ctx.select_slot(k as u8);
                    return Ok(Some((k, k as u8)));
                }
                let inv = ctx.inventory();
                let hotbar = (0..9u8)
                    .find(|h| inv.hotbar(usize::from(*h)).is_none())
                    .unwrap_or(ctx.held_slot());
                Ok(Some((k, hotbar)))
            })
            .await??;
        let Some((index, hotbar)) = found else {
            return Err(Error::NoSuchItem(label));
        };
        if index < 9 {
            return Ok(hotbar);
        }
        let window = self.window_hold(h, true).await?;
        self.swap_in(window.get(h), index, hotbar, screen).await?;
        h.act(move |ctx| ctx.select_slot(hotbar));
        self.next_tick().await;
        // the select went out only if the hold still had HANDS (else: select again)
        h.still_held()?;
        Ok(hotbar)
    }

    /// After a forced loss in the middle of a swap: closes the inventory screen the helper
    /// opened if it is still open (the retry may not need a swap any more, and would leave it
    /// open).
    async fn close_own_screen(&self, h: &Hold, screen: &mut OwnScreen) -> Result<(), Error> {
        if !screen.open {
            return Ok(());
        }
        if self.with(|ctx| ctx.inventory().inventory_open()).await? {
            // the helper's own screen is open: no safe moment to pass first
            let window = self.window_hold(h, false).await?;
            self.close_in(window.get(h)).await?;
        }
        screen.open = false;
        Ok(())
    }

    /// `h` itself when it holds WINDOW, otherwise a hold on WINDOW taken on top of it (the
    /// helper found that it needs clicks). With `safe` (nothing half done), `h` passes a safe
    /// point first ([`Hold::widen`]), so an owner that waits for `h`'s controls gets them
    /// there instead of after the deadlock rule's limit.
    async fn window_hold(&self, h: &Hold, safe: bool) -> Result<WindowHold, Error> {
        if h.controls().contains(Control::WINDOW) {
            Ok(WindowHold(None))
        } else {
            Ok(WindowHold(Some(h.widen(Control::WINDOW, safe).await?)))
        }
    }

    /// Selects the hotbar tool that digs `pos` fastest, first bringing a faster one from the
    /// main inventory into the hotbar if there is one. Returns the hotbar slot.
    ///
    /// ```no_run
    /// use ghast_client::BlockPos;
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// let p = BlockPos::new(1, 60, 1);
    /// bot.equip_for_block(p).await?;
    /// bot.dig(p).await?;
    /// # Ok(()) }
    /// ```
    pub async fn equip_for_block(&self, pos: BlockPos) -> Result<u8, Error> {
        let h = self.hold(Control::HANDS).await?;
        let mut screen = OwnScreen::new(self);
        retry!(h, self.equip_for_block_in(&h, pos, &mut screen).await)
    }

    /// [`Bot::equip_for_block`] inside a hold on HANDS (WINDOW is taken as well when a tool
    /// must come from the main inventory, unless the hold has it). `screen`: the inventory
    /// screen this helper opened is open (kept over a forced loss, so the retry closes it).
    pub(crate) async fn equip_for_block_in(
        &self,
        h: &Hold,
        pos: BlockPos,
        screen: &mut OwnScreen,
    ) -> Result<u8, Error> {
        self.close_own_screen(h, screen).await?;
        let plan = h
            .with(move |ctx| -> Result<(u8, Option<usize>), Error> {
                if ctx.world().raw_block(pos.x, pos.y, pos.z).is_none() {
                    return Err(Error::NotLoaded(pos));
                }
                let (slot, hot) = crate::actions::best_hotbar_tool(ctx, pos);
                let main = (9..36)
                    .filter_map(|k| {
                        let stack = ctx.inventory().player(k);
                        let s = ctx.dig_speed(pos, stack)?;
                        (s > hot && ctx.can_dig(pos, stack)).then_some((k, s))
                    })
                    .max_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(k, _)| k);
                if main.is_none() {
                    ctx.select_slot(slot);
                }
                Ok((slot, main))
            })
            .await??;
        match plan {
            (slot, None) => Ok(slot),
            (_, Some(k)) => {
                let window = self.window_hold(h, true).await?;
                let hotbar = self.with(|ctx| ctx.held_slot()).await?;
                self.swap_in(window.get(h), k, hotbar, screen).await?;
                h.act(move |ctx| ctx.select_slot(hotbar));
                self.next_tick().await;
                h.still_held()?;
                Ok(hotbar)
            }
        }
    }

    /// Swaps `PlayerInventory` index `index` with hotbar slot `hotbar` (number-key click).
    /// Uses the open container if there is one, else opens the inventory screen for it and
    /// closes it again.
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// bot.swap_to_hotbar(20, 0).await?; // main slot 20 <-> hotbar 0
    /// # Ok(()) }
    /// ```
    pub async fn swap_to_hotbar(&self, index: usize, hotbar: u8) -> Result<(), Error> {
        let h = self.hold(Control::WINDOW).await?;
        let mut screen = OwnScreen::new(self);
        retry!(h, self.swap_in(&h, index, hotbar, &mut screen).await)
    }

    /// [`Bot::swap_to_hotbar`] inside a hold on WINDOW: open, click, close is one sequence
    /// (no safe moment in it). `screen`: the inventory screen this helper opened is open
    /// (kept over a forced loss, so the screen is closed after the retry).
    async fn swap_in(
        &self,
        h: &Hold,
        index: usize,
        hotbar: u8,
        screen: &mut OwnScreen,
    ) -> Result<(), Error> {
        let _quiet = h.quiet();
        self.ensure_screen(h, screen).await?;
        let r = async {
            let slot = self
                .with(move |ctx| ctx.inventory().slot_of_player(index))
                .await?
                .ok_or(Error::Click(ClickError::InvalidSlot))?;
            self.click_in(h, Click::Swap { slot, hotbar }).await
        }
        .await;
        if screen.open {
            self.close_in(h).await?;
            screen.open = false;
        }
        r
    }

    /// Drops the stack at `PlayerInventory` index `index` (all of it, or one with
    /// `all = false`), with a Q click in the inventory screen.
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// bot.drop_slot(9, true).await?;
    /// # Ok(()) }
    /// ```
    pub async fn drop_slot(&self, index: usize, all: bool) -> Result<(), Error> {
        let h = self.hold(Control::WINDOW).await?;
        let mut screen = OwnScreen::new(self);
        retry!(h, self.drop_slot_in(&h, index, all, &mut screen).await)
    }

    async fn drop_slot_in(
        &self,
        h: &Hold,
        index: usize,
        all: bool,
        screen: &mut OwnScreen,
    ) -> Result<(), Error> {
        let _quiet = h.quiet();
        self.ensure_screen(h, screen).await?;
        let r = async {
            let slot = self
                .with(move |ctx| ctx.inventory().slot_of_player(index))
                .await?
                .ok_or(Error::Click(ClickError::InvalidSlot))?;
            self.click_in(h, Click::Drop { slot, all }).await
        }
        .await;
        if screen.open {
            self.close_in(h).await?;
            screen.open = false;
        }
        r
    }

    /// Drops one item of the held stack (`whole_stack`: all of it) with the drop key, outside
    /// any screen, like vanilla's Q (Ctrl+Q); see
    /// [`TickContext::drop_held`](ghast_client::TickContext::drop_held). Returns in the tick
    /// after the drop, once its packet went out (1.8.9 / 1.12.2 change the held slot when the
    /// server's update arrives; 1.16.5 and 26.x predict it at once).
    ///
    /// Fails with [`Error::NothingHeld`] (an empty hand, or spectator mode), [`Error::Died`]
    /// and [`Error::Click`] ([`ClickError::WindowOpen`]: a screen takes the keys; close it
    /// first, or use [`Bot::drop_slot`] inside the screen).
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// bot.equip("rotten_flesh").await?;
    /// bot.drop_held(true).await?;
    /// # Ok(()) }
    /// ```
    pub async fn drop_held(&self, whole_stack: bool) -> Result<(), Error> {
        let h = self.hold(Control::HANDS).await?;
        retry!(h, self.drop_held_in(&h, whole_stack).await)
    }

    async fn drop_held_in(&self, h: &Hold, whole_stack: bool) -> Result<(), Error> {
        h.with(move |ctx| -> Result<(), Error> {
            if ctx.is_dead() {
                return Err(Error::Died);
            }
            if ctx.inventory().gui_open() || ctx.sign_editor().is_some() || ctx.dialog().is_some() {
                return Err(Error::Click(ClickError::WindowOpen));
            }
            if ctx.game_mode() == ghast_client::GameMode::Spectator
                || ctx.inventory().held().is_none()
            {
                return Err(Error::NothingHeld);
            }
            if ctx.drop_held(whole_stack) {
                Ok(())
            } else {
                Err(Error::NothingHeld)
            }
        })
        .await??;
        self.next_tick().await;
        Ok(())
    }

    /// Moves exactly `count` items from window slot `from` to window slot `to` of the open
    /// screen (a container window, or the inventory screen: window slots, not
    /// `PlayerInventory` indices): the whole stack with two left clicks, or the stack picked
    /// up, `count` right clicks into `to` (one item each) and the rest put back. Each click
    /// waits for its result ([`Bot::click`]), so a large `count` that is not the whole stack
    /// takes a click per item.
    ///
    /// Fails with [`Error::Click`] ([`ClickError::NoScreen`]: no screen open),
    /// [`Error::CursorHeld`] (the cursor holds a stack), [`Error::NotEnough`] (`from` holds
    /// fewer), [`Error::SlotTaken`] (`to` holds another item, or no room for `count` more) and
    /// the click errors. `SlotTaken` also comes when the slot does not accept the item, or not
    /// `count` of it (one item in an enchanting table): what fits is in it then, the rest back
    /// in `from`.
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// // a furnace is open: 8 coal from the player's first hotbar slot (window slot 30) into
    /// // its fuel slot (1)
    /// bot.move_items(30, 1, 8).await?;
    /// # Ok(()) }
    /// ```
    pub async fn move_items(&self, from: i16, to: i16, count: i32) -> Result<(), Error> {
        if count <= 0 {
            return Ok(());
        }
        let h = self.hold(Control::WINDOW).await?;
        let mut mv = Moving::new(self);
        retry!(h, self.move_items_in(&h, from, to, count, &mut mv).await)
    }

    /// [`Bot::move_items`] inside a hold on WINDOW: one sequence (a stack is on the cursor
    /// in it, no safe moment). `mv` keeps the progress over a forced loss: the stack on the
    /// cursor goes back first, then the rest is moved.
    async fn move_items_in(
        &self,
        h: &Hold,
        from: i16,
        to: i16,
        count: i32,
        mv: &mut Moving,
    ) -> Result<(), Error> {
        let _quiet = h.quiet();
        if mv.carrying.is_some() {
            if self.with(|ctx| ctx.inventory().cursor().is_some()).await? {
                self.click_in(
                    h,
                    Click::Pickup {
                        slot: from,
                        right: false,
                    },
                )
                .await?;
            }
            mv.carrying = None;
        }
        let count = count - mv.delivered;
        if count <= 0 {
            return Ok(());
        }
        let whole = self
            .with(move |ctx| -> Result<bool, Error> {
                let inv = ctx.inventory();
                if !inv.gui_open() {
                    return Err(Error::Click(ClickError::NoScreen));
                }
                if inv.cursor().is_some() {
                    return Err(Error::CursorHeld);
                }
                let slot = |s: i16| {
                    usize::try_from(s)
                        .ok()
                        .filter(|&i| i < inv.slot_count())
                        .ok_or(Error::Click(ClickError::InvalidSlot))
                };
                let (fi, ti) = (slot(from)?, slot(to)?);
                if fi == ti {
                    return Err(Error::SlotTaken(to));
                }
                let Some(src) = inv.slot(fi) else {
                    return Err(Error::NotEnough {
                        have: 0,
                        want: count,
                    });
                };
                if src.count() < count {
                    return Err(Error::NotEnough {
                        have: src.count(),
                        want: count,
                    });
                }
                if let Some(dst) = inv.slot(ti)
                    && (!dst.same_item(src)
                        || dst.count() + count > src.max_stack_size(inv.version()))
                {
                    return Err(Error::SlotTaken(to));
                }
                Ok(src.count() == count)
            })
            .await??;
        mv.carrying = Some(from);
        self.click_in(
            h,
            Click::Pickup {
                slot: from,
                right: false,
            },
        )
        .await?;
        // the whole stack with one left click, or one item per right click
        let (clicks, each) = if whole { (1, count) } else { (count, 1) };
        // What went in is what left the cursor: the slot may refuse the item or take fewer
        // than its stack size (a furnace's fuel, an enchanting table), and the slot's own count
        // can change meanwhile (fuel burns).
        let on_cursor = || self.with(|ctx| ctx.inventory().cursor().map_or(0, Stack::count));
        let mut held = on_cursor().await?;
        let mut r = Ok(());
        for _ in 0..clicks {
            r = self
                .click_in(
                    h,
                    Click::Pickup {
                        slot: to,
                        right: !whole,
                    },
                )
                .await;
            if r.is_err() {
                break;
            }
            let left = on_cursor().await?;
            let moved = (held - left).max(0);
            held = left;
            mv.delivered += moved;
            if moved < each {
                r = Err(Error::SlotTaken(to));
                break;
            }
        }
        if whole && r.is_ok() {
            mv.carrying = None;
            return Ok(());
        }
        if matches!(r, Err(Error::ControlLost)) {
            // taken by force: the stack goes back once the controls are back
            return r;
        }
        // The rest goes back (also after a failed click: never leave a stack on the cursor).
        let held = self.with(|ctx| ctx.inventory().cursor().is_some()).await?;
        if held {
            self.click_in(
                h,
                Click::Pickup {
                    slot: from,
                    right: false,
                },
            )
            .await?;
        }
        mv.carrying = None;
        r
    }

    /// Puts exactly `count` matching items from the player part of the open screen into its
    /// window slot `to` (a furnace's fuel, an anvil's input, a crafting grid cell, a chest
    /// slot), taking them from as many stacks as needed, with [`Bot::move_items`].
    ///
    /// Fails with [`Error::NoSuchItem`] (none there), [`Error::NotEnough`] (fewer than
    /// `count` in total; nothing is moved then) and the errors of [`Bot::move_items`].
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// let furnace = bot.open_container(ghast_client::BlockPos::new(4, 64, 2)).await?;
    /// bot.put_item("coal", 1, 8).await?; // fuel
    /// bot.put_item("iron_ore", 0, 8).await?; // input
    /// # Ok(()) }
    /// ```
    pub async fn put_item(
        &self,
        item: impl Into<ItemMatch>,
        to: i16,
        count: i32,
    ) -> Result<(), Error> {
        let item = item.into();
        let label = item.to_string();
        let h = self.hold(Control::WINDOW).await?;
        let m = self
            .with(move |ctx| -> Result<Matcher, Error> {
                let m = Matcher::resolve(&item, ctx.version())?;
                let inv = ctx.inventory();
                if !inv.gui_open() {
                    return Err(Error::Click(ClickError::NoScreen));
                }
                let have: i32 = (inv.container_len()..inv.slot_count())
                    .filter_map(|i| inv.slot(i).filter(|s| m.matches(s)).map(Stack::count))
                    .sum();
                if have == 0 {
                    return Err(Error::NoSuchItem(label));
                }
                if have < count {
                    return Err(Error::NotEnough { have, want: count });
                }
                Ok(m)
            })
            .await??;
        let mut put = Putting {
            left: count,
            current: None,
            mv: Moving::new(self),
        };
        retry!(h, self.put_item_in(&h, &m, to, count, &mut put).await)
    }

    /// [`Bot::put_item`] inside a hold on WINDOW: safe between two moves. `put` keeps the
    /// progress over a loss (a move taken by force is finished first).
    async fn put_item_in(
        &self,
        h: &Hold,
        m: &Matcher,
        to: i16,
        count: i32,
        put: &mut Putting,
    ) -> Result<(), Error> {
        while put.left > 0 {
            let (from, k) = match put.current {
                Some(c) => c,
                None => {
                    let m2 = m.clone();
                    let next = self
                        .with(move |ctx| {
                            let inv = ctx.inventory();
                            (inv.container_len()..inv.slot_count())
                                .filter(|&i| i != usize::try_from(to).unwrap_or(usize::MAX))
                                .find_map(|i| {
                                    inv.slot(i)
                                        .filter(|s| m2.matches(s))
                                        .map(|s| (i as i16, s.count()))
                                })
                        })
                        .await?;
                    let Some((from, n)) = next else {
                        return Err(Error::NotEnough {
                            have: count - put.left,
                            want: count,
                        });
                    };
                    (from, n.min(put.left))
                }
            };
            put.current = Some((from, k));
            self.move_items_in(h, from, to, k, &mut put.mv).await?;
            put.current = None;
            put.mv = Moving::new(self);
            put.left -= k;
            if put.left > 0 {
                h.point(true).await?;
            }
        }
        Ok(())
    }

    /// Drops every matching stack from the hotbar and main inventory, one click per slot;
    /// returns how many items were dropped (not the ones the server gave back meanwhile).
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// let n = bot.toss("rotten_flesh").await?;
    /// # Ok(()) }
    /// ```
    pub async fn toss(&self, item: impl Into<ItemMatch>) -> Result<i32, Error> {
        let item = item.into();
        let h = self.hold(Control::WINDOW).await?;
        let m = {
            let item = item.clone();
            self.with(move |ctx| Matcher::resolve(&item, ctx.version()))
                .await??
        };
        let mut tossed = Vec::new();
        let mut screen = OwnScreen::new(self);
        retry!(h, self.toss_in(&h, &m, &mut tossed, &mut screen).await)
    }

    /// [`Bot::toss`] inside a hold on WINDOW: the inventory screen stays open between its
    /// drops, so none is a safe moment (`tossed`: the slots done and their counts; it and
    /// `screen` are kept over a forced loss).
    async fn toss_in(
        &self,
        h: &Hold,
        m: &Matcher,
        tossed: &mut Vec<(usize, i32)>,
        screen: &mut OwnScreen,
    ) -> Result<i32, Error> {
        let _quiet = h.quiet();
        self.ensure_screen(h, screen).await?;
        let r = async {
            loop {
                let m2 = m.clone();
                let done = tossed.clone();
                // the next stack, or how many items the server put back into the slots done
                let next = self
                    .with(move |ctx| {
                        let inv = ctx.inventory();
                        let count = |k: usize| {
                            inv.player(k)
                                .filter(|s| m2.matches(s))
                                .map_or(0, Stack::count)
                        };
                        (0..36)
                            .filter(|&k| count(k) > 0 && done.iter().all(|d| d.0 != k))
                            .find_map(|k| Some((k, inv.slot_of_player(k)?, count(k))))
                            .ok_or_else(|| done.iter().map(|&(k, n)| count(k).min(n)).sum::<i32>())
                    })
                    .await?;
                match next {
                    Ok((k, slot, n)) => {
                        self.click_in(h, Click::Drop { slot, all: true }).await?;
                        tossed.push((k, n));
                    }
                    Err(back) => return Ok(tossed.iter().map(|t| t.1).sum::<i32>() - back),
                }
            }
        }
        .await;
        if screen.open {
            self.close_in(h).await?;
            screen.open = false;
        }
        r
    }

    /// Opens the player inventory screen unless a GUI is open; `screen` is open if it opened
    /// it (or found one that a dropped helper left).
    async fn ensure_screen(&self, h: &Hold, screen: &mut OwnScreen) -> Result<(), Error> {
        let (gui, inventory) = self
            .with(|ctx| (ctx.inventory().gui_open(), ctx.inventory().inventory_open()))
            .await?;
        if gui {
            screen.open |= inventory && self.lock().take_screen_over();
            return Ok(());
        }
        for _ in 0..CLICK_WAIT {
            // from the closure on: a drop right after it finds the screen open
            screen.open = true;
            let r = h.with(|ctx| ctx.open_inventory()).await;
            screen.open = matches!(r, Ok(Ok(())));
            match r? {
                Ok(()) => {
                    // No click in the tick the 1.8 "open inventory" went out.
                    self.next_tick().await;
                    return Ok(());
                }
                Err(ClickRefused::Inventory(ClickError::SameTick | ClickError::Pending)) => {}
                Err(ClickRefused::Inventory(e)) => return Err(Error::Click(e)),
                Err(ClickRefused::Dead) => return Err(Error::Died),
                Err(_) => {}
            }
            self.next_tick().await;
        }
        Err(Error::Timeout)
    }

    /// Sends a window click in the open screen and waits for the server's confirm. Retries
    /// (one tick at a time) while the click must wait: the look is turning (clicks only
    /// while still), another click is in flight, or the same-tick packet rules forbid it.
    /// Fails with [`Error::Click`] for refusals that will not go away (no screen, invalid
    /// slot, unpredictable result), [`Error::ClickRejected`] or [`Error::ClickTimedOut`].
    ///
    /// ```no_run
    /// use ghast_client::inventory::Click;
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// bot.click(Click::QuickMove { slot: 0, right: false }).await?; // shift-click slot 0
    /// # Ok(()) }
    /// ```
    pub async fn click(&self, click: Click) -> Result<(), Error> {
        let h = self.hold(Control::WINDOW).await?;
        retry!(h, self.click_in(&h, click).await)
    }

    /// [`Bot::click`] inside a hold on WINDOW: safe while the click waits for its turn; once
    /// it is out, its confirm is waited for whatever happens to the hold.
    pub(crate) async fn click_in(&self, h: &Hold, click: Click) -> Result<(), Error> {
        let start = self.tick();
        let (ticket, sent) = loop {
            match h
                .with(move |ctx| ctx.click(click).map(|t| (t, ctx.tick())))
                .await?
            {
                Ok(t) => break t,
                Err(ClickRefused::Inventory(
                    e @ (ClickError::NoScreen
                    | ClickError::InvalidSlot
                    | ClickError::InvalidButton
                    | ClickError::Unpredictable
                    | ClickError::WindowOpen),
                )) => return Err(Error::Click(e)),
                Err(ClickRefused::Dead) => return Err(Error::Died),
                Err(_) => {}
            }
            if self.tick().saturating_sub(start) > CLICK_WAIT {
                return Err(Error::Timeout);
            }
            self.next_tick().await;
            h.point(true).await?;
        };
        if ticket.window_id < 0 {
            // the 26.x creative screen: its packets are applied as sent, no result follows
            return Ok(());
        }
        // The confirm arrives in a later tick's events (the inventory times out after 40), which
        // the executor keeps: this read may be a tick late.
        loop {
            self.next_tick().await;
            self.with(|_| ()).await?;
            match self.click_outcome(ticket, sent) {
                Some(ClickOutcome::Accepted) => return Ok(()),
                Some(ClickOutcome::Rejected) => return Err(Error::ClickRejected),
                Some(_) => return Err(Error::ClickTimedOut),
                None => {}
            }
            if self.tick().saturating_sub(start) > CLICK_WAIT + 60 {
                return Err(Error::ClickTimedOut);
            }
        }
    }

    /// Closes the open GUI (container or inventory screen).
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// bot.close_window().await?;
    /// # Ok(()) }
    /// ```
    pub async fn close_window(&self) -> Result<(), Error> {
        let h = self.hold(Control::WINDOW).await?;
        retry!(h, self.close_in(&h).await)
    }

    /// Puts a stack held on the cursor back into the player's inventory: onto a stack of the
    /// same item with room first, else into an empty slot (more clicks when one stack takes
    /// only part of it). Does nothing when the cursor is empty. Fails with
    /// [`Error::CursorHeld`] when the inventory has no room for it, and with the click errors.
    ///
    /// With plugins: an owner that takes the windows from another owner (by force, or as an
    /// urgent owner while a container is open) and closes the window should call this first:
    /// a window closed with a stack on the cursor throws the stack on the ground.
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// bot.stow_cursor().await?;
    /// bot.close_window().await?;
    /// # Ok(()) }
    /// ```
    pub async fn stow_cursor(&self) -> Result<(), Error> {
        let h = self.hold(Control::WINDOW).await?;
        retry!(h, self.stow_cursor_in(&h).await)
    }

    /// [`Bot::stow_cursor`] inside a hold on WINDOW.
    async fn stow_cursor_in(&self, h: &Hold) -> Result<(), Error> {
        let _quiet = h.quiet();
        // each click empties the cursor or fills a stack: bounded by the slots
        for _ in 0..=36 {
            let target = h
                .with(|ctx| {
                    let inv = ctx.inventory();
                    let c = inv.cursor()?;
                    let max = c.max_stack_size(inv.version());
                    let fits = |k: usize| {
                        inv.player(k)
                            .is_some_and(|s| s.same_item(c) && s.count() < max)
                    };
                    let k = (0..36)
                        .find(|&k| fits(k))
                        .or_else(|| (0..36).find(|&k| inv.player(k).is_none()));
                    Some(k.and_then(|k| inv.slot_of_player(k)))
                })
                .await?;
            match target {
                None => return Ok(()),
                Some(None) => return Err(Error::CursorHeld),
                Some(Some(slot)) => {
                    self.click_in(h, Click::Pickup { slot, right: false })
                        .await?;
                }
            }
        }
        Err(Error::CursorHeld)
    }

    /// [`Bot::close_window`] inside a hold on WINDOW.
    async fn close_in(&self, h: &Hold) -> Result<(), Error> {
        for _ in 0..CLICK_WAIT {
            match h
                .with(|ctx| {
                    if !ctx.inventory().gui_open() {
                        return Ok(());
                    }
                    ctx.close_window()
                })
                .await?
            {
                Ok(()) => return Ok(()),
                Err(ClickRefused::Inventory(ClickError::SameTick | ClickError::Pending)) => {}
                Err(ClickRefused::Inventory(e)) => return Err(Error::Click(e)),
                Err(_) => {}
            }
            self.next_tick().await;
            h.point(true).await?;
        }
        Err(Error::Timeout)
    }

    /// Right-clicks the container at `pos` (chest, furnace, ...) and waits for its window and
    /// what is in it (up to 40 ticks more; a window whose contents never come is returned too).
    /// While the client still has air there it waits up to 20 ticks for the block (one
    /// placed a moment ago may not have arrived yet), then fails with [`Error::NoBlock`];
    /// [`Error::NotLoaded`] when its chunk is not loaded. With plugins, the windows stay this
    /// owner's until the container is closed: another owner's window helpers wait for that.
    /// Only an urgent owner (`Priority::URGENT`, e.g. eating at low health) gets
    /// them earlier: at the next tick in which the cursor is empty and no click is in
    /// flight. It may close the container then (it should put a stack it left on the cursor
    /// back first, see [`Bot::stow_cursor`]); this owner's window helpers then fail as when the
    /// server closes the window ([`Error::NoWindow`], [`Error::Click`] with
    /// [`ClickError::NoScreen`]), and nothing they moved is lost.
    ///
    /// Fails with [`Error::Timeout`] when no window came within 40 ticks. A server that lags
    /// longer opens it later, and nobody closes it then: the client cannot tell it from a menu
    /// the server opens on its own ([`Bot::open_window`], [`Bot::close_window`]). The same
    /// holds for a window that comes after an [`Error::Teleported`].
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// if let Some(pos) = bot.find_block("chest", 5.0).await? {
    ///     let chest = bot.open_container(pos).await?;
    ///     bot.deposit("cobblestone", None).await?;
    ///     bot.close_window().await?;
    /// }
    /// # Ok(()) }
    /// ```
    pub async fn open_container(&self, pos: BlockPos) -> Result<Container, Error> {
        let mark = self.mark();
        let h = self
            .hold(Control::LOOK | Control::HANDS | Control::WINDOW)
            .await?;
        retry!(h, self.open_container_in(&h, pos, mark).await)
    }

    async fn open_container_in(
        &self,
        h: &Hold,
        pos: BlockPos,
        mark: Mark,
    ) -> Result<Container, Error> {
        if self.with(|ctx| ctx.inventory().gui_open()).await? {
            self.close_in(h).await?;
        }
        // A block placed a moment ago (a lagging server) may not have reached us yet: wait
        // for it a little instead of failing to aim at air.
        let mut waited = 0;
        loop {
            let air = self
                .with(move |ctx| {
                    ctx.world()
                        .block_query(pos.x, pos.y, pos.z)
                        .map(|b| b.air)
                        .ok_or(Error::NotLoaded(pos))
                })
                .await??;
            if !air {
                break;
            }
            if waited == 20 {
                return Err(Error::NoBlock(pos));
            }
            waited += 1;
            self.next_tick().await;
            self.check(mark)?;
            h.point(true).await?;
        }
        self.activate_block_in(h, pos, mark).await?;
        // Only reads from here: the click is out, nothing starts over now.
        for _ in 0..40 {
            self.next_tick().await;
            self.check(mark)?;
            let w = self
                .with(|ctx| {
                    let inv = ctx.inventory();
                    inv.window().map(|w| {
                        let c = Container {
                            id: w.id(),
                            kind: w.kind(),
                            slots: inv.container_len(),
                        };
                        (c, w.contents_received())
                    })
                })
                .await?;
            if let Some((c, mut synced)) = w {
                // The owner keeps WINDOW while the container is open.
                self.keep_window(c.id).await?;
                // The contents come right after the open packet, most often in the same tick:
                // later when the link delays them.
                let mut waited = 0;
                while !synced && waited < 40 {
                    self.next_tick().await;
                    waited += 1;
                    let id = c.id;
                    synced = self
                        .with(move |ctx| {
                            let w = ctx.inventory().window();
                            w.is_none_or(|w| w.id() != id || w.contents_received())
                        })
                        .await?;
                }
                if waited == 0 {
                    self.next_tick().await;
                }
                return Ok(c);
            }
        }
        Err(Error::Timeout)
    }

    /// Keeps a lease on WINDOW for this owner while window `id` is open (released by the
    /// executor once it is closed).
    async fn keep_window(&self, id: i32) -> Result<(), Error> {
        let lease = self.lease(Control::WINDOW).await?;
        let old = self.lock().window_lease.replace((id, lease));
        // dropped outside the lock (its drop locks)
        drop(old);
        Ok(())
    }

    /// The open container's slots (index, stack copy), container part only.
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// for (slot, stack) in bot.container_items().await? {
    ///     println!("{slot}: {} x{}", stack.id(), stack.count());
    /// }
    /// # Ok(()) }
    /// ```
    pub async fn container_items(&self) -> Result<Vec<(usize, Stack)>, Error> {
        self.with(|ctx| {
            let inv = ctx.inventory();
            if inv.window().is_none() {
                return Err(Error::NoWindow);
            }
            Ok((0..inv.container_len())
                .filter_map(|i| inv.slot(i).map(|s| (i, s.clone())))
                .collect())
        })
        .await?
    }

    /// Shift-clicks matching stacks from the player part of the open container into it,
    /// whole stacks, until at least `max` items moved (`None`: all). Returns how many items
    /// left the player inventory. An item the container has no room for or does not take (a
    /// shulker box in a shulker box) is left behind, the others go on.
    ///
    /// Fails with [`Error::NoWindow`] when no container is open, also when it is closed in
    /// the middle (by the server, or by an urgent owner with plugins: see
    /// [`Bot::open_container`]); the same holds for [`Bot::withdraw`] and the click helpers.
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// let moved = bot.deposit("cobblestone", Some(128)).await?;
    /// # Ok(()) }
    /// ```
    pub async fn deposit(
        &self,
        item: impl Into<ItemMatch>,
        max: Option<i32>,
    ) -> Result<i32, Error> {
        self.transfer(item.into(), max, true).await
    }

    /// Shift-clicks matching stacks from the open container into the player inventory,
    /// whole stacks, until at least `max` items moved (`None`: all). Returns how many items
    /// arrived.
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// let got = bot.withdraw("bread", Some(16)).await?;
    /// # Ok(()) }
    /// ```
    pub async fn withdraw(
        &self,
        item: impl Into<ItemMatch>,
        max: Option<i32>,
    ) -> Result<i32, Error> {
        self.transfer(item.into(), max, false).await
    }

    async fn transfer(
        &self,
        item: ItemMatch,
        max: Option<i32>,
        deposit: bool,
    ) -> Result<i32, Error> {
        let h = self.hold(Control::WINDOW).await?;
        let m = self
            .with(move |ctx| -> Result<(Matcher, i32), Error> {
                let m = Matcher::resolve(&item, ctx.version())?;
                if ctx.inventory().window().is_none() {
                    return Err(Error::NoWindow);
                }
                let n = ctx.inventory().count(|s| m.matches(s));
                Ok((m, n))
            })
            .await??;
        let (m, start) = m;
        let mut t = Transfer {
            start,
            moved: 0,
            tried: Vec::new(),
            full: Vec::new(),
            regained: false,
        };
        retry!(h, {
            let r = self.transfer_in(&h, &m, max, deposit, &mut t).await;
            t.regained = true;
            r
        })
    }

    /// [`Bot::deposit`] / [`Bot::withdraw`] inside a hold on WINDOW: safe between two
    /// shift-clicks (unless the container was opened by [`Bot::open_container`], which keeps
    /// WINDOW until it is closed). `t` keeps the progress over a loss.
    async fn transfer_in(
        &self,
        h: &Hold,
        m: &Matcher,
        max: Option<i32>,
        deposit: bool,
        t: &mut Transfer,
    ) -> Result<i32, Error> {
        if t.regained {
            // another owner may have changed the inventory meanwhile: count from here
            let m3 = m.clone();
            let now = self
                .with(move |ctx| ctx.inventory().count(|s| m3.matches(s)))
                .await?;
            t.start = if deposit {
                now + t.moved
            } else {
                now - t.moved
            };
            t.regained = false;
        }
        let Transfer {
            start,
            moved,
            tried,
            full,
            ..
        } = t;
        let start = *start;
        while max.is_none_or(|x| *moved < x) {
            let m2 = m.clone();
            let skip = tried.clone();
            let failed = full.clone();
            let next = self
                .with(move |ctx| -> Result<Option<(i16, Stack)>, Error> {
                    let inv = ctx.inventory();
                    if inv.window().is_none() {
                        return Err(Error::NoWindow);
                    }
                    let n = inv.container_len();
                    let (theirs, ours) = (0..n, n..inv.slot_count());
                    let (range, other) = if deposit {
                        (ours, theirs)
                    } else {
                        (theirs, ours)
                    };
                    let room = |s: &Stack| {
                        other.clone().any(|i| {
                            inv.slot(i).is_none_or(|o| {
                                o.same_item(s) && o.count() < o.max_stack_size(inv.version())
                            })
                        })
                    };
                    let worth = |s: &Stack| {
                        failed.is_empty() || !failed.iter().any(|f| f.same_item(s)) && room(s)
                    };
                    Ok(range
                        .map(|i| i as i16)
                        .filter(|i| !skip.contains(i))
                        .find_map(|i| {
                            let s = inv.slot(i as usize)?;
                            (m2.matches(s) && worth(s)).then(|| (i, s.clone()))
                        }))
                })
                .await??;
            let Some((slot, stack)) = next else { break };
            self.click_in(h, Click::QuickMove { slot, right: false })
                .await?;
            tried.push(slot);
            let m3 = m.clone();
            let now = self
                .with(move |ctx| ctx.inventory().count(|s| m3.matches(s)))
                .await?;
            let delta = if deposit { start - now } else { now - start };
            if delta == *moved {
                full.push(stack);
            }
            *moved = delta;
            if max.is_none_or(|x| *moved < x) {
                h.point(true).await?;
            }
        }
        Ok(*moved)
    }
}

/// The inventory screen a helper opened (`open`), kept over a forced loss. A helper dropped
/// before it closed it (a timeout, an abort) leaves it to the executor to close.
pub(crate) struct OwnScreen {
    bot: Bot,
    open: bool,
}

impl OwnScreen {
    pub(crate) fn new(bot: &Bot) -> Self {
        OwnScreen {
            bot: bot.clone(),
            open: false,
        }
    }
}

impl Drop for OwnScreen {
    fn drop(&mut self) {
        if self.open {
            self.bot.leave(Leftover::Screen);
        }
    }
}

/// A hold on WINDOW a helper took on top of its own when it found it needs clicks
/// (`None`: its own hold has WINDOW).
struct WindowHold(Option<Hold>);

impl WindowHold {
    fn get<'a>(&'a self, own: &'a Hold) -> &'a Hold {
        self.0.as_ref().unwrap_or(own)
    }
}

/// The progress of [`Bot::move_items`] kept over a forced loss. Dropped with a stack on the
/// cursor, it leaves it to the executor to put it back.
struct Moving {
    bot: Bot,
    /// Items that arrived in the target slot.
    delivered: i32,
    /// The slot whose stack may be on the cursor.
    carrying: Option<i16>,
}

impl Moving {
    fn new(bot: &Bot) -> Self {
        Moving {
            bot: bot.clone(),
            delivered: 0,
            carrying: None,
        }
    }
}

impl Drop for Moving {
    fn drop(&mut self) {
        if let Some(from) = self.carrying {
            let window = self.bot.open_window();
            self.bot.leave(Leftover::Cursor { window, from });
        }
    }
}

/// The progress of [`Bot::put_item`] kept over a loss.
struct Putting {
    left: i32,
    /// The move under way (from, count).
    current: Option<(i16, i32)>,
    mv: Moving,
}

/// The progress of [`Bot::deposit`] / [`Bot::withdraw`] kept over a loss.
struct Transfer {
    /// The matching items in the inventory before (rebased after a loss).
    start: i32,
    moved: i32,
    tried: Vec<i16>,
    /// Stacks that found no room. Once there is one, no stack like them is tried again (an empty
    /// slot may be a saddle's or a fuel slot), and another item, once, when the other side has an
    /// empty slot or a part stack of it.
    full: Vec<Stack>,
    /// The controls were lost since the last attempt.
    regained: bool,
}

#[cfg(all(test, feature = "v1_12_2", feature = "v1_16_5"))]
mod tests {
    use super::*;

    #[test]
    fn sub_versions_use_their_rows_tables() {
        for (sub, row) in [
            (GameVersion::V1_12_1, GameVersion::V1_12_2),
            (GameVersion::V1_16_2, GameVersion::V1_16_5),
            (GameVersion::V1_16_3, GameVersion::V1_16_5),
        ] {
            let id = item_id(row, "diamond_pickaxe");
            assert!(id.is_some());
            assert_eq!(item_id(sub, "diamond_pickaxe"), id);
            assert_eq!(item_name(sub, id.unwrap()), "diamond_pickaxe");
            assert_eq!(
                crate::Block::new(sub, 1 << 4).name(),
                crate::Block::new(row, 1 << 4).name()
            );
        }
    }
}

#[cfg(all(test, feature = "v26_4"))]
mod tests_26_4 {
    use super::*;

    /// 26.4 renumbered items and blocks: the helpers read 26.4's own tables.
    #[test]
    fn new_items_and_blocks_resolve() {
        // 26.4.1 has 26.4's tables.
        for v in [GameVersion::V26_4, GameVersion::V26_4_1] {
            for name in ["packed_ice_bricks", "icicle", "diamond_pickaxe", "stone"] {
                let id = item_id(v, name).unwrap_or_else(|| panic!("{name}: no {v} item"));
                assert_eq!(item_name(v, id), name);
                assert_eq!(
                    id,
                    i32::from(ghast_data::v26_4::Item::from_name(name).unwrap().id())
                );
            }
            for spec in ["packed_ice_bricks", "calcite_slab", "poplar_door", "stone"] {
                let s = ghast_data::v26_4::BlockState::parse(spec).expect(spec);
                assert_eq!(crate::Block::new(v, u32::from(s.id())).name(), spec);
            }
        }
    }
}

#[cfg(all(test, feature = "v26_3"))]
mod tests_26_3 {
    use super::*;

    /// 26.3 renumbered items and blocks: the helpers read 26.3's own tables.
    #[test]
    fn new_items_and_blocks_resolve() {
        let v = GameVersion::V26_3;
        for name in ["poplar_planks", "poplar_door", "diamond_pickaxe", "stone"] {
            let id = item_id(v, name).unwrap_or_else(|| panic!("{name}: no 26.3 item"));
            assert_eq!(item_name(v, id), name);
            assert_eq!(
                id,
                i32::from(ghast_data::v26_3::Item::from_name(name).unwrap().id())
            );
        }
        for spec in [
            "poplar_door",
            "poplar_fence_gate",
            "shelf_mushroom",
            "stone",
        ] {
            let s = ghast_data::v26_3::BlockState::parse(spec).expect(spec);
            assert_eq!(crate::Block::new(v, u32::from(s.id())).name(), spec);
        }
    }

    #[cfg(feature = "v26_4")]
    #[test]
    fn ids_differ_from_26_4() {
        // 26.4 added items before diamond_pickaxe: 26.4's own table, not 26.3's.
        let a = item_id(GameVersion::V26_3, "diamond_pickaxe");
        let b = item_id(GameVersion::V26_4, "diamond_pickaxe");
        assert!(a.is_some() && b.is_some());
        assert_ne!(a, b);
        assert_eq!(item_id(GameVersion::V26_3, "packed_ice_bricks"), None);
    }

    #[cfg(feature = "v26_2")]
    #[test]
    fn ids_differ_from_26_2() {
        // Same name, different ids: no table is shared by accident.
        let a = item_id(GameVersion::V26_2, "diamond_pickaxe");
        let b = item_id(GameVersion::V26_3, "diamond_pickaxe");
        assert!(a.is_some() && b.is_some());
        assert_eq!(item_id(GameVersion::V26_2, "poplar_planks"), None);
    }
}
