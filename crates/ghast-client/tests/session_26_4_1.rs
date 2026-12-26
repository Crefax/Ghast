//! A 26.4.1 session (protocol 779), served by the 26.4 code, through the whole client against a
//! fake server that replays a captured vanilla 26.4 session (`ghast-protocol/tests/fixtures`):
//! what must carry 26.4.1's own identity (the number of the first handshake and of the one after
//! a followed transfer, the version of the known data packs, the version the behaviour sees) and
//! that the play state runs. Then an encrypted login, whose keys depend on the protocol number.

#![cfg(feature = "v26_4")]

use std::time::Duration;

use ghast_client::connect::TargetAddr;
use ghast_client::{Account, Behavior, Client, GameVersion, Idle, TickContext};
use ghast_protocol::v26_4::{configuration, handshaking, play};
use ghast_protocol::{FrameDecoder, FrameEncoder, Packet, RawPacket};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[path = "support/capture.rs"]
mod capture;

struct Conn {
    stream: TcpStream,
    dec: FrameDecoder,
    enc: FrameEncoder,
}

impl Conn {
    async fn accept(l: &TcpListener) -> Self {
        let (stream, _) = l.accept().await.unwrap();
        Self {
            stream,
            dec: FrameDecoder::new(),
            enc: FrameEncoder::new(),
        }
    }

    async fn recv(&mut self) -> RawPacket {
        loop {
            if let Some(p) = self.dec.next_packet().unwrap() {
                return p;
            }
            let mut buf = [0u8; 8192];
            let n = tokio::time::timeout(Duration::from_secs(5), self.stream.read(&mut buf))
                .await
                .expect("client went quiet")
                .unwrap();
            assert!(n > 0, "client closed");
            self.dec.push(&buf[..n]);
        }
    }

    /// The client's next packet of type `P`; others are passed over.
    async fn next<P: Packet>(&mut self) -> P {
        loop {
            let p = self.recv().await;
            if p.id == P::ID {
                return p.decode_as().unwrap();
            }
        }
    }

    async fn send(&mut self, p: &RawPacket) {
        self.enc.write_raw(p).unwrap();
        let out = self.enc.take();
        self.stream.write_all(&out).await.unwrap();
    }

    async fn send_typed(&mut self, p: &impl Packet) {
        self.send(&RawPacket::from_packet(p).unwrap()).await;
    }
}

impl capture::Wire for Conn {
    async fn recv_packet(&mut self) -> RawPacket {
        self.recv().await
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

/// Remembers the version its context names.
struct Seen(Option<GameVersion>);

impl Behavior for Seen {
    fn tick(&mut self, ctx: &mut TickContext<'_>) {
        self.0 = Some(ctx.version());
    }
}

/// Offers core packs of 26.4 and 26.4.1 and returns the versions the client says it knows.
async fn known_packs(c: &mut Conn) -> Vec<String> {
    use configuration::{clientbound as cb, serverbound as sb};
    let packs = ["26.4", "26.4.1"]
        .map(|v| cb::SelectKnownPacksPacks {
            namespace: "minecraft".into(),
            id: "core".into(),
            version: v.into(),
        })
        .to_vec();
    c.send_typed(&cb::SelectKnownPacks { packs }).await;
    let answer: sb::SelectKnownPacks = c.next().await;
    let versions = answer.packs.iter().map(|p| p.version.to_string());
    versions.collect()
}

#[tokio::test]
async fn a_26_4_1_session_and_the_transfer_it_follows() {
    let recs = capture::records(include_bytes!(
        "../../ghast-protocol/tests/fixtures/capture_26_4.bin.zz"
    ));
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = TargetAddr::from(l.local_addr().unwrap());
    let port = l.local_addr().unwrap().port();

    let server = async {
        let mut c = Conn::accept(&l).await;
        let shake: handshaking::serverbound::SetProtocol = c.next().await;
        assert_eq!((shake.protocol_version, shake.next_state), (779, 2));
        c.recv().await; // login start
        capture::login_778(&mut c, &recs).await;

        // The configuration as the 26.4 server sent it, with this test's own known packs.
        assert_eq!(known_packs(&mut c).await, ["26.4.1"]);
        let own = [
            configuration::clientbound::id::SELECT_KNOWN_PACKS,
            configuration::clientbound::id::FINISH_CONFIGURATION,
        ];
        for r in &recs {
            if r.state == 3 && r.dir == 0 && !own.contains(&r.raw.id) {
                c.send(&r.raw).await;
            }
        }
        c.send_typed(&configuration::clientbound::FinishConfiguration {})
            .await;
        let _: configuration::serverbound::FinishConfiguration = c.next().await;

        let skip = [
            play::clientbound::id::KICK_DISCONNECT,
            play::clientbound::id::START_CONFIGURATION,
            play::clientbound::id::TRANSFER,
            play::clientbound::id::KEEP_ALIVE,
        ];
        for r in &recs {
            if r.state == 4 && r.dir == 0 && !skip.contains(&r.raw.id) {
                c.send(&r.raw).await;
            }
        }
        let _: play::serverbound::PlayerLoaded = c.next().await;
        c.send_typed(&play::clientbound::KeepAlive { keep_alive_id: 9 })
            .await;
        let echo: play::serverbound::KeepAlive = c.next().await;
        assert_eq!(echo.keep_alive_id, 9);
        for _ in 0..3 {
            let _: play::serverbound::TickEnd = c.next().await;
        }

        c.send_typed(&play::clientbound::Transfer {
            host: "127.0.0.1".into(),
            port: i32::from(port),
            properties: Vec::new(),
        })
        .await;
        let mut target = Conn::accept(&l).await;
        let shake: handshaking::serverbound::SetProtocol = target.next().await;
        assert_eq!((shake.protocol_version, shake.next_state), (779, 3));
        // The target closes: the followed session ends with an error.
    };
    let client = Client::new(
        addr,
        GameVersion::V26_4_1,
        Account::offline("Tester").unwrap(),
    )
    .follow_transfers(true)
    .read_timeout(Duration::from_secs(10))
    .login_timeout(Duration::from_secs(10));
    let mut seen = Seen(None);
    let (end, ()) = tokio::join!(client.run(&mut seen), server);
    assert!(end.is_err(), "{end:?}");
    assert_eq!(seen.0, Some(GameVersion::V26_4_1));
}

/// The CFB8 IVs both sides derive from the client's signature (server → client, client →
/// server): `java.util.Random(Arrays.hashCode(signature))`, 16 + 16 bytes of `nextBytes`.
fn stream_ivs(signature: &[u8]) -> ([u8; 16], [u8; 16]) {
    const MULTIPLIER: u64 = 0x5_DEEC_E66D;
    const MASK: u64 = (1 << 48) - 1;
    let hash = signature.iter().fold(1i32, |h, &b| {
        h.wrapping_mul(31).wrapping_add(i32::from(b as i8))
    });
    let mut seed = (i64::from(hash) as u64 ^ MULTIPLIER) & MASK;
    let mut next = || {
        let mut iv = [0u8; 16];
        for word in iv.chunks_mut(4) {
            seed = seed.wrapping_mul(MULTIPLIER).wrapping_add(0xB) & MASK;
            word.copy_from_slice(&((seed >> 16) as u32).to_le_bytes());
        }
        iv
    };
    (next(), next())
}

/// A whole login with the key exchange (`should_authenticate` off: no account service): the
/// server derives the stream keys with the protocol number of `version`, so either side reads
/// the other's encrypted packets only if the client used the same number.
async fn encrypted_login(version: GameVersion, protocol: i32) {
    use ghast_auth::key_exchange::{ClientKeyPair, ServerKey, respond_with_key_pair};
    use ghast_protocol::login::ConnectionOptions;
    use ghast_protocol::v26_4::login::{clientbound as cb, serverbound as sb};
    const SALT: i64 = 0x0123_4567_89AB_CDEF;
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = TargetAddr::from(l.local_addr().unwrap());
    let server = async {
        let mut c = Conn::accept(&l).await;
        let shake: handshaking::serverbound::SetProtocol = c.next().await;
        assert_eq!(shake.protocol_version, protocol);
        let start: sb::LoginStart = c.next().await;
        let own = ClientKeyPair::from_secret_bytes([7; 32]);
        c.send_typed(&cb::Key {
            salt: SALT,
            server_id: "server".into(),
            server_key: own.public_key_der().to_vec().into(),
            should_authenticate: false,
        })
        .await;
        let key: sb::Key = c.next().await;
        // The agreement is symmetric and the stream keys depend on the shared secret, the salt,
        // the names and the protocol number: the client's function gives them from this side
        // too. Its signature (and so its IVs) names the public keys by role: not used.
        let agreed = ServerKey {
            salt: SALT,
            server_id: "server",
            server_key: &key.client_key,
            should_authenticate: false,
        };
        let keys = respond_with_key_pair(&agreed, &start.username, protocol, &own).unwrap();
        let (to_client, to_server) = stream_ivs(&key.signature);

        let options = ConnectionOptions::ENCRYPTION;
        c.send_typed(&cb::ApplyOptions { options }).await;
        let _: sb::OptionsApplied = c.next().await;
        c.enc
            .enable_encryption_with_iv(&keys.inbound().key, &to_client);
        c.dec
            .enable_encryption_with_iv(&keys.outbound().key, &to_server);
        c.send_typed(&cb::Success {
            uuid: ghast_auth::offline::offline_uuid("Tester"),
            username: "Tester".into(),
            properties: Vec::new(),
            session_id: ghast_auth::offline::offline_uuid("session"),
            options: ConnectionOptions::default(),
        })
        .await;
        // The first encrypted packets of the client, in order.
        assert_eq!(c.recv().await.id, sb::id::LOGIN_ACKNOWLEDGED);
        let brand: configuration::serverbound::CustomPayload = c.recv().await.decode_as().unwrap();
        assert_eq!(&*brand.channel, "minecraft:brand");
    };
    let client = Client::new(addr, version, Account::offline("Tester").unwrap())
        .read_timeout(Duration::from_secs(10))
        .login_timeout(Duration::from_secs(10));
    // The server leaves in the configuration state: the session ends with an error.
    let mut idle = Idle;
    let (end, ()) = tokio::join!(client.run(&mut idle), server);
    assert!(end.is_err(), "{version}: {end:?}");
}

#[tokio::test]
async fn an_encrypted_login_uses_the_versions_own_number() {
    encrypted_login(GameVersion::V26_4, 778).await;
    encrypted_login(GameVersion::V26_4_1, 779).await;
}
