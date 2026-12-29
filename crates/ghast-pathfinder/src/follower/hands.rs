//! The follower's hands: digging, placing and clicking.

/// What the left button and the last right click are doing. It outlives a leg and a goal: the
/// client goes on with what was sent.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Hands {
    /// The path asked for a dig on the last tick: the left button is the follower's.
    pub(super) digging: bool,
    /// The block the left button was last held on (a dig under way: no slot change).
    pub(super) dig_at: Option<[i32; 3]>,
    /// Ticks before a fresh press of the left button may start the next dig: a player
    /// holding the button waits out vanilla's hit delay after a block broke, a fresh press
    /// would not ([`HIT_DELAY`]).
    ///
    /// [`HIT_DELAY`]: super::HIT_DELAY
    pub(super) dig_rest: u32,
    /// The block above the one being dug falls (sand, gravel): a break of it that comes
    /// back is the column falling in, not the server refusing it.
    pub(super) dig_under_falling: bool,
    /// The client's broken-block count and hit delay as the last tick saw them.
    pub(super) broken_seen: u64,
    pub(super) hit_seen: u32,
    /// Ticks to wait after a place or a click was sent.
    pub(super) place_wait: u32,
}

impl Hands {
    /// Forgets the dig and the place under way (the button is released already). What the
    /// client does with the button is tracked on.
    pub(super) fn let_go(&mut self) {
        self.digging = false;
        self.dig_at = None;
        self.place_wait = 0;
    }
}
