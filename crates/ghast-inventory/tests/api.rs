//! API misuse returns errors instead of panicking (builds with any feature set).

use ghast_inventory::{Inventory, Version};

#[test]
fn new_fails_for_a_version_built_without_its_feature() {
    for v in [
        Version::V1_8,
        Version::V1_12,
        Version::V1_16_5,
        Version::V26_1,
        Version::V26_2,
        Version::V26_3,
        Version::V26_4,
    ] {
        match Inventory::new(v) {
            Ok(inv) => {
                assert!(v.is_enabled());
                assert_eq!(inv.version(), v);
            }
            Err(e) => {
                assert!(!v.is_enabled());
                assert_eq!(e.0, v);
            }
        }
    }
}

#[test]
#[cfg(feature = "v26_1")]
#[allow(unused_variables)]
fn a_26_1_click_has_no_legacy_packet() {
    use ghast_inventory::{Click, Outgoing};
    let mut inv = Inventory::new(Version::V26_1).unwrap();
    inv.tick();
    assert_eq!(inv.open_inventory(), Ok(None));
    inv.tick();
    let c = inv
        .click(Click::Pickup {
            slot: 36,
            right: false,
        })
        .unwrap();
    assert!(matches!(c, Outgoing::ContainerClick(_)));
    #[cfg(feature = "v1_8")]
    assert!(c.to_v1_8().is_none());
    #[cfg(feature = "v1_12")]
    assert!(c.to_v1_12_2().is_none());
    #[cfg(feature = "v1_16_5")]
    assert!(c.to_v1_16_5().is_none());
}

/// A `window_items` packet's stacks do not keep its buffer alive: every slot of a window that
/// is refreshed often could otherwise hold another whole packet.
#[test]
fn window_items_keep_no_packet_alive() {
    use bytes::{BufMut, Bytes, BytesMut};
    use ghast_inventory::{ItemData, Stack};
    use ghast_protocol::nbt::RawNbt;
    for v in [Version::V1_8, Version::V1_12, Version::V1_16_5] {
        let Ok(mut inv) = Inventory::new(v) else {
            continue;
        };
        for refresh in 0..3u8 {
            // an NBT tag as a view into a large packet: {"": {n: refresh}}
            let mut w = BytesMut::new();
            w.put_slice(&[10, 0, 0, 1, 0, 1, b'n', refresh, 0]);
            let len = w.len();
            w.put_bytes(0, 50_000);
            let packet: Bytes = w.freeze();
            let stack = |slot: usize| {
                let nbt = RawNbt::from_bytes(packet.slice(..len)).unwrap();
                Stack::new(1, 1 + slot as i32 % 3, 0).with_data(ItemData::Nbt(nbt))
            };
            inv.on_window_items(0, (0..45).map(|i| (i > 8).then(|| stack(i))));
            assert!(packet.is_unique(), "{v:?}, refresh {refresh}");
            assert_eq!(inv.player(0), Some(&stack(36)), "{v:?}");
        }
    }
}
