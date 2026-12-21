//! Map items ([`ghast_client::maps`]): the maps the server sent, the map in the hand and the
//! maps item frames show.

use ghast_client::maps::MapState;
use ghast_client::{BlockPos, Face, Interests, TickContext};

use crate::{Bot, Error};

/// An item frame (or glow item frame) that shows a map, as [`Bot::framed_maps`] lists it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct FramedMap {
    /// The frame's entity id.
    pub entity_id: i32,
    /// The block the frame occupies (in front of the block it hangs on).
    pub block: BlockPos,
    /// The way the frame faces (away from the block it hangs on).
    pub facing: Face,
    /// The id of the map it shows ([`ghast_client::entity::Entity::framed_map`]); its pixels
    /// are [`Bot::map`] of this id once the server sent them.
    pub map_id: i32,
    /// The frame's rotation (`ItemFrame.getRotation`, 0 – 7 from a vanilla server; 0 until
    /// the server sends another, as vanilla's default).
    pub rotation: i32,
}

impl FramedMap {
    /// How many quarter turns the client draws the map with, 0 – 3 (`rotation % 4`: the
    /// renderer turns a framed map by `rotation % 4 * 2` eighths of a turn, in the same
    /// direction as a framed item's `rotation` eighths).
    #[must_use]
    pub const fn quarter_turns(&self) -> u8 {
        self.rotation.rem_euclid(4) as u8
    }
}

/// The frame `e` as a [`FramedMap`] when it shows a map.
fn framed(e: &ghast_client::entity::Entity) -> Option<FramedMap> {
    let map_id = e.framed_map()?;
    let facing = Face::from_id(e.frame_facing()? as i8)?;
    let [x, y, z] = e.position();
    Some(FramedMap {
        entity_id: e.id(),
        block: BlockPos::new(x.floor() as i32, y.floor() as i32, z.floor() as i32),
        facing,
        map_id,
        rotation: e.frame_rotation().unwrap_or(0),
    })
}

fn framed_maps(ctx: &TickContext<'_>) -> Vec<FramedMap> {
    let Some(es) = ctx.entities() else {
        return Vec::new();
    };
    let mut v: Vec<FramedMap> = es.iter().filter_map(framed).collect();
    v.sort_unstable_by_key(|f| f.entity_id);
    v
}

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

    /// The item frames (glow item frames too) that show a map now, by entity id: where each
    /// hangs, which way it faces, the map id and the rotation. Turns
    /// [`Interests::ENTITIES`] on if it is off (frames that spawned before are not known
    /// then: better set it up front with [`crate::Ext::interests`]).
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// for f in bot.framed_maps().await? {
    ///     let (id, at, facing) = (f.entity_id, f.block, f.facing);
    ///     println!("frame {id} at {at:?} facing {facing:?}: map {}", f.map_id);
    /// }
    /// # Ok(()) }
    /// ```
    pub async fn framed_maps(&self) -> Result<Vec<FramedMap>, Error> {
        self.require(Interests::ENTITIES);
        self.with(|ctx| framed_maps(ctx)).await
    }

    /// Waits up to `ticks` until the item frame `entity_id` shows a map whose data the server
    /// sent (at once if it already does) and returns the frame and the map then;
    /// [`Error::Timeout`] when that did not happen (the frame unknown, empty, holding another
    /// item, or no map data). Turns [`Interests::ENTITIES`] and [`Interests::MAPS`] on if they
    /// are off. As with [`Bot::wait_for_map`], a picture may still arrive in several packets.
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// if let Some(f) = bot.framed_maps().await?.first() {
    ///     let (frame, map) = bot.wait_for_framed_map(f.entity_id, 100).await?;
    ///     let turns = frame.quarter_turns();
    ///     println!("map {} turned {turns} times: {} bytes", frame.map_id, map.rgba().len());
    /// }
    /// # Ok(()) }
    /// ```
    pub async fn wait_for_framed_map(
        &self,
        entity_id: i32,
        ticks: u64,
    ) -> Result<(FramedMap, MapState), Error> {
        self.require(Interests::ENTITIES | Interests::MAPS);
        let wait = async {
            loop {
                let found = self
                    .with(move |ctx| {
                        let f = framed(ctx.entities()?.get(entity_id)?)?;
                        let m = ctx.maps()?.get(f.map_id)?.clone();
                        Some((f, m))
                    })
                    .await?;
                if let Some(found) = found {
                    return Ok(found);
                }
                self.next_tick().await;
            }
        };
        self.timeout(ticks, wait).await?
    }
}
