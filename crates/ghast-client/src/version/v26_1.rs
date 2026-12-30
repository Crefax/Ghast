//! Protocol 775 (26.1 – 26.1.2): the row of the modern wire layer (`modern.rs`, mounted below
//! as `imp`) — the protocol module, the tables and the inventory entry points of this version.
//! Everything else is shared with the other modern versions.

use ghast_protocol::RawPacket;
#[cfg(test)]
use ghast_protocol::types::ByteString;

use super::GameVersion;

#[cfg(test)]
pub(crate) use ghast_data::v26_1 as data;
pub(crate) use ghast_inventory::v26_1 as inv;
pub(crate) use ghast_protocol::v26_1 as proto;
pub(crate) use ghast_protocol::v26_1::V26_1 as Marker;
pub(crate) use ghast_world::v26_1 as world;

/// The run-time tag of this version.
pub(crate) const GAME: GameVersion = GameVersion::V26_1;
/// The field order of this version's team packet.
pub(crate) const TEAMS_LAYOUT: crate::teams::Layout = crate::teams::Layout::V26_1;
/// The inventory version.
pub(crate) const INVENTORY: ghast_inventory::Version = ghast_inventory::Version::V26_1;
/// Every play packet the inventory reads.
#[inline(always)]
pub(crate) fn inventory_packet_ids() -> &'static [i32] {
    ghast_inventory::modern::packet_ids(INVENTORY)
}
/// The oracle goldens of this version's wire (`tests/golden/<dir>/`).
#[cfg(test)]
pub(crate) const GOLDEN_DIR: &str = "26.1";
/// The world and movement of this version.
pub(crate) type Sim = crate::sim::Sim26;

// One body, mounted once per modern version (see CONTRIBUTING.md).
#[allow(clippy::duplicate_mod)]
#[path = "modern.rs"]
mod imp;
// The wire of 26.1 – 26.3 that 26.4 changed (the RSA login, the command argument types).
#[allow(clippy::duplicate_mod)]
#[path = "modern_775.rs"]
mod delta;

pub use imp::Wire;

/// The play login's `onlineMode` (26.2+); 26.1 decides by encryption.
#[inline(always)]
pub(crate) fn login_online_mode(p: &proto::play::clientbound::Login) -> Option<bool> {
    let _ = p;
    None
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
    inv.apply_raw_v26_1(raw)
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
    o.to_v26_1(reg)
}

pub(crate) fn inv_creative_packet(
    c: &ghast_inventory::CreativePacket,
) -> Option<proto::play::serverbound::ServerboundPlayPacket> {
    Some(c.to_v26_1())
}

/// `ClientboundAnimatePacket.WAKE_UP`.
pub(crate) const WAKE_UP_ANIMATION: u8 = 2;

/// The serverbound swing's packet id (26.3: none).
#[cfg(test)]
pub(crate) const SWING_PACKET_ID: Option<i32> = Some(proto::play::serverbound::id::ARM_ANIMATION);

// The wire deltas the shared body asks the row for (26.3 changed these packets).

/// The arm swing (`swing`, main or off hand).
#[inline(always)]
pub(crate) fn write_swing(
    enc: &mut ghast_protocol::FrameEncoder,
    off_hand: bool,
) -> Result<(), ghast_protocol::EncodeError> {
    use proto::play::serverbound as sb;
    enc.write_packet(&sb::ArmAnimation {
        hand: if off_hand {
            sb::ArmAnimationHand::OFF_HAND
        } else {
            sb::ArmAnimationHand::MAIN_HAND
        },
    })
}

/// `ServerboundSpectateEntityPacket(entityId)`: the attack key in spectator mode on an entity
/// (no packet without one).
pub(crate) fn write_spectate(
    enc: &mut ghast_protocol::FrameEncoder,
    entity: Option<i32>,
) -> Result<(), ghast_protocol::EncodeError> {
    match entity {
        Some(entity_id) => {
            enc.write_packet(&proto::play::serverbound::SpectateEntity { entity_id })
        }
        None => Ok(()),
    }
}

/// 26.3's `punch` (no such packet here: the engine never produces it for this version).
#[inline(always)]
pub(crate) fn write_punch(
    enc: &mut ghast_protocol::FrameEncoder,
) -> Result<(), ghast_protocol::EncodeError> {
    let _ = enc;
    Ok(())
}

/// `ClientboundOpenSignEditorPacket(pos, isFrontText)`.
pub(crate) fn decode_open_sign(
    raw: &RawPacket,
) -> Result<crate::sign::SignEditor, ghast_protocol::DecodeError> {
    let p: proto::play::clientbound::OpenSignEntity = raw.decode_as()?;
    Ok(crate::sign::SignEditor::new(p.location, p.is_front_text))
}

/// `ServerboundSignUpdatePacket(pos, isFrontText, lines)`.
pub(crate) fn write_update_sign(
    enc: &mut ghast_protocol::FrameEncoder,
    pos: ghast_protocol::BlockPos,
    front: bool,
    lines: &[String; 4],
) -> Result<(), ghast_protocol::EncodeError> {
    enc.write_packet(&proto::play::serverbound::UpdateSign {
        location: pos,
        is_front_text: front,
        text1: ghast_protocol::types::ByteString::from(lines[0].as_str()),
        text2: ghast_protocol::types::ByteString::from(lines[1].as_str()),
        text3: ghast_protocol::types::ByteString::from(lines[2].as_str()),
        text4: ghast_protocol::types::ByteString::from(lines[3].as_str()),
    })
}

/// The player-action (`block_dig`) status number.
#[inline(always)]
pub(crate) const fn dig_status_id(s: crate::common::DigStatus) -> i32 {
    s.id()
}

/// The teleport answer: the bare `accept_teleportation` (the position-rotation packet after
/// it is the engine's own `Move`).
#[inline(always)]
pub(crate) fn write_teleport_confirm(
    enc: &mut ghast_protocol::FrameEncoder,
    id: i32,
    pose: Option<(crate::common::Vec3, f32, f32)>,
) -> Result<(), ghast_protocol::EncodeError> {
    let _ = pose;
    enc.write_packet(&proto::play::serverbound::TeleportConfirm { teleport_id: id })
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
    /// The registry-name attribute table gives exactly the 26.1 ids movement read before (the
    /// numeric table it replaced, checked against the 26.1.2 registries report), and the attack
    /// knockback.
    #[test]
    fn attribute_ids_by_name() {
        use super::proto::play::clientbound::EntityUpdateAttributesPropertiesKey as K;
        let old = [
            (3, "attack_knockback"),
            (4, "attack_speed"),
            (5, "block_break_speed"),
            (6, "block_interaction_range"),
            (10, "entity_interaction_range"),
            (14, "gravity"),
            (15, "jump_strength"),
            (20, "mining_efficiency"),
            (21, "movement_efficiency"),
            (22, "movement_speed"),
            (24, "safe_fall_distance"),
            (25, "scale"),
            (26, "sneaking_speed"),
            (28, "step_height"),
            (29, "submerged_mining_speed"),
            (32, "water_movement_efficiency"),
        ];
        for id in 0..64 {
            let want = old.iter().find(|o| o.0 == id).map(|o| o.1);
            assert_eq!(super::imp::attribute_name_of(K(id)), want, "{id}");
        }
    }
}
