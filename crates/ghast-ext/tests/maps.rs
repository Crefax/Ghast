//! Map items through `ghast-ext` against the 1.8 fake server (`support`): the held map's id,
//! waiting for its data, and reading it; a map in an item frame.

mod support;

use ghast_client::{BlockPos, Face, Interests, SessionEnd};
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

/// A map on a wall: `/frame` spawns an item frame showing map 5 and sends the map's data
/// half a second later; `framed_maps` lists the frame, `wait_for_framed_map` waits for the
/// pixels.
#[tokio::test]
async fn framed_map_list_and_wait() {
    let mut ext = Ext::new(|bot| async move {
        assert!(bot.framed_maps().await?.is_empty());
        bot.chat("/frame");
        let frame = loop {
            if let Some(f) = bot.framed_maps().await?.first().copied() {
                break f;
            }
            bot.wait_ticks(1).await;
        };
        assert_eq!(frame.entity_id, 950);
        assert_eq!(frame.block, BlockPos::new(1, 65, 2));
        assert_eq!(frame.facing, Face::South);
        assert_eq!(
            (frame.map_id, frame.rotation, frame.quarter_turns()),
            (5, 6, 2)
        );
        // Entity 951 is no frame; frame 950's pixels arrive.
        assert!(matches!(
            bot.wait_for_framed_map(951, 2).await,
            Err(Error::Timeout)
        ));
        let (f, map) = bot.wait_for_framed_map(950, 60).await?;
        assert_eq!(f, frame);
        assert_eq!((map.id(), map.color_at(0, 0)), (5, Some(0x22)));
        Ok(())
    })
    .interests(Interests::CHAT | Interests::ENTITIES | Interests::MAPS);
    let (end, _log) = support::run(Setup::flat(), &mut ext, 20).await;
    match ext.result() {
        Some(Ok(())) => {}
        other => panic!("main task: {other:?}"),
    }
    assert!(matches!(end, SessionEnd::Quit(_)), "{end:?}");
}
