//! [`TickContext`]'s actions in the world: the mouse buttons, the crosshair as the server
//! judges it and the press preview, attacks, digs and places, item facts and dig speeds,
//! riding and gliding, flight, the planned look and the status line.

use super::*;

impl TickContext<'_> {
    /// Mouse buttons from now on (kept until changed; released by a join or a respawn, up while
    /// a screen is open). A use or a dig in progress when the server opens a screen (a window, the
    /// sign editor, the sleep screen, a dialog) goes on behind it, as in vanilla, and is released or
    /// aborted in the first tick after it (26.4 aborts the dig as the screen opens); a right button
    /// still held then keeps the use, a held left button starts its dig anew a tick later: the
    /// left button does nothing in the first tick after any screen (vanilla's miss delay). The
    /// player's own inventory ends both when it opens. Left held mines what the crosshair is on, right held uses / places
    /// (vanilla's key processing, after the behaviour and before the movement packet).
    /// A left press on air (or on nothing in reach) starts vanilla's 10-tick miss delay
    /// outside creative: no attack or dig until it ran out, and releasing the button ends it.
    /// A new right press needs a released tick before it; held, right re-uses every 4 ticks.
    /// On 1.8 / 1.12 a use the held button restarts in the tick of a finish is ended by the
    /// server's stack update a tick later, as in the real client, while the server keeps
    /// using ([`crate::common::UseEvent::Interrupted`]): release the button for one tick on
    /// [`crate::common::UseEvent::Finished`] when that matters.
    ///
    /// A right click on a mob follows the mob's state only with the entity data tracked
    /// ([`TickContext::mob_state_known`]); otherwise it is judged as on a fresh mob.
    ///
    /// **Entities are invisible without entity tracking** ([`Interests::ENTITIES`] or
    /// [`Interests::ENTITY_TRACKING`]): the crosshair then sees blocks only (a player or mob in
    /// front of the block does not stop the dig and cannot be attacked) and nothing pushes the
    /// bot. Ask for one of the interests when other entities matter.
    pub fn set_buttons(&mut self, buttons: Buttons) {
        self.core.buttons = buttons;
    }

    /// Queues one press of `button` for this tick's key handling, as a mouse click between
    /// two ticks queues one in vanilla (1.8 – 1.16.5 `while (attackKey.wasPressed())`, 26.x
    /// `consumeClick`): N calls are N clicks in this tick. Returns whether the press was
    /// queued: only [`hands::Button::Left`] is (the right button's repeated presses in one
    /// tick are not modelled; a right press is a [`TickContext::set_buttons`] edge).
    ///
    /// Each click is the left button's own click, vanilla-exact: the turn toward
    /// [`TickContext::set_aim`] comes first (as on every tick), then the whole key handling
    /// picks once (from the client's current position with this tick's look, on 1.8 with the
    /// head yaw; entities at their drawn position: [`TickContext::press_preview`] gives the
    /// result) and every click of the tick acts on that pick in order: an entity is attacked
    /// with the arm swing in the version's order (1.8: swing first; 1.9+: after) and its
    /// attack slow-down, 1.9+ resets the attack cooldown on every click; a block starts its
    /// dig; a miss (air, nothing in reach) swings and starts the 10-tick miss delay outside
    /// creative, which holds back the rest of this tick's clicks and ends when the button is
    /// up at the end of the key handling ([`Buttons`] left released). The movement packet that
    /// follows carries the look of the pick, so no turn is held. A held left button's press
    /// edge is one more click; a use in progress, an open screen, the first tick after one, or
    /// death drops the presses.
    ///
    /// Several clicks in a tick land on one entity (the pick's), so they never attack two
    /// entities in one tick; [`TickContext::attack`] calls on different entities in one tick
    /// do (an anticheat may flag that).
    pub fn press(&mut self, button: hands::Button) -> bool {
        match button {
            hands::Button::Left => {
                self.core.clicks = self.core.clicks.saturating_add(1);
                true
            }
            _ => false,
        }
    }

    /// **Not vanilla when off**: whether other entities push the player from now on (default
    /// on, see [`crate::Client::entity_push`]). Takes effect on this tick's entity ticks; a
    /// no-op without entity tracking ([`Interests::ENTITIES`] or
    /// [`Interests::ENTITY_TRACKING`]: no entities are known, so nothing pushes) and on 1.8.9,
    /// whose client never pushes the player.
    pub fn set_entity_push(&mut self, on: bool) {
        self.core.entity_push = on;
        self.core.armed |= super::armed::PUSH;
    }

    /// Whether other entities push the player ([`TickContext::set_entity_push`]).
    #[must_use]
    pub fn entity_push(&self) -> bool {
        self.core.entity_push
    }

    /// The buttons held.
    #[must_use]
    pub fn buttons(&self) -> Buttons {
        self.core.buttons
    }

    /// The crosshair as the server judges it: vanilla's pick (block at the game mode's reach,
    /// then the entity ray) along the **sent** look from the sent eyes.
    fn sent_crosshair(&self) -> (Option<BlockHit>, Option<hands::EntityHit>) {
        *self.crosshair.get_or_init(|| self.pick_sent())
    }

    pub(super) fn pick_sent(&self) -> (Option<BlockHit>, Option<hands::EntityHit>) {
        let s = &self.core.sent;
        let v = self.core.opts.caps;
        let eye = pick_eye_height(self.world, v, s.sneaking);
        let eyes = Vec3::new(s.pos.x, s.pos.y + eye, s.pos.z);
        let rotation = (s.yaw, s.pitch);
        let look = hands::look_vector(s.yaw, s.pitch);
        let player_bb = pick_box(s.pos);
        let mut list = self.core.spare_pick.borrow_mut();
        list.fill(self.world, v, || PickAim {
            eyes,
            rotation,
            look,
            player_bb,
            reach: self.world.entity_interaction_range(),
            item_ray: false,
        });
        let t = self.world.crosshair_target(&PickQuery {
            eyes,
            rotation,
            look,
            held: None,
            now: false,
            creative: self.core.game_mode == GameMode::Creative,
            player_bb,
            entities: &list.entities,
        });
        list.split(t, eyes)
    }

    /// The block the crosshair is on as the server judges it (from the sent pose): `None` when
    /// nothing is in reach or an entity is in front of it.
    ///
    /// **Entities count only with [`Interests::ENTITIES`]:** without entity tracking this is a
    /// block pick that looks through players and mobs (and nothing pushes the bot).
    #[must_use]
    pub fn target(&self) -> Option<BlockHit> {
        self.sent_crosshair().0
    }

    /// The tracked entities (behaviours that ask for [`Interests::ENTITIES`]).
    #[must_use]
    pub fn entities(&self) -> Option<&ghast_entity::Entities> {
        self.world.entities()
    }

    /// The bot's own fishing bobber, while one is out (needs entity tracking:
    /// [`Interests::ENTITIES`] or [`Interests::ENTITY_TRACKING`]; see [`crate::fishing`]).
    /// Cast and reel in with a right click ([`TickContext::set_buttons`]) while holding a
    /// fishing rod; the changes arrive as [`crate::TickEvents::fishing`].
    #[must_use]
    pub fn fishing(&self) -> Option<&crate::fishing::Bobber> {
        self.world.fishing()
    }

    /// The entity the crosshair is on as the server judges it (from the sent pose; vanilla's
    /// pick: within 3 blocks outside creative, nearer than the block hit, boxes grown by the
    /// type's targeting margin, each entity's box at its drawn position,
    /// [`ghast_entity::Entity::drawn_bounding_box`], as the vanilla client interpolates it).
    /// [`TickContext::attack`] checks this pick; a tick with an attack or interact keeps its
    /// look (the movement packet after it carries the pick's look). The buttons pick from the
    /// client's current position with this tick's look (after this tick's turn):
    /// [`TickContext::press_preview`] gives their exact result.
    #[must_use]
    pub fn target_entity(&self) -> Option<hands::EntityHit> {
        self.sent_crosshair().1
    }

    /// What a press of `button` would act on in this tick's key handling, computed exactly
    /// as that key handling will (it runs after the behaviour's tick and the turn, before the
    /// movement step): vanilla's crosshair pick from the client's current position — the
    /// position of the last movement step, not [`TickContext::sent`] — with this tick's look
    /// ([`TickContext::planned_look`]: call [`TickContext::set_aim`] first; on 1.8 with the
    /// yaw before the turn, the head yaw vanilla's pick reads), the held item
    /// and each entity at its drawn position, then the button's rules (an entity wins over a
    /// block; a block hit on a block broken earlier in this tick or on air counts as none; so does,
    /// for the left button, one on a block the game mode and the held item do not let the player
    /// break, and for both one beyond the world border; hands that paddle a boat press nothing).
    /// It says what a press acts on, not whether the key handling presses at all this tick
    /// (the miss delay, a block being broken, a use in progress, a 4-tick right-click delay,
    /// an open screen, the first tick after one (left only) or death hold it back). Actions later
    /// in this tick that change the world, the held slot or the entities can change the result.
    ///
    /// [`TickContext::target_entity`] is the server's view of the same pick (from the sent
    /// pose, without the held item): it equals this pick when the last movement packet
    /// carried the current position and look and nothing moved since. Use this one to decide
    /// on a right press that must not interact with an entity.
    #[must_use]
    pub fn press_preview(&self, button: hands::Button) -> hands::PressOutcome {
        use hands::PressOutcome;
        let c = &*self.core;
        let caps = c.opts.caps;
        let eye = pick_eye_height(self.world, caps, c.pose.sneaking);
        let eyes = Vec3::new(c.pose.pos.x, c.pose.pos.y + eye, c.pose.pos.z);
        let (mut yaw, pitch) = self.planned_look();
        if (c.opts.caps.pick_head_yaw || self.world.pick_with_head_yaw())
            && let Some(y) = c.head_yaw
        {
            yaw = y;
        }
        let rotation = (yaw, pitch);
        let look = hands::look_vector(yaw, pitch);
        let player_bb = pick_box(c.pose.pos);
        let mut list = c.spare_pick.borrow_mut();
        list.fill(self.world, caps, || {
            let (reach, item_ray) = super::items::entity_reach(c, self.world);
            PickAim {
                eyes,
                rotation,
                look,
                player_bb,
                reach,
                item_ray,
            }
        });
        let q = PickQuery {
            eyes,
            rotation,
            look,
            held: c.inv.held().and_then(|s| u16::try_from(s.id()).ok()),
            now: true,
            creative: c.game_mode == GameMode::Creative,
            player_bb,
            entities: &list.entities,
        };
        let mut t = self.world.crosshair_target(&q);
        if c.opts.caps.item_model == crate::version::ItemModel::Components {
            t = super::items::attack_range_crosshair(c, self.world, &q, t);
        }
        // rowing hands click nothing (1.9+)
        if self.world.hands_busy() {
            return PressOutcome::Nothing;
        }
        let may_dig = |pos, check| may_dig(self.world, &c.inv, c.game_mode, pos, check);
        let left = button == hands::Button::Left;
        match list.split(t, eyes) {
            (_, Some(e)) => {
                // 26.x startUseItem: an entity beyond the world border ends the key
                let p = e.entity_pos;
                let at = [p.x, p.y, p.z].map(|v| v.floor() as i32);
                let at = ghast_protocol::BlockPos::new(at[0], at[1], at[2]);
                if !left
                    && caps.item_model == crate::version::ItemModel::Components
                    && !may_dig(at, hands::DigCheck::Border)
                {
                    return PressOutcome::Nothing;
                }
                return PressOutcome::Entity(e);
            }
            // `attackBlock` does nothing for a block the player may not break, or beyond the border
            (Some(hit), None)
                if left
                    && !(may_dig(hit.pos, hands::DigCheck::Break)
                        && may_dig(hit.pos, hands::DigCheck::Border)) => {}
            // `interactBlock` fails beyond the border: up to 1.12.2 the held item is used then, from
            // 1.16.5 on the key ends
            (Some(hit), None) if !may_dig(hit.pos, hands::DigCheck::Border) => {
                let (pose, mode, abilities) = (&c.pose, c.game_mode, &c.abilities);
                let rules = click_rules(self.world, &c.inv, pose, mode, abilities, eyes, 0);
                let (pos, face) = (hit.pos, hit.face);
                if hands::RightRules::place(&rules, pos, face, [0.5; 3], 0.5, false).ends {
                    return PressOutcome::Nothing;
                }
            }
            (Some(hit), None)
                if !c.broken_now.contains(&hit.pos)
                    && self
                        .world
                        .block_query(hit.pos.x, hit.pos.y, hit.pos.z)
                        .is_some_and(|b| !b.air) =>
            {
                return PressOutcome::Block(hit);
            }
            _ => {}
        }
        let has_item = c.inv.held().is_some() || (caps.combat_1_9 && c.inv.offhand().is_some());
        match button {
            hands::Button::Right if has_item && c.game_mode != GameMode::Spectator => {
                PressOutcome::Item
            }
            _ => PressOutcome::Nothing,
        }
    }

    /// Attacks `entity` now (`use_entity` attack and the arm swing in the version's order,
    /// written before this tick's key handling; 1.9+ resets the attack cooldown). Refused
    /// (`false`, nothing sent) while dead, while a movement key paddles the boat the player steers
    /// (1.9+: the hands are busy with the keys of the last tick, vanilla's click does nothing
    /// then either) and unless [`TickContext::target_entity`] is that
    /// entity: the pick from the **sent** position with the **sent** look (the last movement
    /// packet's), not this tick's turn. A tick with an attack holds the turn by default
    /// ([`crate::Client::hold_turn_on_action`]), so the movement packet after it carries the
    /// look it was checked with. It checks no miss delay, attack cooldown or click rate and
    /// may run several times per tick. For vanilla's clicks (the pick with this tick's look,
    /// the miss delay, more than one click per tick) use [`TickContext::press`].
    ///
    /// Like vanilla's `PlayerEntity.attack` (the left button's attacks too), a hit the client
    /// counts as landed — another player, a boat, a minecart, an end crystal (never a mob) —
    /// with knockback slows the bot before this tick's movement: velocity x / z × 0.6 and the
    /// sprint ends (it starts again in the same step while the sprint key is held, without a
    /// packet). Knockback is the held item's Knockback level (1.8 – 1.16.5; on 26.x the
    /// player's `attack_knockback` attribute as the server synced it, 0 from vanilla servers)
    /// plus one for a sprint attack, which 1.9+ grants only at an attack strength
    /// above 0.9. Grim predicts the same slow-down.
    ///
    /// 26.x: the main-hand stack's rules of vanilla's attack key come first
    /// (`Minecraft.startAttack`): below its `minimum_attack_charge` (the spears) nothing is sent
    /// (`false`); a `piercing_weapon` (the spears) sends the `STAB` player action instead of the
    /// attack (26.1 / 26.2 with the swing) and resets the attack strength ticker, which counts
    /// up to this call from the last swing (the key handling's own tick is not counted yet).
    /// A 26.x spectator spectates the entity instead (26.1 `spectate_entity`, 26.2+
    /// `spectator_action`; no swing); before 26.x a spectator sends the attack packet and the
    /// swing, without the attack's effects or the attack strength reset.
    pub fn attack(&mut self, entity: i32) -> bool {
        if self.core.dead
            || self.world.hands_busy()
            || self.target_entity().is_none_or(|e| e.id != entity)
        {
            return false;
        }
        if self.core.opts.caps.item_model == crate::version::ItemModel::Components
            && self.core.game_mode == GameMode::Spectator
        {
            // 26.x `Minecraft.startAttack` in spectator mode: `MultiPlayerGameMode.spectate`
            // (no attack, no swing).
            self.core.out.push(Outbound::Spectate(Some(entity)));
            return true;
        }
        if self.core.opts.caps.item_model == crate::version::ItemModel::Components
            && self.core.inv.held().is_some()
        {
            let held = self.core.inv.held().cloned();
            if let Some(sent) = self.with_hands(held, DigFactors::default(), |hands, io| {
                hands.weapon_click(io)
            }) {
                return sent;
            }
        }
        let modern = self.core.opts.caps.combat_1_9;
        self.with_hands(None, DigFactors::default(), |hands, io| {
            if !modern {
                io.out.push(Outbound::Swing);
            }
            hands.attack(entity, io);
        });
        if modern {
            let c = &mut *self.core;
            c.out.push(attack_swing(c.opts.caps));
        }
        true
    }

    /// Runs `run` on the hands with the I/O of a behaviour's world action ([`Self::attack`],
    /// [`Self::dig`], [`Self::place`]): the block lookup, the version's right-click rules and
    /// the player's state, without a crosshair, an entity or the off hand.
    fn with_hands<R>(
        &mut self,
        held_stack: Option<ghast_inventory::Stack>,
        factors: DigFactors,
        run: impl FnOnce(&mut Hands, &mut HandsIo<'_>) -> R,
    ) -> R {
        let world = self.world;
        let blocks = |x: i32, y: i32, z: i32| world.block_query(x, y, z);
        let blocked = |p: ghast_protocol::BlockPos, f: crate::common::Face, id: u16| {
            world.place_suppressed(p, f, id)
        };
        let c = &mut *self.core;
        let mut placed = false;
        let cooling = if c.cooldowns.is_empty() {
            [false; 2]
        } else {
            cooling_hands(c)
        };
        // right clicks on blocks: the version's oracle-proven rules (`Sim::place_rules`)
        let rules = ClickRules {
            sim: world,
            inv: &c.inv,
            sneaking: c.pose.sneaking,
            game_mode: c.game_mode,
            yaw: c.pose.yaw,
            pitch: c.pose.pitch,
            eyes: Vec3::new(0.0, 0.0, 0.0),
            food: use_food_level(c),
            creative: c.abilities.creative_mode(),
            cooling,
        };
        let mut io = HandsIo {
            blocks: &blocks,
            target: None,
            held: self.held,
            held_stack,
            inv_version: c.inv.version(),
            food: use_food_level(c),
            off_held: None,
            off_stack: None,
            entity: None,
            factors,
            sneaking: c.pose.sneaking,
            out: &mut c.out,
            broken: &mut c.broken_now,
            placed: &mut placed,
            spectator: c.game_mode == GameMode::Spectator,
            caps: c.opts.caps,
            busy: false,
            creative: c.game_mode == GameMode::Creative,
            creative_dig: c.game_mode == GameMode::Creative && c.opts.caps.creative_instant_dig,
            place_blocked: &blocked,
            may_dig: &|p, check| super::clicks::may_dig(world, &c.inv, c.game_mode, p, check),
            rules: &rules,
        };
        let r = run(&mut c.hands, &mut io);
        // (the key handling's own `cooled` bits are what the engine reads)
        c.hands.cooled = 0;
        r
    }

    /// 1.16 attack strength 0 … 1 for an attack speed (4.0 for an empty hand, swords 1.6,
    /// axes 0.8–1.0); 1.0 on 1.8 (no cooldown).
    #[must_use]
    pub fn attack_strength(&self, attack_speed: f64) -> f32 {
        if self.core.opts.caps.combat_1_9 {
            self.core.hands.attack_strength(attack_speed)
        } else {
            1.0
        }
    }

    /// The block being broken with the left button and its progress 0 … 1.
    #[must_use]
    pub fn mining(&self) -> Option<(ghast_protocol::BlockPos, f32)> {
        self.core.hands.mining()
    }

    /// Blocks broken so far (finish sent).
    #[must_use]
    pub fn broken(&self) -> u64 {
        self.core.hands.broken
    }

    /// Ticks a held left button still waits before it digs on: vanilla's hit delay
    /// (`blockHitDelay` 1.8.9 – 1.16.5, `destroyDelay` 26.x), 5 after a block broke under the
    /// held button and after every creative dig (an instant break on the first hit sets none).
    /// It counts down only on ticks the button is held with the crosshair on a block; a fresh
    /// press starts the next dig at once whatever it shows (the press's click does not wait,
    /// the held ticks after it do). A behaviour that digs block after block and lets go of
    /// the button between them can wait the five ticks itself to start each block no earlier
    /// than a player holding the button would.
    ///
    /// ```no_run
    /// # fn f(ctx: &ghast_client::TickContext<'_>) {
    /// // The button is held and the last block just broke: the next dig starts in
    /// // `hit_delay() + 1` ticks if the crosshair stays on a block.
    /// let wait = ctx.hit_delay();
    /// # let _ = wait;
    /// # }
    /// ```
    #[must_use]
    pub fn hit_delay(&self) -> u32 {
        self.core.hands.hit_delay()
    }

    /// Using the held item (eating, blocking, drawing a bow): movement input is slowed.
    #[must_use]
    pub fn using_item(&self) -> bool {
        self.core.hands.using_item()
    }

    /// Item uses the server finished in this session (each
    /// [`crate::common::UseEvent::Finished`]: food eaten, a potion drunk). Read it before a
    /// use and later: it went up when the use finished, also when the later read misses the
    /// tick of the finish.
    #[must_use]
    pub fn uses_finished(&self) -> u64 {
        self.core.hands.uses_finished
    }

    /// 1.19+ (26.1 – 26.4): the block-prediction sequence number of the last predicting packet
    /// written so far (`block_dig` start / finish, `block_place`, `use_item` each take the
    /// next one; it restarts at 0 in a new level), the number the server's
    /// `block_changed_ack` answers with (the client then restores the blocks it broke in those
    /// predictions to the server's state). `None` on 1.8.9 – 1.16.5. The packets this tick
    /// writes are not counted yet ([`TickView::outbound`] lists them).
    #[must_use]
    pub fn prediction_sequence(&self) -> Option<i32> {
        self.core.sequence
    }

    /// The vehicle the player rides (26.1 boats and rafts; 1.16.5, 1.12.2 and 1.8.9 boats with
    /// entity tracking: boarded when the server's `set_passengers` (1.8.9: `attach_entity`)
    /// names the player, e.g. after a right click on the boat with the crosshair on it; the
    /// client then moves the boat with the movement keys). Leave it with the sneak key (on
    /// 1.12.2 and 1.8.9 the server takes the player off). `None` when not riding.
    ///
    /// Living mounts (horse family, pig, strider, camel, happy ghast, nautilus, llama) and
    /// minecarts are reported the same way, with [`crate::common::Vehicle::controlled`] telling
    /// whether the client moves it from the keys. Everything riding needs is the normal
    /// controls: board with a right click on the entity ([`TickContext::set_buttons`] with the
    /// crosshair on it, [`TickContext::target_entity`]); steer with the movement keys and the
    /// look; sprint with the sprint key (a camel); the jump key held and released charges and
    /// releases the jump bar (horse family jump, camel / nautilus dash: one tenth per held
    /// tick after the press, full after 10; the client sends the riding jump on the release);
    /// the right button with a carrot / warped fungus on a stick is the boost (an item use);
    /// sneak gets off (1.8.9, 1.12.2, 26.x: the sneak reaches the server in the steer / input
    /// packet and the server takes the player off; 1.16.5: the client also gets off by itself
    /// a tick later). The vehicle's type and the player's seat are in the tracker
    /// ([`TickContext::entities`]: the entity's type, its `passengers()` list, index 0
    /// steers). ghast-ext wraps these as `Bot::mount`, `Bot::dismount`, `Bot::ride_jump` and
    /// `Bot::boost`.
    #[must_use]
    pub fn vehicle(&self) -> Option<crate::common::Vehicle> {
        self.world.vehicle()
    }

    /// The jump bar while riding a living mount (horse family, pig, strider, llama, camel,
    /// happy ghast, nautilus; every version): the bar the jump key charged, the client's jump
    /// counter and the mount's dash cooldown, as the client's last tick left them. `None` on
    /// foot, in a boat or a minecart. Reads existing state only.
    ///
    /// The bar released is what the riding jump sends (×100 as an int, converted as the
    /// version's client does: see [`MountJump::bar`](crate::MountJump::bar), which can be
    /// negative); a camel or nautilus does not charge it
    /// while [`MountJump::dash_cooldown`](crate::MountJump::dash_cooldown) runs.
    #[must_use]
    pub fn mount_jump(&self) -> Option<crate::common::MountJump> {
        self.world.mount_jump()
    }

    /// Riding a vehicle ([`TickContext::vehicle`]).
    #[must_use]
    pub fn is_riding(&self) -> bool {
        self.world.vehicle().is_some()
    }

    /// Gliding with an elytra (1.12.2, 1.16.5, 26.x; shared flag 7: set by the client when a
    /// glide starts (on 1.12.2 by the server, after the client asked), cleared by the server on
    /// landing, in water or when the elytra breaks).
    #[must_use]
    pub fn is_gliding(&self) -> bool {
        self.world.gliding()
    }

    /// Starts gliding the way a player does (1.12.2, 1.16.5, 26.x): presses jump for this tick
    /// (the controls' `jump`, as [`TickContext::set_controls`] would; release it on the next
    /// tick). The client starts a glide on a fresh jump press in the air with an elytra
    /// equipped (not on the ground, not flying, not in water, not on a climbable): jump must
    /// have been released on the tick before (a held key is not a press). Nothing happens when
    /// those conditions do not hold. 1.12.2 only asks (`start_fall_flying`, while falling); the
    /// server starts the glide. On 1.12.2 / 1.16.5 the server's glide flag and the rockets it
    /// attaches are read from the first such press with an elytra on.
    pub fn start_gliding(&mut self) {
        self.core.controls.jump = true;
    }

    /// The version facts of an item stack (tool speeds, block item, food, usable), as the
    /// hands use them for the held stack. `None` for ids outside the item id range.
    ///
    /// ```no_run
    /// # fn f(ctx: &ghast_client::TickContext<'_>) {
    /// if let Some(s) = ctx.inventory().hotbar(0) {
    ///     let food = ctx.item_facts(s).is_some_and(|f| f.food);
    /// }
    /// # }
    /// ```
    #[must_use]
    pub fn item_facts(&self, stack: &ghast_inventory::Stack) -> Option<hands::HeldItem> {
        let id = u16::try_from(stack.id()).ok()?;
        let count = u8::try_from(stack.count().clamp(0, 255)).unwrap_or(0);
        Some(crate::sim::stack_facts(
            self.core.opts.caps.data,
            stack,
            id,
            count,
            efficiency(stack),
        ))
    }

    /// The hunger points eating `stack` restores in this session's version (its nutrition;
    /// see [`hands::food_points`]). `None` for anything that is not food.
    ///
    /// ```no_run
    /// # fn f(ctx: &ghast_client::TickContext<'_>) {
    /// // The hotbar slot with the most nourishing food.
    /// let best = (0..9usize)
    ///     .filter_map(|k| Some((k, ctx.food_points(ctx.inventory().hotbar(k)?)?)))
    ///     .max_by_key(|&(_, points)| points);
    /// # }
    /// ```
    #[must_use]
    pub fn food_points(&self, stack: &ghast_inventory::Stack) -> Option<i32> {
        crate::sim::food_points_of(self.core.opts.caps.data, stack)
    }

    /// Break progress per tick (vanilla `calcBlockBreakingData`) of the block at `pos` dug
    /// with `stack` (`None` = empty hand), with the factors the left button uses now: on
    /// ground, eyes in water, aqua affinity, haste / mining fatigue. The block breaks once the
    /// progress sums to 1, so it takes about `ceil(1 / speed)` ticks; 0 = unbreakable.
    /// Creative mode breaks every block at once and is not reflected here. `None` when the
    /// column is not loaded.
    ///
    /// ```no_run
    /// # fn f(ctx: &ghast_client::TickContext<'_>, pos: ghast_client::BlockPos) {
    /// // The hotbar slot that digs `pos` fastest.
    /// let best = (0..9u8).max_by(|a, b| {
    ///     let s = |k: u8| ctx.dig_speed(pos, ctx.inventory().hotbar(k.into())).unwrap_or(0.0);
    ///     s(*a).total_cmp(&s(*b))
    /// });
    /// # }
    /// ```
    #[must_use]
    pub fn dig_speed(
        &self,
        pos: ghast_protocol::BlockPos,
        stack: Option<&ghast_inventory::Stack>,
    ) -> Option<f32> {
        let b = self.world.block_query(pos.x, pos.y, pos.z)?;
        if b.air {
            return Some(0.0);
        }
        let held = stack.and_then(|s| self.item_facts(s));
        Some(hands::relative_hardness(
            &b,
            held.as_ref(),
            self.dig_factors_now(),
        ))
    }

    /// The factors of a dig now, as the left button reads them: the eyes in water among them.
    fn dig_factors_now(&self) -> DigFactors {
        let c = &*self.core;
        let eyes = self.eyes(&c.pose);
        let in_water = self
            .world
            .block_query(
                eyes.x.floor() as i32,
                eyes.y.floor() as i32,
                eyes.z.floor() as i32,
            )
            .is_some_and(|b| b.water);
        dig_factors(c, in_water)
    }

    /// [`TickContext::dig_speed`] of a block state rather than a position, for digs planned
    /// ahead: the break progress per tick of a block in the raw state `raw` (the version's raw
    /// id, as [`crate::WorldView::raw_block`] gives it) dug with `stack` (`None` = empty hand),
    /// for the player standing on the ground with the eyes out of water, with the mining
    /// effects (haste, mining fatigue), aqua affinity and 26.x mining attributes it has now.
    /// Creative mode is not reflected. `None` when `raw` is no state of the version.
    ///
    /// ```no_run
    /// # fn f(ctx: &ghast_client::TickContext<'_>, raw: u32) {
    /// // Ticks to break such a block with the held item.
    /// let speed = ctx.dig_speed_of_state(raw, ctx.inventory().held()).unwrap_or(0.0);
    /// let ticks = if speed > 0.0 { (1.0 / speed).ceil() } else { f32::INFINITY };
    /// # }
    /// ```
    #[must_use]
    pub fn dig_speed_of_state(
        &self,
        raw: u32,
        stack: Option<&ghast_inventory::Stack>,
    ) -> Option<f32> {
        let b = self.world.state_query(raw)?;
        if b.air {
            return Some(0.0);
        }
        let held = stack.and_then(|s| self.item_facts(s));
        let factors = DigFactors {
            on_ground: true,
            ..dig_factors(&*self.core, false)
        };
        Some(hands::relative_hardness(&b, held.as_ref(), factors))
    }

    /// [`TickContext::dig_speed_of_state`] for use away from the context: a copy of what the
    /// break speeds depend on now (the version's block facts, the player standing on the
    /// ground with the eyes out of water, haste / mining fatigue, aqua affinity, the 26.x
    /// mining attributes). A path search over several ticks reads it lazily per block state;
    /// take a new one when the player's effects or attributes change (snapshots compare
    /// equal while they answer alike). `None` when the world view cannot give one.
    ///
    /// ```no_run
    /// # fn f(ctx: &ghast_client::TickContext<'_>, raw: u32) {
    /// let snap = ctx.dig_snapshot().unwrap();
    /// let pick = ctx.inventory().hotbar(0).and_then(|s| ctx.item_facts(s));
    /// assert_eq!(
    ///     snap.speed(raw, pick.as_ref()),
    ///     ctx.dig_speed_of_state(raw, ctx.inventory().hotbar(0)),
    /// );
    /// # }
    /// ```
    #[must_use]
    pub fn dig_snapshot(&self) -> Option<hands::DigSnapshot> {
        self.world.dig_snapshot(DigFactors {
            on_ground: true,
            ..dig_factors(&*self.core, false)
        })
    }

    /// Whether the client starts a dig of the block at `pos` with `stack` in the hand (`None` =
    /// empty hand), as vanilla decides it before it sends anything: never as a spectator, in
    /// adventure mode only with a stack whose `CanDestroy` tag (26.x: `can_break` component)
    /// names the block, never beyond the world border. A left button held on a block that
    /// answers `false` swings once and digs nothing. Reach, hardness and spawn protection are not
    /// part of it. What the client cannot decide itself counts as allowed (the server has the
    /// last word): a block tag it has no data of, the data of a block entity.
    ///
    /// ```no_run
    /// # fn f(ctx: &ghast_client::TickContext<'_>, pos: ghast_client::BlockPos) {
    /// // A hotbar slot that may dig `pos`.
    /// let slot = (0..9u8).find(|k| ctx.can_dig(pos, ctx.inventory().hotbar((*k).into())));
    /// # }
    /// ```
    #[must_use]
    pub fn can_dig(
        &self,
        pos: ghast_protocol::BlockPos,
        stack: Option<&ghast_inventory::Stack>,
    ) -> bool {
        super::clicks::may_break(self.world, stack, self.core.game_mode, pos)
            && self.world.in_border(pos)
    }

    /// Starts digging `pos` on `face` (`block_dig` start, then an arm swing), breaking it at
    /// once when it is instant for the held item. Refused (nothing sent, `false`) unless the
    /// crosshair from the sent pose is on exactly that block face, while the player is dead, and
    /// where the vanilla client starts no dig ([`TickContext::can_dig`] with the held stack).
    /// Unlike [`TickContext::attack`] and [`TickContext::place`] it works while a movement key
    /// paddles a boat: vanilla's held left button digs there too.
    pub fn dig(&mut self, pos: ghast_protocol::BlockPos, face: crate::common::Face) -> bool {
        if self.core.dead
            || !self
                .target()
                .is_some_and(|t| t.pos == pos && t.face == face)
        {
            return false;
        }
        let held_stack = self.core.inv.held().cloned();
        let factors = self.dig_factors_now();
        if !self.with_hands(held_stack, factors, |hands, io| {
            hands.click_block(pos, face, io)
        }) {
            return false;
        }
        let c = &mut *self.core;
        c.out.push(attack_swing(c.opts.caps));
        true
    }

    /// Right-clicks `support`'s `face` at the absolute point `hit` (`block_place`, then an arm
    /// swing): places the held block or activates the block. Refused (nothing sent, `false`)
    /// while the player is dead (until the respawn the server would drop it without an answer,
    /// and vanilla's death screen takes the input), while a movement key paddles the boat the
    /// player steers (1.9+, as [`TickContext::attack`]), unless the crosshair from the sent pose is
    /// on exactly that block face, beyond the world border, and on 1.8.9 /
    /// 1.12.2 when the vanilla client would write no packet because the held block cannot go
    /// there (the spot next to the face is not replaceable, or the block would overlap the
    /// player).
    pub fn place(
        &mut self,
        support: ghast_protocol::BlockPos,
        face: crate::common::Face,
        hit: Vec3,
    ) -> bool {
        if self.core.dead || self.world.hands_busy() {
            return false;
        }
        let Some(t) = self.target().filter(|t| t.pos == support && t.face == face) else {
            return false;
        };
        let world = self.world;
        let Some(b) = world.block_query(support.x, support.y, support.z) else {
            return false;
        };
        let first = self.core.out.len();
        let held_stack = self.core.inv.held().cloned();
        self.with_hands(held_stack, DigFactors::default(), |hands, io| {
            hands.right_click_block(BlockHit { hit, ..t }, &b, io);
        });
        let c = &mut *self.core;
        if c.out.len() == first {
            // 1.8.9 / 1.12.2: the vanilla client would write no block packet (the block item
            // cannot go there): nothing is sent.
            return false;
        }
        if c.opts.caps.sends_swing {
            c.out.push(Outbound::Swing);
        }
        true
    }

    /// When the last inbound bytes arrived (a gap before a setback means lag).
    #[must_use]
    pub fn last_inbound(&self) -> Option<Instant> {
        self.core.silence.last_inbound
    }

    /// The yaw / pitch this tick's movement step will use, from this tick's
    /// [`TickContext::set_aim`] and the digs / places / attacks written so far (incl. the turn
    /// held by [`crate::Client::hold_turn_on_action`]); also the look this tick's key handling
    /// picks with (the turn runs after the behaviour, before the buttons and queued presses).
    /// Computed on a copy: the rotation's carried budget does not change. Without an aim this
    /// tick: the current look.
    #[must_use]
    pub fn planned_look(&self) -> (f32, f32) {
        let c = &*self.core;
        let now = (c.pose.yaw, c.pose.pitch);
        #[cfg(test)]
        if let Some(l) = c.test.look
            && !c.test.aim
        {
            return l;
        }
        if !c.aimed {
            return now;
        }
        let mut r = c.rotation;
        let (yaw, pitch) = r.step(c.pose.yaw, c.pose.pitch);
        if c.opts.hold_turn_on_action && !post_look_ok(c, self.world, yaw, pitch) {
            now
        } else {
            (yaw, pitch)
        }
    }

    /// Starts or stops creative-style flight: the `abilities` packet goes out before this
    /// tick's movement step, like a double-tapped jump (but without the jump). Starting needs
    /// the server's "may fly" ability; asking for the current state sends nothing.
    pub fn set_flying(&mut self, flying: bool) {
        self.core.want_flying = Some(flying);
        self.core.armed |= super::armed::FLYING;
    }

    /// Turns held back so far because they would have taken the crosshair off a block dug or
    /// placed on the same tick (see [`crate::Client::hold_turn_on_action`]).
    #[must_use]
    pub fn held_turns(&self) -> u64 {
        self.core.held_turns
    }

    /// Behaviour status line (logged when it changes).
    pub fn status(&mut self, text: &str) {
        if self.core.status != text {
            text.clone_into(&mut self.core.status);
            log::info!(
                "[{}] t{} status: {text}",
                self.core.opts.name,
                self.core.tick
            );
        }
    }
}
