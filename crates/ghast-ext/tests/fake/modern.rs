//! The fake server's packets for 26.1, 26.2 and 26.3. The login and the configuration
//! (registries, tags, the dimension types) are those of a real vanilla session, replayed from
//! the captures of `ghast-protocol/tests/fixtures`; its join game is replayed with our
//! player's entity id and survival mode. Everything after it is built here.

use bytes::{BufMut, Bytes, BytesMut};
use ghast_protocol::codec::Reader;
use ghast_protocol::{McWrite, RawPacket};

use super::Conn;

// The capture reader and the 26.4 login, shared with the fake servers of ghast-client.
#[path = "../../../ghast-client/tests/support/capture.rs"]
mod capture;
pub use capture::{Record, records};

impl capture::Wire for Conn {
    async fn recv_packet(&mut self) -> RawPacket {
        self.recv().await.expect("client closed in the login")
    }
    async fn send_packet(&mut self, p: &RawPacket) {
        self.send(p).await;
    }
    fn compress_out(&mut self, threshold: i32) {
        self.enc.set_compression(threshold);
    }
    fn compress_in(&mut self, threshold: i32) {
        self.dec.set_compression(threshold);
    }
}

/// A text component as network NBT (a bare string tag).
pub fn nbt_text(out: &mut BytesMut, text: &str) {
    out.put_u8(8);
    out.put_u16(text.len() as u16);
    out.put_slice(text.as_bytes());
}

/// Handshake, login start; the capture's login (compression included) up to the client's
/// `login_acknowledged`, its configuration and the end of it. The player's name.
pub async fn login(c: &mut Conn, recs: &[Record], finish_cb: i32, finish_sb: i32) -> String {
    c.recv().await.unwrap();
    let start = c.recv().await.unwrap();
    let name = Reader::new(&start.body).read_string().unwrap().to_string();
    for r in recs.iter().filter(|r| r.state == 2 && r.dir == 0) {
        c.send(&r.raw).await;
        if r.raw.id == 0x03 {
            // set_compression
            let t = Reader::new(&r.raw.body).read_varint().unwrap();
            c.enc.set_compression(t);
            c.dec.set_compression(t);
        }
    }
    // login_acknowledged
    assert_eq!(c.recv().await.unwrap().id, 0x03);
    // the configuration without its end, keep-alives and pings
    for r in recs.iter().filter(|r| r.state == 3 && r.dir == 0) {
        if r.raw.id != finish_cb && r.raw.id != 0x04 && r.raw.id != 0x05 {
            c.queue(&r.raw);
        }
    }
    c.queue(&RawPacket::new(finish_cb, Bytes::new()));
    c.flush().await;
    loop {
        let p = c.recv().await.expect("client closed in the configuration");
        if p.id == finish_sb {
            break;
        }
    }
    name
}

/// The 26.4 login (protocol 778) as a vanilla server runs it ([`capture::login_778`]: the
/// compression switch of 26.4, the client's brand and `minecraft:mod_list`), then the
/// capture's configuration and the end of it (the client information and the rest of the
/// client's answers are read while waiting for its end). The player's name.
#[cfg(feature = "v26_4")]
pub async fn login_778(c: &mut Conn, recs: &[Record], finish_cb: i32, finish_sb: i32) -> String {
    c.recv().await.unwrap();
    let start = c.recv().await.unwrap();
    let name = Reader::new(&start.body).read_string().unwrap().to_string();
    capture::login_778(c, recs).await;
    // the configuration without its end, keep-alives and pings
    for r in recs.iter().filter(|r| r.state == 3 && r.dir == 0) {
        if r.raw.id != finish_cb && r.raw.id != 0x04 && r.raw.id != 0x05 {
            c.queue(&r.raw);
        }
    }
    c.queue(&RawPacket::new(finish_cb, Bytes::new()));
    c.flush().await;
    loop {
        let p = c.recv().await.expect("client closed in the configuration");
        if p.id == finish_sb {
            break;
        }
    }
    name
}

macro_rules! modern {
    (
        $ty:ident,
        $feature:literal,
        $proto:ident,
        $game:expr,
        $fixture:literal,
        $login:ident,
        $dig:expr,
        $open_sign:expr
    ) => {
        #[cfg(feature = $feature)]
        pub struct $ty;

        #[cfg(feature = $feature)]
        impl $ty {
            fn records() -> Vec<Record> {
                records(include_bytes!(concat!(
                    "../../../ghast-protocol/tests/fixtures/",
                    $fixture
                )))
            }

            fn spawn(id: i32, kind: &str, [x, y, z]: [f64; 3], data: i32) -> RawPacket {
                let t = ghast_data::$proto::entity_by_name(kind).unwrap().id;
                RawPacket::from_packet(&ghast_protocol::$proto::play::clientbound::SpawnEntity {
                    entity_id: id,
                    object_uuid: ghast_protocol::types::Uuid::from_u128(0x1000 + id as u128),
                    r#type: i32::from(t),
                    x,
                    y,
                    z,
                    velocity: Default::default(),
                    pitch: 0,
                    yaw: 0,
                    head_pitch: 0,
                    object_data: data,
                })
                .unwrap()
            }
        }

        #[cfg(feature = $feature)]
        impl super::Proto for $ty {
            const GAME: ghast_client::GameVersion = $game;

            fn state(name: &str) -> u32 {
                if name == "air" {
                    return 0;
                }
                u32::from(ghast_data::$proto::BlockState::parse(name).unwrap().id())
            }

            async fn login(c: &mut Conn) -> String {
                use ghast_protocol::$proto::configuration::{clientbound, serverbound};
                let recs = Self::records();
                assert_eq!(clientbound::id::KEEP_ALIVE, 0x04);
                assert_eq!(clientbound::id::PING, 0x05);
                $login(
                    c,
                    &recs,
                    clientbound::id::FINISH_CONFIGURATION,
                    serverbound::id::FINISH_CONFIGURATION,
                )
                .await
            }

            fn join() -> Vec<RawPacket> {
                use ghast_protocol::$proto::play::clientbound as cb;
                let recs = Self::records();
                let join = recs
                    .iter()
                    .find(|r| r.state == 4 && r.dir == 0 && r.raw.id == cb::id::LOGIN)
                    .expect("a join in the capture");
                let mut l = join.raw.decode_as::<cb::Login>().unwrap();
                l.entity_id = super::PLAYER;
                l.world_state.gamemode.0 = 0;
                vec![RawPacket::from_packet(&l).unwrap()]
            }

            fn chunk(cx: i32, cz: i32, state: &dyn Fn([i32; 3]) -> u32) -> RawPacket {
                let mut d = BytesMut::new();
                // the overworld: 24 sections from y = -64
                for sy in -4..20 {
                    let states = super::section_states(cx, sy, cz, state);
                    d.put_i16(states.iter().filter(|&&s| s != 0).count() as i16);
                    d.put_i16(0);
                    super::paletted(&mut d, &states, 4, true, false, false);
                    // biomes: one value
                    d.put_u8(0);
                    d.put_varint(0);
                }
                RawPacket::from_packet(&ghast_protocol::$proto::play::clientbound::MapChunk {
                    x: cx,
                    z: cz,
                    heightmaps: Default::default(),
                    chunk_data: d.freeze(),
                    block_entities: Vec::new(),
                    sky_light_mask: Default::default(),
                    block_light_mask: Default::default(),
                    empty_sky_light_mask: Default::default(),
                    empty_block_light_mask: Default::default(),
                    sky_light: Vec::new(),
                    block_light: Vec::new(),
                })
                .unwrap()
            }

            fn after_chunks(age: i64) -> Vec<RawPacket> {
                use ghast_protocol::$proto::play::clientbound::id;
                // game event 13: the level's chunks are on their way
                let mut b = BytesMut::new();
                b.put_u8(13);
                b.put_f32(0.0);
                // the world's age, as a server sends it at the join (a camel's pose changes
                // count from it: one at age 0 would still be standing up)
                let time = ghast_protocol::$proto::play::clientbound::UpdateTime {
                    age,
                    clock_updates: Vec::new(),
                };
                vec![
                    RawPacket::new(id::GAME_STATE_CHANGE, b.freeze()),
                    RawPacket::from_packet(&time).unwrap(),
                ]
            }

            fn items(window: u8, items: &[super::Item]) -> RawPacket {
                use ghast_protocol::$proto::play::clientbound::id;
                let mut b = BytesMut::new();
                b.put_varint(i32::from(window));
                b.put_varint(0);
                b.put_varint(items.len() as i32);
                for i in items {
                    match i {
                        Some((n, k)) => {
                            b.put_varint(i32::from(*k));
                            let name = n.trim_end_matches("{stone}");
                            b.put_varint(ghast_ext::item_id($game, name).unwrap());
                            b.put_varint(i32::from(name != *n));
                            b.put_varint(0);
                            if name != *n {
                                // `can_break`: one predicate with the block list [stone]
                                b.put_slice(&[15, 1, 1, 2, 1, 0, 0, 0, 0]);
                            }
                        }
                        None => b.put_varint(0),
                    }
                }
                b.put_varint(0);
                RawPacket::new(id::WINDOW_ITEMS, b.freeze())
            }

            fn position([x, y, z]: [f64; 3], yaw: f32, teleport_id: i32) -> RawPacket {
                use ghast_protocol::$proto::play::clientbound::id;
                let mut b = BytesMut::new();
                b.put_varint(teleport_id);
                for v in [x, y, z, 0.0, 0.0, 0.0] {
                    b.put_f64(v);
                }
                b.put_f32(yaw);
                b.put_f32(0.0);
                b.put_i32(0);
                RawPacket::new(id::POSITION, b.freeze())
            }

            fn keep_alive(id: i32) -> RawPacket {
                let mut b = BytesMut::new();
                b.put_i64(i64::from(id));
                RawPacket::new(
                    ghast_protocol::$proto::play::clientbound::id::KEEP_ALIVE,
                    b.freeze(),
                )
            }

            fn chat(text: &str) -> RawPacket {
                let mut b = BytesMut::new();
                nbt_text(&mut b, text);
                b.put_u8(0);
                RawPacket::new(
                    ghast_protocol::$proto::play::clientbound::id::SYSTEM_CHAT,
                    b.freeze(),
                )
            }

            fn block_change(location: ghast_client::BlockPos, state: u32) -> RawPacket {
                RawPacket::from_packet(&ghast_protocol::$proto::play::clientbound::BlockChange {
                    location,
                    r#type: state as i32,
                })
                .unwrap()
            }

            fn unload(chunk_x: i32, chunk_z: i32) -> RawPacket {
                RawPacket::from_packet(&ghast_protocol::$proto::play::clientbound::UnloadChunk {
                    chunk_z,
                    chunk_x,
                })
                .unwrap()
            }

            fn ack(seq: i32) -> Option<RawPacket> {
                Some(
                    RawPacket::from_packet(
                        &ghast_protocol::$proto::play::clientbound::AcknowledgePlayerDigging {
                            sequence_id: seq,
                        },
                    )
                    .unwrap(),
                )
            }

            fn open_menu(window: u8, menu: super::Menu) -> RawPacket {
                let mut b = BytesMut::new();
                b.put_varint(i32::from(window));
                if menu == super::Menu::Mount {
                    return RawPacket::from_packet(
                        &ghast_protocol::$proto::play::clientbound::OpenHorseWindow {
                            window_id: i32::from(window),
                            nb_slots: 5, // columns
                            entity_id: 77,
                        },
                    )
                    .unwrap();
                }
                // generic_9x3, furnace, shulker_box (26.4 has the jukebox before the last two)
                let moved = i32::from(Self::GAME == ghast_client::GameVersion::V26_4);
                b.put_varint(match menu {
                    super::Menu::Chest => 2,
                    super::Menu::Shulker => 20 + moved,
                    _ => 14 + moved,
                });
                nbt_text(&mut b, "Chest");
                RawPacket::new(
                    ghast_protocol::$proto::play::clientbound::id::OPEN_WINDOW,
                    b.freeze(),
                )
            }

            fn confirm(_window: u8, _action: i16) -> Option<RawPacket> {
                None
            }

            fn spawn_orb(id: i32, p: [f64; 3]) -> RawPacket {
                Self::spawn_mob(id, "experience_orb", p)
            }

            fn spawn_mob(id: i32, kind: &str, p: [f64; 3]) -> RawPacket {
                Self::spawn(id, kind, p, 0)
            }

            fn swing(id: i32) -> RawPacket {
                RawPacket::from_packet(&ghast_protocol::$proto::play::clientbound::Animation {
                    entity_id: id,
                    animation: 0,
                })
                .unwrap()
            }

            fn bobber(id: i32, owner: i32, p: [f64; 3]) -> RawPacket {
                Self::spawn(id, "fishing_bobber", p, owner)
            }

            fn collect(collected: i32, collector: i32) -> RawPacket {
                RawPacket::from_packet(&ghast_protocol::$proto::play::clientbound::Collect {
                    collected_entity_id: collected,
                    collector_entity_id: collector,
                    pickup_item_count: 1,
                })
                .unwrap()
            }

            fn destroy(id: i32) -> RawPacket {
                RawPacket::from_packet(&ghast_protocol::$proto::play::clientbound::EntityDestroy {
                    entity_ids: vec![id],
                })
                .unwrap()
            }

            fn status(id: i32, status: i8) -> RawPacket {
                RawPacket::from_packet(&ghast_protocol::$proto::play::clientbound::EntityStatus {
                    entity_id: id,
                    entity_status: status,
                })
                .unwrap()
            }

            fn seat(vehicle: Option<i32>, from: i32) -> RawPacket {
                RawPacket::from_packet(&ghast_protocol::$proto::play::clientbound::SetPassengers {
                    entity_id: vehicle.unwrap_or(from),
                    passengers: vehicle.map(|_| super::PLAYER).into_iter().collect(),
                })
                .unwrap()
            }

            fn cooldown(item: &str, ticks: i32) -> Option<RawPacket> {
                let mut b = BytesMut::new();
                b.put_string(&format!("minecraft:{item}")).unwrap();
                b.put_varint(ticks);
                Some(RawPacket::new(
                    ghast_protocol::$proto::play::clientbound::id::SET_COOLDOWN,
                    b.freeze(),
                ))
            }

            fn adventure() -> RawPacket {
                use ghast_protocol::$proto::play::clientbound::{
                    GameStateChange, GameStateChangeReason,
                };
                RawPacket::from_packet(&GameStateChange {
                    reason: GameStateChangeReason(3),
                    game_mode: 2.0,
                })
                .unwrap()
            }

            fn time(age: i64) -> RawPacket {
                // no clock updates: only the game time
                RawPacket::from_packet(&ghast_protocol::$proto::play::clientbound::UpdateTime {
                    age,
                    clock_updates: Vec::new(),
                })
                .unwrap()
            }

            fn no_use_flags() -> Option<RawPacket> {
                let id = ghast_protocol::$proto::play::clientbound::id::ENTITY_METADATA;
                Some(super::living_flags_off(id, 8))
            }

            fn border() -> RawPacket {
                RawPacket::from_packet(
                    &ghast_protocol::$proto::play::clientbound::InitializeWorldBorder {
                        x: 8.0,
                        z: -8.0,
                        old_diameter: 60.0,
                        new_diameter: 40.0,
                        speed: 1_000_000,
                        portal_teleport_boundary: 29_999_984,
                        warning_blocks: 5,
                        warning_time: 15,
                    },
                )
                .unwrap()
            }

            fn health(health: f32, food: i32) -> RawPacket {
                RawPacket::from_packet(&ghast_protocol::$proto::play::clientbound::UpdateHealth {
                    health,
                    food,
                    food_saturation: 5.0,
                })
                .unwrap()
            }

            fn respawn() -> RawPacket {
                use ghast_protocol::$proto::play::clientbound as cb;
                // the join's world, survival
                let join = Self::join().remove(0);
                let mut world_state = join.decode_as::<cb::Login>().unwrap().world_state;
                world_state.gamemode.0 = 0;
                RawPacket::from_packet(&cb::Respawn {
                    world_state,
                    copy_metadata: 0,
                })
                .unwrap()
            }

            fn tab_answer(id: Option<i32>, matches: &[&str]) -> RawPacket {
                use ghast_protocol::$proto::play::clientbound as cb;
                RawPacket::from_packet(&cb::TabComplete {
                    transaction_id: id.expect("26.x requests carry an id"),
                    start: 1,
                    length: 2,
                    matches: matches
                        .iter()
                        .map(|m| cb::TabCompleteMatches {
                            r#match: ghast_protocol::types::ByteString::from(*m),
                            tooltip: None,
                        })
                        .collect(),
                })
                .unwrap()
            }

            fn titles() -> Vec<RawPacket> {
                use ghast_protocol::$proto::play::clientbound as cb;
                let text = |t: &str| {
                    let mut b = BytesMut::new();
                    nbt_text(&mut b, t);
                    ghast_protocol::nbt::AnonNbt::from_bytes(b.freeze()).unwrap()
                };
                vec![
                    RawPacket::from_packet(&cb::SetTitleTime {
                        fade_in: 5,
                        stay: 20,
                        fade_out: 5,
                    })
                    .unwrap(),
                    RawPacket::from_packet(&cb::SetTitleSubtitle { text: text("sub") }).unwrap(),
                    RawPacket::from_packet(&cb::SetTitleText {
                        text: text("Hello"),
                    })
                    .unwrap(),
                ]
            }

            fn sign_names() -> (&'static str, &'static str) {
                ("oak_sign", "oak_sign")
            }

            fn bed_block() -> &'static str {
                "red_bed"
            }

            fn open_sign(pos: ghast_client::BlockPos) -> RawPacket {
                $open_sign(pos)
            }

            fn sleep(bed: Option<ghast_client::BlockPos>) -> RawPacket {
                // the sleeping position: entry 14, OptionalBlockPos (11)
                super::sleep_meta(
                    ghast_protocol::$proto::play::clientbound::id::ENTITY_METADATA,
                    14,
                    11,
                    bed,
                )
            }

            fn bite(_at: [f64; 3]) -> RawPacket {
                // DATA_BITING: entry 9, boolean (8)
                super::meta_flag(
                    ghast_protocol::$proto::play::clientbound::id::ENTITY_METADATA,
                    super::BOBBER,
                    9,
                    8,
                )
            }

            fn move_entity(id: i32, [x, y, z]: [f64; 3]) -> RawPacket {
                // `teleport_entity`, every field absolute
                RawPacket::from_packet(&ghast_protocol::$proto::play::clientbound::EntityTeleport {
                    entity_id: id,
                    x,
                    y,
                    z,
                    dx: 0.0,
                    dy: 0.0,
                    dz: 0.0,
                    yaw: 0.0,
                    pitch: 0.0,
                    flags: Default::default(),
                    on_ground: true,
                })
                .unwrap()
            }

            fn saddle(id: i32) -> RawPacket {
                // one entry: the SADDLE slot (7), one saddle without component changes
                let mut b = BytesMut::new();
                b.put_varint(id);
                b.put_u8(7);
                b.put_varint(1);
                b.put_varint(ghast_ext::item_id($game, "saddle").unwrap());
                b.put_varint(0);
                b.put_varint(0);
                RawPacket::new(
                    ghast_protocol::$proto::play::clientbound::id::ENTITY_EQUIPMENT,
                    b.freeze(),
                )
            }

            fn decode(raw: &RawPacket) -> (&'static str, super::In) {
                use super::In;
                use ghast_protocol::PacketSet;
                use ghast_protocol::$proto::play::serverbound::ServerboundPlayPacket as Sb;
                let Ok(p) = Sb::decode_raw(raw) else {
                    return ("?", In::Other);
                };
                let name = p.name();
                let i = match p {
                    Sb::ChatMessage(m) => In::Chat(m.message.to_string()),
                    Sb::UpdateSign(s) => In::Sign {
                        pos: s.location,
                        lines: [s.text1, s.text2, s.text3, s.text4].map(|l| l.to_string()),
                    },
                    Sb::EditBook(b) => In::Book {
                        sign: b.title.is_some(),
                        body: raw.body.to_vec(),
                    },
                    // 26.x: STOP_SLEEPING is action 0 (sneaking moved to the input packet)
                    Sb::EntityAction(a) if a.action_id.0 == 0 => In::LeaveBed,
                    Sb::EntityAction(a) if a.action_id.0 == 3 => In::RideJump(a.jump_boost),
                    Sb::ChatCommand(m) => In::Chat(format!("/{}", m.command)),
                    Sb::BlockDig(d) => In::Dig {
                        status: $dig(d.status),
                        pos: d.location,
                        seq: Some(d.sequence),
                    },
                    Sb::BlockPlace(b) => In::Place {
                        pos: b.location,
                        face: b.direction,
                        seq: Some(b.sequence),
                    },
                    Sb::UseItem(u) => In::UseItem {
                        seq: Some(u.sequence),
                    },
                    Sb::Attack(a) => In::Attack(a.entity_id),
                    Sb::UseEntity(u) => In::Interact(u.target),
                    Sb::PlayerInput(i) if i.inputs.0 & 0x20 != 0 => In::Sneak,
                    Sb::HeldItemSlot(h) => In::Held(h.slot_id),
                    Sb::ClientCommand(c) if c.action_id.0 == 0 => In::Respawn,
                    Sb::TabComplete(t) => In::TabComplete {
                        id: Some(t.transaction_id),
                        text: t.text.to_string(),
                    },
                    Sb::WindowClick(w) => In::Click {
                        window: w.window_id,
                        slot: w.slot,
                        button: w.mouse_button,
                        mode: w.mode,
                        action: 0,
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
    };
}

modern!(
    P261,
    "v26_1",
    v26_1,
    ghast_client::GameVersion::V26_1,
    "capture_26_1_2.bin.zz",
    login,
    std::convert::identity::<i32>,
    |location| RawPacket::from_packet(&ghast_protocol::v26_1::play::clientbound::OpenSignEntity {
        location,
        is_front_text: true,
    })
    .unwrap()
);
modern!(
    P262,
    "v26_2",
    v26_2,
    ghast_client::GameVersion::V26_2,
    "capture_26_2.bin.zz",
    login,
    std::convert::identity::<i32>,
    |location| RawPacket::from_packet(&ghast_protocol::v26_2::play::clientbound::OpenSignEntity {
        location,
        is_front_text: true,
    })
    .unwrap()
);
modern!(
    P263,
    "v26_3",
    v26_3,
    ghast_client::GameVersion::V26_3,
    "capture_26_3.bin.zz",
    login,
    dig_26_3,
    |location| {
        use ghast_protocol::v26_3::play::clientbound as cb;
        RawPacket::from_packet(&cb::OpenSignEntity {
            location,
            side: cb::OpenSignEntitySide::FRONT,
        })
        .unwrap()
    }
);
modern!(
    P264,
    "v26_4",
    v26_4,
    ghast_client::GameVersion::V26_4,
    "capture_26_4.bin.zz",
    login_778,
    dig_26_3,
    |location| {
        use ghast_protocol::v26_4::play::clientbound as cb;
        RawPacket::from_packet(&cb::OpenSignEntity {
            location,
            side: cb::OpenSignEntitySide::FRONT,
        })
        .unwrap()
    }
);

/// 26.3 inserted `CHANGE_DESTROY_DIRECTION` at 1 into the player actions: back to the
/// older numbers (0 start, 1 abort, 2 finish), the new action as 9.
fn dig_26_3(status: i32) -> i32 {
    match status {
        1 => 9,
        2..=7 => status - 1,
        s => s,
    }
}
