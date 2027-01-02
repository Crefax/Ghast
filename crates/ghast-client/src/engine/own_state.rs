//! What the server says about our own player: health, status effects, attributes, entity
//! statuses, game state (weather, game mode, respawn rule) and the held slot.

use super::*;

/// `update_health`: health and food, with the edges of dying and living again.
pub(super) fn health_update(c: &mut Core, sim: &mut (impl Sim + ?Sized), h: Health) {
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
        c.death_ticks = 0;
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

/// A status effect on us: a new one, or an old one applied again.
pub(super) fn effect_applied(
    c: &mut Core,
    sim: &mut (impl Sim + ?Sized),
    e: crate::common::StatusEffect,
) {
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

/// One of our status effects ended.
pub(super) fn effect_removed(c: &mut Core, sim: &mut (impl Sim + ?Sized), id: i32) {
    c.effects.remove(&id);
    sim.status_effects(&c.effects);
    c.active_effects.retain(|x| x.id != id);
    c.pending
        .more()
        .effects
        .push(crate::common::EffectEvent::Removed(id));
}

/// Our movement and attack speed attributes of a 1.8 – 1.16.5 entity properties packet.
pub(super) fn legacy_attributes(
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
        c.attack.speed = m.value(base);
        c.hands.attack_speed = c.attack.speed;
    }
}

/// Our movement speed attribute from the server (the sim replaces its modifiers with it).
pub(super) fn movement_speed(
    c: &Core,
    sim: &mut (impl Sim + ?Sized),
    base: f64,
    modifiers: &[(uuid::Uuid, f64, i8)],
) {
    log::debug!(
        "[{}] t{} movement speed base {base:?} modifiers {modifiers:?}",
        c.opts.name,
        c.tick
    );
    let mods: Vec<(u128, f64, u8)> = modifiers
        .iter()
        .map(|&(id, amount, op)| (id.as_u128(), amount, op as u8))
        .collect();
    sim.movement_speed(base, &mods);
}

/// Our 1.20.5+ attributes: the attack's, the shown ones, then the movement's (the sim's).
pub(super) fn modern_attributes(
    c: &mut Core,
    sim: &mut (impl Sim + ?Sized),
    attributes: &[crate::common::AttributeUpdate],
) {
    if let Some(a) = attributes.iter().find(|a| a.name == "attack_speed") {
        c.attack.speed = modern_attribute_value(a);
        c.hands.attack_speed = c.attack.speed;
        c.attack.bases.0 = a.base;
    }
    // 26.x Player.attack: knockback = (float) attack_knockback / 2 (+ 0.5 for a
    // sprint hit); the attribute's range is 0 … 5, so only a positive value
    // counts.
    if let Some(a) = attributes.iter().find(|a| a.name == "attack_knockback") {
        c.attack.knockback = modern_attribute_value(a) as f32 / 2.0 > 0.0;
        c.attack.bases.1 = a.base.clamp(0.0, 5.0) as f32 / 2.0 > 0.0;
    }
    if let Some(a) = attributes.iter().find(|a| a.name == "max_health") {
        c.shown.max_health = modern_attribute_value(a) as f32;
        c.shown.max_health_base = a.base.clamp(1.0, 1024.0) as f32;
    }
    if let Some(a) = attributes.iter().find(|a| a.name == "armor") {
        c.shown.armor = modern_attribute_value(a) as f32;
    }
    sim.attributes(attributes);
}

/// A 1.20.5+ attribute's value (`AttributeInstance.calculateValue`: additions, then
/// multiplied-base, then multiplied-total modifiers; clamped to the attack speed range).
fn modern_attribute_value(a: &crate::common::AttributeUpdate) -> f64 {
    let ops = |op: i8| a.modifiers.iter().filter(move |m| m.2 == op).map(|m| m.1);
    let d = a.base + ops(0).sum::<f64>();
    let mut e = d;
    for v in ops(1) {
        e += d * v;
    }
    for v in ops(2) {
        e *= 1.0 + v;
    }
    e.clamp(0.0, 1024.0)
}

/// An entity status of ours.
pub(super) fn own_status(c: &mut Core, sim: &mut (impl Sim + ?Sized), status: i8) {
    // 9: the server finished our item use (eating, drinking).
    if status == 9 {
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
    if matches!(status, 2 | 33 | 36 | 37 | 44) {
        c.last_hurt = Some(c.tick + 1);
        c.pending
            .more()
            .hurt
            .push(crate::common::Hurt::from_status(c.entity_id, status));
    }
}

/// `game_event`: weather, game mode, the End's exit portal, the respawn rule and the start of a
/// level's chunks.
pub(super) fn game_state(c: &mut Core, sim: &mut (impl Sim + ?Sized), reason: u8, value: f32) {
    match reason {
        // Weather (the 26.1 riptide reads the rain).
        1 | 2 | 7 => {
            c.shown.weather.event(reason, value);
            sim.weather(reason, value);
        }
        8 => c.shown.weather.event(reason, value),
        3 => {
            let was = c.game_mode;
            c.game_mode = GameMode::from_wire(value as u8);
            if c.opts.caps.spectator_switch_stops_fall
                && c.game_mode == GameMode::Spectator
                && was != GameMode::Spectator
            {
                sim.velocity(
                    Vec3 {
                        y: 0.0,
                        ..sim.velocity_now()
                    },
                    false,
                );
            }
            sim.spectator(c.game_mode == GameMode::Spectator);
            game_mode_abilities(c, sim);
            // (No version: 26.x ServerPlayer.setGameMode(SPECTATOR) calls stopUsingItem, and the
            // living flags it sends end the use; before 26.x it runs until release or finish.)
            if c.game_mode == GameMode::Spectator && c.opts.caps.spectator_switch_stops_use {
                c.hands.stop_using();
            }
            c.pending.game_mode_changed = true;
        }
        // "Game won", the End's exit portal: the server took the player out of every world, ignores
        // its moves and puts it back only on a respawn command. 1.12.2 and 1.16.5 send that at once
        // for a player who has seen the credits (value 0); else the credits screen sends it when it
        // ends or on Escape, pressed at once here.
        4 => {
            log::info!("[{}] t{} left the End: respawning", c.opts.name, c.tick);
            c.out.push(Outbound::Respawn);
        }
        // 1.15+: "immediate respawn" gamerule (1 = no respawn screen).
        11 if c.opts.caps.immediate_respawn_rule => c.respawn_screen = value == 0.0,
        // 1.21.4+ LEVEL_CHUNKS_LOAD_START: the level's chunks are on their way.
        13 if c.opts.caps.player_loaded_gate => {
            c.level.started = true;
            sim.level_load_start();
        }
        _ => {}
    }
}

/// `set_camera` (`MinecraftClient.setCameraEntity`): a spectator looks through an entity, or through
/// its own eyes again. An entity the client does not know changes nothing; without entity tracking
/// every one counts as known.
#[cold]
#[inline(never)]
pub(super) fn set_camera(c: &mut Core, sim: &(impl Sim + ?Sized), id: i32) {
    if id == c.entity_id {
        c.camera = None;
    } else if sim.entities().is_none_or(|t| t.get(id).is_some()) {
        c.camera = Some(id);
    }
    c.update_rare();
}

/// The local game mode's abilities (`GameType.updatePlayerAbilities`, every version: on a join, a
/// respawn and a game mode change, before the server's own abilities packet): creative may fly,
/// builds instantly and is invulnerable; spectator may fly, is invulnerable and flies; survival
/// and adventure lose all four. The flying speeds stay.
#[cold]
#[inline(never)]
pub(super) fn game_mode_abilities(c: &mut Core, sim: &mut (impl Sim + ?Sized)) {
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

/// Our attack attributes as the server synced them; the default is a new player's.
#[derive(Debug)]
pub(super) struct AttackAttributes {
    /// 1.9+: `attack_speed` (the attack strength; the hands keep a copy).
    pub(super) speed: f64,
    /// 26.x: `attack_knockback` is above 0 (an attack that lands then slows the player without a
    /// sprint; vanilla servers never sync it).
    pub(super) knockback: bool,
    /// The base values of `speed` and `knockback` as last synced: a 26.x respawn without
    /// `KEEP_ATTRIBUTE_MODIFIERS` keeps only these
    /// ([`Capabilities::respawn_keeps_attribute_bases`]).
    pub(super) bases: (f64, bool),
}

impl Default for AttackAttributes {
    fn default() -> Self {
        AttackAttributes {
            speed: 4.0,
            knockback: false,
            bases: (4.0, false),
        }
    }
}

impl AttackAttributes {
    /// `assignBaseValues`: the modifiers go, the base values stay.
    pub(super) fn drop_modifiers(&mut self) {
        self.speed = self.bases.0.clamp(0.0, 1024.0);
        self.knockback = self.bases.1;
    }
}

/// The selected hotbar slot.
#[derive(Debug, Default)]
pub(super) struct HotbarSlot {
    /// The slot selected on the client.
    pub(super) held: u8,
    /// The slot the server was told last.
    pub(super) sent: u8,
    /// The server set the held slot since the last slot sync (its echo is due).
    pub(super) from_server: bool,
}

impl HotbarSlot {
    /// Whether the next slot sync has something to do.
    #[inline]
    pub(super) fn sync_due(&self) -> bool {
        self.held != self.sent || self.from_server
    }

    /// The slot sync (`syncSelectedSlot`): the packet that tells the server the held slot, when
    /// it has another one.
    #[inline]
    pub(super) fn sync(&mut self) -> Option<Outbound> {
        self.from_server = false;
        if self.held == self.sent {
            return None;
        }
        self.sent = self.held;
        Some(Outbound::HeldSlot(i16::from(self.held)))
    }
}

/// `held_item_slot`: the server selects a hotbar slot.
pub(super) fn server_held_slot(c: &mut Core, s: i8) {
    if (0..9).contains(&s) {
        // Only the inventory's selection changes; the controller's copy does not,
        // so the next sync echoes it (as vanilla does).
        if c.slot.held != s as u8 && c.opts.caps.use_stop == crate::version::UseStop::AtSelect {
            c.hands.stop_using();
        }
        c.slot.held = s as u8;
        c.slot.from_server = true;
        c.armed |= armed::SLOT;
    }
}
