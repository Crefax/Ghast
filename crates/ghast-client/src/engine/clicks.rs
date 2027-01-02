//! What the version says to a click: the rules a right click asks for ([`ClickRules`]), whether
//! the player may dig a block, and the tick's dig and placement packets handed to the sim, which
//! predicts their blocks ([`sent_predictions`]).

use super::*;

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
            off_hand,
            off_stack: inv.offhand(),
            sneaking: self.sneaking,
            any_item: inv.held().is_some() || inv.offhand().is_some(),
            game_mode: self.game_mode,
            yaw: self.yaw,
            food: self.food,
        };
        let rules = self.sim.place_rules(&q);
        if !self.cooling[usize::from(off_hand)]
            || rules.block_packet == Some(false)
            || rules.by_block
        {
            return rules;
        }
        // 26.x asks the block with the cooling stack; it passed.
        if rules.block_passes {
            return crate::sim::predict::PlaceRules {
                block_packet: Some(true),
                used: Some(false),
                block_passes: true,
                ..crate::sim::predict::PlaceRules::default()
            };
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

/// Hands the tick's dig and block-item placement packets to the sim in packet order
/// ([`Sim::dig_sent`], [`Sim::place_sent`]): whether each dig broke its block on the client,
/// each packet's 1.19+ prediction sequence (counted from the wire's last sequence the way the
/// wire will number this tick's predicting packets: dig start / finish, place, use item) and
/// the player's position before the tick's movement.
#[cold]
#[inline(never)]
pub(super) fn sent_predictions<S: Sim>(c: &mut Core, sim: &mut S) {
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
