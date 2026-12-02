//! Small pieces shared by the per-version simulations (each one is the same code in every
//! version that uses it). The macros expand inside each version's own module, so every copy is
//! compiled against that version's types, exactly as a hand-written copy would be.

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
