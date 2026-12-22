//! The error type of the helpers.

use ghast_client::BlockPos;
use ghast_client::inventory::ClickError;

/// Why a helper gave up. Nothing was left half-done: buttons are released and a window the
/// helper opened is closed again (a container the server opens only after
/// [`Bot::open_container`](crate::Bot::open_container) gave up stays open).
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The session ended (or the handle belongs to a session that ended).
    #[error("the session ended")]
    Disconnected,
    /// The helper did not finish within its time limit.
    #[error("timed out")]
    Timeout,
    /// The server teleported / set back the player while the helper was running.
    #[error("teleported by the server")]
    Teleported,
    /// The player died while the helper was running.
    #[error("the player died")]
    Died,
    /// The block's chunk column is not loaded (never treated as air).
    #[error("block {0:?} is not loaded")]
    NotLoaded(BlockPos),
    /// There is nothing to dig (air).
    #[error("nothing to dig at {0:?}")]
    NothingToDig(BlockPos),
    /// The block cannot be broken (bedrock, barriers, ...).
    #[error("block {0:?} cannot be broken")]
    Unbreakable(BlockPos),
    /// The client starts no dig there ([`ghast_client::TickContext::can_dig`]): adventure mode
    /// without a tool whose `CanDestroy` / `can_break` names the block, spectator mode, or beyond
    /// the world border.
    #[error("digging block {0:?} is not allowed")]
    DigNotAllowed(BlockPos),
    /// No face of the block can be reached with an unobstructed crosshair (reach 4.5).
    #[error("block {0:?} is out of reach or hidden")]
    OutOfReach(BlockPos),
    /// The crosshair left the block while digging (something moved in between).
    #[error("lost the crosshair on {0:?}")]
    LostTarget(BlockPos),
    /// The block to place into is occupied (not air or a liquid), or the player stands in it.
    #[error("{0:?} is occupied")]
    Occupied(BlockPos),
    /// The block to place against is air.
    #[error("nothing to place against at {0:?}")]
    NoSupport(BlockPos),
    /// The block placed against reacts to a right click (chest, door, ...): placing would
    /// activate it. Sneak first (`set_controls` with `sneak`) or pick another face.
    #[error("block {0:?} would be activated instead")]
    WouldActivate(BlockPos),
    /// The server did not put a block there (it refused the placement).
    #[error("no block appeared at {0:?}")]
    NotPlaced(BlockPos),
    /// Nothing in the hand.
    #[error("nothing held")]
    NothingHeld,
    /// No stack matches.
    #[error("no matching item: {0}")]
    NoSuchItem(String),
    /// An item name this version does not know.
    #[error("unknown item name {0:?}")]
    UnknownItem(String),
    /// A block name this version does not know.
    #[error("unknown block name {0:?}")]
    UnknownBlock(String),
    /// The helper needs an open container window.
    #[error("no container window is open")]
    NoWindow,
    /// The inventory refused the click for good (not a retryable refusal).
    #[error("click refused: {0}")]
    Click(ClickError),
    /// The server rejected the click: on 1.8 – 1.16.5 its confirm said so (the inventory
    /// resyncs); on 26.x (no confirm) one of its slot or cursor updates contradicted the
    /// click's prediction (already applied). A menu's own updates (a new crafting result, a
    /// furnace burning its fuel) are not rejections.
    #[error("the server rejected the click")]
    ClickRejected,
    /// No confirm arrived for the click.
    #[error("the click was not confirmed")]
    ClickTimedOut,
    /// The held item cannot be used now (not usable, full food bar, ...).
    #[error("the held item cannot be used now")]
    CannotUse,
    /// The task was aborted or its session ended before it finished.
    #[error("the task was cancelled")]
    Cancelled,
    /// The task panicked.
    #[error("the task panicked: {0}")]
    Panicked(String),
    /// The entity is not tracked (gone, or [`ghast_client::Interests::ENTITIES`] is off).
    #[error("entity {0} is not tracked")]
    NoSuchEntity(i32),
    /// No path to the goal.
    #[error("no path to the goal")]
    NoPath,
    /// The walker made no progress.
    #[error("stuck")]
    Stuck,
    /// The entity's type carries no player ([`crate::Bot::mount`]).
    #[error("entity {0} cannot be ridden")]
    NotRideable(i32),
    /// The entity is farther than the interaction reach (3 blocks from the eyes to its box),
    /// or the crosshair could not be put on it.
    #[error("entity {0} is out of reach")]
    EntityOutOfReach(i32),
    /// The server did not seat the player on the entity after the right clicks (no saddle
    /// or harness, not tamed, the seats taken, a protected region).
    #[error("the server did not seat the player on entity {0}")]
    NotSeated(i32),
    /// The helper needs the player to ride something.
    #[error("not riding")]
    NotRiding,
    /// The sign editor refused the lines (none open, more than four lines).
    #[error("sign: {0}")]
    Sign(ghast_client::sign::SignError),
    /// The book edit was refused (no book and quill in the hand, too many pages, a blank
    /// title).
    #[error("book: {0}")]
    Book(ghast_client::book::BookError),
    /// The player is not asleep (the server did not put it in the bed, or it is awake).
    #[error("not asleep")]
    NotAsleep,
    /// The bot has no fishing bobber out (none was cast, or it went away).
    #[error("no fishing bobber out")]
    NoBobber,
    /// A fishing bobber is out already (reel it in first).
    #[error("a fishing bobber is out already")]
    AlreadyCast,
    /// The held food needs a food bar below full, and it is full (survival / adventure).
    #[error("not hungry")]
    NotHungry,
    /// There is no block at the position (air): it may not have reached the client yet.
    #[error("no block at {0:?}")]
    NoBlock(BlockPos),
    /// Fewer items than asked for are there.
    #[error("not enough items: {have} of {want}")]
    NotEnough {
        /// How many there are.
        have: i32,
        /// How many were asked for.
        want: i32,
    },
    /// The window slot holds something else, or not enough room for the items.
    #[error("window slot {0} is taken")]
    SlotTaken(i16),
    /// The cursor holds a stack: put it down first.
    #[error("the cursor holds a stack")]
    CursorHeld,
    /// Another owner (a plugin or the main task) took the controls of the lease: nothing was
    /// done. Call `Lease::checkpoint`, which waits to get them back, and plan again.
    #[error("another owner took the controls")]
    ControlLost,
    /// The plugins could not be set up (one installed twice, a missing dependency).
    #[error("plugin setup: {0}")]
    Plugin(String),
    /// The item use started but ended before the server finished it: the held slot changed,
    /// the used stack left the hand or was replaced, the game mode became spectator (26.x),
    /// a new player entity, or the button was released. Nothing was eaten or drunk as far as
    /// the client can tell. On 1.8 / 1.12 a server slot update of the used stack ends the
    /// client's use while the server's use may still run: a meal the server finishes after
    /// that shows only as a higher food bar and a smaller stack, never as a finish.
    #[error("the item use was interrupted")]
    UseInterrupted,
    /// A plugin message the server would refuse ([`crate::Bot::send_plugin_message`]): a
    /// channel name this version cannot carry or a payload over 32767 bytes.
    #[error("plugin channel: {0}")]
    PluginChannel(ghast_client::plugin_channel::PluginError),
}
