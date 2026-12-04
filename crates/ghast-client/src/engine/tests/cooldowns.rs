//! Item cooldowns through the engine (`crate::cooldown`): the server's `set_cooldown` decoded by
//! the version's packet path (1.12.2 / 1.16.5 an item id, 26.x a group), counted in the player
//! tick, removed by a 0, the events, the queries and the reset with a new player entity; 1.8.9
//! has none. The vanilla behaviour itself is proven by the `cooldowns.jsonl.gz` replays.

use super::tests::{Script, engine, join};
use super::*;
use crate::cooldown::{CooldownEvent, CooldownKey};
use crate::version::ClientVersion;
use ghast_protocol::RawPacket;
use ghast_protocol::codec::McWrite;

/// Runs `n` ticks; the cooldown events and `key`'s ticks left the behaviour saw in each.
fn ticks(
    e: &mut Engine<Box<dyn Sim>>,
    n: usize,
    key: &CooldownKey,
) -> Vec<(Vec<CooldownEvent>, Option<i32>)> {
    let t0 = Instant::now();
    let mut seen = Vec::new();
    for _ in 0..n {
        e.note_inbound(t0);
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            seen.push((
                ctx.events().cooldowns().to_vec(),
                ctx.item_cooldowns().get(key).map(|c| c.ticks_left),
            ));
        });
        e.tick(&mut b, t0);
    }
    seen
}

fn decode<V: ClientVersion>(raw: &RawPacket) -> Inbound {
    let mut wire = V::Wire::default();
    V::decode_play(raw, &mut wire)
        .unwrap()
        .expect("set_cooldown decoded")
}

fn legacy_packet(id: i32, item: i32, ticks: i32) -> RawPacket {
    let mut b = bytes::BytesMut::new();
    b.put_varint(item);
    b.put_varint(ticks);
    RawPacket::new(id, b.freeze())
}

fn started(key: &CooldownKey, ticks: i32) -> CooldownEvent {
    CooldownEvent::Started {
        key: key.clone(),
        ticks,
        from_server: true,
    }
}

#[cfg(feature = "v1_16_5")]
#[test]
fn server_cooldowns_1_16_5() {
    use crate::version::V1_16_5;
    use ghast_protocol::v1_16_5::play::clientbound::id;
    let mut e = engine(GameVersion::V1_16_5);
    join(&mut e);
    let pearl = ghast_data::v1_16_5::Item::from_name("ender_pearl")
        .map(|i| i32::from(i.id()))
        .unwrap();
    let key = CooldownKey::Item(pearl);
    let p = decode::<V1_16_5>(&legacy_packet(id::SET_COOLDOWN, pearl, 3));
    assert_eq!(
        p,
        Inbound::ItemCooldown {
            key: key.clone(),
            ticks: 3
        }
    );
    e.handle(p);
    // the behaviour's tick comes before the player tick's count
    let seen = ticks(&mut e, 4, &key);
    assert_eq!(seen[0], (vec![started(&key, 3)], Some(3)));
    assert_eq!(seen[1], (vec![], Some(2)));
    assert_eq!(seen[2], (vec![], Some(1)));
    assert_eq!(
        seen[3],
        (vec![CooldownEvent::Ended { key: key.clone() }], None)
    );
    assert!(e.core.cooldowns.is_empty());
    // a pearl stack cools down while it is kept; the fraction as vanilla's
    e.handle(decode::<V1_16_5>(&legacy_packet(
        id::SET_COOLDOWN,
        pearl,
        4,
    )));
    let mut q = None;
    let t0 = Instant::now();
    e.note_inbound(t0);
    e.tick(
        &mut Script(|ctx: &mut TickContext<'_>| {
            q = ctx.item_cooldown(&ghast_inventory::Stack::new(pearl, 16, 0));
        }),
        t0,
    );
    let q = q.unwrap();
    assert_eq!((q.ticks_left, q.duration, q.fraction), (4, 4, 1.0));
    // 0 removes it
    e.handle(decode::<V1_16_5>(&legacy_packet(
        id::SET_COOLDOWN,
        pearl,
        0,
    )));
    let seen = ticks(&mut e, 1, &key);
    assert_eq!(
        seen[0],
        (vec![CooldownEvent::Removed { key: key.clone() }], None)
    );
    // a new player entity has none
    e.handle(decode::<V1_16_5>(&legacy_packet(
        id::SET_COOLDOWN,
        pearl,
        40,
    )));
    assert!(!e.core.cooldowns.is_empty());
    e.handle(Inbound::Respawn {
        dimension: "0".into(),
        game_mode: GameMode::Survival,
        keep: 0,
    });
    assert!(e.core.cooldowns.is_empty());
}

#[cfg(feature = "v1_12_2")]
#[test]
fn server_cooldowns_1_12_2() {
    use crate::version::V1_12_2;
    use ghast_protocol::v1_12_2::play::clientbound::id;
    let mut e = engine(GameVersion::V1_12_2);
    join(&mut e);
    let key = CooldownKey::Item(442);
    e.handle(decode::<V1_12_2>(&legacy_packet(id::SET_COOLDOWN, 442, 2)));
    let seen = ticks(&mut e, 3, &key);
    assert_eq!(seen[0], (vec![started(&key, 2)], Some(2)));
    assert_eq!(seen[2].1, None);
}

#[cfg(feature = "v1_8")]
#[test]
fn no_cooldowns_on_1_8_9() {
    let mut e = engine(GameVersion::V1_8_9);
    join(&mut e);
    assert_eq!(
        GameVersion::V1_8_9.caps().item_cooldowns,
        crate::version::ItemCooldownRules::None
    );
    e.handle(Inbound::ItemCooldown {
        key: CooldownKey::Item(368),
        ticks: 20,
    });
    assert!(e.core.cooldowns.is_empty());
    let seen = ticks(&mut e, 1, &CooldownKey::Item(368));
    assert_eq!(seen[0], (vec![], None));
}

#[cfg(feature = "v26_1")]
#[test]
fn group_cooldowns_26_1() {
    use crate::version::V26_1;
    use ghast_protocol::v26_1::play::clientbound::id;
    let mut e = engine(GameVersion::V26_1);
    join(&mut e);
    e.core.client_loaded = true;
    e.core.ready = true;
    let v = ghast_inventory::Version::V26_1;
    let pearl = ghast_inventory::modern::item_id(v, "ender_pearl").unwrap();
    // the group as sent, and a bare path (an identifier's default namespace)
    for (sent, key) in [
        ("minecraft:ender_pearl", "minecraft:ender_pearl"),
        ("ender_pearl", "minecraft:ender_pearl"),
        ("test:throw", "test:throw"),
    ] {
        let mut b = bytes::BytesMut::new();
        b.put_string(sent).unwrap();
        b.put_varint(5);
        let p = decode::<V26_1>(&RawPacket::new(id::SET_COOLDOWN, b.freeze()));
        assert_eq!(
            p,
            Inbound::ItemCooldown {
                key: CooldownKey::Group(key.into()),
                ticks: 5
            }
        );
        e.handle(p);
    }
    let mut q = (None, None);
    let t0 = Instant::now();
    e.note_inbound(t0);
    e.tick(
        &mut Script(|ctx: &mut TickContext<'_>| {
            q = (
                ctx.item_cooldown(&ghast_inventory::Stack::new(pearl, 16, 0)),
                ctx.held_cooldown(),
            );
        }),
        t0,
    );
    let (pearl_cd, held) = q;
    assert_eq!(
        pearl_cd.map(|c| (c.key, c.ticks_left)),
        Some((CooldownKey::Group("minecraft:ender_pearl".into()), 5))
    );
    // nothing in the hand
    assert_eq!(held, None);
    assert_eq!(e.core.cooldowns.iter().count(), 2);
}
