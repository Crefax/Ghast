//! The captured 26.x sessions of ghast-world's tests, replayed into real worlds (skipped where
//! those files are not: a published crate has only its own).

use super::*;

/// `(state, direction, id, body)` of a captured session, `None` without the file.
fn capture(name: &str) -> Option<Vec<(u8, u8, i32, Bytes)>> {
    let dir = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../ghast-world/tests/fixtures/"
    );
    let z = std::fs::read(format!("{dir}{name}")).ok()?;
    let mut data = Vec::new();
    flate2::read::ZlibDecoder::new(&z[..])
        .read_to_end(&mut data)
        .unwrap();
    let data = Bytes::from(data);
    let mut r = ghast_protocol::Reader::new(&data);
    let mut out = Vec::new();
    while r.remaining() > 0 {
        let (state, dir) = (r.read_u8().unwrap(), r.read_u8().unwrap());
        let id = r.read_varint().unwrap();
        let len = r.read_varint().unwrap() as usize;
        out.push((state, dir, id, r.read_bytes(len).unwrap()));
    }
    Some(out)
}

/// The world at the end of a captured session.
macro_rules! captured {
    ($v:ident, $name:literal) => {
        capture($name).map(|records| {
            use ghast_protocol::PacketSet as _;
            use ghast_protocol::$v::configuration::clientbound::ClientboundConfigurationPacket as C;
            let config = WorldConfig::default()
                .with_biomes(true)
                .with_block_entities(true);
            let mut w = ghast_world::$v::World::new(config);
            for (state, dir, id, body) in records {
                let raw = ghast_protocol::RawPacket::new(id, body);
                match (state, dir) {
                    (3, 0) => {
                        if let Ok(C::RegistryData(p)) = C::decode_raw(&raw) {
                            w.apply_registry_data(&p);
                        }
                    }
                    (4, 0) => {
                        w.handle_raw(&raw).unwrap();
                    }
                    _ => {}
                }
            }
            w
        })
    };
}

/// Every column of a captured world, over the wire: block by block and biome by biome what the
/// world has, at full height.
fn check_columns<L: Land>(game: GameVersion, land: L, biomes_per_section: usize) {
    let (min_y, height) = land.height().unwrap();
    let mut bot = Bot::new(game, land, [0.0; 3]);
    let columns: Vec<(i32, i32)> = (-32..32)
        .flat_map(|x| (-32..32).map(move |z| (x, z)))
        .filter(|&(x, z)| bot.land.loaded(x, z))
        .collect();
    assert!(columns.len() > 5, "{game:?}: {}", columns.len());
    let (mut raw, mut packed) = (0, 0);
    for &(cx, cz) in columns.iter().step_by(3) {
        bot.pos = Vec3::new(f64::from(cx * 16), 70.0, f64::from(cz * 16));
        let mut feed = feed(1);
        feed.tick(&bot);
        let frame = encoded(&mut feed, &bot, cx, cz);
        let c = decode(&frame);
        packed += frame.len();
        raw += inflate(&frame[5 + 9..]).len();
        assert_eq!(c.min_section, min_y >> 4);
        assert_eq!(c.sections.len() as i32, height >> 4);
        for (sy, sec) in c.sections.iter().enumerate() {
            for (i, &st) in sec.iter().enumerate() {
                let i = i as i32;
                let at = [
                    cx * 16 + (i & 15),
                    min_y + sy as i32 * 16 + (i >> 8),
                    cz * 16 + ((i >> 4) & 15),
                ];
                assert_eq!(bot.land.raw(at), Some(u32::from(st)), "{game:?} {at:?}");
            }
        }
        let snapshot = bot.land.snapshot(cx, cz).unwrap();
        assert_eq!(c.biomes.len(), c.sections.len());
        assert!(c.biomes.iter().all(|b| b.len() == biomes_per_section));
        let sent: Vec<u16> = c.biomes.iter().flatten().copied().collect();
        let kept: Vec<u16> = match snapshot.biomes() {
            ghast_world::SnapshotBiomes::Cells(b) => b.to_vec(),
            ghast_world::SnapshotBiomes::Blocks(b) => {
                b.iter().flat_map(|s| (0..4096).map(|i| s.get(i))).collect()
            }
            other => panic!("{other:?}"),
        };
        assert!(sent == kept, "{game:?}: biomes of {cx} {cz}");
    }
    let n = columns.len().div_ceil(3);
    println!(
        "{game:?}: {n} columns, {} bytes, {} deflated",
        raw / n,
        packed / n
    );
}

#[test]
#[cfg(feature = "v26_1")]
fn captured_columns_of_26_1() {
    if let Some(w) = captured!(v26_1, "world_26_1_2.bin.zz") {
        check_columns(GameVersion::V26_1, w, 64);
    }
}

#[test]
#[cfg(feature = "v26_3")]
fn captured_columns_of_26_3() {
    if let Some(w) = captured!(v26_3, "world_26_3.bin.zz") {
        check_columns(GameVersion::V26_3, w, 64);
    }
}

#[test]
#[cfg(feature = "v26_4")]
fn captured_columns_of_26_4() {
    if let Some(w) = captured!(v26_4, "world_26_4.bin.zz") {
        check_columns(GameVersion::V26_4, w, 4096);
    }
}

/// A sign and new biomes in a 26.4 world, below zero.
#[test]
#[cfg(feature = "v26_4")]
fn changes_in_a_26_4_world() {
    use ghast_data::v26_4::BlockState;
    use ghast_protocol::v26_4::play::clientbound as cb26;
    let Some(land) = captured!(v26_4, "world_26_4.bin.zz") else {
        return;
    };
    let (cx, cz) = (-16..16)
        .flat_map(|x| (-16..16).map(move |z| (x, z)))
        .find(|&(x, z)| land.is_column_loaded(x, z))
        .unwrap();
    let at = [cx * 16 + 3, -60, cz * 16 + 5];
    let centre = [f64::from(cx * 16 + 8), -59.0, f64::from(cz * 16 + 8)];
    let mut bot = Bot::new(GameVersion::V26_4, land, centre);
    let mut feed = feed(1);
    feed.tick(&bot);

    let state = BlockState::parse("oak_wall_sign[facing=north,waterlogged=false]").unwrap();
    assert!(bot.land.set_block_state(at[0], at[1], at[2], state));
    let pos = BlockPos::new(at[0], at[1], at[2]);
    bot.updates = vec![(pos, u32::from(state.id()))];
    let text = |s: &str| Tag::String(s.into());
    let map = |l: Vec<(&str, Tag)>| {
        let l = l.into_iter().map(|(k, v)| (k.to_string(), v));
        Tag::Compound(Compound(l.collect()))
    };
    let lines = Tag::List(ghast_protocol::nbt::List {
        elem_type: 8,
        items: ["a", "", "", ""].map(text).to_vec(),
    });
    let nbt = map(vec![("front_text", map(vec![("messages", lines)]))]);
    let packet = cb26::TileEntityData {
        location: pos,
        action: 7,
        nbt_data: Some(ghast_protocol::nbt::AnonNbt::from_tag(&nbt).unwrap()),
    };
    bot.land.apply_tile_entity_data(&packet);
    let body = ghast_protocol::codec::encode_to_bytes(&packet).unwrap();
    assert!(feed.world_packet(cb26::id::TILE_ENTITY_DATA, &body.freeze(), &bot));
    let f = feed.tick(&bot);
    bot.updates.clear();
    let blocks = p2::read_blocks(&mut Reader::new(&of(&f, p2::s::BLOCKS2)[0]));
    assert_eq!(blocks.unwrap(), [(at, state.id())]);
    assert_eq!(tiles(&f), [(at, sign("a"))]);
    let c = column(&mut feed, &bot, cx, cz);
    assert_eq!(c.tiles.last().unwrap().0, [3, -60, 5]);

    // the biomes alone
    let mut body = vec![1];
    body.extend(cz.to_be_bytes());
    body.extend(cx.to_be_bytes());
    body.push(0);
    assert!(feed.world_packet(cb26::id::CHUNK_BIOMES, &body.into(), &bot));
    let f = feed.tick(&bot);
    assert_eq!(f.notices, []);
    let biomes = &of(&f, p2::s::BIOMES)[0];
    assert_eq!(p2::decode_biomes(&inflate(&biomes[9..])).unwrap(), c.biomes);
}
