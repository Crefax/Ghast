//! Hands: dig, place, activate blocks, use items.

use ghast_client::common::UseEvent;
use ghast_client::hands::{BlockHit, Button, PressOutcome};
use ghast_client::{BlockPos, Buttons, Face, GameMode, TickContext};

use crate::control::{Control, Hold, Keys, Release, retry};
use crate::executor::Mark;
use crate::{Bot, Error};

/// Options of [`Bot::dig_with`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct DigOptions {
    /// Select the hotbar slot that digs fastest first (default on; only `select_slot`, no
    /// clicks). See [`Bot::equip_for_block`] to bring a tool from the main inventory.
    pub best_tool: bool,
    /// The face to dig from (default: the most visible one).
    pub face: Option<Face>,
    /// Give up after this many ticks (default: twice the vanilla dig time + 2 s).
    pub timeout: Option<u64>,
    /// First bring a faster tool from the main inventory into the hotbar, as
    /// [`Bot::equip_for_block`] does (default off: one number-key click in the inventory
    /// screen when a faster tool is there; skipped in creative).
    pub from_inventory: bool,
}

impl Default for DigOptions {
    fn default() -> Self {
        DigOptions {
            best_tool: true,
            face: None,
            timeout: None,
            from_inventory: false,
        }
    }
}

impl DigOptions {
    /// Whether to bring a faster tool from the main inventory first
    /// ([`DigOptions::from_inventory`](DigOptions#structfield.from_inventory)).
    ///
    /// ```
    /// let o = ghast_ext::DigOptions::default().from_inventory(true);
    /// ```
    #[must_use]
    pub const fn from_inventory(mut self, on: bool) -> Self {
        self.from_inventory = on;
        self
    }

    /// Whether to select the fastest hotbar tool first.
    ///
    /// ```
    /// let o = ghast_ext::DigOptions::default().best_tool(false);
    /// ```
    #[must_use]
    pub const fn best_tool(mut self, on: bool) -> Self {
        self.best_tool = on;
        self
    }

    /// The face to dig from.
    ///
    /// ```
    /// let o = ghast_ext::DigOptions::default().face(ghast_client::Face::Up);
    /// ```
    #[must_use]
    pub const fn face(mut self, face: Face) -> Self {
        self.face = Some(face);
        self
    }

    /// Time limit in ticks.
    ///
    /// ```
    /// let o = ghast_ext::DigOptions::default().timeout(400);
    /// ```
    #[must_use]
    pub const fn timeout(mut self, ticks: u64) -> Self {
        self.timeout = Some(ticks);
        self
    }
}

/// The hotbar slot that digs `pos` fastest (the held slot on a tie) and its speed.
pub(crate) fn best_hotbar_tool(ctx: &TickContext<'_>, pos: BlockPos) -> (u8, f32) {
    let held = ctx.held_slot();
    let speed = |k: u8| {
        ctx.dig_speed(pos, ctx.inventory().hotbar(usize::from(k)))
            .unwrap_or(0.0)
    };
    let mut best = (held, speed(held));
    for k in 0..9u8 {
        let s = speed(k);
        if s > best.1 {
            best = (k, s);
        }
    }
    best
}

/// Ticks to break at `speed` progress per tick (vanilla sums f32 progress up to 1).
fn dig_ticks(speed: f32) -> u64 {
    if speed <= 0.0 {
        return u64::MAX;
    }
    let mut p = 0.0f32;
    let mut n = 0u64;
    while p < 1.0 && n < 100_000 {
        p += speed;
        n += 1;
    }
    n
}

/// The last item use step of a tick, as [`Bot::consume`] reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UseEnd {
    Started,
    /// The server finished the use (entity status 9).
    Finished,
    /// Released, or ended without a release or a finish.
    Cut,
}

/// The last of the tick's item use steps (`None`: no step this tick).
fn use_steps(steps: &[UseEvent]) -> Option<UseEnd> {
    steps.last().map(|s| match s {
        UseEvent::Started { .. } => UseEnd::Started,
        UseEvent::Finished { .. } => UseEnd::Finished,
        _ => UseEnd::Cut,
    })
}

impl Bot {
    /// Digs the block at `pos`: selects the fastest hotbar tool, turns until the server
    /// has the crosshair on the block (aim first), then holds the left button for the
    /// vanilla dig time (tool, efficiency, haste / fatigue, water, not on ground) and
    /// releases it once the block is gone. The player should stand still meanwhile.
    ///
    /// Fails with [`Error::NothingToDig`] (air), [`Error::Unbreakable`],
    /// [`Error::OutOfReach`], [`Error::LostTarget`], [`Error::Teleported`] /
    /// [`Error::Died`] or [`Error::Timeout`]. The client predicts the broken block as air;
    /// if the server disagrees it sends the block back (see [`Bot::block_at`]).
    ///
    /// ```no_run
    /// use ghast_client::BlockPos;
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// bot.dig(BlockPos::new(2, 64, 0)).await?;
    /// # Ok(()) }
    /// ```
    pub async fn dig(&self, pos: BlockPos) -> Result<(), Error> {
        self.dig_with(pos, DigOptions::default()).await
    }

    /// [`Bot::dig`] with options.
    ///
    /// ```no_run
    /// use ghast_client::{BlockPos, Face};
    /// use ghast_ext::DigOptions;
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// bot.dig_with(BlockPos::new(2, 64, 0), DigOptions::default().best_tool(false).face(Face::Up)).await?;
    /// # Ok(()) }
    /// ```
    pub async fn dig_with(&self, pos: BlockPos, opts: DigOptions) -> Result<(), Error> {
        let mark = self.mark();
        let window = opts.from_inventory && self.game_mode() != GameMode::Creative;
        let controls = if window {
            Control::LOOK | Control::HANDS | Control::WINDOW
        } else {
            Control::LOOK | Control::HANDS
        };
        let h = self.hold(controls).await?;
        // After a loss the dig starts over: the tool (the other owner may have changed the
        // held slot), the aim and the progress.
        let mut screen = false;
        retry!(
            h,
            self.dig_in(&h, pos, opts, window, mark, &mut screen).await
        )
    }

    async fn dig_in(
        &self,
        h: &Hold,
        pos: BlockPos,
        opts: DigOptions,
        window: bool,
        mark: Mark,
        screen: &mut bool,
    ) -> Result<(), Error> {
        if window {
            // Errors (not loaded) are the same as the checks below give.
            self.equip_for_block_in(h, pos, screen).await?;
        }
        // Check and pick the tool.
        let (original, ticks) = h
            .with(move |ctx| -> Result<(u32, u64), Error> {
                let raw = ctx
                    .world()
                    .raw_block(pos.x, pos.y, pos.z)
                    .ok_or(Error::NotLoaded(pos))?;
                let q = ctx
                    .world()
                    .block_query(pos.x, pos.y, pos.z)
                    .ok_or(Error::NotLoaded(pos))?;
                if q.air {
                    return Err(Error::NothingToDig(pos));
                }
                if ctx.game_mode() == GameMode::Creative {
                    return Ok((raw, 1));
                }
                if q.hardness < 0.0 {
                    return Err(Error::Unbreakable(pos));
                }
                let speed = if opts.best_tool {
                    let (slot, speed) = best_hotbar_tool(ctx, pos);
                    ctx.select_slot(slot);
                    speed
                } else {
                    ctx.dig_speed(pos, ctx.inventory().held()).unwrap_or(0.0)
                };
                if speed <= 0.0 {
                    return Err(Error::Unbreakable(pos));
                }
                Ok((raw, dig_ticks(speed)))
            })
            .await??;
        let limit = opts
            .timeout
            .unwrap_or_else(|| ticks.saturating_mul(2).saturating_add(40));
        // Aim first: the server judges the dig with the sent look.
        self.look_at_block_in(h, pos, opts.face, mark).await?;
        // Hold left until the block changes.
        let mut release = Release::buttons(h);
        let start = self.tick();
        let mut off_ticks = 0u32;
        loop {
            let state = h
                .with(move |ctx| {
                    let now = ctx.world().raw_block(pos.x, pos.y, pos.z);
                    if now != Some(original) {
                        ctx.set_buttons(Buttons::default());
                        return Some(true);
                    }
                    let on = ctx.target().is_some_and(|t| t.pos == pos);
                    ctx.set_buttons(Buttons {
                        left: on,
                        right: false,
                    });
                    on.then_some(false)
                })
                .await?;
            match state {
                Some(true) => break,
                Some(false) => off_ticks = 0,
                None => {
                    off_ticks += 1;
                    if off_ticks > 10 {
                        return Err(Error::LostTarget(pos));
                    }
                }
            }
            if self.tick().saturating_sub(start) > limit {
                return Err(Error::Timeout);
            }
            self.next_tick().await;
            self.check(mark)?;
            // giving up a dig half done is harmless: it starts over
            h.point(true).await?;
        }
        release.disarm();
        Ok(())
    }

    /// Places the held block against `against`'s `face` (the new block goes to
    /// `face.offset(against)`): turns until the server has the crosshair on that face, sends
    /// the right click at the crosshair's hit point, and waits until the block appears. A
    /// block that takes more of itself in place (a slab on a slab of its kind, candles, sea
    /// pickles, snow layers, turtle eggs) may merge into `against` instead, as in vanilla: a
    /// change there counts as placed too (and an occupied target is no error then).
    ///
    /// Fails with [`Error::NoSupport`] (air), [`Error::Occupied`] (the target is not air /
    /// liquid, or the player stands in it), [`Error::WouldActivate`] (a chest, door, ... :
    /// the click would use it), [`Error::NothingHeld`], [`Error::OutOfReach`],
    /// [`Error::NotPlaced`] (the server refused) and the usual interrupts.
    ///
    /// ```no_run
    /// use ghast_client::{BlockPos, Face};
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// bot.equip("cobblestone").await?;
    /// bot.place(BlockPos::new(2, 63, 0), Face::Up).await?; // on top of the block at y 63
    /// # Ok(()) }
    /// ```
    pub async fn place(&self, against: BlockPos, face: Face) -> Result<(), Error> {
        let mark = self.mark();
        let h = self.hold(Control::LOOK | Control::HANDS).await?;
        retry!(h, self.place_in(&h, against, face, mark).await)
    }

    async fn place_in(
        &self,
        h: &Hold,
        against: BlockPos,
        face: Face,
        mark: Mark,
    ) -> Result<(), Error> {
        let target = face.offset(against);
        let (before, before_against) = self
            .with(move |ctx| -> Result<(Option<u32>, Option<u32>), Error> {
                let w = ctx.world();
                let s = w
                    .block_query(against.x, against.y, against.z)
                    .ok_or(Error::NotLoaded(against))?;
                if s.air {
                    return Err(Error::NoSupport(against));
                }
                if s.activates && !ctx.pose().sneaking {
                    return Err(Error::WouldActivate(against));
                }
                let Some(held) = ctx.inventory().held() else {
                    return Err(Error::NothingHeld);
                };
                let raw_against = w.raw_block(against.x, against.y, against.z);
                // A block that takes more of itself in place (a slab on a slab, candles, sea
                // pickles, snow layers, turtle eggs): the click may change `against` instead.
                let item = crate::items::item_name(ctx.version(), held.id());
                let merges = raw_against.is_some_and(|r| {
                    !item.is_empty() && crate::Block::new(ctx.version(), r).name() == item
                });
                let t = w
                    .block_query(target.x, target.y, target.z)
                    .ok_or(Error::NotLoaded(target))?;
                let raw = w.raw_block(target.x, target.y, target.z);
                let liquid = raw.is_some_and(|r| crate::Block::new(ctx.version(), r).is_liquid());
                if !t.air && !liquid {
                    if merges {
                        return Ok((raw, raw_against));
                    }
                    return Err(Error::Occupied(target));
                }
                // The player's box (0.6 x 1.8) must not overlap the new block.
                let p = ctx.pose().pos;
                let (tx, ty, tz) = (
                    f64::from(target.x),
                    f64::from(target.y),
                    f64::from(target.z),
                );
                if p.x + 0.3 > tx
                    && p.x - 0.3 < tx + 1.0
                    && p.y + 1.8 > ty
                    && p.y < ty + 1.0
                    && p.z + 0.3 > tz
                    && p.z - 0.3 < tz + 1.0
                    && !merges
                {
                    return Err(Error::Occupied(target));
                }
                Ok((raw, raw_against))
            })
            .await??;
        let hit = self.look_at_block_in(h, against, Some(face), mark).await?;
        self.click_face(h, against, face, hit, mark).await?;
        // Wait for the server's block change (in the target, or in `against` when the
        // placement merged into it). Only reads: the click is out, nothing starts over now.
        for _ in 0..20 {
            self.next_tick().await;
            self.check(mark)?;
            let now = self
                .with(move |ctx| {
                    let w = ctx.world();
                    (
                        w.raw_block(target.x, target.y, target.z),
                        w.raw_block(against.x, against.y, against.z),
                    )
                })
                .await?;
            if now.0 != before || now.1 != before_against {
                return Ok(());
            }
        }
        Err(Error::NotPlaced(target))
    }

    /// Right-clicks `pos` (opens a chest, flips a lever, uses a door, ...): turns until the
    /// server has the crosshair on the block, then sends the click. Returns once it was sent;
    /// see [`Bot::open_container`] to wait for a window.
    ///
    /// ```no_run
    /// use ghast_client::BlockPos;
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// bot.activate_block(BlockPos::new(5, 64, 5)).await?; // a lever
    /// # Ok(()) }
    /// ```
    pub async fn activate_block(&self, pos: BlockPos) -> Result<(), Error> {
        let mark = self.mark();
        let h = self.hold(Control::LOOK | Control::HANDS).await?;
        retry!(h, self.activate_block_in(&h, pos, mark).await)
    }

    /// [`Bot::activate_block`] inside a hold on LOOK and HANDS.
    pub(crate) async fn activate_block_in(
        &self,
        h: &Hold,
        pos: BlockPos,
        mark: Mark,
    ) -> Result<(), Error> {
        let hit = self.look_at_block_in(h, pos, None, mark).await?;
        self.click_face(h, pos, hit.face, hit, mark).await
    }

    /// Sends `place` once the sent crosshair is on (`pos`, `face`), retrying a few ticks.
    async fn click_face(
        &self,
        h: &Hold,
        pos: BlockPos,
        face: Face,
        hit: BlockHit,
        mark: Mark,
    ) -> Result<(), Error> {
        for _ in 0..10 {
            let sent = h
                .with(move |ctx| {
                    // The hit point of the crosshair as the server will compute it.
                    let h = ctx
                        .target()
                        .filter(|t| t.pos == pos && t.face == face)
                        .map_or(hit.hit, |t| t.hit);
                    ctx.place(pos, face, h)
                })
                .await?;
            if sent {
                return Ok(());
            }
            self.next_tick().await;
            self.check(mark)?;
            h.point(true).await?;
        }
        Err(Error::OutOfReach(pos))
    }

    /// Uses the held item until it is done: eats / drinks (food needs a non-full food bar;
    /// golden apples always), with the right button held until the server ends the use.
    /// Fails with [`Error::NotHungry`] for food at a full food bar in survival / adventure
    /// (checked before the click), [`Error::CannotUse`] when the use does not start (an item
    /// that is not used by holding the button, or the use refused), [`Error::Timeout`] when
    /// it does not end within 100 ticks (a shield, a bow: not consumed), and
    /// [`Error::UseInterrupted`] when the use started but ended without the server's finish
    /// (the held slot changed, the stack was replaced or left the hand, a spectator switch on
    /// 26.x, a respawn): Ok means the server finished the use. Look away from
    /// containers / doors first (the right click would use them; checked:
    /// [`Error::WouldActivate`]). With plugins, the hands are not handed to another owner
    /// while eating (only by force after the yield limit; the eating then starts over).
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// if bot.health().food < 18 {
    ///     bot.equip("bread").await?;
    ///     bot.consume().await?;
    /// }
    /// # Ok(()) }
    /// ```
    pub async fn consume(&self) -> Result<(), Error> {
        let mark = self.mark();
        let h = self.hold(Control::HANDS).await?;
        // No safe moment while eating: the hands go to another owner before or after (a
        // forced take stops the use, and the eating starts over).
        retry!(h, self.consume_in(&h, mark).await)
    }

    async fn consume_in(&self, h: &Hold, mark: Mark) -> Result<(), Error> {
        let before = h
            .with(|ctx| -> Result<u64, Error> {
                let held = ctx.inventory().held().ok_or(Error::NothingHeld)?;
                let Some(facts) = ctx.item_facts(held).filter(|f| f.usable) else {
                    return Err(Error::CannotUse);
                };
                if facts.food
                    && !facts.always_edible
                    && ctx.health().food >= 20
                    && matches!(ctx.game_mode(), GameMode::Survival | GameMode::Adventure)
                {
                    return Err(Error::NotHungry);
                }
                if let Some(t) = ctx.target()
                    && ctx
                        .world()
                        .block_query(t.pos.x, t.pos.y, t.pos.z)
                        .is_some_and(|b| b.activates)
                {
                    return Err(Error::WouldActivate(t.pos));
                }
                ctx.set_buttons(Buttons {
                    left: false,
                    right: true,
                });
                Ok(ctx.uses_finished())
            })
            .await??;
        let release = Release::buttons(h);
        let mut started = false;
        for n in 0..100u32 {
            self.next_tick().await;
            self.check(mark)?;
            let (using, step, finished) = h
                .with(|ctx| {
                    (
                        ctx.using_item(),
                        use_steps(ctx.events().item_use()),
                        ctx.uses_finished(),
                    )
                })
                .await?;
            // Only the server's finish (entity status 9) means the item was consumed; the
            // session's count of finishes sees it also when this read is a tick late.
            if finished > before {
                drop(release);
                return Ok(());
            }
            started |= using || step.is_some();
            if using {
                continue;
            }
            if started {
                drop(release);
                return Err(Error::UseInterrupted);
            }
            if n >= 5 {
                return Err(Error::CannotUse);
            }
        }
        Err(Error::Timeout)
    }

    /// Starts using the held item (right button held: draw a bow, block with a sword /
    /// shield, start eating). Release it with [`Bot::deactivate_item`]. While the held item
    /// cools down ([`Bot::held_cooldown`]) the held button only sends its packets, every 4
    /// ticks, like vanilla ([`Bot::wait_cooldown`] waits for the end).
    ///
    /// The calls are mouse clicks: the right button changes once per tick, a change after
    /// this tick's one waits for the next tick (in call order). So `activate_item();
    /// deactivate_item();` in one tick is one click (down for one tick), and a release and a
    /// new press in one tick are a new click a tick later, as vanilla counts the presses
    /// between two ticks.
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// bot.equip("bow").await?;
    /// bot.activate_item();
    /// bot.wait_ticks(20).await; // full draw
    /// bot.deactivate_item();      // shoot
    /// # Ok(()) }
    /// ```
    pub fn activate_item(&self) {
        self.act_or_defer(Keys::Right(true));
    }

    /// Releases the mouse buttons (ends an item use, stops digging). Waits for the next tick
    /// when [`Bot::activate_item`] pressed the right button in this one (see there).
    ///
    /// ```no_run
    /// # fn f(bot: ghast_ext::Bot) {
    /// bot.deactivate_item();
    /// # }
    /// ```
    pub fn deactivate_item(&self) {
        self.act_or_defer(Keys::Right(false));
    }

    /// Clicks the right button once (down for this tick's key handling, up in the next tick),
    /// like one vanilla mouse click, and returns what the press acted on
    /// ([`TickContext::press_preview`] with this tick's look): an entity is interacted with, a
    /// block is clicked (activated, or the held item goes on it; an item use may follow), or
    /// the held item is used into the air (throw a snowball, fill a bucket, cast a rod). Aim
    /// first ([`Bot::look`] / [`Bot::look_at`]): the server judges the click with the sent
    /// look. Returns in the tick after the click, once its packets went out; what the server
    /// makes of it is not waited for.
    ///
    /// A right button held by [`Bot::activate_item`] is released by it (no new click then).
    /// Fails with [`Error::Died`] while dead and [`Error::Click`]
    /// ([`ClickError::WindowOpen`](ghast_client::inventory::ClickError::WindowOpen)) while a
    /// screen takes the keys (a window, the inventory, a sign editor, a dialog).
    ///
    /// ```no_run
    /// use ghast_client::hands::PressOutcome;
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// bot.equip("snowball").await?;
    /// bot.look(0.0, -30.0).await?;
    /// let o = bot.right_click().await?;
    /// assert!(matches!(o, PressOutcome::Item));
    /// # Ok(()) }
    /// ```
    pub async fn right_click(&self) -> Result<PressOutcome, Error> {
        let h = self.hold(Control::HANDS).await?;
        retry!(h, self.right_click_in(&h).await)
    }

    /// [`Bot::right_click`] inside a hold on HANDS.
    async fn right_click_in(&self, h: &Hold) -> Result<PressOutcome, Error> {
        let bot = self.clone();
        let outcome = h
            .with(move |ctx| -> Result<PressOutcome, Error> {
                if ctx.is_dead() {
                    return Err(Error::Died);
                }
                if ctx.inventory().gui_open()
                    || ctx.sign_editor().is_some()
                    || ctx.dialog().is_some()
                {
                    return Err(Error::Click(
                        ghast_client::inventory::ClickError::WindowOpen,
                    ));
                }
                let o = ctx.press_preview(Button::Right);
                let mut s = bot.lock();
                s.set_right(ctx, true);
                s.set_right(ctx, false);
                Ok(o)
            })
            .await??;
        self.next_tick().await;
        Ok(outcome)
    }

    /// Fills the held empty bucket from the liquid at `pos` (a source block of water or lava):
    /// turns to the middle of the block, right-clicks once ([`Bot::right_click`]) and waits
    /// up to 20 ticks for the held stack to change (the filled bucket, or one bucket less of
    /// a stack). The server traces the liquid itself from the sent look, as vanilla does; a
    /// flowing (non-source) block or one out of reach leaves the bucket empty:
    /// [`Error::CannotUse`].
    ///
    /// Also fails with [`Error::NotLoaded`], [`Error::NoBlock`] (no liquid there),
    /// [`Error::NothingHeld`] / [`Error::NoSuchItem`] (no empty bucket held: `equip` one
    /// first), [`Error::WouldActivate`] (the crosshair passes through the liquid onto a chest,
    /// a door, ...: the click would use it) and the usual interrupts.
    ///
    /// ```no_run
    /// use ghast_client::BlockPos;
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// bot.equip("bucket").await?;
    /// bot.fill_bucket(BlockPos::new(3, 62, 1)).await?;
    /// # Ok(()) }
    /// ```
    pub async fn fill_bucket(&self, pos: BlockPos) -> Result<(), Error> {
        let mark = self.mark();
        let h = self.hold(Control::LOOK | Control::HANDS).await?;
        retry!(h, self.fill_bucket_in(&h, pos, mark).await)
    }

    async fn fill_bucket_in(&self, h: &Hold, pos: BlockPos, mark: Mark) -> Result<(), Error> {
        let before = self
            .with(move |ctx| -> Result<(i32, i32), Error> {
                let raw = ctx
                    .world()
                    .raw_block(pos.x, pos.y, pos.z)
                    .ok_or(Error::NotLoaded(pos))?;
                if !crate::Block::new(ctx.version(), raw).is_liquid() {
                    return Err(Error::NoBlock(pos));
                }
                let held = ctx.inventory().held().ok_or(Error::NothingHeld)?;
                if crate::items::item_name(ctx.version(), held.id()) != "bucket" {
                    return Err(Error::NoSuchItem("bucket".to_owned()));
                }
                Ok((held.id(), held.count()))
            })
            .await??;
        let center = ghast_client::Vec3::new(
            f64::from(pos.x) + 0.5,
            f64::from(pos.y) + 0.5,
            f64::from(pos.z) + 0.5,
        );
        self.look_at_in(h, center, mark).await?;
        // The pick skips liquids: it may land on a block behind the liquid.
        h.with(|ctx| match ctx.press_preview(Button::Right) {
            PressOutcome::Block(h)
                if ctx
                    .world()
                    .block_query(h.pos.x, h.pos.y, h.pos.z)
                    .is_some_and(|b| b.activates)
                    && !ctx.pose().sneaking =>
            {
                Err(Error::WouldActivate(h.pos))
            }
            _ => Ok(()),
        })
        .await??;
        self.right_click_in(h).await?;
        // Only reads from here: the click is out, nothing starts over now.
        for _ in 0..20 {
            self.check(mark)?;
            let now = self
                .with(|ctx| ctx.inventory().held().map(|s| (s.id(), s.count())))
                .await?;
            if now != Some(before) {
                return Ok(());
            }
            self.next_tick().await;
        }
        Err(Error::CannotUse)
    }

    /// Swings the arm.
    ///
    /// ```no_run
    /// # fn f(bot: ghast_ext::Bot) {
    /// bot.swing();
    /// # }
    /// ```
    pub fn swing(&self) {
        self.act_unless_held(Control::HANDS, |ctx| ctx.swing());
    }

    /// Clicks the left button once in this tick's (or the next tick's) key handling, like a
    /// vanilla mouse click: attacks the entity the crosshair is on, starts a dig, or misses
    /// (then the 10-tick miss delay holds back the clicks after it in the same tick). Several
    /// calls before a tick are several clicks in it. See
    /// [`TickContext::press`](ghast_client::TickContext::press).
    ///
    /// ```no_run
    /// # fn f(bot: ghast_ext::Bot) {
    /// bot.left_click();
    /// bot.left_click(); // two clicks in one tick
    /// # }
    /// ```
    pub fn left_click(&self) {
        self.act_unless_held(Control::HANDS, |ctx| {
            ctx.press(ghast_client::hands::Button::Left);
        });
    }

    /// Attacks entity `id`: turns until the server's crosshair is on it, then attacks
    /// (refused by the client unless it is). Needs [`ghast_client::Interests::ENTITIES`].
    /// A living entity that already died ([`EntityInfo::alive`] `false`: its body stays for
    /// the death animation) is not attacked: [`Error::NoSuchEntity`], like one that is gone
    /// (vanilla would let the hit through, but it does nothing and costs the swing).
    ///
    /// [`EntityInfo::alive`]: crate::EntityInfo::alive
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// if let Some(z) = bot.nearest_entity(|e| e.name == "zombie", 4.0).await? {
    ///     bot.attack(z.id).await?;
    /// }
    /// # Ok(()) }
    /// ```
    pub async fn attack(&self, id: i32) -> Result<(), Error> {
        let mark = self.mark();
        let h = self.hold(Control::LOOK | Control::HANDS).await?;
        retry!(h, self.attack_in(&h, id, mark).await)
    }

    async fn attack_in(&self, h: &Hold, id: i32, mark: Mark) -> Result<(), Error> {
        for _ in 0..60 {
            let r = h
                .with(move |ctx| -> Result<bool, Error> {
                    let es = ctx.entities().ok_or(Error::NoSuchEntity(id))?;
                    let e = es
                        .get(id)
                        .filter(|e| e.is_alive())
                        .ok_or(Error::NoSuchEntity(id))?;
                    // Aim at the middle of its box (types without dimensions: item frames,
                    // paintings, shulkers, ... have their own box).
                    let [x, y, z] = e.position();
                    let at = match (e.size(), e.bounding_box()) {
                        (Some((_, h)), _) => ghast_client::Vec3::new(x, y + f64::from(h) / 2.0, z),
                        (None, Some(b)) => ghast_client::Vec3::new(
                            (b[0] + b[3]) / 2.0,
                            (b[1] + b[4]) / 2.0,
                            (b[2] + b[5]) / 2.0,
                        ),
                        (None, None) => ghast_client::Vec3::new(x, y + 0.9, z),
                    };
                    let (yaw, pitch) = crate::yaw_pitch(ctx.eyes(ctx.pose()), at);
                    if ctx.target_entity().is_some_and(|t| t.id == id) {
                        return Ok(ctx.attack(id));
                    }
                    ctx.set_aim(yaw, pitch);
                    Ok(false)
                })
                .await??;
            if r {
                return Ok(());
            }
            self.next_tick().await;
            self.check(mark)?;
            h.point(true).await?;
        }
        Err(Error::Timeout)
    }

    /// Right clicks entity `id` once: turns until this tick's crosshair and the server's view
    /// are on it, presses the right button for that tick and releases it. The client sends
    /// what vanilla sends for the click (the interact packet per hand, the held item's use
    /// where the entity passes the click). Needs [`ghast_client::Interests::ENTITIES`].
    ///
    /// An item frame takes the held item when it is empty and turns its item otherwise
    /// ([`Bot::attack`] knocks the item out); a villager opens its trades, a sheep is sheared,
    /// a mob takes a name tag. The server's answer is not waited for.
    ///
    /// Errors: [`Error::NoSuchEntity`] (gone or dead), [`Error::EntityOutOfReach`] (more than
    /// 3 blocks from the eyes to its box), [`Error::Timeout`] (3 s without the crosshair on it).
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// if let Some(frame) = bot.nearest_entity(|e| e.name == "item_frame", 3.0).await? {
    ///     bot.interact(frame.id).await?; // put the held item in, or turn it
    ///     bot.attack(frame.id).await?; // take it out again
    /// }
    /// # Ok(()) }
    /// ```
    pub async fn interact(&self, id: i32) -> Result<(), Error> {
        let mark = self.mark();
        let h = self.hold(Control::LOOK | Control::HANDS).await?;
        retry!(h, self.interact_in(&h, id, mark).await)
    }

    async fn interact_in(&self, h: &Hold, id: i32, mark: Mark) -> Result<(), Error> {
        let mut release = Release::buttons(h);
        for _ in 0..60 {
            let pressed = h
                .with(move |ctx| crate::ride::mount_step(ctx, id))
                .await??;
            self.next_tick().await;
            if pressed {
                // the press and its release are one click: no safe moment between them
                h.act(|ctx| ctx.set_buttons(Buttons::default()));
                release.disarm();
                return Ok(());
            }
            self.check(mark)?;
            h.point(true).await?;
        }
        Err(Error::Timeout)
    }
}
