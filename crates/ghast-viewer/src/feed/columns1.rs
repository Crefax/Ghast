//! Columns of wire revision 1: 1.8 states in 256 rows, with the light the bot kept.

use std::sync::Arc;

use bytes::Bytes;

use super::columns::deflate_raw;
use super::{BotView, Feed};
use crate::protocol::{SectionIn, SignText, Sky, Tile, Writer, s};
use crate::tiles::{add_block_entity, column_tiles, draws_block_entity, sign_lines};

/// Block light and sky light nibbles of a section (`None`: all 0 / no sky).
type SectionLight = (Option<Box<[u8; 2048]>>, Option<Box<[u8; 2048]>>);

/// A column whose body is to be encoded and deflated off the tick thread.
pub(super) struct OldColumn {
    states: Vec<Option<Box<[u16; 4096]>>>,
    light: Vec<Option<SectionLight>>,
    biomes: Option<Box<[u8; 256]>>,
    has_sky: bool,
    signs: Vec<SignText>,
    tiles: Vec<crate::protocol::Tile>,
}

impl OldColumn {
    /// The `CHUNK` message (column body deflated).
    pub(super) fn encode(&self, cx: i32, cz: i32) -> Bytes {
        let mut sections: [Option<SectionIn<'_>>; 16] = [None; 16];
        for (y, st) in self.states.iter().enumerate().take(16) {
            let Some(st) = st else { continue };
            let light = self.light.get(y).and_then(Option::as_ref);
            sections[y] = Some(SectionIn {
                states: st,
                block_light: light.and_then(|l| l.0.as_deref()),
                sky: match light {
                    None => Sky::Full,
                    Some((_, None)) => Sky::Dark,
                    Some((_, Some(sky))) => Sky::Data(sky),
                },
            });
        }
        let body = crate::protocol::encode_column(
            &sections,
            self.biomes.as_deref(),
            self.has_sky,
            &self.signs,
            &self.tiles,
        );
        let z = deflate_raw(&body);
        let mut w = Writer::with_capacity(z.len() + 16);
        let at = w.begin(s::CHUNK);
        w.i32(cx).i32(cz).u8(1).bytes(&z);
        w.end(at);
        Bytes::from(w.into_vec())
    }
}

impl Feed {
    /// Copies a column out of the world.
    pub(super) fn old_column(&mut self, v: &dyn BotView, cx: i32, cz: i32) -> OldColumn {
        let mut states: Vec<Option<Box<[u16; 4096]>>> = vec![None; 16];
        let mut light = vec![None; 16];
        let mut biomes = None;
        // heads, banners and signs (page y, z, x as in a section's index) and their own states
        let mut drawn: Vec<(usize, u32)> = Vec::new();
        if let Some(col) = v.column(cx, cz) {
            // 1.8.9 states are the page's; 1.12.2 / 1.16.5 ones are mapped onto them
            let map = self.map;
            for (y, slot) in states.iter_mut().enumerate() {
                let Some(sec) = col.section(y) else { continue };
                let mut st = Box::new([0u16; 4096]);
                match map {
                    None => sec.for_each(|i, s| st[i] = s),
                    Some(m) => sec.for_each(|i, s| {
                        st[i] = (m.block)(u32::from(s));
                        if draws_block_entity(st[i]) {
                            drawn.push((y << 12 | i, u32::from(s)));
                        }
                    }),
                }
                *slot = Some(st);
            }
            match col.biomes() {
                ghast_world::Biomes::Legacy(b) => biomes = Some(b.clone()),
                // 1.16.5: the cells at sea level (the page has one biome per x, z)
                ghast_world::Biomes::Cells(c) => {
                    let mut b = Box::new([0u8; 256]);
                    for (i, v) in b.iter_mut().enumerate() {
                        let (x, z) = (i & 15, i >> 4);
                        let id = c[(16 << 4) | ((z >> 2) << 2) | (x >> 2)];
                        *v = u8::try_from(id).unwrap_or(1);
                    }
                    biomes = Some(b);
                }
                _ => {}
            }
            let base_y = 0;
            for (y, l) in light.iter_mut().enumerate() {
                if states[y].is_none() {
                    continue;
                }
                let yy = base_y + (y as i32) * 16;
                if col.block_light(0, yy, 0).is_none() {
                    continue;
                }
                let mut block = Box::new([0u8; 2048]);
                let mut sky = self.has_sky.then(|| Box::new([0u8; 2048]));
                for i in 0..4096usize {
                    let (x, yi, z) = ((i & 15) as i32, (i >> 8) as i32, ((i >> 4) & 15) as i32);
                    let b = col.block_light(x, yy + yi, z).unwrap_or(0);
                    block[i >> 1] |= if i & 1 == 0 { b } else { b << 4 };
                    if let Some(sky) = sky.as_mut() {
                        let s = col.sky_light(x, yy + yi, z).unwrap_or(15);
                        sky[i >> 1] |= if i & 1 == 0 { s } else { s << 4 };
                    }
                }
                *l = Some((Some(block), sky));
            }
        } else {
            let (x0, z0) = (cx * 16, cz * 16);
            for (sy, slot) in states.iter_mut().enumerate() {
                let mut st = Box::new([0u16; 4096]);
                let mut any = false;
                for (i, s) in st.iter_mut().enumerate() {
                    let (x, y, z) = (
                        x0 + (i & 15) as i32,
                        (sy * 16 + (i >> 8)) as i32 + self.lo,
                        z0 + ((i >> 4) & 15) as i32,
                    );
                    let own = v.raw_block(x, y, z).unwrap_or(0);
                    let raw = self.page_state(own);
                    any |= raw != 0;
                    *s = raw;
                    if draws_block_entity(raw) {
                        drawn.push((sy << 12 | i, own));
                    }
                }
                if any {
                    *slot = Some(st);
                }
            }
        }
        let skins = Arc::clone(&self.skins);
        let mut waits = Vec::new();
        let block_name = |id: i32| {
            u8::try_from(id)
                .ok()
                .and_then(ghast_data::v1_8::Block::from_id)
                .map(ghast_data::v1_8::Block::name)
        };
        let mut skin = |url: &str| {
            if let Some(p) = skins.ready(url) {
                return p;
            }
            if skins.load_via(url, false, self.skin_proxy.as_ref()) {
                waits.push(url.to_string());
            }
            String::new()
        };
        let column = v.column(cx, cz);
        let (mut signs, mut tiles) = (Vec::new(), Vec::new());
        if let Some(tile) = self.map.and_then(|m| m.tile) {
            // the state says what stands there, the block entity only adds to it
            for (i, own) in drawn {
                let (x, y, z) = (i & 15, i >> 8, (i >> 4) & 15);
                let at = (cx * 16 + x as i32, y as i32 + self.lo, cz * 16 + z as i32);
                let be = v.block_entity_at(at.0, at.1, at.2);
                let (x, y, z) = (x as u8, y as u8, z as u8);
                // before 1.20.2 (the versions with a `column`) the NBT root has a name
                let named = column.is_some();
                if let Some(mut kind) = tile(own) {
                    if let Some(be) = be {
                        add_block_entity(&mut kind, be, named, &mut skin);
                    }
                    tiles.push(Tile { x, y, z, kind });
                } else if let Some(lines) = be.and_then(|be| sign_lines(be, named)) {
                    signs.push(SignText { x, y, z, lines });
                }
            }
        } else if let Some(col) = column {
            (signs, tiles) = column_tiles(col, block_name, &mut skin);
        }
        // (any place in the column: it is sent again as a whole)
        self.wait_for_heads(waits.into_iter().map(|url| (url, [cx * 16, 0, cz * 16])));
        OldColumn {
            states,
            light,
            biomes,
            has_sky: self.has_sky,
            signs,
            tiles,
        }
    }
}
