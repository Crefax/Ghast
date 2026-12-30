//! The player's own state from real packet bodies on every version, decoded by the version's
//! wire layer: status effects with durations and their events, absorption from our entity
//! data, the spawn point, our hurts and our death with its killer.

use super::tests::{Script, engine, join};
use super::*;
use crate::common::{ActiveEffect, EffectEvent};
use crate::version::ClientVersion;
use bytes::BufMut;
use ghast_protocol::RawPacket;
use ghast_protocol::codec::McWrite;

/// Every version the client engine runs.
#[cfg(not(feature = "v26_3"))]
const VERSIONS: [GameVersion; 5] = [
    GameVersion::V1_8_9,
    GameVersion::V1_12_2,
    GameVersion::V1_16_5,
    GameVersion::V26_1,
    GameVersion::V26_2,
];
/// With 26.3.
#[cfg(feature = "v26_3")]
const VERSIONS: [GameVersion; 6] = [
    GameVersion::V1_8_9,
    GameVersion::V1_12_2,
    GameVersion::V1_16_5,
    GameVersion::V26_1,
    GameVersion::V26_2,
    GameVersion::V26_3,
];

/// Our entity id in the test join.
const ME: i32 = 7;

/// The version's packet ids by name.
fn pid(v: GameVersion, name: &str) -> i32 {
    macro_rules! ids {
        ($m:ident) => {{
            use ghast_protocol::$m::play::clientbound::id;
            match name {
                "effect" => id::ENTITY_EFFECT,
                "remove_effect" => id::REMOVE_ENTITY_EFFECT,
                "status" => id::ENTITY_STATUS,
                "metadata" => id::ENTITY_METADATA,
                "spawn" => id::SPAWN_POSITION,
                "velocity" => id::ENTITY_VELOCITY,
                "explosion" => id::EXPLOSION,
                "experience" => id::EXPERIENCE,
                "game_state" => id::GAME_STATE_CHANGE,
                _ => unreachable!("{name}"),
            }
        }};
    }
    match v {
        GameVersion::V1_8_9 => ids!(v1_8),
        GameVersion::V1_12_2 => ids!(v1_12_2),
        GameVersion::V1_16_5 => ids!(v1_16_5),
        GameVersion::V26_1 => ids!(v26_1),
        #[cfg(feature = "v26_3")]
        GameVersion::V26_3 => ids!(v26_3),
        _ => ids!(v26_2),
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
        _ => crate::version::V26_2::decode_play(raw, &mut crate::version::Wire26_2::default()),
    }
    .unwrap();
    match p {
        Some(p) => e.handle(p),
        // Entity data is the sim's alone.
        None => assert_eq!(raw.id, pid(v, "metadata"), "a packet the core decodes"),
    }
    // Our entity data reaches the sim as a world packet.
    if raw.id == pid(v, "metadata") {
        e.sim.world_packet(raw).unwrap();
    }
}

fn modern(v: GameVersion) -> bool {
    v.caps().configuration_state
}

/// `entity_effect` for us: speed (1) II for `duration` ticks.
fn effect(v: GameVersion, amplifier: i8, duration: i32) -> RawPacket {
    effect_of(v, 1, amplifier, duration)
}

/// `entity_effect` for us with the effect `id` in the classic numbering.
fn effect_of(v: GameVersion, id: i32, amplifier: i8, duration: i32) -> RawPacket {
    let mut b = bytes::BytesMut::new();
    b.put_varint(ME);
    if modern(v) {
        b.put_varint(id - 1); // the registry id: 0 = speed
        b.put_varint(i32::from(amplifier));
        b.put_varint(duration);
        b.put_u8(0x06);
    } else {
        b.put_u8(u8::try_from(id).unwrap());
        b.put_i8(amplifier);
        b.put_varint(duration);
        b.put_u8(if v == GameVersion::V1_8_9 { 1 } else { 0x06 });
    }
    RawPacket::new(pid(v, "effect"), b.freeze())
}

fn remove_effect(v: GameVersion) -> RawPacket {
    remove_effect_of(v, 1)
}

fn remove_effect_of(v: GameVersion, id: i32) -> RawPacket {
    let mut b = bytes::BytesMut::new();
    b.put_varint(ME);
    if modern(v) {
        b.put_varint(id - 1);
    } else {
        b.put_u8(u8::try_from(id).unwrap());
    }
    RawPacket::new(pid(v, "remove_effect"), b.freeze())
}

/// Our absorption amount in our entity data (index 17 / 11 / 14 / 17).
fn absorption(v: GameVersion, a: f32) -> RawPacket {
    let mut b = bytes::BytesMut::new();
    b.put_varint(ME);
    match v {
        GameVersion::V1_8_9 => {
            // type 3 (float) << 5 | index 17
            b.put_u8(3 << 5 | 17);
            b.put_f32(a);
            b.put_u8(0x7f);
        }
        _ => {
            let (index, float) = match v {
                GameVersion::V1_12_2 => (11, 2),
                GameVersion::V1_16_5 => (14, 2),
                _ => (17, 3),
            };
            b.put_u8(index);
            b.put_varint(float);
            b.put_f32(a);
            b.put_u8(0xff);
        }
    }
    RawPacket::new(pid(v, "metadata"), b.freeze())
}

fn tick_with(e: &mut Engine<Box<dyn Sim>>, f: impl FnMut(&mut TickContext<'_>)) {
    let mut b = Script(f);
    e.tick(&mut b, Instant::now());
}

/// Applies a packet to a tracker and gives the effect ids it then has.
type EffectIds = Box<dyn FnMut(&RawPacket) -> Vec<i32>>;

/// A zombie with our id, spawned in an entity tracker of the version.
fn tracked_zombie(v: GameVersion) -> EffectIds {
    let mut b = bytes::BytesMut::new();
    b.put_varint(ME);
    if v != GameVersion::V1_8_9 {
        b.put_u128(1);
    }
    macro_rules! tracker {
        ($m:ident, $p:ident, $spawn:ident) => {{
            use ghast_entity::$m::Tracker;
            let mut t = Tracker::new(ghast_entity::Config::default());
            let id = ghast_protocol::$p::play::clientbound::id::$spawn;
            t.apply(&RawPacket::new(id, b.freeze())).unwrap();
            Box::new(move |raw| {
                assert_eq!(t.apply(raw), Ok(ghast_entity::Applied::Changed));
                let e = t.get(ME).unwrap();
                let ids: Vec<i32> = e.effects().iter().map(|x| x.id).collect();
                assert!(ids.iter().all(|&id| e.effect(id).unwrap().id == id));
                ids
            })
        }};
    }
    match v {
        GameVersion::V1_8_9 => {
            b.put_u8(54);
            b.put_slice(&[0; 21]);
            b.put_u8(0x7f);
            tracker!(v1_8, v1_8, SPAWN_ENTITY_LIVING)
        }
        GameVersion::V1_12_2 => {
            b.put_varint(54);
            b.put_slice(&[0; 33]);
            b.put_u8(0xff);
            tracker!(v1_12, v1_12_2, SPAWN_ENTITY_LIVING)
        }
        GameVersion::V1_16_5 => {
            b.put_varint(107);
            b.put_slice(&[0; 33]);
            tracker!(v1_16_5, v1_16_5, SPAWN_ENTITY_LIVING)
        }
        GameVersion::V26_1 => {
            b.put_varint(150);
            b.put_slice(&[0; 29]);
            tracker!(v26_1, v26_1, SPAWN_ENTITY)
        }
        _ => unreachable!("{v:?}"),
    }
}

/// The client and the entity tracker give one effect the same id, the classic 1-based one, from
/// the same packet; an id over a byte (26.x) or over 127 stays itself, and its removal finds it.
#[test]
fn effect_ids_agree_with_the_tracker() {
    for v in [
        GameVersion::V1_8_9,
        GameVersion::V1_12_2,
        GameVersion::V1_16_5,
        GameVersion::V26_1,
    ] {
        let mut e = engine(v);
        join(&mut e);
        let mut tracker = tracked_zombie(v);
        let mut ids = vec![1, 8, 10, 18, 126, 127, 128, 129, 200, 255];
        if modern(v) {
            ids.extend([256, 257, 264, 100_000]);
        }
        for (n, &id) in ids.iter().enumerate() {
            let raw = effect_of(v, id, 0, 600);
            feed(&mut e, &raw);
            let client: Vec<i32> = e.core.active_effects.iter().map(|a| a.id).collect();
            assert_eq!(client, ids[..=n], "{v:?}");
            assert!(e.core.effects.contains_key(&id), "{v:?} {id}");
            assert_eq!(tracker(&raw), ids[..=n], "{v:?}");
        }
        while !ids.is_empty() {
            let id = ids.remove(0);
            let raw = remove_effect_of(v, id);
            feed(&mut e, &raw);
            let client: Vec<i32> = e.core.active_effects.iter().map(|a| a.id).collect();
            assert_eq!(client, ids, "{v:?}");
            assert!(!e.core.effects.contains_key(&id), "{v:?} {id}");
            assert!(
                matches!(e.core.pending.effects().last(), Some(EffectEvent::Removed(x)) if *x == id)
            );
            assert_eq!(tracker(&raw), ids, "{v:?}");
        }
    }
}

/// Effects keep their duration and the tick the behaviour first saw them; every packet is an
/// event (a re-application with the same values too), a respawn clears them.
#[test]
fn own_effects_with_durations_and_events() {
    for v in VERSIONS {
        let mut e = engine(v);
        join(&mut e);
        e.note_inbound(Instant::now());
        for _ in 0..2 {
            tick_with(&mut e, |_| {});
        }
        feed(&mut e, &effect(v, 1, 600));
        let mut seen: (u64, Vec<ActiveEffect>, Vec<EffectEvent>) = (0, Vec::new(), Vec::new());
        tick_with(&mut e, |ctx| {
            seen = (
                ctx.tick(),
                ctx.effects().to_vec(),
                ctx.events().effects().to_vec(),
            )
        });
        let (t, effects, events) = seen.clone();
        assert_eq!(effects.len(), 1, "{v:?}");
        let a = effects[0];
        assert_eq!((a.id, a.amplifier, a.duration), (1, 1, 600), "{v:?}");
        assert_eq!(a.received_tick, t, "{v:?}");
        assert_eq!(a.remaining(t + 100), Some(500));
        assert_eq!(a.remaining(t + 1000), Some(0));
        assert_eq!(events, [EffectEvent::Applied(a)], "{v:?}");
        // The same effect again: a new event and a new receive tick.
        tick_with(&mut e, |_| {});
        feed(&mut e, &effect(v, 1, 600));
        tick_with(&mut e, |ctx| {
            seen = (
                ctx.tick(),
                ctx.effects().to_vec(),
                ctx.events().effects().to_vec(),
            )
        });
        assert_eq!(seen.1.len(), 1, "{v:?}");
        assert_eq!(seen.1[0].received_tick, seen.0, "{v:?}");
        assert!(matches!(seen.2[..], [EffectEvent::Applied(_)]), "{v:?}");
        feed(&mut e, &remove_effect(v));
        tick_with(&mut e, |ctx| {
            seen = (0, ctx.effects().to_vec(), ctx.events().effects().to_vec())
        });
        assert!(seen.1.is_empty(), "{v:?}");
        assert_eq!(seen.2, [EffectEvent::Removed(1)], "{v:?}");
        // Infinite (1.19.4+ duration −1), then a respawn drops it (the behaviour waits for
        // the server position then: the events stay pending).
        feed(&mut e, &effect(v, 0, -1));
        e.handle(Inbound::Respawn {
            dimension: e.core.dimension.clone(),
            game_mode: GameMode::Survival,
            keep: 0,
        });
        assert!(e.core.active_effects.is_empty(), "{v:?}");
        assert!(
            matches!(e.core.pending.effects()[..], [EffectEvent::Applied(a), EffectEvent::Cleared] if a.remaining(1 << 40).is_none()),
            "{v:?} {:?}",
            e.core.pending.effects()
        );
    }
}

/// `Health::absorption` from our entity data, version-independent.
#[test]
fn absorption_from_own_entity_data() {
    for v in VERSIONS {
        let mut e = engine(v);
        join(&mut e);
        e.sim.test_set_own_id(ME);
        e.note_inbound(Instant::now());
        tick_with(&mut e, |_| {});
        feed(&mut e, &absorption(v, 4.0));
        let mut seen = (0.0, false);
        tick_with(&mut e, |ctx| {
            seen = (ctx.health().absorption, ctx.events().health_changed)
        });
        assert_eq!(seen, (4.0, true), "{v:?}");
        // update_health does not touch it.
        e.handle(Inbound::Health(Health {
            health: 10.0,
            ..Health::default()
        }));
        tick_with(&mut e, |ctx| seen = (ctx.health().absorption, false));
        assert_eq!(seen.0, 4.0, "{v:?}");
    }
}

/// Our air supply in our entity data (index 1: a short on 1.8, a varint after).
fn air(v: GameVersion, a: i16) -> RawPacket {
    let mut b = bytes::BytesMut::new();
    b.put_varint(ME);
    if v == GameVersion::V1_8_9 {
        // type 1 (short) << 5 | index 1
        b.put_u8(1 << 5 | 1);
        b.put_i16(a);
        b.put_u8(0x7f);
    } else {
        b.put_u8(1);
        b.put_varint(1);
        b.put_varint(i32::from(a));
        b.put_u8(0xff);
    }
    RawPacket::new(pid(v, "metadata"), b.freeze())
}

/// `TickContext::air_supply` from our entity data; a respawn forgets it (the server's new
/// player has full air; the legacy client's old value is only its own count, see
/// `air_supply`).
#[test]
fn air_supply_from_own_entity_data() {
    for v in VERSIONS {
        let mut e = engine(v);
        join(&mut e);
        e.sim.test_set_own_id(ME);
        e.note_inbound(Instant::now());
        let mut seen = Some(0);
        tick_with(&mut e, |ctx| seen = ctx.air_supply());
        assert_eq!(seen, None, "{v:?}");
        feed(&mut e, &air(v, 120));
        tick_with(&mut e, |ctx| seen = ctx.air_supply());
        assert_eq!(seen, Some(120), "{v:?}");
        feed(&mut e, &air(v, -5));
        tick_with(&mut e, |ctx| seen = ctx.air_supply());
        assert_eq!(seen, Some(-5), "{v:?}");
        e.handle(Inbound::Respawn {
            dimension: e.core.dimension.clone(),
            game_mode: GameMode::Survival,
            keep: 0,
        });
        assert_eq!(e.sim.air_supply(), None, "{v:?}");
    }
}

/// Our `max_health` 30 (20, +50 %) and `armor` 12.6 (10, +2.6), as the server syncs them (1.8.9
/// has no armor attribute).
fn feed_hud_attributes(e: &mut Engine<Box<dyn Sim>>, v: GameVersion, id: i32) {
    use ghast_protocol::{v1_8, v1_12_2, v1_16_5};
    let modifier = (uuid::Uuid::from_u128(9), 0.5, 1i8);
    if modern(v) {
        let a = |name, base, amount, op| crate::common::AttributeUpdate {
            name,
            base,
            modifiers: vec![("minecraft:test".into(), amount, op)],
        };
        // (the wire layer passes these two on for our own entity: its test)
        return e.handle(Inbound::Attributes {
            entity_id: id,
            attributes: vec![a("max_health", 20.0, 0.5, 1), a("armor", 10.0, 2.6, 0)],
        });
    }
    let mut b = bytes::BytesMut::new();
    let keys = match v {
        GameVersion::V1_16_5 => ["minecraft:generic.max_health", "minecraft:generic.armor"],
        _ => ["generic.maxHealth", "generic.armor"],
    };
    b.put_varint(id);
    b.put_i32(3);
    for (key, base, (uuid, amount, op)) in [
        ("generic.knockbackResistance", 0.0, modifier),
        (keys[0], 20.0, modifier),
        (keys[1], 10.0, (modifier.0, 2.6, 0)),
    ] {
        b.put_string(key).unwrap();
        b.put_f64(base);
        b.put_varint(1);
        b.put_slice(uuid.as_bytes());
        b.put_f64(amount);
        b.put_i8(op);
    }
    let id = match v {
        GameVersion::V1_8_9 => v1_8::play::clientbound::id::UPDATE_ATTRIBUTES,
        GameVersion::V1_12_2 => v1_12_2::play::clientbound::id::ENTITY_UPDATE_ATTRIBUTES,
        _ => v1_16_5::play::clientbound::id::ENTITY_UPDATE_ATTRIBUTES,
    };
    feed(e, &RawPacket::new(id, b.freeze()));
}

/// The attack indicator as the game draws it (`getAttackCooldownProgress(0)`): empty after a swing
/// and full when the whole time is over, half a tick behind the strength of a hit.
#[test]
fn attack_charge_is_the_indicator() {
    for v in VERSIONS {
        let mut e = engine(v);
        let old = v == GameVersion::V1_8_9;
        // (a sword: 12.5 ticks; the last one is no speed a player can have)
        for (speed, ticks, want) in [
            (1.6, 0, 0.0),
            (1.6, 12, 0.96),
            (1.6, 13, 1.0),
            (4.0, 4, 0.8),
            (4.0, 5, 1.0),
            (f64::INFINITY, 0, 0.0),
        ] {
            e.core.attack.speed = speed;
            e.core.hands.ticks_since_swing = ticks;
            let view = TickView {
                core: &e.core,
                world: &e.sim,
            };
            let want = if old { 1.0 } else { want };
            assert_eq!(view.attack_charge(), want, "{v:?}: {speed} {ticks}");
        }
    }
}

/// What the HUD shows of us beside health and food: experience, weather, maximum health and
/// armor, from the server's packets; a respawn is a new player.
#[test]
fn hud_state_on_every_version() {
    #[derive(Debug, PartialEq, Default, Clone, Copy)]
    struct Seen {
        xp: (i32, f32, i32),
        weather: (f32, f32),
        max_health: f32,
        armor: u8,
    }
    fn see(e: &mut Engine<Box<dyn Sim>>) -> Seen {
        let mut s = Seen::default();
        tick_with(e, |ctx| {
            let (x, w) = (ctx.experience(), ctx.weather());
            s = Seen {
                xp: (x.level, x.progress, x.total),
                weather: (w.rain, w.thunder),
                max_health: ctx.max_health(),
                armor: ctx.armor_points(),
            };
        });
        s
    }
    for v in VERSIONS {
        let mut e = engine(v);
        join(&mut e);
        e.note_inbound(Instant::now());
        let new = Seen {
            max_health: 20.0,
            ..Seen::default()
        };
        assert_eq!(see(&mut e), new, "{v:?}");
        let mut b = bytes::BytesMut::new();
        b.put_f32(0.25);
        b.put_varint(300);
        b.put_varint(4000);
        feed(&mut e, &RawPacket::new(pid(v, "experience"), b.freeze()));
        let state = |e: &mut _, reason: u8, value: f32| {
            let mut b = bytes::BytesMut::new();
            b.put_u8(reason);
            b.put_f32(value);
            feed(e, &RawPacket::new(pid(v, "game_state"), b.freeze()));
        };
        // Rain starts at 0 and rises; hostile levels stay levels.
        state(&mut e, 1, 0.0);
        assert_eq!(see(&mut e).weather, (0.0, 0.0), "{v:?}");
        state(&mut e, 7, f32::NAN);
        state(&mut e, 8, 9.0);
        assert_eq!(see(&mut e).weather, (0.0, 1.0), "{v:?}");
        state(&mut e, 7, 0.5);
        state(&mut e, 8, 0.25);
        // Another entity's attributes are not ours.
        feed_hud_attributes(&mut e, v, ME + 1);
        assert_eq!(see(&mut e).max_health, 20.0, "{v:?}");
        feed_hud_attributes(&mut e, v, ME);
        let legacy_armor = v == GameVersion::V1_8_9;
        let all = Seen {
            xp: (300, 0.25, 4000),
            weather: (0.5, 0.25),
            max_health: 30.0,
            armor: if legacy_armor { 0 } else { 12 },
        };
        assert_eq!(see(&mut e), all, "{v:?}");
        assert_eq!(e.core.shown.weather.thunder_drawn(), 0.125);
        if legacy_armor {
            // Iron helmet and boots, a pumpkin instead of a helmet, diamond chestplate.
            let put = |e: &mut Engine<Box<dyn Sim>>, slot, id| {
                let s = ghast_inventory::Stack::new(id, 1, 0);
                e.core.inv.on_set_slot(0, slot, Some(s));
            };
            put(&mut e, 5, 306);
            put(&mut e, 8, 309);
            assert_eq!(see(&mut e).armor, 4);
            put(&mut e, 5, 86);
            put(&mut e, 6, 311);
            assert_eq!(see(&mut e).armor, 10);
        }
        // The same world: the weather goes on. Another one is dry.
        let other = "minecraft:other".to_owned();
        for (dimension, weather) in [(e.core.dimension.clone(), (0.5, 0.25)), (other, (0.0, 0.0))] {
            e.handle(Inbound::Respawn {
                dimension,
                game_mode: GameMode::Survival,
                keep: 0,
            });
            // (the behaviour waits for the server's position now)
            let s = e.core.shown;
            assert_eq!(s.experience, Default::default(), "{v:?}");
            assert_eq!((s.max_health, s.armor), (20.0, 0.0), "{v:?}");
            assert_eq!((s.weather.rain, s.weather.thunder), weather, "{v:?}");
        }
    }
}

/// The spawn point, our hurt statuses (26.x: the damage event) and our death with its killer.
#[test]
fn spawn_point_hurt_and_death() {
    for v in VERSIONS {
        let mut e = engine(v);
        join(&mut e);
        e.note_inbound(Instant::now());
        tick_with(&mut e, |_| {});
        // spawn_position: (-3, 70, 12).
        let mut b = bytes::BytesMut::new();
        let (x, y, z) = (-3i64, 70i64, 12i64);
        if v == GameVersion::V1_8_9 || v == GameVersion::V1_12_2 {
            b.put_i64(((x & 0x3ff_ffff) << 38) | ((y & 0xfff) << 26) | (z & 0x3ff_ffff));
        } else {
            if modern(v) {
                b.put_varint(19);
                b.put_slice(b"minecraft:overworld");
            }
            b.put_i64(((x & 0x3ff_ffff) << 38) | ((z & 0x3ff_ffff) << 12) | (y & 0xfff));
            if modern(v) {
                b.put_f32(90.0);
                b.put_f32(-10.0);
            }
        }
        feed(&mut e, &RawPacket::new(pid(v, "spawn"), b.freeze()));
        // Hurt: status 2 (legacy) / damage_event with attacker 42 (26.x).
        let hurt = if modern(v) {
            let mut b = bytes::BytesMut::new();
            b.put_varint(ME);
            b.put_varint(3);
            b.put_varint(43);
            b.put_varint(43);
            b.put_u8(0);
            let id = modern_cb_id!(v, DAMAGE_EVENT);
            RawPacket::new(id, b.freeze())
        } else {
            let mut b = bytes::BytesMut::new();
            b.put_i32(ME);
            b.put_i8(2);
            RawPacket::new(pid(v, "status"), b.freeze())
        };
        feed(&mut e, &hurt);
        // Death: 1.8 – 1.16.5 combat_event "entity dead" (player, killer 42, JSON message);
        // 26.x player_combat_kill (player, NBT text component).
        let mut b = bytes::BytesMut::new();
        let death_id = match v {
            GameVersion::V1_8_9 | GameVersion::V1_12_2 | GameVersion::V1_16_5 => {
                b.put_varint(2);
                b.put_varint(ME);
                b.put_i32(42);
                let msg = br#"{"text":"slain"}"#;
                b.put_varint(msg.len() as i32);
                b.put_slice(msg);
                match v {
                    GameVersion::V1_8_9 => {
                        ghast_protocol::v1_8::play::clientbound::id::COMBAT_EVENT
                    }
                    GameVersion::V1_12_2 => {
                        ghast_protocol::v1_12_2::play::clientbound::id::COMBAT_EVENT
                    }
                    _ => ghast_protocol::v1_16_5::play::clientbound::id::COMBAT_EVENT,
                }
            }
            _ => {
                b.put_varint(ME);
                // TAG_String "slain" (network NBT: no root name).
                b.put_u8(8);
                b.put_u16(5);
                b.put_slice(b"slain");
                modern_cb_id!(v, DEATH_COMBAT_EVENT)
            }
        };
        feed(&mut e, &RawPacket::new(death_id, b.freeze()));
        let mut seen = None;
        tick_with(&mut e, |ctx| {
            seen = Some((
                ctx.tick(),
                ctx.spawn_position().cloned(),
                ctx.events().hurt().to_vec(),
                ctx.last_hurt_tick(),
                ctx.events().deaths().to_vec(),
            ))
        });
        let (t, spawn, hurt, last_hurt, deaths) = seen.unwrap();
        let spawn = spawn.unwrap();
        assert_eq!(
            spawn.pos,
            ghast_protocol::BlockPos::new(-3, 70, 12),
            "{v:?}"
        );
        if modern(v) {
            assert_eq!((spawn.yaw, spawn.pitch), (90.0, -10.0));
            assert_eq!(spawn.dimension.as_deref(), Some("minecraft:overworld"));
            assert_eq!(hurt.len(), 1);
            assert_eq!(
                (hurt[0].source_type, hurt[0].attacker, hurt[0].direct),
                (Some(3), Some(42), Some(42))
            );
        } else {
            assert_eq!(hurt.len(), 1, "{v:?}");
            assert_eq!(hurt[0].status, Some(2), "{v:?}");
        }
        assert_eq!(last_hurt, Some(t), "{v:?}");
        assert_eq!(deaths.len(), 1, "{v:?}");
        assert_eq!(deaths[0].entity_id, ME);
        let killer = if modern(v) { None } else { Some(42) };
        assert_eq!(deaths[0].killer_id, killer, "{v:?}");
        assert_eq!(deaths[0].message.plain(), "slain", "{v:?}");
    }
}

/// A team with Alice on it in the version's team packet layout (red, no friendly fire).
/// The version's velocity packet for `id` (legacy: i16 / 8000; 26.x: the packed vector) and the
/// motion the client reads from it.
fn velocity(v: GameVersion, id: i32, m: [f64; 3]) -> (RawPacket, Vec3) {
    let mut b = bytes::BytesMut::new();
    b.put_varint(id);
    let read = if modern(v) {
        let p = ghast_protocol::types::LpVec3::from_vec3(m);
        p.write(&mut b);
        p.to_vec3()
    } else {
        for c in m {
            b.put_i16((c * 8000.0) as i16);
        }
        m
    };
    (
        RawPacket::new(pid(v, "velocity"), b.freeze()),
        Vec3::new(read[0], read[1], read[2]),
    )
}

/// An explosion at (0, 64, 0) pushing the player by `m` (26.x: no blocks, a plain particle, a
/// registry sound).
fn explosion(v: GameVersion, m: [f32; 3]) -> RawPacket {
    let mut b = bytes::BytesMut::new();
    if modern(v) {
        for c in [0.0, 64.0, 0.0] {
            b.put_f64(c);
        }
        b.put_f32(3.0);
        b.put_i32(0);
        b.put_u8(1);
        for c in m {
            b.put_f64(f64::from(c));
        }
        b.put_varint(0); // particle type 0 (no data)
        b.put_varint(1); // sound: registry id 0
        b.put_varint(0); // no block particles
        #[cfg(feature = "v26_3")]
        if v == GameVersion::V26_3 {
            b.put_u8(1); // 26.3: play the sound
        }
    } else {
        for c in [0.0, 64.0, 0.0, 3.0] {
            b.put_f32(c);
        }
        b.put_i32(0);
        for c in m {
            b.put_f32(c);
        }
    }
    RawPacket::new(pid(v, "explosion"), b.freeze())
}

/// Our velocity packets and explosion pushes reach the behaviour as knockback events in arrival
/// order (another entity's velocity does not), once.
#[test]
fn knockback_events() {
    for v in VERSIONS {
        let mut e = engine(v);
        join(&mut e);
        e.note_inbound(Instant::now());
        tick_with(&mut e, |_| {});
        let (own, motion) = velocity(v, ME, [0.25, 0.375, -0.125]);
        let (other, _) = velocity(v, ME + 1, [0.5, 0.5, 0.5]);
        feed(&mut e, &own);
        feed(&mut e, &other);
        feed(&mut e, &explosion(v, [0.5, 0.25, -1.0]));
        let mut seen = Vec::new();
        tick_with(&mut e, |ctx| seen = ctx.events().knockback().to_vec());
        let kinds: Vec<(Vec3, bool)> = seen.iter().map(|k| (k.motion, k.explosion)).collect();
        assert_eq!(
            kinds,
            [(motion, false), (Vec3::new(0.5, 0.25, -1.0), true)],
            "{v:?}"
        );
        tick_with(&mut e, |ctx| seen = ctx.events().knockback().to_vec());
        assert!(seen.is_empty(), "{v:?}");
    }
}

/// Team `red` with the member `Alice`, who (from 1.9 on) pushes nobody.
pub(super) fn team_packet(v: GameVersion) -> RawPacket {
    let mut b = bytes::BytesMut::new();
    b.put_string("red").unwrap();
    b.put_i8(0);
    let nbt = |b: &mut bytes::BytesMut, s: &str| {
        b.put_u8(8);
        b.put_u16(s.len() as u16);
        b.put_slice(s.as_bytes());
    };
    let id = match v {
        GameVersion::V1_8_9 | GameVersion::V1_12_2 => {
            for s in ["Red", "[R] ", ""] {
                b.put_string(s).unwrap();
            }
            b.put_u8(0);
            b.put_string("always").unwrap();
            if v == GameVersion::V1_12_2 {
                b.put_string("never").unwrap();
            }
            b.put_i8(12);
            if v == GameVersion::V1_8_9 {
                ghast_protocol::v1_8::play::clientbound::id::SCOREBOARD_TEAM
            } else {
                ghast_protocol::v1_12_2::play::clientbound::id::TEAMS
            }
        }
        GameVersion::V1_16_5 => {
            b.put_string(r#"{"text":"Red"}"#).unwrap();
            b.put_u8(0);
            b.put_string("always").unwrap();
            b.put_string("never").unwrap();
            b.put_varint(12);
            b.put_string(r#"{"text":"[R] "}"#).unwrap();
            b.put_string(r#"{"text":""}"#).unwrap();
            ghast_protocol::v1_16_5::play::clientbound::id::TEAMS
        }
        GameVersion::V26_1 => {
            nbt(&mut b, "Red");
            b.put_u8(0);
            b.put_varint(0);
            b.put_varint(1);
            b.put_varint(12);
            nbt(&mut b, "[R] ");
            nbt(&mut b, "");
            ghast_protocol::v26_1::play::clientbound::id::TEAMS
        }
        _ => {
            nbt(&mut b, "Red");
            nbt(&mut b, "[R] ");
            nbt(&mut b, "");
            b.put_varint(0);
            b.put_varint(1);
            b.put_u8(1);
            b.put_varint(12);
            b.put_u8(0);
            modern_cb_id!(v, TEAMS)
        }
    };
    b.put_varint(1);
    b.put_string("Alice").unwrap();
    RawPacket::new(id, b.freeze())
}

/// The scoreboard teams on every version, only with the interest; a join clears them (26.x: a
/// reconfiguration).
#[test]
fn teams_on_every_version() {
    for v in VERSIONS {
        let mut e = engine(v);
        join(&mut e);
        e.note_inbound(Instant::now());
        // Without the interest the packet is ignored.
        feed(&mut e, &team_packet(v));
        assert!(e.core.teams.is_none());
        e.track_teams(true);
        feed(&mut e, &team_packet(v));
        let mut seen = None;
        tick_with(&mut e, |ctx| {
            seen = ctx.teams().and_then(|t| t.team_of("Alice")).cloned();
        });
        let t = seen.unwrap_or_else(|| panic!("{v:?}"));
        assert_eq!((&*t.name, t.prefix.as_str()), ("red", "[R] "), "{v:?}");
        assert_eq!((t.color, t.friendly_fire), (Some(12), false), "{v:?}");
        let rule = if v == GameVersion::V1_8_9 {
            "always"
        } else {
            "never"
        };
        assert_eq!(t.collision_rule, rule, "{v:?}");
        if modern(v) {
            e.handle(Inbound::StartConfiguration);
        }
        join(&mut e);
        assert!(e.core.teams.as_ref().unwrap().is_empty(), "{v:?}");
    }
}
