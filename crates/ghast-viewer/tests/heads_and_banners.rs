//! Heads and banners of 1.16.5 and 26.x sessions: these versions keep a head's type, a banner's
//! colour and the rotation of both in the block state, 1.8 (and so the page) in the block entity.
//! Every state must reach the page as the tile it stands for: in a whole column, after single
//! block changes, and in a recording.

use std::collections::{BTreeMap, HashMap};
use std::io::Read as _;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use ghast_client::{GameVersion, Health, Pose, RawInbound, Vec3};
use ghast_entity::Entities;
use ghast_inventory::Stack;
use ghast_protocol::BlockPos;
use ghast_viewer::protocol::{Reader, TileKind, decode_column, messages, s};
use ghast_viewer::replay::{ReplayCmd, ReplayStream};
use ghast_viewer::stream::Out;
use ghast_viewer::{BotView, FeedRecorder, Viewer, ViewerConfig};
use ghast_world::{BlockEntity, Column};

type At = (i32, i32, i32);

/// A bot in the one column (0, 0).
struct Fake {
    game: GameVersion,
    tick: u64,
    blocks: HashMap<At, u32>,
    /// 1.16.5: the same blocks as the client keeps them.
    column: Option<Column>,
    updates: Vec<(BlockPos, u32)>,
    entities: HashMap<At, BlockEntity>,
}

impl Fake {
    fn new(game: GameVersion) -> Self {
        Fake {
            game,
            tick: 1,
            blocks: HashMap::new(),
            column: (game == GameVersion::V1_16_5).then(Column::empty),
            updates: Vec::new(),
            entities: HashMap::new(),
        }
    }

    fn put(&mut self, (x, y, z): At, state: u32) {
        self.blocks.insert((x, y, z), state);
        if let Some(c) = &mut self.column {
            c.set_raw(x, y, z, state as u16);
        }
    }

    /// One block change from the server and the ticks until the page has everything.
    fn change(&mut self, viewer: &Viewer, at: At, state: u32) {
        self.put(at, state);
        self.updates = vec![(BlockPos::new(at.0, at.1, at.2), state)];
        self.run(viewer, 1);
        self.updates.clear();
        self.run(viewer, 2);
    }

    fn run(&mut self, viewer: &Viewer, ticks: u32) {
        for _ in 0..ticks {
            viewer.hub().tick(self);
            self.tick += 1;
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
        Pose {
            pos: Vec3::new(8.5, 64.0, 8.5),
            ..Pose::default()
        }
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
            .then(|| self.blocks.get(&(x, y, z)).copied().unwrap_or(0))
    }
    fn column(&self, cx: i32, cz: i32) -> Option<&Column> {
        self.column
            .as_ref()
            .filter(|_| self.is_column_loaded(cx, cz))
    }
    fn block_entity_at(&self, x: i32, y: i32, z: i32) -> Option<&BlockEntity> {
        self.entities.get(&(x, y, z))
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

/// What the page shows of the column, kept as `mesher.worker.ts` keeps it.
#[derive(Default)]
struct Page {
    lo: i32,
    states: HashMap<At, u16>,
    tiles: BTreeMap<At, TileKind>,
    signs: BTreeMap<At, [String; 4]>,
    chunks: usize,
}

impl Page {
    fn of(cap: &Capture) -> Page {
        let mut p = Page::default();
        p.read(cap);
        p
    }

    /// Applies the frames sent since the last call.
    fn read(&mut self, cap: &Capture) {
        for f in std::mem::take(&mut *cap.0.lock().unwrap()) {
            for m in messages(&f) {
                let m = m.unwrap();
                self.message(m.ty, m.body);
            }
        }
    }

    fn message(&mut self, ty: u8, body: &[u8]) {
        match ty {
            s::STATE => {
                let j: serde_json::Value = serde_json::from_slice(body).unwrap();
                self.lo = j["worldMinY"].as_i64().unwrap_or(0) as i32;
            }
            s::CHUNK => {
                let mut raw = Vec::new();
                flate2::read::DeflateDecoder::new(&body[9..])
                    .read_to_end(&mut raw)
                    .unwrap();
                let col = decode_column(&raw).unwrap();
                self.chunks += 1;
                self.states.clear();
                self.tiles.clear();
                self.signs.clear();
                for sec in &col.sections {
                    for (i, &st) in sec.states.iter().enumerate().filter(|s| *s.1 != 0) {
                        let i = i as i32;
                        let y = i32::from(sec.y) * 16 + (i >> 8) + self.lo;
                        self.states.insert((i & 15, y, (i >> 4) & 15), st);
                    }
                }
                for t in col.tiles {
                    let at = (i32::from(t.x), i32::from(t.y) + self.lo, i32::from(t.z));
                    let id = self.states.get(&at).map_or(0, |s| s >> 4);
                    let fits = match t.kind {
                        TileKind::Skull { .. } => id == 144,
                        TileKind::Banner { .. } => id == 176 || id == 177,
                        _ => false,
                    };
                    assert!(fits, "{:?} on block {id}", t.kind);
                    assert!(
                        self.tiles.insert(at, t.kind).is_none(),
                        "two tiles at {at:?}"
                    );
                }
                for sg in col.signs {
                    let at = (i32::from(sg.x), i32::from(sg.y) + self.lo, i32::from(sg.z));
                    let id = self.states.get(&at).map_or(0, |s| s >> 4);
                    assert!(id == 63 || id == 68, "sign text on block {id}");
                    assert!(self.signs.insert(at, sg.lines).is_none(), "two at {at:?}");
                }
            }
            s::BLOCKS => {
                let mut r = Reader::new(body);
                for _ in 0..r.u16().unwrap() {
                    let (x, y) = (r.i32().unwrap(), i32::from(r.u8().unwrap()) + self.lo);
                    let at = (x, y, r.i32().unwrap());
                    let st = r.u16().unwrap();
                    if self.states.insert(at, st) != Some(st) {
                        self.tiles.remove(&at);
                        self.signs.remove(&at);
                    }
                }
            }
            _ => {}
        }
    }

    /// Block id, metadata and tile at a position.
    fn at(&self, at: At) -> (u16, u16, Option<TileKind>) {
        let st = self.states.get(&at).copied().unwrap_or(0);
        (st >> 4, st & 15, self.tiles.get(&at).cloned())
    }
}

fn watch(viewer: &Viewer) -> Capture {
    let cap = Capture::default();
    let _id = viewer.hub().add(Box::new(cap.clone()), "fp", 1 << 20, true);
    cap
}

fn skull(skull: u8, rot: u8) -> Option<TileKind> {
    Some(TileKind::Skull {
        skull,
        rot,
        skin: String::new(),
    })
}

fn banner(base: u8) -> Option<TileKind> {
    Some(TileKind::Banner {
        base,
        patterns: Vec::new(),
    })
}

/// The 1.8 skull types; a dragon's and a piglin's head, which 1.8 lacks, as the nearest one.
const HEADS: [(&str, u8); 7] = [
    ("skeleton", 0),
    ("wither_skeleton", 1),
    ("zombie", 2),
    ("player", 3),
    ("creeper", 4),
    ("dragon", 1),
    ("piglin", 2),
];

/// The 1.8 dye damages.
const DYES: [&str; 16] = [
    "black",
    "red",
    "green",
    "brown",
    "blue",
    "purple",
    "cyan",
    "light_gray",
    "gray",
    "pink",
    "lime",
    "yellow",
    "light_blue",
    "magenta",
    "orange",
    "white",
];

/// 1.8's metadata of a block on a wall.
fn side(facing: &str) -> u16 {
    match facing {
        "north" => 2,
        "south" => 3,
        "west" => 4,
        "east" => 5,
        f => panic!("{f}"),
    }
}

/// A head or banner state (block name, `facing`, `rotation`) as the page must show it.
fn expected(
    name: &str,
    facing: Option<&str>,
    rotation: Option<u8>,
) -> (u16, u16, Option<TileKind>) {
    let rot = rotation.unwrap_or(0);
    if let Some(colour) = name.strip_suffix("_banner") {
        let base = |c: &str| banner(DYES.iter().position(|d| *d == c).unwrap() as u8);
        return match colour.strip_suffix("_wall") {
            Some(c) => (177, side(facing.unwrap()), base(c)),
            None => (176, u16::from(rot), base(colour)),
        };
    }
    let head = name
        .trim_end_matches("_head")
        .trim_end_matches("_skull")
        .trim_end_matches("_wall");
    let ty = HEADS.iter().find(|h| h.0 == head).expect(name).1;
    // on the floor any metadata but a wall's
    (144, facing.map_or(1, side), skull(ty, rot))
}

/// A banner's block entity with one layer, a red creeper, as the version sends it.
fn creeper_on_red(game: GameVersion) -> BlockEntity {
    use ghast_protocol::nbt::{AnonNbt, Compound, List, NamedTag, RawNbt, Tag};
    let old = game == GameVersion::V1_16_5;
    let text = |s: &str| Tag::String(s.into());
    let (key, layer) = if old {
        let layer = vec![
            ("Pattern".into(), text("cre")),
            ("Color".into(), Tag::Int(14)),
        ];
        ("Patterns", layer)
    } else {
        let layer = vec![
            ("pattern".into(), text("minecraft:creeper")),
            ("color".into(), text("red")),
        ];
        ("patterns", layer)
    };
    let layers = Tag::List(List {
        elem_type: 10,
        items: vec![Tag::Compound(Compound(layer))],
    });
    let tag = Tag::Compound(Compound(vec![(key.into(), layers)]));
    let nbt = if old {
        let root = NamedTag {
            name: String::new(),
            tag,
        };
        RawNbt::from_named(&root).unwrap().as_bytes().clone()
    } else {
        AnonNbt::from_tag(&tag).unwrap().as_bytes().clone()
    };
    BlockEntity::Nbt { action: 0, nbt }
}

/// A sign's block entity as the version sends it: a plain line, one of parts in two colours, an
/// empty one and one with an old formatting code; on 26.x also a text on the back.
fn sign(game: GameVersion) -> BlockEntity {
    use ghast_protocol::nbt::{AnonNbt, Compound, List, NamedTag, RawNbt, Tag};
    let text = |s: &str| Tag::String(s.into());
    let map = |l: Vec<(&str, Tag)>| {
        Tag::Compound(Compound(
            l.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
        ))
    };
    let list = |items: Vec<Tag>| {
        Tag::List(List {
            elem_type: 10,
            items,
        })
    };
    let nbt = if game == GameVersion::V1_16_5 {
        let tag = map(vec![
            ("Text1", text(r#"{"text":"Shop"}"#)),
            (
                "Text2",
                text(r#"{"extra":[{"color":"red","text":"64"},{"text":" dirt"}],"text":""}"#),
            ),
            ("Text3", text(r#"{"text":""}"#)),
            ("Text4", text(r#"{"text":"§2open"}"#)),
        ]);
        let name = String::new();
        let root = NamedTag { name, tag };
        RawNbt::from_named(&root).unwrap().as_bytes().clone()
    } else {
        // lines of plain text and of parts in one list: the plain ones wrapped (NBT lists hold
        // one type)
        let plain = |s: &str| map(vec![("", text(s))]);
        let parts = list(vec![
            map(vec![("color", text("red")), ("text", text("64"))]),
            plain(" dirt"),
        ]);
        let front = vec![
            plain("Shop"),
            map(vec![("extra", parts), ("text", text(""))]),
            plain(""),
            plain("§2open"),
        ];
        let back = Tag::List(List {
            elem_type: 8,
            items: ["back", "", "", ""].map(text).to_vec(),
        });
        let side = |messages| map(vec![("messages", messages), ("color", text("black"))]);
        let tag = map(vec![
            ("front_text", side(list(front))),
            ("back_text", side(back)),
            ("is_waxed", Tag::Byte(0)),
        ]);
        AnonNbt::from_tag(&tag).unwrap().as_bytes().clone()
    };
    BlockEntity::Nbt { action: 0, nbt }
}

macro_rules! version {
    ($m:ident, $v:ident, $game:expr, $heads:expr) => {
        mod $m {
            use super::*;
            use ghast_data::$v as d;

            /// The state of `name` with these properties.
            fn id(name: &str, props: &[(&str, &str)]) -> u32 {
                (0..d::STATE_COUNT)
                    .filter_map(|i| d::BlockState::from_id(i as u16))
                    .find(|s| {
                        s.block().name() == name
                            && props
                                .iter()
                                .all(|p| s.properties().any(|(k, v)| (k.name(), v) == *p))
                    })
                    .map(|s| u32::from(s.id()))
                    .unwrap_or_else(|| panic!("{name} {props:?}"))
            }

            #[test]
            fn every_state_in_a_column() {
                let mut bot = Fake::new($game);
                let mut placed = Vec::new();
                let mut heads = std::collections::BTreeSet::new();
                for s in (0..d::STATE_COUNT).filter_map(|i| d::BlockState::from_id(i as u16)) {
                    let name = s.block().name();
                    let head = name.ends_with("_head") || name.ends_with("_skull");
                    if name == "piston_head" || !(head || name.ends_with("_banner")) {
                        continue;
                    }
                    if head {
                        heads.insert(name);
                    }
                    let n = placed.len() as i32;
                    let at = (n & 15, 60 + (n >> 8), (n >> 4) & 15);
                    bot.put(at, u32::from(s.id()));
                    let get = |key: &str| s.properties().find(|p| p.0.name() == key).map(|p| p.1);
                    let want = expected(
                        name,
                        get("facing"),
                        get("rotation").map(|r| r.parse().unwrap()),
                    );
                    placed.push((at, name, want));
                }
                assert_eq!(heads.len(), $heads, "{heads:?}");
                let viewer = Viewer::new_inline(ViewerConfig::new("Bot").view_distance(2));
                bot.run(&viewer, 1);
                let cap = watch(&viewer);
                bot.run(&viewer, 2);
                let page = Page::of(&cap);
                for (at, name, want) in &placed {
                    let mut got = page.at(*at);
                    if got.0 == 144 && !(2..=5).contains(&got.1) {
                        got.1 = 1; // on the floor
                    }
                    assert_eq!(&got, want, "{name}");
                }
                assert_eq!(page.tiles.len(), placed.len());
            }

            #[test]
            fn banner_patterns_come_from_the_block_entity() {
                let mut bot = Fake::new($game);
                let at = (9, 70, 2);
                bot.put(at, id("green_banner", &[("rotation", "3")]));
                bot.entities.insert(at, creeper_on_red($game));
                let viewer = Viewer::new_inline(ViewerConfig::new("Bot").view_distance(2));
                bot.run(&viewer, 1);
                let cap = watch(&viewer);
                bot.run(&viewer, 2);
                let want = TileKind::Banner {
                    base: 2,
                    patterns: vec![("cre".into(), 1)],
                };
                assert_eq!(Page::of(&cap).at(at), (176, 3, Some(want)));
            }

            #[test]
            fn sign_text_comes_from_the_block_entity() {
                let mut bot = Fake::new($game);
                let signs = [
                    ("oak_sign", ("rotation", "3")),
                    ("birch_wall_sign", ("facing", "west")),
                    ("warped_sign", ("rotation", "0")),
                ];
                for (i, (name, prop)) in signs.into_iter().enumerate() {
                    let at = (9, 70, i as i32);
                    bot.put(at, id(name, &[prop]));
                    bot.entities.insert(at, sign($game));
                }
                // without text, and text of a sign that is gone
                bot.put((1, 70, 1), id("oak_sign", &[("rotation", "3")]));
                bot.put((2, 70, 1), id("stone", &[]));
                bot.entities.insert((2, 70, 1), sign($game));
                let viewer = Viewer::new_inline(ViewerConfig::new("Bot").view_distance(2));
                bot.run(&viewer, 1);
                let cap = watch(&viewer);
                bot.run(&viewer, 2);
                let page = Page::of(&cap);
                let lines = ["Shop", "64 dirt", "", "open"].map(String::from);
                let want = (0..3).map(|z| ((9, 70, z), lines.clone()));
                assert_eq!(page.signs, want.collect());
            }

            #[tokio::test]
            async fn block_changes_live_and_replayed() {
                let dir = std::env::temp_dir().join(format!(
                    "ghast-viewer-test-heads-{}-{}",
                    stringify!($m),
                    std::process::id()
                ));
                let _ = std::fs::remove_dir_all(&dir);
                let mut bot = Fake::new($game);
                bot.put((1, 60, 1), id("stone", &[]));
                let viewer = Viewer::new_inline(ViewerConfig::new("Bot").view_distance(2));
                bot.run(&viewer, 1);
                let cap = watch(&viewer);
                let mut rec = FeedRecorder::start(&viewer, &dir);
                bot.run(&viewer, 2);
                let mut page = Page::of(&cap);
                assert!(page.tiles.is_empty());

                // placed
                let (a, b, c) = ((3, 61, 4), (5, 61, 4), (6, 61, 4));
                bot.change(&viewer, a, id("creeper_head", &[("rotation", "5")]));
                bot.change(&viewer, b, id("blue_wall_banner", &[("facing", "west")]));
                bot.change(&viewer, c, id("skeleton_wall_skull", &[("facing", "east")]));
                page.read(&cap);
                assert_eq!(page.at(a).2, skull(4, 5));
                assert_eq!(page.at(b), (177, 4, banner(4)));
                assert_eq!(page.at(c), (144, 5, skull(0, 0)));

                // another head, another colour in the same place: the same 1.8 block
                bot.change(&viewer, a, id("zombie_head", &[("rotation", "5")]));
                bot.change(&viewer, b, id("red_wall_banner", &[("facing", "west")]));
                page.read(&cap);
                assert_eq!(page.at(a).2, skull(2, 5));
                assert_eq!(page.at(b), (177, 4, banner(1)));

                // gone; other blocks do not send the column again
                let before = page.chunks;
                bot.change(&viewer, a, 0);
                bot.change(&viewer, b, id("stone", &[]));
                page.read(&cap);
                assert_eq!(page.at(a), (0, 0, None));
                assert_eq!(page.at(b), (1, 0, None));
                assert_eq!(page.at(c), (144, 5, skull(0, 0)));
                assert_eq!(page.chunks, before);

                // the recording holds the same
                let meta = rec.stop();
                let file = dir.join(format!("{}.rec", meta.name));
                let out = Capture::default();
                let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
                let replay = ReplayStream::new(Box::new(out.clone()), meta, file, "fp", 0.0, 1.0);
                let run = tokio::spawn(replay.run(rx));
                // the whole recording is out when the page looks the same (a busy machine is slow)
                let mut replayed = Page::default();
                for _ in 0..300 {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    replayed.read(&out);
                    if replayed.tiles == page.tiles && replayed.states == page.states {
                        break;
                    }
                }
                tx.send(ReplayCmd::Close).unwrap();
                tokio::time::timeout(Duration::from_secs(5), run)
                    .await
                    .expect("the replay ended")
                    .unwrap();
                replayed.read(&out);
                assert_eq!(replayed.tiles, page.tiles);
                assert_eq!(replayed.states, page.states);
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    };
}

// 1.16.5 has no piglin head
version!(v1_16_5, v1_16_5, GameVersion::V1_16_5, 12);
#[cfg(feature = "v26_1")]
version!(v26_1, v26_1, GameVersion::V26_1, 14);
#[cfg(feature = "v26_2")]
version!(v26_2, v26_2, GameVersion::V26_2, 14);
#[cfg(feature = "v26_3")]
version!(v26_3, v26_3, GameVersion::V26_3, 14);
#[cfg(feature = "v26_4")]
version!(v26_4, v26_4, GameVersion::V26_4, 14);
