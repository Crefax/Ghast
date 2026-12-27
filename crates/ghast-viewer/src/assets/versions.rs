//! Which client jar a session is drawn with. One jar per protocol, the last patch: the patches of one
//! protocol number share blocks and states.

use ghast_client::GameVersion;

/// How a version numbers its block states and what decides their look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    /// 1.8.9, 1.12.2: `id << 4 | meta`, partly decided by the neighbours.
    Legacy,
    /// 1.16.5: palette ids; the client chooses render layers by block.
    Classic,
    /// 26.x: palette ids; render layers follow the texels.
    Modern,
}

impl Family {
    /// Its name in the manifest.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Family::Legacy => "legacy",
            Family::Classic => "classic",
            Family::Modern => "modern",
        }
    }
}

/// A client jar the page's files are built from.
#[derive(Debug, PartialEq, Eq)]
pub struct AssetVersion {
    /// Also the name in Mojang's version manifest.
    pub id: &'static str,
    pub family: Family,
    /// SHA-1 of the client jar (from the version manifest).
    pub sha1: &'static str,
    /// Ids (in a jar's `version.json`, from 1.14 on) of jars that will do as well.
    pub(super) patches: &'static [&'static str],
}

static V1_8_9: AssetVersion = AssetVersion {
    id: "1.8.9",
    family: Family::Legacy,
    sha1: "3870888a6c3d349d3771a3e9d16c9bf5e076b908",
    patches: &[],
};
static V1_12_2: AssetVersion = AssetVersion {
    id: "1.12.2",
    family: Family::Legacy,
    sha1: "0f275bc1547d01fa5f56ba34bdc87d981ee12daf",
    patches: &[],
};
static V1_16_5: AssetVersion = AssetVersion {
    id: "1.16.5",
    family: Family::Classic,
    sha1: "37fd3c903861eeff3bc24b71eed48f828b5269c8",
    patches: &["1.16.2", "1.16.3", "1.16.4", "1.16.5"],
};
static V26_1_2: AssetVersion = AssetVersion {
    id: "26.1.2",
    family: Family::Modern,
    sha1: "4e618f09a0c649dde3fdf829df443ce0b8831e65",
    patches: &["26.1", "26.1.1", "26.1.2"],
};
static V26_2: AssetVersion = AssetVersion {
    id: "26.2",
    family: Family::Modern,
    sha1: "2dc72797acbc1b63fc16a11c4ac393605f453754",
    patches: &["26.2"],
};
static V26_3: AssetVersion = AssetVersion {
    id: "26.3",
    family: Family::Modern,
    sha1: "e877b6a07acd633fb3bb475002175cec036e7b87",
    patches: &["26.3"],
};
static V26_4_1: AssetVersion = AssetVersion {
    id: "26.4.1",
    family: Family::Modern,
    sha1: "c51ee711a01fe08367403248f57ab6be85b372ac",
    patches: &["26.4", "26.4.1"],
};

impl AssetVersion {
    /// All of them, oldest first.
    pub const ALL: [&'static AssetVersion; 7] = [
        &V1_8_9, &V1_12_2, &V1_16_5, &V26_1_2, &V26_2, &V26_3, &V26_4_1,
    ];

    /// The assets of a session.
    #[must_use]
    pub fn for_session(v: GameVersion) -> &'static AssetVersion {
        match v {
            GameVersion::V1_8_9 => &V1_8_9,
            GameVersion::V1_12_1 | GameVersion::V1_12_2 => &V1_12_2,
            GameVersion::V1_16_2 | GameVersion::V1_16_3 | GameVersion::V1_16_5 => &V1_16_5,
            GameVersion::V26_1 => &V26_1_2,
            GameVersion::V26_2 => &V26_2,
            GameVersion::V26_3 => &V26_3,
            // 26.4, 26.4.1, and the newest known for a version added later
            _ => &V26_4_1,
        }
    }

    #[must_use]
    pub fn by_id(id: &str) -> Option<&'static AssetVersion> {
        Self::ALL.into_iter().find(|v| v.id == id)
    }

    /// The version whose data set a file below `v2/` belongs to: `<id>.json` (the manifest) or
    /// `<what>-<id>.<hash>.<ext>`.
    #[must_use]
    pub fn of_file(name: &str) -> Option<&'static AssetVersion> {
        Self::ALL.into_iter().find(|v| {
            name.strip_suffix(".json") == Some(v.id)
                || name
                    .split_once('-')
                    .and_then(|(_, rest)| rest.strip_prefix(v.id)?.strip_prefix('.'))
                    .is_some_and(|rest| rest.split('.').count() == 2)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_session_has_its_own_assets() {
        for v in GameVersion::ALL {
            let a = AssetVersion::for_session(*v);
            let (major, name) = (a.id.split('.').take(2), format!("{v:?}"));
            let major: Vec<&str> = major.collect();
            assert!(
                name.starts_with(&format!("V{}", major.join("_"))),
                "{name}: {}",
                a.id
            );
        }
    }

    #[test]
    fn a_file_names_its_version() {
        let id = |n: &str| AssetVersion::of_file(n).map(|v| v.id);
        assert_eq!(id("26.4.1.json"), Some("26.4.1"));
        assert_eq!(id("blocks-26.4.1.0123456789.json"), Some("26.4.1"));
        assert_eq!(id("blockPack-26.2.0123456789.bin"), Some("26.2"));
        assert_eq!(id("states-1.8.9.0123456789.bin"), Some("1.8.9"));
        for other in [
            "26.4.json",
            "app.0123456789.js",
            "blocks-26.4.0123456789.json",
            "",
        ] {
            assert_eq!(id(other), None, "{other}");
        }
    }
}
