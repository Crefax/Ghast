//! Walking along planned paths (feature `pathfinder`).

use ghast_client::{Buttons, Controls, Vec3};
use ghast_pathfinder::{
    Config, FollowConfig, FollowError, FollowStatus, Follower, Goal, Pathfinder, PlanError,
};

use crate::control::{Control, Hold, Release};
use crate::executor::Mark;
use crate::walk::Track;
use crate::{Bot, Error};

/// State of [`Bot::follow_path`] between ticks.
struct Chase {
    follower: Follower,
    /// The entity's feet block the current plan goes to.
    target: Option<[i32; 3]>,
    /// The entity's feet block when following last failed: wait until it moves, or until
    /// [`Chase::again_at`].
    failed_at: Option<[i32; 3]>,
    /// The client tick to try again at though the entity stands still: the failure was not that
    /// it is out of reach (a ride, a window, a crowd in the way, terrain still to load).
    again_at: Option<u64>,
    /// How long to stand after the next such failure.
    pause: Pause,
    /// The entity's feet block when it was last looked up.
    seen_at: Option<[i32; 3]>,
}

/// The ticks [`Bot::follow_path`] stands after a failure that may pass by itself before it tries
/// again: twice as long after each in a row (a server that always sets the bot back would
/// otherwise keep it planning for ever).
struct Pause(u64);

impl Pause {
    const FIRST: Pause = Pause(60);
    const MOST: u64 = 1200;

    /// Whether the last try did not fail.
    fn is_first(&self) -> bool {
        self.0 == Pause::FIRST.0
    }

    /// This failure's ticks; the next one's are more.
    fn take(&mut self) -> u64 {
        let ticks = self.0;
        self.0 = (ticks * 2).min(Pause::MOST);
        ticks
    }
}

/// Feet block of a position.
fn feet_block(p: Vec3) -> [i32; 3] {
    Pathfinder::start_block([p.x, p.y, p.z])
}

/// Largest horizontal or vertical block distance.
fn blocks_apart(a: [i32; 3], b: [i32; 3]) -> i32 {
    (a[0] - b[0])
        .abs()
        .max((a[1] - b[1]).abs())
        .max((a[2] - b[2]).abs())
}

/// Releases the keys (and the buttons, when the walk holds the hands) when a walk ends early
/// (through its hold).
fn release_walk(h: &Hold) -> Release<'_> {
    if h.controls().contains(Control::HANDS) {
        Release::new(h, |ctx| {
            ctx.set_controls(Controls::NONE);
            if ctx.buttons().left {
                ctx.set_buttons(Buttons::default());
            }
        })
    } else {
        Release::keys(h)
    }
}

/// The controls a walk takes: the keys and the look, and the hands when the planner may
/// click doors, dig or place (the follower then clicks, digs, places and switches tools).
fn walk_controls(f: &Follower) -> Control {
    let cfg = f.pathfinder().config();
    if cfg.doors || cfg.dig.is_some() || cfg.place.is_some() {
        Control::MOVE | Control::LOOK | Control::HANDS
    } else {
        Control::MOVE | Control::LOOK
    }
}

/// One follower tick inside a walk's hold: when another owner asked for the controls the
/// follower brakes and pauses at its next safe moment; a hold that lost its controls by
/// force pauses without writing. Returns the status and whether the follower paused.
fn walk_tick(
    f: &mut Follower,
    ctx: &mut ghast_client::TickContext<'_>,
    usable: bool,
    asked: bool,
) -> (FollowStatus, bool) {
    if !usable {
        f.pause_released();
        return (f.status(), true);
    }
    if asked {
        f.set_braking(true);
        if f.can_pause(ctx) {
            f.pause(ctx);
            return (f.status(), true);
        }
    } else if f.braking() {
        // the asker gave up (or was served by someone else): go on
        f.set_braking(false);
    }
    (f.tick(ctx), false)
}

impl Bot {
    /// A walk's follower paused (the keys are released, by the pause or by the hand-over):
    /// hands the controls over, waits to get them back, then plans from where the bot stands
    /// (the follower keeps its bans and what it learned). A death, a teleport (with
    /// [`crate::Ext::interrupt_on_teleport`]) or a respawn meanwhile fails the walk, as the
    /// follower would have.
    async fn resume_walk(&self, h: &Hold, f: &mut Follower, mark: Mark) -> Result<(), Error> {
        let respawns = self.respawns();
        h.regain().await?;
        self.check(mark)?;
        if self.respawns() != respawns {
            return Err(Error::Teleported);
        }
        f.set_braking(false);
        f.resume();
        Ok(())
    }

    /// Walks to `goal` along a path planned by [`ghast_pathfinder`] with the default
    /// [`Config`] (sprinting, gap jumps, swimming, ladders; no digging or placing) and
    /// followed by its [`Follower`]: every plan is first run through the vanilla-exact
    /// physics, moves the simulation fails are planned around, and the follower replans when
    /// it gets stuck or leaves the path.
    ///
    /// Fails with [`Error::NoPath`] when no path exists (or the start is not loaded or no
    /// place to stand; [`Bot::goto_follower`] tells which, and counts the planning work),
    /// [`Error::Stuck`] after too many replans, [`Error::Timeout`] when the player stays in a
    /// vehicle, asleep or in a container window longer than
    /// [`FollowConfig::max_busy_ticks`] (the bot waits meanwhile), and the usual interrupts
    /// (teleport / death,
    /// see [`crate::Ext::interrupt_on_teleport`]; a respawn or dimension change without a
    /// death fails with [`Error::Teleported`] even with that off, as the goal's coordinates
    /// may mean another place now). Unloaded terrain is never treated as air:
    /// a goal beyond it is approached through partial paths. Dropping the future releases
    /// the keys.
    ///
    /// A long plan is spread over several ticks (by default at most 2000 nodes and 5 ms of
    /// planning per tick, see [`FollowConfig::budget`]); the bot stands still meanwhile and
    /// the client keeps sending its movement packet every tick.
    ///
    /// With plugins, an owner of a higher priority that asks for the keys, the look or the
    /// hands gets them once the bot stands safely (the follower brakes for that, e.g. on a
    /// long bridge); the walk then goes on from where the bot stands, keeping what the
    /// follower learned. The time paused counts toward none of the follower's limits. The
    /// walk takes the hands only when its planner may click doors, dig or place: with
    /// [`Config::with_doors`]`(false)` and neither digging nor placing it leaves them to other
    /// owners and keeps walking while one uses them.
    ///
    /// [`Bot::walk`] tells the path and how far the bot is, from any other task.
    ///
    /// ```no_run
    /// use ghast_ext::pathfinder::Goal;
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// bot.goto(Goal::Block([20, 64, -5])).await?;
    /// bot.goto(Goal::Near { pos: [0, 64, 0], radius: 3.0 }).await?;
    /// # Ok(()) }
    /// ```
    pub async fn goto(&self, goal: Goal) -> Result<(), Error> {
        let follower = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
        self.goto_with(follower, goal).await
    }

    /// [`Bot::goto`] with a configured [`Follower`] (planner options such as digging or
    /// placing, controller options, replan budget).
    ///
    /// ```no_run
    /// use ghast_ext::pathfinder::{Config, DigCost, FollowConfig, Follower, Goal, Pathfinder};
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// let pf = Pathfinder::new(Config::default().with_dig(Some(DigCost::default())));
    /// let follower = Follower::new(pf, FollowConfig::default());
    /// bot.goto_with(follower, Goal::Xz { x: 100, z: 40 }).await?;
    /// # Ok(()) }
    /// ```
    pub async fn goto_with(&self, follower: Follower, goal: Goal) -> Result<(), Error> {
        let mark = self.mark();
        let follower = self.goto_follower(follower, goal).await?;
        match follower.status() {
            FollowStatus::Failed(FollowError::Plan(e)) => {
                log::debug!("goto: {e}");
                Err(Error::NoPath)
            }
            // A death, a respawn or a dimension change: the follower stops in the same tick,
            // before the helper's own interrupt check sees it.
            FollowStatus::Failed(FollowError::Interrupted) => {
                self.check_alive(mark)?;
                Err(Error::Teleported)
            }
            // At the end but unable to stand precisely enough for the goal, no other end:
            // reported as no path, as before the follower named it.
            FollowStatus::Failed(FollowError::CannotCentre) => {
                log::debug!("goto: {}", FollowError::CannotCentre);
                Err(Error::NoPath)
            }
            // Riding, asleep or in a container window for too long.
            FollowStatus::Failed(FollowError::Busy) => Err(Error::Timeout),
            FollowStatus::Failed(_) => Err(Error::Stuck),
            _ => Ok(()),
        }
    }

    /// [`Bot::goto_with`] that hands the [`Follower`] back once it arrived or failed: its
    /// [`Follower::status`] tells why it failed (for example
    /// [`ghast_pathfinder::PlanError::StartBlocked`] or
    /// [`ghast_pathfinder::PlanError::StartUnknown`], which [`Bot::goto`] reports as
    /// [`Error::NoPath`]), and [`Follower::stats`] counts its plans, replans, expanded nodes,
    /// planning ticks and path steps; [`Follower::path`] is the last path followed.
    ///
    /// Fails only with the usual interrupts (teleport / death / disconnect); dropping the
    /// future releases the keys.
    ///
    /// ```no_run
    /// use ghast_ext::pathfinder::{
    ///     Config, FollowConfig, FollowError, FollowStatus, Follower, Goal, Pathfinder,
    /// };
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// let f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
    /// let f = bot.goto_follower(f, Goal::Block([20, 64, -5])).await?;
    /// if let FollowStatus::Failed(FollowError::Plan(e)) = f.status() {
    ///     println!("no path: {e}");
    /// }
    /// println!("{:?}", f.stats());
    /// # Ok(()) }
    /// ```
    pub async fn goto_follower(&self, follower: Follower, goal: Goal) -> Result<Follower, Error> {
        let mark = self.mark();
        // every tick is checked by the follower, whatever task called
        self.every_tick(move |bot| async move { bot.goto_in(follower, goal, mark).await })
            .await
    }

    async fn goto_in(
        &self,
        mut follower: Follower,
        goal: Goal,
        mark: Mark,
    ) -> Result<Follower, Error> {
        let h = self.hold(walk_controls(&follower)).await?;
        let mut release = release_walk(&h);
        let mut track = Track::new(self, goal.clone(), None);
        follower.goto(goal);
        loop {
            let asked = h.asked();
            let (f, status, paused) = h
                .with_usable(move |ctx, usable| {
                    let mut f = follower;
                    let (s, paused) = walk_tick(&mut f, ctx, usable, asked);
                    (f, s, paused)
                })
                .await?;
            follower = f;
            if paused {
                track.update(&follower);
                self.resume_walk(&h, &mut follower, mark).await?;
                continue;
            }
            match status {
                FollowStatus::Arrived => {
                    release.disarm();
                    return Ok(follower);
                }
                FollowStatus::Failed(_) => return Ok(follower),
                _ => {}
            }
            track.update(&follower);
            self.next_tick().await;
            self.check(mark)?;
        }
    }

    /// Follows entity `id` along planned paths (the planner and follower of [`Bot::goto`]),
    /// staying within `range` blocks of it: through mazes, over gaps, around walls (unlike
    /// [`Bot::follow_straight`], which walks in a straight line). The bot plans again when the entity
    /// has moved more than `range` (at least 2) blocks from where the current path goes, at
    /// most one plan at a time; within range it stands and looks at the entity. When the
    /// entity is out of reach (flying, across a gap too wide), the bot walks to the reachable
    /// block closest to it and waits there until the entity moves. After any other failure (a
    /// ride or an open window for too long, a way that was held up) it tries again after three
    /// seconds, then after twice as long each time, a minute at most.
    ///
    /// Runs until the entity is gone ([`Error::NoSuchEntity`]) or the task is cancelled (e.g.
    /// with [`Bot::timeout`] or [`crate::JoinHandle::abort`]); a respawn while it is paused for
    /// another owner fails it with [`Error::Teleported`], like [`Bot::goto`]. Needs
    /// [`ghast_client::Interests::ENTITIES`]. Dropping the future releases the keys.
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// if let Some(p) = bot.player("Steve").await? {
    ///     let _ = bot.timeout(20 * 60, bot.follow_path(p.id, 2.0)).await; // one minute
    /// }
    /// # Ok(()) }
    /// ```
    pub async fn follow_path(&self, id: i32, range: f64) -> Result<(), Error> {
        let follower = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
        self.follow_path_with(follower, id, range).await
    }

    /// [`Bot::follow_path`] with a configured [`Follower`].
    pub async fn follow_path_with(
        &self,
        follower: Follower,
        id: i32,
        range: f64,
    ) -> Result<(), Error> {
        let mark = self.mark();
        self.every_tick(
            move |bot| async move { bot.follow_path_in(follower, id, range, mark).await },
        )
        .await
    }

    async fn follow_path_in(
        &self,
        follower: Follower,
        id: i32,
        range: f64,
        mark: Mark,
    ) -> Result<(), Error> {
        let h = self.hold(walk_controls(&follower)).await?;
        let _release = release_walk(&h);
        let mut chase = Chase {
            follower,
            target: None,
            failed_at: None,
            again_at: None,
            pause: Pause::FIRST,
            seen_at: None,
        };
        let mut track = None;
        let retarget = (range.ceil() as i32).max(2);
        loop {
            let asked = h.asked();
            let paused;
            (chase, paused) = h
                .with_usable(move |ctx, usable| -> Result<(Chase, bool), Error> {
                    let mut c = chase;
                    // another owner asked (or took the controls): pause at a safe moment
                    if !usable {
                        c.follower.pause_released();
                        return Ok((c, true));
                    }
                    if asked {
                        c.follower.set_braking(true);
                        if c.follower.can_pause(ctx) {
                            c.follower.pause(ctx);
                            return Ok((c, true));
                        }
                    } else if c.follower.braking() {
                        c.follower.set_braking(false);
                    }
                    let e = crate::find::entity_info(ctx, id).ok_or(Error::NoSuchEntity(id))?;
                    let goal_block = feet_block(e.pos);
                    c.seen_at = Some(goal_block);
                    let me = ctx.pose().pos;
                    let (dx, dy, dz) = (me.x - e.pos.x, me.y - e.pos.y, me.z - e.pos.z);
                    // Within range, or on a block the goal accepts (block centres).
                    let goal = Goal::Near {
                        pos: goal_block,
                        radius: range,
                    };
                    let near = (dx * dx + dy * dy + dz * dz).sqrt() <= range
                        || goal.is_reached(feet_block(me));
                    let moving = c.follower.status() == FollowStatus::Moving;
                    if near && !moving {
                        // Within range: watch it.
                        let (yaw, pitch) = crate::yaw_pitch(
                            ctx.eyes(ctx.pose()),
                            Vec3::new(e.pos.x, e.pos.y + 1.6, e.pos.z),
                        );
                        ctx.set_aim(yaw, pitch);
                        c.target = None;
                        return Ok((c, false));
                    }
                    let stale = c
                        .target
                        .is_none_or(|t| blocks_apart(t, goal_block) > retarget);
                    let waiting = c
                        .failed_at
                        .is_some_and(|f| blocks_apart(f, goal_block) <= 1)
                        && c.again_at.is_none_or(|t| ctx.tick() < t);
                    if stale
                        && !waiting
                        && (!c.follower.is_planning() || c.target.is_none())
                        && (!near || c.target.is_none())
                    {
                        // Keeps walking the move under way when the target moved.
                        c.follower.retarget(goal);
                        c.target = Some(goal_block);
                        c.failed_at = None;
                    }
                    if c.follower.status() == FollowStatus::Moving {
                        match c.follower.tick(ctx) {
                            FollowStatus::Failed(err) => {
                                c.failed_at = Some(goal_block);
                                c.target = None;
                                // No way at all, or none but for the moves that failed on this
                                // one (held up by a crowd, set back): those may be free again.
                                let s = c.follower.stats();
                                let out_of_reach = err == FollowError::Plan(PlanError::NoPath)
                                    && s.replans == 0
                                    && s.pushed_replans == 0;
                                if c.pause.is_first() && !out_of_reach {
                                    log::warn!(
                                        "follow_path of entity {id}: {err}; trying again after \
                                         longer and longer pauses"
                                    );
                                } else {
                                    log::debug!("follow_path: {err}");
                                }
                                c.again_at = (!out_of_reach).then(|| ctx.tick() + c.pause.take());
                            }
                            FollowStatus::Arrived => {
                                c.target = None;
                                c.pause = Pause::FIRST;
                            }
                            _ => {}
                        }
                    }
                    Ok((c, false))
                })
                .await??;
            if let Some(pos) = chase.seen_at {
                let goal = Goal::Near { pos, radius: range };
                let track = track.get_or_insert_with(|| Track::new(self, goal.clone(), Some(id)));
                track.aim(goal, pos[1]);
                track.update(&chase.follower);
            }
            if paused {
                // hand over, wait to get the controls back, plan from where the bot stands
                // (a death, a teleport or a respawn meanwhile fails the chase, as in goto)
                self.resume_walk(&h, &mut chase.follower, mark).await?;
                continue;
            }
            self.next_tick().await;
            self.check(mark)?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Pause;

    #[test]
    fn the_pause_between_tries_grows() {
        let mut p = Pause::FIRST;
        assert!(p.is_first());
        let ticks: Vec<u64> = (0..7).map(|_| p.take()).collect();
        assert_eq!(ticks, [60, 120, 240, 480, 960, 1200, 1200]);
        assert!(!p.is_first());
    }
}
