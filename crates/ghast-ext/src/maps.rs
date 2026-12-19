//! Map items ([`ghast_client::maps`]): the maps the server sent and the map in the hand.

use ghast_client::Interests;
use ghast_client::maps::MapState;

use crate::{Bot, Error};

impl Bot {
    /// The map with id `id` as the client holds it now (`None` before the server sent it).
    /// Turns [`Interests::MAPS`] on if it is off; better set it up front with
    /// [`crate::Ext::interests`]: a server sends a map's whole picture once and then only what
    /// changed, so a client that starts listening late may hold only those changes.
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// if let Some(map) = bot.map(3).await? {
    ///     let rgba = map.rgba(); // 128 * 128 * 4 bytes
    ///     println!("{} bytes, {} icons", rgba.len(), map.decorations().len());
    /// }
    /// # Ok(()) }
    /// ```
    pub async fn map(&self, id: i32) -> Result<Option<MapState>, Error> {
        self.require(Interests::MAPS);
        self.with(move |ctx| ctx.maps().and_then(|m| m.get(id)).cloned())
            .await
    }

    /// The map id of the filled map in the main hand (`None` for any other item or an empty
    /// hand); see [`ghast_client::inventory::Stack::map_id`].
    pub async fn held_map_id(&self) -> Result<Option<i32>, Error> {
        self.with(|ctx| {
            let inv = ctx.inventory();
            inv.held().and_then(|s| s.map_id(inv.version()))
        })
        .await
    }

    /// The map in the main hand, if the hand holds a filled map whose data the server sent.
    pub async fn held_map(&self) -> Result<Option<MapState>, Error> {
        self.require(Interests::MAPS);
        self.with(|ctx| {
            let inv = ctx.inventory();
            let id = inv.held().and_then(|s| s.map_id(inv.version()))?;
            ctx.maps()?.get(id).cloned()
        })
        .await
    }

    /// Waits up to `ticks` for the server to send data for map `id` (at once if it already
    /// did) and returns the map then; [`Error::Timeout`] when none came. A map with data may
    /// still be drawn in several packets: wait for [`ghast_client::TickEvents::maps`] to go
    /// quiet when the whole picture matters.
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// if let Some(id) = bot.held_map_id().await? {
    ///     let map = bot.wait_for_map(id, 100).await?;
    ///     println!("map {id}: scale {}", map.scale());
    /// }
    /// # Ok(()) }
    /// ```
    pub async fn wait_for_map(&self, id: i32, ticks: u64) -> Result<MapState, Error> {
        self.require(Interests::MAPS);
        let wait = async {
            loop {
                if let Some(m) = self
                    .with(move |ctx| ctx.maps().and_then(|m| m.get(id)).cloned())
                    .await?
                {
                    return Ok(m);
                }
                self.next_tick().await;
            }
        };
        self.timeout(ticks, wait).await?
    }
}
