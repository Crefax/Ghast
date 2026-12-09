//! Lab tool: click prediction and click hashes against a live vanilla 26.3 server.
//!
//! ```text
//! cargo run --release -p ghast-inventory --example live_clicks_26_3 -- 127.0.0.1:25565 [name] [capture.bin.zz]
//! ```
//!
//! With a capture path, the configuration registries, the inventory packets of both directions
//! and nothing else are written there (record format of `ghast-protocol/examples/login_26_3.rs`);
//! `MENUS=1` captures are replayed by `tests/menus_26_3.rs`.
//!
//! Logs in offline, waits for the console to give the player items (see `lab` notes in the
//! crate README), then runs click steps in window 0 and in a chest next to the player. After
//! each click the server sends `container_set_slot` / `set_cursor_item` only for slots whose
//! hash differs from its own result, so every correction it sends is a misprediction or a hash
//! ghast got wrong; the step's line reports them.

use ghast_inventory::Version;
use ghast_protocol::v26_3 as proto;

const V: Version = Version::V26_3;
const PROTOCOL: i32 = 777;
/// `minecraft:villager` in the 26.3 entity type registry.
const VILLAGER: i32 = 143;

include!("common/live_clicks_modern.rs");
include!("common/login_775.rs");

/// 26.3 has no serverbound swing packet (the arm swing is not sent).
fn swing(_: &mut Conn) {}

/// 26.3 answers a teleport with one confirm that carries the pose the player took.
fn confirm_teleport(c: &mut Conn, pos: &cb::Position) {
    c.send(&sb::TeleportConfirm {
        teleport_id: pos.teleport_id,
        x: pos.x,
        y: pos.y,
        z: pos.z,
        yaw: pos.yaw,
        pitch: pos.pitch,
    });
}
