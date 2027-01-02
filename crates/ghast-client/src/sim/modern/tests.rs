//! Unit tests of the modern world and movement (pushes, team rules, forced step position,
//! teleports).

use super::*;

/// `spawn_entity` of type `ty` at `pos` (no rotation, no velocity).
fn spawn_raw(eid: i32, uuid: u128, ty: &str, pos: [f64; 3]) -> RawPacket {
    use super::super::proto::play::clientbound as cb;
    use bytes::BufMut;
    use ghast_protocol::codec::McWrite;
    let ty = super::super::data::entity_by_name(ty).unwrap().id;
    let mut b = bytes::BytesMut::new();
    b.put_varint(eid);
    b.put_u128(uuid);
    b.put_varint(i32::from(ty));
    for v in pos {
        b.put_f64(v);
    }
    b.put_u8(0);
    b.put_i8(0);
    b.put_i8(0);
    b.put_i8(0);
    b.put_varint(0);
    RawPacket::new(cb::id::SPAWN_ENTITY, b.freeze())
}

/// The play login of player entity `id` in the overworld.
pub(super) fn login_raw(id: i32) -> RawPacket {
    use super::super::{GAME, proto::play::clientbound as cb};
    use crate::GameVersion;
    use bytes::BufMut;
    use ghast_protocol::codec::McWrite;
    let mut b = bytes::BytesMut::new();
    b.put_i32(id);
    b.put_u8(0);
    b.put_varint(1);
    b.put_string("minecraft:overworld").unwrap();
    b.put_varint(20);
    b.put_varint(12);
    b.put_varint(12);
    b.put_u8(0);
    b.put_u8(1);
    b.put_u8(0);
    b.put_varint(0);
    b.put_string("minecraft:overworld").unwrap();
    // 26.4 dropped the hashed seed and the debug flag.
    let old_spawn_info = GAME.protocol() < 778;
    if old_spawn_info {
        b.put_i64(0);
    }
    if GAME == GameVersion::V26_1 || GAME == GameVersion::V26_2 {
        b.put_i8(0);
        b.put_u8(0xFF);
    } else {
        b.put_varint(0);
        b.put_varint(-1);
    }
    if old_spawn_info {
        b.put_u8(0);
    }
    b.put_u8(0);
    b.put_u8(0);
    b.put_varint(0);
    b.put_varint(63);
    b.put_u8(0);
    if GAME != GameVersion::V26_1 {
        b.put_u8(0);
    }
    RawPacket::new(cb::id::LOGIN, b.freeze())
}

/// The player list and the scoreboard are the play listener's
/// (`ClientPacketListener.playerInfoMap`, `scoreboard`): another login keeps them, a
/// reconfiguration makes a new listener with neither. The teams here are the ones that decide
/// who pushes the player.
#[test]
fn what_a_new_play_listener_forgets() {
    use super::super::proto::play::clientbound as cb;
    use crate::sim::teams::TeamLayout;
    use bytes::BufMut;
    use ghast_protocol::codec::McWrite;
    // player_info: add_player for one profile, no properties.
    let mut b = bytes::BytesMut::new();
    b.put_u8(1);
    b.put_varint(1);
    b.put_u128(0x55);
    b.put_string("Steve").unwrap();
    b.put_varint(0);
    let info = RawPacket::new(cb::id::PLAYER_INFO, b.freeze());
    // set_player_team: a new team with Steve whose members push nobody.
    let mut b = bytes::BytesMut::new();
    b.put_string("red").unwrap();
    b.put_i8(0);
    let texts = |b: &mut bytes::BytesMut, n: usize| b.put_slice(&[8, 0, 0].repeat(n));
    if matches!(super::super::TEAM_LAYOUT, TeamLayout::RuleBeforeAffixes) {
        texts(&mut b, 1);
        b.put_u8(0);
        b.put_varint(0);
        b.put_varint(1);
        b.put_varint(12);
        texts(&mut b, 2);
    } else {
        texts(&mut b, 3);
        b.put_varint(0);
        b.put_varint(1);
        b.put_u8(0);
        b.put_u8(0);
    }
    b.put_varint(1);
    b.put_string("Steve").unwrap();
    let team = RawPacket::new(cb::id::TEAMS, b.freeze());

    let mut s = ModernSim::test_overworld();
    s.set_entities(crate::client::entity_config(
        crate::Interests::ENTITIES | crate::Interests::PLAYER_LIST,
        super::super::GAME.caps(),
    ));
    let has = |s: &ModernSim| {
        let players = s.entities.as_ref().unwrap().players().count();
        let teams = s.teams.as_deref().unwrap();
        (players, teams.may_push("Steve", "bot"))
    };
    assert_eq!(has(&s), (0, true));
    for raw in [login_raw(7), info, team, login_raw(8)] {
        s.world_packet(&raw).unwrap();
    }
    assert_eq!((s.own.id, has(&s)), (8, (1, false)));
    let revision = s.entities.as_ref().unwrap().players_revision();
    s.drop_level();
    assert_eq!(has(&s), (0, true));
    assert_ne!(s.entities.as_ref().unwrap().players_revision(), revision);
    s.world_packet(&login_raw(9)).unwrap();
    assert_eq!(has(&s), (0, true));
}

/// `dimension_info`, `biome_registry` and `biome_zoom_seed` of the synced registries: vanilla
/// entries come without data, a server's own with what it sent (biomes only when the world
/// keeps them).
#[test]
fn world_info_from_the_registries() {
    use super::super::proto::configuration::clientbound as cb;
    use ghast_protocol::nbt::{AnonNbt, Compound, Tag};
    let tag = |entries: &[(&str, Tag)]| {
        let entries = entries.iter().map(|(k, v)| (k.to_string(), v.clone()));
        Tag::Compound(Compound(entries.collect()))
    };
    let registry = |id: &str, entries: &[(&str, Option<&Tag>)]| {
        let entry = |(key, value): &(&str, Option<&Tag>)| cb::RegistryDataEntries {
            key: (*key).into(),
            value: value.map(|t| AnonNbt::from_tag(t).unwrap()),
        };
        RawPacket::from_packet(&cb::RegistryData {
            id: id.into(),
            entries: entries.iter().map(entry).collect(),
        })
        .unwrap()
    };
    let deep = tag(&[
        ("min_y", Tag::Int(-128)),
        ("height", Tag::Int(512)),
        ("has_ceiling", Tag::Byte(1)),
        ("ambient_light", Tag::Float(0.5)),
    ]);
    let misty = tag(&[
        ("has_precipitation", Tag::Byte(1)),
        ("temperature", Tag::Float(0.5)),
    ]);
    for keep in [false, true] {
        let mut s = ModernSim::with(&SimOptions {
            world: Some(ghast_world::WorldConfig::default().with_biomes(keep)),
            ..SimOptions::default()
        });
        let w: &dyn WorldView = &s;
        assert_eq!((w.dimension_info(), w.biome_zoom_seed()), (None, None));
        assert!(w.biome_registry().is_empty());
        let dimensions = [("minecraft:the_end", None), ("x:deep", Some(&deep))];
        s.registry_data(&registry("minecraft:dimension_type", &dimensions));
        let biomes = [("minecraft:plains", None), ("x:misty", Some(&misty))];
        s.registry_data(&registry("minecraft:worldgen/biome", &biomes));
        for (k, name, min_y, height, sky, ceiling, light, data) in [
            (0, "minecraft:the_end", 0, 256, true, false, 0.25, None),
            (1, "x:deep", -128, 512, false, true, 0.5, Some(&deep)),
        ] {
            s.world.enter_dimension_with("a:world", k, 8, 99, 12);
            let d = s.dimension_info().unwrap();
            assert_eq!(d.type_name.as_deref(), Some(name));
            assert_eq!((d.min_y, d.height, d.sea_level), (min_y, height, 12));
            assert_eq!((d.has_skylight, d.has_ceiling), (sky, ceiling));
            assert_eq!((d.ambient_light, d.data.as_ref()), (light, data));
        }
        let got = s.biome_registry();
        let got: Vec<_> = got.iter().map(|b| (b.id, &*b.name, &b.data)).collect();
        let own = keep.then(|| misty.clone());
        assert_eq!(
            got,
            [(0, "minecraft:plains", &None), (1, "x:misty", &own)],
            "keep {keep}"
        );
        let zoomed = !super::super::world::BLOCK_BIOMES;
        assert_eq!(s.biome_zoom_seed(), zoomed.then_some(99));
    }
}

/// A moving piston that arrives in chunk data (its block entity in the column's list) stays
/// inert, as on the vanilla client (`MovingPistonBlock.newBlockEntity` is null, so the chunk's
/// tag loads into nothing; oracle cases `chunk_moving_*`, where the player also walks through
/// such cells): no moving block, no flag.
#[test]
fn moving_pistons_in_chunk_data_stay_inert() {
    use super::super::proto::play::clientbound as cb;
    use bytes::BufMut;
    use ghast_protocol::codec::McWrite;
    let mut s = ModernSim::test_overworld();
    let moving = super::super::data::Block::MOVING_PISTON
        .default_state()
        .id();
    // 24 sections from y -64: section 8 (y 64 ... 79) all moving pistons, the rest air.
    let mut d = bytes::BytesMut::new();
    for section in 0..24 {
        if section == 8 {
            d.put_i16(4096);
            d.put_i16(0);
            d.put_u8(0);
            d.put_varint(i32::from(moving));
        } else {
            d.put_i16(0);
            d.put_i16(0);
            d.put_u8(0);
            d.put_varint(0);
        }
        d.put_u8(0);
        d.put_varint(0);
    }
    let be = |x: u8, y: i16, z: u8| super::super::proto::types::ChunkBlockEntity {
        x,
        z,
        y,
        r#type: 0,
        nbt_data: None,
    };
    let chunk = RawPacket::from_packet(&cb::MapChunk {
        x: 0,
        z: 0,
        heightmaps: Vec::new(),
        chunk_data: d.freeze(),
        // (1, 64, 1) holds a moving piston; (8, 10, 8) is air.
        block_entities: vec![be(8, 10, 8), be(1, 64, 1)],
        // (Vec on 26.1 / 26.2, Bytes on 26.3)
        sky_light_mask: Default::default(),
        block_light_mask: Default::default(),
        empty_sky_light_mask: Default::default(),
        empty_block_light_mask: Default::default(),
        sky_light: Vec::new(),
        block_light: Vec::new(),
    })
    .unwrap();
    s.world_packet(&chunk).unwrap();
    assert!(s.pistons.is_empty());
    for pos in [
        Vec3::new(4.0, 64.0, 1.5),
        Vec3::new(1.5, 64.0, 1.5),
        Vec3::new(1.5, 66.0, 1.5),
    ] {
        s.set_player_pos(pos);
        assert!(!s.piston_uncertain(), "{pos:?}");
    }
}

/// The typed world reads: border, biome id and name, block entities (no light on 26.x).
#[test]
fn world_view_typed_reads() {
    use super::super::proto::play::clientbound as cb;
    use bytes::BufMut;
    use ghast_protocol::codec::McWrite;
    let mut s = ModernSim::test_overworld_with(&SimOptions {
        world: Some(ghast_world::WorldConfig::default().with_block_entities(true)),
        ..SimOptions::default()
    });
    assert_eq!(s.biome_name(0), Some("minecraft:plains"));
    assert_eq!(s.biome_name(1), None);
    assert_eq!(s.biome_at(1, 64, 1), None, "not loaded");
    // 24 air sections from y -64, biome id 0 everywhere; a block entity at (1, 64, 1).
    let mut d = bytes::BytesMut::new();
    for _ in 0..24 {
        d.put_i16(0);
        d.put_i16(0);
        d.put_u8(0);
        d.put_varint(0);
        d.put_u8(0);
        d.put_varint(0);
    }
    let chunk = RawPacket::from_packet(&cb::MapChunk {
        x: 0,
        z: 0,
        heightmaps: Vec::new(),
        chunk_data: d.freeze(),
        block_entities: vec![super::super::proto::types::ChunkBlockEntity {
            x: 1,
            z: 1,
            y: 64,
            r#type: 0,
            nbt_data: Some(
                ghast_protocol::nbt::AnonNbt::from_tag(&ghast_protocol::nbt::Tag::Compound(
                    ghast_protocol::nbt::Compound(Vec::new()),
                ))
                .unwrap(),
            ),
        }],
        sky_light_mask: Default::default(),
        block_light_mask: Default::default(),
        empty_sky_light_mask: Default::default(),
        empty_block_light_mask: Default::default(),
        sky_light: Vec::new(),
        block_light: Vec::new(),
    })
    .unwrap();
    s.world_packet(&chunk).unwrap();
    assert_eq!(s.biome_at(1, 64, 1), Some(0));
    assert_eq!(s.biome_at(15, -64, 15), Some(0));
    assert_eq!(s.block_entity_at(1, 64, 1), s.world.block_entity(1, 64, 1));
    assert!(s.block_entity_at(1, 64, 1).is_some());
    assert!(s.block_entity_at(2, 64, 1).is_none());
    assert_eq!(s.block_light(1, 64, 1), None);
    assert_eq!(s.border().unwrap().center(), (0.0, 0.0));
    let mut b = bytes::BytesMut::new();
    b.put_f64(5300.5);
    b.put_f64(0.5);
    s.world_packet(&RawPacket::new(cb::id::WORLD_BORDER_CENTER, b.freeze()))
        .unwrap();
    assert_eq!(s.border().unwrap().center(), (5300.5, 0.5));
}

/// `isAlive` decides whether a shulker collides: a health that is not above 0 (NaN
/// included) makes it dead.
#[test]
fn dead_shulkers_do_not_collide() {
    use super::super::proto::play::clientbound as cb;
    use bytes::BufMut;
    use ghast_protocol::codec::McWrite;
    for (health, collides) in [
        (None, true),
        (Some(10.0f32), true),
        (Some(0.0), false),
        (Some(f32::NAN), false),
    ] {
        let mut s = ModernSim::test_overworld();
        s.set_entities(Some(ghast_entity::Config::default()));
        s.world_packet(&spawn_raw(7, 0x77, "shulker", [1.5, 0.0, 0.5]))
            .unwrap();
        if let Some(h) = health {
            // entity_metadata: LivingEntity health (index 9, float serializer 3).
            let mut b = bytes::BytesMut::new();
            b.put_varint(7);
            b.put_u8(super::super::entity::meta::HEALTH);
            b.put_varint(3);
            b.put_f32(h);
            b.put_u8(0xFF);
            s.world_packet(&RawPacket::new(cb::id::ENTITY_METADATA, b.freeze()))
                .unwrap();
        }
        let (mut boxes, mut boat) = (Vec::new(), Vec::new());
        let player = modern::PlayerState::new([0.5, 0.0, 0.5], 0.0, 0.0);
        collect_colliders(
            s.entities.as_ref(),
            None,
            &player,
            None,
            &mut boxes,
            &mut boat,
            &s.own.mounts,
        );
        assert_eq!(boxes.len(), usize::from(collides), "health {health:?}");
    }
}

/// [`Near::rules_out`] drops an entity exactly when it has a plain box and the full test drops
/// that box, for random crowds of every kind of box; the parked vehicle is never ruled out.
#[test]
fn far_entities_are_ruled_out_like_the_full_test() {
    let mut seed = 0x51_7C_C1_B7_27_22_0A_95u64;
    let mut rnd = move |lo: f64, hi: f64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        lo + (seed >> 11) as f64 / (1u64 << 53) as f64 * (hi - lo)
    };
    let types = [
        "cow",
        "oak_boat",
        "shulker",
        "slime",
        "ghast",
        "item",
        "item_frame",
        "armor_stand",
        "interaction",
        "minecart",
    ];
    let mut s = ModernSim::test_overworld();
    s.set_entities(Some(ghast_entity::Config::default()));
    for k in 0..400i32 {
        let ty = types[k as usize % types.len()];
        let p = [rnd(-8.0, 8.0), rnd(-6.0, 6.0), rnd(-8.0, 8.0)];
        s.world_packet(&spawn_raw(100 + k, 0x1000 + k as u128, ty, p))
            .unwrap();
    }
    let t = s.entities.as_ref().unwrap();
    // Ruled out, kept near, and far but left to the full test (no plain box).
    let mut n = [0u32; 3];
    for _ in 0..50 {
        let at = [rnd(-4.0, 4.0), rnd(-4.0, 4.0), rnd(-4.0, 4.0)];
        let player = modern::PlayerState::new(at, 0.0, 0.0);
        let near = Near::new(&player.bb, [rnd(0.0, 4.0), rnd(0.0, 4.0), rnd(0.0, 4.0)]);
        for e in t.iter() {
            let far = entity_box(e).is_none_or(|(_, b)| near.misses(&b));
            let out = near.rules_out(None, e);
            assert_eq!(out, far && e.size().is_some(), "{:?}", e.entity_type());
            n[if out { 0 } else { 1 + usize::from(far) }] += 1;
            let parked = Parked {
                id: e.id(),
                pos: at,
                bb: [0.0; 6],
                tracked: Some(e.position()),
                living: false,
            };
            assert!(!near.rules_out(Some(&parked), e));
        }
    }
    assert!(n.iter().all(|&c| c > 1000), "{n:?}");
}

/// `Entity.push`: a spectator player (noPhysics) pushes nothing, a survival one does, and a
/// dying mob still does (its aiStep runs until it is removed).
#[test]
fn spectators_do_not_push_dying_mobs_do() {
    use super::super::proto::play::clientbound as cb;
    use bytes::BufMut;
    use ghast_protocol::codec::McWrite;
    let pushed = |ty: &str, game_mode: Option<i32>, health: Option<f32>| {
        let mut s = ModernSim::test_overworld();
        s.set_entities(crate::client::entity_config(
            crate::Interests::ENTITIES,
            super::super::GAME.caps(),
        ));
        let uuid = 0x55u128;
        if let Some(gm) = game_mode {
            // player_info: add_player + update_game_mode.
            let mut b = bytes::BytesMut::new();
            b.put_u8(0b101);
            b.put_varint(1);
            b.put_u128(uuid);
            b.put_string("Alex").unwrap();
            b.put_varint(0);
            b.put_varint(gm);
            s.world_packet(&RawPacket::new(cb::id::PLAYER_INFO, b.freeze()))
                .unwrap();
        }
        s.world_packet(&spawn_raw(9, uuid, ty, [0.8, 64.0, 0.5]))
            .unwrap();
        if let Some(h) = health {
            let mut b = bytes::BytesMut::new();
            b.put_varint(9);
            b.put_u8(super::super::entity::meta::HEALTH);
            b.put_varint(3);
            b.put_f32(h);
            b.put_u8(0xFF);
            s.world_packet(&RawPacket::new(cb::id::ENTITY_METADATA, b.freeze()))
                .unwrap();
        }
        let t = s.entities.as_mut().unwrap();
        assert!(t.get(9).is_some(), "{ty} spawned");
        t.mark_column_loaded(0, 0);
        s.player = modern::PlayerState::new([0.5, 64.0, 0.5], 0.0, 0.0);
        let mut pose = Pose::default();
        s.push_player(&mut pose, false);
        s.player.vel[0] != 0.0
    };
    assert!(pushed("player", Some(0), None));
    assert!(!pushed("player", Some(3), None));
    assert!(pushed("zombie", None, None));
    assert!(pushed("zombie", None, Some(0.0)));
}

/// A player that pushes the local player is judged by its team under its profile name,
/// which comes from the tab list: with entity tracking as the client sets it up for
/// `Interests::ENTITIES` alone the name must still be known.
#[test]
fn pushing_players_are_judged_by_their_profile_name() {
    use super::super::proto::play::clientbound as cb;
    use bytes::BufMut;
    use ghast_protocol::codec::McWrite;
    let mut s = ModernSim::test_overworld();
    s.set_entities(crate::client::entity_config(
        crate::Interests::ENTITIES,
        super::super::GAME.caps(),
    ));
    let uuid = 0x1234_5678_9abc_def0_1122_3344_5566_7788u128;
    // player_info: add_player (action bit 0) for one profile, no properties.
    let mut b = bytes::BytesMut::new();
    b.put_u8(1);
    b.put_varint(1);
    b.put_u128(uuid);
    b.put_string("Steve").unwrap();
    b.put_varint(0);
    let info = RawPacket::new(cb::id::PLAYER_INFO, b.freeze());
    // spawn_entity: a player next to the local one.
    let player = super::super::data::entity_by_name("player").unwrap().id;
    let mut b = bytes::BytesMut::new();
    b.put_varint(42);
    b.put_u128(uuid);
    b.put_varint(i32::from(player));
    b.put_f64(0.5);
    b.put_f64(64.0);
    b.put_f64(0.5);
    b.put_u8(0);
    b.put_i8(0);
    b.put_i8(0);
    b.put_i8(0);
    b.put_varint(0);
    let spawn = RawPacket::new(cb::id::SPAWN_ENTITY, b.freeze());
    // What the client lets through to the sim.
    let wanted = s.entity_packet_ids();
    for raw in [&info, &spawn] {
        if wanted.contains(&raw.id) {
            s.world_packet(raw).unwrap();
        }
    }
    let t = s.entities.as_ref().unwrap();
    let e = t.get(42).expect("the player spawned");
    let mut buf = [0u8; 36];
    assert_eq!(scoreboard_name(t, e, &mut buf), "Steve");
    // The names-only list is not the tab list the behaviour sees (it did not ask for it).
    assert_eq!(t.players().count(), 0);
    // Vanilla skips a player spawn whose profile is not in the tab list.
    s.world_packet(&spawn_raw(43, 0x99, "player", [0.5, 64.0, 0.5]))
        .unwrap();
    assert!(s.entities.as_ref().unwrap().get(43).is_none());
}

/// Grim compatibility: a status-only move whose feet height differs from the sent one gets
/// the position (and the sent bookkeeping follows); off, or with the same height, nothing
/// changes.
#[test]
fn forced_step_position() {
    use ghast_physics::Packet as P;
    let status = P::Move {
        pos: None,
        look: None,
        on_ground: true,
        horizontal_collision: false,
    };
    let mut p = modern::PlayerState::new([0.5, 4.0, 0.5], 0.0, 0.0);
    p.sent.pos = [0.5, 4.000_061_962_301_82, 0.5];
    let mut packets = ghast_physics::Packets::new();
    packets.push(status);
    force_modern_position(&mut packets, &mut p, ForceStepPosition::Always);
    assert_eq!(
        packets.as_slice(),
        [P::Move {
            pos: Some([0.5, 4.0, 0.5]),
            look: None,
            on_ground: true,
            horizontal_collision: false,
        }]
    );
    assert_eq!(p.sent.pos, [0.5, 4.0, 0.5]);
    let mut packets = ghast_physics::Packets::new();
    packets.push(status);
    force_modern_position(&mut packets, &mut p, ForceStepPosition::Always);
    assert_eq!(packets.as_slice(), [status]);
}

/// The engine's teleport path (`ModernSim::teleport`, fed from the decoded `Teleport`) lands
/// exactly where `modern::PlayerState::apply_teleport` does — the function the oracle's
/// teleport goldens (`tests/golden/26.1/teleports.jsonl.gz`) prove — for random
/// relative bits, deltas, rotations and prior motion.
#[test]
fn teleport_matches_the_proven_physics_call() {
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    for _ in 0..2000 {
        let mut sim = ModernSim::new();
        let start = [rnd() * 64.0 - 32.0, rnd() * 100.0, rnd() * 64.0 - 32.0];
        sim.player.set_pos(start[0], start[1], start[2]);
        sim.player.vel = [rnd() - 0.5, rnd() - 0.5, rnd() - 0.5];
        sim.player.yaw = (rnd() * 720.0 - 360.0) as f32;
        sim.player.pitch = (rnd() * 180.0 - 90.0) as f32;
        let mut pose = Pose::default();
        sync_pose_26(&mut pose, &sim.player);
        let mut direct = sim.player;
        let relative = (rnd() * 512.0) as u32 & 0x1ff;
        let t = Teleport {
            x: rnd() * 40.0 - 20.0,
            y: rnd() * 40.0 - 20.0,
            z: rnd() * 40.0 - 20.0,
            yaw: (rnd() * 720.0 - 360.0) as f32,
            pitch: (rnd() * 200.0 - 100.0) as f32,
            flags: (relative & 0x1f) as i8,
            teleport_id: Some(1),
            relative,
            delta: Vec3::new(
                rnd() * 40.0 - 20.0,
                rnd() * 40.0 - 20.0,
                rnd() * 40.0 - 20.0,
            ),
        };
        sim.teleport(&mut pose, &t);
        let _ = direct.apply_teleport_in::<super::super::Rules>(
            [t.x, t.y, t.z],
            [t.delta.x, t.delta.y, t.delta.z],
            t.yaw,
            t.pitch,
            relative,
        );
        assert_eq!(sim.player, direct, "{t:?}");
        assert_eq!(
            pose.pos,
            Vec3::new(direct.pos[0], direct.pos[1], direct.pos[2])
        );
        assert_eq!((pose.yaw, pose.pitch), (direct.yaw, direct.pitch));
    }
}

/// `Level.isUnobstructed` (`BlockItem.canPlace`): `getEntities` skips spectators
/// (`EntitySelector.NO_SPECTATORS`), and a marker armor stand neither `blocksBuilding` nor has
/// a box (`Shapes.create` of its zero-size box is empty); a survival player and a plain armor
/// stand in the cell are in the way.
#[test]
fn spectators_and_markers_do_not_block_placing() {
    use super::super::proto::play::clientbound as cb;
    use bytes::BufMut;
    use ghast_protocol::codec::McWrite;
    let blocked = |ty: &str, game_mode: Option<i32>, stand_flags: Option<u8>| {
        let mut s = ModernSim::test_overworld();
        s.set_entities(crate::client::entity_config(
            crate::Interests::ENTITIES,
            super::super::GAME.caps(),
        ));
        let uuid = 0x56u128;
        if let Some(gm) = game_mode {
            // player_info: add_player + update_game_mode.
            let mut b = bytes::BytesMut::new();
            b.put_u8(0b101);
            b.put_varint(1);
            b.put_u128(uuid);
            b.put_string("Alex").unwrap();
            b.put_varint(0);
            b.put_varint(gm);
            s.world_packet(&RawPacket::new(cb::id::PLAYER_INFO, b.freeze()))
                .unwrap();
        }
        s.world_packet(&spawn_raw(9, uuid, ty, [2.5, 64.25, 2.5]))
            .unwrap();
        if let Some(f) = stand_flags {
            // entity_metadata: ArmorStand.DATA_CLIENT_FLAGS (index 15, byte serializer 0).
            let mut b = bytes::BytesMut::new();
            b.put_varint(9);
            b.put_u8(15);
            b.put_varint(0);
            b.put_u8(f);
            b.put_u8(0xFF);
            s.world_packet(&RawPacket::new(cb::id::ENTITY_METADATA, b.freeze()))
                .unwrap();
        }
        assert!(
            s.entities.as_ref().unwrap().get(9).is_some(),
            "{ty} spawned"
        );
        s.entity_in_cell(BlockPos::new(2, 64, 2))
    };
    assert!(blocked("player", Some(0), None));
    assert!(!blocked("player", Some(3), None));
    assert!(blocked("armor_stand", None, None));
    assert!(blocked("armor_stand", None, Some(0x01)), "small");
    assert!(!blocked("armor_stand", None, Some(0x10)), "marker");
    assert!(!blocked("armor_stand", None, Some(0x11)), "small marker");
}

/// A boat the client has ticked before the player boards it (`AbstractBoat.tick` took its
/// status) starts the ride with that status as its watched one (`Boat::set_watched_status`, the
/// rule the 26.x physics replays of the oracle's `board_boat_*` cases use: boarded after the
/// spawn's tick); one spawned in the boarding's own tick has none. With and without entity
/// tracking.
#[test]
fn boarding_a_ticked_boat_keeps_its_watched_status() {
    use super::super::proto::play::clientbound as cb;
    use ghast_protocol::codec::McWrite;
    let board = |tracking: bool, ticks: i32| {
        let mut s = ModernSim::test_overworld();
        s.own.id = 7;
        if tracking {
            s.set_entities(Some(ghast_entity::Config::default()));
        }
        s.world_packet(&spawn_raw(9, 9, "oak_boat", [0.5, 70.0, 0.5]))
            .unwrap();
        s.player.age += ticks;
        let mut b = bytes::BytesMut::new();
        b.put_varint(9);
        b.put_varint(1);
        b.put_varint(7);
        s.world_packet(&RawPacket::new(cb::id::SET_PASSENGERS, b.freeze()))
            .unwrap();
        match &s.riding {
            Some(Riding::Boat { id: 9, boat, .. }) => boat.status(),
            other => panic!("not riding the boat: {other:?}"),
        }
    };
    for tracking in [false, true] {
        assert_eq!(
            board(tracking, 0),
            None,
            "spawned in this tick ({tracking})"
        );
        assert_eq!(
            board(tracking, 1),
            Some(modern::BoatStatus::InAir),
            "ticked once ({tracking})"
        );
    }
}

/// The motion packet of a ridden boat: one no server means (the wire form reaches 1.7e10) leaves
/// the boat's motion alone, a real one sets it. The same for a boat boarded after such a packet.
#[test]
fn a_ridden_boat_ignores_a_wild_motion() {
    use super::super::proto::play::clientbound as cb;
    use ghast_protocol::codec::McWrite;
    use ghast_protocol::types::LpVec3;
    let motion = |v: [f64; 3]| {
        let mut b = bytes::BytesMut::new();
        b.put_varint(9);
        LpVec3::from_vec3(v).write(&mut b);
        RawPacket::new(cb::id::ENTITY_VELOCITY, b.freeze())
    };
    let board = || {
        let mut b = bytes::BytesMut::new();
        b.put_varint(9);
        b.put_varint(1);
        b.put_varint(7);
        RawPacket::new(cb::id::SET_PASSENGERS, b.freeze())
    };
    let vel = |s: &ModernSim| match &s.riding {
        Some(Riding::Boat { id: 9, boat, .. }) => boat.vel(),
        other => panic!("not riding the boat: {other:?}"),
    };
    let wild = [1.0e9, 0.0, 1.0e9];
    for wild_first in [false, true] {
        let mut s = ModernSim::test_overworld();
        s.own.id = 7;
        s.world_packet(&spawn_raw(9, 9, "oak_boat", [0.5, 70.0, 0.5]))
            .unwrap();
        if wild_first {
            s.world_packet(&motion(wild)).unwrap();
        }
        s.world_packet(&board()).unwrap();
        assert!(vel(&s)[0].abs() < 1.0, "boarded: {:?}", vel(&s));
        s.world_packet(&motion([0.5, 0.0, -0.5])).unwrap();
        let real = vel(&s);
        assert!((real[0] - 0.5).abs() < 1.0e-3, "{real:?}");
        s.world_packet(&motion(wild)).unwrap();
        assert_eq!(vel(&s), real);
    }
}

/// `ClientPacketListener.handleTeleportEntity`: a teleport of the vehicle the player steers too far
/// to interpolate is answered at once with the vehicle's new place; a near one, one of another
/// entity and one of a boat somebody else steers are not.
#[test]
fn a_far_teleport_of_the_steered_vehicle_is_answered() {
    use super::super::proto::play::clientbound as cb;
    use bytes::BufMut;
    use ghast_protocol::codec::McWrite;
    let teleport = |id: i32, x: f64, relative: bool| {
        let mut b = bytes::BytesMut::new();
        b.put_varint(id);
        for v in [x, if relative { 0.0 } else { 70.0 }, 0.5, 0.0, 0.0, 0.0] {
            b.put_f64(v);
        }
        b.put_f32(30.0);
        b.put_f32(0.0);
        b.put_i32(if relative { 0b10 } else { 0 });
        b.put_u8(1);
        RawPacket::new(cb::id::ENTITY_TELEPORT, b.freeze())
    };
    for tracking in [false, true] {
        for (passengers, steers) in [(vec![7], true), (vec![8, 7], false)] {
            let mut s = ModernSim::test_overworld();
            s.own.id = 7;
            if tracking {
                s.set_entities(Some(ghast_entity::Config::default()));
            }
            for id in [9, 10] {
                let boat = spawn_raw(id, id as u128, "oak_boat", [0.5, 70.0, 0.5]);
                s.world_packet(&boat).unwrap();
            }
            let mut b = bytes::BytesMut::new();
            b.put_varint(9);
            b.put_varint(passengers.len() as i32);
            for p in &passengers {
                b.put_varint(*p);
            }
            s.world_packet(&RawPacket::new(cb::id::SET_PASSENGERS, b.freeze()))
                .unwrap();
            assert_eq!(s.take_reply(), None);
            let mut answer = |p: RawPacket| {
                s.world_packet(&p).unwrap();
                s.take_reply()
            };
            let what = format!("tracking {tracking}, steers {steers}");
            assert_eq!(answer(teleport(9, 20.5, false)), None, "{what}: near");
            assert_eq!(answer(teleport(10, 900.5, false)), None, "{what}: another");
            let moved = |x: f64| {
                steers.then_some(Outbound::VehicleMove {
                    pos: Vec3::new(x, 70.0, 0.5),
                    yaw: 30.0,
                    pitch: 0.0,
                    on_ground: true,
                })
            };
            assert_eq!(answer(teleport(9, 900.5, false)), moved(900.5), "{what}");
            // (relative to where it is, y only)
            assert_eq!(answer(teleport(9, 0.5, true)), moved(0.5), "{what}");
        }
    }
}

/// So is a saddled horse's; one without a saddle steers itself, and nothing is answered for it.
#[test]
fn a_far_teleport_of_the_steered_horse_is_answered() {
    use super::super::proto::play::clientbound as cb;
    use bytes::BufMut;
    use ghast_protocol::codec::McWrite;
    for (tracking, saddled) in [(false, true), (true, true), (false, false), (true, false)] {
        let mut s = ModernSim::test_overworld();
        s.own.id = 7;
        if tracking {
            s.set_entities(Some(ghast_entity::Config::default()));
        }
        s.world_packet(&spawn_raw(9, 9, "horse", [0.5, 70.0, 0.5]))
            .unwrap();
        s.own.mounts[0].saddled = saddled;
        let mut b = bytes::BytesMut::new();
        for v in [9, 1, 7] {
            b.put_varint(v);
        }
        s.world_packet(&RawPacket::new(cb::id::SET_PASSENGERS, b.freeze()))
            .unwrap();
        assert_eq!(s.take_reply(), None);
        let what = format!("tracking {tracking}, saddled {saddled}");
        for (x, far) in [(20.5, false), (900.5, true)] {
            let mut b = bytes::BytesMut::new();
            b.put_varint(9);
            for v in [x, 70.0, 0.5, 0.0, 0.0, 0.0] {
                b.put_f64(v);
            }
            b.put_f32(30.0);
            b.put_f32(0.0);
            b.put_i32(0);
            b.put_u8(1);
            s.world_packet(&RawPacket::new(cb::id::ENTITY_TELEPORT, b.freeze()))
                .unwrap();
            let answer = (far && saddled).then_some(Outbound::VehicleMove {
                pos: Vec3::new(x, 70.0, 0.5),
                yaw: 30.0,
                pitch: 0.0,
                on_ground: true,
            });
            assert_eq!(s.take_reply(), answer, "{what} to {x}");
        }
    }
}

/// A pen of pigs around a horse does not take what the server said about it; removed ones go.
/// With and without entity tracking.
#[test]
fn many_mounts_do_not_push_out_the_first() {
    use super::super::proto::play::clientbound as cb;
    use ghast_protocol::codec::McWrite;
    for tracking in [false, true] {
        let mut s = ModernSim::test_overworld();
        s.own.id = 7;
        if tracking {
            s.set_entities(Some(ghast_entity::Config::default()));
        }
        let at = [0.5, 70.0, 0.5];
        s.world_packet(&spawn_raw(50, 50, "horse", at)).unwrap();
        s.own.mounts[0].saddled = true;
        for id in 51..350 {
            s.world_packet(&spawn_raw(id, id as u128, "pig", at))
                .unwrap();
        }
        assert_eq!(s.own.mounts.len(), 300, "{tracking}");
        let first = &s.own.mounts[0];
        assert_eq!((first.id, first.saddled), (50, true), "{tracking}");
        let mut b = bytes::BytesMut::new();
        b.put_varint(299);
        for id in 51..350 {
            b.put_varint(id);
        }
        s.world_packet(&RawPacket::new(cb::id::ENTITY_DESTROY, b.freeze()))
            .unwrap();
        assert_eq!(s.own.mounts.len(), 1, "{tracking}");
    }
}

/// Boarding a horse-family mount turns the player to the mount's view
/// (`AbstractHorse.addPassenger`: its `yHeadRotO` / `xRotO`, here the spawn's 135 / 0): the
/// engine takes that look once before its next turn, and the step rides along it; a boat
/// leaves the look alone. With and without entity tracking.
#[test]
fn boarding_a_horse_snaps_the_look() {
    use super::super::proto::play::clientbound as cb;
    use ghast_protocol::codec::McWrite;
    let run = |tracking: bool, ty: &str| {
        let mut s = ModernSim::test_overworld();
        s.own.id = 7;
        if tracking {
            s.set_entities(Some(ghast_entity::Config::default()));
        }
        let spawn = spawn_raw(9, 9, ty, [0.5, 70.0, 0.5]);
        // yRot and yHeadRot bytes: 96 = 135 degrees (after the velocity byte and xRot).
        let mut body = bytes::BytesMut::from(&spawn.body[..]);
        let n = body.len();
        body[n - 3] = 96;
        body[n - 2] = 96;
        s.world_packet(&RawPacket::new(spawn.id, body.freeze()))
            .unwrap();
        let mut b = bytes::BytesMut::new();
        b.put_varint(9);
        b.put_varint(1);
        b.put_varint(7);
        s.world_packet(&RawPacket::new(cb::id::SET_PASSENGERS, b.freeze()))
            .unwrap();
        let mut out = Vec::new();
        let mut pose = Pose {
            yaw: 10.0,
            pitch: 20.0,
            ..Pose::default()
        };
        // The engine's tick: the snap, then the step.
        s.take_look_snap(&mut pose);
        Sim::step(&mut s, &mut pose, Controls::default(), false, 7, &mut out);
        let first = (pose.yaw, pose.pitch);
        (pose.yaw, pose.pitch) = (30.0, 40.0);
        assert!(!s.take_look_snap(&mut pose), "taken once");
        Sim::step(&mut s, &mut pose, Controls::default(), false, 7, &mut out);
        (first, (pose.yaw, pose.pitch))
    };
    for tracking in [false, true] {
        // (Llamas are no modelled mount: the ride itself is not simulated.)
        for ty in ["horse", "camel", "donkey"] {
            assert_eq!(
                run(tracking, ty),
                ((135.0, 0.0), (30.0, 40.0)),
                "{ty} ({tracking})"
            );
        }
        // A boat clamps the passenger's yaw to 105 degrees around its own (10 -> 30 here) but
        // gives it no view: the pitch stays.
        assert_eq!(
            run(tracking, "oak_boat"),
            ((30.0, 20.0), (30.0, 40.0)),
            "boat ({tracking})"
        );
    }
}

/// Llamas are no modelled mount (the ride is not simulated), but `AbstractHorse.addPassenger`
/// (no override in `Llama`) turns their passenger to their view all the same, on every
/// passenger list that names it (the oracle's 26.1 boarding of a llama and a trader llama
/// turned at 135 degrees: the look goes from 0 / 20 to 135 / 0 in the boarding tick). With
/// entity tracking (the client knows no llama without it).
#[test]
fn boarding_a_llama_snaps_the_look() {
    use super::super::proto::play::clientbound as cb;
    use ghast_protocol::codec::McWrite;
    for ty in ["llama", "trader_llama"] {
        let mut s = ModernSim::test_overworld();
        s.own.id = 7;
        s.set_entities(Some(ghast_entity::Config::default()));
        let spawn = spawn_raw(9, 9, ty, [0.5, 70.0, 0.5]);
        let mut body = bytes::BytesMut::from(&spawn.body[..]);
        let n = body.len();
        body[n - 3] = 96;
        body[n - 2] = 96;
        s.world_packet(&RawPacket::new(spawn.id, body.freeze()))
            .unwrap();
        let passengers = || {
            let mut b = bytes::BytesMut::new();
            b.put_varint(9);
            b.put_varint(1);
            b.put_varint(7);
            RawPacket::new(cb::id::SET_PASSENGERS, b.freeze())
        };
        s.world_packet(&passengers()).unwrap();
        let mut pose = Pose {
            yaw: 10.0,
            pitch: 20.0,
            ..Pose::default()
        };
        assert!(s.take_look_snap(&mut pose), "{ty}");
        assert_eq!((pose.yaw, pose.pitch), (135.0, 0.0), "{ty}");
        // Seated again by a later list: turned again.
        (pose.yaw, pose.pitch) = (30.0, 40.0);
        s.world_packet(&passengers()).unwrap();
        assert!(s.take_look_snap(&mut pose), "{ty} again");
        assert_eq!((pose.yaw, pose.pitch), (135.0, 0.0), "{ty} again");
    }
}
