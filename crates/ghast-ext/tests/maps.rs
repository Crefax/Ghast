//! Map items through `ghast-ext` against the 1.8 fake server (`support`): the held map's id,
//! waiting for its data, and reading it.

mod support;

use ghast_client::{Interests, SessionEnd};
use ghast_ext::{Error, Ext};
use support::Setup;

/// 1.8 `filled_map` (its damage, 0 here, is the map id).
const FILLED_MAP: i16 = 358;

#[tokio::test]
async fn held_map_wait_and_read() {
    let mut ext = Ext::new(|bot| async move {
        assert_eq!(bot.held_map_id().await?, Some(0));
        // No data yet: the wait times out, the readers say nothing.
        assert!(matches!(bot.wait_for_map(0, 2).await, Err(Error::Timeout)));
        assert!(bot.held_map().await?.is_none());
        bot.chat("/map");
        let map = bot.wait_for_map(0, 40).await?;
        assert_eq!(map.id(), 0);
        assert_eq!(map.scale(), 1);
        assert_eq!(map.color_at(3, 4), Some(0x1a));
        assert_eq!(map.color_at(4, 4), Some(0x1b));
        assert_eq!(map.colors().iter().filter(|&&c| c != 0).count(), 2);
        let d = &map.decorations()[0];
        assert_eq!((d.kind, d.rotation, d.x, d.z), (1, 2, -4, 6));
        assert_eq!(d.kind_name, None, "1.8.9 icon types have no names");
        assert_eq!(bot.held_map().await?.as_ref(), Some(&map));
        assert_eq!(bot.map(0).await?.as_ref(), Some(&map));
        assert!(bot.map(1).await?.is_none());
        Ok(())
    })
    .interests(Interests::CHAT | Interests::MAPS);
    let (end, _log) = support::run(Setup::flat().item(36, FILLED_MAP, 1), &mut ext, 20).await;
    match ext.result() {
        Some(Ok(())) => {}
        other => panic!("main task: {other:?}"),
    }
    assert!(matches!(end, SessionEnd::Quit(_)), "{end:?}");
}
