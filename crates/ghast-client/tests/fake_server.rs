//! The client against an in-process fake server, for both protocol versions: login
//! (offline, compression, refusals), the play state (keep-alive, teleport, kick, close,
//! silence, malformed packets) and the tick order on the wire.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use bytes::{BufMut, Bytes, BytesMut};
use ghast_client::connect::TargetAddr;
use ghast_client::version::{ClientVersion, V1_8, V1_12_2, V1_16_5};
use ghast_client::{
    Account, Behavior, Client, ClientError, Controls, GameVersion, Idle, Interests, SessionEnd,
    TickContext,
};
use ghast_protocol::nbt::RawNbt;
use ghast_protocol::types::{ByteString, Uuid};
use ghast_protocol::{FrameDecoder, FrameEncoder, PacketSet, RawPacket};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

// ---- version-specific packet builders for the fake server ---------------------------

trait Fake: ClientVersion {
    fn login_compress(threshold: i32) -> RawPacket;
    fn login_success(name: &str) -> RawPacket;
    fn login_disconnect(json: &str) -> RawPacket;
    fn encryption_request() -> RawPacket;
    fn join(entity_id: i32) -> RawPacket;
    fn position(x: f64, y: f64, z: f64, teleport_id: i32) -> RawPacket;
    fn keep_alive(id: i64) -> RawPacket;
    fn kick(json: &str) -> RawPacket;
    fn chat(json: &str) -> RawPacket;
    fn chunk(x: i32, z: i32) -> RawPacket;
    /// Play-state set compression (1.8 only).
    fn play_compress(threshold: i32) -> Option<RawPacket>;
    fn transaction(action: i16) -> RawPacket;
    /// A 27-slot chest window.
    fn open_chest(window_id: u8) -> RawPacket;
    fn close_window(window_id: u8) -> RawPacket;
    /// A villager's window and its one offer (`MC|TrList` / `trade_list`).
    fn open_merchant(window_id: u8) -> RawPacket;
    fn merchant_offers(window_id: u8) -> RawPacket;
    /// A stone block.
    fn stone(x: i32, y: i32, z: i32) -> RawPacket;
    /// An experience orb (a simple entity spawn).
    fn xp_orb(entity_id: i32) -> RawPacket;
    /// A server resource pack prompt.
    fn pack_prompt(url: &str, hash: &str) -> RawPacket;
    /// The hash (1.8 only, else empty) and status of a resource pack answer.
    fn pack_status(raw: &RawPacket) -> (String, i32);
    fn sb_play_name(raw: &RawPacket) -> &'static str;
    /// The id of a serverbound keep-alive (`None` for any other packet).
    fn sb_keep_alive(raw: &RawPacket) -> Option<i64>;
    fn handshake_protocol(raw: &RawPacket) -> i32;
    fn login_start_name(raw: &RawPacket) -> String;
}

/// A 1.8 / 1.12 `MC|TrList` body: one offer (one stone for one dirt).
fn legacy_trade_list(window_id: u8) -> Bytes {
    let mut b = BytesMut::new();
    b.put_i32(i32::from(window_id));
    b.put_u8(1);
    for id in [1i16, 3] {
        b.put_i16(id);
        b.put_u8(1);
        b.put_i16(0);
        b.put_u8(0); // no NBT
    }
    b.put_u8(0); // no second payment
    b.put_u8(0); // not disabled
    b.put_i32(0);
    b.put_i32(7);
    b.freeze()
}

fn raw<P: ghast_protocol::Packet>(p: &P) -> RawPacket {
    RawPacket::from_packet(p).unwrap()
}

impl Fake for V1_8 {
    fn login_compress(threshold: i32) -> RawPacket {
        raw(&ghast_protocol::v1_8::login::clientbound::Compress { threshold })
    }
    fn login_success(name: &str) -> RawPacket {
        raw(&ghast_protocol::v1_8::login::clientbound::Success {
            uuid: ByteString::from(ghast_auth::offline::offline_uuid(name).to_string()),
            username: ByteString::from(name),
        })
    }
    fn login_disconnect(json: &str) -> RawPacket {
        raw(&ghast_protocol::v1_8::login::clientbound::Disconnect {
            reason: ByteString::from(json),
        })
    }
    fn encryption_request() -> RawPacket {
        raw(&ghast_protocol::v1_8::login::clientbound::EncryptionBegin {
            server_id: ByteString::from(""),
            public_key: Bytes::from_static(&[1, 2, 3]),
            verify_token: Bytes::from_static(&[4, 5, 6, 7]),
        })
    }
    fn join(entity_id: i32) -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::Login {
            entity_id,
            game_mode: 0,
            dimension: 0,
            difficulty: 1,
            max_players: 20,
            level_type: ByteString::from("default"),
            reduced_debug_info: false,
        })
    }
    fn position(x: f64, y: f64, z: f64, _teleport_id: i32) -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::Position {
            x,
            y,
            z,
            yaw: 45.0,
            pitch: 10.0,
            flags: 0,
        })
    }
    fn keep_alive(id: i64) -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::KeepAlive {
            keep_alive_id: id as i32,
        })
    }
    fn kick(json: &str) -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::KickDisconnect {
            reason: ByteString::from(json),
        })
    }
    fn chat(json: &str) -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::Chat {
            message: ByteString::from(json),
            position: 1,
        })
    }
    /// One section (y 48–63) with a stone top layer: the spawn at y = 64 stands on it.
    fn chunk(x: i32, z: i32) -> RawPacket {
        let mut d = BytesMut::with_capacity(12_544);
        for i in 0..4096 {
            d.put_u16_le(if i >> 8 == 15 { 1 << 4 } else { 0 });
        }
        d.put_bytes(0, 2048);
        d.put_bytes(0xff, 2048);
        d.put_bytes(1, 256);
        raw(&ghast_protocol::v1_8::play::clientbound::MapChunk {
            x,
            z,
            ground_up: true,
            bit_map: 1 << 3,
            chunk_data: d.freeze(),
        })
    }
    fn play_compress(threshold: i32) -> Option<RawPacket> {
        Some(raw(
            &ghast_protocol::v1_8::play::clientbound::SetCompression { threshold },
        ))
    }
    fn transaction(action: i16) -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::Transaction {
            window_id: 0,
            action,
            accepted: false,
        })
    }
    fn open_chest(window_id: u8) -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::OpenWindow {
            window_id,
            inventory_type: ByteString::from("minecraft:chest"),
            window_title: ByteString::from(r#"{"text":"Vault"}"#),
            slot_count: 27,
            entity_id: None,
        })
    }
    fn open_merchant(window_id: u8) -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::OpenWindow {
            window_id,
            inventory_type: ByteString::from("minecraft:villager"),
            window_title: ByteString::from(r#"{"text":"Villager"}"#),
            slot_count: 3,
            entity_id: None,
        })
    }
    fn merchant_offers(window_id: u8) -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::CustomPayload {
            channel: "MC|TrList".into(),
            data: legacy_trade_list(window_id),
        })
    }
    fn close_window(window_id: u8) -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::CloseWindow { window_id })
    }
    fn stone(x: i32, y: i32, z: i32) -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::BlockChange {
            location: ghast_protocol::BlockPos::new(x, y, z),
            r#type: 1 << 4,
        })
    }
    fn pack_prompt(url: &str, hash: &str) -> RawPacket {
        raw(&ghast_protocol::v1_8::play::clientbound::ResourcePackSend {
            url: ByteString::from(url),
            hash: ByteString::from(hash),
        })
    }
    fn pack_status(raw: &RawPacket) -> (String, i32) {
        let p = raw
            .decode_as::<ghast_protocol::v1_8::play::serverbound::ResourcePackReceive>()
            .unwrap();
        (p.hash.to_string(), p.result)
    }
    fn xp_orb(entity_id: i32) -> RawPacket {
        raw(
            &ghast_protocol::v1_8::play::clientbound::SpawnEntityExperienceOrb {
                entity_id,
                x: 8 * 32,
                y: 64 * 32,
                z: 8 * 32,
                count: 1,
            },
        )
    }
    fn sb_play_name(raw: &RawPacket) -> &'static str {
        ghast_protocol::v1_8::play::serverbound::ServerboundPlayPacket::decode_raw(raw)
            .expect("valid serverbound packet")
            .name()
    }
    fn sb_keep_alive(raw: &RawPacket) -> Option<i64> {
        use ghast_protocol::v1_8::play::serverbound::ServerboundPlayPacket as P;
        match P::decode_raw(raw).expect("valid serverbound packet") {
            P::KeepAlive(k) => Some(i64::from(k.keep_alive_id)),
            _ => None,
        }
    }
    fn handshake_protocol(raw: &RawPacket) -> i32 {
        raw.decode_as::<ghast_protocol::v1_8::handshaking::serverbound::SetProtocol>()
            .unwrap()
            .protocol_version
    }
    fn login_start_name(raw: &RawPacket) -> String {
        raw.decode_as::<ghast_protocol::v1_8::login::serverbound::LoginStart>()
            .unwrap()
            .username
            .to_string()
    }
}

impl Fake for V1_12_2 {
    fn login_compress(threshold: i32) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::login::clientbound::Compress { threshold })
    }
    fn login_success(name: &str) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::login::clientbound::Success {
            uuid: ByteString::from(ghast_auth::offline::offline_uuid(name).to_string()),
            username: ByteString::from(name),
        })
    }
    fn login_disconnect(json: &str) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::login::clientbound::Disconnect {
            reason: ByteString::from(json),
        })
    }
    fn encryption_request() -> RawPacket {
        raw(
            &ghast_protocol::v1_12_2::login::clientbound::EncryptionBegin {
                server_id: ByteString::from(""),
                public_key: Bytes::from_static(&[1, 2, 3]),
                verify_token: Bytes::from_static(&[4, 5, 6, 7]),
            },
        )
    }
    fn join(entity_id: i32) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::play::clientbound::Login {
            entity_id,
            game_mode: 0,
            dimension: 0,
            difficulty: 1,
            max_players: 20,
            level_type: ByteString::from("default"),
            reduced_debug_info: false,
        })
    }
    fn position(x: f64, y: f64, z: f64, teleport_id: i32) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::play::clientbound::Position {
            x,
            y,
            z,
            yaw: 45.0,
            pitch: 10.0,
            flags: 0,
            teleport_id,
        })
    }
    fn keep_alive(id: i64) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::play::clientbound::KeepAlive { keep_alive_id: id })
    }
    fn kick(json: &str) -> RawPacket {
        raw(
            &ghast_protocol::v1_12_2::play::clientbound::KickDisconnect {
                reason: ByteString::from(json),
            },
        )
    }
    fn chat(json: &str) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::play::clientbound::Chat {
            message: ByteString::from(json),
            position: 1,
        })
    }
    /// One section (y 48–63, linear palette) with a stone top layer.
    fn chunk(x: i32, z: i32) -> RawPacket {
        let mut d = BytesMut::new();
        d.put_u8(4);
        d.put_u8(2);
        d.put_u8(0);
        d.put_u8(1 << 4);
        d.put_u8(0x80);
        d.put_u8(0x02);
        for w in 0..256 {
            d.put_u64(if w >= 240 { 0x1111_1111_1111_1111 } else { 0 });
        }
        d.put_bytes(0, 2048);
        d.put_bytes(0xff, 2048);
        d.put_bytes(1, 256);
        raw(&ghast_protocol::v1_12_2::play::clientbound::MapChunk {
            x,
            z,
            ground_up: true,
            bit_map: 1 << 3,
            chunk_data: d.freeze(),
            block_entities: Vec::new(),
        })
    }
    fn play_compress(_threshold: i32) -> Option<RawPacket> {
        None
    }
    fn transaction(action: i16) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::play::clientbound::Transaction {
            window_id: 0,
            action,
            accepted: false,
        })
    }
    fn open_chest(window_id: u8) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::play::clientbound::OpenWindow {
            window_id,
            inventory_type: ByteString::from("minecraft:chest"),
            window_title: ByteString::from(r#"{"text":"Vault"}"#),
            slot_count: 27,
            entity_id: None,
        })
    }
    fn open_merchant(window_id: u8) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::play::clientbound::OpenWindow {
            window_id,
            inventory_type: ByteString::from("minecraft:villager"),
            window_title: ByteString::from(r#"{"text":"Villager"}"#),
            slot_count: 3,
            entity_id: None,
        })
    }
    fn merchant_offers(window_id: u8) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::play::clientbound::CustomPayload {
            channel: "MC|TrList".into(),
            data: legacy_trade_list(window_id),
        })
    }
    fn close_window(window_id: u8) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::play::clientbound::CloseWindow { window_id })
    }
    fn stone(x: i32, y: i32, z: i32) -> RawPacket {
        raw(&ghast_protocol::v1_12_2::play::clientbound::BlockChange {
            location: ghast_protocol::BlockPos::new(x, y, z),
            r#type: 1 << 4,
        })
    }
    fn pack_prompt(url: &str, hash: &str) -> RawPacket {
        raw(
            &ghast_protocol::v1_12_2::play::clientbound::ResourcePackSend {
                url: ByteString::from(url),
                hash: ByteString::from(hash),
            },
        )
    }
    fn pack_status(raw: &RawPacket) -> (String, i32) {
        let p = raw
            .decode_as::<ghast_protocol::v1_12_2::play::serverbound::ResourcePackReceive>()
            .unwrap();
        (String::new(), p.result)
    }
    fn xp_orb(entity_id: i32) -> RawPacket {
        raw(
            &ghast_protocol::v1_12_2::play::clientbound::SpawnEntityExperienceOrb {
                entity_id,
                x: 8.0,
                y: 64.0,
                z: 8.0,
                count: 1,
            },
        )
    }
    fn sb_play_name(raw: &RawPacket) -> &'static str {
        ghast_protocol::v1_12_2::play::serverbound::ServerboundPlayPacket::decode_raw(raw)
            .expect("valid serverbound packet")
            .name()
    }
    fn sb_keep_alive(raw: &RawPacket) -> Option<i64> {
        use ghast_protocol::v1_12_2::play::serverbound::ServerboundPlayPacket as P;
        match P::decode_raw(raw).expect("valid serverbound packet") {
            P::KeepAlive(k) => Some(k.keep_alive_id),
            _ => None,
        }
    }
    fn handshake_protocol(raw: &RawPacket) -> i32 {
        raw.decode_as::<ghast_protocol::v1_12_2::handshaking::serverbound::SetProtocol>()
            .unwrap()
            .protocol_version
    }
    fn login_start_name(raw: &RawPacket) -> String {
        raw.decode_as::<ghast_protocol::v1_12_2::login::serverbound::LoginStart>()
            .unwrap()
            .username
            .to_string()
    }
}

fn empty_compound() -> RawNbt {
    RawNbt::from_bytes(Bytes::from_static(&[10, 0, 0, 0])).unwrap()
}

impl Fake for V1_16_5 {
    fn login_compress(threshold: i32) -> RawPacket {
        raw(&ghast_protocol::v1_16_5::login::clientbound::Compress { threshold })
    }
    fn login_success(name: &str) -> RawPacket {
        raw(&ghast_protocol::v1_16_5::login::clientbound::Success {
            uuid: ghast_auth::offline::offline_uuid(name),
            username: ByteString::from(name),
        })
    }
    fn login_disconnect(json: &str) -> RawPacket {
        raw(&ghast_protocol::v1_16_5::login::clientbound::Disconnect {
            reason: ByteString::from(json),
        })
    }
    fn encryption_request() -> RawPacket {
        raw(
            &ghast_protocol::v1_16_5::login::clientbound::EncryptionBegin {
                server_id: ByteString::from(""),
                public_key: Bytes::from_static(&[1, 2, 3]),
                verify_token: Bytes::from_static(&[4, 5, 6, 7]),
            },
        )
    }
    fn join(entity_id: i32) -> RawPacket {
        raw(&ghast_protocol::v1_16_5::play::clientbound::Login {
            entity_id,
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
            is_flat: false,
        })
    }
    fn position(x: f64, y: f64, z: f64, teleport_id: i32) -> RawPacket {
        raw(&ghast_protocol::v1_16_5::play::clientbound::Position {
            x,
            y,
            z,
            yaw: 45.0,
            pitch: 10.0,
            flags: 0,
            teleport_id,
        })
    }
    fn keep_alive(id: i64) -> RawPacket {
        raw(&ghast_protocol::v1_16_5::play::clientbound::KeepAlive { keep_alive_id: id })
    }
    fn kick(json: &str) -> RawPacket {
        raw(
            &ghast_protocol::v1_16_5::play::clientbound::KickDisconnect {
                reason: ByteString::from(json),
            },
        )
    }
    fn chat(json: &str) -> RawPacket {
        raw(&ghast_protocol::v1_16_5::play::clientbound::Chat {
            message: ByteString::from(json),
            position: 1,
            sender: Uuid::nil(),
        })
    }
    /// A full chunk without sections (1.16.5 uses the stand-still mover).
    fn chunk(x: i32, z: i32) -> RawPacket {
        raw(&ghast_protocol::v1_16_5::play::clientbound::MapChunk {
            x,
            z,
            ground_up: true,
            bit_map: 0,
            heightmaps: empty_compound(),
            biomes: Some(vec![1; 1024]),
            chunk_data: Bytes::new(),
            block_entities: Vec::new(),
        })
    }
    fn play_compress(_threshold: i32) -> Option<RawPacket> {
        None
    }
    fn transaction(action: i16) -> RawPacket {
        raw(&ghast_protocol::v1_16_5::play::clientbound::Transaction {
            window_id: 0,
            action,
            accepted: false,
        })
    }
    fn open_chest(window_id: u8) -> RawPacket {
        raw(&ghast_protocol::v1_16_5::play::clientbound::OpenWindow {
            window_id: i32::from(window_id),
            inventory_type: 2, // generic_9x3
            window_title: ByteString::from(r#"{"text":"Vault"}"#),
        })
    }
    fn open_merchant(window_id: u8) -> RawPacket {
        raw(&ghast_protocol::v1_16_5::play::clientbound::OpenWindow {
            window_id: i32::from(window_id),
            inventory_type: 18, // merchant
            window_title: ByteString::from(r#"{"text":"Villager"}"#),
        })
    }
    fn merchant_offers(window_id: u8) -> RawPacket {
        use ghast_protocol::v1_16_5::play::clientbound as cb;
        let slot =
            |id: i32| ghast_inventory::to_modern_slot(Some(&ghast_inventory::Stack::new(id, 1, 0)));
        raw(&cb::TradeList {
            window_id: i32::from(window_id),
            trades: vec![cb::TradeListTrades {
                input_item1: slot(1),
                output_item: slot(9),
                input_item2: None,
                trade_disabled: false,
                nb_trade_uses: 0,
                maximum_nb_trade_uses: 7,
                xp: 1,
                special_price: 0,
                price_multiplier: 0.05,
                demand: 0,
            }],
            villager_level: 1,
            experience: 0,
            is_regular_villager: true,
            can_restock: true,
        })
    }
    fn close_window(window_id: u8) -> RawPacket {
        raw(&ghast_protocol::v1_16_5::play::clientbound::CloseWindow { window_id })
    }
    fn stone(x: i32, y: i32, z: i32) -> RawPacket {
        raw(&ghast_protocol::v1_16_5::play::clientbound::BlockChange {
            location: ghast_protocol::BlockPos::new(x, y, z),
            r#type: 1,
        })
    }
    fn pack_prompt(url: &str, hash: &str) -> RawPacket {
        raw(
            &ghast_protocol::v1_16_5::play::clientbound::ResourcePackSend {
                url: ByteString::from(url),
                hash: ByteString::from(hash),
            },
        )
    }
    fn pack_status(raw: &RawPacket) -> (String, i32) {
        let p = raw
            .decode_as::<ghast_protocol::v1_16_5::play::serverbound::ResourcePackReceive>()
            .unwrap();
        (String::new(), p.result)
    }
    fn xp_orb(entity_id: i32) -> RawPacket {
        raw(
            &ghast_protocol::v1_16_5::play::clientbound::SpawnEntityExperienceOrb {
                entity_id,
                x: 8.0,
                y: 64.0,
                z: 8.0,
                count: 1,
            },
        )
    }
    fn sb_play_name(raw: &RawPacket) -> &'static str {
        ghast_protocol::v1_16_5::play::serverbound::ServerboundPlayPacket::decode_raw(raw)
            .expect("valid serverbound packet")
            .name()
    }
    fn sb_keep_alive(raw: &RawPacket) -> Option<i64> {
        use ghast_protocol::v1_16_5::play::serverbound::ServerboundPlayPacket as P;
        match P::decode_raw(raw).expect("valid serverbound packet") {
            P::KeepAlive(k) => Some(k.keep_alive_id),
            _ => None,
        }
    }
    fn handshake_protocol(raw: &RawPacket) -> i32 {
        raw.decode_as::<ghast_protocol::v1_16_5::handshaking::serverbound::SetProtocol>()
            .unwrap()
            .protocol_version
    }
    fn login_start_name(raw: &RawPacket) -> String {
        raw.decode_as::<ghast_protocol::v1_16_5::login::serverbound::LoginStart>()
            .unwrap()
            .username
            .to_string()
    }
}

// ---- the fake server ------------------------------------------------------------------

struct Conn {
    stream: TcpStream,
    dec: FrameDecoder,
    enc: FrameEncoder,
}

impl Conn {
    async fn recv(&mut self) -> Option<RawPacket> {
        loop {
            if let Some(p) = self.dec.next_packet().unwrap() {
                return Some(p);
            }
            let mut buf = [0u8; 4096];
            let n = tokio::time::timeout(Duration::from_secs(5), self.stream.read(&mut buf))
                .await
                .expect("client went quiet")
                .ok()?;
            if n == 0 {
                return None;
            }
            self.dec.push(&buf[..n]);
        }
    }

    async fn send(&mut self, p: &RawPacket) {
        self.enc.write_raw(p).unwrap();
        self.flush().await;
    }

    async fn flush(&mut self) {
        let out = self.enc.take();
        let _ = self.stream.write_all(&out).await;
    }

    async fn send_bytes(&mut self, b: &[u8]) {
        let _ = self.stream.write_all(b).await;
    }

    /// Handshake + login start; checks the protocol and name.
    async fn accept_login<V: Fake>(&mut self, name: &str) {
        let hs = self.recv().await.unwrap();
        assert_eq!(hs.id, 0);
        assert_eq!(V::handshake_protocol(&hs), V::PROTOCOL);
        let ls = self.recv().await.unwrap();
        assert_eq!(V::login_start_name(&ls), name);
    }

    /// Full offline login with compression.
    async fn login<V: Fake>(&mut self, name: &str, threshold: i32) {
        self.accept_login::<V>(name).await;
        self.send(&V::login_compress(threshold)).await;
        self.enc.set_compression(threshold);
        self.dec.set_compression(threshold);
        self.send(&V::login_success(name)).await;
    }

    /// Reads play packets until one named `name`; returns the names seen before it.
    async fn until<V: Fake>(&mut self, name: &str) -> Vec<&'static str> {
        let mut seen = Vec::new();
        loop {
            let p = self
                .recv()
                .await
                .unwrap_or_else(|| panic!("closed before {name}; saw {seen:?}"));
            let n = V::sb_play_name(&p);
            if n == name {
                return seen;
            }
            seen.push(n);
        }
    }
}

async fn listen() -> (TcpListener, TargetAddr) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    (l, TargetAddr::from(addr))
}

async fn accept(l: &TcpListener) -> Conn {
    let (stream, _) = l.accept().await.unwrap();
    Conn {
        stream,
        dec: FrameDecoder::new(),
        enc: FrameEncoder::new(),
    }
}

fn client(addr: TargetAddr, v: GameVersion, name: &str) -> Client {
    Client::new(addr, v, Account::offline(name).unwrap())
        .read_timeout(Duration::from_secs(5))
        .login_timeout(Duration::from_secs(5))
}

/// Join, chunk and spawn position: the client is in the world after this.
async fn spawn<V: Fake>(c: &mut Conn) {
    c.send(&V::join(42)).await;
    c.send(&V::chunk(0, 0)).await;
    c.send(&V::position(8.5, 64.0, 8.5, 1)).await;
}

// ---- tests ------------------------------------------------------------------------------

/// Runs a test body for every version.
macro_rules! both {
    ($name:ident, $body:ident) => {
        mod $name {
            use super::*;
            #[tokio::test]
            async fn v1_8() {
                $body::<V1_8>(GameVersion::V1_8_9).await;
            }
            #[tokio::test]
            async fn v1_12_2() {
                $body::<V1_12_2>(GameVersion::V1_12_2).await;
            }
            #[tokio::test]
            async fn v1_16_5() {
                $body::<V1_16_5>(GameVersion::V1_16_5).await;
            }
        }
    };
}

async fn login_join_keepalive_kick<V: Fake>(v: GameVersion) {
    let (l, addr) = listen().await;
    let server = async {
        let mut c = accept(&l).await;
        c.login::<V>("Tester", 64).await;
        spawn::<V>(&mut c).await;
        // Settings and brand right after join, then the teleport answer.
        let first: Vec<_> = {
            let mut v = Vec::new();
            for _ in 0..3 {
                v.push(V::sb_play_name(&c.recv().await.unwrap()));
            }
            v
        };
        assert_eq!(
            first,
            [
                "settings",
                "custom_payload",
                if V::PROTOCOL == 47 {
                    "position_look"
                } else {
                    "teleport_confirm"
                }
            ]
        );
        if V::PROTOCOL != 47 {
            assert_eq!(V::sb_play_name(&c.recv().await.unwrap()), "position_look");
        }
        // Mid-stream compression change (1.8 play-state packet).
        if let Some(p) = V::play_compress(256) {
            c.send(&p).await;
            c.enc.set_compression(256);
            c.dec.set_compression(256);
        }
        // Several keep-alives in one write: each id echoed once, in order (1.8 ids are a
        // VarInt i32, later ones a long).
        let ids: [i64; 3] = if V::PROTOCOL == 47 {
            [1234, -1, i64::from(i32::MAX)]
        } else {
            [1234, -1, 0x0123_4567_89ab_cdef]
        };
        for id in ids {
            c.enc.write_raw(&V::keep_alive(id)).unwrap();
        }
        c.flush().await;
        let mut echoed = Vec::new();
        let mut before = Vec::new();
        while echoed.len() < ids.len() {
            let p = c
                .recv()
                .await
                .expect("closed before the keep-alive answers");
            match V::sb_keep_alive(&p) {
                Some(id) => echoed.push(id),
                None => before.push(V::sb_play_name(&p)),
            }
        }
        assert_eq!(echoed, ids);
        assert!(
            before
                .iter()
                .all(|n| *n == "flying" || n.starts_with("position")),
            "{before:?}"
        );
        // A confirm and a keep-alive in one write: the keep-alive is answered first (vanilla
        // answers it on the network thread, the confirm on the game thread's next frame), and
        // nothing earlier is echoed again.
        c.enc.write_raw(&V::transaction(-7)).unwrap();
        c.enc.write_raw(&V::keep_alive(99)).unwrap();
        c.flush().await;
        let mut answers = Vec::new();
        while answers.len() < 2 {
            let p = c.recv().await.expect("closed before the answers");
            match (V::sb_keep_alive(&p), V::sb_play_name(&p)) {
                (Some(id), _) => answers.push(format!("keep_alive {id}")),
                (None, "transaction") => answers.push("transaction".to_owned()),
                (None, n) => assert!(n == "flying" || n.starts_with("position"), "{n}"),
            }
        }
        assert_eq!(answers, ["keep_alive 99", "transaction"]);
        c.send(&V::kick(r#"{"text":"bye ","extra":[{"text":"now"}]}"#))
            .await;
    };
    let cl = client(addr, v, "Tester");
    let mut idle = Idle;
    let (end, ()) = tokio::join!(cl.run(&mut idle), server);
    match end.unwrap() {
        SessionEnd::Kicked { reason, .. } => assert_eq!(reason, "bye now"),
        e => panic!("unexpected end {e:?}"),
    }
}
both!(login_join_keepalive_kick, login_join_keepalive_kick);

async fn login_refused<V: Fake>(v: GameVersion) {
    let (l, addr) = listen().await;
    let server = async {
        let mut c = accept(&l).await;
        c.accept_login::<V>("Tester").await;
        c.send(&V::login_disconnect(r#"{"text":"You are banned"}"#))
            .await;
    };
    let cl = client(addr, v, "Tester");
    let mut idle = Idle;
    let (end, ()) = tokio::join!(cl.run(&mut idle), server);
    match end {
        Err(ClientError::LoginRefused(r)) => assert_eq!(r, "You are banned"),
        e => panic!("unexpected {e:?}"),
    }
}
both!(login_refused, login_refused);

async fn online_mode_needs_an_account<V: Fake>(v: GameVersion) {
    let (l, addr) = listen().await;
    let server = async {
        let mut c = accept(&l).await;
        c.accept_login::<V>("Tester").await;
        c.send(&V::encryption_request()).await;
        // The client gives up without answering.
        assert!(c.recv().await.is_none());
    };
    let cl = client(addr, v, "Tester");
    let mut idle = Idle;
    let (end, ()) = tokio::join!(cl.run(&mut idle), server);
    assert!(
        matches!(end, Err(ClientError::OnlineModeRequired)),
        "{end:?}"
    );
}
both!(online_mode_needs_an_account, online_mode_needs_an_account);

async fn server_closes<V: Fake>(v: GameVersion) {
    let (l, addr) = listen().await;
    let server = async {
        let mut c = accept(&l).await;
        c.login::<V>("Tester", 256).await;
        spawn::<V>(&mut c).await;
        c.until::<V>("position_look").await;
        drop(c);
    };
    let cl = client(addr, v, "Tester");
    let mut idle = Idle;
    let (end, ()) = tokio::join!(cl.run(&mut idle), server);
    assert!(matches!(end, Ok(SessionEnd::ServerClosed)), "{end:?}");
}
both!(server_closes, server_closes);

async fn closed_during_login<V: Fake>(v: GameVersion) {
    let (l, addr) = listen().await;
    let server = async {
        let mut c = accept(&l).await;
        c.accept_login::<V>("Tester").await;
        drop(c);
    };
    let cl = client(addr, v, "Tester");
    let mut idle = Idle;
    let (end, ()) = tokio::join!(cl.run(&mut idle), server);
    assert!(matches!(end, Err(ClientError::LoginClosed)), "{end:?}");
}
both!(closed_during_login, closed_during_login);

async fn malformed_packet<V: Fake>(v: GameVersion) {
    let (l, addr) = listen().await;
    let server = async {
        let mut c = accept(&l).await;
        c.login::<V>("Tester", -1).await;
        spawn::<V>(&mut c).await;
        // A keep-alive with a trailing byte: strict decoding rejects it.
        let mut p = V::keep_alive(1);
        let mut body = BytesMut::from(&p.body[..]);
        body.put_u8(0xaa);
        p.body = body.freeze();
        c.send(&p).await;
        while c.recv().await.is_some() {}
    };
    let cl = client(addr, v, "Tester");
    let mut idle = Idle;
    let (end, ()) = tokio::join!(cl.run(&mut idle), server);
    assert!(matches!(end, Err(ClientError::Decode { .. })), "{end:?}");
}
both!(malformed_packet, malformed_packet);

async fn garbage_frame<V: Fake>(v: GameVersion) {
    let (l, addr) = listen().await;
    let server = async {
        let mut c = accept(&l).await;
        c.login::<V>("Tester", 16).await;
        spawn::<V>(&mut c).await;
        // A compressed frame whose zlib stream is garbage.
        c.send_bytes(&[0x06, 0x40, 0xde, 0xad, 0xbe, 0xef, 0x00])
            .await;
        while c.recv().await.is_some() {}
    };
    let cl = client(addr, v, "Tester");
    let mut idle = Idle;
    let (end, ()) = tokio::join!(cl.run(&mut idle), server);
    assert!(matches!(end, Err(ClientError::Frame(_))), "{end:?}");
}
both!(garbage_frame, garbage_frame);

async fn read_timeout<V: Fake>(v: GameVersion) {
    let (l, addr) = listen().await;
    let server = async {
        let mut c = accept(&l).await;
        c.login::<V>("Tester", 256).await;
        spawn::<V>(&mut c).await;
        // Silent from now on; keep the socket open and drain what the client writes.
        while c.recv().await.is_some() {}
    };
    let cl = client(addr, v, "Tester").read_timeout(Duration::from_millis(600));
    let started = std::time::Instant::now();
    let mut idle = Idle;
    let (end, ()) = tokio::join!(cl.run(&mut idle), server);
    assert!(matches!(end, Err(ClientError::Timeout(_))), "{end:?}");
    assert!(started.elapsed() < Duration::from_secs(3));
}
both!(read_timeout, read_timeout);

/// The server holds the first position for 45 ticks after the join: 1.8.9's terrain screen
/// sends a keep-alive with id 0 on its 20th and 40th tick (none after the position); 1.12.2
/// and 1.16.5 send none. Switched off (`Client::terrain_screen_keep_alive(false)`), none on
/// any version.
async fn terrain_screen_keep_alive_with<V: Fake>(v: GameVersion, on: bool) {
    let (l, addr) = listen().await;
    let server = async {
        let mut c = accept(&l).await;
        c.login::<V>("Tester", 256).await;
        c.send(&V::join(42)).await;
        c.send(&V::chunk(0, 0)).await;
        /// The keep-alive ids the client sends for `d`.
        async fn collect<V: Fake>(c: &mut Conn, d: Duration, kas: &mut Vec<i64>) {
            let deadline = tokio::time::Instant::now() + d;
            while let Ok(p) = tokio::time::timeout_at(deadline, c.recv()).await {
                if let Some(id) = V::sb_keep_alive(&p.expect("client closed")) {
                    kas.push(id);
                }
            }
        }
        let mut kas = Vec::new();
        collect::<V>(&mut c, Duration::from_millis(45 * 50), &mut kas).await;
        c.send(&V::position(8.5, 64.0, 8.5, 1)).await;
        collect::<V>(&mut c, Duration::from_millis(1500), &mut kas).await;
        let expected: &[i64] = if V::PROTOCOL == 47 && on {
            &[0, 0]
        } else {
            &[]
        };
        assert_eq!(kas, expected);
    };
    let cl = client(addr, v, "Tester").terrain_screen_keep_alive(on);
    let mut idle = Idle;
    tokio::select! {
        end = cl.run(&mut idle) => panic!("session ended early: {end:?}"),
        () = server => {}
    }
}
async fn terrain_screen_keep_alive<V: Fake>(v: GameVersion) {
    terrain_screen_keep_alive_with::<V>(v, true).await;
}
both!(terrain_screen_keep_alive, terrain_screen_keep_alive);
async fn terrain_screen_keep_alive_off<V: Fake>(v: GameVersion) {
    terrain_screen_keep_alive_with::<V>(v, false).await;
}
both!(terrain_screen_keep_alive_off, terrain_screen_keep_alive_off);

/// Counts behaviour ticks; sends a chat line on tick 5 and quits on tick 60.
struct Counter {
    ticks: Arc<AtomicU64>,
    quit_at: u64,
}

impl Behavior for Counter {
    fn interests(&self) -> Interests {
        Interests::CHAT
    }
    fn tick(&mut self, ctx: &mut TickContext<'_>) {
        let n = self.ticks.fetch_add(1, Ordering::Relaxed) + 1;
        if n == 5 {
            ctx.chat("hello");
            ctx.set_controls(Controls {
                sneak: true,
                ..Controls::default()
            });
        }
        if n >= self.quit_at {
            ctx.disconnect("done");
        }
    }
}

async fn tick_order_on_the_wire<V: Fake>(v: GameVersion) {
    let (l, addr) = listen().await;
    let ticks = Arc::new(AtomicU64::new(0));
    let server = async {
        let mut c = accept(&l).await;
        c.login::<V>("Tester", 128).await;
        spawn::<V>(&mut c).await;
        c.until::<V>("position_look").await;
        // Every tick is exactly one movement packet; the chat of the behaviour's 5th tick
        // comes after the 4th movement packet and before that tick's own, followed by the
        // sneak entity_action.
        let mut ticks_seen = 0;
        let mut order = Vec::new();
        loop {
            let Some(p) = c.recv().await else { break };
            let n = V::sb_play_name(&p);
            match n {
                "flying" | "position" | "look" | "position_look" => ticks_seen += 1,
                _ => order.push((ticks_seen, n)),
            }
        }
        (ticks_seen, order)
    };
    let mut b = Counter {
        ticks: ticks.clone(),
        quit_at: 40,
    };
    // The fake server sends nothing after the spawn: keep the silent-server guard out of it.
    let cl = client(addr, v, "Tester").silent_hold(Duration::from_secs(10));
    let started = std::time::Instant::now();
    let (end, (movement, order)) = tokio::join!(cl.run(&mut b), server);
    let elapsed = started.elapsed();
    assert!(
        matches!(end, Ok(SessionEnd::Quit(ref r)) if r == "done"),
        "{end:?}"
    );
    assert_eq!(ticks.load(Ordering::Relaxed), 40);
    if v == GameVersion::V1_12_2 {
        // 1.9+ physics: standing still sends no idle packets (moves until the sent position
        // matches, then a refresh every 20 ticks); the chat still precedes the tick's sneak
        // entity_action.
        assert!((1..40).contains(&movement), "{movement} {order:?}");
        assert_eq!(order.len(), 2, "{order:?}");
        assert_eq!((order[0].1, order[1].1), ("chat", "entity_action"));
        assert_eq!(order[0].0, order[1].0);
    } else {
        // 40 behaviour ticks = 40 movement packets.
        assert_eq!(movement, 40, "{order:?}");
        assert_eq!(order, [(4, "chat"), (4, "entity_action")]);
    }
    // ~50 ms per tick.
    assert!(
        elapsed >= Duration::from_millis(40 * 50 - 100),
        "{elapsed:?}"
    );
}
both!(tick_order_on_the_wire, tick_order_on_the_wire);

async fn silent_server_freezes_behaviour<V: Fake>(v: GameVersion) {
    let (l, addr) = listen().await;
    let ticks = Arc::new(AtomicU64::new(0));
    let server = async {
        let mut c = accept(&l).await;
        c.login::<V>("Tester", 128).await;
        spawn::<V>(&mut c).await;
        c.until::<V>("position_look").await;
        // Silent for 1 s: movement packets keep coming.
        let mut moves = 0;
        let t = std::time::Instant::now();
        while t.elapsed() < Duration::from_millis(1000) {
            let n = V::sb_play_name(&c.recv().await.unwrap());
            if n == "flying" || n.starts_with("position") || n == "look" {
                moves += 1;
            }
        }
        // 1.9+ physics standing still: only the 20-tick position refresh.
        let min = if v == GameVersion::V1_12_2 { 1 } else { 15 };
        assert!(moves >= min, "movement continues while silent: {moves}");
        c.send(&V::kick(r#"{"text":"x"}"#)).await;
    };
    let mut b = Counter {
        ticks: ticks.clone(),
        quit_at: u64::MAX,
    };
    let cl = client(addr, v, "Tester").silent_hold(Duration::from_millis(200));
    let (end, ()) = tokio::join!(cl.run(&mut b), server);
    assert!(matches!(end, Ok(SessionEnd::Kicked { .. })), "{end:?}");
    // About 200 ms of behaviour ticks, not 1 s.
    let n = ticks.load(Ordering::Relaxed);
    assert!((2..=8).contains(&n), "behaviour ticks while silent: {n}");
}
both!(
    silent_server_freezes_behaviour,
    silent_server_freezes_behaviour
);

async fn shutdown_is_clean<V: Fake>(v: GameVersion) {
    let (l, addr) = listen().await;
    let server = async {
        let mut c = accept(&l).await;
        c.login::<V>("Tester", 128).await;
        spawn::<V>(&mut c).await;
        // Reads until the client's FIN.
        while c.recv().await.is_some() {}
    };
    let cl = client(addr, v, "Tester");
    let shutdown = tokio::time::sleep(Duration::from_millis(300));
    let mut idle = Idle;
    let (end, ()) = tokio::join!(cl.run_until(&mut idle, shutdown), server);
    assert!(matches!(end, Ok(SessionEnd::Shutdown)), "{end:?}");
}
both!(shutdown_is_clean, shutdown_is_clean);

/// Sends far more than the socket buffers hold.
struct Flood;
impl Behavior for Flood {
    fn name(&self) -> &str {
        "flood"
    }
    fn tick(&mut self, ctx: &mut TickContext<'_>) {
        for _ in 0..8 {
            ctx.send_raw(0x17, vec![0u8; 1 << 20]);
        }
    }
}

/// A server that joins the client and then sends keep-alives but reads nothing.
async fn never_reads<V: Fake>(l: &TcpListener) {
    let mut c = accept(l).await;
    c.login::<V>("Tester", -1).await;
    spawn::<V>(&mut c).await;
    loop {
        c.send(&V::keep_alive(1)).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A server that keeps sending but stops reading: the session fails after the read timeout
/// instead of waiting on its write for ever.
async fn server_stops_reading<V: Fake>(v: GameVersion) {
    let (l, addr) = listen().await;
    let cl = client(addr, v, "Tester").read_timeout(Duration::from_millis(600));
    let mut b = Flood;
    let end = tokio::select! {
        end = tokio::time::timeout(Duration::from_secs(10), cl.run(&mut b)) => end,
        () = never_reads::<V>(&l) => unreachable!(),
    };
    let end = end.expect("the session hangs on its write");
    assert!(matches!(end, Err(ClientError::Timeout(_))), "{end:?}");
}
both!(server_stops_reading, server_stops_reading);

/// The shutdown ends a session that waits on such a write.
async fn shutdown_during_a_blocked_write<V: Fake>(v: GameVersion) {
    let (l, addr) = listen().await;
    let cl = client(addr, v, "Tester").read_timeout(Duration::from_secs(30));
    let mut b = Flood;
    let shutdown = tokio::time::sleep(Duration::from_secs(1));
    let end = tokio::select! {
        end = tokio::time::timeout(Duration::from_secs(10), cl.run_until(&mut b, shutdown)) => end,
        () = never_reads::<V>(&l) => unreachable!(),
    };
    let end = end.expect("the shutdown waits for the write");
    assert!(matches!(end, Ok(SessionEnd::Shutdown)), "{end:?}");
}
both!(
    shutdown_during_a_blocked_write,
    shutdown_during_a_blocked_write
);

async fn chat_reaches_the_behaviour<V: Fake>(v: GameVersion) {
    struct Listen(Vec<String>);
    impl Behavior for Listen {
        fn interests(&self) -> Interests {
            Interests::CHAT
        }
        fn tick(&mut self, ctx: &mut TickContext<'_>) {
            self.0.extend(ctx.events().chat.iter().map(|m| m.plain()));
            if self.0.len() >= 2 {
                ctx.disconnect("got it");
            }
        }
    }
    let (l, addr) = listen().await;
    let server = async {
        let mut c = accept(&l).await;
        c.login::<V>("Tester", 128).await;
        // Chat before the spawn position is kept for the first tick.
        c.send(&V::join(42)).await;
        c.send(&V::chat(r#"{"text":"§awelcome"}"#)).await;
        c.send(&V::chunk(0, 0)).await;
        c.send(&V::position(8.5, 64.0, 8.5, 1)).await;
        c.until::<V>("position_look").await;
        c.send(&V::chat(
            r#"{"translate":"chat.type.text","with":["Bob","hi"]}"#,
        ))
        .await;
        while c.recv().await.is_some() {}
    };
    let mut b = Listen(Vec::new());
    let cl = client(addr, v, "Tester");
    let (end, ()) = tokio::join!(cl.run(&mut b), server);
    assert!(matches!(end, Ok(SessionEnd::Quit(_))), "{end:?}");
    assert_eq!(b.0[0], "welcome");
    assert!(b.0[1].contains("Bob") && b.0[1].contains("hi"), "{:?}", b.0);
}
both!(chat_reaches_the_behaviour, chat_reaches_the_behaviour);

/// Server resource packs (`onResourcePackSend` with the server entry's policy set): a remote
/// pack is answered accepted then loaded (1.8 echoes the hash), a `level://` pack failed
/// download; with the option off, declined. Nothing is downloaded.
async fn resource_packs_are_answered<V: Fake>(v: GameVersion) {
    for on in [true, false] {
        let (l, addr) = listen().await;
        let server = async {
            let mut c = accept(&l).await;
            c.login::<V>("Tester", 128).await;
            spawn::<V>(&mut c).await;
            c.until::<V>("position_look").await;
            let hash = "0123456789abcdef0123456789abcdef01234567";
            let mut got = Vec::new();
            for (url, n) in [
                ("https://example.invalid/pack.zip", if on { 2 } else { 1 }),
                ("level://world/resources.zip", 1),
            ] {
                c.send(&V::pack_prompt(url, hash)).await;
                for _ in 0..n {
                    let p = loop {
                        let p = c.recv().await.expect("answer");
                        if V::sb_play_name(&p) == "resource_pack_receive" {
                            break p;
                        }
                    };
                    got.push(V::pack_status(&p));
                }
            }
            let h = if V::PROTOCOL == 47 { hash } else { "" };
            let want: Vec<(String, i32)> = if on { vec![3, 0, 2] } else { vec![1, 2] }
                .into_iter()
                .map(|r| (h.to_string(), r))
                .collect();
            assert_eq!(got, want, "{v:?} accept {on}");
            c.send(&V::kick(r#"{"text":"done"}"#)).await;
        };
        let cl = client(addr, v, "Tester").accept_required_resource_packs(on);
        let mut idle = Idle;
        let (end, ()) = tokio::join!(cl.run(&mut idle), server);
        assert!(matches!(end, Ok(SessionEnd::Kicked { .. })), "{end:?}");
    }
}
both!(resource_packs_are_answered, resource_packs_are_answered);

/// Resource pack timing on 1.8 – 1.16 (`ghast_client::packs::PackTiming`): "accepted" at
/// once, "loaded" after the load delay in client ticks (no "downloaded" status before 1.20.3);
/// a new pack while one loads cancels it (`ResourcePackLoader.clear`: "failed download" for
/// the old one at once, after the new one's "accepted").
async fn resource_pack_delays<V: Fake>(v: GameVersion) {
    let (l, addr) = listen().await;
    let server = async {
        let mut c = accept(&l).await;
        c.login::<V>("Tester", 128).await;
        spawn::<V>(&mut c).await;
        c.until::<V>("position_look").await;
        let url = "https://example.invalid/pack.zip";
        let h = |s: &str| if V::PROTOCOL == 47 { s } else { "" }.to_string();
        let mut got = Vec::new();
        let t0 = std::time::Instant::now();
        c.send(&V::pack_prompt(url, "a")).await;
        while got.len() < 2 {
            let p = c.recv().await.expect("answer");
            if V::sb_play_name(&p) == "resource_pack_receive" {
                got.push((V::pack_status(&p), t0.elapsed()));
            }
        }
        assert_eq!(got[0].0, (h("a"), 3));
        assert_eq!(got[1].0, (h("a"), 0));
        assert!(
            got[1].1 >= Duration::from_millis(350),
            "loaded after {:?}",
            got[1].1
        );
        c.send(&V::pack_prompt(url, "b")).await;
        c.send(&V::pack_prompt(url, "c")).await;
        let mut got = Vec::new();
        while got.len() < 4 {
            let p = c.recv().await.expect("answer");
            if V::sb_play_name(&p) == "resource_pack_receive" {
                got.push(V::pack_status(&p));
            }
        }
        assert_eq!(
            got,
            [(h("b"), 3), (h("c"), 3), (h("b"), 2), (h("c"), 0)],
            "{v:?}"
        );
        c.send(&V::kick(r#"{"text":"done"}"#)).await;
    };
    let timing = ghast_client::packs::PackTiming::new().load(8..=8);
    let cl = client(addr, v, "Tester").resource_pack_timing(timing);
    let mut idle = Idle;
    let (end, ()) = tokio::join!(cl.run(&mut idle), server);
    assert!(matches!(end, Ok(SessionEnd::Kicked { .. })), "{end:?}");
}
both!(resource_pack_delays, resource_pack_delays);

/// A real download (feature `resource-pack-download`) on 1.8 – 1.16: a new pack while the
/// previous one's download hangs cancels that download (its connection closes, "failed
/// download" for it), and the new pack loads at once instead of waiting for the hung one.
#[cfg(feature = "resource-pack-download")]
async fn resource_pack_cancel_stops_the_download<V: Fake>(v: GameVersion) {
    let hang = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let slow = hang.local_addr().unwrap().port();
    let closed = Arc::new(tokio::sync::Notify::new());
    let c2 = closed.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = hang.accept().await {
            let c = c2.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                while s.read(&mut buf).await.is_ok_and(|n| n > 0) {}
                c.notify_one();
            });
        }
    });
    let fast = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = fast.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = fast.accept().await {
            tokio::spawn(async move {
                let mut req = Vec::new();
                let mut buf = [0u8; 1024];
                while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut buf).await {
                        Ok(n) if n > 0 => req.extend_from_slice(&buf[..n]),
                        _ => return,
                    }
                }
                let _ = s
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\npack",
                    )
                    .await;
                let _ = s.shutdown().await;
            });
        }
    });
    let (l, addr) = listen().await;
    let server = async {
        let mut c = accept(&l).await;
        c.login::<V>("Tester", 128).await;
        spawn::<V>(&mut c).await;
        c.until::<V>("position_look").await;
        let h = |s: &str| if V::PROTOCOL == 47 { s } else { "" }.to_string();
        let answer = |p: &RawPacket| {
            (V::sb_play_name(p) == "resource_pack_receive").then(|| V::pack_status(p))
        };
        let closed = closed.notified();
        c.send(&V::pack_prompt(
            &format!("http://127.0.0.1:{slow}/a.zip"),
            "a",
        ))
        .await;
        let first = loop {
            if let Some(a) = answer(&c.recv().await.expect("answer")) {
                break a;
            }
        };
        assert_eq!(first, (h("a"), 3));
        tokio::time::sleep(Duration::from_millis(200)).await;
        c.send(&V::pack_prompt(
            &format!("http://127.0.0.1:{port}/b.zip"),
            "b",
        ))
        .await;
        let mut got = Vec::new();
        tokio::time::timeout(Duration::from_secs(10), async {
            while got.len() < 3 {
                if let Some(a) = answer(&c.recv().await.expect("answer")) {
                    got.push(a);
                }
            }
        })
        .await
        .expect("the new pack does not wait for the hung download");
        assert_eq!(got, [(h("b"), 3), (h("a"), 2), (h("b"), 0)], "{v:?}");
        tokio::time::timeout(Duration::from_secs(5), closed)
            .await
            .expect("the cancelled download's connection closes");
        c.send(&V::kick(r#"{"text":"done"}"#)).await;
    };
    let download = ghast_client::packs::PackDownload::new()
        .allow_local(true)
        .timeout(Duration::from_secs(120));
    let cl = client(addr, v, "Tester").download_resource_packs(Some(download));
    let mut idle = Idle;
    let (end, ()) = tokio::join!(cl.run(&mut idle), server);
    assert!(matches!(end, Ok(SessionEnd::Kicked { .. })), "{end:?}");
}
#[cfg(feature = "resource-pack-download")]
both!(
    resource_pack_cancel_stops_the_download,
    resource_pack_cancel_stops_the_download
);

/// A real download the web server answers with an error page, or with a redirect to another
/// protocol (which `HttpURLConnection` does not follow): on 1.8 – 1.12 vanilla's
/// `NetworkUtils` logs it and ends normally, so the server hears "loaded"; the behaviour is
/// still told that nothing was fetched. 1.16 answers "failed download". So does every version
/// when no answer came at all, except that 1.8 calls a URL it cannot open loaded too.
#[cfg(feature = "resource-pack-download")]
async fn resource_pack_http_error<V: Fake>(v: GameVersion) {
    use ghast_client::packs::ResourcePackEvent;
    #[derive(Default)]
    struct Failures(Vec<String>);
    impl Behavior for Failures {
        fn tick(&mut self, ctx: &mut TickContext<'_>) {
            for e in ctx.events().resource_packs() {
                match e {
                    ResourcePackEvent::FetchFailed { reason, .. } => self.0.push(reason.clone()),
                    ResourcePackEvent::Fetched { .. } => self.0.push("fetched".to_owned()),
                    _ => {}
                }
            }
        }
    }
    let http = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = http.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = http.accept().await {
            let mut req = Vec::new();
            let mut buf = [0u8; 1024];
            while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                match s.read(&mut buf).await {
                    Ok(n) if n > 0 => req.extend_from_slice(&buf[..n]),
                    _ => break,
                }
            }
            let head = if req.starts_with(b"GET /missing") {
                "404 Not Found"
            } else {
                "301 Moved Permanently\r\nLocation: https://127.0.0.1/pack.zip"
            };
            let answer =
                format!("HTTP/1.1 {head}\r\nContent-Length: 4\r\nConnection: close\r\n\r\nnone");
            let _ = s.write_all(answer.as_bytes()).await;
            let _ = s.shutdown().await;
        }
    });
    // A port nothing listens on.
    let closed = {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        l.local_addr().unwrap().port()
    };
    let legacy = if V::PROTOCOL < 700 { 0 } else { 2 };
    let mut offers = vec![
        (format!("http://127.0.0.1:{port}/missing.zip"), legacy),
        (format!("http://127.0.0.1:{port}/moved.zip"), legacy),
        (format!("http://127.0.0.1:{closed}/gone.zip"), 2),
    ];
    if V::PROTOCOL == 47 {
        offers.push(("no url at all".to_owned(), 0));
        offers.push(("ftp://127.0.0.1/pack.zip".to_owned(), 0));
    }
    let count = offers.len();
    let (l, addr) = listen().await;
    let server = async {
        let mut c = accept(&l).await;
        c.login::<V>("Tester", 128).await;
        spawn::<V>(&mut c).await;
        c.until::<V>("position_look").await;
        for (url, last) in offers {
            c.send(&V::pack_prompt(&url, "a")).await;
            let mut got = Vec::new();
            while got.len() < 2 {
                let p = c.recv().await.expect("answer");
                if V::sb_play_name(&p) == "resource_pack_receive" {
                    got.push(V::pack_status(&p).1);
                }
            }
            assert_eq!(got, [3, last], "{v:?} {url}");
        }
        // The last event reaches the behaviour with the next tick.
        c.until::<V>("position_look").await;
        c.send(&V::kick(r#"{"text":"done"}"#)).await;
    };
    let download = ghast_client::packs::PackDownload::new().allow_local(true);
    let cl = client(addr, v, "Tester").download_resource_packs(Some(download));
    let mut b = Failures::default();
    let (end, ()) = tokio::join!(cl.run(&mut b), server);
    assert!(matches!(end, Ok(SessionEnd::Kicked { .. })), "{end:?}");
    assert_eq!(b.0.len(), count, "{:?}", b.0);
    assert!(!b.0.contains(&"fetched".to_owned()), "{:?}", b.0);
    assert!(b.0[0].contains("404"), "{:?}", b.0);
}
#[cfg(feature = "resource-pack-download")]
both!(resource_pack_http_error, resource_pack_http_error);

/// The auth-lobby case (1.8, dimension 1 = the End, no sky light): the first map_chunk for
/// the player's column announces one section (bit mask 1, ground-up) but carries only the
/// 256 biome bytes. The session goes on: keep-alives are answered, a later valid chunk (no
/// sky light, as in dimension 1) loads the column, and the bot stands on it and ticks.
#[tokio::test]
async fn malformed_chunk_keeps_the_session() {
    struct Ticks(u32, f64);
    impl Behavior for Ticks {
        fn tick(&mut self, ctx: &mut TickContext<'_>) {
            self.0 += 1;
            self.1 = ctx.pose().pos.y;
            if self.0 == 10 {
                ctx.disconnect("fine");
            }
        }
    }
    use ghast_protocol::v1_8::play::clientbound as cb;
    let bad = |x, z| {
        raw(&cb::MapChunk {
            x,
            z,
            ground_up: true,
            bit_map: 1,
            chunk_data: Bytes::from_static(&[1; 256]),
        })
    };
    // A valid dimension-1 column: section 3 (y 48..63) with stone on top, block light,
    // no sky light, biomes.
    let good = |x, z| {
        let mut d = BytesMut::with_capacity(10_496);
        for i in 0..4096 {
            d.put_u16_le(if i >> 8 == 15 { 1 << 4 } else { 0 });
        }
        d.put_bytes(0, 2048);
        d.put_bytes(1, 256);
        raw(&cb::MapChunk {
            x,
            z,
            ground_up: true,
            bit_map: 1 << 3,
            chunk_data: d.freeze(),
        })
    };
    let (l, addr) = listen().await;
    let server = async {
        let mut c = accept(&l).await;
        c.login::<V1_8>("Tester", 128).await;
        c.send(&raw(&cb::Login {
            entity_id: 1,
            game_mode: 2, // adventure
            dimension: 1,
            difficulty: 1,
            max_players: 1,
            level_type: ByteString::from("default"),
            reduced_debug_info: false,
        }))
        .await;
        c.send(&bad(0, 0)).await;
        c.send(&bad(5, 5)).await;
        c.send(&V1_8::keep_alive(9)).await;
        let before = c.until::<V1_8>("keep_alive").await;
        assert!(!before.contains(&"position_look"), "{before:?}");
        c.send(&good(0, 0)).await;
        c.send(&V1_8::position(8.5, 64.0, 8.5, 1)).await;
        // A malformed copy after the spawn drops the column again; a good one reloads it.
        c.send(&bad(0, 0)).await;
        c.send(&good(0, 0)).await;
        while c.recv().await.is_some() {}
    };
    let mut b = Ticks(0, 0.0);
    let cl = client(addr, GameVersion::V1_8_9, "Tester");
    let (end, ()) = tokio::join!(cl.run(&mut b), server);
    assert!(matches!(end, Ok(SessionEnd::Quit(_))), "{end:?}");
    assert_eq!(b.0, 10);
    assert_eq!(b.1, 64.0, "standing on the dimension-1 chunk's stone");
}

/// With only that malformed chunk for the player's column (the lobby never sends a good
/// one), the bot still plays: vanilla keeps the column it created before the fill failed,
/// so the behaviour ticks and can type its /login.
#[tokio::test]
async fn lobby_with_only_a_bad_chunk_still_ticks() {
    struct Login(bool);
    impl Behavior for Login {
        fn tick(&mut self, ctx: &mut TickContext<'_>) {
            if !self.0 {
                ctx.chat("/login secret");
                self.0 = true;
            }
        }
    }
    use ghast_protocol::v1_8::play::clientbound as cb;
    let (l, addr) = listen().await;
    let server = async {
        let mut c = accept(&l).await;
        c.login::<V1_8>("Tester", 128).await;
        c.send(&raw(&cb::Login {
            entity_id: 1,
            game_mode: 2,
            dimension: 1,
            difficulty: 1,
            max_players: 1,
            level_type: ByteString::from("default"),
            reduced_debug_info: false,
        }))
        .await;
        c.send(&raw(&cb::MapChunk {
            x: 0,
            z: 0,
            ground_up: true,
            bit_map: 1,
            chunk_data: Bytes::from_static(&[1; 256]),
        }))
        .await;
        c.send(&V1_8::position(8.5, 64.0, 8.5, 1)).await;
        c.until::<V1_8>("chat").await;
        c.send(&V1_8::kick(r#"{"text":"logged in"}"#)).await;
        while c.recv().await.is_some() {}
    };
    let mut b = Login(false);
    let cl = client(addr, GameVersion::V1_8_9, "Tester");
    let (end, ()) = tokio::join!(cl.run(&mut b), server);
    assert!(matches!(end, Ok(SessionEnd::Kicked { .. })), "{end:?}");
    assert!(b.0);
}

/// `Interests::ENTITIES` can be switched on and off mid-session: tracking starts empty
/// (an entity spawned before is unknown) but knows our own entity id from the join, sees
/// spawns from then on, and switching off frees the store.
async fn entities_switch_at_run_time<V: Fake>(v: GameVersion) {
    /// Our entity id, orb 77 known, orb 78 known.
    type Seen = (Option<i32>, bool, bool);
    struct Watch {
        n: u32,
        on: bool,
        seen: Vec<(u32, Option<Seen>)>,
        stage: u8,
    }
    impl Behavior for Watch {
        fn interests(&self) -> Interests {
            if self.on {
                Interests::ENTITIES
            } else {
                Interests::NONE
            }
        }
        fn tick(&mut self, ctx: &mut TickContext<'_>) {
            self.n += 1;
            let es = ctx
                .entities()
                .map(|e| (e.self_id(), e.get(77).is_some(), e.get(78).is_some()));
            self.seen.push((self.n, es));
            match self.stage {
                0 if self.n == 5 => {
                    self.on = true;
                    ctx.chat("on");
                    self.stage = 1;
                }
                1 if es.is_some_and(|e| e.2) => {
                    self.on = false;
                    self.stage = 2;
                }
                2 if es.is_none() => ctx.disconnect("done"),
                _ => {}
            }
        }
    }
    let (l, addr) = listen().await;
    let server = async {
        let mut c = accept(&l).await;
        c.login::<V>("Tester", 128).await;
        spawn::<V>(&mut c).await;
        c.until::<V>("position_look").await;
        c.send(&V::xp_orb(77)).await;
        c.until::<V>("chat").await;
        c.send(&V::xp_orb(78)).await;
        while c.recv().await.is_some() {}
    };
    let mut b = Watch {
        n: 0,
        on: false,
        seen: Vec::new(),
        stage: 0,
    };
    let cl = client(addr, v, "Tester");
    let (end, ()) = tokio::join!(cl.run(&mut b), server);
    assert!(
        matches!(end, Ok(SessionEnd::Quit(_))),
        "{end:?} {:?}",
        b.seen
    );
    // Off before the switch, then a tracker that knows us (42) and only the later orb.
    assert!(b.seen.iter().take(5).all(|s| s.1.is_none()), "{:?}", b.seen);
    let on: Vec<_> = b.seen.iter().filter_map(|s| s.1).collect();
    assert!(on.iter().all(|e| e.0 == Some(42)), "{on:?}");
    assert!(
        on.iter().all(|e| !e.1),
        "orb 77 spawned before the switch: {on:?}"
    );
    let last = on.last().unwrap();
    assert!(last.2, "orb 78 tracked: {on:?}");
    assert_eq!(
        b.seen.last().unwrap().1,
        None,
        "store freed after switching off"
    );
}
both!(entities_switch_at_run_time, entities_switch_at_run_time);

/// A container the server opens holds the mouse (no digging) until it is closed — by the
/// behaviour (`close_window`, the client's own close) or by the server — then the held left
/// button digs again on the next movement step.
async fn window_close_frees_the_buttons<V: Fake>(v: GameVersion, client_closes: bool) {
    struct Miner {
        client_closes: bool,
        open_ticks: u32,
        closed: bool,
    }
    impl Behavior for Miner {
        fn tick(&mut self, ctx: &mut TickContext<'_>) {
            ctx.set_aim(90.0, 89.5);
            ctx.set_buttons(ghast_client::Buttons {
                left: true,
                right: false,
            });
            if ctx.open_window().is_some() {
                self.open_ticks += 1;
                if self.client_closes && self.open_ticks == 20 {
                    ctx.close_window().unwrap();
                    assert_eq!(ctx.open_window(), None);
                    assert!(!ctx.inventory().gui_open());
                    self.closed = true;
                }
            } else if self.open_ticks > 0 && !self.client_closes {
                self.closed = true;
            }
            if ctx.broken() > 0 || ctx.mining().is_some() {
                ctx.disconnect("digging");
            }
        }
    }
    let (l, addr) = listen().await;
    let server = async {
        let mut c = accept(&l).await;
        c.login::<V>("Tester", 128).await;
        spawn::<V>(&mut c).await;
        c.until::<V>("position_look").await;
        // The floor under the player (the 1.16 test chunk is empty) and a container at once,
        // before the bot has turned down to the floor.
        c.send(&V::stone(8, 63, 8)).await;
        c.send(&V::open_chest(5)).await;
        let mut seen = Vec::new();
        let mut moves_after_close: Option<u32> = None;
        let mut server_closed = false;
        let started = tokio::time::Instant::now();
        loop {
            if !client_closes && !server_closed && started.elapsed() > Duration::from_millis(1000) {
                c.send(&V::close_window(5)).await;
                server_closed = true;
                moves_after_close = Some(0);
            }
            let Ok(p) = tokio::time::timeout(Duration::from_millis(100), c.recv()).await else {
                continue;
            };
            let Some(p) = p else { break };
            let n = V::sb_play_name(&p);
            seen.push(n);
            match n {
                "close_window" => {
                    assert!(
                        client_closes,
                        "the client closed a window the server closed"
                    );
                    moves_after_close = Some(0);
                }
                "block_dig" => {
                    let m = moves_after_close
                        .unwrap_or_else(|| panic!("dug with the window open: {seen:?}"));
                    // The closing tick (client close) or the first tick after the server's
                    // close already digs.
                    assert!(m <= 2, "dig {m} movement packets after the close");
                    // Until the bot disconnects.
                    while c.recv().await.is_some() {}
                    return;
                }
                "flying" | "position" | "look" | "position_look" => {
                    if let Some(m) = moves_after_close.as_mut() {
                        *m += 1;
                    }
                }
                _ => {}
            }
        }
        panic!("no dig: {seen:?}");
    };
    let mut b = Miner {
        client_closes,
        open_ticks: 0,
        closed: false,
    };
    let cl = client(addr, v, "Tester");
    let (end, ()) = tokio::join!(cl.run(&mut b), server);
    assert!(matches!(end, Ok(SessionEnd::Quit(_))), "{end:?}");
    assert!(
        b.open_ticks >= 15,
        "the window was seen open ({} ticks)",
        b.open_ticks
    );
    assert!(b.closed);
}
async fn client_close_frees_the_buttons<V: Fake>(v: GameVersion) {
    window_close_frees_the_buttons::<V>(v, true).await;
}
async fn server_close_frees_the_buttons<V: Fake>(v: GameVersion) {
    window_close_frees_the_buttons::<V>(v, false).await;
}
both!(
    client_close_frees_the_buttons,
    client_close_frees_the_buttons
);
both!(
    server_close_frees_the_buttons,
    server_close_frees_the_buttons
);

/// `Behavior::raw_packets`: a packet the core consumes (the position) and one it normally drops
/// before decoding (update_time) both reach `TickEvents::raw` undecoded, in arrival order,
/// and the core still applies the position.
async fn raw_packets_reach_the_behaviour<V: Fake>(v: GameVersion) {
    struct Tap {
        ids: [i32; 2],
        seen: Vec<(i32, usize)>,
        pos: Option<f64>,
    }
    impl Behavior for Tap {
        fn raw_packets(&self, _v: GameVersion) -> std::borrow::Cow<'static, [i32]> {
            std::borrow::Cow::Owned(self.ids.to_vec())
        }
        fn tick(&mut self, ctx: &mut TickContext<'_>) {
            let mut last = None;
            for r in &ctx.events().raw {
                assert!(last.is_none_or(|t| t <= r.at), "arrival order");
                last = Some(r.at);
                self.seen.push((r.id, r.body.len()));
            }
            assert!(ctx.last_inbound().is_some());
            self.pos = Some(ctx.pose().pos.x);
            if self.seen.iter().any(|s| s.0 == self.ids[1]) {
                ctx.disconnect("got it");
            }
        }
    }
    let (pos_id, time_id) = match v {
        GameVersion::V1_8_9 => (
            ghast_protocol::v1_8::play::clientbound::id::POSITION,
            ghast_protocol::v1_8::play::clientbound::id::UPDATE_TIME,
        ),
        GameVersion::V1_12_2 => (
            ghast_protocol::v1_12_2::play::clientbound::id::POSITION,
            ghast_protocol::v1_12_2::play::clientbound::id::UPDATE_TIME,
        ),
        _ => (
            ghast_protocol::v1_16_5::play::clientbound::id::POSITION,
            ghast_protocol::v1_16_5::play::clientbound::id::UPDATE_TIME,
        ),
    };
    let (l, addr) = listen().await;
    let server = async {
        let mut c = accept(&l).await;
        c.login::<V>("Tester", 128).await;
        spawn::<V>(&mut c).await;
        c.until::<V>("position_look").await;
        // update_time: world age and time of day (two longs).
        c.send(&RawPacket::new(time_id, Bytes::from_static(&[0; 16])))
            .await;
        while c.recv().await.is_some() {}
    };
    let mut b = Tap {
        ids: [pos_id, time_id],
        seen: Vec::new(),
        pos: None,
    };
    let cl = client(addr, v, "Tester");
    let (end, ()) = tokio::join!(cl.run(&mut b), server);
    assert!(matches!(end, Ok(SessionEnd::Quit(_))), "{end:?}");
    let ids: Vec<i32> = b.seen.iter().map(|s| s.0).collect();
    assert_eq!(ids, [pos_id, time_id], "{:?}", b.seen);
    assert_eq!(b.seen[1].1, 16);
    assert_eq!(
        b.pos,
        Some(8.5),
        "the core still applies the tapped position"
    );
}
both!(
    raw_packets_reach_the_behaviour,
    raw_packets_reach_the_behaviour
);

/// The session future is `Send` with a `Send` behaviour, so many bots can share a
/// multi-threaded runtime; one bot's failure stays in its task.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn many_bots_one_runtime() {
    fn assert_send<T: Send>(t: T) -> T {
        t
    }
    let (l, addr) = listen().await;
    let server = tokio::spawn(async move {
        // First bot: refused; second bot: kicked after joining.
        let mut c = accept(&l).await;
        c.accept_login::<V1_8>("BotA").await;
        c.send(&V1_8::login_disconnect(r#"{"text":"no"}"#)).await;
        let mut c = accept(&l).await;
        c.login::<V1_8>("BotB", 64).await;
        spawn::<V1_8>(&mut c).await;
        c.until::<V1_8>("position_look").await;
        c.send(&V1_8::kick(r#"{"text":"bye"}"#)).await;
    });
    let a = client(addr.clone(), GameVersion::V1_8_9, "BotA");
    let ra = tokio::spawn(assert_send(async move { a.run(&mut Idle).await }));
    let ra = ra.await.unwrap();
    let b = client(addr, GameVersion::V1_8_9, "BotB");
    let rb = tokio::spawn(assert_send(async move { b.run(&mut Idle).await }));
    assert!(matches!(ra, Err(ClientError::LoginRefused(_))));
    assert!(matches!(rb.await.unwrap(), Ok(SessionEnd::Kicked { .. })));
    server.await.unwrap();
}

// ---- sub-versions served by another version's code -----------------------------------

/// A sub-version (1.12.1, 1.16.2, 1.16.3) logs in with its own protocol number, plays with
/// the serving version's packets (1.12.1: VarInt keep-alive ids both ways) and reports its
/// own version to the behaviour.
async fn sub_version_session<V: Fake>(v: GameVersion) {
    struct Seen(Option<GameVersion>);
    impl Behavior for Seen {
        fn tick(&mut self, ctx: &mut TickContext<'_>) {
            self.0 = Some(ctx.version());
        }
    }
    assert_ne!(v.protocol(), V::PROTOCOL);
    let (l, addr) = listen().await;
    let server = async {
        let mut c = accept(&l).await;
        let hs = c.recv().await.unwrap();
        assert_eq!(hs.id, 0);
        assert_eq!(V::handshake_protocol(&hs), v.protocol());
        let ls = c.recv().await.unwrap();
        assert_eq!(V::login_start_name(&ls), "Tester");
        c.send(&V::login_compress(64)).await;
        c.enc.set_compression(64);
        c.dec.set_compression(64);
        c.send(&V::login_success("Tester")).await;
        spawn::<V>(&mut c).await;
        let id: i64 = 300_000;
        if v == GameVersion::V1_12_1 {
            c.send(&raw(
                &ghast_protocol::v1_12_1::play::clientbound::KeepAlive {
                    keep_alive_id: id as i32,
                },
            ))
            .await;
        } else {
            c.send(&V::keep_alive(id)).await;
        }
        // By id: the 1.12.2 decoder of the fake server does not read 1.12.1's keep-alive.
        let keep_alive_id = if v == GameVersion::V1_12_1 {
            ghast_protocol::v1_12_1::play::serverbound::id::KEEP_ALIVE
        } else {
            ghast_protocol::v1_16_5::play::serverbound::id::KEEP_ALIVE
        };
        let answer = loop {
            let p = c.recv().await.expect("closed before the keep-alive answer");
            if p.id == keep_alive_id {
                break p;
            }
        };
        let echoed = if v == GameVersion::V1_12_1 {
            i64::from(
                answer
                    .decode_as::<ghast_protocol::v1_12_1::play::serverbound::KeepAlive>()
                    .unwrap()
                    .keep_alive_id,
            )
        } else {
            answer
                .decode_as::<ghast_protocol::v1_16_5::play::serverbound::KeepAlive>()
                .unwrap()
                .keep_alive_id
        };
        assert_eq!(echoed, id);
        // A few ticks (one movement packet each) so the behaviour has run.
        let mut moves = 0;
        while moves < 3 {
            let p = c.recv().await.expect("closed before the ticks");
            if V::sb_play_name(&p).starts_with("position") || V::sb_play_name(&p) == "flying" {
                moves += 1;
            }
        }
        c.send(&V::kick(r#"{"text":"bye"}"#)).await;
    };
    let cl = client(addr, v, "Tester");
    let mut seen = Seen(None);
    let (end, ()) = tokio::join!(cl.run(&mut seen), server);
    match end.unwrap() {
        SessionEnd::Kicked { reason, .. } => assert_eq!(reason, "bye"),
        e => panic!("unexpected end {e:?}"),
    }
    assert_eq!(seen.0, Some(v));
}

#[tokio::test]
async fn v1_12_1_session() {
    sub_version_session::<V1_12_2>(GameVersion::V1_12_1).await;
}

#[tokio::test]
async fn v1_16_2_session() {
    sub_version_session::<V1_16_5>(GameVersion::V1_16_2).await;
}

#[tokio::test]
async fn v1_16_3_session() {
    sub_version_session::<V1_16_5>(GameVersion::V1_16_3).await;
}

/// Falls, asks to glide on tick 6 and records the first tick `is_gliding` holds.
struct GlideAsk {
    ticks: u64,
    gliding_at: Option<u64>,
}

impl Behavior for GlideAsk {
    fn tick(&mut self, ctx: &mut TickContext<'_>) {
        self.ticks += 1;
        ctx.set_controls(Controls::NONE);
        if self.ticks == 6 {
            ctx.start_gliding();
        }
        if self.gliding_at.is_none() && ctx.is_gliding() {
            self.gliding_at = Some(self.ticks);
        }
        if self.ticks >= 20 {
            ctx.disconnect("done");
        }
    }
}

/// 1.12.2: the server starts a glide by our entity data's flag 7, which it sends right after
/// the client's `start_fall_flying` request (a server answers in the same read). The client
/// starts reading its entity data at that jump press: the packet filter must already let the
/// answer in, or the client falls on while the server (and an anticheat) has it gliding.
#[tokio::test]
async fn v1_12_2_glide_starts_on_the_servers_immediate_answer() {
    use ghast_protocol::v1_12_2::play::{clientbound as cb, serverbound as sb};
    let (l, addr) = listen().await;
    let server = async {
        let mut c = accept(&l).await;
        c.login::<V1_12_2>("Tester", 256).await;
        c.send(&V1_12_2::join(42)).await;
        c.send(&V1_12_2::chunk(0, 0)).await;
        c.send(&V1_12_2::position(8.5, 200.0, 8.5, 1)).await;
        // An elytra in the chest slot (window 0 slot 6: item 443, count 1, damage 0, no tag).
        let mut b = BytesMut::new();
        b.put_i8(0);
        b.put_i16(6);
        b.put_i16(443);
        b.put_i8(1);
        b.put_i16(0);
        b.put_u8(0);
        c.send(&RawPacket::new(cb::id::SET_SLOT, b.freeze())).await;
        let mut asked = 0;
        while let Some(p) = c.recv().await {
            if p.id != sb::id::ENTITY_ACTION {
                continue;
            }
            let a: sb::EntityAction = p.decode_as().unwrap();
            if a.action_id.0 == 8 {
                asked += 1;
                // Entity 42, index 0, type byte, flag 7 (fall flying); end of the list.
                let mut b = BytesMut::new();
                b.put_u8(42);
                b.put_u8(0);
                b.put_u8(0);
                b.put_u8(0x80);
                b.put_u8(0xff);
                c.send(&RawPacket::new(cb::id::ENTITY_METADATA, b.freeze()))
                    .await;
            }
        }
        asked
    };
    let cl = client(addr, GameVersion::V1_12_2, "Tester").silent_hold(Duration::from_secs(10));
    let mut b = GlideAsk {
        ticks: 0,
        gliding_at: None,
    };
    let (end, asked) = tokio::join!(cl.run(&mut b), server);
    assert!(
        matches!(end, Ok(SessionEnd::Quit(ref r)) if r == "done"),
        "{end:?}"
    );
    assert_eq!(asked, 1, "one glide request");
    // The answer arrives before the next tick (a local socket): gliding from tick 7.
    assert!(
        b.gliding_at.is_some_and(|t| t <= 8),
        "gliding from tick {:?}",
        b.gliding_at
    );
}

/// A villager's offers pass the filter only while its window is open: the client adds them
/// when `open_window` arrives and the offers right behind it in the same read are decoded.
async fn merchant_offers_follow_the_window<V: Fake>(v: GameVersion) {
    struct Trader;
    impl Behavior for Trader {
        fn tick(&mut self, ctx: &mut TickContext<'_>) {
            if ctx.inventory().trade_offers().is_some_and(|o| o.len() == 1) {
                ctx.disconnect("offers");
            }
        }
    }
    let (l, addr) = listen().await;
    let server = async {
        let mut c = accept(&l).await;
        c.login::<V>("Tester", 128).await;
        spawn::<V>(&mut c).await;
        c.until::<V>("position_look").await;
        // offers without a window: dropped by the filter
        c.send(&V::merchant_offers(3)).await;
        // the window and its offers in one write
        c.enc.write_raw(&V::open_merchant(3)).unwrap();
        c.enc.write_raw(&V::merchant_offers(3)).unwrap();
        c.flush().await;
        let r = tokio::time::timeout(Duration::from_secs(5), async {
            while c.recv().await.is_some() {}
        })
        .await;
        assert!(r.is_ok(), "the client never saw the offers");
    };
    let cl = client(addr, v, "Tester");
    let mut b = Trader;
    let (end, ()) = tokio::join!(cl.run(&mut b), server);
    assert!(matches!(end, Ok(SessionEnd::Quit(_))), "{end:?}");
}
both!(
    merchant_offers_follow_the_window,
    merchant_offers_follow_the_window
);

/// 1.16.5: a behaviour that taps `declare_recipes` without `Interests::RECIPES` gets the copy,
/// but the inventory neither decodes nor keeps the recipes; switching the flag on reads them,
/// switching it off again frees them.
#[tokio::test]
async fn recipes_follow_the_interest() {
    use ghast_protocol::v1_16_5::play::clientbound as cb;
    #[derive(PartialEq)]
    enum Phase {
        Tapped,
        On,
        Off,
    }
    struct Book {
        phase: Phase,
    }
    impl Behavior for Book {
        fn interests(&self) -> Interests {
            if self.phase == Phase::On {
                Interests::RECIPES
            } else {
                Interests::NONE
            }
        }
        fn raw_packets(&self, _v: GameVersion) -> std::borrow::Cow<'static, [i32]> {
            std::borrow::Cow::Borrowed(&[cb::id::DECLARE_RECIPES])
        }
        fn tick(&mut self, ctx: &mut TickContext<'_>) {
            let declared = ctx.inventory().recipes().is_declared();
            match self.phase {
                Phase::Tapped => {
                    if ctx
                        .events()
                        .raw
                        .iter()
                        .any(|r| r.id == cb::id::DECLARE_RECIPES)
                    {
                        assert!(!declared, "a tapped declare_recipes reached the inventory");
                        self.phase = Phase::On;
                    }
                }
                Phase::On => {
                    if declared {
                        self.phase = Phase::Off;
                    }
                }
                Phase::Off => {
                    assert!(!declared, "switching RECIPES off kept the recipes");
                    ctx.disconnect("done");
                }
            }
        }
    }
    let (l, addr) = listen().await;
    let server = async {
        let mut c = accept(&l).await;
        c.login::<V1_16_5>("Tester", 128).await;
        spawn::<V1_16_5>(&mut c).await;
        c.until::<V1_16_5>("position_look").await;
        let recipes = raw(&cb::DeclareRecipes {
            recipes: Vec::new(),
        });
        // the server's recipes again and again (a join, `/reload`s) until the bot leaves
        let r = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                c.send(&recipes).await;
                if let Ok(None) = tokio::time::timeout(Duration::from_millis(100), c.recv()).await {
                    return;
                }
            }
        })
        .await;
        assert!(r.is_ok(), "the behaviour never finished");
    };
    let cl = client(addr, GameVersion::V1_16_5, "Tester");
    let mut b = Book {
        phase: Phase::Tapped,
    };
    let (end, ()) = tokio::join!(cl.run(&mut b), server);
    assert!(matches!(end, Ok(SessionEnd::Quit(_))), "{end:?}");
    assert!(b.phase == Phase::Off);
}
