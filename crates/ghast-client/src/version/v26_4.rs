//! Protocol 778 (26.4): the row of the modern wire layer (`modern.rs`, mounted below as `imp`) —
//! the protocol module, the tables and the inventory entry points of this version. Everything
//! else is shared with the other modern versions. The 26.3 deltas kept (no serverbound swing,
//! `punch` instead, the teleport answer with the pose) and the 26.4 ones: the login, the
//! command argument types and the explosion knockback through `add_entity_motion` (`delta`,
//! `modern_778.rs`), the player-action ids shifted by `CANCEL_USE_ITEM` (here).

use ghast_protocol::RawPacket;
#[cfg(test)]
use ghast_protocol::types::ByteString;

use super::GameVersion;

#[cfg(test)]
pub(crate) use ghast_data::v26_4 as data;
pub(crate) use ghast_protocol::v26_4 as proto;
pub(crate) use ghast_protocol::v26_4::V26_4 as Marker;
pub(crate) use ghast_world::v26_4 as world;

/// The run-time tag of this version.
pub(crate) const GAME: GameVersion = GameVersion::V26_4;
/// The field order of this version's team packet.
pub(crate) const TEAMS_LAYOUT: crate::teams::Layout = crate::teams::Layout::V26_2;
/// The inventory version.
pub(crate) const INVENTORY: ghast_inventory::Version = ghast_inventory::Version::V26_4;
/// Every play packet the inventory reads.
#[inline(always)]
pub(crate) fn inventory_packet_ids() -> &'static [i32] {
    ghast_inventory::modern::packet_ids(INVENTORY)
}
/// The oracle goldens of this version's wire (`tests/golden/<dir>/`).
#[cfg(test)]
pub(crate) const GOLDEN_DIR: &str = "26.4";
/// The world and movement of this version.
pub(crate) type Sim = crate::sim::Sim264;

// One body, mounted once per modern version (see CONTRIBUTING.md).
#[allow(clippy::duplicate_mod)]
#[path = "modern.rs"]
mod imp;
// The 26.4 wire deltas: the X25519 login with explicit connection option switches, the
// command argument types, the explosion without knockback.
#[path = "modern_778.rs"]
mod delta;

pub use imp::Wire;

/// The play login's `onlineMode`: the client prepares a chat session only then
/// (`ClientPacketListener.handleLogin`; 26.1 asked whether the connection is encrypted).
#[inline(always)]
pub(crate) fn login_online_mode(p: &proto::play::clientbound::Login) -> Option<bool> {
    Some(p.online_mode)
}

/// This version's modern item functions (`ghast_inventory::modern` with the version fixed).
pub(crate) mod inv {
    pub(crate) use ghast_inventory::modern::HashRegistries;
    #[cfg(test)]
    pub(crate) fn item_id(name: &str) -> Option<i32> {
        ghast_inventory::modern::item_id(super::INVENTORY, name)
    }
    #[cfg(test)]
    pub(crate) fn window_kind(menu: i32) -> Option<ghast_inventory::WindowKind> {
        ghast_inventory::modern::window_kind(super::INVENTORY, menu)
    }
}

// The inventory's entry points of this version (the shared body calls these).

pub(crate) fn inv_on_update_tags(inv: &mut ghast_inventory::Inventory, body: bytes::Bytes) {
    inv.on_update_tags_modern(body);
}

pub(crate) fn inv_on_registry_data(inv: &mut ghast_inventory::Inventory, body: bytes::Bytes) {
    inv.on_registry_data_modern(body);
}

pub(crate) fn inv_on_mount_screen(
    inv: &mut ghast_inventory::Inventory,
    window_id: i32,
    columns: i32,
    entity_type: i32,
    can_saddle: bool,
    can_body: bool,
) {
    inv.on_mount_screen_modern(window_id, columns, entity_type, can_saddle, can_body);
}

pub(crate) fn inv_apply_raw(
    inv: &mut ghast_inventory::Inventory,
    raw: &RawPacket,
) -> Result<(), ghast_protocol::DecodeError> {
    inv.apply_raw_modern(raw)
}

pub(crate) fn inv_take_creative_echo(
    inv: &mut ghast_inventory::Inventory,
) -> Vec<ghast_inventory::CreativePacket> {
    inv.take_creative_echo_modern()
}

pub(crate) fn inv_set_registries(inv: &mut ghast_inventory::Inventory, reg: inv::HashRegistries) {
    inv.set_registries_modern(reg);
}

pub(crate) fn inv_packet(
    o: &ghast_inventory::Outgoing,
    reg: &inv::HashRegistries,
) -> Option<proto::play::serverbound::ServerboundPlayPacket> {
    o.to_v26_4(reg)
}

pub(crate) fn inv_creative_packet(
    c: &ghast_inventory::CreativePacket,
) -> Option<proto::play::serverbound::ServerboundPlayPacket> {
    c.to_v26_4()
}

/// `ClientboundAnimatePacket.WAKE_UP` (0 since the swings have a packet of their own, 26.3).
pub(crate) const WAKE_UP_ANIMATION: u8 = 0;

/// The serverbound swing's packet id (26.3+: none).
#[cfg(test)]
pub(crate) const SWING_PACKET_ID: Option<i32> = None;

// The wire deltas the shared body asks the row for.

/// No serverbound swing since 26.3 (`LocalPlayer.swing` became `itemUsed` / the hand animation):
/// nothing is written.
#[inline(always)]
pub(crate) fn write_swing(
    enc: &mut ghast_protocol::FrameEncoder,
    off_hand: bool,
) -> Result<(), ghast_protocol::EncodeError> {
    let _ = (enc, off_hand);
    Ok(())
}

/// `ServerboundSpectatorActionPacket(OptionalInt)`: the attack key in spectator mode (the
/// entity id + 1, 0 for none).
pub(crate) fn write_spectate(
    enc: &mut ghast_protocol::FrameEncoder,
    entity: Option<i32>,
) -> Result<(), ghast_protocol::EncodeError> {
    enc.write_packet(&proto::play::serverbound::SpectatorAction {
        spectate_entity_id: entity.map_or(0, |e| e.wrapping_add(1)),
    })
}

/// `punch` (`ServerboundPunchPacket.INSTANCE`, no payload).
#[inline(always)]
pub(crate) fn write_punch(
    enc: &mut ghast_protocol::FrameEncoder,
) -> Result<(), ghast_protocol::EncodeError> {
    enc.write_packet(&proto::play::serverbound::Punch {})
}

/// `ClientboundOpenSignEditorPacket(pos, SignTextSlot)`: the side as a var-int id (0 back,
/// 1 front; an unknown id reads as back, `ByIdMap.OutOfBoundsStrategy.ZERO`).
pub(crate) fn decode_open_sign(
    raw: &RawPacket,
) -> Result<crate::sign::SignEditor, ghast_protocol::DecodeError> {
    use proto::play::clientbound as cb;
    let p: cb::OpenSignEntity = raw.decode_as()?;
    Ok(crate::sign::SignEditor::new(
        p.location,
        p.side == cb::OpenSignEntitySide::FRONT,
    ))
}

/// `ServerboundSignUpdatePacket(pos, lines, SignTextSlot)`: the side after the lines.
pub(crate) fn write_update_sign(
    enc: &mut ghast_protocol::FrameEncoder,
    pos: ghast_protocol::BlockPos,
    front: bool,
    lines: &[String; 4],
) -> Result<(), ghast_protocol::EncodeError> {
    use proto::play::serverbound as sb;
    enc.write_packet(&sb::UpdateSign {
        location: pos,
        text1: ghast_protocol::types::ByteString::from(lines[0].as_str()),
        text2: ghast_protocol::types::ByteString::from(lines[1].as_str()),
        text3: ghast_protocol::types::ByteString::from(lines[2].as_str()),
        text4: ghast_protocol::types::ByteString::from(lines[3].as_str()),
        side: if front {
            sb::UpdateSignSide::FRONT
        } else {
            sb::UpdateSignSide::BACK
        },
    })
}

/// The player-action status number (`ServerboundPlayerActionPacket.Action`: the 26.3 order
/// with `CANCEL_USE_ITEM` at 7, swap 8, stab 9).
#[inline(always)]
pub(crate) const fn dig_status_id(s: crate::common::DigStatus) -> i32 {
    s.id_778()
}

/// `ServerboundAcceptTeleportationPacket(id, x, y, z, yRot, xRot)`: the pose the player took
/// (`None`: the engine did not give one; the current values are then unknown here, so zeros
/// are never sent: the engine always gives the pose on 26.x).
#[inline(always)]
pub(crate) fn write_teleport_confirm(
    enc: &mut ghast_protocol::FrameEncoder,
    id: i32,
    pose: Option<(crate::common::Vec3, f32, f32)>,
) -> Result<(), ghast_protocol::EncodeError> {
    let Some((pos, yaw, pitch)) = pose else {
        debug_assert!(false, "26.4 teleport confirm without a pose");
        return Ok(());
    };
    enc.write_packet(&proto::play::serverbound::TeleportConfirm {
        teleport_id: id,
        x: pos.x,
        y: pos.y,
        z: pos.z,
        yaw,
        pitch,
    })
}

#[cfg(test)]
pub(crate) fn inv_set_creative(inv: &mut ghast_inventory::Inventory, on: bool) {
    inv.set_creative_modern(on);
}

#[cfg(test)]
pub(crate) fn inv_on_window_items(
    inv: &mut ghast_inventory::Inventory,
    window_id: i32,
    state_id: i32,
    items: Vec<Option<ghast_inventory::Stack>>,
    carried: Option<ghast_inventory::Stack>,
) {
    inv.on_window_items_modern(window_id, state_id, items, carried);
}

#[cfg(test)]
pub(crate) fn inv_on_open_screen(
    inv: &mut ghast_inventory::Inventory,
    id: i32,
    menu: i32,
    title: ByteString,
) {
    inv.on_open_screen_modern(id, menu, title);
}

#[cfg(test)]
pub(crate) fn inv_anvil_rename(
    inv: &mut ghast_inventory::Inventory,
    name: &str,
) -> Result<Option<ghast_inventory::Outgoing>, ghast_inventory::ClickError> {
    inv.anvil_rename_modern(name)
}

#[cfg(test)]
pub(crate) fn inv_select_trade(
    inv: &mut ghast_inventory::Inventory,
    index: i32,
) -> Result<ghast_inventory::Outgoing, ghast_inventory::ClickError> {
    inv.select_trade_modern(index)
}

#[cfg(test)]
mod tests {
    /// The 26.4 attribute ids resolve to the names movement reads (26.4 registries report:
    /// 40 entries, the 26.2 order).
    #[test]
    fn attribute_ids_by_name() {
        use super::proto::play::clientbound::EntityUpdateAttributesPropertiesKey as K;
        let name = |id| super::imp::attribute_name_of(K::new(id));
        assert_eq!(name(26), Some("movement_speed"));
        assert_eq!(name(18), Some("gravity"));
        assert_eq!(name(4), Some("attack_knockback"));
        assert_eq!((0..64).filter(|&i| name(i).is_some()).count(), 19);
    }
}
