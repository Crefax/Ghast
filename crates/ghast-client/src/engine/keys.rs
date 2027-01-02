//! The key handling of the tick (`MinecraftClient.tick`'s key processing): the crosshair pick,
//! then the hands with the buttons and the queued presses, then what the clicks change on the
//! client. A screen, sleep and death take the buttons first (`screens.rs`); a use or a dig in
//! progress goes on behind them.

use super::*;

/// The key handling: whether the buttons reach the world, the pick if one does, the hands.
///
/// The hands' I/O is built here and not in a step of its own, and the pick's result stays in the
/// two locals (no tuple with an `else` of `None`s, [`clicked`] borrows it): handed on by value it
/// was copied on every plain tick, 50 to 70 instructions with all three steps apart.
#[inline(always)]
pub(super) fn keys<S: Sim>(c: &mut Core, sim: &mut S) {
    // The screen as the inventory models it (vanilla: a window the client has no screen for
    // opens none; a window the client closed is gone at once).
    // `taken`: the screen or the death screen takes the buttons. A sign editor, a dialog, sleep or
    // death ([`Core::rare`]) takes one cold branch; otherwise only a window counts and the eyes are
    // the awake ones.
    let (gui, taken, eye) = if c.rare {
        rare_keys(c, sim)
    } else {
        let gui = c.inv.gui_open();
        (
            gui,
            gui,
            awake_eye_height(sim, c.opts.caps, c.pose.sneaking),
        )
    };
    // Vanilla handles no keys while a screen is open, so a use or a dig goes on behind it. The
    // player's own inventory is the exception (`passEvents` up to 1.16.5; from 26.1 on the key that
    // opens it is handled in the same go as the buttons it releases): it ends both at once.
    let behind_screen = taken && !own_inventory_only(c);
    // Queued presses (`TickContext::press`, [`queued_presses`]).
    let clicks = if c.clicks != 0 {
        queued_presses(c, taken)
    } else {
        0
    };
    // 26.1: the riptide strength of the held tridents, while it can matter.
    if sim.modern_inputs() && ((c.buttons.right && !gui) || c.hands.using_item()) {
        sim.held_use_inputs(&mut c.inv);
    }
    let eyes = Vec3::new(c.pose.pos.x, c.pose.pos.y + eye, c.pose.pos.z);
    // The death screen takes the input too, until the respawn.
    let (left, right) = (c.buttons.left && !taken, c.buttons.right && !taken);
    let pressed = left || right || clicks != 0;
    // GameRenderer.updateTargetedEntity before the key handling: one oracle-proven pick for the
    // block and the entity. With both buttons up the hands never read it (no click, and the dig
    // is reset whatever the target), so it is only computed when a button is down — here, at the
    // vanilla pick point, from this state.
    let (mut target, mut entity) = (None, None);
    if pressed {
        (target, entity) = crosshair_pick(c, sim, eyes, right);
    }
    let first = c.out.len();
    let blocks = |x: i32, y: i32, z: i32| sim.block_query(x, y, z);
    let blocked = |p: ghast_protocol::BlockPos, f: crate::common::Face, id: u16| {
        sim.place_suppressed(p, f, id)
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
    // Nothing here reads it: a predicted placement takes its item in `sent_predictions`, any other
    // one waits for the server's set_slot.
    let mut placed = false;
    // right clicks: the version's oracle-proven rules (`Sim::place_rules`, `Sim::air_use`), built
    // only on a tick with the right button (no work on the plain tick)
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
        busy: pressed && sim.hands_busy(),
        creative,
        creative_dig: creative && c.opts.caps.creative_instant_dig,
        place_blocked: &blocked,
        may_dig: &|p, check| may_dig(sim, &c.inv, c.game_mode, p, check),
        rules,
    };
    if behind_screen {
        c.hands.screen_tick(&mut io);
    } else {
        c.hands.tick(left, right, clicks, &mut io);
        if taken {
            c.hands.after_screen = true;
        }
    }
    clicked(c, sim, first, right, &entity);
}

/// With the buttons taken: whether it is the player's own inventory alone that takes them.
#[cold]
#[inline(never)]
fn own_inventory_only(c: &Core) -> bool {
    c.inv.inventory_open() && !c.dead && !c.screens.takes_buttons()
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

/// The block and the entity under the crosshair, for a tick with a button down (`right`: the
/// entity is asked for the click on it too).
#[inline(always)]
fn crosshair_pick<S: Sim>(
    c: &mut Core,
    sim: &S,
    eyes: Vec3,
    right: bool,
) -> (Option<BlockHit>, Option<hands::EntityHit>) {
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
    if c.test.record_hits {
        c.test.hit.set(Some(crosshair));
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
}

/// What this tick's clicks (their packets start at `first`) change on the client at once.
#[inline(always)]
fn clicked<S: Sim>(
    c: &mut Core,
    sim: &mut S,
    first: usize,
    right: bool,
    entity: &Option<hands::EntityHit>,
) {
    // the cooldowns this tick's item uses start (from the stacks before the uses)
    if c.hands.used_ok != 0 {
        let used = std::mem::take(&mut c.hands.used_ok);
        if c.opts.caps.item_cooldowns != crate::version::ItemCooldownRules::None {
            use_cooldowns(c, used);
        }
    }
    // interactItem: the item's use put the stack on (the server's slot updates follow).
    if right && let Some(off_hand) = c.hands.equipped.take() {
        equip_from_hand(&mut c.inv, off_hand, c.game_mode == GameMode::Creative);
    }
    // The client's own stack changes of this tick's clicks (a use, a release, an entity click:
    // each one wrote a packet, so idle ticks skip it all).
    if c.out.len() != first {
        click_stack_effects(c, first, *entity, sim.entities());
        // this tick's item uses in the air that the version's rules decided (each wrote its
        // packet): their blocks and the hands' stacks on the client
        if !c.hands.air_used.is_empty() {
            air_used(c, sim);
        }
    }
}
