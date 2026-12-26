//! The engine replays of the 26.4 oracle goldens (`tests/golden/26.4/`): the shared replays
//! (`modern.rs`) with the 26.4 modules.

pub(super) use super::tests::*;
pub(super) use super::*;
pub(super) use crate::common::{EntityAction, JoinGame, Teleport};
pub(super) use crate::phys_golden::v261 as golden;
pub(super) use crate::sim::test_chunks::{v26_4 as chunk, v26_4_sections as chunk_sections};
pub(super) use crate::version::v26_4 as wire_row;
pub(super) use crate::version::v26_4::inv;
pub(super) use crate::version::{V26_4 as Marker, Wire26_4 as Wire};
pub(super) use ghast_data::v26_4 as data;
pub(super) use ghast_protocol::RawPacket;
pub(super) use ghast_protocol::v26_4 as proto;
pub(super) type ModernSim = crate::sim::Sim264;
pub(super) const GAME: GameVersion = GameVersion::V26_4;
pub(super) const INVENTORY: ghast_inventory::Version = ghast_inventory::Version::V26_4;
pub(super) const GOLDEN: &str = "26.4";

/// A component patch with one `enchantments` component (its body).
pub(super) fn enchantments_patch(body: &[u8]) -> ghast_protocol::types::slot::v775::ComponentPatch {
    let id = ghast_inventory::modern::component_id(INVENTORY, "enchantments").unwrap();
    ghast_protocol::types::slot::v775::ComponentPatch::from_parts_778(&[(id, body)], &[])
}

#[allow(clippy::duplicate_mod)]
#[path = "modern.rs"]
mod replays;

#[allow(clippy::duplicate_mod)]
#[path = "modern_dig.rs"]
mod held_dig;

#[allow(clippy::duplicate_mod)]
#[path = "modern_clicks.rs"]
mod entity_clicks;

#[allow(clippy::duplicate_mod)]
#[path = "modern_nonliving.rs"]
mod nonliving;

/// `edit_book` without a title (Done) leaves the pages in the held book as 26.4's
/// `writable_book_content`, on 26.4 and on 26.4.1 (whose component ids are 26.4's); signing
/// leaves the held book to the server.
#[test]
fn a_written_book_holds_the_component_of_26_4() {
    let ty = ghast_inventory::modern::component_id(INVENTORY, "writable_book_content").unwrap();
    let book = data::Item::from_name("writable_book").unwrap().id();
    for v in [GameVersion::V26_4, GameVersion::V26_4_1] {
        let mut e = engine(v);
        join(&mut e);
        let stack = ghast_inventory::Stack::new(i32::from(book), 1, 0);
        e.core.inv.set_hand(false, Some(stack));
        let mut edit = |pages: &[&str], title: Option<&str>| {
            let mut r = None;
            e.note_inbound(Instant::now());
            e.tick(
                &mut Script(|ctx: &mut TickContext<'_>| {
                    r = Some(ctx.edit_book(false, pages, title));
                }),
                Instant::now(),
            );
            assert_eq!(r, Some(Ok(())), "{v}");
            e.core.inv.held().cloned().unwrap()
        };
        let held = edit(&["Hi"], None);
        let c = held.components().expect("components");
        assert_eq!(c.protocol(), 778, "{v}");
        // one page: the length, the text, no filtered text
        assert_eq!(c.get(ty).as_deref(), Some(&b"\x01\x02Hi\x00"[..]), "{v}");
        assert_eq!(edit(&["Signed"], Some("T")), held, "{v}");
    }
}

/// The idle slime and bed drops (6 – 30 blocks, the bounce tail to its end, incl. the 20-block
/// drop's sub-threshold landing that sends only `flying(on_ground)`) through the whole engine:
/// every packet equals the real 26.4 client's.
#[test]
fn restitution_drops_through_the_engine() {
    let mut hand: Vec<String> = (6..=30)
        .step_by(2)
        .map(|h| format!("slime_drop_{h}_long"))
        .collect();
    hand.push("slime_drop_20_drift".into());
    hand.push("bed_drop_20_long".into());
    let hand: Vec<&str> = hand.iter().map(String::as_str).collect();
    let (cases, _) = replays::ext_replay_with("scenarios.jsonl.gz", &hand, false);
    assert_eq!(cases, hand.len());
}
