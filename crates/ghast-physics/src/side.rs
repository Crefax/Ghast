//! The side a non-living entity is ticked on, shared by every version.

/// Which game's tick runs: the server's (what really happens) or a client's (what a vanilla
/// client shows between two server updates of the entity).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    /// The server's tick (vanilla `isClient` false; the entity is authoritative there).
    Server,
    /// A client's tick of an entity the server owns.
    Client,
}
