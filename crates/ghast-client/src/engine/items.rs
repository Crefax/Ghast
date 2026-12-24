//! The client's own share of the player's item actions: the held stacks' facts, item uses in the
//! air and their stack changes, attacks' effect on the player and the held stack, finished uses
//! (food, containers), the attack cooldown's held-item check, item-use bookkeeping, attributes
//! and enchantment levels.

use super::*;

/// 26.x: the `attack_range` of the active item (`LivingEntity.getActiveItem`: the stack in
/// use, else the main hand; none for a spectator) as the player's reach (min, max, hitbox
/// margin; the creative pair in creative mode), for the crosshair of this tick's key handling.
/// The main hand is the hotbar slot selected when vanilla picks (before this tick's hotbar
/// keys: [`Core::pick_select_tick`]).
fn active_attack_range(c: &Core) -> Option<(f32, f32, f32)> {
    #[cfg(ghast_modern)]
    {
        if c.game_mode == GameMode::Spectator {
            return None;
        }
        let slot = if c.pick_select_tick == c.tick {
            c.pick_select_slot
        } else {
            c.inv.selected()
        };
        let s = match c.hands.use_item() {
            Some((true, _)) => c.inv.offhand(),
            _ => c.inv.hotbar(usize::from(slot)),
        }?;
        let r = ghast_inventory::modern::attack_range(c.inv.version(), s)?;
        let (min, max) = r.player_reach(c.game_mode == GameMode::Creative);
        Some((min, max, r.hitbox_margin))
    }
    #[cfg(not(ghast_modern))]
    {
        let _ = c;
        None
    }
}

/// How far the crosshair of the key handling can hit an entity: 26.x's `entity_interaction_range`
/// or the active item's longer `attack_range`; 3 before and without tracked entities (nothing to
/// hit). Only asked on ticks with a button down. And whether the active item has an attack
/// range, whose own ray then reads the pick's entities too ([`modern_crosshair`]).
pub(super) fn entity_reach(c: &Core, sim: &(impl Sim + ?Sized)) -> (f64, bool) {
    if c.opts.caps.item_model != crate::version::ItemModel::Components || sim.entities().is_none() {
        return (3.0, false);
    }
    let range = sim.entity_interaction_range();
    active_attack_range(c).map_or((range, false), |(_, max, _)| {
        (range.max(f64::from(max)), true)
    })
}

/// 26.x `LocalPlayer.raycastHitResult` after the normal pick `normal` of query `q` (computed
/// first, on every version): the active item's attack range picks first and wins unless it
/// misses. Returns the crosshair the key handling acts on and the crosshair itself: a right
/// click passes an entity the attack range picked beyond the entity interaction range
/// (`isWithinEntityInteractionRange`) to the item's use, as a miss. Out of line: only 26.x
/// ticks with a button down run it.
#[cold]
#[inline(never)]
pub(super) fn modern_crosshair(
    c: &Core,
    sim: &(impl Sim + ?Sized),
    q: &PickQuery<'_>,
    normal: Crosshair,
    right: bool,
) -> (Crosshair, Crosshair) {
    let Some(reach) = active_attack_range(c) else {
        return (normal, normal);
    };
    let Some(t) = sim.attack_range_crosshair(q, reach) else {
        return (normal, normal);
    };
    if right && !use_reaches(q.entities, sim, t, q.eyes) {
        return (Crosshair::Block(None), t);
    }
    (t, t)
}

/// The key handling's 26.x crosshair after the normal pick `normal`: [`modern_crosshair`]
/// when the attack range can pick (something in hand, an item in use, or a slot change this
/// tick: [`Core::pick_select_tick`]), else `normal`. In test builds it records the crosshair
/// itself in `test_hit` (when `record_hits` is set). Out of line: every version's plain tick
/// sees only one call site, on ticks with a button down, and no 26.x gate.
#[inline(never)]
pub(super) fn modern_attack_pick(
    c: &Core,
    sim: &(impl Sim + ?Sized),
    q: &PickQuery<'_>,
    normal: Crosshair,
    right: bool,
) -> Crosshair {
    if q.held.is_none() && !c.hands.using_item() && c.pick_select_tick != c.tick {
        return normal;
    }
    let (t, _hit) = modern_crosshair(c, sim, q, normal, right);
    #[cfg(test)]
    if c.record_hits {
        c.test_hit.set(Some(_hit));
    }
    t
}

/// [`modern_crosshair`] for a preview pick (no button state: the attack range's pick as is).
#[cold]
#[inline(never)]
pub(super) fn attack_range_crosshair(
    c: &Core,
    sim: &(impl Sim + ?Sized),
    q: &PickQuery<'_>,
    normal: Crosshair,
) -> Crosshair {
    modern_crosshair(c, sim, q, normal, false).0
}

/// 26.x `Player.isWithinEntityInteractionRange(entity, 0)` for an entity crosshair: the
/// distance from the eyes to the entity's box below the `entity_interaction_range`. A block
/// crosshair passes.
fn use_reaches(
    entities: &[ghast_physics::pick::PickEntity],
    sim: &(impl Sim + ?Sized),
    t: Crosshair,
    eyes: Vec3,
) -> bool {
    let Crosshair::Entity { index, .. } = t else {
        return true;
    };
    let Some(e) = entities.get(index) else {
        return true;
    };
    let b = &e.bb;
    let d = |lo: f64, hi: f64, p: f64| (lo - p).max(p - hi).max(0.0);
    let (dx, dy, dz) = (
        d(b.min_x, b.max_x, eyes.x),
        d(b.min_y, b.max_y, eyes.y),
        d(b.min_z, b.max_z, eyes.z),
    );
    let range = sim.entity_interaction_range();
    dx * dx + dy * dy + dz * dz < range * range
}

/// The held stack's dig / use facts.
pub(super) fn held_item<W: Sim + ?Sized>(
    inv: &ghast_inventory::Inventory,
    sim: &W,
) -> Option<hands::HeldItem> {
    let s = inv.held()?;
    let id = u16::try_from(s.id()).ok()?;
    let count = u8::try_from(s.count().clamp(0, 255)).unwrap_or(0);
    Some(sim.item_use_facts(s, false, sim.held_item(id, count, efficiency(s))))
}

/// Whether a use of each hand's stack puts it on (armor, elytra): only with the right button
/// down, out of the key handling's hot path.
#[inline(never)]
pub(super) fn use_equips(
    c: &Core,
    creative: bool,
    held: &mut Option<hands::HeldItem>,
    off_held: &mut Option<hands::HeldItem>,
) {
    let swings = c.opts.caps.use_equip_swings;
    let modern = c.opts.caps.item_cooldowns == crate::version::ItemCooldownRules::Groups;
    for (h, off) in [(held, false), (off_held, true)] {
        if let Some(h) = h.as_mut() {
            h.equips = c.inv.use_equips(off, creative);
            h.equip_swings = swings;
            // 26.x: the thrown items' `use` answers SUCCESS with a client swing
            if modern
                && let Some(s) = if off { c.inv.offhand() } else { c.inv.held() }
                && thrown_modern(c.inv.version(), s)
            {
                h.swing_on_use = true;
            }
        }
    }
}

/// `interactItem`'s equip on the client (see [`ghast_inventory::Inventory::equip_from_hand`]).
#[cold]
#[inline(never)]
pub(super) fn equip_from_hand(
    inv: &mut ghast_inventory::Inventory,
    off_hand: bool,
    creative: bool,
) {
    inv.equip_from_hand(off_hand, creative);
}

/// Moves the hands' item use steps into the behaviour's events.
#[cold]
#[inline(never)]
pub(super) fn take_use_events(c: &mut Core) {
    c.current.more().item_use.append(&mut c.hands.use_events);
}

/// The off-hand stack's facts (1.9+).
pub(super) fn off_held_item<W: Sim + ?Sized>(
    inv: &ghast_inventory::Inventory,
    sim: &W,
) -> Option<hands::HeldItem> {
    let s = inv.offhand()?;
    let id = u16::try_from(s.id()).ok()?;
    let count = u8::try_from(s.count().clamp(0, 255)).unwrap_or(0);
    Some(sim.item_use_facts(s, true, sim.held_item(id, count, 0)))
}

/// What an item use in the air the version's rules decided changes on the client (no packet;
/// the server's block and slot updates follow): the blocks it set and the hand's stack. A stack
/// it gave that does not fit is dropped: vanilla's drop swings the main hand right after the
/// `use_item` packet.
#[cold]
#[inline(never)]
pub(super) fn air_used(c: &mut Core, sim: &mut (impl Sim + ?Sized)) {
    let used = std::mem::take(&mut c.hands.air_used);
    // (in order: the main hand's, then the off hand's; a later drop swing goes after an
    // earlier one)
    let mut shift = 0;
    for (off_hand, k, a) in used {
        shift += air_used_one(c, sim, off_hand, k as usize + shift, a);
    }
}

/// The swing packet of an attack or a dig click: the main-hand swing, 26.3's `punch`.
#[inline]
pub(super) fn attack_swing(caps: &crate::version::Capabilities) -> Outbound {
    if caps.sends_punch {
        Outbound::Punch
    } else {
        Outbound::Swing
    }
}

/// One hand's [`air_used`]; returns the packets it inserted.
fn air_used_one(
    c: &mut Core,
    sim: &mut (impl Sim + ?Sized),
    off_hand: bool,
    k: usize,
    a: crate::sim::predict::AirUse,
) -> usize {
    use crate::sim::predict::HandChange;
    if let Some(blocks) = a.blocks.as_deref()
        && !blocks.is_empty()
    {
        sim.air_use_sent(blocks);
    }
    match a.hand {
        HandChange::Keep => {}
        HandChange::UseOne => {
            if off_hand {
                c.inv.consume_offhand(1);
            } else {
                c.inv.consume_held(1);
            }
        }
        HandChange::Empty => c.inv.set_hand(off_hand, None),
        HandChange::Replace(s) => c.inv.set_hand(off_hand, Some(s)),
        HandChange::Exchange {
            output,
            creative_keeps,
        } => {
            let creative = c.abilities.creative_mode();
            if c.inv
                .exchange_hand(off_hand, output, creative, creative_keeps)
            {
                if !c.opts.caps.sends_swing {
                    // 26.3: the hand animation only
                    return 0;
                }
                let at = (k + 1).min(c.out.len());
                c.out.insert(at, Outbound::Swing);
                return 1;
            }
        }
        HandChange::ExchangeLegacy { output } => {
            // (a stack that does not fit is dropped without a swing)
            let _ = c.inv.exchange_hand(off_hand, output, false, false);
        }
    }
    0
}

/// `PlayerEntity.attack` on the client for this tick's attacks, in order: a hit the client
/// counts as landed ([`Sim::attack_hurts`]) with knockback slows the player
/// ([`Sim::attack_slow`]). The knockback is the held item's enchantment level (up to 1.16.5;
/// on 26.x the synced `attack_knockback` attribute, see
/// [`Capabilities::attack_knockback_enchantment`]) plus one
/// for a sprint attack, which 1.9+ grants only at full strength (cooldown above 0.9).
#[cold]
#[inline(never)]
pub(super) fn attack_effects(c: &mut Core, sim: &mut (impl Sim + ?Sized)) {
    let knockback = attack_knockback(c);
    let attacks = std::mem::take(&mut c.hands.attacks);
    for &(id, ticks) in &attacks {
        if !attack_hurts(sim, id) {
            continue;
        }
        let sprint_bonus = sprint_bonus(c, ticks);
        sim.attack_slow(id, c.pose.yaw, knockback, sprint_bonus);
        // ItemStack.onEntityHit on a living target (another player on the client).
        let living = sim
            .entities()
            .and_then(|t| t.get(id))
            .is_some_and(ghast_entity::Entity::is_player);
        if living && c.game_mode != GameMode::Creative {
            hit_durability(c, id);
        }
    }
    // The list keeps its capacity for the next attacks.
    c.hands.attacks = attacks;
    c.hands.attacks.clear();
}

/// The knockback level the client's `PlayerEntity.attack` reads from the held stack (its
/// Knockback enchantment up to 1.16.5); on 26.x 1 while the server synced a positive
/// `attack_knockback` attribute, else 0.
pub(super) fn attack_knockback(c: &Core) -> i32 {
    if c.opts.caps.attack_knockback_enchantment {
        c.inv.held().map_or(0, |s| i32::from(knockback(s)))
    } else {
        // 26.x: the client's attack_knockback attribute (the enchantment is the server's).
        i32::from(c.attack_knockback)
    }
}

/// 26.x: whether the main-hand stack takes a left click over before any attack
/// ([`crate::hands::Hands::weapon_click`]) when the attack strength ticker reads `ticks`: its
/// `minimum_attack_charge` is not reached, or it is a `piercing_weapon` (the stab).
#[cold]
#[inline(never)]
pub(super) fn weapon_takes_click(c: &Core, ticks: u32) -> bool {
    #[cfg(ghast_modern)]
    if c.opts.caps.item_model == crate::version::ItemModel::Components
        && let Some(st) = c.inv.held()
    {
        use ghast_inventory::modern::{minimum_attack_charge, piercing_weapon};
        let v = c.inv.version();
        return hands::charge_missing(ticks, c.attack_speed, minimum_attack_charge(v, st))
            || piercing_weapon(v, st);
    }
    let _ = (c, ticks);
    false
}

/// Whether the client counts an attack on `id` as landed ([`Sim::attack_hurts`]; an unknown
/// entity does not).
pub(super) fn attack_hurts(sim: &(impl Sim + ?Sized), id: i32) -> bool {
    sim.entities()
        .and_then(|t| t.get(id))
        .is_some_and(|e| sim.attack_hurts(e))
}

/// Whether a sprint attack made `ticks` ticks after the last swing gets its sprint knockback:
/// always on 1.8, at an attack strength above 0.9 on 1.9+.
pub(super) fn sprint_bonus(c: &Core, ticks: u32) -> bool {
    !c.opts.caps.combat_1_9 || hands::attack_strength_at(ticks, c.attack_speed) > 0.9
}

/// 1.8 / 1.12 `Item.postHit` of the held stack after a hit on a living entity: a sword loses 1,
/// an axe, pickaxe or shovel 2 (1.12: a hoe 1) on the client. Unbreaking rolls a random number:
/// then the server's slot update brings the damage.
#[cold]
#[inline(never)]
fn hit_durability(c: &mut Core, target: i32) {
    use ghast_inventory::ItemKind as K;
    let v = c.inv.version();
    let Some(s) = c.inv.held() else {
        return;
    };
    if !matches!(
        v,
        ghast_inventory::Version::V1_8 | ghast_inventory::Version::V1_12
    ) || enchant_level(s, 34, "unbreaking") > 0
    {
        return;
    }
    let points = match s.kind(v) {
        K::Sword => 1,
        K::Axe | K::Pickaxe | K::Shovel => 2,
        K::Hoe if v == ghast_inventory::Version::V1_12 => 1,
        _ => return,
    };
    if !c.inv.damage_held(points) {
        return;
    }
    // A right click later in the same key handling sends the worn stack (1.8 block_place).
    let held = c.inv.held().cloned();
    let at = c.out.iter().position(|o| {
        matches!(o, Outbound::UseEntity { target: t, action: crate::common::EntityUse::Attack, .. } if *t == target)
    });
    if let Some(at) = at {
        for o in &mut c.out[at + 1..] {
            match o {
                Outbound::UseItem {
                    held: h,
                    off_hand: false,
                }
                | Outbound::Place {
                    held: h,
                    off_hand: false,
                    ..
                }
                | Outbound::PlaceInside {
                    held: h,
                    off_hand: false,
                    ..
                } => h.clone_from(&held),
                _ => {}
            }
        }
    }
}

/// Our finished use of a food (entity status 9): the client eats it itself, from either hand
/// (`HungerManager.add` in the item's finish, 1.8 – 1.16.5; 26.x `FoodData.eat` from the
/// stack's `food` component while the hand still holds the used item), before the server's
/// health update: the client's food and the sim's (a held sprint key starts the sprint in
/// that tick) rise at once.
#[cold]
#[inline(never)]
pub(super) fn finish_food(c: &mut Core, sim: &mut (impl Sim + ?Sized)) {
    let Some((off_hand, item)) = c.hands.use_item() else {
        return;
    };
    let points = match crate::sim::food_points(c.opts.caps.data, item) {
        Some(p) => Some(i32::from(p)),
        None => if off_hand {
            c.inv.offhand()
        } else {
            c.inv.held()
        }
        .filter(|s| u16::try_from(s.id()) == Ok(item))
        .and_then(|s| sim.food_nutrition(s)),
    };
    if let Some(p) = points {
        c.health.food = (c.health.food + p).clamp(0, 20);
        sim.eat(p);
    }
}

/// The client's own `onItemUseFinish` at the server's finish (1.8 – 1.16.5, not in creative
/// mode), on the used hand's stack before the server's `set_slot` (which can come a tick
/// later; a restarted use's 1.8 `block_place` carries the new stack): a food loses one item,
/// a potion, a milk bucket or a stew (1.16.5: also a honey bottle) becomes its container.
/// Not modelled: the second potion bottle a stack of several adds to the inventory.
pub(super) fn finish_consumes(c: &mut Core) {
    let Some((off_hand, item)) = c.hands.use_item() else {
        return;
    };
    let stack = if off_hand {
        c.inv.offhand()
    } else {
        c.inv.held()
    };
    if c.game_mode == GameMode::Creative
        || !stack.is_some_and(|s| u16::try_from(s.id()) == Ok(item))
    {
        return;
    }
    if let Some(container) = finish_container(c.opts.caps.data, item) {
        c.inv.finish_into(off_hand, container);
    } else if crate::sim::food_points(c.opts.caps.data, item).is_some() {
        if off_hand {
            c.inv.consume_offhand(1);
        } else {
            c.inv.consume_held(1);
        }
    }
}

/// The client's own stack changes of the key handling's clicks this tick (packets from
/// `first` on): item uses and releases, and an entity click's effect on its hand (or on the
/// look: [`hands::InteractEffect::Mount`], read from the tracker `ents`).
#[cold]
#[inline(never)]
pub(super) fn click_stack_effects(
    c: &mut Core,
    first: usize,
    entity: Option<hands::EntityHit>,
    ents: Option<&ghast_entity::Entities>,
) {
    predict_use_effects(c, first);
    let Some(e) = entity else { return };
    // Each hand whose interact packet went out (1.9+ tries the off hand after a main hand
    // that was not handled).
    let mut clicked = [false; 2];
    for o in &c.out[first..] {
        if let Outbound::UseEntity {
            target,
            action: crate::common::EntityUse::Interact,
            off_hand,
            ..
        } = o
            && *target == e.id
        {
            clicked[usize::from(*off_hand)] = true;
        }
    }
    for (k, off_hand) in [(0, false), (1, true)] {
        let fx = e.interact[k].1;
        if clicked[k] && fx == hands::InteractEffect::Mount {
            // putPlayerOnBack: the player takes the mount's yaw and pitch at once (the tick's
            // movement packet carries them), like a server look: the turn starts from there.
            if let Some(m) = ents.and_then(|t| t.get(e.id)) {
                let (yaw, pitch) = m.drawn_rotation();
                c.pose.yaw = yaw;
                c.pose.pitch = pitch;
                c.rotation.reset(yaw, pitch);
            }
        } else if clicked[k] && fx != hands::InteractEffect::None {
            interact_effect(c, off_hand, fx);
        }
    }
}

/// The client's own stack changes of this tick's item uses and releases (no packet; not in
/// creative mode): a thrown snowball, egg, bottle o' enchanting or splash / lingering potion
/// (1.8: also an ender pearl; 26.x: also ender pearls and wind charges) loses one item from its
/// hand, unless the stack cooled down (its use passed); a bow shot released after at least 3
/// ticks of drawing takes one point of damage (1.8; 1.12 and 1.16.5 damage it on the server
/// only). 1.12.2 / 1.16.5 ender pearls go through the version's air-use rules. Not modelled:
/// the arrow taken from the inventory, Unbreaking.
pub(super) fn predict_use_effects(c: &mut Core, first: usize) {
    // a cooling stack's use passed after its packet: nothing is thrown (the bits of this
    // tick's key handling, taken here: it wrote a packet for each)
    let cooled = std::mem::take(&mut c.hands.cooled);
    if c.game_mode == GameMode::Creative {
        return;
    }
    let data = c.opts.caps.data;
    let inv = c.inv.version();
    for k in first..c.out.len() {
        let Outbound::UseItem {
            held: Some(s),
            off_hand,
        } = &c.out[k]
        else {
            continue;
        };
        if (thrown(data, s) || thrown_modern(inv, s)) && cooled & (1 << u8::from(*off_hand)) == 0 {
            let off = *off_hand;
            if off {
                c.inv.consume_offhand(1);
            } else {
                c.inv.consume_held(1);
            }
        }
    }
    if let Some((false, item, ticks)) = c.hands.released_use()
        && ticks >= 3
        && bow_damaged_on_client(data, item)
    {
        c.inv.damage_held(1);
    }
}

/// The client-side answer per hand to a right click on the entity `id`
/// ([`crate::interact::outcome`]). Out of line: it runs only on a tick that clicks an entity,
/// and inlined it makes the plain tick slower.
#[cold]
#[inline(never)]
pub(super) fn entity_click(
    c: &Core,
    ents: &ghast_entity::Entities,
    id: i32,
) -> [(hands::Interact, hands::InteractEffect); 2] {
    let item = |s: Option<&ghast_inventory::Stack>| {
        s.and_then(|s| Some((u16::try_from(s.id()).ok()?, s.damage())))
    };
    let inv_v = c.opts.inventory;
    let named =
        |s: Option<&ghast_inventory::Stack>| s.is_some_and(|s| s.custom_name(inv_v).is_some());
    let mut out = crate::interact::outcome(
        ents,
        c.opts.caps.protocol,
        id,
        &c.opts.name,
        c.game_mode == GameMode::Spectator,
        c.pose.sneaking,
        c.game_mode == GameMode::Creative,
        [item(c.inv.held()), item(c.inv.offhand())],
        [named(c.inv.held()), named(c.inv.offhand())],
    );
    // 26.x: a stack change "into" an item for an empty hand is the entity handing over its own
    // item (the table names the oracle's stand-in item): the hand takes the entity's main hand
    // item as the tracker knows it.
    let hands = [c.inv.held().is_none(), c.inv.offhand().is_none()];
    for (o, empty) in out.iter_mut().zip(hands) {
        if empty && matches!(o.1, hands::InteractEffect::Into(_)) {
            // (Item ids fit in 16 bits; an id that does not is no item the hand could take.)
            o.1 = match ents.get(id).and_then(|e| e.equipment(0)) {
                Some(it) => match u16::try_from(it.id) {
                    Ok(item) => hands::InteractEffect::Receive {
                        item,
                        count: it.count.clamp(0, 255) as u8,
                    },
                    Err(_) => hands::InteractEffect::None,
                },
                None => hands::InteractEffect::None,
            };
        }
    }
    // 26.4 Player.interactOn: a hand whose stack cools down passes before the entity is asked.
    if c.opts.caps.entity_use_cooldown_gate && !c.cooldowns.is_empty() {
        let cooling = super::cooldowns::cooling_hands(c);
        for (o, cool) in out.iter_mut().zip(cooling) {
            if cool {
                *o = (hands::Interact::NotHandled, hands::InteractEffect::None);
            }
        }
    }
    out
}

/// An entity click's change of the clicking hand's stack (no packet).
#[cold]
#[inline(never)]
pub(super) fn interact_effect(c: &mut Core, off_hand: bool, fx: hands::InteractEffect) {
    use hands::InteractEffect as Fx;
    match fx {
        // Mount changes the look only (`click_stack_effects`).
        Fx::None | Fx::Mount => {}
        Fx::Take if off_hand => {
            c.inv.consume_offhand(1);
        }
        Fx::Take => {
            c.inv.consume_held(1);
        }
        Fx::Damage if !off_hand => {
            c.inv.damage_held(1);
        }
        Fx::Damage => {}
        Fx::IntoMilk => {
            if let Some(milk) = milk_bucket(c.opts.caps.data) {
                c.inv.finish_into(off_hand, milk);
            }
        }
        Fx::Into(item) => {
            c.inv.finish_into(off_hand, i32::from(item));
        }
        Fx::Receive { item, count } => {
            c.inv.set_hand(
                off_hand,
                Some(ghast_inventory::Stack::new(
                    i32::from(item),
                    i32::from(count),
                    0,
                )),
            );
        }
    }
}

/// The milk bucket's raw item id.
pub(super) fn milk_bucket(data: crate::version::DataSet) -> Option<i32> {
    #[cfg(any(feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
    use crate::version::DataSet;
    match data {
        #[cfg(feature = "v1_8")]
        DataSet::V1_8 => Some(335),
        #[cfg(feature = "v1_12_2")]
        DataSet::V1_12 => Some(335),
        #[cfg(feature = "v1_16_5")]
        DataSet::V1_16_5 => {
            ghast_data::v1_16_5::Item::from_name("milk_bucket").map(|i| i32::from(i.id()))
        }
        #[allow(unreachable_patterns)]
        _ => None,
    }
}

/// An item whose use throws it (and takes it from the stack on the client).
pub(super) fn thrown(data: crate::version::DataSet, s: &ghast_inventory::Stack) -> bool {
    #[cfg(any(feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
    use crate::version::DataSet;
    let Ok(id) = u16::try_from(s.id()) else {
        return false;
    };
    match data {
        #[cfg(feature = "v1_8")]
        DataSet::V1_8 => {
            matches!(id, 332 | 344 | 368 | 384) || (id == 373 && s.damage() & 0x4000 != 0)
        }
        #[cfg(feature = "v1_12_2")]
        DataSet::V1_12 => matches!(id, 332 | 344 | 384 | 438 | 441),
        #[cfg(feature = "v1_16_5")]
        DataSet::V1_16_5 => ghast_data::v1_16_5::Item::from_id(id).is_some_and(|i| {
            matches!(
                i.info().name,
                "snowball" | "egg" | "experience_bottle" | "splash_potion" | "lingering_potion"
            )
        }),
        #[allow(unreachable_patterns)]
        _ => {
            let _ = id;
            false
        }
    }
}

/// 26.x: the thrown items whose `use` takes one on the client (`itemStack.consume(1, player)`:
/// snowballs, eggs, ender pearls, bottles o' enchanting, splash / lingering potions, wind
/// charges, 26.4's ice balls); `false` on the legacy versions.
pub(super) fn thrown_modern(inv: ghast_inventory::Version, s: &ghast_inventory::Stack) -> bool {
    matches!(
        crate::cooldown::modern_item_name(inv, s.id()),
        Some(
            "snowball"
                | "egg"
                | "blue_egg"
                | "brown_egg"
                | "ender_pearl"
                | "experience_bottle"
                | "splash_potion"
                | "lingering_potion"
                | "wind_charge"
                | "ice_ball"
        )
    )
}

/// A bow whose release damages it on the client (1.8 `ItemStack.damage`).
pub(super) fn bow_damaged_on_client(data: crate::version::DataSet, item: u16) -> bool {
    #[cfg(feature = "v1_8")]
    use crate::version::DataSet;
    match data {
        #[cfg(feature = "v1_8")]
        DataSet::V1_8 => item == 261,
        #[allow(unreachable_patterns)]
        _ => {
            let _ = item;
            false
        }
    }
}

/// The container a finished drink or stew leaves (raw item id), per version.
pub(super) fn finish_container(data: crate::version::DataSet, item: u16) -> Option<i32> {
    #[cfg(any(feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
    use crate::version::DataSet;
    match data {
        #[cfg(feature = "v1_8")]
        DataSet::V1_8 => match item {
            373 => Some(374),
            335 => Some(325),
            282 => Some(281),
            _ => None,
        },
        #[cfg(feature = "v1_12_2")]
        DataSet::V1_12 => match item {
            373 => Some(374),
            335 => Some(325),
            282 | 413 | 436 => Some(281),
            _ => None,
        },
        #[cfg(feature = "v1_16_5")]
        DataSet::V1_16_5 => {
            use ghast_data::v1_16_5::Item;
            let to = match Item::from_id(item)?.info().name {
                "potion" | "honey_bottle" => "glass_bottle",
                "milk_bucket" => "bucket",
                "mushroom_stew" | "rabbit_stew" | "beetroot_soup" | "suspicious_stew" => "bowl",
                _ => return None,
            };
            Item::from_name(to).map(|i| i32::from(i.id()))
        }
        #[allow(unreachable_patterns)]
        _ => {
            let _ = item;
            None
        }
    }
}

/// 1.12 `PlayerEntity.tick`: when the held stack is not the last tick's item (1.12
/// `ItemStack.equals`: the same item, and for an item without durability the same damage
/// value), the attack cooldown resets after this tick's count (the next key handling reads
/// 0). Only a change of the raw (item, damage) pair is looked at further.
///
/// Every tick tests [`Inventory::hands_touched`](ghast_inventory::Inventory::hands_touched)
/// inline (nothing in the player's slots or the selection changed since the last check: the
/// held stack is the one it saw) and calls this only when it is set: it takes the flag on every
/// version (an `AtSelect` version only clears it).
#[cold]
#[inline(never)]
pub(super) fn cooldown_held_check(c: &mut Core) {
    c.inv.take_hands_touched();
    if c.opts.caps.cooldown_reset == crate::version::CooldownReset::AtSelect {
        return;
    }
    let now = c.inv.held().map_or((-1, 0), |s| (s.id(), s.damage()));
    if now != c.cooldown_held {
        cooldown_held_changed(c, now);
    }
}

#[cold]
#[inline(never)]
fn cooldown_held_changed(c: &mut Core, now: (i32, i16)) {
    let old = c.cooldown_held;
    c.cooldown_held = now;
    let same = old.0 == now.0
        && (c.opts.caps.cooldown_reset == crate::version::CooldownReset::Item
            || old.1 == now.1
            || c.inv
                .held()
                .is_some_and(|s| s.is_damageable(c.inv.version())));
    if !same {
        c.hands.cooldown_reset_pending = true;
    }
}

/// 1.9+ `ClientPlayerEntity.onTrackedDataSet(LIVING_FLAGS)`: the server says we use an item
/// (bit 1, bit 2 the off hand) while we do not: the stack in that hand is in use now; it says
/// we do not while we do: the use ends (no packet).
#[cold]
#[inline(never)]
pub(super) fn living_flags_use(c: &mut Core, flags: u8) {
    let active = flags & 1 != 0;
    if active && !c.hands.using_item() {
        let off_hand = flags & 2 != 0;
        let stack = if off_hand {
            c.inv.offhand()
        } else {
            c.inv.held()
        };
        if let Some(id) = stack.and_then(|s| u16::try_from(s.id()).ok()) {
            c.hands.server_start_using(off_hand, id);
        }
    } else if !active && c.hands.using_item() {
        c.hands.stop_using();
    }
}

/// The food level the hands' eat test reads (`canConsume`): 1.8 / 1.12 eat nothing while
/// invulnerable (creative), 1.16.5 eats anything then.
#[inline]
pub(super) fn use_food_level(c: &Core) -> i32 {
    use_food_level_of(&c.abilities, c.opts.caps.invulnerable_eating, c.health.food)
}

/// [`DigFactors::haste`] of an amplifier: its level (at most 255). Before 26.x a server's 255
/// arrives as −1, which speeds nothing up.
#[inline]
pub(super) fn haste_level(amplifier: i16) -> u8 {
    u8::try_from((amplifier + 1).clamp(0, 255)).unwrap_or(0)
}

/// [`DigFactors::haste`] of the active effects.
#[inline]
pub(super) fn dig_haste(c: &Core) -> u8 {
    if c.opts.caps.conduit_power_haste {
        return dig_haste_1_16(&c.effects);
    }
    c.effects.get(&3).map_or(0, |a| haste_level(*a))
}

/// 1.16.5 `StatusEffectUtil.hasHaste` / `getHasteAmplifier`: haste or conduit power (29), the
/// larger amplifier, at least 0 (a server's 255 arrives as −1).
#[inline(never)]
fn dig_haste_1_16(effects: &std::collections::BTreeMap<i32, i16>) -> u8 {
    [3, 29]
        .iter()
        .filter_map(|id| effects.get(id))
        .map(|a| haste_level((*a).max(0)))
        .max()
        .unwrap_or(0)
}

/// [`DigFactors::fatigue`] of an amplifier: its level (at most 255). Before 26.x a server's 255
/// arrives as −1, which vanilla's `switch` takes as the strongest fatigue (its default case).
#[inline]
pub(super) fn fatigue_level(amplifier: i16) -> u8 {
    if amplifier < 0 {
        u8::MAX
    } else {
        haste_level(amplifier)
    }
}

/// The player's mining speed modifiers now, with `in_water` from the caller (the eyes' block),
/// for the behaviour's actions. The buttons' tick builds its own copy: sharing this one there
/// cost instructions per tick.
pub(super) fn dig_factors(c: &Core, in_water: bool) -> DigFactors {
    DigFactors {
        on_ground: c.pose.on_ground,
        in_water,
        aqua_affinity: c.aqua_affinity,
        haste: dig_haste(c),
        fatigue: c.effects.get(&4).map_or(0, |a| fatigue_level(*a)),
    }
}

/// [`use_food_level`] from its parts.
#[inline]
pub(super) fn use_food_level_of(
    abilities: &crate::common::Abilities,
    eating: crate::version::InvulnerableEating,
    food: i32,
) -> i32 {
    if abilities.invulnerable() {
        match eating {
            crate::version::InvulnerableEating::Never => return -1,
            crate::version::InvulnerableEating::Always => return 0,
            crate::version::InvulnerableEating::Hunger => {}
        }
    }
    food
}

/// 1.8 `PlayerEntity.tick`, 1.12 `updateActiveHand`, 1.16.5 `tickActiveItemStack`: the item
/// use goes on while the used hand holds the stack it started with (the same slot, no server
/// write of it since) or, on 1.16.5, the same item; else it ends without a packet.
#[inline(never)]
pub(super) fn held_use_check(c: &mut Core) {
    let off_hand = c.hands.use_item().is_some_and(|(off, _)| off);
    let stack = if off_hand {
        c.inv.offhand()
    } else {
        c.inv.held()
    };
    let now = if c.opts.caps.use_stop == crate::version::UseStop::HeldItemChanged {
        let id = stack.map_or(0, |s| u16::try_from(s.id()).unwrap_or(u16::MAX));
        (c.hands.use_serial, 0, id)
    } else if off_hand {
        (c.hands.use_serial, 255, c.inv.offhand_writes())
    } else {
        (c.hands.use_serial, c.held_slot, c.inv.held_writes())
    };
    match c.use_mark {
        Some(m) if m.0 != now.0 => c.use_mark = Some(now),
        None => c.use_mark = Some(now),
        Some(m) if m != now => {
            c.hands.stop_using();
            c.use_mark = None;
        }
        Some(_) => {}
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

/// A 1.20.5+ attribute's value (`AttributeInstance.calculateValue`: additions, then
/// multiplied-base, then multiplied-total modifiers; clamped to the attack speed range).
pub(super) fn modern_attribute_value(a: &crate::common::AttributeUpdate) -> f64 {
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

/// Knockback enchantment level of a stack (see [`enchant_level`]).
pub(super) fn knockback(s: &ghast_inventory::Stack) -> u8 {
    enchant_level(s, 19, "knockback")
}

/// Efficiency level of a stack (see [`enchant_level`]).
pub(super) fn efficiency(s: &ghast_inventory::Stack) -> u8 {
    enchant_level(s, 32, "efficiency")
}

/// An enchantment level from the stack NBT: the 1.8 `ench` list with numeric ids (`id_1_8`,
/// negative: no such enchantment there), or the 1.13+ `Enchantments` list with names (`path`: the
/// vanilla name without its namespace). Parsed only when the stack has NBT.
pub(super) fn enchant_level(s: &ghast_inventory::Stack, id_1_8: i32, path: &str) -> u8 {
    use crate::sim::{is_vanilla_id, nbt_int};
    use ghast_protocol::nbt::Tag;
    let Some(root) = s.nbt().and_then(|n| n.parse().ok().flatten()) else {
        return 0;
    };
    let Some(c) = root.tag.as_compound() else {
        return 0;
    };
    for key in ["ench", "Enchantments"] {
        if let Some(Tag::List(l)) = c.get(key) {
            for e in l.items.iter().filter_map(Tag::as_compound) {
                let hit = match e.get("id") {
                    Some(Tag::String(n)) => is_vanilla_id(n, path),
                    Some(n) => id_1_8 >= 0 && nbt_int(Some(n)) == id_1_8,
                    None => false,
                };
                if hit {
                    return u8::try_from(nbt_int(e.get("lvl")).clamp(0, 255)).unwrap_or(0);
                }
            }
        }
    }
    0
}
