//! The world border: told when it changes, not while it moves (the page moves it by itself).

use ghast_world::Border;
use serde_json::{Value, json};

use super::{BotView, Feed};
use crate::protocol::Writer;
use crate::protocol2 as p2;

/// A border whose sides are all farther out than this is none: nobody gets there, and every server
/// without one of its own has one like it (60 million blocks wide).
const NOWHERE: f64 = 29_000_000.0;
/// The limit of a server that has set none: the page takes it where nothing is said.
const USUAL_MAX: i32 = 29_999_984;

fn matters(b: &Border) -> bool {
    let (x, z) = b.center();
    let all = [x, z, b.size(), b.target_size()];
    let nearest = b.size().min(b.target_size()) / 2.0 - x.abs().max(z.abs());
    all.iter().all(|v| v.is_finite()) && nearest.min(b.portal_boundary.into()) < NOWHERE
}

/// How long a border still moves, ms; 0 when it stands. (It does not say so itself: the shortest
/// step that brings it to its end.)
fn left(b: &Border) -> i64 {
    let there = |ms: i64| {
        let mut b = *b;
        b.advance(ms);
        b.size() == b.target_size()
    };
    if there(0) {
        return 0;
    }
    let (mut before, mut after) = (0, i64::MAX);
    while after - before > 1 {
        let ms = before + (after - before) / 2;
        if there(ms) {
            after = ms;
        } else {
            before = ms;
        }
    }
    after
}

/// The payload of `BORDER` for a border as it is in client tick `tick`.
fn border_json(b: &Border, tick: u64) -> Value {
    let (x, z) = b.center();
    let mut j = json!({
        "x": x,
        "z": z,
        "size": b.size(),
        "warnBlocks": b.warning_blocks,
        "warnTime": b.warning_time,
    });
    if b.portal_boundary != USUAL_MAX {
        j["max"] = b.portal_boundary.into();
    }
    let left = left(b);
    if left > 0 {
        j["to"] = b.target_size().into();
        j["left"] = left.into();
        // (as `POSE` has it)
        j["at"] = (tick as u32).into();
    }
    j
}

impl Feed {
    /// Tells the border when it is another one than it was, or does not move as it was told.
    pub(super) fn world_border(&mut self, v: &dyn BotView) {
        if !self.rev2 {
            return;
        }
        let now = v.border().copied().filter(matters);
        let due = self.border.map(|mut b| {
            b.advance(50);
            b
        });
        let as_told = now == self.border || now == due;
        self.border = now;
        if as_told {
            return;
        }
        let told = now.map_or(Value::Null, |b| border_json(&b, v.tick()));
        let mut w = Writer::with_capacity(128);
        w.json(p2::s::BORDER, &told);
        self.reliable.bytes(w.as_slice());
        self.border_msg = now.map(|_| w.into_vec());
    }
}
