//! `Viewer::with_download_proxy`: skins and the client jar are fetched through the SOCKS5 proxy,
//! host names and all, and its credentials show up nowhere. The proxy here is a fake that answers
//! by itself: nothing reaches the network, also when the test fails (it hands out no address).
#![cfg(feature = "download")]

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use base64::Engine as _;
use bytes::Bytes;
use ghast_client::connect::Socks5Proxy;
use ghast_client::{GameVersion, Health, Pose, RawInbound};
use ghast_entity::Entities;
use ghast_inventory::Stack;
use ghast_protocol::BlockPos;
use ghast_protocol::nbt::{Compound, List, NamedTag, RawNbt, Tag};
use ghast_viewer::protocol::{TileKind, decode_column, messages, s};
use ghast_viewer::stream::Out;
use ghast_viewer::{BotView, Viewer, ViewerConfig};
use ghast_world::{BlockEntity, Column};

const USER: &str = "bot-user";
const PASS: &str = "s3cret:p@ss/word";

/// Everything logged, at every level (ureq's own messages too).
struct Log(Mutex<String>);

impl log::Log for Log {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }
    fn log(&self, r: &log::Record<'_>) {
        let line = format!("{} {}\n", r.target(), r.args());
        self.0.lock().unwrap().push_str(&line);
    }
    fn flush(&self) {}
}

fn log() -> &'static Log {
    static LOG: Log = Log(Mutex::new(String::new()));
    if log::set_logger(&LOG).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
    &LOG
}

/// Neither the password nor the user name, plain or percent-encoded.
fn assert_no_credentials(text: &str) {
    for secret in ["s3cret", "p@ss", "p%40ss", USER, "bot%2Duser"] {
        assert!(!text.contains(secret), "{secret:?} in: {text}");
    }
}

/// What the proxy does with a connection.
#[derive(Clone)]
enum Answer {
    /// Refuses the credentials.
    NotYou,
    /// Refuses to connect.
    Refused,
    /// Plays the web server itself, with this body.
    Page(Vec<u8>),
}

/// A SOCKS5 proxy on loopback; tells the host name and port of every CONNECT.
fn proxy(answer: Answer) -> (Socks5Proxy, mpsc::Receiver<(String, u16)>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for s in listener.incoming() {
            let _ = serve(s.unwrap(), &answer, &tx);
        }
    });
    let url = format!("socks5h://{USER}:s3cret%3Ap%40ss%2Fword@{addr}");
    (url.parse().unwrap(), rx)
}

fn serve(
    mut s: TcpStream,
    answer: &Answer,
    asked: &mpsc::Sender<(String, u16)>,
) -> std::io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    let take = |s: &mut TcpStream, n: usize| -> std::io::Result<Vec<u8>> {
        let mut b = vec![0; n];
        s.read_exact(&mut b)?;
        Ok(b)
    };
    let methods = take(&mut s, 2)?[1];
    assert!(
        take(&mut s, methods.into())?.contains(&2),
        "user + password"
    );
    s.write_all(&[5, 2])?;
    let n = take(&mut s, 2)?[1];
    let user = take(&mut s, n.into())?;
    let n = take(&mut s, 1)?[0];
    let pass = take(&mut s, n.into())?;
    assert_eq!((&user[..], &pass[..]), (USER.as_bytes(), PASS.as_bytes()));
    if matches!(answer, Answer::NotYou) {
        return s.write_all(&[1, 1]);
    }
    s.write_all(&[1, 0])?;
    let head = take(&mut s, 5)?;
    // a name, not an address looked up here
    assert_eq!(head[..4], [5, 1, 0, 3], "CONNECT to a domain name");
    let host = String::from_utf8(take(&mut s, head[4].into())?).unwrap();
    let port = take(&mut s, 2)?;
    asked
        .send((host, u16::from_be_bytes([port[0], port[1]])))
        .unwrap();
    let Answer::Page(body) = answer else {
        return s.write_all(&[5, 2, 0, 1, 0, 0, 0, 0, 0, 0]);
    };
    s.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])?;
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        request.extend(take(&mut s, 1)?);
    }
    let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len());
    s.write_all(head.as_bytes())?;
    s.write_all(body)
}

/// A 1.16.5 bot next to a player head.
struct Bot {
    column: Column,
    head: BlockEntity,
}

const HEAD: (i32, i32, i32) = (3, 64, 5);

impl Bot {
    fn new(skin: &str) -> Bot {
        let head = (0..ghast_data::v1_16_5::STATE_COUNT)
            .filter_map(|i| ghast_data::v1_16_5::BlockState::from_id(i as u16))
            .find(|s| s.block().name() == "player_head")
            .unwrap();
        let mut column = Column::empty();
        column.set_raw(HEAD.0, HEAD.1, HEAD.2, head.id());
        let json = format!(r#"{{"textures":{{"SKIN":{{"url":"{skin}"}}}}}}"#);
        let value = base64::engine::general_purpose::STANDARD.encode(json);
        let map = |k: &str, t: Tag| Tag::Compound(Compound(vec![(k.to_string(), t)]));
        let textures = Tag::List(List {
            elem_type: 10,
            items: vec![map("Value", Tag::String(value))],
        });
        let root = NamedTag {
            name: String::new(),
            tag: map("SkullOwner", map("Properties", map("textures", textures))),
        };
        let nbt = RawNbt::from_named(&root).unwrap().as_bytes().clone();
        Bot {
            column,
            head: BlockEntity::Nbt { action: 4, nbt },
        }
    }
}

impl BotView for Bot {
    fn tick(&self) -> u64 {
        1
    }
    fn version(&self) -> GameVersion {
        GameVersion::V1_16_5
    }
    fn pose(&self) -> Pose {
        Pose::default()
    }
    fn entity_id(&self) -> i32 {
        1
    }
    fn health(&self) -> Health {
        Health::default()
    }
    fn held_slot(&self) -> u8 {
        0
    }
    fn hotbar(&self, _k: usize) -> Option<&Stack> {
        None
    }
    fn armor(&self, _a: usize) -> Option<&Stack> {
        None
    }
    fn mining(&self) -> Option<(BlockPos, f32)> {
        None
    }
    fn broken(&self) -> u64 {
        0
    }
    fn using_item(&self) -> bool {
        false
    }
    fn dimension(&self) -> &str {
        "minecraft:overworld"
    }
    fn is_column_loaded(&self, cx: i32, cz: i32) -> bool {
        (cx, cz) == (0, 0)
    }
    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        Some(self.column(x >> 4, z >> 4)?.raw(x, y, z).into())
    }
    fn column(&self, cx: i32, cz: i32) -> Option<&Column> {
        self.is_column_loaded(cx, cz).then_some(&self.column)
    }
    fn block_entity_at(&self, x: i32, y: i32, z: i32) -> Option<&BlockEntity> {
        ((x, y, z) == HEAD).then_some(&self.head)
    }
    fn entities(&self) -> Option<&Entities> {
        None
    }
    fn block_updates(&self) -> &[(BlockPos, u32)] {
        &[]
    }
    fn raw(&self) -> &[RawInbound] {
        &[]
    }
    fn joined(&self) -> bool {
        false
    }
    fn respawned(&self) -> bool {
        false
    }
}

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<Bytes>>>);

impl Out for Capture {
    fn send(&mut self, frame: Bytes) -> bool {
        self.0.lock().unwrap().push(frame);
        true
    }
    fn buffered(&self) -> usize {
        0
    }
    fn is_open(&self) -> bool {
        true
    }
    fn terminate(&mut self) {}
}

impl Capture {
    /// The skin path of the head in the column sent last.
    fn skin(&self) -> Option<String> {
        let frames = self.0.lock().unwrap();
        let all = frames.iter().flat_map(|f| messages(f)).map(Result::unwrap);
        let chunk = all.filter(|m| m.ty == s::CHUNK).last()?;
        let mut raw = Vec::new();
        flate2::read::DeflateDecoder::new(&chunk.body[9..])
            .read_to_end(&mut raw)
            .unwrap();
        let col = decode_column(&raw).unwrap();
        col.tiles.into_iter().find_map(|t| match t.kind {
            TileKind::Skull { skin, .. } => Some(skin),
            _ => None,
        })
    }
}

/// Runs a watched bot next to a head with this skin until `done` (at most 10 s).
fn watch(proxy: Socks5Proxy, skin: &str, mut done: impl FnMut(&Capture) -> bool) -> Capture {
    let cfg = ViewerConfig::new("Bot").view_distance(1);
    let viewer = Viewer::with_download_proxy(cfg, proxy);
    let (bot, page) = (Bot::new(skin), Capture::default());
    viewer
        .hub()
        .add(Box::new(page.clone()), "fp", 1 << 20, true);
    for _ in 0..1000 {
        viewer.hub().tick(&bot);
        if done(&page) {
            return page;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("not done; log:\n{}", log().0.lock().unwrap());
}

/// The start of a 64×64 PNG: what the viewer looks at.
fn skin_png() -> Vec<u8> {
    let mut b = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13];
    b.extend(b"IHDR");
    b.extend([0, 0, 0, 64, 0, 0, 0, 64, 8, 6, 0, 0, 0, 0, 0, 0, 0]);
    b
}

#[test]
fn skins_come_through_the_proxy() {
    let log = log();
    let (proxy, asked) = proxy(Answer::Page(skin_png()));
    let page = watch(
        proxy,
        "http://textures.minecraft.net/texture/through-the-proxy",
        |p| p.skin().is_some_and(|s| !s.is_empty()),
    );
    assert!(page.skin().unwrap().starts_with("skins/"));
    let host = "textures.minecraft.net".to_string();
    assert_eq!(asked.try_iter().collect::<Vec<_>>(), [(host, 80)]);
    assert_no_credentials(&log.0.lock().unwrap());
}

/// A proxy that does not let the viewer through: no skin, and the reason without credentials.
#[test]
fn a_refused_skin_names_no_credentials() {
    let log = log();
    let url = "http://textures.minecraft.net/texture/refused";
    let failed = |_: &Capture| {
        let l = log.0.lock().unwrap();
        l.lines().any(|l| l.contains(&format!("skin {url}: ")))
    };
    let page = watch(proxy(Answer::NotYou).0, url, failed);
    assert_eq!(page.skin().as_deref(), Some(""));
    assert_no_credentials(&log.0.lock().unwrap());
}

#[tokio::test]
async fn the_client_jar_comes_through_the_proxy() {
    let log = log();
    let dir = std::env::temp_dir().join(format!("ghast-viewer-proxy-{}", std::process::id()));
    for (answer, connects) in [(Answer::Refused, 1), (Answer::NotYou, 0)] {
        let (proxy, asked) = proxy(answer);
        let cfg = ViewerConfig::new("Bot").cache_dir(&dir);
        let viewer = Viewer::with_download_proxy(cfg, proxy);
        let addr = viewer.start().await.expect("starts without a jar");
        assert_eq!(asked.try_iter().count(), 0, "nobody asked for its files");
        // a page asks for the files of a version
        let ask = move || {
            let mut s = TcpStream::connect(addr).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
            write!(
                s,
                "GET /v2/1.8.9.json HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            let mut answer = String::new();
            s.read_to_string(&mut answer).unwrap();
            answer
        };
        let answer = tokio::task::spawn_blocking(ask).await.unwrap();
        assert!(answer.starts_with("HTTP/1.1 503"), "{answer}");
        assert_no_credentials(&format!("{answer} {viewer:?}"));
        let host = "piston-meta.mojang.com".to_string();
        let want = vec![(host, 443); connects];
        assert_eq!(asked.try_iter().collect::<Vec<_>>(), want, "{answer}");
        viewer.stop().await;
    }
    assert!(!dir.exists());
    assert_no_credentials(&log.0.lock().unwrap());
}
