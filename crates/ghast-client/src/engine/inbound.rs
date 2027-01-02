//! Inbound packets applied to the core on arrival: `Engine::handle`, with the chat, scoreboard,
//! maps and the HUD's cold paths. A new client player or level: `join.rs`; the server moves or
//! turns the player: `teleport.rs`; health, effects, attributes, statuses, game state and held
//! slot: `own_state.rs`; the sign editor and sleep: `screens.rs`.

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

/// A chat message for the behaviour (and the HUD).
fn chat_message(c: &mut Core, m: ChatMessage) {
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
            let t = c.tabs.answer(r, c.tick);
            let m = c.pending.more();
            if m.tabs.len() < MAX_PENDING_TABS {
                m.tabs.push(t);
            }
        }
        _ => {}
    }
}

/// A scoreboard team packet.
fn teams_packet(c: &mut Core, p: &crate::teams::TeamsPacket) {
    if let Some(t) = &mut c.teams
        && !t.apply(p)
    {
        log::debug!("[{}] t{} team packet not applied", c.opts.name, c.tick);
    }
}

/// A scoreboard objective, score or display slot packet.
fn scoreboard_packet(c: &mut Core, p: &crate::scoreboard::ScoreboardPacket) {
    if let Some(s) = &mut c.scoreboard
        && !s.apply(p)
    {
        log::debug!(
            "[{}] t{} scoreboard packet not applied",
            c.opts.name,
            c.tick
        );
    }
}

/// A map item's data.
fn map_packet(c: &mut Core, p: &crate::maps::MapPacket) {
    if let Some(m) = &mut c.maps {
        // The maps in the hands are never dropped for room.
        let v = c.opts.inventory;
        let held = [c.inv.held(), c.inv.offhand()].map(|s| s?.map_id(v));
        let more = c.pending.more();
        match m.apply(p, held, &mut more.maps) {
            Some(a) => more.maps_evicted += usize::from(a.evicted.is_some()),
            None => log::debug!("[{}] t{} map packet not parsed", c.opts.name, c.tick),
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
            Inbound::Chat(m) => chat_message(c, m),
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
            // onEntityAnimation swings the arm of the entity; our own player's `swingHand` tells
            // the server, as for any other swing (the server sends ours when only its side of an
            // interaction swings; it does not answer the packet with another animation).
            Inbound::ArmSwing {
                entity_id,
                off_hand,
            } if entity_id == c.entity_id && c.joined => {
                if !off_hand {
                    c.out.push(Outbound::Swing);
                } else if c.opts.caps.combat_1_9 {
                    c.out.push(Outbound::SwingOffHand);
                }
            }
            Inbound::UseBed { .. } | Inbound::WakeUp(_) | Inbound::ArmSwing { .. } => {}
            Inbound::SetCamera(id) => set_camera(c, &*sim, id),
            Inbound::Time(t) => c.time.update(&t, sim.day_clock()),
            Inbound::Health(h) => health_update(c, sim, h),
            Inbound::Death(d) => {
                if d.entity_id == c.entity_id && !c.respawn_screen {
                    // 1.16 immediate respawn: the client respawns without a death screen.
                    c.out.push(Outbound::Respawn);
                }
                c.pending.more().deaths.push(d);
            }
            Inbound::SpawnPoint(p) => c.spawn_point = Some(p),
            Inbound::Teams(p) => teams_packet(c, &p),
            Inbound::Scoreboard(p) => scoreboard_packet(c, &p),
            Inbound::Map(p) => map_packet(c, &p),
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
                let a = crate::sim::sane_abilities(a);
                c.abilities = a;
                c.pose.flying = a.flying();
                sim.abilities(a);
            }
            Inbound::HeldSlot(s) => server_held_slot(c, s),
            Inbound::GameState { reason, value } => game_state(c, sim, reason, value),
            // Window confirms are answered by the inventory (exactly once).
            Inbound::Transaction { .. } => {}
            Inbound::OpenWindow(id) => {
                c.open_window = id;
                server_changed_screen(c);
            }
            Inbound::CloseWindow(_) => {
                c.open_window = 0;
                server_changed_screen(c);
            }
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
                c.time.set_rate(rate, frozen);
                c.pending.more().tick_rate = true;
            }
            Inbound::TickingStep(steps) => {
                c.time.set_steps(steps);
                c.pending.more().tick_rate = true;
            }
            Inbound::ShowDialog(d) => {
                log::debug!("[{}] t{} dialog \"{}\"", c.opts.name, c.tick, d.title);
                c.screens.show_dialog(d);
                c.update_rare();
            }
            Inbound::ClearDialog => {
                c.screens.clear_dialog();
                c.update_rare();
            }
            Inbound::Disconnect(_) | Inbound::SetCompression(_) => {}
        }
    }
}
