//! The client tick in vanilla's order: `Engine::tick_with` is the list of its phases, the phases
//! follow below in that order. The key handling (crosshair pick, buttons, hands) is `keys.rs`, the
//! screens' tick `screens.rs`, the dig and place predictions `clicks.rs`. Plus the behaviour's
//! lifecycle (`interests`, `stop`).
//!
//! What every plain tick runs is `#[inline(always)]` (the turn once fell out of line and cost each
//! tick 36 instructions); what is rare is `#[cold]` and out of line.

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
        c.time.tick();
        // `Gui.tick` (every client tick, after the packets): the title and action bar count
        // down.
        if let Some(h) = &mut c.hud
            && h.counting()
        {
            hud_countdown(h, &mut c.pending);
        }
        // Per-tick packet-order guard and click timeout of the inventory.
        c.inv.tick();
        column_ready(c, &self.sim);
        // Delayed resource pack answers (vanilla's pack updates run as main-thread tasks,
        // before the tick's packets).
        super::packs::pack_tick(c);
        // ClientPacketListener.tick: the key pair future finished → chat_session_update, before
        // the level-load check.
        if c.chat_session_due && c.joined {
            c.chat_session_due = false;
            c.out.push(Outbound::ChatSessionUpdate);
        }
        if c.level.gate == LevelGate::Waiting && c.joined {
            level_gate(c, &mut self.sim);
        }
        // The client player does not tick outside a loaded column (1.16 vanilla; on 1.8 the bot
        // waits for its column as well) nor before its level loaded (1.21.4+).
        if !c.ready || c.level.gate == LevelGate::Waiting {
            outside_the_world(c, &mut self.sim);
            return;
        }

        let silent_for = server_silence(c, now);
        // `Screen.tick` and the sim's news, after the packets and before the key handling.
        screens_tick(c, &mut self.sim);
        // Its actions are written at once, so the server judges them with the last tick's pose; the
        // aim and the keys it sets are used below.
        self.behaviour_tick(b, commands);

        let c = &mut self.core;
        // Before the keys: they pick with the look the frames turned to.
        frame_turn(c, &mut self.sim, silent_for);
        // MinecraftClient.tick key processing (a GUI takes the mouse: buttons up).
        keys(c, &mut self.sim);
        // This tick's attacks (behaviour and button): `PlayerEntity.attack` runs on the client
        // right after each attack packet, before the player's movement.
        if !c.hands.attacks.is_empty() {
            attack_effects(c, &mut self.sim);
        }
        // Before the movement: a use that ends no longer slows the player, broken blocks are air.
        held_checks(c);
        block_predictions(c, &mut self.sim);
        // ClientPlayerEntity.tickMovement: a flight toggle is told to the server before the move.
        debug_assert!(c.want_flying.is_none() || c.armed & armed::FLYING != 0);
        if c.armed & armed::FLYING != 0 {
            armed_flying(c, &mut self.sim);
        }
        let first = c.out.len();
        if c.rare && player_removed(c) {
            removed_tick(c, &mut self.sim);
        } else if c.rare && c.camera.is_some() {
            camera_tick(c, &mut self.sim, first);
        } else {
            movement(c, &mut self.sim);
        }
        c.hands.count_use_tick();
        remember_sent(c, first);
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

        self.after_tick(b);
    }

    /// The behaviour's turn of the tick: [`Behavior::tick`] with the events since its last one. On
    /// hold while the server is silent; its events go nowhere once it has ended.
    #[inline(always)]
    fn behaviour_tick<B: Behavior>(
        &mut self,
        b: &mut B,
        commands: &dyn Fn(&str) -> crate::dialog::CommandCheck,
    ) {
        let c = &mut self.core;
        if c.silence.hold {
            hold(c);
        } else if !self.state.failed && !self.state.done {
            take_events(c, &mut self.sim);
            self.run_behaviour(b, commands);
        } else {
            ended(c);
        }

        if self.state.done || self.state.failed {
            drop_events(&mut self.core, &mut self.sim);
        }
    }

    /// [`Behavior::start`] on its first tick, then [`Behavior::tick`]; a panic ends it.
    #[inline(always)]
    fn run_behaviour<B: Behavior>(
        &mut self,
        b: &mut B,
        commands: &dyn Fn(&str) -> crate::dialog::CommandCheck,
    ) {
        let c = &mut self.core;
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
    }

    /// [`Behavior::after_tick`]: the behaviour sees what the tick did.
    #[inline(always)]
    fn after_tick<B: Behavior>(&mut self, b: &mut B) {
        if self.state.started && !self.state.failed {
            let name = self.core.opts.name.clone();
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

/// Whether the player's column is loaded ([`Core::ready`]), so that the player ticks.
#[inline(always)]
fn column_ready<S: Sim>(c: &mut Core, sim: &S) {
    let was_ready = c.ready;
    // 1.21.4+ (`LocalPlayer.tick` without the old `hasChunkAt` check): once the level loaded,
    // the player ticks in an unloaded column too (its blocks read as void air).
    c.ready = c.teleported_once && (c.level.gate == LevelGate::Loaded || c.column_loaded(sim));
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
}

/// 1.21.4+ `LevelLoadTracker`, while the level loads: after the server's "chunks load start" the
/// level is ready once the player's section is compiled and visible
/// (`isSectionCompiledAndVisible`; spectators and dead players at once); after 30 s it lets the
/// player in anyway. The first compile needs the 3x3 columns around the player
/// (`hasAllNeighbors`) and happens in a frame after the tick that received them, so the earliest
/// ready tick is the next one (a nearby section has no fade-in). `player_loaded` goes out from the
/// connection tick, before the key handling and the player tick.
#[cold]
#[inline(never)]
fn level_gate<S: Sim>(c: &mut Core, sim: &mut S) {
    let near = c.neighbourhood_loaded(sim);
    let (compiled, timed_out) = c.level.count(near);
    // The oracle-proven gate (ghast_physics::modern::LoadGate) decides (dead players,
    // spectators and feet outside the build height included); "section compiled" is
    // ours: the nine columns on two consecutive ticks.
    let compiled = c.ready && compiled;
    #[cfg(test)]
    let (compiled, timed_out) = c.test.gate.unwrap_or((compiled, timed_out));
    if sim.load_gate_tick(compiled, timed_out) {
        c.level.gate = LevelGate::Loaded;
        c.gate_tick = true;
        c.armed |= armed::GATE;
        c.out.push(Outbound::PlayerLoaded);
        log::debug!("[{}] t{} player loaded", c.opts.name, c.tick);
    }
}

/// The tick of a client whose player does not tick (its column is not loaded, or its level).
#[cold]
#[inline(never)]
fn outside_the_world<S: Sim>(c: &mut Core, sim: &mut S) {
    // 1.8.9: the terrain screen (open until the first position, so only here) sends a
    // keep-alive with id 0 on every 20th of its ticks.
    if let Some(t) = &mut c.screens.terrain {
        *t += 1;
        if *t % 20 == 0 {
            c.out.push(Outbound::KeepAlive(0));
        }
    }
    if c.opts.caps.sends_tick_end && c.joined {
        c.out.push(Outbound::TickEnd);
    }
    // Behind the level-load gate only the player's entity tick counter runs.
    if c.level.gate == LevelGate::Waiting && c.joined {
        sim.tick_unloaded();
    }
    sim.tick_entities(&mut c.pose);
    sim.tick_border_outside();
    c.stamp_entities(sim);
    // No behaviour takes the entity events here, and the server can go on for hours.
    if let Some(s) = sim.entities_mut() {
        let dropped = s.trim_events(MAX_PENDING_ENTITY_EVENTS);
        if dropped > 0 {
            c.pending.more().entities_dropped += dropped;
        }
    }
}

/// The server's silence.
#[derive(Debug, Default)]
pub(super) struct Silence {
    /// When the last bytes came from the server (`None`: none did yet).
    pub(super) last_inbound: Option<Instant>,
    /// It has been silent for longer than [`CoreOptions::silent_hold`]: the behaviour is on hold.
    pub(super) hold: bool,
    /// [`crate::Client::silent_budget`]: the player's position when the server last answered.
    pub(super) anchor: Vec3,
    /// [`crate::Client::silent_budget`]: the budget is spent, the movement keys stay released.
    pub(super) spent: bool,
}

/// The silent-server guard: how long nothing arrived (`None`: nothing ever did), and in
/// [`Silence::hold`] whether that is long enough to hold the behaviour.
#[inline(always)]
fn server_silence(c: &mut Core, now: Instant) -> Option<Duration> {
    let silent_for = c
        .silence
        .last_inbound
        .map(|t| now.saturating_duration_since(t));
    let hold = silent_for.is_some_and(|d| d > c.opts.silent_hold);
    if hold != c.silence.hold {
        c.silence.hold = hold;
        if hold {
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
    silent_for
}

/// The screens' tick and what the sim has to tell before the behaviour's tick: the sign screen may
/// close by itself, sleep begins, ends and counts (the sim's news, 1.16.5+ entity data, and
/// `sleepTimer`), and a 26.x horse-family mount just boarded sets its view (vanilla snaps while
/// handling the packet, the frame turns from there). Sleep and view come in one call
/// ([`Sim::take_news`]), skipped while the sim has no news ([`Sim::has_news`]).
#[inline(always)]
fn screens_tick<S: Sim>(c: &mut Core, sim: &mut S) {
    debug_assert_eq!(c.rare, c.rare_now());
    if sim.has_news() {
        let slept = sim.take_news(&mut c.pose);
        if c.rare || slept.is_some() {
            rare_screens_tick(c, sim, slept);
        }
    } else if c.rare {
        rare_screens_tick(c, sim, None);
    }
}

/// The events since the behaviour's last tick become the ones it sees now
/// ([`TickContext::events`]), with those of the inventory, the hands and the sim, and what the
/// client itself draws from them (absorption, the item in use, the boots' enchantments).
#[inline(always)]
fn take_events<S: Sim>(c: &mut Core, sim: &mut S) {
    std::mem::swap(&mut c.pending, &mut c.current);
    c.pending.clear();
    if let Some(a) = sim.take_absorption() {
        c.current.health_changed |= a.to_bits() != c.health.absorption.to_bits();
        c.health.absorption = a;
    }
    if let Some(f) = sim.take_living_flags()
        && c.opts.caps.living_flags_drive_use
    {
        living_flags_use(c, f);
    }
    c.screens.take_dialog_events();
    c.current.inventory = c.inv.drain_events();
    if !c.hands.use_events.is_empty() {
        take_use_events(c);
    }
    if let Some(s) = sim.entities_mut() {
        let ev = s.drain_events();
        let n = ev.len();
        if n > 0 {
            let skip = n.saturating_sub(MAX_PENDING_ENTITY_EVENTS);
            let m = c.current.more();
            m.entities.extend(ev.skip(skip));
            m.entities_dropped += skip;
        }
    }
    if sim.fishing_news() {
        sim.drain_fishing(&mut c.current.more().fishing);
    }
    c.current.block_updates_dropped = sim.drain_block_updates(&mut c.current.block_updates);
    if c.current.inventory.player_changed {
        // Armour enchantments that change movement / digging.
        let ench = |a: usize, id: i32, name: &str| {
            c.inv.armor(a).map_or(0, |s| enchant_level(s, id, name))
        };
        let depth = ench(3, 8, "depth_strider");
        let soul = ench(3, -1, "soul_speed");
        c.aqua_affinity = ench(0, 6, "aqua_affinity") > 0;
        sim.boots(depth, soul);
        sim.feet_item(c.inv.armor(3).map(|s| s.id()));
    }
    // what the open screen sent by itself while the server's packets were applied (the
    // 1.16.5 anvil's rename_item), before this tick's actions
    for o in c.inv.take_screen_packets() {
        c.out.push(Outbound::Inventory(o));
    }
}

/// The turn: vanilla turns the player at frame time (1.8 / 1.12 `GameRenderer.render` calling
/// `Entity.increaseTransforms`, 1.16.5 `Mouse.updateMouse`, 26.x
/// `MouseHandler.handleAccumulatedMovement`, each after the frame's ticks), so the tick's
/// crosshair pick and key handling (held buttons and queued clicks alike) use the look the frames
/// turned to, and the movement packet carries the same look. Rotation runs only on ticks the
/// behaviour aimed (budgets untouched otherwise).
#[inline(always)]
fn frame_turn<S: Sim>(c: &mut Core, sim: &mut S, silent_for: Option<Duration>) {
    c.turned = false;
    // The opt-in silent move budget, the gate tick, an entity push switch and the test
    // hook's forced look take one cold branch ([`armed_turn`]); the plain tick only turns.
    // The turn is held when it would take the crosshair off a dig / place / attack the
    // behaviour wrote this tick (`hold_turn_on_action`).
    debug_assert!(!c.gate_tick || c.armed & armed::GATE != 0);
    debug_assert!(c.entity_push == c.entity_push_sim || c.armed & armed::PUSH != 0);
    #[cfg(test)]
    debug_assert!(c.test.look.is_none() || c.armed & armed::FORCED != 0);
    debug_assert!(!c.slot.sync_due() || c.armed & armed::SLOT != 0);
    debug_assert_eq!(
        c.opts.silent_budget_sq.is_some(),
        c.armed & armed::BUDGET != 0
    );
    if c.armed & armed::TURN_TEST != 0 {
        armed_turn(c, sim, silent_for);
    } else if c.aimed {
        turn(c, sim);
    }
}

/// `PlayerEntity.tick` before the movement: what a changed held stack ends.
#[inline(always)]
fn held_checks(c: &mut Core) {
    // The use ends when the used stack left the hand (1.8: another slot, or the server replaced
    // the held stack).
    if c.hands.using_item() && c.opts.caps.use_stop != crate::version::UseStop::AtSelect {
        held_use_check(c);
    } else {
        c.use_mark = None;
    }
    // After the attack cooldown's count: another held item resets it (out of line, only when the
    // player's slots or the selection may have changed).
    if c.inv.hands_touched() {
        cooldown_held_check(c);
    }
}

/// The tick's dig packets (behaviour actions and buttons): broken blocks turn to air and the
/// version keeps its records of them, and of the placements, for the server's answers.
#[inline(always)]
fn block_predictions<S: Sim>(c: &mut Core, sim: &mut S) {
    if c.hands.dug || !c.hands.placing.is_empty() {
        // Only 1.16.5 records the digs that broke nothing.
        if !c.broken_now.is_empty() || !c.hands.placing.is_empty() || sim.records_digs() {
            sent_predictions(c, sim);
        }
        c.hands.dug = false;
        c.hands.placing.clear();
    }
}

/// The 20th tick of a death removes the player from the client's world (`LivingEntity`'s
/// `deathTime`, `LocalPlayer.tickDeath`): no ticks and no packets of it until the respawn. (Vanilla
/// stays that way when a plugin heals the player without one; here it then ticks again.)
#[cold]
#[inline(never)]
fn player_removed(c: &Core) -> bool {
    let last = if c.opts.caps.sends_changes_after_entities {
        19
    } else {
        20
    };
    c.dead && c.death_ticks > last
}

/// [`movement`] while the player looks through another entity (`isCamera()`): the sneak key does
/// not move a flying player, the sprint and sneak changes (26.x: the input) go out, no movement
/// packet, and what the last one said stays as it was. The server keeps the spectator at the entity
/// and teleports it when that ends.
#[cold]
#[inline(never)]
fn camera_tick<S: Sim>(c: &mut Core, sim: &mut S, first: usize) {
    let before = sim.look_away(c.controls.sneak);
    movement(c, sim);
    sim.look_back(before);
    let own = c.out.split_off(first);
    let other = |o: &Outbound| !matches!(o, Outbound::Move(_));
    c.out.extend(own.into_iter().filter(other));
}

/// What goes on of [`movement`] without the player.
#[cold]
#[inline(never)]
fn removed_tick<S: Sim>(c: &mut Core, sim: &mut S) {
    sim.tick_entities(&mut c.pose);
    sim.tick_border_outside();
    c.stamp_entities(sim);
}

/// The player's movement (`PlayerEntity.tick`, `tickMovement`) and what follows it in the client's
/// tick: the other entities, then the movement packets the version holds back until after them.
#[inline(always)]
fn movement<S: Sim>(c: &mut Core, sim: &mut S) {
    if c.rare || c.inv.gui_open() {
        portal_closes_screens(c, &*sim);
    }
    // The keys the movement reads: none while dead (`isMovementBlocked`, the death screen
    // releases them) or while a screen is open (`setScreen` releases them).
    let controls = movement_controls(c);
    // 26.1 per-tick inputs (the other versions' sims do nothing here), only when something can
    // need them: a use, a release, a jump press, attached rockets.
    if sim.modern_inputs()
        && (c.hands.using_item()
            || c.hands.released_use().is_some()
            || controls.jump
            || sim.pre_tick_wanted())
    {
        use_inputs(c, sim, controls);
    }
    let using = c.hands.using_item();
    sim.hand_items(&mut c.inv);
    sim.step(&mut c.pose, controls, using, c.entity_id, &mut c.out);
    // PlayerEntity.tickNewAi: the head turns to the yaw (1.8's pick, a 1.16.5 passenger's).
    // Kept only where a pick can read it: elsewhere it stays `None` and the pick skips the
    // check.
    if sim.keeps_head_yaw() || c.opts.caps.pick_head_yaw {
        c.head_yaw = Some(c.pose.yaw);
    }
    // ClientLevel.tickEntities: after this tick's pick and key handling, and after the
    // player (the first entity in the client's tick list): the other entities' ticks see
    // the moved player and push it (1.12.2, 26.1+).
    sim.tick_entities(&mut c.pose);
    // 26.3 Minecraft.tick: LocalPlayer.sendChanges after the entities and block entities
    // (the movement packets of a tick among moving blocks wait for it).
    sim.send_changes(c.entity_id, &mut c.out);
    c.stamp_entities(sim);
}

/// 26.1 per-tick inputs: `updatingUsingItem`, the glider.
#[inline(always)]
fn use_inputs<S: Sim>(c: &mut Core, sim: &mut S, controls: Controls) {
    let pre = crate::sim::PreTick {
        using: c.hands.use_item(),
        released: c.hands.released_use(),
        controls,
        look: (c.pose.yaw, c.pose.pitch),
        creative: c.game_mode == GameMode::Creative,
    };
    if !sim.pre_tick(&c.inv, &pre) {
        c.hands.stop_using();
    }
    // 26.x: a release whose `releaseUsing` succeeded starts the stack's `use_cooldown`
    if pre.released.is_some()
        && c.opts.caps.item_cooldowns == crate::version::ItemCooldownRules::Groups
        && sim.release_succeeded()
    {
        release_cooldown(c);
    }
}

/// The pose the server has after this tick ([`Core::sent`]): what the movement packets written
/// from `first` on carried, and the flags.
#[inline(always)]
fn remember_sent(c: &mut Core, first: usize) {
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
        c.silence.anchor = c.pose.pos;
        if c.silence.spent {
            c.silence.spent = false;
            log::info!(
                "[{}] t{} server answering again: movement keys back",
                c.opts.name,
                c.tick
            );
        }
        return;
    }
    if !c.silence.spent {
        let (a, p) = (c.silence.anchor, c.pose.pos);
        let d2 = (p.x - a.x).powi(2) + (p.y - a.y).powi(2) + (p.z - a.z).powi(2);
        if d2 < budget_sq {
            return;
        }
        c.silence.spent = true;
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
        c.sent_ring.record(c.sent.pos);
    }
    c.armed &= !armed::TURN;
    #[cfg(test)]
    if let Some((yaw, pitch)) = c.test.look.take() {
        if !c.test.aim || (c.aimed && !c.gate_tick) {
            // A forced aim lands where the turn would (below), skipping the rotation.
            c.test.aim = false;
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
    if let Some(o) = c.slot.sync() {
        c.out.push(o);
    }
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
    c.screens.dialogs_pending.clear();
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
    if c.screens.sleeping.is_none() {
        return;
    }
    c.aimed = false;
    if c.opts.caps.sleep_levels_pitch {
        c.pose.pitch = 0.0;
    }
}
