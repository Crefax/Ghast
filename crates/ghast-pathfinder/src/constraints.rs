//! What the planner must not do: blocks it must not break, step on or place against, and areas
//! it must not dig in, walk through, build in or leave ([`Constraints`], set through
//! [`crate::Config::with_constraints`]).
//!
//! Block names are resolved once per version (and cached for the process) into a bitmap over the
//! version's raw block states plus a bitmap over the planner's block classes, so the search never
//! compares strings: a cell is looked up in its (cached) class first and its raw state is only read
//! when the class holds one of the named states.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use crate::Version;
use crate::class::{flag, table};
use crate::moves::MoveKind;
use crate::plan::Edge;
use crate::world::{BlockSource, Grid};

/// A box of block positions, both corners included.
///
/// ```
/// use ghast_pathfinder::Area;
///
/// let a = Area::new([10, 60, -5], [0, 70, 5]);
/// assert!(a.contains([0, 64, 0]));
/// assert!(!a.contains([11, 64, 0]));
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Area {
    /// The lowest corner.
    pub min: [i32; 3],
    /// The highest corner (included).
    pub max: [i32; 3],
}

impl Area {
    /// The box between two corners (in any order), both included.
    #[must_use]
    pub fn new(a: [i32; 3], b: [i32; 3]) -> Area {
        Area {
            min: [a[0].min(b[0]), a[1].min(b[1]), a[2].min(b[2])],
            max: [a[0].max(b[0]), a[1].max(b[1]), a[2].max(b[2])],
        }
    }

    /// Whether block `p` lies in the box.
    #[inline]
    #[must_use]
    pub fn contains(&self, p: [i32; 3]) -> bool {
        (0..3).all(|i| self.min[i] <= p[i] && p[i] <= self.max[i])
    }
}

/// Things the planner must not do (none by default). Blocks are named as in the game
/// (`"chest"` or `"minecraft:chest"`; the version's own names: 1.8.9 / 1.12.2 use the names of
/// that time, e.g. `"wooden_door"`); a name the version does not know matches nothing.
///
/// - **no break**: blocks never dug (by name, or any block inside an area).
/// - **no step**: the player's feet cell and the block under it are never a node of the path
///   (by name or area), and a diagonal walk does not cut over such a cell either; jumping over
///   one in a gap jump is allowed. Blocks the path places itself may be walked on (by name;
///   areas still count). A player that starts on such a cell walks off it the shortest way.
/// - **no place**: no block placed into an area, and none against or in place of a named block
///   (clicking a chest opens it).
/// - **stay inside**: every node's feet cell lies inside this area (a player starting outside
///   walks in the shortest way).
///
/// ```
/// use ghast_pathfinder::{Area, Config, Constraints, Goal, MemorySource, Pathfinder, Version};
///
/// for &v in Version::ALL {
///     let mut world = MemorySource::new();
///     world.fill([-20, 63, -20], [20, 63, 20], v.block_state("stone").unwrap()); // floor
///     // a farmland patch on the way
///     world.fill([2, 63, -1], [4, 63, 1], v.block_state("farmland").unwrap());
///     let rules = Constraints::default()
///         .no_step_block("farmland") // do not trample crops
///         .no_break_block("chest") // do not break chests
///         .no_step_area(Area::new([10, 60, -20], [12, 70, 20])); // stay out of a region
///     let pf = Pathfinder::new(Config::default().with_constraints(rules));
///     let path = pf.plan(v, &world, [0, 64, 0], &Goal::Block([6, 64, 0])).unwrap();
///     assert!(path.steps.iter().all(|s| s.pos[0] < 2 || s.pos[0] > 4 || s.pos[2].abs() > 1));
/// }
/// ```
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Constraints {
    /// Blocks never dug.
    pub no_break: Vec<String>,
    /// Areas nothing is dug in.
    pub no_break_areas: Vec<Area>,
    /// Blocks never stood in or on.
    pub no_step: Vec<String>,
    /// Areas the player never stands in (feet or the block under them).
    pub no_step_areas: Vec<Area>,
    /// Blocks never placed against or replaced by a placed block.
    pub no_place: Vec<String>,
    /// Areas no block is placed in.
    pub no_place_areas: Vec<Area>,
    /// The area every node's feet cell lies in (`None`: anywhere).
    pub stay_inside: Option<Area>,
}

impl Constraints {
    /// Never dig blocks named `name`.
    #[must_use]
    pub fn no_break_block(mut self, name: &str) -> Self {
        self.no_break.push(name.to_owned());
        self
    }
    /// Never dig inside `area`.
    #[must_use]
    pub fn no_break_area(mut self, area: Area) -> Self {
        self.no_break_areas.push(area);
        self
    }
    /// Never stand in or on blocks named `name` (farmland, crops, a carpet, ...).
    #[must_use]
    pub fn no_step_block(mut self, name: &str) -> Self {
        self.no_step.push(name.to_owned());
        self
    }
    /// Never stand inside `area` (nor on its top layer from above).
    #[must_use]
    pub fn no_step_area(mut self, area: Area) -> Self {
        self.no_step_areas.push(area);
        self
    }
    /// Never place against or in place of blocks named `name`.
    #[must_use]
    pub fn no_place_block(mut self, name: &str) -> Self {
        self.no_place.push(name.to_owned());
        self
    }
    /// Never place a block inside `area`.
    #[must_use]
    pub fn no_place_area(mut self, area: Area) -> Self {
        self.no_place_areas.push(area);
        self
    }
    /// Keep the feet inside `area`.
    #[must_use]
    pub fn stay_inside(mut self, area: Area) -> Self {
        self.stay_inside = Some(area);
        self
    }

    /// Whether nothing is constrained.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.no_break.is_empty()
            && self.no_break_areas.is_empty()
            && self.no_step.is_empty()
            && self.no_step_areas.is_empty()
            && self.no_place.is_empty()
            && self.no_place_areas.is_empty()
            && self.stay_inside.is_none()
    }

    /// Whether the block `raw` at `p` must not be broken.
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    pub(crate) fn forbids_break(&self, version: Version, raw: u32, p: [i32; 3]) -> bool {
        #[cfg(test)]
        ASKED.set(ASKED.get() + 1);
        self.no_break_areas.iter().any(|a| a.contains(p))
            || self.no_break.iter().any(|n| {
                raw_states(version, n.strip_prefix("minecraft:").unwrap_or(n)).get(raw as usize)
            })
    }

    /// The constraints for one version's search (`None` when there are none).
    pub(crate) fn resolve(&self, version: Version) -> Option<Box<Resolved>> {
        if self.is_empty() {
            return None;
        }
        Some(Box::new(Resolved {
            no_break: Names::of(version, &self.no_break),
            no_break_areas: self.no_break_areas.clone(),
            no_step: Names::of(version, &self.no_step),
            no_step_areas: self.no_step_areas.clone(),
            no_place: Names::of(version, &self.no_place),
            no_place_areas: self.no_place_areas.clone(),
            stay_inside: self.stay_inside,
        }))
    }
}

#[cfg(test)]
thread_local! {
    /// How often this test's thread asked [`Constraints::forbids_break`] (each name is a lookup
    /// behind a lock).
    pub(crate) static ASKED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// A bitmap.
#[derive(Clone, Debug, Default)]
struct Bits(Vec<u64>);

impl Bits {
    fn with_len(n: usize) -> Bits {
        Bits(vec![0; n.div_ceil(64)])
    }
    #[inline]
    fn get(&self, i: usize) -> bool {
        self.0.get(i >> 6).is_some_and(|w| w >> (i & 63) & 1 != 0)
    }
    fn set(&mut self, i: usize) {
        if let Some(w) = self.0.get_mut(i >> 6) {
            *w |= 1 << (i & 63);
        }
    }
    fn or(&mut self, o: &Bits) {
        for (a, b) in self.0.iter_mut().zip(&o.0) {
            *a |= b;
        }
    }
    fn any(&self) -> bool {
        self.0.iter().any(|&w| w != 0)
    }
}

/// Named block states of one version: the raw states and the classes holding any of them.
#[derive(Clone, Debug)]
pub(crate) struct Names {
    raw: Bits,
    classes: Bits,
}

impl Names {
    /// The states named by `names` (`None` when no name matches a state of the version).
    fn of(version: Version, names: &[String]) -> Option<Names> {
        if names.is_empty() {
            return None;
        }
        let mut raw = Bits::default();
        for n in names {
            let b = raw_states(version, n.strip_prefix("minecraft:").unwrap_or(n));
            if raw.0.is_empty() {
                raw = (*b).clone();
            } else {
                raw.or(&b);
            }
        }
        if !raw.any() {
            return None;
        }
        let t = table(version);
        let mut classes = Bits::with_len(t.classes.len());
        let mut doors = false;
        for (r, &c) in t.map.iter().enumerate() {
            if raw.get(r) {
                classes.set(usize::from(c));
                doors |= t.classes[usize::from(c)].has(flag::DOOR_HALF);
            }
        }
        if doors {
            // A legacy door half reads as the class of its slab.
            for &c in &t.panels {
                classes.set(usize::from(c));
            }
        }
        Some(Names { raw, classes })
    }

    /// Whether the block at `p` is one of the named ones.
    #[inline]
    fn at<S: BlockSource + ?Sized>(&self, g: &mut Grid<'_, S>, p: [i32; 3]) -> bool {
        let i = g.index(p[0], p[1], p[2]);
        self.classes.get(usize::from(i))
            && g.source()
                .raw_block(p[0], p[1], p[2])
                .is_some_and(|r| self.raw.get(r as usize))
    }
}

/// The raw states of the version whose block is named `name`, cached per process.
fn raw_states(version: Version, name: &str) -> Arc<Bits> {
    type Cache = Mutex<HashMap<(Version, String), Arc<Bits>>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let cache = CACHE.get_or_init(Mutex::default);
    let key = (version, name.to_owned());
    if let Some(b) = cache.lock().map_or(None, |c| c.get(&key).cloned()) {
        return b;
    }
    let mut bits = Bits::with_len(table(version).map.len());
    for_each_state(version, &mut |raw, n| {
        if n == name {
            bits.set(raw);
        }
    });
    let bits = Arc::new(bits);
    if let Ok(mut c) = cache.lock() {
        c.insert(key, bits.clone());
    }
    bits
}

/// Calls `f(raw, block name)` for every raw state of the version's class table.
fn for_each_state(version: Version, f: &mut dyn FnMut(usize, &str)) {
    let n = table(version).map.len();
    match version {
        #[cfg(feature = "v1_8")]
        Version::V1_8 => {
            for raw in 0..n {
                f(
                    raw,
                    ghast_data::v1_8::BlockState::from_raw_vanilla(raw as u16)
                        .block()
                        .name(),
                );
            }
        }
        #[cfg(feature = "v1_12_2")]
        Version::V1_12 => {
            for raw in 0..n {
                f(
                    raw,
                    ghast_data::v1_12::BlockState::from_raw_vanilla(raw as u16)
                        .block()
                        .name(),
                );
            }
        }
        #[cfg(feature = "v1_16_5")]
        Version::V1_16_5 => {
            use ghast_data::v1_16_5::BlockState;
            for raw in 0..n {
                if let Some(s) = BlockState::from_id(raw as u16) {
                    f(raw, s.block().name());
                }
            }
        }
        #[cfg(feature = "v26_1")]
        Version::V26_1 => {
            use ghast_data::v26_1::BlockState;
            for raw in 0..n {
                if let Some(s) = BlockState::from_id(raw as u16) {
                    f(raw, s.block().name());
                }
            }
        }
        #[cfg(feature = "v26_2")]
        Version::V26_2 => {
            use ghast_data::v26_2::BlockState;
            for raw in 0..n {
                if let Some(s) = BlockState::from_id(raw as u16) {
                    f(raw, s.block().name());
                }
            }
        }
        #[cfg(feature = "v26_3")]
        Version::V26_3 => {
            use ghast_data::v26_3::BlockState;
            for raw in 0..n {
                if let Some(s) = BlockState::from_id(raw as u16) {
                    f(raw, s.block().name());
                }
            }
        }
        #[cfg(feature = "v26_4")]
        Version::V26_4 => {
            use ghast_data::v26_4::BlockState;
            for raw in 0..n {
                if let Some(s) = BlockState::from_id(raw as u16) {
                    f(raw, s.block().name());
                }
            }
        }
    }
}

/// [`Constraints`] resolved for one version's search.
#[derive(Clone, Debug)]
pub(crate) struct Resolved {
    no_break: Option<Names>,
    no_break_areas: Vec<Area>,
    no_step: Option<Names>,
    no_step_areas: Vec<Area>,
    no_place: Option<Names>,
    no_place_areas: Vec<Area>,
    stay_inside: Option<Area>,
}

impl Resolved {
    /// Whether a player with feet in `p` breaks a no-step rule; `placed`: the block under the
    /// feet is one the path places (its name does not count).
    pub(crate) fn steps_on<S: BlockSource + ?Sized>(
        &self,
        g: &mut Grid<'_, S>,
        p: [i32; 3],
        placed: bool,
    ) -> bool {
        let below = [p[0], p[1] - 1, p[2]];
        if self.stay_inside.is_some_and(|a| !a.contains(p)) {
            return true;
        }
        if self
            .no_step_areas
            .iter()
            .any(|a| a.contains(p) || a.contains(below))
        {
            return true;
        }
        match &self.no_step {
            Some(n) => n.at(g, p) || (!placed && n.at(g, below)),
            None => false,
        }
    }

    /// Whether the move `e` out of `from` keeps the rules; `escaping`: the search is still
    /// walking off no-step cells it started on (the move may stand on them).
    pub(crate) fn allows<S: BlockSource + ?Sized>(
        &self,
        g: &mut Grid<'_, S>,
        from: [i32; 3],
        e: &Edge,
        escaping: bool,
    ) -> bool {
        for d in e.dig.iter().flatten() {
            if self.no_break_areas.iter().any(|a| a.contains(*d))
                || self.no_break.as_ref().is_some_and(|n| n.at(g, *d))
            {
                return false;
            }
        }
        if let Some(pl) = &e.place
            && (self.no_place_areas.iter().any(|a| a.contains(pl.pos))
                || self
                    .no_place
                    .as_ref()
                    .is_some_and(|n| n.at(g, pl.against) || n.at(g, pl.pos)))
        {
            return false;
        }
        if escaping {
            return true;
        }
        let placed = e.spot.floor_flags & flag::PLACED != 0;
        if self.steps_on(g, e.to, placed) {
            return false;
        }
        let (dx, dz) = (e.to[0] - from[0], e.to[2] - from[2]);
        if dx.abs() == 1 && dz.abs() == 1 && !matches!(e.kind, MoveKind::Parkour { .. }) {
            // A diagonal walk passes over the corners of both side cells.
            let y = e.to[1].max(from[1]);
            if self.steps_on(g, [from[0] + dx, y, from[2]], false)
                || self.steps_on(g, [from[0], y, from[2] + dz], false)
            {
                return false;
            }
        }
        true
    }
}

#[cfg(all(test, feature = "v1_8", feature = "v26_4"))]
pub(crate) mod tests {
    use super::{Area, Constraints};
    use crate::world::BlockSource;
    use crate::{Config, DigCost, Goal, MoveKind, Path, Pathfinder, PlanError, Version};

    /// Raw states the courses use.
    #[derive(Clone, Copy)]
    pub(crate) struct Raws {
        pub(crate) stone: u16,
        pub(crate) farmland: u16,
        pub(crate) dirt: u16,
        pub(crate) obsidian: u16,
    }

    pub(crate) const R18: Raws = Raws {
        stone: 1 << 4,
        farmland: 60 << 4,
        dirt: 3 << 4,
        obsidian: 49 << 4,
    };

    pub(crate) fn r264() -> Raws {
        use ghast_data::v26_4::Block;
        Raws {
            stone: Block::STONE.default_state().id(),
            farmland: Block::FARMLAND.default_state().id(),
            dirt: Block::DIRT.default_state().id(),
            obsidian: Block::OBSIDIAN.default_state().id(),
        }
    }

    /// Runs `check(version, world)` on a 1.8.9 and a 26.4 world built by `build(fill, raws)`.
    pub(crate) fn both(
        build: impl Fn(&mut dyn FnMut([i32; 3], [i32; 3], u16), Raws),
        check: impl Fn(Version, &dyn BlockSource),
    ) {
        let mut w = ghast_physics::v1_8::memory_world();
        w.load_chunks(-2, -2, 2, 2);
        build(&mut |a, b, r| w.fill_raw(a, b, r), R18);
        check(Version::V1_8, &w);
        let mut m = ghast_physics::modern::memory_world_26_4();
        m.load_chunks(-2, -2, 2, 2);
        build(&mut |a, b, r| m.fill_raw(a, b, r), r264());
        check(Version::V26_4, &m);
    }

    fn plan(
        v: Version,
        w: &dyn BlockSource,
        cfg: Config,
        from: [i32; 3],
        to: [i32; 3],
    ) -> Result<Path, PlanError> {
        Pathfinder::new(cfg).plan(v, w, from, &Goal::Block(to))
    }

    /// A stone floor with a farmland strip across the way at x = 3, open at z = 8.
    pub(crate) fn farmland_strip(fill: &mut dyn FnMut([i32; 3], [i32; 3], u16), r: Raws) {
        fill([-10, 63, -12], [20, 63, 12], r.stone);
        fill([3, 63, -12], [3, 63, 7], r.farmland);
        fill([3, 63, 9], [3, 63, 12], r.farmland);
    }

    /// Whether the path stands in or on a cell of `bad` (or cuts a diagonal over one).
    fn touches(path: &Path, bad: impl Fn([i32; 3]) -> bool) -> bool {
        let on = |p: [i32; 3]| bad(p) || bad([p[0], p[1] - 1, p[2]]);
        path.steps.iter().any(|s| on(s.pos))
            || path.steps.windows(2).any(|w| {
                let (a, b) = (w[0].pos, w[1].pos);
                let (dx, dz) = (b[0] - a[0], b[2] - a[2]);
                dx.abs() == 1
                    && dz.abs() == 1
                    && (on([a[0] + dx, b[1].max(a[1]), a[2]])
                        || on([a[0], b[1].max(a[1]), a[2] + dz]))
            })
    }

    #[test]
    fn no_step_block_walks_round_farmland() {
        both(farmland_strip, |v, w| {
            let raw = |p: [i32; 3]| w.raw_block(p[0], p[1], p[2]);
            let farmland = |p: [i32; 3]| {
                raw(p)
                    == Some(u32::from(
                        if v == Version::V1_8 { R18 } else { r264() }.farmland,
                    ))
            };
            let free = plan(v, w, Config::default(), [0, 64, 0], [6, 64, 0]).unwrap();
            assert!(
                touches(&free, farmland),
                "{v:?}: the plain way crosses the strip"
            );
            for name in ["farmland", "minecraft:farmland"] {
                let cfg =
                    Config::default().with_constraints(Constraints::default().no_step_block(name));
                let path = plan(v, w, cfg, [0, 64, 0], [6, 64, 0]).unwrap();
                assert!(!path.partial, "{v:?}");
                assert!(!touches(&path, farmland), "{v:?}: {path:?}");
                // Through the opening, or over the strip in a gap jump.
                assert!(
                    path.steps
                        .iter()
                        .any(|s| s.pos[2] == 8 || matches!(s.kind, MoveKind::Parkour { .. })),
                    "{v:?}: {path:?}"
                );
            }
        });
    }

    #[test]
    fn no_step_area_is_kept_out_of_and_left_from_inside() {
        both(
            |fill, r| fill([-10, 63, -12], [20, 63, 12], r.stone),
            |v, w| {
                let area = Area::new([3, 50, -12], [3, 80, 7]);
                let cfg =
                    Config::default().with_constraints(Constraints::default().no_step_area(area));
                let path = plan(v, w, cfg.clone(), [0, 64, 0], [6, 64, 0]).unwrap();
                assert!(!path.partial, "{v:?}");
                assert!(!touches(&path, |p| area.contains(p)), "{v:?}: {path:?}");
                // A start inside the area walks out and stays out.
                let wide = Area::new([-3, 50, -3], [3, 80, 3]);
                let cfg = Config::default()
                    .with_constraints(Constraints::default().no_step_area(area).no_step_area(wide));
                let path = plan(v, w, cfg, [0, 64, 0], [6, 64, 0]).unwrap();
                assert!(!path.partial, "{v:?}");
                let out = path
                    .steps
                    .iter()
                    .position(|s| !wide.contains(s.pos) && !area.contains(s.pos))
                    .unwrap();
                assert!(
                    out <= 4,
                    "{v:?}: the shortest way out ({out} steps): {path:?}"
                );
                assert!(
                    path.steps[out..]
                        .iter()
                        .all(|s| !wide.contains(s.pos) && !area.contains(s.pos)),
                    "{v:?}: {path:?}"
                );
            },
        );
    }

    #[test]
    fn stay_inside_bounds_the_search() {
        both(
            |fill, r| {
                fill([-10, 63, -12], [20, 63, 12], r.stone);
                fill([3, 64, -1], [3, 65, 1], r.obsidian);
            },
            |v, w| {
                let free = plan(v, w, Config::default(), [0, 64, 0], [6, 64, 0]).unwrap();
                assert!(!free.partial);
                let lane = Area::new([-10, 60, -1], [20, 70, 1]);
                let cfg = Config::default()
                    .with_parkour(false)
                    .with_constraints(Constraints::default().stay_inside(lane));
                match plan(v, w, cfg.clone(), [0, 64, 0], [6, 64, 0]) {
                    Ok(p) => {
                        assert!(p.partial, "{v:?}: {p:?}");
                        assert!(p.steps.iter().all(|s| lane.contains(s.pos)), "{v:?}");
                    }
                    Err(e) => assert_eq!(e, PlanError::NoPath),
                }
                let wide = Area::new([-10, 60, -3], [20, 70, 3]);
                let cfg = cfg.with_constraints(Constraints::default().stay_inside(wide));
                let p = plan(v, w, cfg, [0, 64, 0], [6, 64, 0]).unwrap();
                assert!(
                    !p.partial && p.steps.iter().all(|s| wide.contains(s.pos)),
                    "{v:?}"
                );
            },
        );
    }

    /// A one-wide tunnel in obsidian, blocked by dirt at x = 4.
    fn dirt_plug(fill: &mut dyn FnMut([i32; 3], [i32; 3], u16), r: Raws) {
        fill([-3, 60, -3], [10, 68, 3], r.obsidian);
        fill([0, 64, 0], [8, 65, 0], 0);
        fill([4, 64, 0], [4, 65, 0], r.dirt);
    }

    #[test]
    fn no_break_by_block_and_area() {
        both(dirt_plug, |v, w| {
            let dig = Config::default().with_dig(Some(DigCost {
                max_hardness: 3.0,
                ..DigCost::default()
            }));
            let p = plan(v, w, dig.clone(), [0, 64, 0], [7, 64, 0]).unwrap();
            assert!(!p.partial, "{v:?}");
            assert!(
                p.steps.iter().any(|s| !s.dig.is_empty()),
                "{v:?}: digs the plug"
            );
            for c in [
                Constraints::default().no_break_block("dirt"),
                Constraints::default().no_break_area(Area::new([4, 65, 0], [4, 65, 0])),
            ] {
                match plan(
                    v,
                    w,
                    dig.clone().with_constraints(c.clone()),
                    [0, 64, 0],
                    [7, 64, 0],
                ) {
                    Ok(p) => {
                        assert!(p.partial, "{v:?} {c:?}: {p:?}");
                        assert!(p.steps.iter().all(|s| s.dig.is_empty()), "{v:?} {c:?}");
                    }
                    Err(e) => assert_eq!(e, PlanError::NoPath),
                }
            }
        });
    }

    /// A one-wide stone lane over the void with a 5-block gap at x = 3..=7.
    fn gap_lane(fill: &mut dyn FnMut([i32; 3], [i32; 3], u16), r: Raws) {
        fill([-5, 63, 0], [2, 63, 0], r.stone);
        fill([8, 63, 0], [14, 63, 0], r.stone);
    }

    #[test]
    fn no_place_by_area_and_block() {
        both(gap_lane, |v, w| {
            let place = Config::default().with_parkour(false).with_place(Some(4.0));
            let p = plan(v, w, place.clone(), [0, 64, 0], [10, 64, 0]).unwrap();
            assert!(!p.partial, "{v:?}");
            assert!(p.steps.iter().any(|s| s.place.is_some()), "{v:?}: bridges");
            for c in [
                Constraints::default().no_place_area(Area::new([5, 50, -20], [5, 80, 20])),
                Constraints::default().no_place_block("stone"),
            ] {
                let p = plan(
                    v,
                    w,
                    place.clone().with_constraints(c.clone()),
                    [0, 64, 0],
                    [10, 64, 0],
                );
                match p {
                    Ok(p) => assert!(p.partial, "{v:?} {c:?}: {p:?}"),
                    Err(e) => assert_eq!(e, PlanError::NoPath),
                }
            }
        });
    }

    #[test]
    fn unknown_names_match_nothing() {
        let c = Constraints::default().no_step_block("no_such_block");
        let r = c.resolve(Version::V1_8).unwrap();
        assert!(r.no_step.is_none());
        assert!(Constraints::default().resolve(Version::V26_4).is_none());
    }

    /// The follower walks round the farmland too: the player's feet block is never farmland
    /// nor above it on the way.
    #[cfg(feature = "client")]
    fn follow_round_farmland<P: crate::physics::Physics, W: BlockSource>(w: &W, farmland: u32) {
        use crate::follower::sim_io::SimIo;
        use crate::{FollowConfig, FollowStatus, Follower};
        let cfg =
            Config::default().with_constraints(Constraints::default().no_step_block("farmland"));
        let mut f = Follower::new(Pathfinder::new(cfg), FollowConfig::default());
        let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
        f.goto(Goal::Block([6, 64, 0]));
        let mut status = FollowStatus::Moving;
        for _ in 0..600 {
            status = f.step(&mut io);
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
            let p = Pathfinder::start_block(io.feet());
            for q in [p, [p[0], p[1] - 1, p[2]]] {
                assert_ne!(
                    w.raw_block(q[0], q[1], q[2]),
                    Some(farmland),
                    "{:?}",
                    io.feet()
                );
            }
        }
        assert_eq!(status, FollowStatus::Arrived);
    }

    #[cfg(feature = "client")]
    #[test]
    fn follower_keeps_off_farmland() {
        let mut w = ghast_physics::v1_8::memory_world();
        w.load_chunks(-2, -2, 2, 2);
        farmland_strip(&mut |a, b, r| w.fill_raw(a, b, r), R18);
        follow_round_farmland::<crate::physics::P18, _>(&w, R18.farmland.into());
        let mut m = ghast_physics::modern::memory_world_26_4();
        m.load_chunks(-2, -2, 2, 2);
        farmland_strip(&mut |a, b, r| m.fill_raw(a, b, r), r264());
        follow_round_farmland::<crate::physics::P264, _>(&m, r264().farmland.into());
    }
}
