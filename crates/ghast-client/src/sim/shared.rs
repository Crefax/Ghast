//! Small pieces shared by the per-version simulations (each one is the same code in every
//! version that uses it). The macros expand inside each version's own module, so every copy is
//! compiled against that version's types, exactly as a hand-written copy would be.

/// The `WorldView` methods that only forward to the version's player and world: `$age` is the
/// player's tick counter that `WorldView::piston_uncertain` compares with.
#[cfg(any(
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    ghast_modern
))]
macro_rules! world_view_forwards {
    (age: $age:ident) => {
        fn collisions(&self) -> (bool, bool) {
            (
                self.player.horizontal_collision,
                self.player.vertical_collision,
            )
        }

        fn piston_uncertain(&self) -> bool {
            self.piston_uncertain_at == Some(self.player.$age)
        }

        fn is_column_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
            self.world.is_column_loaded(chunk_x, chunk_z)
        }

        fn entities(&self) -> Option<&ghast_entity::Entities> {
            self.entities.as_deref()
        }

        fn loaded_columns(&self) -> usize {
            self.world.columns().len()
        }
    };
}

/// The piston bookkeeping methods of a simulation: `prune_pistons` (a moving block whose block
/// is no longer a moving-piston block is gone; `$moving` tells the moving-piston block's
/// state) and, with `wire_id`, `apply_piston_edits` (the pistons' world changes into the chunk
/// store and the block-update buffer, `$wire` being the state's wire id).
#[cfg(any(
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    ghast_modern
))]
macro_rules! piston_bookkeeping {
    (moving: $moving:expr) => {
        /// After a packet changed blocks: a moving block whose block is no longer a
        /// moving-piston block is gone (the client drops the block entity of a replaced block).
        #[inline]
        pub(super) fn prune_pistons(&mut self) {
            if !self.pistons.is_empty() {
                self.prune_pistons_slow();
            }
        }

        #[cold]
        #[inline(never)]
        fn prune_pistons_slow(&mut self) {
            let w = &self.world;
            self.pistons.retain(|m| {
                w.block_state(m.pos[0], m.pos[1], m.pos[2])
                    .is_some_and($moving)
            });
        }
    };
    (moving: $moving:expr, wire_id: $wire:ident) => {
        piston_bookkeeping!(moving: $moving);

        /// Writes the pistons' world changes into the chunk store.
        fn apply_piston_edits(&mut self) {
            for &([x, y, z], s) in &self.piston_edits {
                if self.world.set_block_state(x, y, z, s) {
                    self.updates
                        .push(BlockPos::new(x, y, z), u32::from(s.$wire()));
                }
            }
        }
    };
}
