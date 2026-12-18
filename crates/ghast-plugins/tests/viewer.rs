//! The viewer as a plugin (ghast-viewer's feature `plugin`) against the in-process 1.8 fake
//! server: frames reach a page, the interests and raw packets change while it watches, and
//! the page learns when the session ends.

mod support;

use std::sync::{Arc, Mutex};

use bytes::Bytes;
use ghast_client::{GameVersion, Interests};
use ghast_ext::{Ext, Plugin};
use ghast_viewer::protocol::{messages, s};
use ghast_viewer::stream::Out;
use ghast_viewer::{EntityTracking, Viewer, ViewerConfig};
use support::Setup;

/// A page that keeps what it receives.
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
    /// The message types received so far, then cleared.
    fn take(&self) -> Vec<u8> {
        let frames = std::mem::take(&mut *self.0.lock().unwrap());
        frames
            .iter()
            .flat_map(|f| messages(f).map(|m| m.unwrap().ty).collect::<Vec<_>>())
            .collect()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn frames_arrive_and_interests_follow_the_page() {
    let viewer = Viewer::new_inline(
        ViewerConfig::new("Eater")
            .view_distance(2)
            .entities(EntityTracking::WhileWatched),
    );
    let cap = Capture::default();
    let shared = cap.clone();
    let mut ext = Ext::new(move |bot| {
        let page = shared.clone();
        main(bot, page)
    })
    .plugin(viewer.clone());
    support::run(Setup::flat(), &mut ext, 30).await;
    assert!(matches!(ext.result(), Some(Ok(()))), "{:?}", ext.result());
    assert!(
        !viewer.status().in_game,
        "the session end reached the viewer"
    );
    assert!(cap.take().contains(&s::STATE), "the page was told");
}

async fn main(bot: ghast_ext::Bot, page: Capture) -> Result<(), ghast_ext::Error> {
    {
        bot.wait_ticks(5).await;
        let v: Arc<Viewer> = bot.get::<Viewer>().expect("installed");
        let v18 = GameVersion::V1_8_9;
        let idle_raw = v.raw_packets(v18).len();
        assert!(!v.interests().contains(Interests::BLOCK_UPDATES));
        assert!(!v.interests().contains(Interests::ENTITIES));
        assert!(v.status().in_game, "fed while nobody watches");

        let id = v.hub().add(Box::new(page.clone()), "fp", 1 << 20, true);
        bot.wait_ticks(10).await;
        assert!(
            v.interests()
                .contains(Interests::BLOCK_UPDATES | Interests::ENTITIES)
        );
        assert!(
            v.raw_packets(v18).len() > idle_raw,
            "more raw packets while watched"
        );
        let types = page.take();
        for t in [s::HELLO, s::STATE, s::CHUNK, s::POSE] {
            assert!(types.contains(&t), "message {t} missing: {types:?}");
        }

        v.hub().remove(id, true);
        bot.wait_ticks(2).await;
        assert!(!v.interests().contains(Interests::BLOCK_UPDATES));
        assert_eq!(v.raw_packets(v18).len(), idle_raw);
        // a page again, to see the end of the session
        v.hub().add(Box::new(page.clone()), "fp", 1 << 20, true);
        bot.wait_ticks(2).await;
        page.take();
        Ok(())
    }
}
