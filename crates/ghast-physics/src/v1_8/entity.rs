//! Other entities the 1.8.9 player collides with while it walks: boats.
//!
//! # As the 1.8.9 client does it
//!
//! `World.doesBoxCollide` lists the entities in the queried box grown by 0.25 (spectators left
//! out) after the block boxes and adds, for each one, its `getBox` when that intersects the
//! query, and the moving entity's `getHardCollisionBox` for it. Only a boat's `getBox` is not
//! null (minecarts return null: the player walks through them), and the player's own
//! `getHardCollisionBox` is null. The same query serves the player's move, its step-up, the
//! sneak edge guard and the water / lava jump-out test, so a boat is a floor, a wall and an edge
//! like a block. A boat the player rides is listed too (1.8 never leaves out the vehicle). Pass
//! the boxes of the boats around the player, as they are when the player ticks (boats spawned
//! after the player tick after it: their box of the previous tick), to [`tick_in`].
//!
//! The 1.8 client does not push the player from other entities (`tickCramming` and the boat's
//! push run on the server only).

use super::BlockState;
use super::player::{Options, PlayerState, tick_with_solids};
use crate::input::{Packets, TickInput};
use crate::math::Aabb;
use crate::world::{BlockView, WorldBorder};

/// [`tick_with`](super::tick_with) next to the boats around the player: `entities` are their
/// boxes as they are when the player ticks (boats spawned after the player tick after it: their
/// box of the previous tick). Vanilla's world collision query (`World.doesBoxCollide`) adds
/// every one that intersects the queried box after the block boxes, for the move, the step-up,
/// the sneak edge guard and the water / lava jump-out test. Only boats are solid in 1.8
/// (`getBox`); minecarts and every other entity are not. With an empty slice the result is
/// [`tick_with`](super::tick_with)'s (which is cheaper; call that one then).
pub fn tick_in<W: BlockView<State = BlockState>>(
    p: &mut PlayerState,
    input: &TickInput,
    world: &W,
    options: &Options,
    entities: &[Aabb],
    out: &mut Packets,
) {
    tick_with_solids(p, input, &Beside(world), options, entities, out);
}

/// The world seen through another type: the tick next to entities is its own copy, so the plain
/// tick's helpers keep a single caller each.
struct Beside<'a, W>(&'a W);

impl<W: BlockView<State = BlockState>> BlockView for Beside<'_, W> {
    type State = BlockState;

    #[inline(always)]
    fn block(&self, x: i32, y: i32, z: i32) -> BlockState {
        self.0.block(x, y, z)
    }

    #[inline(always)]
    fn is_chunk_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        self.0.is_chunk_loaded(chunk_x, chunk_z)
    }

    #[inline(always)]
    fn world_border(&self) -> WorldBorder {
        self.0.world_border()
    }
}
