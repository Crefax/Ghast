//! Inbound packets applied to the core on arrival: `Engine::handle` (join, respawn, teleports,
//! chat, health, effects, abilities, slots, game state, attributes, statuses, configuration,
//! resource packs, rotation, dialogs) and the HUD's cold paths.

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
#[cold]
#[inline(never)]
/// The local game mode's abilities (`GameType.updatePlayerAbilities`, every version: on a join, a
/// respawn and a game mode change, before the server's own abilities packet): creative may fly,
/// builds instantly and is invulnerable; spectator may fly, is invulnerable and flies; survival
/// and adventure lose all four. The flying speeds stay.
fn game_mode_abilities(c: &mut Core, sim: &mut (impl Sim + ?Sized)) {
    let mut a = c.abilities;
    a.flags = match c.game_mode {
        GameMode::Creative => a.flags | 1 | 4 | 8,
        GameMode::Spectator => (a.flags & !8) | 1 | 2 | 4,
        _ => a.flags & !(1 | 2 | 4 | 8),
    };
    c.abilities = a;
    c.pose.flying = a.flying();
    sim.abilities(a);
}

fn knockback(c: &mut Core, motion: Vec3, explosion: bool) {
    let m = c.pending.more();
    if m.knockback.len() < MAX_PENDING_KNOCKBACK {
        m.knockback
            .push(crate::common::Knockback { motion, explosion });
    }
}

/// A new client scoreboard: no teams, objectives or scores.
#[cold]
#[inline(never)]
fn empty_scoreboard(c: &mut Core) {
    if let Some(t) = &mut c.teams {
        **t = crate::teams::Teams::default();
    }
    if let Some(s) = &mut c.scoreboard {
        **s = crate::scoreboard::Scoreboard::default();
    }
}

/// Our movement and attack speed attributes of a 1.8 – 1.16.5 entity properties packet.
fn legacy_attributes(
    c: &mut Core,
    sim: &mut (impl Sim + ?Sized),
    speed: Option<crate::common::LegacyAttribute>,
    attack_speed: Option<crate::common::LegacyAttribute>,
) {
    if let Some((base, modifiers)) = speed {
        movement_speed(c, sim, base, &modifiers);
    }
    if let Some((base, modifiers)) = attack_speed {
        let mut m = ghast_physics::attribute::Modifiers::NONE;
        for &(id, amount, op) in &modifiers {
            m.insert(id.as_u128(), amount, op as u8);
        }
        c.attack_speed = m.value(base);
        c.hands.attack_speed = c.attack_speed;
    }
}

/// [`sane_motion`] of the player's motion with a push added.
fn sane_push(sim: &(impl Sim + ?Sized), push: Vec3) -> bool {
    let v = sim.velocity_now();
    sane_motion([v.x + push.x, v.y + push.y, v.z + push.z])
}

/// [`sane_motion`] of the motion a teleport sets (26.x; an axis relative with bits 5 – 7).
fn sane_delta(sim: &(impl Sim + ?Sized), t: &crate::common::Teleport) -> bool {
    let v = sim.velocity_now();
    let axis = |bit: u32, now: f64, d: f64| {
        if t.relative & (1 << bit) != 0 {
            now + d
        } else {
            d
        }
    };
    sane_motion([
        axis(5, v.x, t.delta.x),
        axis(6, v.y, t.delta.y),
        axis(7, v.z, t.delta.z),
    ])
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

/// What a teleport most likely was ([`TeleportKind`]), from what the client knows before
/// applying it.
fn teleport_kind(c: &Core, sim: &(impl Sim + ?Sized), t: &crate::common::Teleport) -> TeleportKind {
    if c.respawned_unplaced {
        return TeleportKind::Respawn;
    }
    if !c.teleported_once {
        return TeleportKind::Spawn;
    }
    if sim.vehicle().is_some() {
        return TeleportKind::Dismount;
    }
    // x, y, z absolute and exactly a position we sent: where a movement check puts a player
    // back (the server's last accepted position is one the client sent, maybe several
    // packets ago under lag).
    let same = |p: Vec3| {
        t.x.to_bits() == p.x.to_bits()
            && t.y.to_bits() == p.y.to_bits()
            && t.z.to_bits() == p.z.to_bits()
    };
    // With the history on, the ring holds the positions sent before `c.sent.pos`.
    if t.relative & 0b111 == 0
        && (same(c.sent.pos)
            || (c.armed & super::armed::HISTORY != 0 && c.sent_ring.iter().any(|p| same(*p))))
    {
        return TeleportKind::Correction;
    }
    TeleportKind::Other
}

impl<S: Sim> Engine<S> {
    /// Applies one inbound packet (except disconnect and compression, which the connection
    /// handles).
    pub(crate) fn handle(&mut self, p: Inbound) {
        let c = &mut self.core;
        let sim = &mut self.sim;
        match p {
            Inbound::KeepAlive(id) => c.out.push(Outbound::KeepAlive(id)),
            Inbound::JoinGame(j) => {
                c.entity_id = j.entity_id;
                // a new client player: not asleep
                c.sleeping = None;
                c.update_rare();
                // LocalPlayer's main arm comes from the client option.
                sim.set_main_arm_left(c.opts.settings.main_hand == 0);
                c.game_mode = j.game_mode;
                c.respawn_screen = j.respawn_screen;
                // A join always creates a new client world (the world itself was cleared by
                // the world packet routing).
                c.dimension = j.dimension;
                c.joined = true;
                // A new client level has a new TickRateManager (the server sends its state
                // with the level info).
                c.tick_rate = crate::common::TickRate::default();
                c.clock_mode = super::tick::ClockMode::of(&c.tick_rate, &c.clocks);
                // A new client level has an empty scoreboard. On 26.x the scoreboard is the play
                // listener's: a reconfiguration empties it, another login does not.
                if !c.opts.caps.configuration_state {
                    empty_scoreboard(c);
                }
                // A new level has no map data (a respawn carries the maps over).
                if let Some(m) = &mut c.maps {
                    m.clear();
                    // The listed ids named maps of the old level.
                    c.pending.more().maps.clear();
                }
                c.pending.joined = true;
                // The level's loading screen replaces any dialog.
                c.dialog = None;
                c.health = Health::default();
                c.abilities = Abilities::default();
                // A new player with default attributes and a new interaction manager: hotbar slot
                // 0 on both sides.
                c.attack_speed = 4.0;
                c.attack_knockback = false;
                c.attack_bases = (4.0, false);
                c.shown = Shown {
                    hardcore: j.hardcore,
                    ..Shown::default()
                };
                c.sign = None;
                c.reset_player("join game");
                c.held_slot = 0;
                c.sent_slot = 0;
                c.slot_from_server = false;
                if c.opts.caps.terrain_screen_keep_alive && c.opts.terrain_screen_keep_alive {
                    c.terrain_screen = Some(0);
                }
                sim.reset_player();
                sim.spectator(c.game_mode == GameMode::Spectator);
                game_mode_abilities(c, sim);
                // ClientPlayNetworkHandler.onGameJoin: settings, then the brand (1.20.2+ sends
                // both in the configuration state instead).
                if !c.opts.caps.configuration_state {
                    c.out.push(Outbound::Settings(c.opts.settings.clone()));
                    if let Some(brand) = &c.opts.brand {
                        c.out.push(Outbound::Brand(brand.clone()));
                    }
                }
                log::info!(
                    "[{}] joined: entity {} {:?} dimension {}",
                    c.opts.name,
                    c.entity_id,
                    c.game_mode,
                    c.dimension
                );
            }
            Inbound::Respawn {
                dimension,
                game_mode,
                keep,
            } => {
                // The loading screen (26.x: at every respawn; before it: in a new world) replaces
                // a sign editor, which sends its lines then, and a dialog.
                if dimension != c.dimension || c.opts.caps.configuration_state {
                    close_sign_screen(c, Some(crate::sign::SignCloseReason::Replaced));
                    c.dialog = None;
                }
                // a new client player: not asleep
                c.sleeping = None;
                c.update_rare();
                // (a new client player; the server sends its experience after the respawn)
                c.shown.experience = Default::default();
                if dimension != c.dimension {
                    c.dimension = dimension;
                    // a new level: dry
                    c.shown.weather = Default::default();
                    // 1.8.9 onPlayerRespawn: a new world opens the terrain screen again.
                    if c.opts.caps.terrain_screen_keep_alive && c.opts.terrain_screen_keep_alive {
                        c.terrain_screen = Some(0);
                    }
                }
                c.game_mode = game_mode;
                c.pending.respawned = true;
                // The new client player's attack attributes: all of the old ones with
                // KEEP_ATTRIBUTE_MODIFIERS (1.16.5: `copyMetadata`), 26.x else their base values
                // (`assignBaseValues`), before 26.x the defaults.
                if keep & 1 == 0 {
                    if !c.opts.caps.respawn_keeps_attribute_bases {
                        c.shown.max_health_base = 20.0;
                    }
                    c.shown.max_health = c.shown.max_health_base;
                    c.shown.armor = 0.0;
                    if c.opts.caps.respawn_keeps_attribute_bases {
                        c.attack_speed = c.attack_bases.0.clamp(0.0, 1024.0);
                        c.attack_knockback = c.attack_bases.1;
                    } else {
                        c.attack_speed = 4.0;
                        c.attack_knockback = false;
                        c.attack_bases = (4.0, false);
                    }
                }
                let old = c.pose;
                c.reset_player("respawn");
                // 26.x with KEEP_ENTITY_DATA (a portal): the old look and motion, which the
                // server's teleport is then relative to.
                if keep & 2 != 0 {
                    c.pose.yaw = old.yaw;
                    c.pose.pitch = old.pitch;
                    c.pose.motion = old.motion;
                }
                // The new inventory's slot; the server still has the old one and hears of it at
                // the next slot sync (the interaction manager outlives the player).
                c.held_slot = 0;
                c.slot_from_server = true;
                c.armed |= armed::SLOT;
                c.respawned_unplaced = true;
                // The new player's hunger (every version): a fresh `HungerManager` / `FoodData`,
                // food 20 and saturation 5 until the server's health update, as the sims have it.
                c.health.food = 20;
                c.health.saturation = 5.0;
                // 26.x without KEEP_ENTITY_DATA: a new player at full health and no absorption
                // until the server's update; 1.8 – 1.16.5 copy the old data tracker (the old
                // health stays). `dead` is already cleared, so no death / life edge comes of it.
                if c.opts.caps.respawn_resets_health && keep & 2 == 0 {
                    c.health.health = 20.0;
                    c.health.absorption = 0.0;
                    c.pending.health_changed = true;
                }
                sim.respawn_player(keep);
                sim.spectator(c.game_mode == GameMode::Spectator);
                // A new client player: fresh abilities, then the game mode's.
                c.abilities = Abilities::default();
                game_mode_abilities(c, sim);
            }
            Inbound::Teleport(mut t) => {
                if t.delta != Vec3::default() && !sane_delta(sim, &t) {
                    // The position counts; the motion stays as it is (`setDeltaMovement` drops one
                    // that is not finite): relative axes with nothing added, not turned.
                    t.delta = Vec3::default();
                    t.relative = t.relative & !(1 << 8) | 0b1110_0000;
                }
                if c.teleported_once {
                    log::debug!(
                        "[{}] t{} teleport {:?} {:?} {:?} yaw {:?} pitch {:?} flags {}; we had sent \
                         {:?} {:?} {:?} yaw {:?} pitch {:?} ground {}",
                        c.opts.name,
                        c.tick,
                        t.x,
                        t.y,
                        t.z,
                        t.yaw,
                        t.pitch,
                        t.flags,
                        c.sent.pos.x,
                        c.sent.pos.y,
                        c.sent.pos.z,
                        c.sent.yaw,
                        c.sent.pitch,
                        c.sent.on_ground
                    );
                }
                let (sent_before, pose_before) = (c.sent, c.pose);
                let kind = teleport_kind(c, &*sim, &t);
                c.respawned_unplaced = false;
                sim.teleport(&mut c.pose, &t);
                sim.teleport_sequence(c.sequence);
                if c.pending.teleports.len() < MAX_PENDING_TELEPORTS {
                    c.pending.teleports.push(TeleportEvent {
                        teleport: t,
                        sent_before,
                        pose_before,
                        after: c.pose,
                        kind,
                    });
                }
                if c.opts.caps.teleport_confirm_pose {
                    // 26.3 handleMovePlayer: one accept_teleportation with the pose the player
                    // took (the server runs it through its movement checks), and
                    // `gameMode.stopDestroyBlock()`.
                    c.out.push(Outbound::TeleportConfirmPose {
                        id: t.teleport_id.unwrap_or(0),
                        pos: c.pose.pos,
                        yaw: c.pose.yaw,
                        pitch: c.pose.pitch,
                    });
                    c.hands.stop_destroy_block(&mut c.out);
                } else {
                    if let Some(id) = t.teleport_id {
                        c.out.push(Outbound::TeleportConfirm(id));
                    }
                    c.out.push(Outbound::Move(MovePacket::PositionLook {
                        horizontal_collision: false,
                        pos: c.pose.pos,
                        yaw: c.pose.yaw,
                        pitch: c.pose.pitch,
                        on_ground: false,
                    }));
                }
                // The server now has this pose; vanilla's lastReported* are not touched. The
                // history keeps the position sent before it.
                if c.armed & super::armed::HISTORY != 0 {
                    let before = c.sent.pos;
                    c.record_sent(before);
                }
                c.sent = Pose {
                    on_ground: false,
                    ..c.pose
                };
                if !c.teleported_once {
                    log::debug!(
                        "[{}] t{} spawn position {:.3} {:.3} {:.3}",
                        c.opts.name,
                        c.tick,
                        c.pose.pos.x,
                        c.pose.pos.y,
                        c.pose.pos.z
                    );
                }
                c.teleported_once = true;
                // 1.8.9: the first position closes the terrain screen.
                c.terrain_screen = None;
                c.pending.teleported = true;
            }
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
            Inbound::Health(h) => {
                let was_dead = c.dead;
                // The absorption comes from our entity data, not from update_health.
                c.health = Health {
                    absorption: c.health.absorption,
                    ..h
                };
                sim.food(h.food);
                // isAlive(): a dead player does not wait for its section (26.1 load gate).
                sim.player_alive(h.health > 0.0);
                c.pending.health_changed = true;
                if h.health <= 0.0 && !was_dead {
                    c.dead = true;
                    c.rare = true;
                    c.pending.died = true;
                    log::info!("[{}] t{} died", c.opts.name, c.tick);
                } else if h.health > 0.0 && was_dead {
                    // Alive again without a respawn (a plugin healed the player): isAlive() is
                    // the health, and the server ignores a respawn request now.
                    c.dead = false;
                    c.update_rare();
                    log::info!("[{}] t{} alive again", c.opts.name, c.tick);
                }
            }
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
                    c.effects.insert(e.id, e.amplifier);
                    sim.status_effects(&c.effects);
                    let a = crate::common::ActiveEffect {
                        id: e.id,
                        amplifier: e.amplifier,
                        duration: e.duration,
                        flags: e.flags,
                        received_tick: c.tick + 1,
                    };
                    match c.active_effects.iter_mut().find(|x| x.id == e.id) {
                        Some(x) => *x = a,
                        None => c.active_effects.push(a),
                    }
                    c.pending
                        .more()
                        .effects
                        .push(crate::common::EffectEvent::Applied(a));
                }
            }
            Inbound::Abilities(a) => {
                c.abilities = a;
                c.pose.flying = a.flying();
                sim.abilities(a);
            }
            Inbound::HeldSlot(s) => {
                if (0..9).contains(&s) {
                    // Only the inventory's selection changes; the controller's copy does not,
                    // so the next sync echoes it (as vanilla does).
                    if c.held_slot != s as u8
                        && c.opts.caps.use_stop == crate::version::UseStop::AtSelect
                    {
                        c.hands.stop_using();
                    }
                    c.held_slot = s as u8;
                    c.slot_from_server = true;
                    c.armed |= armed::SLOT;
                }
            }
            Inbound::GameState { reason, value } => match reason {
                // Weather (the 26.1 riptide reads the rain).
                1 | 2 | 7 => {
                    c.shown.weather.event(reason, value);
                    sim.weather(reason, value);
                }
                8 => c.shown.weather.event(reason, value),
                3 => {
                    c.game_mode = GameMode::from_wire(value as u8);
                    sim.spectator(c.game_mode == GameMode::Spectator);
                    game_mode_abilities(c, sim);
                    // 26.x ServerPlayer.setGameMode(SPECTATOR) calls stopUsingItem and the living
                    // flags clear the client's use: stopping at once stands in for that. 1.8.9 –
                    // 1.16.5 stop nothing (the use runs until release or finish).
                    if c.game_mode == GameMode::Spectator && c.opts.caps.spectator_switch_stops_use
                    {
                        c.hands.stop_using();
                    }
                    c.pending.game_mode_changed = true;
                }
                // 1.15+: "immediate respawn" gamerule (1 = no respawn screen).
                11 if c.opts.caps.immediate_respawn_rule => c.respawn_screen = value == 0.0,
                // 1.21.4+ LEVEL_CHUNKS_LOAD_START: the level's chunks are on their way.
                13 if c.opts.caps.player_loaded_gate => {
                    c.level_load_started = true;
                    sim.level_load_start();
                }
                _ => {}
            },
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
                    c.effects.remove(&id);
                    sim.status_effects(&c.effects);
                    c.active_effects.retain(|x| x.id != id);
                    c.pending
                        .more()
                        .effects
                        .push(crate::common::EffectEvent::Removed(id));
                }
            }
            Inbound::EntityStatus { entity_id, status } => {
                if entity_id != c.entity_id {
                    sim.entity_event(entity_id, status);
                }
                // 9: the server finished our item use (eating, drinking).
                if entity_id == c.entity_id && status == 9 {
                    // 26.x finishUsingItem: the used stack's use_cooldown (chorus fruit)
                    if c.opts.caps.item_cooldowns == crate::version::ItemCooldownRules::Groups {
                        finish_cooldown(c);
                    }
                    finish_food(c, sim);
                    finish_consumes(c);
                    c.hands.finish_using();
                }
                // LivingEntity.handleStatus: 2 hurt, 33 thorns, 36 drowning, 37 burning (1.9+),
                // 44 sweet berry bush (1.14+); 26.x sends damage events instead.
                if entity_id == c.entity_id && matches!(status, 2 | 33 | 36 | 37 | 44) {
                    c.last_hurt = Some(c.tick + 1);
                    c.pending
                        .more()
                        .hurt
                        .push(crate::common::Hurt::from_status(entity_id, status));
                }
            }
            Inbound::ItemCooldown { key, ticks } => server_cooldown(c, key, ticks),
            Inbound::Attributes {
                entity_id,
                attributes,
            } => {
                if entity_id == c.entity_id {
                    if let Some(a) = attributes.iter().find(|a| a.name == "attack_speed") {
                        c.attack_speed = modern_attribute_value(a);
                        c.hands.attack_speed = c.attack_speed;
                        c.attack_bases.0 = a.base;
                    }
                    // 26.x Player.attack: knockback = (float) attack_knockback / 2 (+ 0.5 for a
                    // sprint hit); the attribute's range is 0 … 5, so only a positive value
                    // counts.
                    if let Some(a) = attributes.iter().find(|a| a.name == "attack_knockback") {
                        c.attack_knockback = modern_attribute_value(a) as f32 / 2.0 > 0.0;
                        c.attack_bases.1 = a.base.clamp(0.0, 5.0) as f32 / 2.0 > 0.0;
                    }
                    if let Some(a) = attributes.iter().find(|a| a.name == "max_health") {
                        c.shown.max_health = modern_attribute_value(a) as f32;
                        c.shown.max_health_base = a.base.clamp(1.0, 1024.0) as f32;
                    }
                    if let Some(a) = attributes.iter().find(|a| a.name == "armor") {
                        c.shown.armor = modern_attribute_value(a) as f32;
                    }
                    sim.attributes(&attributes);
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
            Inbound::StartConfiguration => {
                // Vanilla drops the level and the player until the next join.
                c.joined = false;
                // clearClientLevel → Hud.onDisconnected.
                if let Some(h) = &mut c.hud {
                    let ev = &mut c.pending;
                    h.reset(|e| push_hud(ev, e));
                }
                // The next play listener has a scoreboard of its own (and a player list: the
                // entity tracker is made anew in `drop_level`).
                empty_scoreboard(c);
                c.dialog = None;
                // The play state is over: a sign editor's lines have nowhere to go.
                c.sign = None;
                c.reset_player("reconfiguration");
                sim.drop_level();
            }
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
            } => {
                // ClientPacketListener.handleRotatePlayer: set (or add), answer with a look.
                let yaw = if relative_yaw { c.pose.yaw + yaw } else { yaw };
                let pitch = if relative_pitch {
                    c.pose.pitch + pitch
                } else {
                    pitch
                };
                c.pose.yaw = yaw;
                c.pose.pitch = pitch.clamp(-90.0, 90.0);
                c.rotation.reset(c.pose.yaw, c.pose.pitch);
                c.out.push(Outbound::LookAnswer {
                    yaw: c.pose.yaw,
                    pitch: c.pose.pitch,
                });
                c.sent.yaw = c.pose.yaw;
                c.sent.pitch = c.pose.pitch;
            }
            Inbound::FaceAt {
                from_eyes,
                target,
                entity,
            } => {
                // ClientPacketListener.handleLookAt: the entity's anchor when the client knows
                // the entity, else the packet's point; then LocalPlayer.lookAt. No answer: the
                // next movement packet carries the turn (`sent` stays).
                let [tx, ty, tz] = entity
                    .and_then(|(id, eyes)| {
                        let e = sim.entities()?.get(id)?;
                        let [x, y, z] = e.drawn_position();
                        let lift = if eyes {
                            e.dimensions().map_or(0.0, |d| f64::from(d.eye_height))
                        } else {
                            0.0
                        };
                        Some([x, y + lift, z])
                    })
                    .unwrap_or(target);
                let mut from_y = c.pose.pos.y;
                if from_eyes {
                    from_y += pick_eye_height(sim, c.opts.caps, c.pose.sneaking);
                }
                let (yaw, pitch) = ghast_physics::rotation::look_at(
                    tx - c.pose.pos.x,
                    ty - from_y,
                    tz - c.pose.pos.z,
                    c.opts.caps.look_at_float_horizontal,
                );
                c.pose.yaw = yaw;
                c.pose.pitch = pitch;
                if c.head_yaw.is_some() {
                    c.head_yaw = Some(yaw);
                }
                c.rotation.reset(yaw, pitch);
            }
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
