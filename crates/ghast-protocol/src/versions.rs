//! The protocol version table: one row per protocol number this crate knows.
//!
//! A row is the protocol layer's view of a version: its number, the generated module, the
//! game versions that speak it (e.g. 775 = 26.1, 26.1.1 and 26.1.2) and the few wire facts
//! that differ between versions outside the packet definitions. A number that shares another
//! row's wire layout has a row of its own but that row's module (751 = 1.16.2 and 753 = 1.16.3
//! are served by `v1_16_5`, 779 = 26.4.1 by `v26_4`, written with their own number in the
//! handshake). One packet each is an exception: the last VarInt of the serverbound `edit_book`
//! is the hand on 1.16.2 / 1.16.3 and the hotbar slot on 1.16.4+, and 26.4.1's serverbound
//! `set_game_rule` is `v26_4_1::SetGameRule`. Rows of versions whose Cargo feature is off stay in the table with
//! `enabled == false`, so a caller can tell "unknown" from "not compiled in".
//!
//! Layers above (data sets, physics rules) keep their own columns keyed by the protocol
//! number or the game version; [`ProtocolVersion`] is `#[non_exhaustive]`, so columns of
//! this layer can be added without a breaking change.

use crate::types::PositionLayout;

/// One protocol number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ProtocolVersion {
    /// Protocol number sent in the handshake.
    pub protocol: i32,
    /// Name of the generated module (`"v1_8"`, `"v26_1"`); for a number without a module of
    /// its own, the module of the row whose layout it shares (751 -> `"v1_16_5"`, 779 ->
    /// `"v26_4"`).
    pub module: &'static str,
    /// Cargo feature that compiles the module in.
    pub feature: &'static str,
    /// The version the row is named after and tested with (`"1.8.9"`, `"1.16.2"`).
    pub name: &'static str,
    /// Every release that speaks this protocol, oldest first (from minecraft-data's
    /// `protocolVersions.json`).
    pub game_versions: &'static [&'static str],
    /// Bit layout of packed block positions.
    pub position_layout: PositionLayout,
    /// Whether the version has the configuration state (1.20.2+).
    pub configuration: bool,
    /// Whether the module is compiled in (its feature is on).
    pub enabled: bool,
}

include!("generated/versions_table.rs");

/// The row of a protocol number.
#[must_use]
pub fn by_protocol(protocol: i32) -> Option<&'static ProtocolVersion> {
    TABLE.iter().find(|v| v.protocol == protocol)
}

/// The row of a game version name (`"1.8.8"`, `"26.1.2"`).
#[must_use]
pub fn by_game_version(name: &str) -> Option<&'static ProtocolVersion> {
    TABLE.iter().find(|v| v.game_versions.contains(&name))
}

/// The rows that are compiled in.
pub fn enabled() -> impl Iterator<Item = &'static ProtocolVersion> {
    TABLE.iter().filter(|v| v.enabled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_sorted_and_unique() {
        for w in TABLE.windows(2) {
            assert!(w[0].protocol < w[1].protocol);
        }
        for v in TABLE {
            assert!(!v.game_versions.is_empty());
            assert_eq!(by_protocol(v.protocol), Some(v));
            for g in v.game_versions {
                assert_eq!(by_game_version(g), Some(v));
            }
        }
        assert_eq!(by_game_version("1.8.8").map(|v| v.protocol), Some(47));
        assert_eq!(by_game_version("1.16.4").map(|v| v.protocol), Some(754));
        assert_eq!(
            by_protocol(775).map(|v| v.game_versions),
            Some(&["26.1", "26.1.1", "26.1.2"][..])
        );
        assert!(by_protocol(775).is_some_and(|v| v.configuration));
        assert!(by_protocol(1).is_none());
        // Pre-netty releases with a reused number are not listed.
        assert!(by_game_version("1.4.2").is_none());
        // 1.16.2 / 1.16.3 have their own numbers and the 1.16.5 module (identical layouts).
        for (g, p) in [("1.16.2", 751), ("1.16.3", 753)] {
            let row = by_game_version(g).unwrap();
            assert_eq!((row.protocol, row.module, row.name), (p, "v1_16_5", g));
        }
        // So has 26.4.1, with 26.4's module; everything but the identity is 26.4's row.
        let (row, base) = (by_protocol(779).unwrap(), by_protocol(778).unwrap());
        assert_eq!((row.name, row.game_versions), ("26.4.1", &["26.4.1"][..]));
        assert_eq!(base.game_versions, ["26.4"]);
        assert_eq!(
            *row,
            ProtocolVersion {
                protocol: 779,
                name: row.name,
                game_versions: row.game_versions,
                ..*base
            }
        );
        let row = by_game_version("1.12.1").unwrap();
        assert_eq!(
            (row.protocol, row.module, row.feature),
            (338, "v1_12_1", "v1_12_2")
        );
    }
}
