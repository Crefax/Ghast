//! A 26.x session recorded in wire revision 1, as releases to 0.9.2 did ([`FeedRecorder`]), and played
//! back headless through the replay path ([`ReplayStream`], into a captured page): the HELLO
//! keeps the recording's game, the column, the pose and a block change arrive mapped onto the
//! page's 1.8 blocks and shifted into its 256 rows (overworld: page y = world y + 64).
#![cfg(any(feature = "v26_1", feature = "v26_2", feature = "v26_3"))]

use std::io::Read as _;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use ghast_client::{GameVersion, Health, Pose, RawInbound, Vec3};
use ghast_entity::Entities;
use ghast_inventory::Stack;
use ghast_protocol::BlockPos;
use ghast_viewer::protocol::{Reader, decode_column, messages, s};
use ghast_viewer::replay::{ReplayCmd, ReplayStream};
use ghast_viewer::stream::Out;
use ghast_viewer::{BotView, FeedRecorder, Viewer, ViewerConfig};

struct Fake {
    game: GameVersion,
    /// A block state's network id in `game`.
    id: fn(&str) -> u32,
    tick: u64,
    pose: Pose,
    updates: Vec<(BlockPos, u32)>,
}

impl Fake {
    /// Deepslate below 0, stone 0..=2, grass at 3, a cherry log at (5, 4..=6, 5).
    fn block(&self, x: i32, y: i32, z: i32) -> u32 {
        match y {
            -64..=-1 => (self.id)("deepslate[axis=y]"),
            0..=2 => (self.id)("stone"),
            3 => (self.id)("grass_block[snowy=false]"),
            4..=6 if x == 5 && z == 5 => (self.id)("cherry_log[axis=y]"),
            _ => 0,
        }
    }
}

impl BotView for Fake {
    fn tick(&self) -> u64 {
        self.tick
    }
    fn version(&self) -> GameVersion {
        self.game
    }
    fn pose(&self) -> Pose {
        self.pose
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
        self.is_column_loaded(x >> 4, z >> 4)
            .then(|| self.block(x, y, z))
    }
    fn entities(&self) -> Option<&Entities> {
        None
    }
    fn block_updates(&self) -> &[(BlockPos, u32)] {
        &self.updates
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
    fn build_height(&self) -> Option<(i32, i32)> {
        Some((-64, 384))
    }
}

/// The page: every frame the replay sends.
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
    fn messages(&self) -> Vec<(u8, Vec<u8>)> {
        let frames = self.0.lock().unwrap();
        frames
            .iter()
            .flat_map(|f| {
                messages(f)
                    .map(|m| {
                        let m = m.unwrap();
                        (m.ty, m.body.to_vec())
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }
}

/// `before_join`: the recording starts before the bot's first tick, so its HELLO names no game
/// (the replay takes the game from the first STATE).
async fn record_and_replay(game: GameVersion, label: &str, id: fn(&str) -> u32, before_join: bool) {
    let dir = std::env::temp_dir().join(format!(
        "ghast-viewer-test-rec-{label}-{before_join}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let viewer = Viewer::new_inline(ViewerConfig::new("Bot").view_distance(2));
    let mut bot = Fake {
        game,
        id,
        tick: 1,
        pose: Pose {
            pos: Vec3::new(8.5, 4.0, 8.5),
            on_ground: true,
            ..Pose::default()
        },
        updates: Vec::new(),
    };

    // Record (started in the world, the recorded HELLO already names the game; or before the
    // join, it does not): a few ticks, a block change.
    let mut early = before_join.then(|| FeedRecorder::start_revision(&viewer, &dir, 1));
    viewer.hub().tick(&bot);
    bot.tick += 1;
    let mut rec = early
        .take()
        .unwrap_or_else(|| FeedRecorder::start_revision(&viewer, &dir, 1));
    for _ in 0..3 {
        viewer.hub().tick(&bot);
        bot.tick += 1;
    }
    bot.updates = vec![(BlockPos::new(3, 4, 4), id("copper_block"))];
    viewer.hub().tick(&bot);
    bot.updates.clear();
    bot.tick += 1;
    viewer.hub().tick(&bot);
    let meta = rec.stop();
    assert!(meta.frames >= 3, "{meta:?}");
    let file = dir.join(format!("{}.rec", meta.name));
    let frames = ghast_viewer::record::read_recording(&file).unwrap();
    let hello = messages(&frames[0].1).next().unwrap().unwrap();
    assert_eq!(hello.ty, s::HELLO);
    let hello: serde_json::Value = serde_json::from_slice(hello.body).unwrap();
    if before_join {
        assert!(hello.get("game").is_none(), "{hello}");
    } else {
        assert_eq!(hello["game"], label);
    }

    // Replay it to a page, headless.
    let page = Capture::default();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let replay = ReplayStream::new(Box::new(page.clone()), meta.clone(), file, "fp", 0.0, 1.0);
    let run = tokio::spawn(replay.run(rx));
    // the recording spans a few ms: a few pump intervals (50 ms) play all of it. On a busy
    // machine that takes longer: wait for the column, then until nothing more comes.
    let mut seen = 0;
    for _ in 0..75 {
        tokio::time::sleep(Duration::from_millis(400)).await;
        let msgs = page.messages();
        if msgs.len() == seen && msgs.iter().any(|m| m.0 == s::CHUNK) {
            break;
        }
        seen = msgs.len();
    }
    tx.send(ReplayCmd::Close).unwrap();
    let sent = tokio::time::timeout(Duration::from_secs(5), run)
        .await
        .expect("the replay ended")
        .unwrap();
    assert!(sent > 0);
    let msgs = page.messages();

    // The replay's own HELLO carries the recording's game fields.
    let hello = &msgs.iter().find(|m| m.0 == s::HELLO).expect("a HELLO").1;
    let hello: serde_json::Value = serde_json::from_slice(hello).unwrap();
    assert_eq!(hello["game"], label);
    assert_eq!(hello["drawnWith"], "1.8.9");
    assert_eq!(hello["worldMinY"], -64);
    assert_eq!(hello["replay"]["name"], meta.name.as_str());
    // (a recording started before the join also has the STATE "not in game" first)
    let state = msgs
        .iter()
        .filter(|m| m.0 == s::STATE)
        .map(|m| serde_json::from_slice::<serde_json::Value>(&m.1).unwrap())
        .find(|j| j["inGame"] == true)
        .expect("an in-game STATE");
    assert_eq!(state["game"], label);
    assert_eq!(state["worldMinY"], -64);

    // The column, mapped and shifted as live.
    let body = &msgs.iter().find(|m| m.0 == s::CHUNK).expect("a column").1;
    let mut raw = Vec::new();
    flate2::read::DeflateDecoder::new(&body[9..])
        .read_to_end(&mut raw)
        .unwrap();
    let col = decode_column(&raw).unwrap();
    let at = |y: usize, x: usize, z: usize| {
        col.sections
            .iter()
            .find(|s| usize::from(s.y) == y >> 4)
            .map_or(0, |s| s.states[((y & 15) << 8) | (z << 4) | x])
    };
    assert_eq!(at(0, 0, 0), 1 << 4, "deepslate as stone");
    assert_eq!(at(67, 0, 0), 2 << 4, "grass");
    assert_eq!(at(68, 5, 5), 17 << 4 | 2, "cherry log as a birch log");

    // The pose, shifted.
    let pose = &msgs.iter().rfind(|m| m.0 == s::POSE).expect("a POSE").1;
    let mut r = Reader::new(pose);
    let _t = r.f64().unwrap();
    let _tick = r.u32().unwrap();
    assert_eq!(
        (r.f64().unwrap(), r.f64().unwrap(), r.f64().unwrap()),
        (8.5, 68.0, 8.5)
    );

    // The block change, shifted and mapped.
    let blocks = &msgs.iter().find(|m| m.0 == s::BLOCKS).expect("BLOCKS").1;
    let mut r = Reader::new(blocks);
    assert_eq!(r.u16().unwrap(), 1);
    assert_eq!(
        (
            r.i32().unwrap(),
            r.u8().unwrap(),
            r.i32().unwrap(),
            r.u16().unwrap()
        ),
        (3, 68, 4, 159 << 4 | 1)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(feature = "v26_1")]
#[tokio::test]
async fn a_26_1_recording_replays() {
    let id = |s: &str| u32::from(ghast_data::v26_1::BlockState::parse(s).unwrap().id());
    record_and_replay(GameVersion::V26_1, "26.1", id, false).await;
}

#[cfg(feature = "v26_1")]
#[tokio::test]
async fn a_recording_started_before_the_join_replays_with_its_game() {
    let id = |s: &str| u32::from(ghast_data::v26_1::BlockState::parse(s).unwrap().id());
    record_and_replay(GameVersion::V26_1, "26.1", id, true).await;
}

#[cfg(feature = "v26_2")]
#[tokio::test]
async fn a_26_2_recording_replays() {
    let id = |s: &str| u32::from(ghast_data::v26_2::BlockState::parse(s).unwrap().id());
    record_and_replay(GameVersion::V26_2, "26.2", id, false).await;
}

#[cfg(feature = "v26_3")]
#[tokio::test]
async fn a_26_3_recording_replays() {
    let id = |s: &str| u32::from(ghast_data::v26_3::BlockState::parse(s).unwrap().id());
    record_and_replay(GameVersion::V26_3, "26.3", id, false).await;
}
