//! Acceptance test for protocol 778 (26.4) using only `ghast-protocol` types (and
//! `ghast-auth`'s key exchange): status ping, the 26.4 login in offline or online mode, the
//! configuration state, then play — answering keep-alives, pings, teleports and chunk batches —
//! for a few seconds.
//!
//! The login follows the vanilla 26.4 client exactly (see `ghast_protocol::login`):
//! `setup_compression` only records the threshold; `apply_options` and `login_finished`
//! (`success`) switch the inbound direction first, are answered (`options_applied` /
//! `login_acknowledged`) in the old framing, and switch the outbound direction after the answer.
//! In online mode the server's `key` packet is answered with `ghast-auth`'s X25519 key exchange,
//! after posting the join digest to the session server at `GHAST_SESSION`
//! (`http://host:port`, plain HTTP: the lab's `fake-session-server.py`; the access token is
//! `fake:<profile id>`). The hello packet carries the offline UUID of `lab:<name>` as profile id
//! there (any id the stand-in accepts).
//!
//! The configuration starts like vanilla's: `minecraft:brand`, an empty `minecraft:mod_list`
//! and the client information. In play it sends the 26.3-style packets of `login_26_3` once
//! each (teleport confirm, `use_item_on` on `GHAST_SIGN_POS`, `punch`) and answers a death with
//! a respawn request.
//!
//! ```text
//! cargo run -p ghast-protocol --features v26_4 --example login_26_4 -- 127.0.0.1:25565 [name] [seconds] [capture.bin]
//! ```
//!
//! With a capture path, every packet of the login connection (both directions, after
//! decryption and decompression) is written to that file, zlib-compressed, for the decode tests
//! (`tests/capture_26_4.rs`); the record format is `login_26_3`'s.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use bytes::{BufMut, Bytes, BytesMut};
use ghast_auth::key_exchange::{ServerKey, respond_to_key_packet};
use ghast_protocol::codec::McWrite;
use ghast_protocol::login::ConnectionOptions;
use ghast_protocol::types::Uuid;
use ghast_protocol::v26_4::{configuration, handshaking, login, play, status};
use ghast_protocol::{FrameDecoder, FrameEncoder, Packet, PacketSet, RawPacket, chat};

const PROTOCOL: i32 = 778;

struct Conn {
    tcp: TcpStream,
    dec: FrameDecoder,
    enc: FrameEncoder,
    state: u8,
    capture: Option<BytesMut>,
}

impl Conn {
    fn connect(addr: &str) -> std::io::Result<Self> {
        let tcp = TcpStream::connect(addr)?;
        tcp.set_nodelay(true)?;
        tcp.set_read_timeout(Some(Duration::from_millis(50)))?;
        Ok(Conn {
            tcp,
            dec: FrameDecoder::new(),
            enc: FrameEncoder::new(),
            state: 0,
            capture: None,
        })
    }

    fn record(&mut self, dir: u8, raw: &RawPacket) {
        if let Some(c) = &mut self.capture {
            c.put_u8(self.state);
            c.put_u8(dir);
            c.put_varint(raw.id);
            c.put_varint(raw.body.len() as i32);
            c.put_slice(&raw.body);
        }
    }

    fn send<P: Packet>(&mut self, p: &P) {
        let raw = RawPacket::from_packet(p).expect("encode");
        self.record(1, &raw);
        self.enc.write_raw(&raw).expect("frame");
        let out = self.enc.take();
        self.tcp.write_all(&out).expect("write");
    }

    /// Next packet, or `None` on a read timeout.
    fn recv(&mut self) -> Option<RawPacket> {
        loop {
            if let Some(p) = self.dec.next_packet().expect("frame") {
                self.record(0, &p);
                return Some(p);
            }
            let mut buf = [0u8; 65536];
            match self.tcp.read(&mut buf) {
                Ok(0) => panic!("server closed the connection"),
                Ok(n) => self.dec.push(&buf[..n]),
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    return None;
                }
                Err(e) => panic!("read: {e}"),
            }
        }
    }
}

/// The login's pending crypto state (vanilla `ClientHandshakePacketListenerImpl`).
#[derive(Default)]
struct Pending {
    keys: Option<ghast_auth::key_exchange::KeyResponse>,
    threshold: i32,
}

impl Pending {
    /// Vanilla `applyConnectionOptions`: inbound first, then the answer in the old framing,
    /// then outbound.
    fn apply<P: Packet>(&mut self, c: &mut Conn, options: ConnectionOptions, answer: &P) {
        let enc = options.contains(ConnectionOptions::ENCRYPTION);
        let comp = options.contains(ConnectionOptions::COMPRESSION);
        if enc {
            let k = self
                .keys
                .as_ref()
                .expect("encryption before the key exchange");
            c.dec
                .enable_encryption_with_iv(&k.inbound().key, &k.inbound().iv);
        }
        if comp {
            c.dec.set_compression(self.threshold);
        }
        c.send(answer);
        if enc {
            let k = self.keys.take().expect("keys");
            c.enc
                .enable_encryption_with_iv(&k.outbound().key, &k.outbound().iv);
        }
        if comp {
            c.enc.set_compression(self.threshold);
        }
        println!(
            "login: applied{}{} (threshold {})",
            if enc { " encryption" } else { "" },
            if comp { " compression" } else { "" },
            self.threshold
        );
    }
}

fn status_ping(addr: &str, host: &str, port: u16) {
    let mut c = Conn::connect(addr).expect("connect");
    c.send(&handshaking::serverbound::SetProtocol {
        protocol_version: PROTOCOL,
        server_host: host.into(),
        server_port: port,
        next_state: 1,
    });
    c.state = 1;
    c.send(&status::serverbound::PingStart {});
    let t0 = Instant::now();
    loop {
        let Some(raw) = c.recv() else {
            assert!(t0.elapsed() < Duration::from_secs(5), "no status response");
            continue;
        };
        match status::clientbound::ClientboundStatusPacket::decode_raw(&raw).expect("decode") {
            status::clientbound::ClientboundStatusPacket::ServerInfo(i) => {
                println!("status: {}", i.response);
                c.send(&status::serverbound::Ping { time: 1234 });
            }
            status::clientbound::ClientboundStatusPacket::Ping(p) => {
                assert_eq!(p.time, 1234);
                println!("status ping ok ({:?})", t0.elapsed());
                return;
            }
        }
    }
}

/// Offline-style UUID (v3, MD5) of `s`, like vanilla's `UUIDUtil.createOfflinePlayerUUID`.
fn name_uuid(s: &str) -> Uuid {
    ghast_auth::offline::offline_uuid(s)
}

/// POSTs the session join to the lab's account stand-in (plain HTTP).
fn session_join(base: &str, profile: Uuid, digest: &str) {
    let hostport = base.trim_start_matches("http://").trim_end_matches('/');
    let id = profile.simple().to_string();
    let body = format!(
        "{{\"accessToken\":\"fake:{id}\",\"selectedProfile\":\"{id}\",\"serverId\":\"{digest}\"}}"
    );
    let mut s = TcpStream::connect(hostport).expect("session server");
    write!(
        s,
        "POST /session/minecraft/join HTTP/1.1\r\nHost: {hostport}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .expect("session write");
    let mut reply = String::new();
    let _ = s.read_to_string(&mut reply);
    let status = reply.lines().next().unwrap_or("");
    assert!(status.contains(" 204"), "session join failed: {status}");
    println!("session join ok (serverId {digest})");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let addr = args
        .first()
        .map_or("127.0.0.1:25565", String::as_str)
        .to_string();
    let name = args
        .get(1)
        .map_or("ghast_probe", String::as_str)
        .to_string();
    let seconds: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(5);
    let capture = args.get(3).cloned();
    let (host, port) = addr.rsplit_once(':').expect("host:port");
    let port: u16 = port.parse().expect("port");
    let session = std::env::var("GHAST_SESSION").ok();

    status_ping(&addr, host, port);

    let mut c = Conn::connect(&addr).expect("connect");
    if capture.is_some() {
        c.capture = Some(BytesMut::new());
    }
    // Recorded as "localhost": the fixture must not depend on the address used.
    c.send(&handshaking::serverbound::SetProtocol {
        protocol_version: PROTOCOL,
        server_host: "localhost".into(),
        server_port: port,
        next_state: 2,
    });
    c.state = 2;
    let profile = name_uuid(&format!("lab:{name}"));
    c.send(&login::serverbound::LoginStart {
        username: name.as_str().into(),
        player_uuid: profile,
    });

    let mut counts = std::collections::BTreeMap::<&'static str, usize>::new();
    let start = Instant::now();
    let mut play_since: Option<Instant> = None;
    let mut keepalives = 0;
    let mut pending = Pending::default();
    let sign_pos = std::env::var("GHAST_SIGN_POS")
        .ok()
        .and_then(|s| {
            let v: Vec<i32> = s.split(',').filter_map(|t| t.trim().parse().ok()).collect();
            (v.len() == 3).then(|| ghast_protocol::types::BlockPos::new(v[0], v[1], v[2]))
        })
        .unwrap_or(ghast_protocol::types::BlockPos::new(1, -60, 0));
    // The client's own position and rotation (what a teleport confirm echoes).
    let mut me = (0.0f64, 0.0f64, 0.0f64, 0.0f32, 0.0f32);
    let mut need_loaded = true;
    let mut sent_use = false;
    let mut sent_punch = false;
    let mut sequence = 0;
    loop {
        if let Some(t) = play_since {
            if !sent_use && t.elapsed() > Duration::from_secs(12) {
                sequence += 1;
                c.send(&play::serverbound::BlockPlace {
                    hand: play::serverbound::BlockPlaceHand::MAIN_HAND,
                    location: sign_pos,
                    direction: 1,
                    cursor_x: 0.5,
                    cursor_y: 0.5,
                    cursor_z: 0.5,
                    inside_block: false,
                    world_border_hit: false,
                    sequence,
                });
                sent_use = true;
            }
            if !sent_punch && t.elapsed() > Duration::from_secs(14) {
                c.send(&play::serverbound::Punch {});
                sent_punch = true;
            }
            if t.elapsed() > Duration::from_secs(seconds) {
                break;
            }
        }
        assert!(
            start.elapsed() < Duration::from_secs(seconds + 30),
            "did not reach play in time"
        );
        let Some(raw) = c.recv() else { continue };
        match c.state {
            2 => {
                use login::clientbound::ClientboundLoginPacket as L;
                let p = L::decode_raw(&raw).expect("login decode");
                *counts.entry(p.name()).or_default() += 1;
                match p {
                    L::Key(k) => {
                        println!(
                            "login: key (server id {:?}, {} key bytes, authenticate {})",
                            k.server_id,
                            k.server_key.len(),
                            k.should_authenticate
                        );
                        let server = ServerKey {
                            salt: k.salt,
                            server_id: &k.server_id,
                            server_key: &k.server_key,
                            should_authenticate: k.should_authenticate,
                        };
                        let r = respond_to_key_packet(&server, &name, PROTOCOL).expect("key");
                        if k.should_authenticate {
                            let base = session.as_deref().expect("online mode needs GHAST_SESSION");
                            session_join(base, profile, r.join_digest());
                        }
                        c.send(&login::serverbound::Key {
                            client_key: Bytes::copy_from_slice(r.client_key()),
                            signature: Bytes::copy_from_slice(r.signature()),
                        });
                        pending.keys = Some(r);
                    }
                    L::ApplyOptions(a) => {
                        pending.apply(&mut c, a.options, &login::serverbound::OptionsApplied {});
                    }
                    L::SetupCompression(t) => pending.threshold = t.threshold,
                    L::Success(s) => {
                        println!("login success: {} {}", s.username, s.uuid);
                        pending.apply(&mut c, s.options, &login::serverbound::LoginAcknowledged {});
                        c.state = 3;
                        use configuration::serverbound as sb;
                        let mut brand = BytesMut::new();
                        brand.put_string("vanilla").unwrap();
                        c.send(&sb::CustomPayload {
                            channel: "minecraft:brand".into(),
                            data: brand.freeze(),
                        });
                        // `ModListPayload.createClient()`: an empty map (VarInt 0).
                        c.send(&sb::CustomPayload {
                            channel: "minecraft:mod_list".into(),
                            data: Bytes::from_static(&[0]),
                        });
                        c.send(&sb::Settings {
                            locale: "en_us".into(),
                            view_distance: 2,
                            chat_flags: 0,
                            chat_colors: true,
                            skin_parts: 0x7f,
                            main_hand: 1,
                            enable_text_filtering: false,
                            enable_server_listing: true,
                            particle_status: sb::SettingsParticleStatus(0),
                        });
                    }
                    L::Disconnect(d) => panic!("login disconnect: {}", d.reason),
                    other => println!("login: {}", other.name()),
                }
            }
            3 => {
                use configuration::clientbound::ClientboundConfigurationPacket as C;
                use configuration::serverbound as sb;
                let p = C::decode_raw(&raw).expect("configuration decode");
                *counts.entry(p.name()).or_default() += 1;
                match p {
                    C::SelectKnownPacks(k) => {
                        let packs = k
                            .packs
                            .into_iter()
                            .map(|p| sb::SelectKnownPacksPacks {
                                namespace: p.namespace,
                                id: p.id,
                                version: p.version,
                            })
                            .collect();
                        c.send(&sb::SelectKnownPacks { packs });
                    }
                    C::KeepAlive(k) => c.send(&sb::KeepAlive {
                        keep_alive_id: k.keep_alive_id,
                    }),
                    C::Ping(p) => c.send(&sb::Pong { id: p.id }),
                    C::DeclareCommands(d) => {
                        println!("configuration: commands ({} nodes)", d.nodes.len())
                    }
                    C::FinishConfiguration(_) => {
                        c.send(&sb::FinishConfiguration {});
                        c.state = 4;
                        play_since = Some(Instant::now());
                        println!("configuration done");
                    }
                    C::Disconnect(d) => {
                        panic!(
                            "configuration disconnect: {}",
                            chat::nbt_to_plain_text(&d.reason)
                        )
                    }
                    _ => {}
                }
            }
            _ => {
                use play::clientbound::ClientboundPlayPacket as P;
                use play::serverbound as sb;
                let p = match P::decode_raw(&raw) {
                    Ok(p) => p,
                    Err(e) => panic!(
                        "play decode of {:#04x} ({:?}): {e}",
                        raw.id,
                        P::name_of(raw.id)
                    ),
                };
                *counts.entry(p.name()).or_default() += 1;
                match p {
                    P::KeepAlive(k) => {
                        keepalives += 1;
                        c.send(&sb::KeepAlive {
                            keep_alive_id: k.keep_alive_id,
                        });
                    }
                    P::Ping(p) => c.send(&sb::Pong { id: p.id }),
                    P::Position(pos) => {
                        // As 26.3: apply the teleport, echo the result in the confirm.
                        use play::clientbound::PositionUpdateRelatives as R;
                        let f = pos.flags;
                        let pick =
                            |rel: R, cur: f64, v: f64| if f.contains(rel) { cur + v } else { v };
                        me.0 = pick(R::X, me.0, pos.x);
                        me.1 = pick(R::Y, me.1, pos.y);
                        me.2 = pick(R::Z, me.2, pos.z);
                        me.3 = if f.contains(R::YAW) {
                            me.3 + pos.yaw
                        } else {
                            pos.yaw
                        };
                        let pitch = if f.contains(R::PITCH) {
                            me.4 + pos.pitch
                        } else {
                            pos.pitch
                        };
                        me.4 = (pitch % 360.0).clamp(-90.0, 90.0);
                        c.send(&sb::TeleportConfirm {
                            teleport_id: pos.teleport_id,
                            x: me.0,
                            y: me.1,
                            z: me.2,
                            yaw: me.3,
                            pitch: me.4,
                        });
                        if need_loaded {
                            c.send(&sb::PlayerLoaded {});
                            need_loaded = false;
                        }
                    }
                    P::Respawn(_) => need_loaded = true,
                    P::DeathCombatEvent(_) => c.send(&sb::ClientCommand {
                        action_id: sb::ClientCommandActionId::PERFORM_RESPAWN,
                    }),
                    P::OpenSignEntity(o) => {
                        println!("sign editor at {:?} side {}", o.location, o.side.0);
                        c.send(&sb::UpdateSign {
                            location: o.location,
                            text1: "ghast".into(),
                            text2: "26.4".into(),
                            text3: if o.side.0 == 1 { "front" } else { "back" }.into(),
                            text4: "".into(),
                            side: sb::UpdateSignSide::new(o.side.0),
                        });
                    }
                    P::ChunkBatchFinished(_) => c.send(&sb::ChunkBatchReceived {
                        chunks_per_tick: 20.0,
                    }),
                    P::StartConfiguration(_) => {
                        c.send(&sb::ConfigurationAcknowledged {});
                        c.state = 3;
                    }
                    P::Transfer(t) => println!(
                        "transfer to {}:{} ({} properties)",
                        t.host,
                        t.port,
                        t.properties.len()
                    ),
                    P::KickDisconnect(d) => {
                        panic!("kicked: {}", chat::nbt_to_plain_text(&d.reason))
                    }
                    P::SystemChat(m) => println!("chat: {}", chat::nbt_to_plain_text(&m.content)),
                    _ => {}
                }
            }
        }
    }
    println!("play for {seconds} s, {keepalives} keep-alives answered");
    for (k, v) in &counts {
        println!("  {k}: {v}");
    }
    if let (Some(path), Some(buf)) = (capture, c.capture.take()) {
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        z.write_all(&buf).unwrap();
        let data = z.finish().unwrap();
        std::fs::write(&path, &data).unwrap();
        println!(
            "capture: {} bytes raw, {} compressed -> {path}",
            buf.len(),
            data.len()
        );
    }
}
