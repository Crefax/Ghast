//! Decodes real bytes captured from a vanilla 26.4 server (protocol 778), recorded by
//! `examples/login_26_4.rs` (see there and `login_26_3.rs` for the record format):
//!
//! - `capture_26_4.bin.zz`: an offline login, the configuration state and 90 s of play on a
//!   flat world while the server console ran `tests/fixtures/capture_26_4_console.sh`: items
//!   with the data components whose layout changed in 26.4, the new 26.4 items, blocks and
//!   entities, particles with the new options, an explosion next to the player (its knockback
//!   arrives as `add_entity_motion`), entities that walk or ride rails, a death with respawn and
//!   a `transfer` at the end;
//! - `capture_26_4_online.bin.zz`: an online-mode login against the lab's account stand-in
//!   (`lab/fake-session-server.py`): the X25519 `key` exchange, `apply_options` /
//!   `options_applied`, then a few seconds of play over the encrypted connection (recorded
//!   after decryption). The vanilla server accepted the client's signature and its session
//!   join digest, or the login would have failed.
//!
//! Every packet must decode strictly (no trailing bytes) with the generated types and
//! re-encode to the identical bytes; chunk sections must parse completely.
//!
//! [`Delta`] lists what changed from 777 to 778 (`codegen/protocol/delta/778.json`) and what
//! real bytes must show of it.

#![cfg(feature = "v26_4")]

use std::collections::BTreeMap;
use std::io::Read;

use bytes::Bytes;
use ghast_protocol::codec::Reader;
use ghast_protocol::login::ConnectionOptions;
use ghast_protocol::types::chunk::Palette;
use ghast_protocol::types::chunk::v778::{BiomeContainer, Sections};
use ghast_protocol::v26_4::{configuration, handshaking, login, play, status};
use ghast_protocol::{PacketSet, RawPacket};

const FIXTURE: &[u8] = include_bytes!("fixtures/capture_26_4.bin.zz");
const ONLINE: &[u8] = include_bytes!("fixtures/capture_26_4_online.bin.zz");

struct Record {
    state: u8,
    dir: u8,
    raw: RawPacket,
}

fn records(fixture: &[u8]) -> Vec<Record> {
    let mut data = Vec::new();
    flate2::read::ZlibDecoder::new(fixture)
        .read_to_end(&mut data)
        .unwrap();
    let data = Bytes::from(data);
    let mut r = Reader::new(&data);
    let mut out = Vec::new();
    while r.remaining() > 0 {
        let state = r.read_u8().unwrap();
        let dir = r.read_u8().unwrap();
        let id = r.read_varint().unwrap();
        let len = r.read_varint().unwrap() as usize;
        let body = r.read_bytes(len).unwrap();
        out.push(Record {
            state,
            dir,
            raw: RawPacket::new(id, body),
        });
    }
    out
}

/// Strict decode, then re-encode and compare bytes; returns the packet name.
fn check<S: PacketSet + std::fmt::Debug>(raw: &RawPacket) -> (&'static str, S) {
    let p = S::decode_raw(raw).unwrap_or_else(|e| {
        panic!(
            "{:?} {:#04x} ({:?}): {e}\n{:02x?}",
            S::STATE,
            raw.id,
            S::name_of(raw.id),
            &raw.body[..raw.body.len().min(128)]
        )
    });
    let mut w = bytes::BytesMut::new();
    p.encode_body(&mut w).unwrap();
    assert_eq!(
        &w[..],
        &raw.body[..],
        "re-encoding {} changed the bytes",
        p.name()
    );
    (p.name(), p)
}

type Counts = BTreeMap<(u8, u8, &'static str), usize>;

/// Decodes every record of a fixture, feeding the delta checks; returns the packet counts.
fn decode_all(fixture: &[u8], delta: &mut Delta) -> Counts {
    let recs = records(fixture);
    assert!(recs.len() > 50, "fixture too small: {}", recs.len());
    let mut counts = Counts::new();
    let mut chunks = 0;
    let mut sections = 0;
    for rec in &recs {
        let name = match (rec.state, rec.dir) {
            (0, 1) => check::<handshaking::serverbound::ServerboundHandshakingPacket>(&rec.raw).0,
            (1, 0) => check::<status::clientbound::ClientboundStatusPacket>(&rec.raw).0,
            (1, 1) => check::<status::serverbound::ServerboundStatusPacket>(&rec.raw).0,
            (2, 0) => {
                let (n, p) = check::<login::clientbound::ClientboundLoginPacket>(&rec.raw);
                delta.see_login(&p);
                n
            }
            (2, 1) => {
                let (n, p) = check::<login::serverbound::ServerboundLoginPacket>(&rec.raw);
                delta.see_login_serverbound(&p);
                n
            }
            (3, 0) => {
                let (n, p) =
                    check::<configuration::clientbound::ClientboundConfigurationPacket>(&rec.raw);
                delta.see_configuration(&p);
                n
            }
            (3, 1) => {
                let (n, p) =
                    check::<configuration::serverbound::ServerboundConfigurationPacket>(&rec.raw);
                delta.see_configuration_serverbound(&p);
                n
            }
            (4, 0) => {
                let (n, p) = check::<play::clientbound::ClientboundPlayPacket>(&rec.raw);
                delta.see(&p);
                if let play::clientbound::ClientboundPlayPacket::MapChunk(c) = &p {
                    chunks += 1;
                    let mut nonempty = 0;
                    for s in Sections::new(&c.chunk_data) {
                        let s = s.unwrap_or_else(|e| panic!("chunk {} {}: {e}", c.x, c.z));
                        sections += 1;
                        if s.block_count > 0 {
                            nonempty += 1;
                            assert!(!matches!(s.blocks.palette, Palette::Single(0)));
                        }
                        for i in [0, 4095] {
                            assert!(s.blocks.get(i).is_some());
                            assert!(s.biomes.get(i).is_some());
                        }
                        delta.biomes(&s.biomes);
                    }
                    assert!(nonempty >= 1, "flat chunk without blocks");
                }
                // `fillbiome` sends the changed sections' biomes: one container per section,
                // and nothing after the last one.
                if let play::clientbound::ClientboundPlayPacket::ChunkBiomes(b) = &p {
                    for c in &b.biomes {
                        let mut r = Reader::new(&c.data);
                        let mut n = 0;
                        while r.remaining() > 0 {
                            let bc = BiomeContainer::read(&mut r).unwrap();
                            delta.biomes(&bc);
                            n += 1;
                        }
                        assert!(n >= 16, "{n} biome sections");
                        delta.chunk_biomes = true;
                    }
                }
                n
            }
            (4, 1) => check::<play::serverbound::ServerboundPlayPacket>(&rec.raw).0,
            other => panic!("bad record {other:?}"),
        };
        *counts.entry((rec.state, rec.dir, name)).or_default() += 1;
    }
    assert!(
        chunks > 0 && sections >= chunks * 16,
        "{chunks} chunks, {sections} sections"
    );
    counts
}

fn has(counts: &Counts, s: u8, d: u8, n: &str) -> bool {
    counts.keys().any(|k| k.0 == s && k.1 == d && k.2 == n)
}

#[test]
fn every_captured_packet_decodes_and_reencodes() {
    let mut delta = Delta::default();
    let counts = decode_all(FIXTURE, &mut delta);
    for ((s, d, n), c) in &counts {
        eprintln!("{s} {d} {n}: {c}");
    }
    for (s, d, n) in [
        (2, 0, "setup_compression"),
        (2, 0, "success"),
        (2, 1, "login_acknowledged"),
        (3, 0, "select_known_packs"),
        (3, 0, "registry_data"),
        (3, 0, "tags"),
        (3, 0, "finish_configuration"),
        (4, 0, "login"),
        (4, 0, "position"),
        (4, 0, "chunk_batch_finished"),
        (4, 1, "teleport_confirm"),
        (4, 0, "set_slot"),
        (4, 0, "block_change"),
        (4, 0, "teams"),
        (4, 0, "boss_bar"),
        (4, 0, "keep_alive"),
        (4, 1, "keep_alive"),
        (4, 1, "punch"),
        (4, 1, "update_sign"),
    ] {
        assert!(has(&counts, s, d, n), "fixture has no {n}");
    }
    // Offline: no key exchange, compression switched on by `login_finished`.
    assert!(!has(&counts, 2, 0, "key") && !has(&counts, 2, 0, "apply_options"));
    delta.assert_offline_complete();
    // Coverage of the packet sets.
    type Set = (u8, u8, &'static [i32], fn(i32) -> Option<&'static str>);
    let sets: [Set; 4] = [
        (
            2,
            0,
            login::clientbound::ClientboundLoginPacket::IDS,
            login::clientbound::ClientboundLoginPacket::name_of,
        ),
        (
            3,
            0,
            configuration::clientbound::ClientboundConfigurationPacket::IDS,
            configuration::clientbound::ClientboundConfigurationPacket::name_of,
        ),
        (
            4,
            0,
            play::clientbound::ClientboundPlayPacket::IDS,
            play::clientbound::ClientboundPlayPacket::name_of,
        ),
        (
            4,
            1,
            play::serverbound::ServerboundPlayPacket::IDS,
            play::serverbound::ServerboundPlayPacket::name_of,
        ),
    ];
    let (mut seen, mut total) = (0, 0);
    for (st, d, ids, name_of) in sets {
        let missing: Vec<&str> = ids
            .iter()
            .filter_map(|&i| name_of(i))
            .filter(|n| !has(&counts, st, d, n))
            .collect();
        total += ids.len();
        seen += ids.len() - missing.len();
        eprintln!("never in real bytes ({st} {d}): {}", missing.join(" "));
    }
    eprintln!("packet types in real bytes: {seen} of {total}");
}

#[test]
fn online_login_key_exchange() {
    let mut delta = Delta::default();
    let counts = decode_all(ONLINE, &mut delta);
    // The order of the login on the wire (vanilla `ServerLoginPacketListenerImpl`).
    let login: Vec<(u8, &str)> = records(ONLINE)
        .iter()
        .filter(|r| r.state == 2)
        .map(|r| {
            let n = if r.dir == 0 {
                login::clientbound::ClientboundLoginPacket::name_of(r.raw.id)
            } else {
                login::serverbound::ServerboundLoginPacket::name_of(r.raw.id)
            };
            (r.dir, n.unwrap())
        })
        .collect();
    assert_eq!(
        login,
        [
            (1, "login_start"),
            (0, "key"),
            (1, "key"),
            (0, "apply_options"),
            (1, "options_applied"),
            (0, "setup_compression"),
            (0, "success"),
            (1, "login_acknowledged"),
        ]
    );
    assert!(has(&counts, 4, 0, "login") && has(&counts, 4, 1, "teleport_confirm"));
    assert!(
        delta.key_from_server && delta.key_answer && delta.apply_encryption,
        "{delta:?}"
    );
    assert!(delta.success_compression, "{delta:?}");
}

/// What the captures show of the 777 -> 778 changes. Each flag is one item of the delta that
/// real bytes exercised; `NOT_IN_CAPTURE` names the items they do not.
#[derive(Default, Debug)]
struct Delta {
    /// Login: `setup_compression` announces the threshold, `success` switches it on.
    setup_compression: bool,
    success_compression: bool,
    /// Login, online fixture only: the server's X25519 key (X.509, 44 bytes), the client's
    /// answer (44 + 32 bytes) and `apply_options` with the encryption flag.
    key_from_server: bool,
    key_answer: bool,
    apply_encryption: bool,
    /// The commands packet (a common packet now): argument nodes with the new serialisation
    /// (bounds, entity flags, a registry name, vec3 centre flag) and custom suggestions as
    /// registry ids.
    commands: bool,
    commands_bounds: bool,
    commands_entity: bool,
    commands_registry: bool,
    commands_vec3: bool,
    commands_suggestion: bool,
    /// The client's `minecraft:mod_list` custom payload (empty map).
    mod_list: bool,
    /// Play: the new `add_entity_motion` (explosion knockback on the player).
    add_entity_motion: bool,
    /// Explosion with optional particle and sound, without `playSound` / player knockback.
    explosion: bool,
    /// Entity position sync with a head yaw, and stepped paths with `start_immediately` both
    /// ways; relative moves with a linear and a stepped path.
    sync_head_yaw: bool,
    sync_stepped_start_immediately: bool,
    sync_stepped_later: bool,
    move_linear: bool,
    move_stepped: bool,
    /// Particles with the new options.
    particle_current_down: bool,
    particle_bubble_column_up: bool,
    particle_freezing: bool,
    /// `transfer` with its (empty, as `/transfer` sends it) property map.
    transfer: bool,
    /// Item components whose layout changed, and the new one.
    tooltip_split_lines: bool,
    equippable_no_sound: bool,
    equippable_sound: bool,
    consumable_no_sound: bool,
    consumable_sound: bool,
    dispense_behavior: bool,
    /// One biome per block (16³ containers): a `chunks_biomes` after `fillbiome`, and a
    /// section whose biomes change inside a 4³ cell (impossible with the old 4³ layout).
    chunk_biomes: bool,
    biomes_per_block: bool,
}

/// Delta items the captures do not exercise (checked by the round-trip tests and the per-op
/// evidence in `delta/778.json` only).
#[allow(dead_code)]
const NOT_IN_CAPTURE: &[&str] = &[
    "debug path info `stuck_countdown` and the renamed path node types (debug packets)",
    "commands in the configuration state (vanilla sends them in play only)",
    "commands: pattern / loot / context / slot_source arguments (no vanilla command uses them)",
    "transfer with properties (vanilla's /transfer sends none)",
];

impl Delta {
    fn see_login(&mut self, p: &login::clientbound::ClientboundLoginPacket) {
        use login::clientbound::ClientboundLoginPacket as L;
        match p {
            L::SetupCompression(s) => self.setup_compression |= s.threshold == 256,
            L::Success(s) => {
                self.success_compression |= s.options.contains(ConnectionOptions::COMPRESSION)
                    && !s.options.contains(ConnectionOptions::ENCRYPTION);
            }
            L::Key(k) => {
                self.key_from_server |= k.server_key.len() == 44
                    && k.server_key
                        .starts_with(&[0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x6e])
                    && k.server_id.as_ref() as &str == "server"
                    && k.should_authenticate;
            }
            L::ApplyOptions(a) => {
                self.apply_encryption |= a.options == ConnectionOptions::ENCRYPTION;
            }
            _ => {}
        }
    }

    fn see_login_serverbound(&mut self, p: &login::serverbound::ServerboundLoginPacket) {
        if let login::serverbound::ServerboundLoginPacket::Key(k) = p {
            self.key_answer |= k.client_key.len() == 44 && k.signature.len() == 32;
        }
    }

    fn see_configuration(
        &mut self,
        p: &configuration::clientbound::ClientboundConfigurationPacket,
    ) {
        use configuration::clientbound::ClientboundConfigurationPacket as C;
        // Registered in configuration since 26.4, but a vanilla server sends the commands in
        // play only (`Commands.sendCommands`); a modded or proxy server may send them here.
        if let C::DeclareCommands(d) = p {
            self.commands(&d.nodes, d.root_index);
        }
    }

    fn commands(&mut self, nodes: &[ghast_protocol::defs::p778::types::CommandNode], root: i32) {
        use ghast_protocol::defs::p778::types::{
            CommandNodeExtraNodeData as X, CommandNodeExtraNodeDataCase2Properties as Pr,
        };
        self.commands = true;
        assert!((root as usize) < nodes.len());
        for n in nodes {
            let X::Case2(a) = &n.extra_node_data else {
                continue;
            };
            let name = a.parser.name().unwrap_or("?");
            match &a.properties {
                Pr::Integer(b) => {
                    // `/transfer <hostname> <port>`: 1..=65535.
                    self.commands_bounds |= b.min == Some(1) && b.max == Some(65535);
                }
                Pr::Entity(e) => {
                    self.commands_entity |= e.players_only == 1 || e.single_result == 1
                }
                Pr::Resource(r) => {
                    assert!(!r.registry.is_empty(), "{name}");
                    self.commands_registry = true;
                }
                Pr::ResourceOrTag(r) => {
                    assert!(!r.registry.is_empty(), "{name}");
                    self.commands_registry = true;
                }
                Pr::Vec3(_) => self.commands_vec3 = true,
                _ => {}
            }
            if let Some(s) = &a.suggestion_type {
                assert!(s.r#type.name().is_some(), "{s:?}");
                self.commands_suggestion = true;
            }
        }
    }

    fn see_configuration_serverbound(
        &mut self,
        p: &configuration::serverbound::ServerboundConfigurationPacket,
    ) {
        if let configuration::serverbound::ServerboundConfigurationPacket::CustomPayload(c) = p {
            self.mod_list |=
                c.channel.as_ref() as &str == "minecraft:mod_list" && c.data[..] == [0];
        }
    }

    fn biomes(&mut self, b: &BiomeContainer) {
        if matches!(b.palette, Palette::Single(_)) {
            return;
        }
        // Two neighbouring blocks of one 4x4x4 cell with different biomes.
        self.biomes_per_block |= (0..4096).any(|i| i % 4 != 3 && b.get(i) != b.get(i + 1));
    }

    fn slot(&mut self, s: &ghast_protocol::defs::p778::types::Slot) {
        use ghast_protocol::defs::p778::types::SlotComponentData as D;
        let Some(b) = &s.body else { return };
        for c in &b.components {
            match &c.data {
                D::TooltipDisplay(t) => self.tooltip_split_lines |= !t.split_lines,
                D::Equippable(e) => match &e.sound {
                    None => self.equippable_no_sound = true,
                    Some(_) => self.equippable_sound |= e.shearing_sound.is_some(),
                },
                D::Consumable(c) => match &c.sound {
                    None => self.consumable_no_sound = true,
                    Some(_) => self.consumable_sound = true,
                },
                D::DispenseBehavior(_) => self.dispense_behavior = true,
                _ => {}
            }
        }
    }

    fn see(&mut self, p: &play::clientbound::ClientboundPlayPacket) {
        use ghast_protocol::defs::p778::types::{ParticleData as PD, ParticleType as PT};
        use ghast_protocol::types::MovePath;
        use play::clientbound::ClientboundPlayPacket as P;
        match p {
            P::AddEntityMotion(m) => {
                // The TNT went off 2 blocks from the player: a real push.
                let v = m.impulse.to_vec3();
                assert!(v.iter().map(|c| c.abs()).sum::<f64>() > 0.01, "{m:?}");
                self.add_entity_motion = true;
            }
            P::Explosion(e) => {
                assert!(
                    (e.center.x - 2.5).abs() < 1.5 && (e.center.z - 2.5).abs() < 1.5,
                    "{e:?}"
                );
                self.explosion |= e.explosion_particle.is_some() && e.sound.is_some();
            }
            P::SyncEntityPosition(s) => {
                use play::clientbound::SyncEntityPositionPathData as D;
                // Field order check beyond the length: positions near the floor, pitch in
                // range, a full-precision head yaw (a mob's equals its body yaw here).
                assert!((-90.0..=90.0).contains(&s.pitch), "{s:?}");
                assert!((-720.0..=720.0).contains(&s.head_yaw), "{s:?}");
                self.sync_head_yaw |= s.head_yaw.fract() != 0.0 && s.head_yaw == s.yaw;
                match &s.path.data {
                    D::Linear(p) => assert!((-70.0..-50.0).contains(&p.y), "{s:?}"),
                    D::Stepped(st) => {
                        for p in &st.steps {
                            assert!((-70.0..-50.0).contains(&p.position.y), "{s:?}");
                            assert!(p.tick_offset >= 0, "{s:?}");
                        }
                        if st.start_immediately {
                            self.sync_stepped_start_immediately = true;
                        } else {
                            self.sync_stepped_later = true;
                        }
                    }
                    _ => {}
                }
            }
            P::RelEntityMove(m) => match &m.delta.path {
                MovePath::Linear(_) => self.move_linear = true,
                MovePath::Stepped(s) => {
                    assert!(s.iter().all(|st| st.ticks >= 0), "{m:?}");
                    self.move_stepped |= !s.is_empty();
                }
            },
            P::EntityMoveLook(m) => {
                if let MovePath::Stepped(s) = &m.delta.path {
                    assert!(s.iter().all(|st| st.ticks >= 0), "{m:?}");
                    self.move_stepped = true;
                }
            }
            P::DeclareCommands(d) => self.commands(&d.nodes, d.root_index),
            P::WorldParticles(w) => {
                assert!(
                    (-60.0..-57.0).contains(&w.y) && (0..=50).contains(&w.amount),
                    "{w:?}"
                );
                match &w.particle.data {
                    PD::CurrentDown(c) => self.particle_current_down |= c.radius == 0.75,
                    PD::BubbleColumnUp(b) => self.particle_bubble_column_up |= b.pop_chance == 0.25,
                    _ => {}
                }
                self.particle_freezing |= w.particle.r#type == PT::FREEZING;
            }
            P::Transfer(t) => {
                self.transfer |= t.host.as_ref() as &str == "localhost"
                    && t.port == 25640
                    && t.properties.is_empty();
            }
            P::SetSlot(s) => self.slot(&s.item),
            P::WindowItems(w) => {
                for s in &w.items {
                    self.slot(s);
                }
            }
            _ => {}
        }
    }

    fn assert_offline_complete(&self) {
        let flags = format!("{self:?}");
        let online_only = ["key_from_server", "key_answer", "apply_encryption"];
        let off: Vec<&str> = flags
            .split(", ")
            .filter(|f| f.ends_with(": false"))
            .filter(|f| !online_only.iter().any(|o| f.contains(o)))
            .collect();
        assert!(off.is_empty(), "delta items not seen: {off:?}");
    }
}
