//! The client tick in vanilla's order (`Engine::tick_with`): clocks and HUD countdowns, the
//! level-load gate, the silent-server hold, the behaviour's tick, the turn (rotation), held slot
//! sync, the key handling (crosshair pick, hands, right-click rules), attacks, item-use checks,
//! dig and place predictions, flight, the movement step and its packets, `tick_end` and the
//! behaviour's `after_tick`; plus the behaviour's lifecycle (`interests`, `stop`).

use super::*;

impl<S: Sim> Engine<S> {
    /// The interests of the behaviour (the packet filter follows them).
    pub(crate) fn interests<B: Behavior>(&self, b: &B) -> Interests {
        if self.state.failed {
            Interests::NONE
        } else {
            b.interests()
        }
    }

    /// Ends the behaviour (session over).
    pub(crate) fn stop<B: Behavior>(&mut self, b: &mut B, reason: &str) {
        if self.state.started && !self.state.failed {
            self.state.failed = true;
            let name = self.core.opts.name.clone();
            if catch_unwind(AssertUnwindSafe(|| b.stop(reason))).is_err() {
                log::error!("[{name}] behaviour {} panicked in stop", b.name());
            }
        }
    }

    /// One client tick at `now` (dialog commands never parse: no command tree).
    #[cfg(test)]
    #[allow(dead_code, reason = "the engine tests need every version feature")]
    pub(crate) fn tick<B: Behavior>(&mut self, b: &mut B, now: Instant) {
        self.tick_with(b, now, &|_| crate::dialog::CommandCheck::ParseErrors);
    }

    /// One client tick at `now`; `commands` checks a dialog's command like vanilla's
    /// `verifyCommand` (the wire layer's command tree).
    pub(crate) fn tick_with<B: Behavior>(
        &mut self,
        b: &mut B,
        now: Instant,
        commands: &dyn Fn(&str) -> crate::dialog::CommandCheck,
    ) {
        let c = &mut self.core;
        c.tick += 1;
        // `TickRateManager.tick`, then `ClientLevel.tickTime`: the game time and the clocks move
        // on between updates, unless the server froze the game (`/tick freeze`, no steps left).
        // One byte decides on the plain tick ([`ClockMode`]); a freeze takes the cold path.
        debug_assert_eq!(c.clock_mode, ClockMode::of(&c.tick_rate, &c.clocks));
        if c.clock_mode != ClockMode::Idle {
            if c.clock_mode == ClockMode::Run {
                c.clocks.tick();
            } else {
                frozen_clock_tick(c);
            }
        }
        // `Gui.tick` (every client tick, after the packets): the title and action bar count
        // down.
        if let Some(h) = &mut c.hud
            && h.counting()
        {
            hud_countdown(h, &mut c.pending);
        }
        // Per-tick packet-order guard and click timeout of the inventory.
        c.inv.tick();
        let was_ready = c.ready;
        // 1.21.4+ (`LocalPlayer.tick` without the old `hasChunkAt` check): once the level
        // loaded, the player ticks in an unloaded column too (its blocks read as void air).
        c.ready = c.teleported_once && (c.level == LevelGate::Loaded || c.column_loaded(&self.sim));
        if c.ready != was_ready {
            if c.ready {
                log::info!(
                    "[{}] t{} in the world at {:.3} {:.3} {:.3}",
                    c.opts.name,
                    c.tick,
                    c.pose.pos.x,
                    c.pose.pos.y,
                    c.pose.pos.z
                );
            } else {
                log::debug!(
                    "[{}] t{} player column not loaded: not ticking",
                    c.opts.name,
                    c.tick
                );
            }
        }
        // Delayed resource pack answers (vanilla's pack updates run as main-thread tasks,
        // before the tick's packets).
        super::packs::pack_tick(c);
        if c.chat_session_due && c.joined {
            // ClientPacketListener.tick: the key pair future finished → chat_session_update,
            // before the level-load check.
            c.chat_session_due = false;
            c.out.push(Outbound::ChatSessionUpdate);
        }
        if c.level == LevelGate::Waiting && c.joined {
            // 1.21.4+ LevelLoadTracker: after the server's "chunks load start" the level is
            // ready once the player's section is compiled and visible
            // (`isSectionCompiledAndVisible`; spectators and dead players at once); after 30 s
            // it lets the player in anyway. The first compile needs the 3x3 columns around the
            // player (`hasAllNeighbors`) and happens in a frame after the tick that received
            // them, so the earliest ready tick is the next one (a nearby section has no
            // fade-in). `player_loaded` goes out from the connection tick, before the key
            // handling and the player tick.
            c.load_wait += 1;
            let near = c.neighbourhood_loaded(&self.sim);
            c.near_loaded = if near {
                c.near_loaded.saturating_add(1)
            } else {
                0
            };
            // The oracle-proven gate (ghast_physics::modern::LoadGate) decides (dead players,
            // spectators and feet outside the build height included); "section compiled" is
            // ours: the nine columns on two consecutive ticks.
            let (compiled, timed_out) = (c.ready && c.near_loaded >= 2, c.load_wait >= 600);
            #[cfg(test)]
            let (compiled, timed_out) = c.test_gate.unwrap_or((compiled, timed_out));
            if self.sim.load_gate_tick(compiled, timed_out) {
                c.level = LevelGate::Loaded;
                c.gate_tick = true;
                c.armed |= armed::GATE;
                c.out.push(Outbound::PlayerLoaded);
                log::debug!("[{}] t{} player loaded", c.opts.name, c.tick);
            }
        }
        if !c.ready || c.level == LevelGate::Waiting {
            // The client player does not tick outside a loaded column (1.16 vanilla; on 1.8
            // the bot waits for its column as well) nor before its level loaded (1.21.4+).
            // 1.8.9: the terrain screen (open until the first position, so only here) sends a
            // keep-alive with id 0 on every 20th of its ticks.
            if let Some(t) = &mut c.terrain_screen {
                *t += 1;
                if *t % 20 == 0 {
                    c.out.push(Outbound::KeepAlive(0));
                }
            }
            if c.opts.caps.sends_tick_end && c.joined {
                c.out.push(Outbound::TickEnd);
            }
            // Behind the level-load gate only the player's entity tick counter runs.
            if c.level == LevelGate::Waiting && c.joined {
                self.sim.tick_unloaded();
            }
            self.sim.tick_entities(&mut c.pose);
            c.stamp_entities(&mut self.sim);
            return;
        }

        let silent_for = c.last_inbound.map(|t| now.saturating_duration_since(t));
        let silent = silent_for.is_some_and(|d| d > c.opts.silent_hold);
        if silent != c.silent {
            c.silent = silent;
            if silent {
                log::warn!(
                    "[{}] t{} server silent for {} ms: behaviour on hold",
                    c.opts.name,
                    c.tick,
                    silent_for.unwrap_or_default().as_millis()
                );
            } else {
                log::info!(
                    "[{}] t{} server answering again: behaviour resumes",
                    c.opts.name,
                    c.tick
                );
            }
        }

        // `Screen.tick` (after the packets, before the key handling): the sign screen may close
        // by itself.
        // Sleeping: the sim's news (1.16.5+ entity data) and `sleepTimer`.
        // 26.x boarding of a horse-family mount: its view, before the behaviour and the turn
        // (vanilla snaps while handling the packet, the frame turns from there). Both in one
        // call (`Sim::take_news`), skipped while the sim has no news (`Sim::has_news`).
        debug_assert_eq!(c.rare, c.sign.is_some() || c.sleeping.is_some() || c.dead);
        if self.sim.has_news() {
            let slept = self.sim.take_news(&mut c.pose);
            if c.rare || slept.is_some() {
                rare_screens_tick(c, &self.sim, slept);
            }
        } else if c.rare {
            rare_screens_tick(c, &self.sim, None);
        }
        if silent {
            hold(c);
        } else if !self.state.failed && !self.state.done {
            std::mem::swap(&mut c.pending, &mut c.current);
            c.pending.clear();
            if let Some(a) = self.sim.take_absorption() {
                c.current.health_changed |= a.to_bits() != c.health.absorption.to_bits();
                c.health.absorption = a;
            }
            if let Some(f) = self.sim.take_living_flags()
                && c.opts.caps.living_flags_drive_use
            {
                living_flags_use(c, f);
            }
            if !c.dialogs.is_empty() || !c.dialogs_pending.is_empty() {
                c.dialogs.clear();
                std::mem::swap(&mut c.dialogs, &mut c.dialogs_pending);
            }
            c.current.inventory = c.inv.drain_events();
            if !c.hands.use_events.is_empty() {
                take_use_events(c);
            }
            if let Some(s) = self.sim.entities_mut() {
                let ev = s.drain_events();
                let n = ev.len();
                if n > 0 {
                    let skip = n.saturating_sub(MAX_PENDING_ENTITY_EVENTS);
                    let m = c.current.more();
                    m.entities.extend(ev.skip(skip));
                    m.entities_dropped = skip;
                }
            }
            if self.sim.fishing_news() {
                self.sim.drain_fishing(&mut c.current.more().fishing);
            }
            c.current.block_updates_dropped =
                self.sim.drain_block_updates(&mut c.current.block_updates);
            if c.current.inventory.player_changed {
                // Armour enchantments that change movement / digging.
                let ench = |a: usize, id: i32, name: &str| {
                    c.inv.armor(a).map_or(0, |s| enchant_level(s, id, name))
                };
                let depth = ench(3, 8, "depth_strider");
                let soul = ench(3, -1, "soul_speed");
                c.aqua_affinity = ench(0, 6, "aqua_affinity") > 0;
                self.sim.boots(depth, soul);
                self.sim.feet_item(c.inv.armor(3).map(|s| s.id()));
            }
            // what the open screen sent by itself while the server's packets were applied (the
            // 1.16.5 anvil's rename_item), before this tick's actions
            for o in c.inv.take_screen_packets() {
                c.out.push(Outbound::Inventory(o));
            }
            let started = self.state.started;
            self.state.started = true;
            if !started {
                c.rotation.reset(c.pose.yaw, c.pose.pitch);
            }
            let name = c.opts.name.clone();
            let result = catch_unwind(AssertUnwindSafe(|| {
                let held = held_item(&c.inv, &self.sim);
                let mut ctx = TickContext {
                    core: c,
                    world: &self.sim,
                    held,
                    crosshair: std::cell::OnceCell::new(),
                    commands,
                };
                if !started {
                    b.start(&mut ctx);
                }
                b.tick(&mut ctx);
                b.running()
            }));
            match result {
                Ok(true) => {}
                Ok(false) => {
                    self.state.done = true;
                    log::info!("[{name}] behaviour {} finished", b.name());
                }
                Err(_) => {
                    log::error!("[{name}] behaviour {} panicked: stopped", b.name());
                    self.stop(b, "panic");
                }
            }
        } else {
            ended(c);
        }

        if self.state.done || self.state.failed {
            drop_events(&mut self.core, &mut self.sim);
        }

        let c = &mut self.core;
        // The turn: vanilla turns the player at frame time (1.8 / 1.12 `GameRenderer.render`
        // calling `Entity.increaseTransforms`, 1.16.5 `Mouse.updateMouse`, 26.x
        // `MouseHandler.handleAccumulatedMovement`, each after the frame's ticks), so the
        // tick's crosshair pick and key handling (held buttons and queued clicks alike) use
        // the look the frames turned to, and the movement packet carries the same look.
        // Rotation runs only on ticks the behaviour aimed (budgets untouched otherwise).
        c.turned = false;
        // The opt-in silent move budget, the gate tick, an entity push switch and the test
        // hook's forced look take one cold branch ([`armed_turn`]); the plain tick only turns.
        // The turn is held when it would take the crosshair off a dig / place / attack the
        // behaviour wrote this tick (`hold_turn_on_action`).
        debug_assert!(!c.gate_tick || c.armed & armed::GATE != 0);
        debug_assert!(c.entity_push == c.entity_push_sim || c.armed & armed::PUSH != 0);
        #[cfg(test)]
        debug_assert!(c.forced_look.is_none() || c.armed & armed::FORCED != 0);
        debug_assert!(
            (c.held_slot == c.sent_slot && !c.slot_from_server) || c.armed & armed::SLOT != 0
        );
        debug_assert_eq!(
            c.opts.silent_budget_sq.is_some(),
            c.armed & armed::BUDGET != 0
        );
        if c.armed & armed::TURN_TEST != 0 {
            armed_turn(c, &mut self.sim, silent_for);
        } else if c.aimed {
            turn(c, &self.sim);
        }
        // MinecraftClient.tick key processing (a GUI takes the mouse: buttons up).
        {
            // The screen as the inventory models it (vanilla: a window the client has no
            // screen for opens none; a window the client closed is gone at once).
            // `taken`: the screen or the death screen takes the buttons. A sign editor, sleep
            // or death ([`Core::rare`]) takes one cold branch; otherwise only a window counts and
            // the eyes are the awake ones.
            let (gui, taken, eye) = if c.rare {
                rare_keys(c, &self.sim)
            } else {
                let gui = c.inv.gui_open();
                (
                    gui,
                    gui,
                    awake_eye_height(&self.sim, c.opts.caps, c.pose.sneaking),
                )
            };
            // Queued presses (`TickContext::press`, [`queued_presses`]).
            let clicks = if c.clicks != 0 {
                queued_presses(c, taken)
            } else {
                0
            };
            // 26.1: the riptide strength of the held tridents, while it can matter.
            if self.sim.modern_inputs() && ((c.buttons.right && !gui) || c.hands.using_item()) {
                self.sim.held_use_inputs(&mut c.inv);
            }
            let eyes = Vec3::new(c.pose.pos.x, c.pose.pos.y + eye, c.pose.pos.z);
            let sim = &self.sim;
            let blocks = |x: i32, y: i32, z: i32| sim.block_query(x, y, z);
            let blocked = |p: ghast_protocol::BlockPos, f: crate::common::Face, id: u16| {
                sim.place_suppressed(p, f, id)
            };
            // The death screen takes the input too, until the respawn.
            let (left, right) = (c.buttons.left && !taken, c.buttons.right && !taken);
            // GameRenderer.updateTargetedEntity before the key handling: one oracle-proven
            // pick for the block and the entity. With both buttons up the hands never read it
            // (no click, and the dig is reset whatever the target), so it is only computed
            // when a button is down — here, at the vanilla pick point, from this state.
            let (target, entity) = if left || right || clicks != 0 {
                // (Only the pick reads these: the plain tick does not compute them.)
                let pick_rot = pick_rotation(c, sim);
                let look = hands::look_vector(pick_rot.0, pick_rot.1);
                let held_id = c.inv.held().and_then(|s| u16::try_from(s.id()).ok());
                let player_bb = pick_box(c.pose.pos);
                let (reach, item_ray) = items::entity_reach(c, sim);
                c.pick.fill(sim, c.opts.caps, || PickAim {
                    eyes,
                    rotation: pick_rot,
                    look,
                    player_bb,
                    reach,
                    item_ray,
                });
                let q = PickQuery {
                    eyes,
                    rotation: pick_rot,
                    look,
                    held: held_id,
                    now: true,
                    creative: c.game_mode == GameMode::Creative,
                    player_bb,
                    entities: &c.pick.entities,
                };
                let mut crosshair = sim.crosshair_target(&q);
                #[cfg(test)]
                if c.record_hits {
                    c.test_hit.set(Some(crosshair));
                }
                // 26.x: the active item's attack range picks first (out of line).
                if c.opts.caps.item_model == crate::version::ItemModel::Components {
                    crosshair = modern_attack_pick(c, sim, &q, crosshair, right);
                }
                let (b, mut e) = c.pick.split(crosshair, eyes);
                if right
                    && let Some(h) = &mut e
                    && let Some(ents) = sim.entities()
                {
                    h.interact = entity_click(c, ents, h.id);
                }
                (b, e)
            } else {
                (None, None)
            };
            let in_water = blocks(
                eyes.x.floor() as i32,
                eyes.y.floor() as i32,
                eyes.z.floor() as i32,
            )
            .is_some_and(|b| b.water);
            let mut held = held_item(&c.inv, sim);
            let mut off_held = off_held_item(&c.inv, sim);
            let creative = c.game_mode == GameMode::Creative;
            if right {
                use_equips(c, creative, &mut held, &mut off_held);
            }
            let mut placed = false;
            let first = c.out.len();
            // right clicks: the version's oracle-proven rules (`Sim::place_rules`,
            // `Sim::air_use`), built only on a tick with the right button (no work on the plain
            // tick)
            let mut rules_now;
            let rules: &dyn hands::RightRules = if right {
                rules_now = click_rules(
                    sim,
                    &c.inv,
                    &c.pose,
                    c.game_mode,
                    &c.abilities,
                    eyes,
                    use_food_level_of(&c.abilities, c.opts.caps.invulnerable_eating, c.health.food),
                );
                // the hands' stacks that cool down (1.9+)
                if !c.cooldowns.is_empty() {
                    rules_now.cooling = cooling_hands(c);
                }
                &rules_now
            } else {
                &hands::NoRightRules
            };
            let mut io = HandsIo {
                blocks: &blocks,
                target,
                held,
                held_stack: c.inv.held().cloned(),
                inv_version: c.inv.version(),
                food: use_food_level(c),
                off_held,
                off_stack: c.inv.offhand().cloned(),
                entity,
                factors: DigFactors {
                    on_ground: c.pose.on_ground,
                    in_water,
                    aqua_affinity: c.aqua_affinity,
                    haste: dig_haste(c),
                    fatigue: c.effects.get(&4).map_or(0, |a| fatigue_level(*a)),
                },
                sneaking: c.pose.sneaking,
                out: &mut c.out,
                broken: &mut c.broken_now,
                placed: &mut placed,
                spectator: c.game_mode == GameMode::Spectator,
                caps: c.opts.caps,
                busy: (left || right || clicks != 0) && sim.hands_busy(),
                creative,
                creative_dig: creative && c.opts.caps.creative_instant_dig,
                place_blocked: &blocked,
                may_dig: &|p, check| may_dig(sim, &c.inv, c.game_mode, p, check),
                rules,
            };
            c.hands.tick(left, right, clicks, &mut io);
            // the cooldowns this tick's item uses start (from the stacks before the uses)
            if c.hands.used_ok != 0 {
                let used = std::mem::take(&mut c.hands.used_ok);
                if c.opts.caps.item_cooldowns != crate::version::ItemCooldownRules::None {
                    use_cooldowns(c, used);
                }
            }
            // Other placements: the server's set_slot brings the new count of the held stack.
            let _ = placed;
            // interactItem: the item's use put the stack on (the server's slot updates follow).
            if right && let Some(off_hand) = c.hands.equipped.take() {
                equip_from_hand(&mut c.inv, off_hand, creative);
            }
            // The client's own stack changes of this tick's clicks (a use, a release, an
            // entity click, a seed planted: each one wrote a packet, so idle ticks skip it
            // all).
            if c.out.len() != first {
                predict_planting(c, sim, first);
                click_stack_effects(c, first, entity, sim.entities());
                // this tick's item uses in the air that the version's rules decided (each wrote
                // its packet): their blocks and the hands' stacks on the client
                if !c.hands.air_used.is_empty() {
                    air_used(c, &mut self.sim);
                }
            }
        }
        // This tick's attacks (behaviour and button): `PlayerEntity.attack` runs on the client
        // right after each attack packet, before the player's movement.
        if !c.hands.attacks.is_empty() {
            attack_effects(c, &mut self.sim);
        }
        // PlayerEntity.tick before the movement: the use ends when the used stack left the
        // hand (1.8: another slot, or the server replaced the held stack).
        if c.hands.using_item() && c.opts.caps.use_stop != crate::version::UseStop::AtSelect {
            held_use_check(c);
        } else {
            c.use_mark = None;
        }
        // PlayerEntity.tick after the cooldown count: another held item resets it.
        // (Out of line, only when the player's slots or the selection may have changed.)
        if c.inv.hands_touched() {
            cooldown_held_check(c);
        }
        // The tick's dig packets (behaviour actions and buttons): broken blocks turn to air
        // and the version keeps its records of them for the server's answers.
        if c.hands.dug || !c.hands.placing.is_empty() {
            // Only 1.16.5 records the digs that broke nothing.
            if !c.broken_now.is_empty() || !c.hands.placing.is_empty() || self.sim.records_digs() {
                sent_predictions(c, &mut self.sim);
            }
            c.hands.dug = false;
            c.hands.placing.clear();
        }
        // ClientPlayerEntity.tickMovement: a flight toggle is told to the server before the move.
        debug_assert!(c.want_flying.is_none() || c.armed & armed::FLYING != 0);
        if c.armed & armed::FLYING != 0 {
            armed_flying(c, &mut self.sim);
        }
        let first = c.out.len();
        // 26.1 per-tick inputs: updatingUsingItem, the glider (the other versions' sims do
        // nothing here).
        // 26.1 per-tick inputs, only when something can need them: a use, a release, a jump
        // press, attached rockets.
        // The keys the movement reads: none while dead (`isMovementBlocked`, the death screen
        // releases them) or while a screen is open (`setScreen` releases them).
        let controls = movement_controls(c);
        if self.sim.modern_inputs()
            && (c.hands.using_item()
                || c.hands.released_use().is_some()
                || controls.jump
                || self.sim.pre_tick_wanted())
        {
            let pre = crate::sim::PreTick {
                using: c.hands.use_item(),
                released: c.hands.released_use(),
                controls,
                look: (c.pose.yaw, c.pose.pitch),
                creative: c.game_mode == GameMode::Creative,
            };
            if !self.sim.pre_tick(&c.inv, &pre) {
                c.hands.stop_using();
            }
            // 26.x: a release whose `releaseUsing` succeeded starts the stack's `use_cooldown`
            if pre.released.is_some()
                && c.opts.caps.item_cooldowns == crate::version::ItemCooldownRules::Groups
                && self.sim.release_succeeded()
            {
                release_cooldown(c);
            }
        }
        let using = c.hands.using_item();
        self.sim.hand_items(&mut c.inv);
        self.sim
            .step(&mut c.pose, controls, using, c.entity_id, &mut c.out);
        // PlayerEntity.tickNewAi: the head turns to the yaw (1.8's pick, a 1.16.5 passenger's).
        // Kept only where a pick can read it: elsewhere it stays `None` and the pick skips the
        // check.
        if self.sim.keeps_head_yaw() || c.opts.caps.pick_head_yaw {
            c.head_yaw = Some(c.pose.yaw);
        }
        // ClientLevel.tickEntities: after this tick's pick and key handling, and after the
        // player (the first entity in the client's tick list): the other entities' ticks see
        // the moved player and push it (1.12.2, 26.1+).
        self.sim.tick_entities(&mut c.pose);
        // 26.3 Minecraft.tick: LocalPlayer.sendChanges after the entities and block entities
        // (the movement packets of a tick among moving blocks wait for it).
        self.sim.send_changes(c.entity_id, &mut c.out);
        c.stamp_entities(&mut self.sim);
        c.hands.count_use_tick();
        for o in &c.out[first..] {
            let Outbound::Move(m) = o else { continue };
            match *m {
                MovePacket::Position { pos, .. } => {
                    c.sent.pos = pos;
                    c.sent.motion = c.pose.motion;
                }
                MovePacket::Look { yaw, pitch, .. } => {
                    c.sent.yaw = yaw;
                    c.sent.pitch = pitch;
                }
                MovePacket::PositionLook {
                    pos, yaw, pitch, ..
                } => {
                    c.sent.pos = pos;
                    c.sent.motion = c.pose.motion;
                    c.sent.yaw = yaw;
                    c.sent.pitch = pitch;
                }
                MovePacket::Flying { .. } => {}
            }
        }
        c.sent.on_ground = c.pose.on_ground;
        c.sent.sneaking = c.pose.sneaking;
        c.sent.sprinting = c.pose.sprinting;
        c.sent.flying = c.pose.flying;
        c.swings += count_swings(&c.out);
        // Minecraft.tick's screen check: a dead player without a screen gets the death screen
        // or, with the immediate-respawn rule (1.15+, `respawn_screen` off), asks to respawn,
        // every tick until the server's respawn arrives (also when it joined already dead,
        // which brings no death event). With the death screen the behaviour decides
        // (`TickContext::respawn`).
        if c.dead && c.joined && !c.respawn_screen && !c.inv.gui_open() {
            c.out.push(Outbound::Respawn);
        }
        // Minecraft.tick ends with `tick_end` (1.21.2+), after the player's packets.
        if c.opts.caps.sends_tick_end {
            c.out.push(Outbound::TickEnd);
        }
        // PlayerEntity.tick: the item cooldowns count (only while one is kept; nothing since
        // the player's step reads them, and the tick's packets are written)
        if !c.cooldowns.is_empty() {
            tick_cooldowns(c);
        }

        if self.state.started && !self.state.failed {
            let name = c.opts.name.clone();
            let view = TickView {
                core: &self.core,
                world: &self.sim,
            };
            if catch_unwind(AssertUnwindSafe(|| b.after_tick(&view))).is_err() {
                log::error!(
                    "[{name}] behaviour {} panicked in after_tick: stopped",
                    b.name()
                );
                self.stop(b, "panic");
            }
        }
    }
}

/// Arm swings (main or off hand) in a packet list.
pub(super) fn count_swings(out: &[Outbound]) -> u64 {
    out.iter()
        .filter(|o| matches!(o, Outbound::Swing | Outbound::SwingOffHand))
        .count() as u64
}

/// Silence shorter than this counts as the server answering for
/// [`crate::Client::silent_budget`] (the anchor follows the player).
const SILENT_BUDGET_GRACE: Duration = Duration::from_millis(100);

/// [`crate::Client::silent_budget`], after the behaviour's tick: while the server answers the
/// anchor follows the player; once it is silent and the player moved `budget_sq.sqrt()`
/// blocks from the anchor, the movement keys stay released (the sneak stays: no fall off an
/// edge) until the server answers again.
#[inline(never)]
fn silent_budget(c: &mut Core, silent_for: Option<Duration>, budget_sq: f64) {
    if silent_for.is_none_or(|d| d <= SILENT_BUDGET_GRACE) {
        c.silent_anchor = c.pose.pos;
        if c.silent_spent {
            c.silent_spent = false;
            log::info!(
                "[{}] t{} server answering again: movement keys back",
                c.opts.name,
                c.tick
            );
        }
        return;
    }
    if !c.silent_spent {
        let (a, p) = (c.silent_anchor, c.pose.pos);
        let d2 = (p.x - a.x).powi(2) + (p.y - a.y).powi(2) + (p.z - a.z).powi(2);
        if d2 < budget_sq {
            return;
        }
        c.silent_spent = true;
        log::warn!(
            "[{}] t{} server silent for {} ms after {:.1} blocks: movement keys released",
            c.opts.name,
            c.tick,
            silent_for.unwrap_or_default().as_millis(),
            d2.sqrt()
        );
    }
    c.controls = Controls {
        sneak: c.controls.sneak,
        ..Controls::default()
    };
}

/// The movement keys of this tick's step: [`Controls::NONE`] while dead (`isMovementBlocked`
/// at health 0; the death screen released the keys) and, unless switched off
/// ([`crate::Client::gui_releases_keys`]), while a screen is open (a window, the player
/// inventory, a dialog: `setScreen` releases every key and the screen takes the keyboard;
/// 1.16.5's own inventory passes the keys pressed while it is open, [`screen_controls`]).
#[inline]
pub(super) fn movement_controls(c: &mut Core) -> Controls {
    if c.rare {
        rare_controls(c)
    } else if c.opts.gui_releases_keys && (c.inv.gui_open() || c.dialog.is_some()) {
        screen_controls(c)
    } else {
        c.controls
    }
}

/// [`movement_controls`] with a sign editor open, asleep or dead ([`Core::rare`]).
#[cold]
#[inline(never)]
fn rare_controls(c: &mut Core) -> Controls {
    // asleep: `isImmobile` (and the sleep screen holds the keys)
    if c.dead || c.sleeping.is_some() {
        Controls::NONE
    } else if c.opts.gui_releases_keys
        && (c.inv.gui_open() || c.dialog.is_some() || c.sign.is_some())
    {
        screen_controls(c)
    } else {
        c.controls
    }
}

/// The key handling's screen state with a sign editor open, asleep or dead ([`Core::rare`]):
/// whether a screen is open (the sign editor and the sleep screen count), whether the buttons
/// are taken (a screen or the death screen) and the eye height of the pick.
#[cold]
#[inline(never)]
fn rare_keys(c: &Core, sim: &(impl Sim + ?Sized)) -> (bool, bool, f64) {
    let gui = c.inv.gui_open() || c.sign.is_some() || c.sleeping.is_some();
    (
        gui,
        gui || c.dead,
        pick_eye_height(sim, c.opts.caps, c.pose.sneaking),
    )
}

/// Queued presses ([`TickContext::press`]), taken for this tick's key handling: vanilla
/// handles them there with the look the frames turned to before the tick (the turn already
/// ran), so the whole key handling picks with the look the movement packet then carries. A
/// screen or death (`taken`) drops them. Out of the plain tick's way.
#[cold]
#[inline(never)]
fn queued_presses(c: &mut Core, taken: bool) -> u8 {
    let clicks = std::mem::take(&mut c.clicks);
    if taken { 0 } else { clicks }
}

/// The turn toward the aim (whole mouse counts), unless an action written so far needs the
/// old look ([`CoreOptions::hold_turn_on_action`]). Inlined into the tick: a call here costs
/// the plain tick more than the turn's own tests.
#[inline(always)]
fn turn(c: &mut Core, sim: &(impl Sim + ?Sized)) {
    let (yaw, pitch) = c.rotation.step(c.pose.yaw, c.pose.pitch);
    if c.opts.hold_turn_on_action && !post_look_ok(c, sim, yaw, pitch) {
        // Grim RotationPlace re-checks a dig / place with the look of the movement
        // packet that follows it: keep the mouse still on the clicked block this tick.
        c.held_turns += 1;
    } else {
        c.turned = yaw != c.pose.yaw || pitch != c.pose.pitch;
        c.pose.yaw = yaw;
        c.pose.pitch = pitch;
    }
    c.aimed = false;
}

/// The turn of a tick with [`armed::TURN_TEST`] work, in this order: the opt-in silent move
/// budget (before the turn, as on every tick it is on), the test hook's forced look,
/// then the gate tick's held look (the loading screen held the mouse; an aim set on it turns
/// from the next tick) or the turn, then the behaviour's entity push switch for this tick's
/// entity ticks, then the held slot sync.
#[cold]
#[inline(never)]
fn armed_turn<S: Sim>(c: &mut Core, sim: &mut S, silent_for: Option<Duration>) {
    if let Some(budget_sq) = c.opts.silent_budget_sq {
        silent_budget(c, silent_for, budget_sq);
    }
    // The correction history: the position the last movement packet (or teleport answer)
    // sent, before this tick's packet replaces it in `c.sent`.
    if c.armed & armed::HISTORY != 0 {
        let sent = c.sent.pos;
        c.record_sent(sent);
    }
    c.armed &= !armed::TURN;
    #[cfg(test)]
    if let Some((yaw, pitch)) = c.forced_look.take() {
        if !c.forced_aim || (c.aimed && !c.gate_tick) {
            // A forced aim lands where the turn would (below), skipping the rotation.
            c.forced_aim = false;
            c.turned = yaw != c.pose.yaw || pitch != c.pose.pitch;
            c.pose.yaw = yaw;
            c.pose.pitch = pitch;
            c.aimed = false;
        } else {
            // No turn on this tick: the forced aim waits for the next turn.
            c.force_look((yaw, pitch));
        }
    }
    if c.gate_tick {
        c.gate_tick = false;
        held_look(c);
    } else if c.aimed {
        turn(c, &*sim);
    }
    if c.entity_push != c.entity_push_sim {
        c.entity_push_sim = c.entity_push;
        sim.set_entity_push(c.entity_push);
    }
    // ClientPlayerInteractionManager.tick (syncSelectedSlot) runs before the key processing:
    // a held slot the server changed is echoed before any click.
    if c.held_slot != c.sent_slot {
        c.sent_slot = c.held_slot;
        c.out.push(Outbound::HeldSlot(i16::from(c.sent_slot)));
    }
    c.slot_from_server = false;
}

/// The freeze while the server is silent: releases the keys and keeps only the vanilla movement
/// packet. `after_tick` still runs, so the last tick's events go too (it would see them again on
/// every tick); new ones wait in `pending` for the behaviour's next tick.
#[cold]
#[inline(never)]
fn hold(c: &mut Core) {
    c.controls = Controls::default();
    c.aimed = false;
    c.current.clear();
}

/// A tick after the one the behaviour ended in: `after_tick` still runs and saw the last events
/// then, so they go (it would see them again on every tick).
#[cold]
#[inline(never)]
fn ended(c: &mut Core) {
    c.current.clear();
}

/// The behaviour has ended while the session goes on: nobody reads the events any more, so the
/// tick drops them (they would pile up for the rest of the session).
#[cold]
#[inline(never)]
fn drop_events<S: Sim>(c: &mut Core, sim: &mut S) {
    c.pending.clear();
    c.dialogs_pending.clear();
    c.hands.use_events.clear();
    let _ = c.inv.drain_events();
    if let Some(s) = sim.entities_mut() {
        s.drain_events();
    }
    let more = c.pending.more();
    if sim.fishing_news() {
        sim.drain_fishing(&mut more.fishing);
    }
    sim.drain_block_updates(&mut c.pending.block_updates);
    c.pending.clear();
}

/// `ClientPlayerEntity.tickMovement`'s flight toggle ([`armed::FLYING`]): told to the server
/// before the move.
#[cold]
#[inline(never)]
fn armed_flying<S: Sim>(c: &mut Core, sim: &mut S) {
    c.armed &= !armed::FLYING;
    if let Some(f) = c.want_flying.take() {
        let first = c.out.len();
        sim.set_flying(f, &mut c.out);
        if c.out.len() > first {
            c.pose.flying = f;
        } else if f && !c.pose.flying {
            log::debug!(
                "[{}] t{} set_flying(true) refused: flight not allowed",
                c.opts.name,
                c.tick
            );
        }
    }
}

/// A tick that holds the look: the level-load gate tick (an aim set on it turns from the next
/// tick) or a sleeping one (the sleep screen `SleepingChatScreen` / `InBedChatScreen` holds
/// the mouse, so no turn and the aim is dropped; 1.16.5+ `LivingEntity.tick` levels the pitch
/// every tick, the movement packet carries 0).
#[cold]
#[inline(never)]
fn held_look(c: &mut Core) {
    if c.sleeping.is_none() {
        return;
    }
    c.aimed = false;
    if c.opts.caps.sleep_levels_pitch {
        c.pose.pitch = 0.0;
    }
}

/// The keys of a step with a screen open: none, except on the own inventory screen of a
/// version whose screen passes key events ([`Capabilities::own_inventory_passes_keys`]):
/// the keys held when it opened stay released (`KeyBinding.unpressAll`; the screen gets no
/// new press of them) until the behaviour lets go of them once, every key pressed after that
/// applies. Key repeats of a key held through the opening (the OS repeats a held key after
/// its repeat delay) are not modelled: such a key stays released, a possible input.
#[cold]
#[inline(never)]
fn screen_controls(c: &mut Core) -> Controls {
    if !c.opts.caps.own_inventory_passes_keys
        || !c.inv.inventory_open()
        || c.dialog.is_some()
        || c.sign.is_some()
    {
        return Controls::NONE;
    }
    let keys = c.controls;
    let held = c.screen_keys.get_or_insert(keys);
    // A key let go of leaves the held set: its next press passes through.
    let still = |h: bool, k: bool| h && k;
    *held = Controls {
        forward: still(held.forward, keys.forward),
        back: still(held.back, keys.back),
        left: still(held.left, keys.left),
        right: still(held.right, keys.right),
        jump: still(held.jump, keys.jump),
        sneak: still(held.sneak, keys.sneak),
        sprint: still(held.sprint, keys.sprint),
    };
    Controls {
        forward: keys.forward && !held.forward,
        back: keys.back && !held.back,
        left: keys.left && !held.left,
        right: keys.right && !held.right,
        jump: keys.jump && !held.jump,
        sneak: keys.sneak && !held.sneak,
        sprint: keys.sprint && !held.sprint,
    }
}

/// Hands the tick's dig and block-item placement packets to the sim in packet order
/// ([`Sim::dig_sent`], [`Sim::place_sent`]): whether each dig broke its block on the client,
/// each packet's 1.19+ prediction sequence (counted from the wire's last sequence the way the
/// wire will number this tick's predicting packets: dig start / finish, place, use item) and
/// the player's position before the tick's movement.
#[cold]
#[inline(never)]
fn sent_predictions<S: Sim>(c: &mut Core, sim: &mut S) {
    use crate::common::DigStatus;
    let player = c.pose.pos;
    let mut sequence = c.sequence.unwrap_or(0);
    let mut broken = 0;
    let mut placing = c.hands.placing.iter().copied().peekable();
    let any_item = c.inv.held().is_some() || c.inv.offhand().is_some();
    // items used by predicted placements: main hand, off hand
    let mut used = [0u8; 2];
    for (i, o) in c.out.iter().enumerate() {
        match *o {
            Outbound::Dig { status, pos, .. } => {
                let predicting = matches!(status, DigStatus::Start | DigStatus::Finish);
                if predicting {
                    sequence = sequence.wrapping_add(1);
                } else if status != DigStatus::Abort {
                    continue;
                }
                let b = predicting && c.broken_now.get(broken) == Some(&pos);
                if b {
                    broken += 1;
                }
                sim.dig_sent(pos, status, b, sequence, player);
            }
            Outbound::Place {
                pos,
                face,
                cursor,
                ref held,
                off_hand,
            }
            | Outbound::PlaceInside {
                pos,
                face,
                cursor,
                ref held,
                off_hand,
            } => {
                sequence = sequence.wrapping_add(1);
                while placing.next_if(|&p| (p as usize) < i).is_some() {}
                if placing.next_if_eq(&(i as u32)).is_none() {
                    continue;
                }
                let food_before = sim.food_level();
                if sim.place_sent(&crate::sim::predict::PlaceSent {
                    pos,
                    face,
                    held: held.as_ref(),
                    sneaking: c.pose.sneaking,
                    any_item,
                    game_mode: c.game_mode,
                    sequence,
                    player,
                    cursor: [cursor.x as f32, cursor.y as f32, cursor.z as f32],
                    yaw: c.pose.yaw,
                    food: use_food_level_of(
                        &c.abilities,
                        c.opts.caps.invulnerable_eating,
                        c.health.food,
                    ),
                }) && crate::sim::predict::placing_uses_item(c.game_mode)
                {
                    used[usize::from(off_hand)] = used[usize::from(off_hand)].saturating_add(1);
                }
                // a legacy cake bite: the client's hunger rose at once (`HungerManager.add`)
                if let (Some(a), Some(b)) = (food_before, sim.food_level())
                    && b != a
                {
                    c.health.food = (c.health.food + b - a).clamp(0, 20);
                }
            }
            Outbound::UseItem { .. } => {
                sequence = sequence.wrapping_add(1);
            }
            _ => {}
        }
    }
    debug_assert_eq!(
        broken,
        c.broken_now.len(),
        "a broken block without its dig packet"
    );
    for p in &c.broken_now[broken..] {
        sim.predict_air(p.x, p.y, p.z);
    }
    c.broken_now.clear();
    if used[0] > 0 {
        c.inv.consume_held(used[0]);
    }
    if used[1] > 0 {
        c.inv.consume_offhand(used[1]);
    }
}

/// The version's rules of a right click for [`HandsIo::rules`] (`Sim::place_rules`,
/// `Sim::air_use`), with what they read of the player.
pub(super) struct ClickRules<'a, W: Sim + ?Sized> {
    pub(super) sim: &'a W,
    pub(super) inv: &'a ghast_inventory::Inventory,
    pub(super) sneaking: bool,
    pub(super) game_mode: GameMode,
    pub(super) yaw: f32,
    pub(super) pitch: f32,
    /// The eyes (the item uses in the air; unused by the behaviour's actions).
    pub(super) eyes: Vec3,
    /// [`use_food_level`].
    pub(super) food: i32,
    /// `abilities.creativeMode`.
    pub(super) creative: bool,
    /// The main / off hand's stack cools down (1.9+).
    pub(super) cooling: [bool; 2],
}

/// [`ClickRules`] of a tick with the right button (out of the plain tick's way).
#[cold]
#[inline(never)]
pub(super) fn click_rules<'a, W: Sim + ?Sized>(
    sim: &'a W,
    inv: &'a ghast_inventory::Inventory,
    pose: &Pose,
    game_mode: GameMode,
    abilities: &crate::common::Abilities,
    eyes: Vec3,
    food: i32,
) -> ClickRules<'a, W> {
    ClickRules {
        sim,
        inv,
        sneaking: pose.sneaking,
        game_mode,
        yaw: pose.yaw,
        pitch: pose.pitch,
        eyes,
        food,
        creative: abilities.creative_mode(),
        cooling: [false; 2],
    }
}

impl<W: Sim + ?Sized> hands::RightRules for ClickRules<'_, W> {
    fn place(
        &self,
        pos: ghast_protocol::BlockPos,
        face: crate::common::Face,
        cursor: [f32; 3],
        hit_y: f64,
        off_hand: bool,
    ) -> crate::sim::predict::PlaceRules {
        let inv = self.inv;
        let q = crate::sim::predict::PlaceQuery {
            pos,
            face,
            cursor,
            hit_y,
            held: if off_hand { inv.offhand() } else { inv.held() },
            sneaking: self.sneaking,
            any_item: inv.held().is_some() || inv.offhand().is_some(),
            game_mode: self.game_mode,
            yaw: self.yaw,
            food: self.food,
        };
        let rules = self.sim.place_rules(&q);
        if !self.cooling[usize::from(off_hand)] || rules.block_packet == Some(false) {
            return rules;
        }
        // A cooling stack: the block's own use as with an empty hand (sneaking still reads
        // both hands), then PASS instead of the item's use on the block (a 1.12 block item
        // that cannot go there still fails first, without a packet).
        self.sim
            .place_rules(&crate::sim::predict::PlaceQuery { held: None, ..q })
    }

    fn cooling(&self, off_hand: bool) -> bool {
        self.cooling[usize::from(off_hand)]
    }

    fn air(&self, off_hand: bool) -> crate::sim::predict::AirAnswer {
        let inv = self.inv;
        let Some(stack) = (if off_hand { inv.offhand() } else { inv.held() }) else {
            return crate::sim::predict::AirAnswer::Flags;
        };
        self.sim.air_use(&crate::sim::predict::AirQuery {
            off_hand,
            stack,
            inv,
            eyes: self.eyes,
            yaw: self.yaw,
            pitch: self.pitch,
            game_mode: self.game_mode,
            creative: self.creative,
        })
    }
}

/// Whether the player may break the block at `pos` holding `stack` (`blockActionRestricted` is
/// false).
pub(super) fn may_break<W: Sim + ?Sized>(
    sim: &W,
    stack: Option<&ghast_inventory::Stack>,
    mode: GameMode,
    pos: ghast_protocol::BlockPos,
) -> bool {
    match mode {
        GameMode::Adventure => stack.is_some_and(|s| sim.can_destroy(s, pos)),
        GameMode::Spectator => false,
        _ => true,
    }
}

/// The hands' question about a dig ([`hands::DigCheck`]), for the held stack.
pub(super) fn may_dig<W: Sim + ?Sized>(
    sim: &W,
    inv: &ghast_inventory::Inventory,
    mode: GameMode,
    pos: ghast_protocol::BlockPos,
    check: hands::DigCheck,
) -> bool {
    match check {
        hands::DigCheck::Break => may_break(sim, inv.held(), mode, pos),
        hands::DigCheck::Border => sim.in_border(pos),
    }
}

/// 1.8 `SeedItem.use` / `CropItem.use` on the client: planting on the top of
/// its soil with air above uses one item at once (the server's set_slot follows later; it
/// sends none when the count already agrees). Applied to the `block_place` packets written
/// from `first` on. Other placements wait for the server's set_slot: predicting them needs
/// vanilla's full placement rules, and a wrong prediction would never be corrected.
pub(super) fn predict_planting(c: &mut Core, world: &dyn WorldView, first: usize) {
    if !c.opts.caps.seed_planting_prediction || c.game_mode == GameMode::Creative {
        return;
    }
    let mut uses = 0u8;
    for o in &c.out[first..] {
        let Outbound::Place {
            pos,
            face: crate::common::Face::Up,
            held: Some(held),
            off_hand: false,
            ..
        } = o
        else {
            continue;
        };
        // Seed item → its soil (wheat, pumpkin, melon seeds, carrot, potato: farmland;
        // nether wart: soul sand).
        let soil = match held.id() {
            295 | 361 | 362 | 391 | 392 => 60,
            372 => 88,
            _ => continue,
        };
        let id = |y: i32| world.raw_block(pos.x, y, pos.z).map(|s| s >> 4);
        if held.count() > i32::from(uses) && id(pos.y) == Some(soil) && id(pos.y + 1) == Some(0) {
            uses += 1;
        }
    }
    if uses > 0 {
        c.inv.consume_held(uses);
    }
}

/// What the client tick does with the clocks, kept in one byte of the core so the plain tick
/// tests nothing else: recomputed ([`ClockMode::of`]) wherever the tick rate or the clocks'
/// `known` change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ClockMode {
    /// Running, no `update_time` yet: nothing moves.
    Idle,
    /// Running, the clocks known: they move on each tick.
    Run,
    /// Frozen or stepping (`/tick freeze`, `/tick step`): [`frozen_clock_tick`].
    Frozen,
}

impl ClockMode {
    pub(super) fn of(rate: &crate::common::TickRate, clocks: &crate::common::Clocks) -> Self {
        if rate.frozen || rate.frozen_steps > 0 {
            ClockMode::Frozen
        } else if clocks.known() {
            ClockMode::Run
        } else {
            ClockMode::Idle
        }
    }
}

/// The clock tick while the game is frozen or stepping: `TickRateManager.tick` (a step
/// counted down), then the clocks when the tick runs.
#[cold]
#[inline(never)]
fn frozen_clock_tick(c: &mut Core) {
    if c.tick_rate.tick() {
        c.clocks.tick();
    }
    c.clock_mode = ClockMode::of(&c.tick_rate, &c.clocks);
}
