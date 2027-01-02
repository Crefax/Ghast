//! A new client player or level: a join, a respawn and the way back to the configuration state.
//! The three differ on purpose, as vanilla's handlers do; what all of them share is
//! `Core::reset_player`.

use super::*;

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

/// `login` (`ClientPlayNetworkHandler.onGameJoin`): a new player in a new level.
pub(super) fn join_game(c: &mut Core, sim: &mut (impl Sim + ?Sized), j: crate::common::JoinGame) {
    c.entity_id = j.entity_id;
    // a new client player: not asleep
    c.screens.sleeping = None;
    c.update_rare();
    // LocalPlayer's main arm comes from the client option.
    sim.set_main_arm_left(c.opts.settings.main_hand == 0);
    c.game_mode = j.game_mode;
    c.respawn_screen = j.respawn_screen;
    // A join always creates a new client world (the world itself was cleared by
    // the world packet routing).
    c.dimension = j.dimension;
    c.joined = true;
    c.time.new_level();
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
    c.screens.dialog = None;
    c.health = Health::default();
    c.abilities = Abilities::default();
    // A new player with default attributes and a new interaction manager: hotbar slot
    // 0 on both sides.
    c.attack = AttackAttributes::default();
    c.shown = Shown {
        hardcore: j.hardcore,
        ..Shown::default()
    };
    c.screens.sign = None;
    c.reset_player("join game");
    // The loading screen: the first left click after it is held back.
    c.hands.after_screen = true;
    c.slot = HotbarSlot::default();
    open_terrain_screen(c);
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

/// `respawn`: a new player, in a new level when the dimension changes. `keep`: 1 the attributes,
/// 2 the entity data.
pub(super) fn respawn(
    c: &mut Core,
    sim: &mut (impl Sim + ?Sized),
    dimension: String,
    game_mode: GameMode,
    keep: u8,
) {
    // The loading screen (26.x: at every respawn; before it: in a new world) replaces
    // a sign editor, which sends its lines then, and a dialog.
    let loading = dimension != c.dimension || c.opts.caps.configuration_state;
    // (the death screen closes too)
    let after_screen = loading || c.dead;
    if loading {
        close_sign_screen(c, Some(crate::sign::SignCloseReason::Replaced));
        c.screens.dialog = None;
    }
    // a new client player: awake, unless the sim copies the sleep with the entity data
    // (`Sim::take_sleep` tells at its first tick)
    c.screens.sleeping = None;
    c.update_rare();
    // (a new client player; the server sends its experience after the respawn)
    c.shown.experience = Default::default();
    if dimension != c.dimension {
        c.dimension = dimension;
        // a new level: dry
        c.shown.weather = Default::default();
        open_terrain_screen(c);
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
            c.attack.drop_modifiers();
        } else {
            c.attack = AttackAttributes::default();
        }
    }
    let old = c.pose;
    c.reset_player("respawn");
    // The first left click after a screen is held back.
    c.hands.after_screen = after_screen;
    // 26.x with KEEP_ENTITY_DATA (a portal): the old look and motion, which the
    // server's teleport is then relative to.
    if keep & 2 != 0 {
        c.pose.yaw = old.yaw;
        c.pose.pitch = old.pitch;
        c.pose.motion = old.motion;
    }
    // The new inventory's slot; the server still has the old one and hears of it at
    // the next slot sync (the interaction manager outlives the player).
    c.slot.held = 0;
    c.slot.from_server = true;
    c.armed |= armed::SLOT;
    c.respawned_unplaced = true;
    // The new player's hunger (every version): a fresh `HungerManager` / `FoodData`,
    // food 20 and saturation 5 until the server's health update, as the sims have it.
    c.health.food = 20;
    c.health.saturation = 5.0;
    // Full health until the server's update (`afterSpawn` / `resetPos`: `setHealth(getMaxHealth())`),
    // except on 26.x with KEEP_ENTITY_DATA. 1.8 – 1.16.5: the maximum of the attributes above, and
    // the old absorption, copied with the entity data (oracle `respawn_*_low_health`). 26.x: the
    // attributes come after it, so 20, and no absorption. `dead` is already cleared, so no death /
    // life edge comes of it.
    if !c.opts.caps.respawn_resets_health {
        c.health.health = c.shown.max_health;
        c.pending.health_changed = true;
    } else if keep & 2 == 0 {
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

/// `start_configuration` (1.20.2+): the play state ends until the next join.
pub(super) fn start_configuration(c: &mut Core, sim: &mut (impl Sim + ?Sized)) {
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
    c.screens.dialog = None;
    // The play state is over: a sign editor's lines have nowhere to go.
    c.screens.sign = None;
    c.reset_player("reconfiguration");
    sim.drop_level();
}
