//! What the bot's program shows in the world ([`Viewer::draw`](crate::Viewer::draw)): layers of
//! lines, boxes and marks, kept here until a feed tells the pages.
//!
//! A layer that is drawn is compared with the one of its name; a feed looks at a counter in every
//! tick and sends the layers that are others than those it told.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use ghast_client::Vec3;
use ghast_protocol::BlockPos;
use serde::ser::{Serialize, SerializeMap as _, SerializeSeq as _, Serializer};

use crate::limits;

/// Layers at once, without the viewer's own.
const LAYERS: usize = 16;
/// The names of the viewer's own layers begin with this (`crate::walk`).
pub(crate) const OWN: &str = "ghast:";
/// Of one layer, as many as the page draws.
const POINTS: usize = 4096;
const BOXES: usize = 512;
const MARKS: usize = 256;
/// Characters of a mark's text.
const TEXT: usize = 80;
/// Points, boxes and marks together above which a layer is large: not told in every tick.
const LARGE: usize = 256;
/// Nothing is this far out (a world ends at 30 million). The page has the same limit, and shows
/// nothing of a list with one number over it.
const FAR: f64 = 4e7;

/// A place in the world for [`Layer`]: from `[f64; 3]` or a `Vec3` as it is, from a block's
/// `[i32; 3]` or `BlockPos` the middle of its floor, where a bot stands in it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point([f64; 3]);

impl From<[f64; 3]> for Point {
    fn from(at: [f64; 3]) -> Self {
        Point(at)
    }
}

impl From<Vec3> for Point {
    fn from(v: Vec3) -> Self {
        Point([v.x, v.y, v.z])
    }
}

impl From<[i32; 3]> for Point {
    fn from([x, y, z]: [i32; 3]) -> Self {
        Point([f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5])
    }
}

impl From<BlockPos> for Point {
    fn from(p: BlockPos) -> Self {
        [p.x, p.y, p.z].into()
    }
}

/// Something to show in the world with [`Viewer::draw`](crate::Viewer::draw): one line, boxes
/// and marks, all in one colour. What is over the limits named below is left out, and so is what
/// has a coordinate that is no number or farther out than 40 million blocks.
///
/// ```
/// use ghast_viewer::Layer;
///
/// let layer = Layer::new()
///     .label("way to the chest")
///     .color(0x4ad9c5)
///     .line([[0.5, 64.0, 0.5], [1.5, 64.0, 0.5], [2.5, 65.0, 0.5]])
///     .done(1)
///     .block([3, 65, 0])
///     .mark([3, 66, 0], "chest");
/// # let _ = layer;
/// ```
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Layer {
    label: Option<String>,
    color: Option<u32>,
    pub(crate) line: Vec<[f64; 3]>,
    pub(crate) done: usize,
    /// By two opposite corners.
    pub(crate) boxes: Vec<[[f64; 3]; 2]>,
    pub(crate) marks: Vec<([f64; 3], String)>,
}

/// Whether a place can be shown.
fn there(p: &[f64; 3]) -> bool {
    p.iter().all(|v| v.abs() < FAR) // (NaN is not)
}

impl Layer {
    /// An empty layer.
    #[must_use]
    pub fn new() -> Self {
        Layer::default()
    }

    /// Sets what it is, for people, in place of the layer's name. At most 128 characters.
    #[must_use]
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(cut_text(label.into(), limits::NAME));
        self
    }

    /// Sets the colour, `0xRRGGBB`. Without one the page picks it.
    #[must_use]
    pub fn color(mut self, rgb: u32) -> Self {
        self.color = Some(rgb & 0xff_ffff);
        self
    }

    /// Sets the line, through the first 4096 of these points. The steps of a ghast-pathfinder path
    /// are `path.steps.iter().map(|s| s.target())`.
    #[must_use]
    pub fn line<P: Into<Point>>(mut self, points: impl IntoIterator<Item = P>) -> Self {
        let points = points.into_iter().take(POINTS);
        self.line = points.map(|p| p.into().0).collect();
        self
    }

    /// Sets how many points of the line, from its first on, are behind the bot: drawn darker.
    #[must_use]
    pub fn done(mut self, points: usize) -> Self {
        self.done = points;
        self
    }

    /// Adds a box by two opposite corners. At most 512, those of [`Layer::block`] included.
    #[must_use]
    pub fn cuboid(mut self, a: [f64; 3], b: [f64; 3]) -> Self {
        if self.boxes.len() < BOXES && there(&a) && there(&b) {
            self.boxes.push([a, b]);
        }
        self
    }

    /// Adds a box around a block (see [`Layer::cuboid`]).
    #[must_use]
    pub fn block(self, block: [i32; 3]) -> Self {
        let a = block.map(f64::from);
        self.cuboid(a, a.map(|v| v + 1.0))
    }

    /// Adds a mark: a pole with a text of at most 80 characters ("" for a pole alone). At most 256.
    #[must_use]
    pub fn mark(mut self, at: impl Into<Point>, text: impl Into<String>) -> Self {
        let at = at.into().0;
        if self.marks.len() < MARKS && there(&at) {
            self.marks.push((at, cut_text(text.into(), TEXT)));
        }
        self
    }

    /// Leaves out the points of the line that cannot be shown. (Only now: `done` counts them.)
    fn cut(&mut self) {
        let behind = self.done.min(self.line.len());
        self.done = self.line[..behind].iter().filter(|p| there(p)).count();
        self.line.retain(there);
    }

    /// Whether it is too much to be told in every tick.
    pub(crate) fn large(&self) -> bool {
        self.line.len() + self.boxes.len() + self.marks.len() > LARGE
    }
}

fn cut_text(mut s: String, chars: usize) -> String {
    if let Some((at, _)) = s.char_indices().nth(chars) {
        s.truncate(at);
    }
    s
}

/// Numbers one after the other, to the millimetre.
struct Flat<'a>(&'a [[f64; 3]]);

impl Serialize for Flat<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut seq = s.serialize_seq(Some(self.0.len() * 3))?;
        for v in self.0.as_flattened() {
            seq.serialize_element(&((v * 1000.0).round() / 1000.0))?;
        }
        seq.end()
    }
}

struct Mark<'a>(&'a ([f64; 3], String));

impl Serialize for Mark<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let (at, text) = self.0;
        let mut m = s.serialize_map(None)?;
        m.serialize_entry("at", &Flat(std::slice::from_ref(at)))?;
        if !text.is_empty() {
            m.serialize_entry("text", text)?;
        }
        m.end()
    }
}

/// A layer as `DRAW` has it (`docs/protocol.md`). (Not on [`Layer`] itself: that would be a promise to
/// its users.)
struct Wire<'a>(&'a Layer);

impl Serialize for Wire<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let l = self.0;
        let mut m = s.serialize_map(None)?;
        if let Some(label) = &l.label {
            m.serialize_entry("label", label)?;
        }
        if let Some(color) = l.color {
            m.serialize_entry("color", &color)?;
        }
        if !l.line.is_empty() {
            m.serialize_entry("line", &Flat(&l.line))?;
        }
        if l.done > 0 {
            m.serialize_entry("done", &l.done)?;
        }
        if !l.boxes.is_empty() {
            m.serialize_entry("boxes", &Flat(l.boxes.as_flattened()))?;
        }
        if !l.marks.is_empty() {
            let marks: Vec<Mark<'_>> = l.marks.iter().map(Mark).collect();
            m.serialize_entry("marks", &marks)?;
        }
        m.end()
    }
}

/// The layers by name.
pub(crate) type Layers = BTreeMap<String, Arc<Layer>>;

/// The payload of a `DRAW`: `None`: the layer is gone. `clear`: whatever the page had.
pub(crate) fn patch<'a>(
    clear: bool,
    layers: impl Iterator<Item = (&'a String, Option<&'a Arc<Layer>>)>,
) -> Vec<u8> {
    struct Rows<'a>(Vec<(&'a String, Option<&'a Arc<Layer>>)>);
    impl Serialize for Rows<'_> {
        fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            s.collect_map(self.0.iter().map(|(name, l)| (name, l.map(|l| Wire(l)))))
        }
    }
    #[derive(serde::Serialize)]
    struct Patch<'a> {
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        clear: bool,
        layers: Rows<'a>,
    }
    let layers = Rows(layers.collect());
    serde_json::to_vec(&Patch { clear, layers }).unwrap_or_default()
}

/// The layers of a bot. Its own lock: drawing never waits for a tick of the feed.
#[derive(Default)]
pub(crate) struct Board {
    /// Counts up with every change; 0: nothing was ever drawn.
    changes: AtomicU64,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// The layer, and whether it was drawn since the last tick.
    layers: BTreeMap<String, (Arc<Layer>, bool)>,
    /// The bot's entity id and dimension at the last tick.
    world: Option<(i32, String)>,
    /// Somebody was told that there are too many.
    warned: bool,
}

fn own(name: &str) -> bool {
    name.starts_with(OWN)
}

impl Board {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn changed(&self) {
        self.changes.fetch_add(1, Ordering::Release);
    }

    pub(crate) fn changes(&self) -> u64 {
        self.changes.load(Ordering::Acquire)
    }

    pub(crate) fn draw(&self, name: &str, mut layer: Layer) {
        layer.cut();
        let name = limits::name(name);
        let mut g = self.lock();
        if let Some((had, fresh)) = g.layers.get_mut(name) {
            *fresh = true;
            if **had == layer {
                return;
            }
            *had = Arc::new(layer);
        } else if own(name) || g.layers.keys().filter(|n| !own(n)).count() < LAYERS {
            g.layers.insert(name.into(), (Arc::new(layer), true));
        } else {
            if !std::mem::replace(&mut g.warned, true) {
                log::warn!("[viewer] {LAYERS} layers are drawn, \"{name}\" and more are not");
            }
            return;
        }
        self.changed();
    }

    /// Takes one layer away, or all but the viewer's own.
    pub(crate) fn erase(&self, name: Option<&str>) {
        let mut g = self.lock();
        let before = g.layers.len();
        match name {
            Some(name) => {
                g.layers.remove(limits::name(name));
            }
            None => g.layers.retain(|name, _| own(name)),
        }
        if g.layers.len() != before {
            self.changed();
        }
    }

    /// A tick in this world. In a new one what was drawn in the old goes; what came since the last
    /// tick was drawn by a behaviour that knew the new one already.
    pub(crate) fn tick(&self, joined: bool, me: i32, dimension: &str) {
        if self.changes() == 0 {
            return;
        }
        let mut g = self.lock();
        let same = |w: &(i32, String)| w.0 == me && w.1 == dimension;
        if joined || !g.world.as_ref().is_some_and(same) {
            g.world = Some((me, dimension.to_string()));
            let before = g.layers.len();
            g.layers.retain(|_, (_, fresh)| *fresh);
            if g.layers.len() != before {
                self.changed();
            }
        }
        for (_, fresh) in g.layers.values_mut() {
            *fresh = false;
        }
    }

    /// The session is over, and its world with it.
    pub(crate) fn end(&self) {
        let mut g = self.lock();
        g.world = None;
        if !g.layers.is_empty() {
            g.layers.clear();
            self.changed();
        }
    }

    pub(crate) fn layers(&self) -> Layers {
        let g = self.lock();
        let all = g.layers.iter();
        all.map(|(name, (l, _))| (name.clone(), Arc::clone(l)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn names(b: &Board) -> Vec<String> {
        b.layers().into_keys().collect()
    }

    #[test]
    fn a_layer_on_the_wire() {
        let mut l = Layer::new()
            .label("route")
            .color(0xff12_3456)
            .line([[0, 64, 0], [1, 64, 0]])
            .done(1)
            .block([5, 60, -3])
            .mark(Vec3::new(1.0, 2.0, 3.00004), "goal")
            .mark(BlockPos::new(1, 2, 3), "");
        l.cut();
        let name = "a".to_string();
        let gone = "b".to_string();
        let l = Arc::new(l);
        let rows = [(&name, Some(&l)), (&gone, None)];
        let got: Value = serde_json::from_slice(&patch(true, rows.into_iter())).unwrap();
        assert_eq!(
            got,
            json!({"clear": true, "layers": {"b": null, "a": {
                "label": "route", "color": 0x12_3456, "done": 1,
                "line": [0.5, 64.0, 0.5, 1.5, 64.0, 0.5],
                "boxes": [5.0, 60.0, -3.0, 6.0, 61.0, -2.0],
                "marks": [{"at": [1.0, 2.0, 3.0], "text": "goal"}, {"at": [1.5, 2.0, 3.5]}],
            }}})
        );
        let got: Value = serde_json::from_slice(&patch(false, [].into_iter())).unwrap();
        assert_eq!(got, json!({"layers": {}}));
    }

    #[test]
    fn a_layer_has_limits() {
        let bad = [f64::NAN, 0.0, 0.0];
        let mut l = Layer::new()
            .label("ü".repeat(1000))
            .line([[0.0; 3], bad, [1.0; 3], [f64::INFINITY; 3], [2.0; 3]])
            .done(3)
            .cuboid([0.0; 3], bad)
            .mark([0.0, 1e300, 0.0], "")
            .mark([-5e7, 0.0, 0.0], "") // (the page would show none of the marks)
            .mark([0.0; 3], "ü".repeat(1000));
        l.cut();
        assert_eq!(l.line, [[0.0; 3], [1.0; 3], [2.0; 3]]);
        assert_eq!((l.done, l.boxes.len(), l.marks.len()), (2, 0, 1));
        assert_eq!(l.marks[0].1.chars().count(), TEXT);
        assert_eq!(l.label.unwrap().chars().count(), limits::NAME);

        let mut l = Layer::new().line((0..).map(|x| [x, 0, 0])).done(usize::MAX);
        for _ in 0..1000 {
            l = l.block([1, 2, 3]).mark([1, 2, 3], "");
        }
        l.cut();
        let sizes = (l.line.len(), l.done, l.boxes.len(), l.marks.len());
        assert_eq!(sizes, (POINTS, POINTS, BOXES, MARKS));

        let b = Board::default();
        for i in 0..100 {
            b.draw(&i.to_string(), Layer::new());
        }
        assert_eq!(b.layers().len(), LAYERS);
        b.erase(Some("0"));
        b.draw("one more", Layer::new());
        assert!(names(&b).contains(&"one more".to_string()));
        // the viewer's own come on top, and go with the session
        b.draw("ghast:walk", Layer::new());
        b.draw("two more", Layer::new());
        assert_eq!(b.layers().len(), LAYERS + 1);
        b.erase(None);
        assert_eq!(names(&b), ["ghast:walk"]);
        b.end();
        assert!(b.layers().is_empty());
    }

    #[test]
    fn the_same_again_changes_nothing() {
        let b = Board::default();
        let l = Layer::new().block([1, 2, 3]);
        b.erase(Some("a"));
        b.erase(None);
        assert_eq!(b.changes(), 0);
        b.draw("a", l.clone());
        b.draw("a", l.clone());
        assert_eq!(b.changes(), 1);
        b.draw("a", l.done(1).line([[0, 0, 0]]));
        assert_eq!(b.changes(), 2);
        b.erase(Some("a"));
        assert_eq!((b.changes(), b.layers().len()), (3, 0));
    }

    #[test]
    fn a_new_world_starts_with_what_was_drawn_for_it() {
        let b = Board::default();
        b.draw("before the join", Layer::new());
        b.tick(true, 1, "overworld");
        assert_eq!(names(&b), ["before the join"]);
        b.draw("old", Layer::new());
        for _ in 0..3 {
            b.tick(false, 1, "overworld");
        }
        assert_eq!(names(&b), ["before the join", "old"]);
        // (the behaviour ran in the new world, then the viewer's tick)
        b.draw("new", Layer::new());
        b.tick(false, 1, "nether");
        assert_eq!(names(&b), ["new"]);
        b.tick(true, 1, "nether");
        assert_eq!(names(&b), [""; 0], "another server");
        b.draw("old", Layer::new());
        b.tick(false, 1, "nether");
        b.end();
        assert_eq!(names(&b), [""; 0]);
    }
}
