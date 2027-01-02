//! The input and answer types of the legacy right-click-on-block rules
//! (`v1_8::place`, `v1_12::place`).

/// The game mode of the clicking player.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Mode {
    /// Survival.
    Survival,
    /// Creative (the stack's count and damage are restored after the use).
    Creative,
    /// Adventure (no world changes without `CanPlaceOn`).
    Adventure,
    /// Spectator (the packet only).
    Spectator,
}

#[cfg(any(feature = "v1_12", feature = "v1_16_5"))]
/// What a click's rules read besides the click itself (`v1_12::place::right_click_with`,
/// `v1_16_5::place::right_click_with`). `Default`: nothing more is known; the rules that read it
/// stay undecided.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Extra {
    /// The food level as the client's eating test reads it: the player can eat (cake) when it is
    /// in `0..20`. An invulnerable player passes -1 on 1.12.2 (it never eats) and 0 on 1.16.5 (it
    /// always does).
    pub food: Option<i32>,
    /// The player's yaw (1.16.5: `getPlayerFacing`, the facing of placed doors, beds, gates,
    /// rails, trapdoors).
    pub yaw: Option<f32>,
    /// The hit's height over the clicked block as the client's own hit has it, a `double`
    /// (`hit.y - pos.y`; 1.16.5: `BellBlock.isPointOnBell` compares it with `0.8124F`). Without
    /// it the rules read the click's `float` cursor, which rounds a hit up to one float step
    /// above that height down onto it.
    pub hit_y: Option<f64>,
}

#[cfg(any(feature = "v1_12", feature = "v1_16_5"))]
impl Extra {
    /// With the food level `food` (see [`Extra::food`]).
    #[must_use]
    pub fn with_food(mut self, food: i32) -> Self {
        self.food = Some(food);
        self
    }

    /// With the player's yaw `yaw` (see [`Extra::yaw`]).
    #[must_use]
    pub fn with_yaw(mut self, yaw: f32) -> Self {
        self.yaw = Some(yaw);
        self
    }

    /// With the hit's `double` height over the clicked block `hit_y` (see [`Extra::hit_y`]).
    #[must_use]
    pub fn with_hit_y(mut self, hit_y: f64) -> Self {
        self.hit_y = Some(hit_y);
        self
    }

    /// `canConsume(false)`, when known.
    pub(crate) fn can_eat(self) -> Option<bool> {
        self.food.map(|f| (0..20).contains(&f))
    }
}

#[cfg(any(feature = "v1_8", feature = "v1_12"))]
/// The held stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Held {
    /// Item id.
    pub id: u16,
    /// Damage / data value.
    pub damage: i16,
    /// Count (a zero-count stack places nothing).
    pub count: i32,
    /// The stack has NBT (`CanPlaceOn`, block entity data: not modelled).
    pub nbt: bool,
}

#[cfg(any(feature = "v1_8", feature = "v1_12"))]
/// One right click on a block face.
#[derive(Clone, Copy, Debug)]
pub struct Click {
    /// The clicked block.
    pub pos: [i32; 3],
    /// The clicked face (vanilla direction id).
    pub face: u8,
    /// The hit point relative to `pos`, as the client computes it (`(float) (hit - pos)`).
    pub cursor: [f32; 3],
    /// The held stack.
    pub held: Option<Held>,
    /// `isSneaking`.
    pub sneaking: bool,
    /// The game mode.
    pub mode: Mode,
    /// The player's box (blocks with a collision box may not overlap it).
    pub player: crate::Aabb,
    /// The player's yaw (`getHorizontalDirection`: the facing of stairs, furnaces, ...).
    pub yaw: f32,
}

/// What opening or closing the block `raw` at `pos` by hand sets on the 1.8.9 / 1.12.2 client
/// (`onUse` of the wooden doors, trapdoors and fence gates, no neighbour updates): `None` for any
/// other block, `Some(None)` for the upper half of a door without its lower one (it declines).
/// `below`: the block under it; `toward`: the player's horizontal facing as a horizontal index
/// (0 south, 1 west, 2 north, 3 east).
#[cfg(any(feature = "v1_8", feature = "v1_12"))]
pub(crate) fn toggled(
    pos: [i32; 3],
    raw: u16,
    below: impl FnOnce() -> u16,
    toward: u16,
) -> Option<Option<([i32; 3], u16)>> {
    const OPEN: u16 = 4;
    Some(match raw >> 4 {
        // the lower half keeps the open bit of both
        64 | 193..=197 if raw & 8 != 0 => {
            let lower = below();
            (lower >> 4 == raw >> 4).then_some(([pos[0], pos[1] - 1, pos[2]], lower ^ OPEN))
        }
        64 | 193..=197 | 96 => Some((pos, raw ^ OPEN)),
        107 | 183..=187 if raw & OPEN != 0 => Some((pos, raw ^ OPEN)),
        // a gate that would open towards the player turns round
        107 | 183..=187 => {
            let facing = if raw & 3 == toward ^ 2 {
                toward
            } else {
                raw & 3
            };
            Some((pos, raw & !3 | facing | OPEN))
        }
        _ => return None,
    })
}

#[cfg(any(feature = "v1_8", feature = "v1_12"))]
/// What the client does.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// The `block_place` packet for the clicked block is written.
    pub block_packet: Option<bool>,
    /// `onRightClick` returned true (the client swings; otherwise it uses the held item in the
    /// air, a second `block_place` with position -1, when it holds something).
    pub used: Option<bool>,
    /// Every block the click set, with its new state (`Some(empty)`: none). Not given when the
    /// click falls back to a non-block item's use in the air (that use is not covered here).
    pub placed: Option<Vec<([i32; 3], u16)>>,
    /// The held stack's count afterwards (0: the slot empties).
    pub count_after: Option<i32>,
}
