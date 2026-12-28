//! The bot's walk on the page (feature `plugin`): what [`ghast_ext::Bot::walk`] tells, as layers
//! of the [`Board`].
//!
//! A layer goes to the pages as a whole, and the bot reaches a step four or five times a second. So
//! a long path is never one layer: a short stretch around the bot has the part that is done, and the
//! next few hundred steps are another layer that changes only when the bot comes to the next
//! stretch. Both are looked at twice a second.

use std::sync::{MutexGuard, PoisonError};

use ghast_ext::{Bot, Walk, WalkReader};

use crate::Viewer;
use crate::draw::{Board, Layer};

/// Ticks from one look at a walk to the next.
const EVERY: u32 = 10;
/// Steps of a stretch.
const STRETCH: usize = 32;
/// Steps shown behind a stretch.
const BEHIND: usize = 8;
/// Steps shown after a stretch (a page with the default view distance sees 128 blocks).
const AHEAD: usize = 240;
/// Blocks of a goal with many.
const GOALS: usize = 64;

const PATH: u32 = 0x4a_d9c5;
const GOAL: u32 = 0xff_c040;

/// The layers: the stretch with the goal's mark, what comes after it, the goal's blocks. (The
/// board knows its own by [`crate::draw::OWN`].)
const NAMES: [&str; 3] = ["ghast:walk", "ghast:walk ahead", "ghast:goal"];

/// Shows the walk of a bot.
#[derive(Default)]
pub(crate) struct Shown {
    walks: Option<WalkReader>,
    /// Ticks until the next look.
    wait: u32,
    drawn: bool,
}

impl Shown {
    /// One tick of the bot; `watched`: there is somebody to show it to.
    pub(crate) fn tick(&mut self, board: &Board, watched: bool) {
        let Some(walks) = &self.walks else { return };
        let walk = if watched { walks.walk() } else { None };
        let look = walk.as_ref().map(Look::from);
        self.show(board, look.as_ref());
    }

    pub(crate) fn show(&mut self, board: &Board, look: Option<&Look<'_>>) {
        let Some(look) = look else {
            if std::mem::take(&mut self.drawn) {
                NAMES.iter().for_each(|name| board.erase(Some(name)));
            }
            self.wait = 0;
            return;
        };
        if self.wait > 0 {
            self.wait -= 1;
            return;
        }
        self.wait = EVERY - 1;
        self.drawn = true;
        for (name, layer) in NAMES.iter().zip(look.layers()) {
            match layer {
                Some(l) => board.draw(name, l),
                None => board.erase(Some(name)),
            }
        }
    }
}

/// What is shown of a walk.
pub(crate) struct Look<'a> {
    pub(crate) points: &'a [[f64; 3]],
    pub(crate) done: usize,
    pub(crate) goals: &'a [[i32; 3]],
    pub(crate) partial: bool,
    pub(crate) planning: bool,
    pub(crate) paused: bool,
}

impl<'a> From<&'a Walk> for Look<'a> {
    fn from(w: &'a Walk) -> Self {
        Look {
            points: w.points(),
            done: w.done(),
            goals: w.goal_blocks(),
            partial: w.is_partial(),
            planning: w.is_planning(),
            paused: w.is_paused(),
        }
    }
}

impl Look<'_> {
    /// For [`NAMES`]; `None`: nothing to show.
    fn layers(&self) -> [Option<Layer>; 3] {
        let n = self.points.len();
        let done = self.done.min(n);
        // the stretch the last step reached is in
        let begin = done.saturating_sub(1) / STRETCH * STRETCH;
        let from = begin.saturating_sub(BEHIND);
        let to = (begin + STRETCH).min(n.saturating_sub(1));
        let line = |from: usize, to: usize| {
            let points = self.points.get(from..=to).unwrap_or_default();
            let layer = Layer::new().color(PATH);
            layer.line(points.iter().copied())
        };
        let mark = self.mark();
        let near = (n > 0 || mark.is_some()).then(|| {
            let layer = line(from, to).label("walk").done(done - from);
            match mark {
                Some(at) => layer.mark(at, self.text()),
                None => layer,
            }
        });
        let ahead =
            (to + 1 < n).then(|| line(to, (to + AHEAD).min(n - 1)).label("walk, further ahead"));
        let goal = (!self.goals.is_empty()).then(|| {
            let layer = Layer::new().label("goal").color(GOAL);
            let blocks = self.goals.iter().take(GOALS);
            blocks.fold(layer, |l, &b| l.block(b))
        });
        [near, ahead, goal]
    }

    /// Where the goal's mark stands: on its block if there is one, else at the end of the path.
    fn mark(&self) -> Option<[f64; 3]> {
        match self.goals {
            &[[x, y, z]] => Some([f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5]),
            _ if self.partial => None,
            _ => self.points.last().copied(),
        }
    }

    fn text(&self) -> String {
        let left = self.points.len().saturating_sub(self.done);
        let steps = if left == 1 { "step" } else { "steps" };
        if self.paused {
            "goal, waiting".into()
        } else if self.points.is_empty() {
            let text = if self.planning {
                "goal, planning"
            } else {
                "goal"
            };
            text.into()
        } else if self.partial {
            format!("goal, {left} {steps} known")
        } else {
            format!("goal, {left} {steps}")
        }
    }
}

impl Viewer {
    /// Shows the walks of this bot in the world: the path that `Bot::goto`, `Bot::follow_path` and
    /// their variants really follow, darker where the bot has been, and the goal with the steps that
    /// are left. In recordings, too. It is gone when the walk ends.
    ///
    /// Installed as a plugin the viewer does this by itself (see
    /// [`ViewerConfig::walks`](crate::ViewerConfig::walks)). This is for a bot whose behaviour is
    /// wrapped with [`Viewer::watch`]: call it once, it holds for all sessions of the
    /// [`Ext`](ghast_ext::Ext). Another bot takes the place of the one before.
    ///
    /// A long path is shown for some 250 steps ahead. The layers are the viewer's own: they do not
    /// count as layers of [`Viewer::draw`], and [`Viewer::erase_all`] leaves them.
    ///
    /// ```no_run
    /// use ghast_ext::Ext;
    /// use ghast_viewer::{Viewer, ViewerConfig};
    ///
    /// let viewer = Viewer::new(ViewerConfig::new("Steve"));
    /// let ext = Ext::new(|bot| async move {
    ///     bot.wait_ticks(100).await; // or bot.goto(..)
    ///     Ok(())
    /// });
    /// viewer.show_walks(&ext.bot());
    /// let behaviour = viewer.watch(ext);
    /// ```
    pub fn show_walks(&self, bot: &Bot) {
        self.walks().walks = Some(bot.walk_reader());
    }

    fn walks(&self) -> MutexGuard<'_, Shown> {
        self.inner
            .walks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// One tick of the bot, before the feed's: it tells what is drawn here.
    pub(crate) fn tick_walks(&self) {
        let hub = self.hub();
        self.walks().tick(&hub.board, hub.active());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: usize = 1000;

    fn points(n: usize) -> Vec<[f64; 3]> {
        (0..n).map(|i| [i as f64 + 0.5, 64.0, -7.5]).collect()
    }

    fn look(points: &[[f64; 3]], done: usize) -> Look<'_> {
        Look {
            points,
            done,
            goals: &[[999, 64, -8]],
            partial: false,
            planning: false,
            paused: false,
        }
    }

    /// The two lines are the path around the bot without a gap, wherever it is on it.
    #[test]
    fn the_lines_join() {
        for n in [1, 2, 31, 32, 33, 34, 65, LONG] {
            let p = points(n);
            for done in 1..=n {
                let [near, ahead, goal] = look(&p, done).layers();
                let from = ((done - 1) / STRETCH * STRETCH).saturating_sub(BEHIND);
                let near = near.unwrap();
                let mut all = near.line.clone();
                if let Some(a) = &ahead {
                    assert_eq!(a.line.first(), all.last());
                    all.extend_from_slice(&a.line[1..]);
                }
                assert_eq!(all[..], p[from..from + all.len()]);
                assert!(from + all.len() == n || all.len() > AHEAD, "{n} {done}");
                assert_eq!(near.done, done - from);
                assert!(near.line.len() <= BEHIND + STRETCH + 1 && !near.large());
                let left = n - done;
                let s = if left == 1 { "" } else { "s" };
                assert_eq!(near.marks[0].1, format!("goal, {left} step{s}"));
                assert_eq!(goal.unwrap().boxes.len(), 1);
            }
        }
    }

    #[test]
    fn a_walk_without_a_path() {
        let of = |goals, planning, paused| {
            let l = Look {
                points: &[],
                done: 0,
                goals,
                partial: false,
                planning,
                paused,
            };
            l.layers()
        };
        let text = |l: &[Option<Layer>; 3]| l[0].as_ref().map(|l| l.marks[0].1.clone());
        let one: &[[i32; 3]] = &[[1, 2, 3]];
        for (planning, paused, want) in [
            (false, false, "goal"),
            (true, false, "goal, planning"),
            (false, true, "goal, waiting"),
        ] {
            let l = of(one, planning, paused);
            assert_eq!(text(&l).as_deref(), Some(want));
            assert!(l[0].as_ref().unwrap().line.is_empty() && l[1].is_none());
        }
        // a goal that names no place, before there is a path
        assert_eq!(of(&[], true, false), [None, None, None]);
        let many = [[1, 2, 3]; 500];
        let l = of(&many, true, false);
        assert!(l[0].is_none());
        assert_eq!(l[2].as_ref().unwrap().boxes.len(), GOALS);
        // several goals: the mark stands where the path ends, once it is known
        let p = points(5);
        let mut some = look(&p, 2);
        some.goals = &many;
        assert_eq!(some.mark(), Some(p[4]));
        some.partial = true;
        assert_eq!(some.mark(), None);
        some.goals = one;
        assert_eq!(some.text(), "goal, 3 steps known");
    }

    /// Nothing changes on the board but by a look, and a look that shows the same changes nothing;
    /// the end takes all away, but not what the program drew.
    #[test]
    fn drawn_twice_a_second_and_gone_at_the_end() {
        let (board, mut shown) = (Board::default(), Shown::default());
        shown.show(&board, None);
        assert_eq!(board.changes(), 0);
        board.draw("mine", Layer::new());
        let p = points(LONG);
        let before = board.changes();
        shown.show(&board, Some(&look(&p, 1)));
        assert_eq!(board.changes(), before + 3, "at once");
        for _ in 0..50 {
            shown.show(&board, Some(&look(&p, 1)));
        }
        assert_eq!(board.changes(), before + 3, "the same");
        for done in 2..22 {
            shown.show(&board, Some(&look(&p, done)));
        }
        assert_eq!(board.changes(), before + 5, "20 ticks: twice");
        board.erase(None);
        assert_eq!(board.layers().len(), 3, "the viewer's own stay");
        shown.show(&board, None);
        assert!(board.layers().is_empty());
        // the next walk is there at once
        shown.show(&board, Some(&look(&p, 1)));
        assert_eq!(board.layers().len(), 3);
    }
}
