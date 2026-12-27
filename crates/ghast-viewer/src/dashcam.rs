//! Dash cam: the last minutes are always in memory, and [`DashCam::clip`] (the app decides when,
//! e.g. a player came near) puts them on disk as a recording with a little more after it.
//!
//! A recording must start with HELLO, the snapshot and the columns, so the buffer is a chain of
//! overlapping in-memory [`FeedRecorder`]s: a new segment every `every`, each dropped `life` after
//! it began. The oldest live segment therefore reaches back at least `life − every`; at most
//! `life / every` run at once. A clip spills the oldest one to `<dir>/<name>.rec` and lets it run
//! `after` longer (another clip meanwhile extends it). While `active()` is false (not in a world,
//! the bot paused) no segment runs.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::Viewer;
use crate::record::{FeedRecorder, lock, prune_recordings};

/// Dash cam options.
#[non_exhaustive]
pub struct DashCamOptions {
    /// A new segment this often (default 2 min).
    pub every: Duration,
    /// A segment lives this long (default 4 min).
    pub life: Duration,
    /// A clip goes on this long after the trigger (default 1 min).
    pub after: Duration,
    /// Folder limits applied after each clip.
    pub max_bytes: u64,
    pub max_age: Duration,
    /// Buffer only while this holds.
    pub active: Box<dyn Fn() -> bool + Send + Sync>,
}

impl Default for DashCamOptions {
    fn default() -> Self {
        DashCamOptions {
            every: Duration::from_secs(120),
            life: Duration::from_secs(240),
            after: Duration::from_secs(60),
            max_bytes: 512 << 20,
            max_age: Duration::from_secs(14 * 86_400),
            active: Box::new(|| true),
        }
    }
}

impl DashCamOptions {
    /// How often a new segment starts.
    #[must_use]
    pub fn every(mut self, every: Duration) -> Self {
        self.every = every;
        self
    }

    /// How long a segment lives.
    #[must_use]
    pub fn life(mut self, life: Duration) -> Self {
        self.life = life;
        self
    }

    /// How long a clip goes on after the trigger.
    #[must_use]
    pub fn after(mut self, after: Duration) -> Self {
        self.after = after;
        self
    }

    /// The folder limit in bytes, applied after each clip.
    #[must_use]
    pub fn max_bytes(mut self, max_bytes: u64) -> Self {
        self.max_bytes = max_bytes;
        self
    }

    /// The age limit of the recordings in the folder, applied after each clip.
    #[must_use]
    pub fn max_age(mut self, max_age: Duration) -> Self {
        self.max_age = max_age;
        self
    }

    /// Buffer only while `active` holds.
    #[must_use]
    pub fn active(mut self, active: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        self.active = Box::new(active);
        self
    }
}

struct Clip {
    rec: FeedRecorder,
    until: Instant,
}

struct State {
    segments: Vec<(FeedRecorder, Instant)>,
    clip: Option<Clip>,
    /// The threads that finish clips.
    ending: Vec<JoinHandle<()>>,
    stopped: bool,
}

/// See the module docs. Needs a tokio runtime (a task checks the segments every second).
pub struct DashCam {
    viewer: Viewer,
    dir: PathBuf,
    opts: DashCamOptions,
    state: Mutex<State>,
    /// Held while a clip goes to disk; taken before `state`.
    clipping: Mutex<()>,
}

impl DashCam {
    /// Starts buffering `viewer`'s stream.
    pub fn start(viewer: &Viewer, dir: impl Into<PathBuf>, opts: DashCamOptions) -> Arc<DashCam> {
        let cam = Arc::new(DashCam {
            viewer: viewer.clone(),
            dir: dir.into(),
            opts,
            state: Mutex::new(State {
                segments: Vec::new(),
                clip: None,
                ending: Vec::new(),
                stopped: false,
            }),
            clipping: Mutex::new(()),
        });
        let weak = Arc::downgrade(&cam);
        tokio::spawn(async move {
            let mut t = tokio::time::interval(Duration::from_secs(1));
            loop {
                t.tick().await;
                let Some(cam) = weak.upgrade() else { break };
                if !cam.check(Instant::now()) {
                    break;
                }
            }
        });
        cam
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// Segments buffering now.
    #[must_use]
    pub fn buffering(&self) -> usize {
        self.lock().segments.len()
    }

    /// One check (the task calls it every second); false once stopped.
    pub fn check(&self, now: Instant) -> bool {
        let mut g = self.lock();
        if g.stopped {
            return false;
        }
        if g.clip
            .as_ref()
            .is_some_and(|c| now >= c.until || !c.rec.running())
            && let Some(c) = g.clip.take()
        {
            self.end_clip(&mut g, c);
        }
        if !(self.opts.active)() {
            g.segments.clear();
        } else {
            // (one that got too big ended by itself)
            g.segments
                .retain(|(r, at)| now.duration_since(*at) < self.opts.life && r.running());
            let need = g
                .segments
                .last()
                .is_none_or(|(_, at)| now.duration_since(*at) >= self.opts.every);
            if need {
                let rec = FeedRecorder::in_memory(&self.viewer, &self.dir);
                g.segments.push((rec, now));
            }
        }
        true
    }

    /// Keeps what the buffer holds (from its oldest segment on) plus `after`. Returns the
    /// recording's name once the buffer is on disk, `None` when nothing was buffering or it could
    /// not be written (the disk is full).
    pub fn clip(&self, note: &str) -> Option<String> {
        let now = Instant::now();
        // (another trigger meanwhile waits here, then extends the clip)
        let _one = lock(&self.clipping);
        let (rec, at) = {
            let mut g = self.lock();
            if g.stopped {
                return None;
            }
            if let Some(c) = g.clip.as_mut()
                && c.rec.running()
            {
                c.until = c.until.max(now + self.opts.after);
                return Some(c.rec.meta().name);
            }
            g.segments.retain(|(r, _)| r.running());
            if g.segments.is_empty() {
                // nothing buffered yet (buffering just began): record from now on
                if !(self.opts.active)() {
                    return None;
                }
                (FeedRecorder::in_memory(&self.viewer, &self.dir), now)
            } else {
                g.segments.remove(0)
            }
        };
        // (without the lock from here on: the task needs it every second)
        self.folder().prune(None);
        let name = rec.spill(Some(note));
        if name.is_empty() {
            return None;
        }
        log::info!(
            "[dashcam] {name} kept ({note}): {} s before, {} s after",
            now.duration_since(at).as_secs(),
            self.opts.after.as_secs()
        );
        let until = now + self.opts.after;
        // (one that ended by itself and that no check has seen)
        let mut g = self.lock();
        if let Some(c) = g.clip.replace(Clip { rec, until }) {
            self.end_clip(&mut g, c);
        }
        Some(name)
    }

    /// Stops buffering and finishes a running clip: its file is complete when this returns.
    pub fn stop(&self) {
        {
            let mut g = self.lock();
            g.stopped = true;
            g.segments.clear();
        }
        // (a clip being written is there after this)
        let _one = lock(&self.clipping);
        let clip = self.lock().clip.take();
        if let Some(c) = clip {
            self.folder().end_clip(c);
        }
        let ending = std::mem::take(&mut self.lock().ending);
        for t in ending {
            let _ = t.join();
        }
    }

    fn folder(&self) -> Folder {
        Folder {
            dir: self.dir.clone(),
            max_bytes: self.opts.max_bytes,
            max_age: self.opts.max_age,
        }
    }

    /// Ends a clip on a thread of its own: that waits for the disk.
    fn end_clip(&self, g: &mut State, c: Clip) {
        let folder = self.folder();
        let run = std::thread::Builder::new()
            .name("viewer-clip".into())
            .spawn(move || folder.end_clip(c));
        g.ending.retain(|t| !t.is_finished());
        // (no thread: dropping the clip ended it here)
        g.ending.extend(run.ok());
    }
}

/// Where the clips go, and how much of them stays.
struct Folder {
    dir: PathBuf,
    max_bytes: u64,
    max_age: Duration,
}

impl Folder {
    fn end_clip(&self, mut c: Clip) {
        let m = c.rec.stop();
        log::info!(
            "[dashcam] {} ended: {:.0} s, {:.2} MB",
            m.name,
            (m.end.unwrap_or(m.start) - m.start) / 1000.0,
            m.bytes as f64 / 1_048_576.0
        );
        self.prune(Some(&m.name));
    }

    fn prune(&self, keep: Option<&str>) {
        let gone = prune_recordings(&self.dir, self.max_bytes, self.max_age, keep);
        if !gone.is_empty() {
            log::info!("[dashcam] removed old recordings: {}", gone.join(", "));
        }
    }
}

impl Drop for DashCam {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::list_recordings;
    use crate::record::tests::{Faults, frame, numbers, returns};

    /// Nothing the dash cam's task does waits for the disk: not the end of a clip, and not a
    /// clip that is being written by another thread. `stop` does.
    #[tokio::test]
    async fn a_stuck_disk_does_not_hold_the_task() {
        let dir = std::env::temp_dir().join(format!("ghast-dashcam-stuck-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let viewer = Viewer::new_inline(crate::ViewerConfig::new("Bot"));
        let cam = DashCam::start(&viewer, &dir, DashCamOptions::default());
        let t = Instant::now();
        cam.check(t);
        (0..50).for_each(|i| frame(&viewer, i));
        let faults = Faults::of(&dir);
        std::thread::scope(|s| {
            let stuck = faults.stick();
            let clip = s.spawn(|| cam.clip("one"));
            std::thread::sleep(Duration::from_millis(200));
            let during = returns(s, || cam.check(t + Duration::from_secs(1)));
            drop(stuck);
            let name = clip.join().unwrap().unwrap();
            assert_eq!(cam.clip("again"), Some(name.clone()));

            let stuck = faults.stick();
            let end = returns(s, || cam.check(t + Duration::from_secs(300)));
            assert!(cam.lock().clip.is_none());
            let stopping = s.spawn(|| cam.stop());
            std::thread::sleep(Duration::from_millis(200));
            let waits = !stopping.is_finished();
            drop(stuck);
            stopping.join().unwrap();
            assert!(during && end && waits, "{during} {end} {waits}");
            let list = list_recordings(&dir);
            assert_eq!(list.len(), 1);
            assert_eq!(
                (&list[0].name, list[0].note.as_deref()),
                (&name, Some("one"))
            );
            assert!(list[0].end.is_some());
            assert_eq!(numbers(&dir, &name), (0..50).collect::<Vec<_>>());
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_clip_that_does_not_fit_on_the_disk_is_none() {
        let dir = std::env::temp_dir().join(format!("ghast-dashcam-full-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let viewer = Viewer::new_inline(crate::ViewerConfig::new("Bot"));
        let cam = DashCam::start(&viewer, &dir, DashCamOptions::default());
        cam.check(Instant::now());
        (0..50).for_each(|i| frame(&viewer, i));
        Faults::of(&dir).fill(true);
        assert_eq!(cam.clip("one"), None);
        assert!(list_recordings(&dir).is_empty());
        cam.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A segment that ended by itself (too big) is no use for a clip, the next one is.
    #[tokio::test]
    async fn a_clip_skips_segments_that_ended() {
        let dir = std::env::temp_dir().join(format!("ghast-dashcam-ended-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let viewer = Viewer::new_inline(crate::ViewerConfig::new("Bot"));
        let cam = DashCam::start(&viewer, &dir, DashCamOptions::default());
        let t = Instant::now();
        cam.check(t);
        cam.check(t + Duration::from_secs(120));
        assert_eq!(cam.buffering(), 2);
        cam.lock().segments[0].0.end();
        assert!(cam.clip("test").is_some());
        cam.stop();

        // the check replaces an ended one at once
        let cam = DashCam::start(&viewer, &dir, DashCamOptions::default());
        cam.check(t);
        cam.lock().segments[0].0.end();
        cam.check(t + Duration::from_secs(1));
        assert_eq!(cam.buffering(), 1);
        assert!(cam.lock().segments[0].0.running());
        cam.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
