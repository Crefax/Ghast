//! Unit tests of the modern tracker.

use super::*;

/// The client motion of the motion types stays bounded: entries go when the entity is
/// removed, respawned under its id or has run out, however many come and go.
#[test]
fn client_motions_stay_bounded() {
    use bytes::BufMut;
    use ghast_protocol::codec::McWrite as _;
    let pig = data::entity_by_name("pig").unwrap().id;
    static TYPES: std::sync::OnceLock<[u16; 1]> = std::sync::OnceLock::new();
    let types = TYPES.get_or_init(|| [pig]);
    let mut t = Tracker::new(Config::default().with_motion_types(types));
    for x in -2..=2 {
        for z in -2..=2 {
            let mut b = bytes::BytesMut::new();
            b.put_i32(x);
            b.put_i32(z);
            t.apply_body(id::MAP_CHUNK, &b.freeze()).unwrap();
        }
    }
    let spawn = |t: &mut Tracker, eid: i32| {
        let mut b = bytes::BytesMut::new();
        b.put_varint(eid);
        b.put_u128(0x7000 + eid as u128);
        b.put_varint(i32::from(pig));
        for v in [f64::from(eid % 20), 64.0, 0.5] {
            b.put_f64(v);
        }
        LpVec3::from_vec3([0.2, -0.0784, 0.1]).write(&mut b);
        b.put_slice(&[0, 0, 0]);
        b.put_varint(0);
        t.apply_body(id::SPAWN_ENTITY, &b.freeze()).unwrap();
    };
    let remove = |t: &mut Tracker, ids: &[i32]| {
        let mut b = bytes::BytesMut::new();
        b.put_varint(ids.len() as i32);
        for &i in ids {
            b.put_varint(i);
        }
        t.apply_body(id::ENTITY_DESTROY, &b.freeze()).unwrap();
    };
    for round in 0..50 {
        let ids: Vec<i32> = (0..100).map(|k| 10 + round * 100 + k).collect();
        for &i in &ids {
            spawn(&mut t, i);
        }
        // Some respawn under the same id, some are pushed.
        for &i in ids.iter().step_by(7) {
            spawn(&mut t, i);
            t.push_motion(i, [0.05, 0.05]);
        }
        assert!(t.store.motions.len() <= 100, "{}", t.store.motions.len());
        t.tick();
        remove(&mut t, &ids[..50]);
        assert!(t.store.motions.len() <= 50);
        remove(&mut t, &ids[50..]);
        assert!(t.store.motions.is_empty());
    }
    // Left alone, a motion runs out and its entry goes.
    spawn(&mut t, 1);
    for _ in 0..400 {
        t.tick();
    }
    assert!(t.store.motions.is_empty());
    assert_eq!(t.client_motion(1), Some([0.0; 3]));
}

#[test]
fn java_round_and_delta_codec() {
    assert_eq!(jround(2.5), 3);
    assert_eq!(jround(-2.5), -2);
    assert_eq!(jround(-2.500_000_1), -3);
    assert_eq!(jround(0.499_999_999_999_999_94), 0);
    assert_eq!(jround(f64::NAN), 0);
    assert_eq!(jround(-0.5), 0);
    assert_eq!(jround(-0.500_000_000_000_000_1), -1);
    assert_eq!(jround(1e300), i64::MAX);
    assert_eq!(jround(-4.5e15 - 1.0), -4_500_000_000_000_001);
    for i in -2000..2000 {
        let x = f64::from(i) * 0.137_5 + 1e-3 * f64::from(i % 7);
        assert_eq!(jround(x), (x + 0.5).floor() as i64, "{x}");
        assert_eq!(mth_floor(x), x.floor() as i32, "{x}");
    }
    let b = [1.0 / 3.0, -7.25, 1e-9];
    assert_eq!(decode_delta(b, [0; 3]), b);
    let d = decode_delta(b, [4096, 0, -1]);
    assert_eq!(d[0], (1365.0 + 4096.0) / 4096.0);
    assert_eq!(d[1].to_bits(), b[1].to_bits());
    assert_eq!(d[2], -1.0 / 4096.0);
}

fn varint(out: &mut Vec<u8>, v: i32) {
    let mut v = v as u32;
    loop {
        if v < 0x80 {
            out.push(v as u8);
            return;
        }
        out.push((v as u8 & 0x7F) | 0x80);
        v >>= 7;
    }
}

/// Spawns `eid` (type `ty`) and sends it `entries` as one metadata packet.
fn spawn_with(t: &mut Tracker, eid: i32, ty: u16, entries: &[u8]) {
    let mut b = Vec::new();
    varint(&mut b, eid);
    b.extend_from_slice(&(0x1000_u128 + eid as u128).to_be_bytes());
    varint(&mut b, i32::from(ty));
    for c in [0.5, 64.0, 0.5_f64] {
        b.extend_from_slice(&c.to_be_bytes());
    }
    b.extend_from_slice(&[0, 0, 0, 0]); // zero LpVec3, pitch, yaw, head
    varint(&mut b, 0);
    let spawned = t.apply_body(id::SPAWN_ENTITY, &Bytes::from(b)).unwrap();
    assert_eq!(spawned, Applied::Changed);
    let mut m = Vec::new();
    varint(&mut m, eid);
    m.extend_from_slice(entries);
    m.push(0xFF);
    assert_eq!(
        t.apply_body(id::ENTITY_METADATA, &Bytes::from(m)).unwrap(),
        Applied::Changed
    );
}

/// The map an item frame shows (`ItemFrame.getFramedMapId`: the stack's `map_id` component)
/// and its rotation: set at spawn, changed to another map, a stack without the component, an
/// emptied frame; with and without the metadata store (the map id is kept without it).
#[test]
fn framed_map_id_and_rotation() {
    let frame = data::entity_by_name("item_frame").unwrap().id;
    let glow = data::entity_by_name("glow_item_frame").unwrap().id;
    let zombie = data::entity_by_name("zombie").unwrap().id;
    let map_id = proto::types::SlotComponentType::MAP_ID.0;
    // A stack of one `item` with one added component: map_id = `id`.
    let map_stack = |item: i32, id: i32| {
        let mut b = vec![meta::FRAME_ITEM, 7, 1];
        varint(&mut b, item);
        b.extend_from_slice(&[1, 0]);
        varint(&mut b, map_id);
        varint(&mut b, id);
        b
    };
    let send = |t: &mut Tracker, eid: i32, entries: &[u8]| {
        let mut m = Vec::new();
        varint(&mut m, eid);
        m.extend_from_slice(entries);
        m.push(0xFF);
        t.apply_body(id::ENTITY_METADATA, &Bytes::from(m)).unwrap();
    };
    // The item does not matter to the client (`has(MAP_ID)`); a server sends filled maps.
    let filled_map = 2;
    for metadata in [true, false] {
        let mut t = Tracker::new(Config::default().with_metadata(metadata));
        let mut first = map_stack(filled_map, 300);
        // ItemFrame.DATA_ROTATION (index 10, VarInt): 5.
        first.extend_from_slice(&[10, 1, 5]);
        spawn_with(&mut t, 9, frame, &first);
        let f = t.get(9).unwrap();
        assert_eq!(f.framed_map(), Some(300));
        assert_eq!(f.frame_rotation(), metadata.then_some(5));
        // Spawn data 0: facing down.
        assert_eq!(f.frame_facing(), Some(0));
        // The map id lives in a field item entities use for their count: not a count here.
        assert_eq!(item_count(f), 0);
        // Another map (any item with the component counts).
        send(&mut t, 9, &map_stack(1, 7));
        assert_eq!(t.get(9).unwrap().framed_map(), Some(7));
        // A stack without the component.
        send(&mut t, 9, &[meta::FRAME_ITEM, 7, 5, 1, 0, 0]);
        assert_eq!(t.get(9).unwrap().framed_map(), None);
        // A map again, then the frame emptied.
        send(&mut t, 9, &map_stack(filled_map, 0));
        assert_eq!(t.get(9).unwrap().framed_map(), Some(0));
        send(&mut t, 9, &[meta::FRAME_ITEM, 7, 0]);
        assert_eq!(t.get(9).unwrap().framed_map(), None);
        // A glow item frame is a frame too; a zombie never shows a map.
        spawn_with(&mut t, 10, glow, &map_stack(filled_map, 12));
        assert_eq!(t.get(10).unwrap().framed_map(), Some(12));
        let mut health = vec![9, 3];
        health.extend_from_slice(&20.0_f32.to_be_bytes());
        spawn_with(&mut t, 11, zombie, &health);
        let z = t.get(11).unwrap();
        assert_eq!(
            (z.framed_map(), z.frame_rotation(), z.frame_facing()),
            (None, None, None)
        );
    }
}

/// Pins what one tracked entity costs (map slot + heap) so a change cannot silently grow
/// it. A player with what a server sends at spawn (health, skin parts), a zombie with its
/// health.
#[test]
fn bytes_per_tracked_entity() {
    // Health (index 9, float 20.0) and the skin parts byte (index 16).
    let mut player = vec![9, 3];
    player.extend_from_slice(&20.0_f32.to_be_bytes());
    player.extend_from_slice(&[16, 0, 0x7F]);
    let mut zombie = vec![9, 3];
    zombie.extend_from_slice(&20.0_f32.to_be_bytes());
    let mut t = Tracker::new(Config::default().with_player_list(false));
    spawn_with(&mut t, 10, data::PLAYER, &player);
    let ty = |n| data::entity_by_name(n).unwrap().id;
    spawn_with(&mut t, 11, ty("zombie"), &zombie);
    let slot = std::mem::size_of::<(i32, Entity)>();
    let p = t.get(10).unwrap();
    let z = t.get(11).unwrap();
    assert_eq!(p.metadata().len(), 2);
    let (pb, zb) = (slot + p.heap_bytes(), slot + z.heap_bytes());
    eprintln!(
        "slot {slot} B; player {pb} B ({} heap), zombie {zb} B ({} heap)",
        p.heap_bytes(),
        z.heap_bytes()
    );
    // 0.4.3: slot 240 B, metadata block 448 B (four-entry capacity), state 120 B: 808 B.
    // 0.4.8: + 8 B (the client view's pointer). 0.6.2: state + 8 B (`yHeadRotO` / `xRotO`).
    assert!(slot <= 184, "{slot}");
    assert!(pb <= 536, "player {pb}");
    assert!(zb <= 424, "zombie {zb}");
    // Without the metadata store (`Config::metadata` off): slot and state only.
    let mut t = Tracker::new(
        Config::default()
            .with_player_list(false)
            .with_metadata(false),
    );
    spawn_with(&mut t, 10, data::PLAYER, &player);
    let p = t.get(10).unwrap();
    assert!(p.metadata().is_empty());
    let lean = slot + p.heap_bytes();
    eprintln!("without the metadata store: player {lean} B");
    assert!(lean <= 312, "player {lean}");
}

fn destroy(t: &mut Tracker, ids: &[i32]) {
    let mut b = Vec::new();
    varint(&mut b, ids.len() as i32);
    for &id in ids {
        varint(&mut b, id);
    }
    t.apply_body(id::ENTITY_DESTROY, &Bytes::from(b)).unwrap();
}

/// A steady crowd with fresh ids does not grow the tables (deletion markers would double
/// them), and a crowd that leaves gives the memory back.
#[test]
fn tables_follow_the_live_crowd() {
    let zombie = data::entity_by_name("zombie").unwrap().id;
    let mut t = Tracker::new(Config::default().with_metadata(false));
    for x in -2..=2 {
        for z in -2..=2 {
            t.mark_column_loaded(x, z);
        }
    }
    let health = [9, 3, 0x41, 0xA0, 0, 0];
    for id in 0..150 {
        spawn_with(&mut t, 100 + id, zombie, &health);
    }
    for id in 150..6000 {
        spawn_with(&mut t, 100 + id, zombie, &health);
        destroy(&mut t, &[100 + id - 150]);
        if id % 97 == 0 {
            t.tick();
        }
    }
    t.tick();
    assert_eq!(t.len(), 150);
    assert!(t.map.capacity() <= 224, "entity map {}", t.map.capacity());
    assert!(
        t.order.capacity() <= 224,
        "tick order {}",
        t.order.capacity()
    );
    for id in 6000..8000 {
        spawn_with(&mut t, 100 + id, zombie, &health);
    }
    let gone: Vec<i32> = (5850..7899).map(|i| 100 + i).collect();
    destroy(&mut t, &gone);
    t.tick();
    assert_eq!(t.len(), 101);
    assert!(t.map.capacity() <= 224, "entity map {}", t.map.capacity());
    assert!(
        t.order.capacity() <= 224,
        "tick order {}",
        t.order.capacity()
    );
}

/// Typed metadata: the baby flag (the type's own entry, kept without the store), an item
/// frame's item (index 9) and the custom name's text component as text.
#[test]
fn baby_frame_item_and_name() {
    let zombie = data::entity_type(data::entity_by_name("zombie").unwrap().id).unwrap();
    let skeleton = data::entity_by_name("skeleton").unwrap().id;
    let frame = data::entity_by_name("item_frame").unwrap().id;
    let baby = zombie.baby_meta.unwrap();
    // custom name: present, NBT string tag "Tiny".
    let name = [2, 6, 1, 8, 0, 4, b'T', b'i', b'n', b'y'];
    for metadata in [true, false] {
        let mut t = Tracker::new(Config::default().with_metadata(metadata));
        let mut entries = vec![baby, 8, 1];
        entries.extend_from_slice(&name);
        spawn_with(&mut t, 7, zombie.id, &entries);
        if metadata {
            // A skeleton has no baby entry: a boolean at that index is something else.
            spawn_with(&mut t, 8, skeleton, &[baby, 8, 1]);
            let s = t.get(8).unwrap();
            assert!(!is_baby(s) && !s.is_baby());
        }
        let z = t.get(7).unwrap();
        assert!(is_baby(z) && z.is_baby());
        let text = metadata.then(|| "Tiny".to_owned());
        assert_eq!(custom_name_text(z), text);
        assert_eq!(z.custom_name_text(), text);
        // An item frame holding 5 of item 1.
        spawn_with(&mut t, 9, frame, &[meta::FRAME_ITEM, 7, 5, 1, 0, 0]);
        let f = t.get(9).unwrap();
        assert_eq!(
            frame_item(f).map(|s| (s.id, s.count)),
            metadata.then_some((1, 5))
        );
        assert!(frame_item(t.get(7).unwrap()).is_none());
    }
}

/// `/tick freeze`: the level's entities (not players) stop ticking and the game time stops;
/// `/tick step 2` runs two ticks, `/tick unfreeze` all again.
#[test]
fn a_frozen_level_ticks_only_players() {
    use bytes::BufMut;
    let zombie = data::entity_by_name("zombie").unwrap().id;
    let mut t = Tracker::new(Config::default());
    for x in -2..=2 {
        for z in -2..=2 {
            let mut b = bytes::BytesMut::new();
            b.put_i32(x);
            b.put_i32(z);
            t.apply_body(id::MAP_CHUNK, &b.freeze()).unwrap();
        }
    }
    spawn_with(&mut t, 7, zombie, &[9, 3, 0x41, 0xA0, 0, 0]);
    let state = |t: &mut Tracker, frozen: bool| {
        let mut b = bytes::BytesMut::new();
        b.put_f32(20.0);
        b.put_u8(u8::from(frozen));
        t.apply_body(id::SET_TICKING_STATE, &b.freeze()).unwrap();
    };
    let step = |t: &mut Tracker, n: i32| {
        let mut b = Vec::new();
        varint(&mut b, n);
        t.apply_body(id::STEP_TICK, &Bytes::from(b)).unwrap();
    };
    // A head turn to 90 degrees over 3 ticks.
    let turn = |t: &mut Tracker| {
        let mut b = Vec::new();
        varint(&mut b, 7);
        b.push(64);
        t.apply_body(id::ENTITY_HEAD_ROTATION, &Bytes::from(b))
            .unwrap();
    };
    let head = |t: &Tracker| t.get(7).unwrap().head_yaw();
    state(&mut t, true);
    turn(&mut t);
    let time = t.game_time;
    t.tick();
    assert_eq!((head(&t), t.game_time), (0.0, time), "frozen");
    step(&mut t, 2);
    t.tick();
    assert_eq!((head(&t), t.game_time), (30.0, time + 1), "first step");
    t.tick();
    assert_eq!((head(&t), t.game_time), (60.0, time + 2), "second step");
    t.tick();
    assert_eq!((head(&t), t.game_time), (60.0, time + 2), "frozen again");
    state(&mut t, false);
    t.tick();
    assert_eq!((head(&t), t.game_time), (90.0, time + 3), "running");
}

/// `alive` follows the health with the metadata store off; the store stays empty.
#[test]
fn alive_without_metadata_store() {
    let zombie = data::entity_by_name("zombie").unwrap().id;
    let mut t = Tracker::new(Config::default().with_metadata(false));
    spawn_with(&mut t, 7, zombie, &[9, 3, 0x41, 0xA0, 0, 0]); // 20.0
    assert!(alive(t.get(7).unwrap()));
    let mut zero = vec![9, 3];
    zero.extend_from_slice(&0.0_f32.to_be_bytes());
    let mut m = Vec::new();
    varint(&mut m, 7);
    m.extend_from_slice(&zero);
    m.push(0xFF);
    t.apply_body(id::ENTITY_METADATA, &Bytes::from(m)).unwrap();
    let e = t.get(7).unwrap();
    assert!(!alive(e));
    assert_eq!(health(e), None);
    assert!(e.metadata().is_empty());
    let mut t = Tracker::new(Config::default());
    spawn_with(&mut t, 7, zombie, &zero);
    assert!(!alive(t.get(7).unwrap()));
    assert_eq!(health(t.get(7).unwrap()), Some(0.0));
}

fn mc_string(out: &mut Vec<u8>, v: &str) {
    varint(out, v.len() as i32);
    out.extend_from_slice(v.as_bytes());
}

/// `player_info` adding `(uuid, name, game mode)` entries (actions: add player, game mode).
fn tab_add(t: &mut Tracker, entries: &[(u128, &str, i32)]) {
    let mut b = vec![0b101];
    varint(&mut b, entries.len() as i32);
    for &(u, name, gm) in entries {
        b.extend_from_slice(&u.to_be_bytes());
        mc_string(&mut b, name);
        varint(&mut b, 0); // no properties
        varint(&mut b, gm);
    }
    t.apply_body(id::PLAYER_INFO, &Bytes::from(b)).unwrap();
}

fn tab_game_mode(t: &mut Tracker, u: u128, gm: i32) {
    let mut b = vec![0b100];
    varint(&mut b, 1);
    b.extend_from_slice(&u.to_be_bytes());
    varint(&mut b, gm);
    t.apply_body(id::PLAYER_INFO, &Bytes::from(b)).unwrap();
}

fn tab_remove(t: &mut Tracker, u: u128) {
    let mut b = Vec::new();
    varint(&mut b, 1);
    b.extend_from_slice(&u.to_be_bytes());
    t.apply_body(id::PLAYER_REMOVE, &Bytes::from(b)).unwrap();
}

/// What the entity and tab-list accessors answer, for comparing two trackers.
fn tab_view(t: &Tracker) -> Vec<String> {
    let mut v = vec![format!("len {} tab {}", t.len(), t.tab_len())];
    for id in [10, 11, 12, 13] {
        v.push(match t.get(id) {
            Some(e) => format!(
                "{id}: name {:?} sb {:?} gm {:?} spec {} pick {} ground {}",
                t.player_name(id),
                t.scoreboard_name(e),
                t.game_mode(e),
                t.is_spectator(e),
                t.pickable(e),
                e.on_ground()
            ),
            None => format!("{id}: none"),
        });
    }
    for u in [0x100A_u128, 0x100B, 0x100C, 0x100D] {
        let u = uuid::Uuid::from_u128(u);
        v.push(format!(
            "{u}: {:?} {:?}",
            t.tab_name(&u),
            t.tab_game_mode(&u)
        ));
    }
    v
}

/// The names-only tab list answers every entity question the full list answers.
#[test]
fn names_only_tab_list_matches_the_full_one() {
    let long = "a_very_long_offline_mode_name_x";
    let full = Config::default().with_metadata(false);
    let lite = full.with_player_list(false).with_player_names(true);
    let mut views = Vec::new();
    for config in [full, lite] {
        let mut t = Tracker::new(config);
        assert!(t.wants(id::PLAYER_INFO) && t.wants(id::PLAYER_REMOVE));
        tab_add(&mut t, &[(0x100A, "Alice", 0), (0x100B, long, 1)]);
        spawn_with(&mut t, 10, data::PLAYER, &[]);
        spawn_with(&mut t, 11, data::PLAYER, &[]);
        // No tab entry: vanilla refuses the spawn.
        let mut b = Vec::new();
        varint(&mut b, 12);
        b.extend_from_slice(&0x100C_u128.to_be_bytes());
        varint(&mut b, i32::from(data::PLAYER));
        b.extend_from_slice(&[0; 28]);
        varint(&mut b, 0);
        t.apply_body(id::SPAWN_ENTITY, &Bytes::from(b)).unwrap();
        let mut steps = vec![tab_view(&t)];
        tab_game_mode(&mut t, 0x100A, 3);
        t.tick();
        steps.push(tab_view(&t));
        tab_remove(&mut t, 0x100A);
        tab_remove(&mut t, 0x100B);
        steps.push(tab_view(&t));
        // A new entry with the same UUID: the entity keeps its profile and old entry.
        tab_add(&mut t, &[(0x100A, "Bob", 0)]);
        t.tick();
        steps.push(tab_view(&t));
        views.push(steps);
    }
    for (a, b) in views[0].iter().zip(&views[1]) {
        assert_eq!(a, b);
    }
    let s = &views[1];
    assert!(s[0][3].contains("12: none"), "{:?}", s[0]);
    assert!(s[1][1].contains("spec true pick false"), "{:?}", s[1]);
    assert!(
        s[2][1].contains("sb Some(\"Alice\") gm Some(3)"),
        "{:?}",
        s[2]
    );
    assert!(s[2][2].contains(long), "{:?}", s[2]);
    assert!(
        s[3][1].contains("name Some(\"Bob\") sb Some(\"Alice\") gm Some(3)"),
        "{:?}",
        s[3]
    );
}

/// Bytes per names-only tab entry (map slot, with the table's spare room at 100 entries).
#[test]
fn bytes_per_names_only_tab_entry() {
    let slot = std::mem::size_of::<(uuid::Uuid, crate::store::TabLite)>();
    let full = std::mem::size_of::<(uuid::Uuid, PlayerInfo)>();
    let mut t = Tracker::new(
        Config::default()
            .with_player_list(false)
            .with_player_names(true),
    );
    let names: Vec<String> = (0..100).map(|i| format!("Player_{i:04}")).collect();
    let entries: Vec<(u128, &str, i32)> = names
        .iter()
        .enumerate()
        .map(|(i, n)| (0x5000 + i as u128, n.as_str(), 0))
        .collect();
    tab_add(&mut t, &entries);
    assert_eq!(t.tab_len(), 100);
    assert!(t.store.long_names.is_empty() && t.store.players.is_empty());
    let buckets = (t.store.lite.capacity() * 8 / 7).next_power_of_two();
    let per = (buckets * (slot + 1) + 16) / 100;
    eprintln!(
        "names-only slot {slot} B (full list slot {full} B + heap), {per} B per entry at 100"
    );
    assert!(slot <= 48, "{slot}");
    assert!(per <= 64, "{per}");
}

#[test]
fn tick_order_renumbers_without_reordering() {
    let mut t = Tracker::new(Config::default());
    for id in [5, 3, 9] {
        t.start_ticking(id);
    }
    t.next_seq = u32::MAX - 2;
    t.start_ticking(1);
    t.start_ticking(7); // takes the last number: renumbers after
    let mut v: Vec<(u32, i32)> = t.order.iter().map(|(&i, &q)| (q, i)).collect();
    v.sort_unstable();
    assert_eq!(v, [(1, 5), (2, 3), (3, 9), (4, 1), (5, 7)]);
    t.start_ticking(3); // a member keeps its place
    assert_eq!(t.order[&3], 2);
}

#[test]
fn block_pos_unpacks() {
    let pack =
        |x: i64, y: i64, z: i64| ((x & 0x3FF_FFFF) << 38) | ((z & 0x3FF_FFFF) << 12) | (y & 0xFFF);
    assert_eq!(block_pos(pack(-5, 70, 123)), [-5, 70, 123]);
    assert_eq!(
        block_pos(pack(30_000_000, -64, -30_000_000)),
        [30_000_000, -64, -30_000_000]
    );
}

/// Passengers sit on their vehicle after each tick (the vehicle's passenger point),
/// tick after it, and the store's rider count follows mounts, dismounts and removals.
#[test]
fn passengers_are_seated_and_counted() {
    use bytes::BufMut;
    use ghast_protocol::codec::McWrite as _;
    let pig = data::entity_by_name("pig").unwrap();
    let mut t = Tracker::new(Config::default());
    for x in -2..=2 {
        for z in -2..=2 {
            let mut b = bytes::BytesMut::new();
            b.put_i32(x);
            b.put_i32(z);
            t.apply_body(id::MAP_CHUNK, &b.freeze()).unwrap();
        }
    }
    let spawn = |t: &mut Tracker, eid: i32, x: f64| {
        let mut b = bytes::BytesMut::new();
        b.put_varint(eid);
        b.put_u128(0x7000 + eid as u128);
        b.put_varint(i32::from(pig.id));
        for v in [x, 64.0, 0.5] {
            b.put_f64(v);
        }
        LpVec3::from_vec3([0.0; 3]).write(&mut b);
        b.put_slice(&[0, 0, 0]);
        b.put_varint(0);
        t.apply_body(id::SPAWN_ENTITY, &b.freeze()).unwrap();
    };
    let ride = |t: &mut Tracker, v: i32, ids: &[i32]| {
        let mut b = bytes::BytesMut::new();
        b.put_varint(v);
        b.put_varint(ids.len() as i32);
        for &i in ids {
            b.put_varint(i);
        }
        t.apply_body(id::SET_PASSENGERS, &b.freeze()).unwrap();
    };
    let count = |t: &Tracker| t.store.map.values().filter(|e| e.rides()).count() as u32;
    for (id, x) in [(10, 3.5), (11, 9.5), (12, -4.5)] {
        spawn(&mut t, id, x);
    }
    ride(&mut t, 10, &[11]);
    ride(&mut t, 11, &[12]);
    assert_eq!((t.store.riders, count(&t)), (2, 2));
    t.tick();
    let td = data::entity_type(pig.id).unwrap();
    // The pig's passenger point from the jar (its vehicle point is at its feet).
    let seat = td.seat_points("default", 0).unwrap();
    assert_eq!(seat.vehicle, [0.0; 3]);
    let h = seat.passenger[0][1];
    assert_eq!(t.get(11).unwrap().position(), [3.5, 64.0 + h, 0.5]);
    assert_eq!(t.get(12).unwrap().position(), [3.5, 64.0 + 2.0 * h, 0.5]);
    // A vehicle the client moved seats its passengers at once.
    assert!(t.client_moved(10, [5.5, 64.0, 0.5], 0.0, 0.0, true));
    assert_eq!(t.get(12).unwrap().position(), [5.5, 64.0 + 2.0 * h, 0.5]);
    ride(&mut t, 10, &[]);
    assert_eq!((t.store.riders, count(&t)), (1, 1));
    let mut b = bytes::BytesMut::new();
    b.put_varint(1);
    b.put_varint(11);
    t.apply_body(id::ENTITY_DESTROY, &b.freeze()).unwrap();
    assert_eq!((t.store.riders, count(&t)), (0, 0));
    // A dismounted entity stays where it was seated.
    assert_eq!(t.get(12).unwrap().position(), [5.5, 64.0 + 2.0 * h, 0.5]);
}

/// Boats and rafts seat their passengers at their own ride height (a third of a boat's
/// height, 8/9 of a raft's), not at the jar's passenger point; chest boats 0.15 ahead, two
/// passengers 0.2 ahead / 0.6 behind (an animal 0.2 further ahead). Minecarts seat villagers
/// and wandering traders on their origin.
#[test]
fn boats_rafts_and_minecarts_seat_their_own_way() {
    use bytes::BufMut;
    use ghast_protocol::codec::McWrite as _;
    let mut t = Tracker::new(Config::default());
    for x in -2..=2 {
        for z in -2..=2 {
            let mut b = bytes::BytesMut::new();
            b.put_i32(x);
            b.put_i32(z);
            t.apply_body(id::MAP_CHUNK, &b.freeze()).unwrap();
        }
    }
    let spawn = |t: &mut Tracker, eid: i32, name: &str, x: f64| {
        let ty = data::entity_by_name(name).unwrap();
        let mut b = bytes::BytesMut::new();
        b.put_varint(eid);
        b.put_u128(0x7000 + eid as u128);
        b.put_varint(i32::from(ty.id));
        for v in [x, -60.0, 0.5] {
            b.put_f64(v);
        }
        LpVec3::from_vec3([0.0; 3]).write(&mut b);
        b.put_slice(&[0, 0, 0]);
        b.put_varint(0);
        t.apply_body(id::SPAWN_ENTITY, &b.freeze()).unwrap();
    };
    let ride = |t: &mut Tracker, v: i32, ids: &[i32]| {
        let mut b = bytes::BytesMut::new();
        b.put_varint(v);
        b.put_varint(ids.len() as i32);
        for &i in ids {
            b.put_varint(i);
        }
        t.apply_body(id::SET_PASSENGERS, &b.freeze()).unwrap();
    };
    let height = |name: &str| {
        let ty = data::entity_by_name(name).unwrap();
        let size = data::entity_type(ty.id).unwrap().size.unwrap();
        size.default_dimensions().unwrap().height
    };
    // The riders' own vehicle points (subtracted from the seat): straight up or down.
    let below = |name: &str| {
        let ty = data::entity_by_name(name).unwrap();
        let seat = data::entity_type(ty.id).unwrap().seat_points("default", 0);
        let v = seat.map_or([0.0; 3], |s| s.vehicle);
        assert_eq!((v[0], v[2]), (0.0, 0.0), "{name}");
        v[1]
    };
    let (cow, zombie) = (below("cow"), below("zombie"));
    let (villager, trader) = (below("villager"), below("wandering_trader"));
    spawn(&mut t, 10, "oak_boat", 0.5);
    spawn(&mut t, 11, "bamboo_raft", 4.5);
    spawn(&mut t, 12, "oak_chest_boat", 8.5);
    spawn(&mut t, 13, "minecart", -4.5);
    spawn(&mut t, 14, "spruce_boat", -8.5);
    spawn(&mut t, 20, "cow", 0.0);
    spawn(&mut t, 21, "zombie", 0.0);
    spawn(&mut t, 22, "villager", 0.0);
    spawn(&mut t, 23, "wandering_trader", 0.0);
    spawn(&mut t, 24, "cow", 0.0);
    spawn(&mut t, 25, "zombie", 0.0);
    ride(&mut t, 10, &[20]);
    ride(&mut t, 11, &[21]);
    ride(&mut t, 12, &[22]);
    ride(&mut t, 13, &[23]);
    ride(&mut t, 14, &[24, 25]);
    t.tick();
    let pos = |t: &Tracker, id: i32| t.get(id).unwrap().position();
    let boat = f64::from(height("oak_boat") / 3.0);
    // The field case: a cow in an oak boat at y -60 sits at -59.8125.
    assert_eq!(boat, 0.1875);
    assert_eq!(cow, 0.0);
    assert_eq!(pos(&t, 20), [0.5, -60.0 + boat, 0.5]);
    let raft = f64::from(height("bamboo_raft") * 0.888_888_9);
    assert_eq!(pos(&t, 21), [4.5, -60.0 + raft - zombie, 0.5]);
    let chest = f64::from(height("oak_chest_boat") / 3.0);
    let ahead = 0.5 + f64::from(0.15_f32);
    assert_eq!(pos(&t, 22), [8.5, -60.0 + chest - villager, ahead]);
    assert_eq!(pos(&t, 23), [-4.5, -60.0 - trader, 0.5]);
    let spruce = f64::from(height("spruce_boat") / 3.0);
    let first = 0.5 + f64::from(0.4_f32);
    assert_eq!(pos(&t, 24), [-8.5, -60.0 + spruce, first]);
    let behind = 0.5 + f64::from(-0.6_f32);
    assert_eq!(pos(&t, 25), [-8.5, -60.0 + spruce - zombie, behind]);
}
