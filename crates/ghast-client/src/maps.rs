//! Map items as the vanilla client keeps them ([`crate::Interests::MAPS`]): per map id the scale,
//! the lock, the 128 × 128 colour bytes and the icons, from the server's `map` packets
//! (1.8 – 1.16.5 `MapUpdateS2CPacket` applied to the client's `MapState`, 26.x
//! `ClientboundMapItemDataPacket` applied to `MapItemSavedData`), and the pixels' colours as the
//! client draws them ([`ghast_data::map`]).
//!
//! A server draws on a map by sending its colours: the whole map once, then the rectangles that
//! changed (a whole column, a row, a small patch). Servers that show a picture to the player (a
//! captcha, a logo, a QR code) do it with a map in the hand or in an item frame. Without
//! [`crate::Interests::MAPS`] the packet is skipped before decoding and nothing is kept.
//!
//! ```no_run
//! # use ghast_client::{Behavior, Interests, TickContext};
//! struct ReadMaps;
//! impl Behavior for ReadMaps {
//!     fn interests(&self) -> Interests {
//!         Interests::MAPS
//!     }
//!     fn tick(&mut self, ctx: &mut TickContext<'_>) {
//!         for &id in ctx.events().maps() {
//!             if let Some(map) = ctx.maps().and_then(|m| m.get(id)) {
//!                 let rgba = map.rgba(); // 128 * 128 * 4 bytes, row by row
//!                 println!("map {id}: {} bytes, {} icons", rgba.len(), map.decorations().len());
//!             }
//!         }
//!     }
//! }
//! ```
//!
//! What the client does, per version:
//! - the icons of a packet replace the map's icons (26.x: a packet may leave them out, which
//!   keeps the old ones);
//! - the colour patch writes `width × height` bytes at `(x, z)`, column by column;
//! - 1.8 – 1.16.5 take the scale (1.12.2 – 1.16.5 also the tracking flag, 1.16.5 the lock) from
//!   every packet; 26.x creates the map with the first packet's scale and lock and keeps them;
//! - the maps survive respawns and dimension changes (1.8.9 starts a new map store on a
//!   dimension change, but its renderer keeps drawing the old picture; the 1.12.2+ clients keep
//!   the map); a join (a new connection, a proxy's server switch) starts empty.
//!
//! ghast keeps at most [`MAX_MAPS`] maps by default (16 KB each; [`crate::Client::max_maps`]
//! changes it): a server may send any number of ids. When a new map does not fit, the map
//! updated longest ago is dropped, but never one shown by the stack in the main hand or the
//! off hand (a captcha map drawn once at join stays while a wall of map art streams in); each
//! drop is counted in [`crate::TickEvents::maps_evicted`].

use bytes::Bytes;
use ghast_data::map::MapPalette;
use ghast_protocol::codec::{DecodeResult, Reader};
use ghast_protocol::nbt::AnonNbt;

use crate::hud::Text;

/// Side of a map in pixels.
pub const MAP_SIZE: usize = 128;
/// Pixels of a map (`128 * 128`).
pub const MAP_PIXELS: usize = MAP_SIZE * MAP_SIZE;
/// Bytes of a map as RGBA ([`MapState::rgba`]).
pub const MAP_RGBA_LEN: usize = MAP_PIXELS * 4;
/// Most maps kept at once by default ([`crate::Client::max_maps`]); the one updated longest
/// ago (and not in a hand) makes room for a new one.
pub const MAX_MAPS: usize = 64;
/// The smallest map limit [`crate::Client::max_maps`] takes: the two held maps and one more.
pub const MIN_MAX_MAPS: usize = 3;

/// The map packet's field order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // a build with fewer versions constructs fewer layouts
pub(crate) enum Layout {
    /// 1.8: scale, icons (`type << 4 | rotation`, x, z), patch.
    V1_8,
    /// 1.12.2: scale, tracking flag, icons as 1.8 (type clamped to the 10 icon types), patch.
    V1_12,
    /// 1.16.5: scale, tracking flag, lock, icons (type id, x, z, rotation, optional JSON
    /// name), patch.
    V1_16,
    /// 26.x: scale, lock, optional icons (registry id, x, z, rotation, optional NBT name),
    /// patch.
    V26,
}

/// The body of one `map` packet ([`crate::common::Inbound::Map`]): parsed by the engine only
/// when the behaviour asks for [`crate::Interests::MAPS`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapPacket {
    body: Bytes,
    layout: Layout,
    palette: MapPalette,
}

impl MapPacket {
    /// The raw packet body (after the packet id).
    #[must_use]
    pub fn body(&self) -> &Bytes {
        &self.body
    }
}

/// The decoders' constructor: the packet's body (a cheap `Bytes` clone), parsed later.
#[allow(dead_code)] // the no-version build decodes nothing
pub(crate) fn inbound(
    raw: &ghast_protocol::RawPacket,
    layout: Layout,
    palette: MapPalette,
) -> crate::common::Inbound {
    crate::common::Inbound::Map(MapPacket {
        body: raw.body.clone(),
        layout,
        palette,
    })
}

/// The colour table and icon names of a 26.x row (evaluated at compile time per row).
#[allow(dead_code)] // only the modern rows read it
pub(crate) const fn modern_palette(game: crate::GameVersion) -> MapPalette {
    match game {
        #[cfg(feature = "v26_1")]
        crate::GameVersion::V26_1 => ghast_data::map::V26_1,
        #[cfg(feature = "v26_2")]
        crate::GameVersion::V26_2 => ghast_data::map::V26_2,
        #[cfg(feature = "v26_3")]
        crate::GameVersion::V26_3 => ghast_data::map::V26_3,
        #[cfg(feature = "v26_4")]
        crate::GameVersion::V26_4 => ghast_data::map::V26_4,
        _ => panic!("not a modern row"),
    }
}

/// One icon on a map (`MapIcon` / 26.x `MapDecoration`; `#[non_exhaustive]`: read-only).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct MapDecoration {
    /// The icon type: 1.8 – 1.12.2 the 4-bit type, 1.16.5 the icon type's id, 26.x the
    /// `minecraft:map_decoration_type` registry id.
    pub kind: i32,
    /// The icon type's name (`player`, `frame`, `red_x`, `banner_red`, …; `None` on 1.8.9,
    /// whose types have no names, and for an id the version does not know).
    pub kind_name: Option<&'static str>,
    /// Position on the map, -128 – 127 (half pixels from the centre: pixel `(x + 128) / 2`).
    pub x: i8,
    /// Position on the map, -128 – 127 (half pixels from the centre).
    pub z: i8,
    /// Rotation in sixteenths of a turn, 0 – 15 (0 points up the map).
    pub rotation: u8,
    /// The icon's name (1.16.5+: a named banner, a player's name; `None` without one).
    pub name: Option<Text>,
}

/// One map as the client keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapState {
    id: i32,
    scale: i8,
    locked: bool,
    tracking: bool,
    colors: Box<[u8; MAP_PIXELS]>,
    decorations: Vec<MapDecoration>,
    palette: MapPalette,
    /// The store's update counter when the map last changed (drop order).
    touched: u64,
    /// The changed-ids list generation the id was last put in ([`Maps::apply`]; 0: never).
    listed: u64,
}

impl MapState {
    fn new(id: i32, palette: MapPalette) -> Self {
        let colors: Box<[u8; MAP_PIXELS]> = vec![0u8; MAP_PIXELS]
            .into_boxed_slice()
            .try_into()
            .expect("MAP_PIXELS bytes");
        MapState {
            id,
            scale: 0,
            locked: false,
            tracking: false,
            colors,
            decorations: Vec::new(),
            palette,
            touched: 0,
            listed: 0,
        }
    }

    /// Turns a dropped map into a blank map `id`, keeping its buffers.
    fn reuse(&mut self, id: i32, palette: MapPalette) {
        self.id = id;
        self.scale = 0;
        self.locked = false;
        self.tracking = false;
        self.colors.fill(0);
        self.decorations.clear();
        self.palette = palette;
        self.touched = 0;
        self.listed = 0;
    }

    /// The map id (the item's map id: [`ghast_inventory::Stack::map_id`]).
    #[must_use]
    pub fn id(&self) -> i32 {
        self.id
    }

    /// The scale, 0 (1 block per pixel) – 4 (16 blocks per pixel), as the server sent it.
    #[must_use]
    pub fn scale(&self) -> i8 {
        self.scale
    }

    /// The map is locked (1.16.5 and 26.x; a cartography table lock). Always `false` on 1.8 –
    /// 1.12.2.
    #[must_use]
    pub fn locked(&self) -> bool {
        self.locked
    }

    /// The map tracks positions (1.12.2 `trackingPosition`, 1.16.5 `showIcons`). Always `false`
    /// on 1.8 and 26.x (whose packet does not carry it).
    #[must_use]
    pub fn tracking_position(&self) -> bool {
        self.tracking
    }

    /// The raw colour bytes, row by row (`x + z * 128`): `base << 2 | shade`, 0 – 3 = no colour.
    #[must_use]
    pub fn colors(&self) -> &[u8; MAP_PIXELS] {
        &self.colors
    }

    /// The colour byte at pixel `(x, z)` (`None` outside 0 – 127).
    #[must_use]
    pub fn color_at(&self, x: usize, z: usize) -> Option<u8> {
        (x < MAP_SIZE && z < MAP_SIZE).then(|| self.colors[x + z * MAP_SIZE])
    }

    /// The icons, in the packet's order.
    #[must_use]
    pub fn decorations(&self) -> &[MapDecoration] {
        &self.decorations
    }

    /// The version's colour table and icon names.
    #[must_use]
    pub fn palette(&self) -> &MapPalette {
        &self.palette
    }

    /// The ARGB colour the client draws at pixel `(x, z)` ([`MapPalette::argb`]; `None` outside
    /// 0 – 127).
    #[must_use]
    pub fn argb_at(&self, x: usize, z: usize) -> Option<u32> {
        let i = x + z * MAP_SIZE;
        (x < MAP_SIZE && z < MAP_SIZE).then(|| self.palette.argb(self.colors[i], i))
    }

    /// The map as the client draws it: [`MAP_RGBA_LEN`] bytes, RGBA, row by row (pixel `(x, z)`
    /// at `4 * (x + z * 128)`). Pixels without colour are transparent (1.8.9 / 1.12.2: the faint
    /// checker pattern those clients draw). Allocates; see [`MapState::write_rgba`].
    #[must_use]
    pub fn rgba(&self) -> Vec<u8> {
        let mut out = vec![0; MAP_RGBA_LEN];
        self.write_rgba(&mut out);
        out
    }

    /// [`MapState::rgba`] into the first [`MAP_RGBA_LEN`] bytes of `out`.
    ///
    /// # Panics
    ///
    /// If `out` is shorter than [`MAP_RGBA_LEN`].
    pub fn write_rgba(&self, out: &mut [u8]) {
        assert!(
            out.len() >= MAP_RGBA_LEN,
            "write_rgba needs {MAP_RGBA_LEN} bytes, got {}",
            out.len()
        );
        let (pixels, _) = out.as_chunks_mut::<4>();
        for (i, (px, &b)) in pixels.iter_mut().zip(self.colors.iter()).enumerate() {
            let c = self.palette.argb(b, i);
            *px = [(c >> 16) as u8, (c >> 8) as u8, c as u8, (c >> 24) as u8];
        }
    }
}

/// The maps the client knows (only with [`crate::Interests::MAPS`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Maps {
    maps: Vec<MapState>,
    counter: u64,
    /// Most maps kept.
    limit: usize,
    /// The generation of the changed-ids list being filled: a new one starts each time a
    /// packet finds the list empty (the tick took the last one).
    generation: u64,
}

impl Default for Maps {
    fn default() -> Self {
        Self::with_limit(MAX_MAPS)
    }
}

/// What [`Maps::apply`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Applied {
    /// The packet's map.
    pub(crate) id: i32,
    /// The map dropped to make room for it.
    pub(crate) evicted: Option<i32>,
}

impl Maps {
    /// An empty store keeping at most `limit` maps (at least [`MIN_MAX_MAPS`]).
    pub(crate) fn with_limit(limit: usize) -> Self {
        Maps {
            maps: Vec::new(),
            counter: 0,
            limit: limit.max(MIN_MAX_MAPS),
            generation: 0,
        }
    }

    /// The most maps kept ([`crate::Client::max_maps`]).
    #[must_use]
    pub fn limit(&self) -> usize {
        self.limit
    }

    /// The map with id `id`, if the server sent it.
    #[must_use]
    pub fn get(&self, id: i32) -> Option<&MapState> {
        self.maps.iter().find(|m| m.id == id)
    }

    /// Every kept map (in no particular order).
    pub fn iter(&self) -> impl Iterator<Item = &MapState> {
        self.maps.iter()
    }

    /// Number of kept maps.
    #[must_use]
    pub fn len(&self) -> usize {
        self.maps.len()
    }

    /// No map is kept.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.maps.is_empty()
    }

    /// Forgets every map (a join: a new client level).
    pub(crate) fn clear(&mut self) {
        self.maps.clear();
    }

    /// Applies one packet like the client's network handler; `None` when the body does not
    /// parse (nothing is changed then).
    ///
    /// `held` are the map ids of the main hand and off hand stacks: those maps are never
    /// dropped. `changed` is the tick's changed-ids list: the map's id goes in once, and a
    /// dropped map's id leaves it, so it never holds more than the store (the "listed" mark
    /// on each map keeps the check O(1)).
    pub(crate) fn apply(
        &mut self,
        p: &MapPacket,
        held: [Option<i32>; 2],
        changed: &mut Vec<i32>,
    ) -> Option<Applied> {
        let parsed = parse(&p.body, p.layout, p.palette).ok()?;
        self.counter += 1;
        if changed.is_empty() {
            // The tick took the list: every mark is stale now.
            self.generation += 1;
        }
        let mut evicted = None;
        let i = match self.maps.iter().position(|m| m.id == parsed.id) {
            Some(i) => i,
            None => {
                let victim = (self.maps.len() >= self.limit)
                    .then(|| {
                        (0..self.maps.len())
                            .filter(|&i| !held.contains(&Some(self.maps[i].id)))
                            .min_by_key(|&i| self.maps[i].touched)
                    })
                    .flatten();
                let i = match victim {
                    Some(i) => {
                        let old = &mut self.maps[i];
                        if old.listed == self.generation
                            && let Some(at) = changed.iter().position(|&id| id == old.id)
                        {
                            changed.remove(at);
                        }
                        evicted = Some(old.id);
                        old.reuse(parsed.id, p.palette);
                        i
                    }
                    // Below the limit (or, with a limit under three, only held maps left).
                    None => {
                        self.maps.push(MapState::new(parsed.id, p.palette));
                        self.maps.len() - 1
                    }
                };
                let m = &mut self.maps[i];
                // 26.x `MapItemSavedData.createForClient`: scale and lock of the first packet.
                m.scale = parsed.scale;
                m.locked = parsed.locked;
                i
            }
        };
        let m = &mut self.maps[i];
        m.touched = self.counter;
        if m.listed != self.generation {
            m.listed = self.generation;
            changed.push(m.id);
        }
        if p.layout != Layout::V26 {
            m.scale = parsed.scale;
            m.tracking = parsed.tracking;
            m.locked = parsed.locked;
        }
        if let Some(d) = parsed.decorations {
            m.decorations = d;
        }
        if let Some((x, z, w, h, data)) = parsed.patch {
            write_patch(&mut m.colors, x, z, w, h, &data);
        }
        Some(Applied { id: m.id, evicted })
    }
}

/// `MapUpdateS2CPacket.apply` / `MapPatch.applyToMap`: column by column; an index past the
/// map or the data ends the write there (vanilla throws at that point, keeping what it wrote).
fn write_patch(colors: &mut [u8; MAP_PIXELS], x: usize, z: usize, w: usize, h: usize, data: &[u8]) {
    for dx in 0..w {
        for dz in 0..h {
            let to = x + dx + (z + dz) * MAP_SIZE;
            let (Some(c), Some(&v)) = (colors.get_mut(to), data.get(dx + dz * w)) else {
                log::debug!("map patch past the map or its data at ({dx}, {dz})");
                return;
            };
            *c = v;
        }
    }
}

/// One parsed packet.
struct Parsed {
    id: i32,
    scale: i8,
    tracking: bool,
    locked: bool,
    /// `None`: the packet leaves the icons as they are (26.x only).
    decorations: Option<Vec<MapDecoration>>,
    /// x, z, width, height, colours.
    patch: Option<(usize, usize, usize, usize, Bytes)>,
}

fn parse(body: &Bytes, layout: Layout, palette: MapPalette) -> DecodeResult<Parsed> {
    let mut r = Reader::new(body);
    let id = r.read_varint()?;
    let scale = r.read_i8()?;
    let (tracking, locked) = match layout {
        Layout::V1_8 => (false, false),
        Layout::V1_12 => (r.read_bool()?, false),
        Layout::V1_16 => (r.read_bool()?, r.read_bool()?),
        Layout::V26 => (false, r.read_bool()?),
    };
    let decorations = match layout {
        Layout::V26 if !r.read_bool()? => None,
        _ => {
            // Every icon takes at least 3 bytes: a hostile count cannot allocate much.
            let count = r.read_varint()?;
            let n = r.check_count(i64::from(count), 3)?;
            let mut v = Vec::with_capacity(n);
            for _ in 0..n {
                v.push(decoration(&mut r, layout, palette)?);
            }
            Some(v)
        }
    };
    let width = usize::from(r.read_u8()?);
    let patch = if width > 0 {
        let height = usize::from(r.read_u8()?);
        let x = usize::from(r.read_u8()?);
        let z = usize::from(r.read_u8()?);
        Some((x, z, width, height, r.read_byte_array()?))
    } else {
        None
    };
    Ok(Parsed {
        id,
        scale,
        tracking,
        locked,
        decorations,
        patch,
    })
}

fn decoration(
    r: &mut Reader<'_>,
    layout: Layout,
    palette: MapPalette,
) -> DecodeResult<MapDecoration> {
    let (kind, x, z, rotation, name) = match layout {
        Layout::V1_8 | Layout::V1_12 => {
            let packed = r.read_u8()?;
            let mut kind = i32::from(packed >> 4);
            if layout == Layout::V1_12 {
                // `class_3083.method_13826`: clamped into the 10 icon types.
                kind = kind.min(9);
            }
            (kind, r.read_i8()?, r.read_i8()?, packed & 15, None)
        }
        Layout::V1_16 => {
            let kind = r.read_varint()?;
            let (x, z, rot) = (r.read_i8()?, r.read_i8()?, r.read_u8()? & 15);
            let name = if r.read_bool()? {
                Some(Text::from_json(r.read_string()?))
            } else {
                None
            };
            (kind, x, z, rot, name)
        }
        Layout::V26 => {
            let kind = r.read_varint()?;
            let (x, z, rot) = (r.read_i8()?, r.read_i8()?, r.read_u8()? & 15);
            let name = if r.read_bool()? {
                Some(Text::from_text(ghast_protocol::chat::nbt_to_plain_text(
                    &AnonNbt::read(r)?,
                )))
            } else {
                None
            };
            (kind, x, z, rot, name)
        }
    };
    Ok(MapDecoration {
        kind,
        kind_name: palette.decoration_name(kind),
        x,
        z,
        rotation,
        name,
    })
}
