//! Map items (`Interests::MAPS`, [`crate::maps`]) on every version against the real clients:
//! the oracle's scripted map packets (`tests/golden/<version>/map_data.jsonl.gz`, `MapDump`:
//! bodies written by the real packet, the map state after the real network handler applied
//! them) go through the version's packet filter, its wire layer and the engine, and the map the
//! behaviour reads must be the client's: scale, lock / tracking flag, icons and the hash of the
//! 16384 colour bytes. Then the engine's own rules: the event list, a join forgets the maps, a
//! respawn keeps them, the cap, nothing kept without the interest.

use std::io::{BufRead, BufReader};

use super::tests::{Script, engine, join};
use super::*;
use crate::maps::{MAP_RGBA_LEN, MAX_MAPS, MapState};
use crate::version::ClientVersion;
use ghast_protocol::RawPacket;

/// Every version the client engine runs, with its golden directory.
const VERSIONS: &[(GameVersion, &str)] = &[
    (GameVersion::V1_8_9, "1.8.9"),
    (GameVersion::V1_12_2, "1.12.2"),
    (GameVersion::V1_16_5, "1.16.5"),
    (GameVersion::V26_1, "26.1"),
    (GameVersion::V26_2, "26.2"),
    #[cfg(feature = "v26_3")]
    (GameVersion::V26_3, "26.3"),
    #[cfg(feature = "v26_4")]
    (GameVersion::V26_4, "26.4"),
];

fn golden(dir: &str) -> Vec<serde_json::Value> {
    let path = format!(
        "{}/../../tests/golden/{dir}/map_data.jsonl.gz",
        env!("CARGO_MANIFEST_DIR")
    );
    let f = std::fs::File::open(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    BufReader::new(flate2::read::GzDecoder::new(f))
        .lines()
        .map(|l| serde_json::from_str(&l.unwrap()).unwrap())
        .collect()
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

/// The version's `map` packet id.
fn map_id(v: GameVersion) -> i32 {
    match v {
        GameVersion::V1_8_9 => ghast_protocol::v1_8::play::clientbound::id::MAP,
        GameVersion::V1_12_2 => ghast_protocol::v1_12_2::play::clientbound::id::MAP,
        GameVersion::V1_16_5 => ghast_protocol::v1_16_5::play::clientbound::id::MAP,
        GameVersion::V26_1 => ghast_protocol::v26_1::play::clientbound::id::MAP,
        #[cfg(feature = "v26_3")]
        GameVersion::V26_3 => ghast_protocol::v26_3::play::clientbound::id::MAP,
        #[cfg(feature = "v26_4")]
        GameVersion::V26_4 => ghast_protocol::v26_4::play::clientbound::id::MAP,
        _ => ghast_protocol::v26_2::play::clientbound::id::MAP,
    }
}

fn filter(v: GameVersion, interests: Interests) -> ghast_protocol::PacketFilter {
    match v {
        GameVersion::V1_8_9 => crate::version::V1_8::play_filter(interests),
        GameVersion::V1_12_2 => crate::version::V1_12_2::play_filter(interests),
        GameVersion::V1_16_5 => crate::version::V1_16_5::play_filter(interests),
        GameVersion::V26_1 => crate::version::V26_1::play_filter(interests),
        #[cfg(feature = "v26_3")]
        GameVersion::V26_3 => crate::version::V26_3::play_filter(interests),
        #[cfg(feature = "v26_4")]
        GameVersion::V26_4 => crate::version::V26_4::play_filter(interests),
        _ => crate::version::V26_2::play_filter(interests),
    }
}

/// Decodes `raw` with the version's wire layer and hands it to the engine.
fn feed(e: &mut Engine<Box<dyn Sim>>, raw: &RawPacket) {
    let v = e.core.opts.caps.version;
    let p = match v {
        GameVersion::V1_8_9 => crate::version::V1_8::decode_play(raw, &mut ()),
        GameVersion::V1_12_2 => {
            crate::version::V1_12_2::decode_play(raw, &mut crate::version::Wire1_12::default())
        }
        GameVersion::V1_16_5 => crate::version::V1_16_5::decode_play(raw, &mut ()),
        GameVersion::V26_1 => {
            crate::version::V26_1::decode_play(raw, &mut crate::version::Wire26_1::default())
        }
        #[cfg(feature = "v26_3")]
        GameVersion::V26_3 => {
            crate::version::V26_3::decode_play(raw, &mut crate::version::Wire26_3::default())
        }
        #[cfg(feature = "v26_4")]
        GameVersion::V26_4 => {
            crate::version::V26_4::decode_play(raw, &mut crate::version::Wire26_4::default())
        }
        _ => crate::version::V26_2::decode_play(raw, &mut crate::version::Wire26_2::default()),
    }
    .unwrap();
    e.handle(p.expect("the map packet decodes to an inbound"));
}

/// One behaviour tick: the changed map ids and the maps then.
fn tick(e: &mut Engine<Box<dyn Sim>>) -> (Vec<i32>, Option<crate::maps::Maps>) {
    let mut out = (Vec::new(), None);
    e.note_inbound(Instant::now());
    e.tick(
        &mut Script(|ctx: &mut TickContext<'_>| {
            out.0 = ctx.events().maps().to_vec();
            out.1 = ctx.maps().cloned();
        }),
        Instant::now(),
    );
    out
}

fn fnv(b: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &x in b {
        h ^= u64::from(x);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:x}")
}

fn map_engine(v: GameVersion) -> Engine<Box<dyn Sim>> {
    let mut e = engine(v);
    e.track_maps(true);
    join(&mut e);
    e
}

/// The map state against one golden `packet` line.
fn check(v: GameVersion, n: usize, m: &MapState, want: &serde_json::Value) {
    let ctx = format!("{v:?} packet {n}");
    assert_eq!(i64::from(m.id()), want["map"].as_i64().unwrap(), "{ctx}");
    assert_eq!(
        i64::from(m.scale()),
        want["scale"].as_i64().unwrap(),
        "{ctx}"
    );
    assert_eq!(
        m.tracking_position(),
        want["tracking"].as_bool().unwrap_or(false),
        "{ctx}"
    );
    assert_eq!(
        m.locked(),
        want["locked"].as_bool().unwrap_or(false),
        "{ctx}"
    );
    let icons = want["icons"].as_array().unwrap();
    assert_eq!(m.decorations().len(), icons.len(), "{ctx}");
    for (d, w) in m.decorations().iter().zip(icons) {
        assert_eq!(i64::from(d.kind), w["type"].as_i64().unwrap(), "{ctx}");
        assert_eq!(i64::from(d.x), w["x"].as_i64().unwrap(), "{ctx}");
        assert_eq!(i64::from(d.z), w["z"].as_i64().unwrap(), "{ctx}");
        assert_eq!(
            i64::from(d.rotation),
            w["rotation"].as_i64().unwrap(),
            "{ctx}"
        );
        assert_eq!(
            d.name.as_ref().map(crate::hud::Text::plain),
            w["name"].as_str().map(str::to_string),
            "{ctx}"
        );
        assert_eq!(
            d.kind_name,
            m.palette().decoration_name(d.kind),
            "{ctx}: kind name from the version's table"
        );
    }
    assert_eq!(
        fnv(m.colors()),
        want["colors_fnv"].as_str().unwrap(),
        "{ctx}: colour bytes"
    );
}

#[test]
fn oracle_map_packets_on_every_version() {
    for &(v, dir) in VERSIONS {
        let id = map_id(v);
        assert!(
            !filter(v, Interests::NONE).contains(id),
            "{v:?}: the map packet must be skipped before decoding without the interest"
        );
        assert!(
            filter(v, Interests::MAPS).contains(id),
            "{v:?}: MAPS lets it through"
        );
        let mut e = map_engine(v);
        let mut n = 0;
        for line in golden(dir) {
            if line["type"] != "packet" {
                continue;
            }
            let raw = RawPacket {
                id,
                body: unhex(line["body"].as_str().unwrap()).into(),
            };
            feed(&mut e, &raw);
            let (changed, maps) = tick(&mut e);
            let map = i32::try_from(line["map"].as_i64().unwrap()).unwrap();
            assert_eq!(changed, [map], "{v:?} packet {n}: the event names the map");
            let maps = maps.expect("maps kept with the interest");
            check(v, n, maps.get(map).expect("the map is kept"), &line);
            n += 1;
        }
        assert!(n >= 8, "{v:?}: {n} packets");
    }
}

#[test]
fn rgba_is_the_palette_per_pixel() {
    for &(v, dir) in VERSIONS {
        let mut e = map_engine(v);
        let line = golden(dir)
            .into_iter()
            .find(|l| l["type"] == "packet")
            .unwrap();
        feed(
            &mut e,
            &RawPacket {
                id: map_id(v),
                body: unhex(line["body"].as_str().unwrap()).into(),
            },
        );
        let (_, maps) = tick(&mut e);
        let maps = maps.unwrap();
        let m = maps.get(7).unwrap();
        let rgba = m.rgba();
        assert_eq!(rgba.len(), MAP_RGBA_LEN);
        let mut buf = vec![1u8; MAP_RGBA_LEN + 4];
        m.write_rgba(&mut buf);
        assert_eq!(&buf[..MAP_RGBA_LEN], &rgba[..], "{v:?}");
        assert_eq!(
            buf[MAP_RGBA_LEN..],
            [1, 1, 1, 1],
            "{v:?}: nothing past the map"
        );
        for (x, z) in [(0, 0), (1, 0), (0, 1), (127, 127), (64, 3)] {
            let i = x + z * 128;
            let argb = m.palette().argb(m.colors()[i], i);
            assert_eq!(m.argb_at(x, z), Some(argb));
            assert_eq!(m.color_at(x, z), Some(m.colors()[i]));
            assert_eq!(
                rgba[4 * i..4 * i + 4],
                [
                    (argb >> 16) as u8,
                    (argb >> 8) as u8,
                    argb as u8,
                    (argb >> 24) as u8
                ],
                "{v:?} pixel ({x}, {z})"
            );
        }
        assert_eq!(m.argb_at(128, 0), None);
        assert_eq!(m.color_at(0, 128), None);
    }
}

/// A map packet with only a 1 × 1 patch at (`x`, 0) of `color`: 1.8 layout.
fn small_1_8(map: i32, x: u8, color: u8) -> RawPacket {
    let mut body = Vec::new();
    let mut v = map as u32;
    loop {
        let b = (v & 0x7F) as u8;
        v >>= 7;
        if v == 0 {
            body.push(b);
            break;
        }
        body.push(b | 0x80);
    }
    // scale 0, no icons, width 1, height 1, x, z 0, one colour byte.
    body.extend_from_slice(&[0, 0, 1, 1, x, 0, 1, color]);
    RawPacket {
        id: map_id(GameVersion::V1_8_9),
        body: body.into(),
    }
}

#[test]
fn events_join_respawn_cap_and_interest() {
    let v = GameVersion::V1_8_9;
    // Without the interest nothing is kept even if a packet got through.
    let mut e = engine(v);
    join(&mut e);
    feed(&mut e, &small_1_8(3, 0, 4));
    let (changed, maps) = tick(&mut e);
    assert!(changed.is_empty() && maps.is_none());

    let mut e = map_engine(v);
    // Two packets for one map and one for another in one tick: each id once, in order.
    feed(&mut e, &small_1_8(3, 0, 4));
    feed(&mut e, &small_1_8(-9, 1, 5));
    feed(&mut e, &small_1_8(3, 2, 6));
    let (changed, maps) = tick(&mut e);
    assert_eq!(changed, [3, -9]);
    let maps = maps.unwrap();
    assert_eq!(maps.len(), 2);
    assert_eq!(maps.get(3).unwrap().colors()[..3], [4, 0, 6]);
    // A tick without packets has no events.
    assert!(tick(&mut e).0.is_empty());

    // A respawn keeps the maps; a join forgets them.
    e.handle(Inbound::Respawn {
        dimension: "-1".into(),
        game_mode: GameMode::Survival,
        keep: 0,
    });
    // (The behaviour is on hold until the respawn's position: read the core.)
    assert_eq!(
        e.core.maps.as_deref().unwrap().len(),
        2,
        "respawn keeps the maps"
    );
    join(&mut e);
    assert!(tick(&mut e).1.unwrap().is_empty(), "a join starts empty");

    // The cap: the map updated longest ago makes room.
    for i in 0..MAX_MAPS as i32 {
        feed(&mut e, &small_1_8(i, 0, 4));
    }
    feed(&mut e, &small_1_8(0, 1, 4)); // map 0 is the newest now
    feed(&mut e, &small_1_8(1000, 0, 4));
    let maps = tick(&mut e).1.unwrap();
    assert_eq!(maps.len(), MAX_MAPS);
    assert!(maps.get(1).is_none(), "map 1 was updated longest ago");
    assert!(maps.get(0).is_some() && maps.get(1000).is_some());

    // Switching the interest off frees the maps.
    e.track_maps(false);
    assert!(tick(&mut e).1.is_none());
}

/// A 1.12.2 map packet with only a 1 × 1 patch at (`x`, 0) of `color`.
fn small_1_12(map: i32, x: u8, color: u8) -> RawPacket {
    let mut p = small_1_8(map, x, color);
    let mut body = p.body.to_vec();
    // After the id (one byte here) and the scale: the tracking flag.
    assert!((0..128).contains(&map));
    body.insert(2, 0);
    p.body = body.into();
    p.id = map_id(GameVersion::V1_12_2);
    p
}

/// [`tick`] plus the tick's [`TickEvents::maps_evicted`].
fn tick_evicted(e: &mut Engine<Box<dyn Sim>>) -> (Vec<i32>, Option<crate::maps::Maps>, usize) {
    let mut out = (Vec::new(), None, 0);
    e.note_inbound(Instant::now());
    e.tick(
        &mut Script(|ctx: &mut TickContext<'_>| {
            out.0 = ctx.events().maps().to_vec();
            out.1 = ctx.maps().cloned();
            out.2 = ctx.events().maps_evicted();
        }),
        Instant::now(),
    );
    out
}

/// An engine keeping at most `limit` maps.
fn limited(v: GameVersion, limit: usize) -> Engine<Box<dyn Sim>> {
    let mut e = engine(v);
    e.core.opts.max_maps = limit;
    e.track_maps(true);
    join(&mut e);
    e
}

/// A filled map showing map `id` (1.8 / 1.12: item 358, the damage is the id).
fn filled_map(v: GameVersion, id: i16) -> ghast_inventory::Stack {
    let s = ghast_inventory::Stack::new(358, 1, id);
    assert_eq!(s.map_id(inv_version(v)), Some(i32::from(id)));
    s
}

fn inv_version(v: GameVersion) -> ghast_inventory::Version {
    match v {
        GameVersion::V1_8_9 => ghast_inventory::Version::V1_8,
        _ => ghast_inventory::Version::V1_12,
    }
}

#[test]
fn held_maps_are_never_dropped_and_drops_are_counted() {
    // 1.8.9: the main hand (hotbar 0 = window slot 36).
    let v = GameVersion::V1_8_9;
    let mut e = limited(v, 4);
    assert_eq!(e.core.maps.as_deref().unwrap().limit(), 4);
    e.core.inv.on_set_slot(0, 36, Some(filled_map(v, 1)));
    // The captcha map is drawn once, then a wall of map art streams in.
    feed(&mut e, &small_1_8(1, 0, 9));
    for id in 10..30 {
        feed(&mut e, &small_1_8(id, 0, 4));
    }
    let (changed, maps, evicted) = tick_evicted(&mut e);
    let maps = maps.unwrap();
    assert_eq!(maps.len(), 4);
    assert_eq!(
        maps.get(1).unwrap().color_at(0, 0),
        Some(9),
        "the held map stays"
    );
    assert!(maps.get(27).is_some() && maps.get(28).is_some() && maps.get(29).is_some());
    // 21 maps arrived, 4 are kept: 17 drops; the list names only kept maps.
    assert_eq!(evicted, 17);
    assert_eq!(changed, [1, 27, 28, 29]);
    let (changed, _, evicted) = tick_evicted(&mut e);
    assert!(changed.is_empty());
    assert_eq!(evicted, 0);

    // 1.12.2: the off hand (window slot 45) as well.
    let v = GameVersion::V1_12_2;
    let mut e = limited(v, 3);
    e.core.inv.on_set_slot(0, 36, Some(filled_map(v, 1)));
    e.core.inv.on_set_slot(0, 45, Some(filled_map(v, 2)));
    feed(&mut e, &small_1_12(1, 0, 7));
    feed(&mut e, &small_1_12(2, 0, 8));
    for id in 10..20 {
        feed(&mut e, &small_1_12(id, 0, 4));
    }
    let (changed, maps) = tick(&mut e);
    let maps = maps.unwrap();
    assert_eq!(maps.len(), 3);
    assert_eq!(maps.get(1).unwrap().color_at(0, 0), Some(7));
    assert_eq!(maps.get(2).unwrap().color_at(0, 0), Some(8));
    assert!(maps.get(19).is_some());
    assert_eq!(changed, [1, 2, 19]);
    // A limit under three is raised to three.
    assert_eq!(limited(v, 0).core.maps.as_deref().unwrap().limit(), 3);
}

/// A server may send any number of map ids: a packet's work is a search of the store and of the
/// changed list, so it stays the same as long as neither grows with the ids seen (no clock here:
/// a time limit fails on a busy machine).
#[test]
fn a_flood_of_map_ids_keeps_the_changed_list_bounded() {
    let v = GameVersion::V1_8_9;
    let mut e = map_engine(v);
    // 50 000 distinct ids in one tick: the list never holds more than the store, which stays at
    // its limit.
    for id in 0..50_000 {
        feed(&mut e, &small_1_8(id, 0, 4));
        let more = &e.core.pending.more;
        let stored = e.core.maps.as_deref().unwrap().len();
        assert!(stored <= MAX_MAPS, "{id}: {stored}");
        assert!(more.maps.len() <= MAX_MAPS, "{id}: {}", more.maps.len());
    }
    let (changed, maps) = tick(&mut e);
    let maps = maps.unwrap();
    assert_eq!(maps.len(), MAX_MAPS);
    // The last 64 ids, each once, in arrival order; every one is kept.
    let want: Vec<i32> = (50_000 - MAX_MAPS as i32..50_000).collect();
    assert_eq!(changed, want);
    assert!(changed.iter().all(|&id| maps.get(id).is_some()));
}

#[test]
fn hostile_patches_stop_at_the_map_end() {
    let v = GameVersion::V1_8_9;
    let mut e = map_engine(v);
    // A 2 × 2 patch at (127, 127): vanilla writes (127, 127), then index 16384 throws.
    let body = vec![5, 0, 0, 2, 2, 127, 127, 4, 8, 9, 10, 11];
    feed(
        &mut e,
        &RawPacket {
            id: map_id(v),
            body: body.into(),
        },
    );
    let maps = tick(&mut e).1.unwrap();
    let m = maps.get(5).unwrap();
    assert_eq!(m.color_at(127, 127), Some(8));
    assert_eq!(m.colors().iter().filter(|&&c| c != 0).count(), 1);
    // A body that does not parse changes nothing.
    feed(
        &mut e,
        &RawPacket {
            id: map_id(v),
            body: vec![6, 0, 0, 1, 1].into(),
        },
    );
    let (changed, maps) = tick(&mut e);
    assert!(changed.is_empty());
    assert!(maps.unwrap().get(6).is_none());
}
