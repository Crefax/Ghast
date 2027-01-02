//! The fake server's packets for 1.8.9, 1.12.2 and 1.16.5.

// each version's feature uses a part of the shared helpers
#![allow(unused_imports, unused_macros, dead_code)]

use bytes::{BufMut, Bytes, BytesMut};
use ghast_client::{BlockPos, GameVersion};
use ghast_protocol::nbt::RawNbt;
use ghast_protocol::types::{ByteString, Uuid};
use ghast_protocol::{PacketSet, RawPacket};

use super::{Conn, In, Item, Menu, PLAYER, Proto, paletted, section_states};

fn raw<P: ghast_protocol::Packet>(p: &P) -> RawPacket {
    RawPacket::from_packet(p).unwrap()
}

fn json(text: &str) -> ByteString {
    ByteString::from(format!(r#"{{"text":"{text}"}}"#))
}

fn item_id(game: GameVersion, name: &str) -> i32 {
    let name = name.trim_end_matches("{stone}");
    ghast_ext::item_id(game, name).unwrap_or_else(|| panic!("no item {name}"))
}

/// `{CanDestroy: ["minecraft:stone"]}` for an item `name{stone}`.
fn item_nbt(name: &str) -> Option<RawNbt> {
    use ghast_protocol::nbt::{Compound, List, NamedTag, Tag};
    let list = Tag::List(List {
        elem_type: 8,
        items: vec![Tag::String("minecraft:stone".into())],
    });
    name.ends_with("{stone}").then(|| {
        RawNbt::from_named(&NamedTag {
            name: String::new(),
            tag: Tag::Compound(Compound(vec![("CanDestroy".into(), list)])),
        })
        .unwrap()
    })
}

/// A mob's legacy network type (1.8 / 1.12: the old numeric mob ids).
fn legacy_mob(kind: &str) -> u8 {
    match kind {
        "zombie" => 54,
        "pig" => 90,
        "horse" => 100,
        _ => panic!("no legacy id for {kind}"),
    }
}

/// The 1.8 / 1.12 name of a window.
fn legacy_menu(menu: Menu) -> &'static str {
    match menu {
        Menu::Chest => "minecraft:chest",
        Menu::Furnace => "minecraft:furnace",
        Menu::Mount => "EntityHorse",
        Menu::Shulker => "minecraft:shulker_box",
    }
}

/// `id << 4 | meta`: meta 0, but a chest faces north (2; 0 is not a chest state).
fn legacy_state(id: u32, name: &str) -> u32 {
    id << 4 | if name == "chest" { 2 } else { 0 }
}

/// A legacy title packet's action, text and times (fade in, stay, fade out).
type TitleRow = (i32, Option<&'static str>, Option<(i32, i32, i32)>);

/// `/title @s times 5 20 5`, `subtitle "sub"`, `title "Hello"` (`times`: the times action).
fn title_rows(times: i32) -> [TitleRow; 3] {
    [
        (times, None, Some((5, 20, 5))),
        (1, Some("sub"), None),
        (0, Some("Hello"), None),
    ]
}

/// The bobber splash sound at `p` (1.8: `named_sound_effect` `random.splash`; 1.12:
/// `sound_effect` 153 `entity.bobber.splash`, category neutral): the bite on these versions.
fn splash(packet: i32, named: bool, p: [f64; 3]) -> RawPacket {
    use ghast_protocol::McWrite;
    let mut b = BytesMut::new();
    if named {
        b.put_string("random.splash").unwrap();
    } else {
        b.put_varint(153);
        b.put_varint(6);
    }
    for v in p {
        b.put_i32((v * 8.0) as i32);
    }
    b.put_f32(0.25);
    if named {
        b.put_u8(63);
    } else {
        b.put_f32(1.0);
    }
    RawPacket::new(packet, b.freeze())
}

/// 1.12.2 / 1.16.5: a horse's flags byte at `index` set to tame + saddled.
fn horse_flags(packet: i32, id: i32, index: u8) -> RawPacket {
    use ghast_protocol::McWrite;
    let mut b = BytesMut::new();
    b.put_varint(id);
    b.put_u8(index);
    b.put_varint(0);
    b.put_u8(6);
    b.put_u8(0xff);
    RawPacket::new(packet, b.freeze())
}

/// The version's `world_border` "initialize" of [`Proto::border`].
macro_rules! shrinking_border {
    ($v:ident) => {
        ghast_protocol::$v::play::clientbound::WorldBorder {
            action: 3,
            radius: None,
            x: Some(8.0),
            z: Some(-8.0),
            old_radius: Some(60.0),
            new_radius: Some(40.0),
            speed: Some(1_000_000),
            portal_boundary: Some(29_999_984),
            warning_time: Some(15),
            warning_blocks: Some(5),
        }
    };
}

fn uuid(id: i32) -> Uuid {
    Uuid::from_u128(0x1000 + id as u128)
}

#[cfg(feature = "v1_8")]
pub struct P18;

#[cfg(feature = "v1_8")]
impl Proto for P18 {
    const GAME: GameVersion = GameVersion::V1_8_9;

    fn state(name: &str) -> u32 {
        if name == "air" {
            return 0;
        }
        legacy_state(
            u32::from(ghast_data::v1_8::Block::from_name(name).unwrap().id()),
            name,
        )
    }

    async fn login(c: &mut Conn) -> String {
        use ghast_protocol::v1_8::login;
        c.recv().await.unwrap();
        let name = c
            .recv()
            .await
            .unwrap()
            .decode_as::<login::serverbound::LoginStart>()
            .unwrap()
            .username
            .to_string();
        c.send(&raw(&login::clientbound::Success {
            uuid: ByteString::from(ghast_auth::offline::offline_uuid(&name).to_string()),
            username: ByteString::from(name.as_str()),
        }))
        .await;
        name
    }

    fn join() -> Vec<RawPacket> {
        vec![raw(&ghast_protocol::v1_8::play::clientbound::Login {
            entity_id: PLAYER,
            game_mode: 0,
            dimension: 0,
            difficulty: 1,
            max_players: 20,
            level_type: ByteString::from("flat"),
            reduced_debug_info: false,
        })]
    }

    fn chunk(cx: i32, cz: i32, state: &dyn Fn([i32; 3]) -> u32) -> RawPacket {
        let mut d = BytesMut::with_capacity(2 * 12_288 + 256);
        for sy in 3..5 {
            for s in section_states(cx, sy, cz, state) {
                d.put_u16_le(s as u16);
            }
        }
        d.put_bytes(0, 2 * 2048);
        d.put_bytes(0xff, 2 * 2048);
        d.put_bytes(1, 256);
        raw(&ghast_protocol::v1_8::play::clientbound::MapChunk {
            x: cx,
            z: cz,
            ground_up: true,
            bit_map: 0b11000,
            chunk_data: d.freeze(),
        })
    }

    fn items(window: u8, items: &[Item]) -> RawPacket {
        use ghast_protocol::types::slot::legacy::{ItemStack, Slot};
        raw(&ghast_protocol::v1_8::play::clientbound::WindowItems {
            window_id: window,
            items: items
                .iter()
                .map(|i| {
                    Slot(i.map(|(n, k)| ItemStack {
                        id: item_id(Self::GAME, n) as i16,
                        count: k,
                        damage: 0,
                        nbt: item_nbt(n),
                    }))
                })
                .collect(),
        })
    }

    fn position([x, y, z]: [f64; 3], yaw: f32, _teleport_id: i32) -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::Position {
            x,
            y,
            z,
            yaw,
            pitch: 0.0,
            flags: 0,
        })
    }

    fn keep_alive(id: i32) -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::KeepAlive { keep_alive_id: id })
    }

    fn chat(text: &str) -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::Chat {
            message: json(text),
            position: 0,
        })
    }

    fn unload(x: i32, z: i32) -> RawPacket {
        // a full chunk without sections
        raw(&ghast_protocol::v1_8::play::clientbound::MapChunk {
            x,
            z,
            ground_up: true,
            bit_map: 0,
            chunk_data: Bytes::new(),
        })
    }

    fn block_change(location: BlockPos, state: u32) -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::BlockChange {
            location,
            r#type: state as i32,
        })
    }

    fn open_menu(window: u8, menu: Menu) -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::OpenWindow {
            window_id: window,
            inventory_type: ByteString::from(legacy_menu(menu)),
            window_title: json("Chest"),
            slot_count: menu.slots() as u8,
            entity_id: (menu == Menu::Mount).then_some(77),
        })
    }

    fn confirm(window: u8, action: i16) -> Option<RawPacket> {
        Some(raw(&ghast_protocol::v1_8::play::clientbound::Transaction {
            window_id: window as i8,
            action,
            accepted: true,
        }))
    }

    fn spawn_orb(id: i32, [x, y, z]: [f64; 3]) -> RawPacket {
        raw(
            &ghast_protocol::v1_8::play::clientbound::SpawnEntityExperienceOrb {
                entity_id: id,
                x: (x * 32.0) as i32,
                y: (y * 32.0) as i32,
                z: (z * 32.0) as i32,
                count: 1,
            },
        )
    }

    fn spawn_mob(id: i32, kind: &str, [x, y, z]: [f64; 3]) -> RawPacket {
        raw(
            &ghast_protocol::v1_8::play::clientbound::SpawnEntityLiving {
                entity_id: id,
                r#type: legacy_mob(kind),
                x: (x * 32.0) as i32,
                y: (y * 32.0) as i32,
                z: (z * 32.0) as i32,
                yaw: 0,
                pitch: 0,
                head_pitch: 0,
                velocity: ghast_protocol::v1_8::types::Vec3i16 { x: 0, y: 0, z: 0 },
                metadata: Vec::new(),
            },
        )
    }

    fn collect(collected: i32, collector: i32) -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::Collect {
            collected_entity_id: collected,
            collector_entity_id: collector,
        })
    }

    fn destroy(id: i32) -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::EntityDestroy {
            entity_ids: vec![id],
        })
    }

    fn status(id: i32, status: i8) -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::EntityStatus {
            entity_id: id,
            entity_status: status,
        })
    }

    fn seat(vehicle: Option<i32>, _from: i32) -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::AttachEntity {
            entity_id: PLAYER,
            vehicle_id: vehicle.unwrap_or(-1),
            leash: false,
        })
    }

    fn swing(id: i32) -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::Animation {
            entity_id: id,
            animation: 0,
        })
    }

    fn bobber(id: i32, owner: i32, [x, y, z]: [f64; 3]) -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::SpawnEntity {
            entity_id: id,
            r#type: 90,
            x: (x * 32.0) as i32,
            y: (y * 32.0) as i32,
            z: (z * 32.0) as i32,
            pitch: 0,
            yaw: 0,
            object_data: owner,
            velocity: Some(ghast_protocol::v1_8::types::Vec3i16 { x: 0, y: 0, z: 0 }),
        })
    }

    fn cooldown(_item: &str, _ticks: i32) -> Option<RawPacket> {
        None
    }

    fn health(health: f32, food: i32) -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::UpdateHealth {
            health,
            food,
            food_saturation: 5.0,
        })
    }

    fn adventure() -> RawPacket {
        use ghast_protocol::v1_8::play::clientbound::{GameStateChange, GameStateChangeReason};
        raw(&GameStateChange {
            reason: GameStateChangeReason(3),
            game_mode: 2.0,
        })
    }

    fn time(age: i64) -> RawPacket {
        // a negative day time: the day clock stands still
        raw(&ghast_protocol::v1_8::play::clientbound::UpdateTime { age, time: -6000 })
    }

    fn border() -> RawPacket {
        raw(&shrinking_border!(v1_8))
    }

    fn no_use_flags() -> Option<RawPacket> {
        None
    }

    fn respawn() -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::Respawn {
            dimension: 0,
            difficulty: 1,
            gamemode: 0,
            level_type: ByteString::from("flat"),
        })
    }

    fn tab_answer(_id: Option<i32>, matches: &[&str]) -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::TabComplete {
            matches: matches.iter().map(|m| ByteString::from(*m)).collect(),
        })
    }

    fn titles() -> Vec<RawPacket> {
        title_rows(2)
            .into_iter()
            .map(|(action, t, times): TitleRow| {
                raw(&ghast_protocol::v1_8::play::clientbound::Title {
                    action,
                    text: t.map(json),
                    fade_in: times.map(|t| t.0),
                    stay: times.map(|t| t.1),
                    fade_out: times.map(|t| t.2),
                })
            })
            .collect()
    }

    fn sign_names() -> (&'static str, &'static str) {
        ("sign", "standing_sign")
    }

    fn bed_block() -> &'static str {
        "bed"
    }

    fn open_sign(location: BlockPos) -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::OpenSignEntity { location })
    }

    fn sleep(bed: Option<BlockPos>) -> RawPacket {
        use ghast_protocol::v1_8::play::clientbound as cb;
        match bed {
            Some(location) => raw(&cb::Bed {
                entity_id: PLAYER,
                location,
            }),
            None => raw(&cb::Animation {
                entity_id: PLAYER,
                animation: 2,
            }),
        }
    }

    fn bite(at: [f64; 3]) -> RawPacket {
        splash(
            ghast_protocol::v1_8::play::clientbound::id::NAMED_SOUND_EFFECT,
            true,
            at,
        )
    }

    fn move_entity(id: i32, [x, y, z]: [f64; 3]) -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::EntityTeleport {
            entity_id: id,
            x: (x * 32.0).floor() as i32,
            y: (y * 32.0).floor() as i32,
            z: (z * 32.0).floor() as i32,
            yaw: 0,
            pitch: 0,
            on_ground: true,
        })
    }

    fn saddle(id: i32) -> RawPacket {
        use ghast_protocol::McWrite;
        // the horse flags: entry 16, int (type 2), tame (2) + saddled (4)
        let mut b = BytesMut::new();
        b.put_varint(id);
        b.put_u8(2 << 5 | 16);
        b.put_i32(6);
        b.put_u8(0x7f);
        RawPacket::new(
            ghast_protocol::v1_8::play::clientbound::id::ENTITY_METADATA,
            b.freeze(),
        )
    }

    fn decode(raw: &RawPacket) -> (&'static str, In) {
        use ghast_protocol::v1_8::play::serverbound::ServerboundPlayPacket as Sb;
        let Ok(p) = Sb::decode_raw(raw) else {
            return ("?", In::Other);
        };
        let name = p.name();
        let i = match p {
            Sb::Chat(m) => In::Chat(m.message.to_string()),
            Sb::UpdateSign(s) => In::Sign {
                pos: s.location,
                lines: [s.text1, s.text2, s.text3, s.text4].map(|l| l.to_string()),
            },
            Sb::CustomPayload(c) if matches!(&*c.channel, "MC|BEdit" | "MC|BSign") => In::Book {
                sign: &*c.channel == "MC|BSign",
                body: c.data.to_vec(),
            },
            Sb::EntityAction(a) if a.action_id.0 == 2 => In::LeaveBed,
            Sb::EntityAction(a) if a.action_id.0 == 5 => In::RideJump(a.jump_boost),
            Sb::BlockDig(d) => In::Dig {
                status: d.status,
                pos: d.location,
                seq: None,
            },
            Sb::BlockPlace(b) if b.direction < 0 => In::UseItem { seq: None },
            Sb::BlockPlace(b) => In::Place {
                pos: b.location,
                face: i32::from(b.direction),
                seq: None,
            },
            Sb::UseEntity(u) if u.mouse == 1 => In::Attack(u.target),
            Sb::UseEntity(u) if u.mouse == 0 => In::Interact(u.target),
            Sb::SteerVehicle(v) if v.jump & 2 != 0 => In::Sneak,
            Sb::HeldItemSlot(h) => In::Held(h.slot_id),
            Sb::ClientCommand(c) if c.payload.0 == 0 => In::Respawn,
            Sb::TabComplete(t) => In::TabComplete {
                id: None,
                text: t.text.to_string(),
            },
            Sb::WindowClick(w) => In::Click {
                window: i32::from(w.window_id),
                slot: w.slot,
                button: w.mouse_button,
                mode: i32::from(w.mode),
                action: w.action,
            },
            Sb::Position(m) => In::Move {
                pos: Some([m.x, m.y, m.z]),
                look: None,
            },
            Sb::PositionLook(m) => In::Move {
                pos: Some([m.x, m.y, m.z]),
                look: Some((m.yaw, m.pitch)),
            },
            Sb::Look(m) => In::Move {
                pos: None,
                look: Some((m.yaw, m.pitch)),
            },
            _ => In::Other,
        };
        (name, i)
    }
}

/// The 1.12.2 / 1.16.5 serverbound packets have the same shape where the tests look
/// (`$tab_id`: a tab completion's transaction id, 1.13+).
macro_rules! decode_112_116 {
    ($proto:ident, $raw:expr, $tab_id:expr) => {{
        use ghast_protocol::$proto::play::serverbound::ServerboundPlayPacket as Sb;
        let Ok(p) = Sb::decode_raw($raw) else {
            return ("?", In::Other);
        };
        let name = p.name();
        let i = match p {
            Sb::Chat(m) => In::Chat(m.message.to_string()),
            Sb::UpdateSign(s) => In::Sign {
                pos: s.location,
                lines: [s.text1, s.text2, s.text3, s.text4].map(|l| l.to_string()),
            },
            Sb::CustomPayload(c) if matches!(&*c.channel, "MC|BEdit" | "MC|BSign") => In::Book {
                sign: &*c.channel == "MC|BSign",
                body: c.data.to_vec(),
            },
            Sb::EntityAction(a) if a.action_id.0 == 2 => In::LeaveBed,
            Sb::EntityAction(a) if a.action_id.0 == 5 => In::RideJump(a.jump_boost),
            Sb::BlockDig(d) => In::Dig {
                status: d.status,
                pos: d.location,
                seq: None,
            },
            Sb::UseItem(_) => In::UseItem { seq: None },
            Sb::BlockPlace(b) => In::Place {
                pos: b.location,
                face: b.direction,
                seq: None,
            },
            Sb::UseEntity(u) if u.mouse == 1 => In::Attack(u.target),
            Sb::UseEntity(u) if u.mouse == 0 => In::Interact(u.target),
            Sb::EntityAction(a) if a.action_id.0 == 0 => In::Sneak,
            Sb::SteerVehicle(v) if v.jump & 2 != 0 => In::Sneak,
            Sb::HeldItemSlot(h) => In::Held(h.slot_id),
            Sb::ClientCommand(c) if c.action_id.0 == 0 => In::Respawn,
            Sb::TabComplete(t) => In::TabComplete {
                id: $tab_id(&t),
                text: t.text.to_string(),
            },
            Sb::WindowClick(w) => In::Click {
                window: i32::from(w.window_id),
                slot: w.slot,
                button: w.mouse_button,
                mode: i32::from(w.mode),
                action: w.action,
            },
            Sb::Position(m) => In::Move {
                pos: Some([m.x, m.y, m.z]),
                look: None,
            },
            Sb::PositionLook(m) => In::Move {
                pos: Some([m.x, m.y, m.z]),
                look: Some((m.yaw, m.pitch)),
            },
            Sb::Look(m) => In::Move {
                pos: None,
                look: Some((m.yaw, m.pitch)),
            },
            _ => In::Other,
        };
        (name, i)
    }};
}

/// The legacy title packet (1.8: actions 0 title, 1 subtitle, 2 times; 1.12+: 3 times).
macro_rules! legacy_titles {
    ($proto:ident, $times:expr) => {
        title_rows($times)
            .into_iter()
            .map(|(action, t, times): TitleRow| {
                raw(&ghast_protocol::$proto::play::clientbound::Title {
                    action,
                    text: t.map(json),
                    fade_in: times.map(|t| t.0),
                    stay: times.map(|t| t.1),
                    fade_out: times.map(|t| t.2),
                })
            })
            .collect()
    };
}

/// `update_health` with full food (the same layout from 1.8 to 26.x).
macro_rules! health {
    ($proto:ident, $health:expr, $food:expr) => {
        raw(&ghast_protocol::$proto::play::clientbound::UpdateHealth {
            health: $health,
            food: $food,
            food_saturation: 5.0,
        })
    };
}

/// Handshake, login start, offline success (1.12.2 / 1.16.5 differ in the uuid's type).
macro_rules! login_112_116 {
    ($proto:ident, $c:expr, $uuid:expr) => {{
        use ghast_protocol::$proto::login;
        $c.recv().await.unwrap();
        let name = $c
            .recv()
            .await
            .unwrap()
            .decode_as::<login::serverbound::LoginStart>()
            .unwrap()
            .username
            .to_string();
        $c.send(&raw(&login::clientbound::Success {
            uuid: $uuid(&name),
            username: ByteString::from(name.as_str()),
        }))
        .await;
        name
    }};
}

#[cfg(feature = "v1_12_2")]
pub struct P112;

#[cfg(feature = "v1_12_2")]
impl Proto for P112 {
    const GAME: GameVersion = GameVersion::V1_12_2;

    fn state(name: &str) -> u32 {
        if name == "air" {
            return 0;
        }
        legacy_state(
            u32::from(ghast_data::v1_12::Block::from_name(name).unwrap().id()),
            name,
        )
    }

    async fn login(c: &mut Conn) -> String {
        login_112_116!(v1_12_2, c, |n: &str| ByteString::from(
            ghast_auth::offline::offline_uuid(n).to_string()
        ))
    }

    fn join() -> Vec<RawPacket> {
        vec![raw(&ghast_protocol::v1_12_2::play::clientbound::Login {
            entity_id: PLAYER,
            game_mode: 0,
            dimension: 0,
            difficulty: 1,
            max_players: 20,
            level_type: ByteString::from("flat"),
            reduced_debug_info: false,
        })]
    }

    fn chunk(cx: i32, cz: i32, state: &dyn Fn([i32; 3]) -> u32) -> RawPacket {
        let mut d = BytesMut::new();
        for sy in 3..5 {
            paletted(
                &mut d,
                &section_states(cx, sy, cz, state),
                4,
                false,
                true,
                true,
            );
            d.put_bytes(0, 2048);
            d.put_bytes(0xff, 2048);
        }
        d.put_bytes(1, 256);
        raw(&ghast_protocol::v1_12_2::play::clientbound::MapChunk {
            x: cx,
            z: cz,
            ground_up: true,
            bit_map: 0b11000,
            chunk_data: d.freeze(),
            block_entities: Vec::new(),
        })
    }

    fn items(window: u8, items: &[Item]) -> RawPacket {
        use ghast_protocol::types::slot::legacy::{ItemStack, Slot};
        raw(&ghast_protocol::v1_12_2::play::clientbound::WindowItems {
            window_id: window,
            items: items
                .iter()
                .map(|i| {
                    Slot(i.map(|(n, k)| ItemStack {
                        id: item_id(Self::GAME, n) as i16,
                        count: k,
                        damage: 0,
                        nbt: item_nbt(n),
                    }))
                })
                .collect(),
        })
    }

    fn position([x, y, z]: [f64; 3], yaw: f32, teleport_id: i32) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::play::clientbound::Position {
            x,
            y,
            z,
            yaw,
            pitch: 0.0,
            flags: 0,
            teleport_id,
        })
    }

    fn keep_alive(id: i32) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::play::clientbound::KeepAlive {
            keep_alive_id: i64::from(id),
        })
    }

    fn chat(text: &str) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::play::clientbound::Chat {
            message: json(text),
            position: 0,
        })
    }

    fn unload(chunk_x: i32, chunk_z: i32) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::play::clientbound::UnloadChunk { chunk_x, chunk_z })
    }

    fn block_change(location: BlockPos, state: u32) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::play::clientbound::BlockChange {
            location,
            r#type: state as i32,
        })
    }

    fn open_menu(window: u8, menu: Menu) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::play::clientbound::OpenWindow {
            window_id: window,
            inventory_type: ByteString::from(legacy_menu(menu)),
            window_title: json("Chest"),
            slot_count: menu.slots() as u8,
            entity_id: (menu == Menu::Mount).then_some(77),
        })
    }

    fn confirm(window: u8, action: i16) -> Option<RawPacket> {
        Some(raw(
            &ghast_protocol::v1_12_2::play::clientbound::Transaction {
                window_id: window as i8,
                action,
                accepted: true,
            },
        ))
    }

    fn spawn_orb(id: i32, [x, y, z]: [f64; 3]) -> RawPacket {
        raw(
            &ghast_protocol::v1_12_2::play::clientbound::SpawnEntityExperienceOrb {
                entity_id: id,
                x,
                y,
                z,
                count: 1,
            },
        )
    }

    fn spawn_mob(id: i32, kind: &str, [x, y, z]: [f64; 3]) -> RawPacket {
        raw(
            &ghast_protocol::v1_12_2::play::clientbound::SpawnEntityLiving {
                entity_id: id,
                entity_uuid: uuid(id),
                r#type: i32::from(legacy_mob(kind)),
                x,
                y,
                z,
                yaw: 0,
                pitch: 0,
                head_pitch: 0,
                velocity: ghast_protocol::v1_12_2::types::Vec3i16 { x: 0, y: 0, z: 0 },
                metadata: Vec::new(),
            },
        )
    }

    fn collect(collected: i32, collector: i32) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::play::clientbound::Collect {
            collected_entity_id: collected,
            collector_entity_id: collector,
            pickup_item_count: 1,
        })
    }

    fn destroy(id: i32) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::play::clientbound::EntityDestroy {
            entity_ids: vec![id],
        })
    }

    fn status(id: i32, status: i8) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::play::clientbound::EntityStatus {
            entity_id: id,
            entity_status: status,
        })
    }

    fn seat(vehicle: Option<i32>, from: i32) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::play::clientbound::SetPassengers {
            entity_id: vehicle.unwrap_or(from),
            passengers: vehicle.map(|_| PLAYER).into_iter().collect(),
        })
    }

    fn swing(id: i32) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::play::clientbound::Animation {
            entity_id: id,
            animation: 0,
        })
    }

    fn bobber(id: i32, owner: i32, [x, y, z]: [f64; 3]) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::play::clientbound::SpawnEntity {
            entity_id: id,
            object_uuid: uuid(id),
            r#type: 90,
            x,
            y,
            z,
            pitch: 0,
            yaw: 0,
            object_data: owner,
            velocity: ghast_protocol::v1_12_2::types::Vec3i16 { x: 0, y: 0, z: 0 },
        })
    }

    fn cooldown(item: &str, ticks: i32) -> Option<RawPacket> {
        Some(raw(
            &ghast_protocol::v1_12_2::play::clientbound::SetCooldown {
                item_id: item_id(Self::GAME, item),
                cooldown_ticks: ticks,
            },
        ))
    }

    fn health(health: f32, food: i32) -> RawPacket {
        health!(v1_12_2, health, food)
    }

    fn adventure() -> RawPacket {
        use ghast_protocol::v1_12_2::play::clientbound::{GameStateChange, GameStateChangeReason};
        raw(&GameStateChange {
            reason: GameStateChangeReason(3),
            game_mode: 2.0,
        })
    }

    fn time(age: i64) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::play::clientbound::UpdateTime { age, time: -6000 })
    }

    fn border() -> RawPacket {
        raw(&shrinking_border!(v1_12_2))
    }

    fn no_use_flags() -> Option<RawPacket> {
        let id = ghast_protocol::v1_12_2::play::clientbound::id::ENTITY_METADATA;
        Some(super::living_flags_off(id, 6))
    }

    fn respawn() -> RawPacket {
        raw(&ghast_protocol::v1_12_2::play::clientbound::Respawn {
            dimension: 0,
            difficulty: 1,
            gamemode: 0,
            level_type: ByteString::from("flat"),
        })
    }

    fn tab_answer(_id: Option<i32>, matches: &[&str]) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::play::clientbound::TabComplete {
            matches: matches.iter().map(|m| ByteString::from(*m)).collect(),
        })
    }

    fn titles() -> Vec<RawPacket> {
        legacy_titles!(v1_12_2, 3)
    }

    fn sign_names() -> (&'static str, &'static str) {
        ("sign", "standing_sign")
    }

    fn bed_block() -> &'static str {
        "bed"
    }

    fn open_sign(location: BlockPos) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::play::clientbound::OpenSignEntity { location })
    }

    fn sleep(bed: Option<BlockPos>) -> RawPacket {
        use ghast_protocol::v1_12_2::play::clientbound as cb;
        match bed {
            Some(location) => raw(&cb::Bed {
                entity_id: PLAYER,
                location,
            }),
            None => raw(&cb::Animation {
                entity_id: PLAYER,
                animation: 2,
            }),
        }
    }

    fn bite(at: [f64; 3]) -> RawPacket {
        splash(
            ghast_protocol::v1_12_2::play::clientbound::id::SOUND_EFFECT,
            false,
            at,
        )
    }

    fn move_entity(id: i32, [x, y, z]: [f64; 3]) -> RawPacket {
        raw(
            &ghast_protocol::v1_12_2::play::clientbound::EntityTeleport {
                entity_id: id,
                x,
                y,
                z,
                yaw: 0,
                pitch: 0,
                on_ground: true,
            },
        )
    }

    fn saddle(id: i32) -> RawPacket {
        // the horse flags: entry 13, byte (0), tame (2) + saddled (4)
        horse_flags(
            ghast_protocol::v1_12_2::play::clientbound::id::ENTITY_METADATA,
            id,
            13,
        )
    }

    fn decode(raw: &RawPacket) -> (&'static str, In) {
        decode_112_116!(
            v1_12_2,
            raw,
            |_: &ghast_protocol::v1_12_2::play::serverbound::TabComplete| None
        )
    }
}

#[cfg(feature = "v1_16_5")]
pub struct P116;

/// A 1.16.5 dimension type and codec good enough for the client: the overworld, y 0..256.
#[cfg(feature = "v1_16_5")]
fn empty_compound() -> RawNbt {
    RawNbt::from_bytes(Bytes::from_static(&[10, 0, 0, 0])).unwrap()
}

#[cfg(feature = "v1_16_5")]
impl Proto for P116 {
    const GAME: GameVersion = GameVersion::V1_16_5;

    fn state(name: &str) -> u32 {
        if name == "air" {
            return 0;
        }
        use ghast_data::v1_16_5::{Block, Property};
        // `block` or `block[property=value]`
        let (name, prop) = match name.split_once('[') {
            Some((n, p)) => (n, p.trim_end_matches(']').split_once('=')),
            None => (name, None),
        };
        let block = Block::from_name(name).unwrap();
        let state = match prop {
            Some((k, v)) => block
                .state_with(&[(Property::from_name(k).unwrap(), v)])
                .unwrap(),
            None => block.default_state(),
        };
        u32::from(state.id())
    }

    async fn login(c: &mut Conn) -> String {
        login_112_116!(v1_16_5, c, |n: &str| ghast_auth::offline::offline_uuid(n))
    }

    fn join() -> Vec<RawPacket> {
        vec![raw(&ghast_protocol::v1_16_5::play::clientbound::Login {
            entity_id: PLAYER,
            is_hardcore: false,
            game_mode: 0,
            previous_game_mode: 255,
            world_names: vec![ByteString::from("minecraft:overworld")],
            dimension_codec: empty_compound(),
            dimension: empty_compound(),
            world_name: ByteString::from("minecraft:overworld"),
            hashed_seed: 0,
            max_players: 20,
            view_distance: 8,
            reduced_debug_info: false,
            enable_respawn_screen: true,
            is_debug: false,
            is_flat: true,
        })]
    }

    fn chunk(cx: i32, cz: i32, state: &dyn Fn([i32; 3]) -> u32) -> RawPacket {
        let mut d = BytesMut::new();
        for sy in 3..5 {
            let states = section_states(cx, sy, cz, state);
            d.put_i16(states.iter().filter(|&&s| s != 0).count() as i16);
            paletted(&mut d, &states, 4, false, true, false);
        }
        raw(&ghast_protocol::v1_16_5::play::clientbound::MapChunk {
            x: cx,
            z: cz,
            ground_up: true,
            bit_map: 0b11000,
            heightmaps: empty_compound(),
            biomes: Some(vec![1; 1024]),
            chunk_data: d.freeze(),
            block_entities: Vec::new(),
        })
    }

    fn items(window: u8, items: &[Item]) -> RawPacket {
        use ghast_protocol::types::slot::modern::{ItemStack, Slot};
        raw(&ghast_protocol::v1_16_5::play::clientbound::WindowItems {
            window_id: window,
            items: items
                .iter()
                .map(|i| {
                    Slot(i.map(|(n, k)| ItemStack {
                        id: item_id(Self::GAME, n),
                        count: k,
                        nbt: item_nbt(n),
                    }))
                })
                .collect(),
        })
    }

    fn position([x, y, z]: [f64; 3], yaw: f32, teleport_id: i32) -> RawPacket {
        raw(&ghast_protocol::v1_16_5::play::clientbound::Position {
            x,
            y,
            z,
            yaw,
            pitch: 0.0,
            flags: 0,
            teleport_id,
        })
    }

    fn keep_alive(id: i32) -> RawPacket {
        raw(&ghast_protocol::v1_16_5::play::clientbound::KeepAlive {
            keep_alive_id: i64::from(id),
        })
    }

    fn chat(text: &str) -> RawPacket {
        raw(&ghast_protocol::v1_16_5::play::clientbound::Chat {
            message: json(text),
            position: 0,
            sender: Uuid::nil(),
        })
    }

    fn unload(chunk_x: i32, chunk_z: i32) -> RawPacket {
        raw(&ghast_protocol::v1_16_5::play::clientbound::UnloadChunk { chunk_x, chunk_z })
    }

    fn block_change(location: BlockPos, state: u32) -> RawPacket {
        raw(&ghast_protocol::v1_16_5::play::clientbound::BlockChange {
            location,
            r#type: state as i32,
        })
    }

    fn open_menu(window: u8, menu: Menu) -> RawPacket {
        if menu == Menu::Mount {
            return raw(
                &ghast_protocol::v1_16_5::play::clientbound::OpenHorseWindow {
                    window_id: window,
                    nb_slots: 17,
                    entity_id: 77,
                },
            );
        }
        raw(&ghast_protocol::v1_16_5::play::clientbound::OpenWindow {
            window_id: i32::from(window),
            // generic_9x3, shulker_box, furnace
            inventory_type: match menu {
                Menu::Chest => 2,
                Menu::Shulker => 19,
                _ => 13,
            },
            window_title: json("Chest"),
        })
    }

    fn confirm(window: u8, action: i16) -> Option<RawPacket> {
        Some(raw(
            &ghast_protocol::v1_16_5::play::clientbound::Transaction {
                window_id: window as i8,
                action,
                accepted: true,
            },
        ))
    }

    fn spawn_orb(id: i32, [x, y, z]: [f64; 3]) -> RawPacket {
        raw(
            &ghast_protocol::v1_16_5::play::clientbound::SpawnEntityExperienceOrb {
                entity_id: id,
                x,
                y,
                z,
                count: 1,
            },
        )
    }

    fn spawn_mob(id: i32, kind: &str, [x, y, z]: [f64; 3]) -> RawPacket {
        raw(
            &ghast_protocol::v1_16_5::play::clientbound::SpawnEntityLiving {
                entity_id: id,
                entity_uuid: uuid(id),
                r#type: i32::from(ghast_data::v1_16_5::entity_by_name(kind).unwrap().id),
                x,
                y,
                z,
                yaw: 0,
                pitch: 0,
                head_pitch: 0,
                velocity: ghast_protocol::v1_16_5::types::Vec3i16 { x: 0, y: 0, z: 0 },
            },
        )
    }

    fn collect(collected: i32, collector: i32) -> RawPacket {
        raw(&ghast_protocol::v1_16_5::play::clientbound::Collect {
            collected_entity_id: collected,
            collector_entity_id: collector,
            pickup_item_count: 1,
        })
    }

    fn destroy(id: i32) -> RawPacket {
        raw(&ghast_protocol::v1_16_5::play::clientbound::EntityDestroy {
            entity_ids: vec![id],
        })
    }

    fn status(id: i32, status: i8) -> RawPacket {
        raw(&ghast_protocol::v1_16_5::play::clientbound::EntityStatus {
            entity_id: id,
            entity_status: status,
        })
    }

    fn seat(vehicle: Option<i32>, from: i32) -> RawPacket {
        raw(&ghast_protocol::v1_16_5::play::clientbound::SetPassengers {
            entity_id: vehicle.unwrap_or(from),
            passengers: vehicle.map(|_| PLAYER).into_iter().collect(),
        })
    }

    fn swing(id: i32) -> RawPacket {
        raw(&ghast_protocol::v1_16_5::play::clientbound::Animation {
            entity_id: id,
            animation: 0,
        })
    }

    fn bobber(id: i32, owner: i32, [x, y, z]: [f64; 3]) -> RawPacket {
        raw(&ghast_protocol::v1_16_5::play::clientbound::SpawnEntity {
            entity_id: id,
            object_uuid: uuid(id),
            r#type: i32::from(
                ghast_data::v1_16_5::entity_by_name("fishing_bobber")
                    .unwrap()
                    .id,
            ),
            x,
            y,
            z,
            pitch: 0,
            yaw: 0,
            object_data: owner,
            velocity: ghast_protocol::v1_16_5::types::Vec3i16 { x: 0, y: 0, z: 0 },
        })
    }

    fn cooldown(item: &str, ticks: i32) -> Option<RawPacket> {
        Some(raw(
            &ghast_protocol::v1_16_5::play::clientbound::SetCooldown {
                item_id: item_id(Self::GAME, item),
                cooldown_ticks: ticks,
            },
        ))
    }

    fn health(health: f32, food: i32) -> RawPacket {
        health!(v1_16_5, health, food)
    }

    fn adventure() -> RawPacket {
        use ghast_protocol::v1_16_5::play::clientbound::{GameStateChange, GameStateChangeReason};
        raw(&GameStateChange {
            reason: GameStateChangeReason(3),
            game_mode: 2.0,
        })
    }

    fn time(age: i64) -> RawPacket {
        raw(&ghast_protocol::v1_16_5::play::clientbound::UpdateTime { age, time: -6000 })
    }

    fn border() -> RawPacket {
        raw(&shrinking_border!(v1_16_5))
    }

    fn no_use_flags() -> Option<RawPacket> {
        let id = ghast_protocol::v1_16_5::play::clientbound::id::ENTITY_METADATA;
        Some(super::living_flags_off(id, 7))
    }

    fn respawn() -> RawPacket {
        raw(&ghast_protocol::v1_16_5::play::clientbound::Respawn {
            dimension: empty_compound(),
            world_name: ByteString::from("minecraft:overworld"),
            hashed_seed: 0,
            gamemode: 0,
            previous_gamemode: 255,
            is_debug: false,
            is_flat: true,
            copy_metadata: false,
        })
    }

    fn tab_answer(id: Option<i32>, matches: &[&str]) -> RawPacket {
        use ghast_protocol::v1_16_5::play::clientbound as cb;
        raw(&cb::TabComplete {
            transaction_id: id.expect("1.13+ requests carry an id"),
            start: 1,
            length: 2,
            matches: matches
                .iter()
                .map(|m| cb::TabCompleteMatches {
                    r#match: ByteString::from(*m),
                    tooltip: None,
                })
                .collect(),
        })
    }

    fn titles() -> Vec<RawPacket> {
        legacy_titles!(v1_16_5, 3)
    }

    fn sign_names() -> (&'static str, &'static str) {
        ("oak_sign", "oak_sign")
    }

    fn bed_block() -> &'static str {
        "red_bed"
    }

    fn open_sign(location: BlockPos) -> RawPacket {
        raw(&ghast_protocol::v1_16_5::play::clientbound::OpenSignEntity { location })
    }

    fn sleep(bed: Option<BlockPos>) -> RawPacket {
        // the sleeping position: entry 13, OptPosition (10)
        super::sleep_meta(
            ghast_protocol::v1_16_5::play::clientbound::id::ENTITY_METADATA,
            13,
            10,
            bed,
        )
    }

    fn bite(_at: [f64; 3]) -> RawPacket {
        // CAUGHT_FISH: entry 8, Boolean (7)
        super::meta_flag(
            ghast_protocol::v1_16_5::play::clientbound::id::ENTITY_METADATA,
            super::BOBBER,
            8,
            7,
        )
    }

    fn move_entity(id: i32, [x, y, z]: [f64; 3]) -> RawPacket {
        raw(
            &ghast_protocol::v1_16_5::play::clientbound::EntityTeleport {
                entity_id: id,
                x,
                y,
                z,
                yaw: 0,
                pitch: 0,
                on_ground: true,
            },
        )
    }

    fn saddle(id: i32) -> RawPacket {
        // the horse flags: entry 16, byte (0), tame (2) + saddled (4)
        horse_flags(
            ghast_protocol::v1_16_5::play::clientbound::id::ENTITY_METADATA,
            id,
            16,
        )
    }

    fn decode(raw: &RawPacket) -> (&'static str, In) {
        use ghast_protocol::v1_16_5::play::serverbound as sb;
        if raw.id == sb::id::EDIT_BOOK
            && let Ok(b) = raw.decode_as::<sb::EditBook>()
        {
            let body = raw.body.to_vec();
            return (
                "edit_book",
                In::Book {
                    sign: b.signing,
                    body,
                },
            );
        }
        decode_112_116!(
            v1_16_5,
            raw,
            |t: &ghast_protocol::v1_16_5::play::serverbound::TabComplete| Some(t.transaction_id)
        )
    }
}
