//! Inbound packets applied to the core on arrival: `Engine::handle`, with the chat, maps, sign
//! editor, sleep and the HUD's cold paths. A new client player or level: `join.rs`; the server
//! moves or turns the player: `teleport.rs`; health, effects, attributes, statuses, game state
//! and held slot: `own_state.rs`.

use super::*;
use crate::sim::sane_motion;

/// Queues a HUD event for the behaviour's next tick.
pub(super) fn push_hud(ev: &mut TickEvents, e: crate::hud::HudEvent) {
    let m = ev.more();
    if m.hud.len() < MAX_PENDING_HUD {
        m.hud.push(e);
    } else {
        m.hud_dropped += 1;
    }
}

// The HUD's paths are out of line and cold, so the packet handler and the tick stay as small
// (and as inlinable) as without the HUD when it is off and no tab completion is pending.

/// A chat message with the HUD on: an action bar message (1.8 – 1.16.5 chat position 2, 26.x
/// overlay system messages: `setOverlayMessage`) goes to the HUD; returns the message when the
/// behaviour wants chat too.
#[cold]
#[inline(never)]
fn hud_chat(c: &mut Core, m: ChatMessage) -> Option<ChatMessage> {
    if let Some(h) = &mut c.hud {
        if m.position == crate::common::ChatPosition::ActionBar {
            let t = crate::hud::Text::from_component(m.component());
            let ev = &mut c.pending;
            h.action_bar_op(t, |e| push_hud(ev, e));
        }
        if !c.chat_events {
            return None;
        }
    }
    Some(m)
}

/// The HUD packets (boss bars, titles, action bar, tab list) and tab-completion answers.
#[cold]
#[inline(never)]
fn hud_packet(c: &mut Core, p: Inbound) {
    match p {
        Inbound::BossBar(op) => {
            if let Some(h) = &mut c.hud {
                let ev = &mut c.pending;
                if !h.boss_bar_op(op, |e| push_hud(ev, e)) {
                    log::debug!(
                        "[{}] t{} update of an unknown boss bar",
                        c.opts.name,
                        c.tick
                    );
                }
            }
        }
        Inbound::Title(op) => {
            if let Some(h) = &mut c.hud {
                let ev = &mut c.pending;
                h.title_op(op, |e| push_hud(ev, e));
            }
        }
        Inbound::ActionBar(t) => {
            if let Some(h) = &mut c.hud {
                let ev = &mut c.pending;
                h.action_bar_op(t, |e| push_hud(ev, e));
            }
        }
        Inbound::TabList { header, footer } => {
            if let Some(h) = &mut c.hud {
                let ev = &mut c.pending;
                h.tab_list(header, footer, |e| push_hud(ev, e));
            }
        }
        Inbound::TabComplete(r) => {
            let t = c.tabs.answer(r);
            let m = c.pending.more();
            if m.tabs.len() < MAX_PENDING_TABS {
                m.tabs.push(t);
            }
        }
        _ => {}
    }
}

/// `open_sign_entity` (`onSignEditorOpen` / `handleOpenSignEditor` → `openTextEdit`).
#[cold]
#[inline(never)]
pub(super) fn open_sign(c: &mut Core, sim: &(impl Sim + ?Sized), e: crate::sign::SignEditor) {
    use crate::sign::{OpenSign, SignCloseReason, SignEvent, SignRules};
    let rules = c.opts.caps.sign_editor;
    let here = sim.sign_at(e.pos);
    if rules == SignRules::Sided && here != Some(true) {
        // 26.x: no SignBlockEntity there → "Ignoring openTextEdit on an invalid entity"
        log::debug!(
            "[{}] t{} sign editor at {:?} ignored: no sign there",
            c.opts.name,
            c.tick,
            e.pos
        );
        push_sign(c, SignEvent::Ignored(e));
        return;
    }
    if c.sign.is_some() {
        // setScreen(new): the old screen's removed() sends its lines
        close_sign_screen(c, Some(SignCloseReason::Replaced));
    }
    log::debug!(
        "[{}] t{} sign editor at {:?} (front {})",
        c.opts.name,
        c.tick,
        e.pos,
        e.front
    );
    c.sign = Some(OpenSign {
        editor: e,
        // 1.16.5: the made-up block entity reads the block there on the first tick
        check_first_tick: rules == SignRules::FirstTickCheck && here != Some(true),
    });
    c.rare = true;
    push_sign(c, SignEvent::Opened(e));
}

/// The sign screen goes away (`removed()`): its lines go out (the behaviour's, or four empty
/// ones). `reason`: the client closed it by itself (reported as an event).
pub(super) fn close_sign_screen(c: &mut Core, reason: Option<crate::sign::SignCloseReason>) {
    if let Some(s) = c.sign.take() {
        c.update_rare();
        c.out.push(Outbound::UpdateSign {
            pos: s.editor.pos,
            front: s.editor.front,
            lines: Box::default(),
        });
        if let Some(r) = reason {
            push_sign(c, crate::sign::SignEvent::Closed(s.editor, r));
        }
    }
}

/// A server push on us for [`TickEvents::knockback`] (at most [`MAX_PENDING_KNOCKBACK`]).
fn knockback(c: &mut Core, motion: Vec3, explosion: bool) {
    let m = c.pending.more();
    if m.knockback.len() < MAX_PENDING_KNOCKBACK {
        m.knockback
            .push(crate::common::Knockback { motion, explosion });
    }
}

/// [`sane_motion`] of the player's motion with a push added.
fn sane_push(sim: &(impl Sim + ?Sized), push: Vec3) -> bool {
    let v = sim.velocity_now();
    sane_motion([v.x + push.x, v.y + push.y, v.z + push.z])
}

fn push_sign(c: &mut Core, e: crate::sign::SignEvent) {
    let m = c.pending.more();
    if m.signs.len() < MAX_PENDING_SIGNS {
        m.signs.push(e);
    }
}

/// The sign screen's tick (`Screen.tick` after the packets, before the key handling): 1.16.5
/// closes an editor opened where the client had no sign; 26.x closes it when the sign is gone
/// or the player too far (`AbstractSignEditScreen.isValid`).
#[cold]
#[inline(never)]
pub(super) fn sign_screen_tick(c: &mut Core, sim: &(impl Sim + ?Sized)) {
    use crate::sign::{SignCloseReason, SignRules};
    let Some(s) = c.sign else { return };
    let reason = if s.check_first_tick {
        // 1.16.5 sends the editor before the block (the vanilla client has its own placement
        // prediction there): air may be a sign ghast did not predict, so only another block
        // closes the editor
        let p = s.editor.pos;
        let other =
            sim.sign_at(p) == Some(false) && sim.block_query(p.x, p.y, p.z).is_some_and(|q| !q.air);
        if let Some(o) = &mut c.sign {
            o.check_first_tick = false;
        }
        other.then_some(SignCloseReason::BlockGone)
    } else if c.opts.caps.sign_editor == SignRules::Sided {
        if sim.sign_at(s.editor.pos) != Some(true) {
            Some(SignCloseReason::BlockGone)
        } else {
            // Player.isWithinBlockInteractionRange(pos, 4.0): the block's box to the eyes
            let eye = c.pose.pos.y + pick_eye_height(sim, c.opts.caps, c.pose.sneaking);
            let p = s.editor.pos;
            let d = |v: f64, lo: i32| (f64::from(lo) - v).max(v - f64::from(lo + 1)).max(0.0);
            let (dx, dy, dz) = (d(c.pose.pos.x, p.x), d(eye, p.y), d(c.pose.pos.z, p.z));
            let max = sim.block_interaction_range() + 4.0;
            (dx * dx + dy * dy + dz * dz >= max * max).then_some(SignCloseReason::TooFar)
        }
    } else {
        None
    };
    if reason.is_some() {
        close_sign_screen(c, reason);
    }
}

/// The player is asleep in `bed` (already put on it).
#[cold]
#[inline(never)]
pub(super) fn fell_asleep(c: &mut Core, bed: ghast_protocol::BlockPos) {
    log::debug!(
        "[{}] t{} asleep in the bed at {:?}",
        c.opts.name,
        c.tick,
        bed
    );
    c.sleeping = Some(bed);
    c.rare = true;
    c.sleep_ticks = 0;
    let m = c.pending.more();
    m.sleep.push(crate::common::SleepEvent::FellAsleep(bed));
}

/// The player woke up.
#[cold]
#[inline(never)]
pub(super) fn woke_up(c: &mut Core) {
    if c.sleeping.take().is_some() {
        c.update_rare();
        log::debug!("[{}] t{} woke up", c.opts.name, c.tick);
        let m = c.pending.more();
        m.sleep.push(crate::common::SleepEvent::WokeUp);
    }
}

/// Once per tick while a sign editor is open, the player sleeps or is dead ([`Core::rare`]),
/// or when the sim saw our sleeping position change: the sign screen's tick, then the sleep
/// timer (`sleepTimer++`, at most 100) and the sim's news.
#[cold]
#[inline(never)]
pub(super) fn rare_screens_tick(
    c: &mut Core,
    sim: &(impl Sim + ?Sized),
    change: Option<Option<ghast_protocol::BlockPos>>,
) {
    if c.sign.is_some() {
        sign_screen_tick(c, sim);
    }
    if change.is_some() || c.sleeping.is_some() {
        sleep_tick(c, change);
    }
}

fn sleep_tick(c: &mut Core, change: Option<Option<ghast_protocol::BlockPos>>) {
    match change {
        Some(Some(bed)) => fell_asleep(c, bed),
        Some(None) => woke_up(c),
        None => {}
    }
    if c.sleeping.is_some() {
        c.sleep_ticks = (c.sleep_ticks + 1).min(100);
        // The sleep screen holds the mouse: the tick's look step takes the held-look path
        // (`tick::held_look`), so the plain tick tests no sleep flag there.
        c.gate_tick = true;
        c.armed |= armed::GATE;
    }
}

/// `Gui.tick` while a title or the action bar counts down.
#[cold]
#[inline(never)]
pub(super) fn hud_countdown(h: &mut crate::hud::Hud, ev: &mut TickEvents) {
    h.tick(|e| push_hud(ev, e));
}

impl<S: Sim> Engine<S> {
    /// Applies one inbound packet (except disconnect and compression, which the connection
    /// handles).
    pub(crate) fn handle(&mut self, p: Inbound) {
        let c = &mut self.core;
        let sim = &mut self.sim;
        match p {
            Inbound::KeepAlive(id) => c.out.push(Outbound::KeepAlive(id)),
            Inbound::JoinGame(j) => join_game(c, sim, j),
            Inbound::Respawn {
                dimension,
                game_mode,
                keep,
            } => respawn(c, sim, dimension, game_mode, keep),
            Inbound::Teleport(t) => teleport(c, sim, t),
            Inbound::Chat(m) => {
                // the HUD's share is out of line (rare: only with `Interests::HUD`)
                let m = if c.hud.is_some() {
                    match hud_chat(c, m) {
                        Some(m) => m,
                        // decoded for the HUD only
                        None => return,
                    }
                } else {
                    m
                };
                if c.pending.chat.len() < MAX_PENDING_CHAT {
                    c.pending.chat.push(m);
                } else {
                    c.pending.chat_dropped += 1;
                }
            }
            p @ (Inbound::BossBar(_)
            | Inbound::Title(_)
            | Inbound::ActionBar(_)
            | Inbound::TabList { .. }
            | Inbound::TabComplete(_)) => hud_packet(c, p),
            Inbound::OpenSign(e) => open_sign(c, &*sim, e),
            Inbound::UseBed { entity_id, bed } if entity_id == c.entity_id => {
                // trySleep on the client: the player goes on the bed
                sim.sleep_at(&mut c.pose, bed);
                fell_asleep(c, bed);
            }
            Inbound::WakeUp(id) if id == c.entity_id => {
                // awaken on the client: the standing box again
                sim.wake_up();
                woke_up(c);
            }
            Inbound::UseBed { .. } | Inbound::WakeUp(_) => {}
            Inbound::Time(t) => {
                c.clocks.apply(&t);
                c.clock_mode = super::tick::ClockMode::of(&c.tick_rate, &c.clocks);
                // the dimension's day clock (26.x: by its world clock registry id)
                c.day_clock = sim.day_clock();
            }
            Inbound::Health(h) => health_update(c, sim, h),
            Inbound::Death(d) => {
                if d.entity_id == c.entity_id && !c.respawn_screen {
                    // 1.16 immediate respawn: the client respawns without a death screen.
                    c.out.push(Outbound::Respawn);
                }
                c.pending.more().deaths.push(d);
            }
            Inbound::SpawnPoint(p) => c.spawn_point = Some(p),
            Inbound::Teams(p) => {
                if let Some(t) = &mut c.teams
                    && !t.apply(&p)
                {
                    log::debug!("[{}] t{} team packet not applied", c.opts.name, c.tick);
                }
            }
            Inbound::Scoreboard(p) => {
                if let Some(s) = &mut c.scoreboard
                    && !s.apply(&p)
                {
                    log::debug!(
                        "[{}] t{} scoreboard packet not applied",
                        c.opts.name,
                        c.tick
                    );
                }
            }
            Inbound::Map(p) => {
                if let Some(m) = &mut c.maps {
                    // The maps in the hands are never dropped for room.
                    let v = c.opts.inventory;
                    let held = [c.inv.held(), c.inv.offhand()].map(|s| s?.map_id(v));
                    let more = c.pending.more();
                    match m.apply(&p, held, &mut more.maps) {
                        Some(a) => more.maps_evicted += usize::from(a.evicted.is_some()),
                        None => log::debug!("[{}] t{} map packet not parsed", c.opts.name, c.tick),
                    }
                }
            }
            Inbound::Damage(h) => {
                if h.entity_id == c.entity_id {
                    c.last_hurt = Some(c.tick + 1);
                    c.pending.more().hurt.push(h);
                }
            }
            Inbound::EffectApplied(e) => {
                if e.entity_id == c.entity_id {
                    effect_applied(c, sim, e);
                }
            }
            Inbound::Abilities(a) => {
                c.abilities = a;
                c.pose.flying = a.flying();
                sim.abilities(a);
            }
            Inbound::HeldSlot(s) => server_held_slot(c, s),
            Inbound::GameState { reason, value } => game_state(c, sim, reason, value),
            // Window confirms are answered by the inventory (exactly once).
            Inbound::Transaction { .. } => {}
            Inbound::OpenWindow(id) => c.open_window = id,
            Inbound::CloseWindow(_) => c.open_window = 0,
            Inbound::Velocity { entity_id, motion } => {
                if entity_id == c.entity_id && sane_motion([motion.x, motion.y, motion.z]) {
                    sim.velocity(motion, false);
                    knockback(c, motion, false);
                }
            }
            Inbound::ExplosionPush(motion) => {
                if sane_push(sim, motion) {
                    sim.velocity(motion, true);
                    knockback(c, motion, true);
                }
            }
            // 26.4 handleAddEntityMotion: `lerpMotion(getDeltaMovement().add(impulse))` (the
            // vehicle the player rides gets it in the sim's world packet hook).
            Inbound::AddVelocity { entity_id, impulse } => {
                if entity_id == c.entity_id && sane_push(sim, impulse) {
                    sim.velocity(impulse, true);
                    knockback(c, impulse, true);
                }
            }
            Inbound::MovementSpeed {
                entity_id,
                base,
                modifiers,
            } => {
                if entity_id == c.entity_id {
                    movement_speed(c, sim, base, &modifiers);
                }
            }
            Inbound::LegacyAttributes {
                entity_id,
                movement_speed: speed,
                attack_speed,
            } => {
                if entity_id == c.entity_id {
                    legacy_attributes(c, sim, speed, attack_speed);
                }
            }
            Inbound::LivingAttributes {
                entity_id,
                movement_speed: speed,
                attack_speed,
                max_health,
                armor,
            } => {
                if entity_id == c.entity_id {
                    legacy_attributes(c, sim, speed, attack_speed);
                    c.shown.max_health = max_health.unwrap_or(c.shown.max_health);
                    c.shown.armor = armor.unwrap_or(c.shown.armor);
                }
            }
            Inbound::Experience(x) => c.shown.experience = x,
            Inbound::EffectRemoved { entity_id, id } => {
                if entity_id == c.entity_id {
                    effect_removed(c, sim, id);
                }
            }
            Inbound::EntityStatus { entity_id, status } => {
                if entity_id == c.entity_id {
                    own_status(c, sim, status);
                } else {
                    sim.entity_event(entity_id, status);
                }
            }
            Inbound::ItemCooldown { key, ticks } => server_cooldown(c, key, ticks),
            Inbound::Attributes {
                entity_id,
                attributes,
            } => {
                if entity_id == c.entity_id {
                    modern_attributes(c, sim, &attributes);
                } else {
                    sim.entity_attributes(entity_id, &attributes);
                }
            }
            Inbound::Ping(id) => c.out.push(Outbound::Pong(id)),
            Inbound::ChunkBatchStart => sim.chunk_batch_start(c.now_nanos()),
            Inbound::ChunkBatchFinished(size) => {
                let per_tick = sim.chunk_batch_finished(size, c.now_nanos());
                c.out.push(Outbound::ChunkBatchReceived(per_tick));
            }
            Inbound::StartConfiguration => start_configuration(c, sim),
            // The pack manager answers per the client's policy and timing ([`crate::packs`]).
            Inbound::ResourcePackPush(offer) => c.pack_offer(*offer),
            Inbound::ResourcePackPop(id) => c.pack_pop(id),
            Inbound::CookieRequest(key) => {
                // The wire layer fills in a stored value.
                c.out.push(Outbound::CookieResponse { key, value: None });
            }
            Inbound::StoreCookie { .. } => {}
            // The session driver ends the session (or follows the transfer).
            Inbound::Transfer { .. } => {}
            Inbound::Rotate {
                yaw,
                pitch,
                relative_yaw,
                relative_pitch,
            } => rotate(c, (yaw, relative_yaw), (pitch, relative_pitch)),
            Inbound::FaceAt {
                from_eyes,
                target,
                entity,
            } => face_at(c, sim, from_eyes, target, entity),
            Inbound::TickingState { rate, frozen } => {
                // ClientPacketListener.handleTickingState (TickRateManager.setTickRate: at
                // least 1).
                c.tick_rate.rate = rate.max(1.0);
                c.tick_rate.frozen = frozen;
                c.clock_mode = super::tick::ClockMode::of(&c.tick_rate, &c.clocks);
                c.pending.more().tick_rate = true;
            }
            Inbound::TickingStep(steps) => {
                c.tick_rate.frozen_steps = steps;
                c.clock_mode = super::tick::ClockMode::of(&c.tick_rate, &c.clocks);
                c.pending.more().tick_rate = true;
            }
            Inbound::ShowDialog(d) => {
                log::debug!("[{}] t{} dialog \"{}\"", c.opts.name, c.tick, d.title);
                c.dialog = Some(d.clone());
                if c.dialogs_pending.len() < MAX_PENDING_DIALOGS {
                    c.dialogs_pending.push(crate::dialog::DialogEvent::Shown(d));
                }
            }
            Inbound::ClearDialog => {
                if c.dialog.take().is_some() && c.dialogs_pending.len() < MAX_PENDING_DIALOGS {
                    c.dialogs_pending.push(crate::dialog::DialogEvent::Cleared);
                }
            }
            Inbound::Disconnect(_) | Inbound::SetCompression(_) => {}
        }
    }
}
