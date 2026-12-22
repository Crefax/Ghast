//! 1.16.5 and 26.x blocks on the page: every wall-mounted block keeps its side, and blocks that
//! 1.8 has under another name (or as part of another block) are drawn as that block.

use ghast_data::v1_8 as d18;

/// The 1.8 block and metadata a state is drawn as.
fn drawn(raw: u16) -> (&'static str, u16) {
    let s = d18::BlockState::from_raw_vanilla(raw);
    (s.block().name(), raw & 15)
}

macro_rules! version {
    ($test:ident, $v:ident) => {
        #[test]
        fn $test() {
            use ghast_data::$v as d;
            use ghast_viewer::$v as v;
            // the states of a block (none: the version does not have it): properties and drawing
            let states = |name: &str| {
                (0..d::STATE_COUNT)
                    .filter_map(|i| d::BlockState::from_id(i as u16))
                    .filter(|s| s.block().name() == name)
                    .map(|s| {
                        let props: Vec<(&str, &str)> =
                            s.properties().map(|(k, v)| (k.name(), v)).collect();
                        (props, drawn(v::block(u32::from(s.id()))))
                    })
                    .collect::<Vec<_>>()
            };
            let value = |props: &[(&'static str, &'static str)], key: &str| {
                props.iter().find(|p| p.0 == key).map_or("", |p| p.1)
            };

            // torches: 1.8 metadata 1 to 4 on a wall, 5 on the floor
            let mut walls = 0;
            for b in d::Block::all().map(|b| b.name()) {
                if b.ends_with("wall_torch") {
                    walls += 1;
                    for (p, (name, meta)) in states(b) {
                        let side = match value(&p, "facing") {
                            "east" => 1,
                            "west" => 2,
                            "south" => 3,
                            _ => 4,
                        };
                        assert!(name.ends_with("torch"), "{b} {p:?}: {name}");
                        assert_eq!(meta, side, "{b} {p:?}");
                    }
                } else if b.ends_with("torch") {
                    assert!(states(b).iter().all(|s| s.1.1 == 5), "{b}");
                }
                // signs and banners: metadata 2 to 5
                if b.ends_with("wall_sign")
                    || b.ends_with("wall_hanging_sign")
                    || b.ends_with("wall_banner")
                {
                    for (p, (name, meta)) in states(b) {
                        let side = match value(&p, "facing") {
                            "north" => 2,
                            "south" => 3,
                            "west" => 4,
                            _ => 5,
                        };
                        assert!(name.starts_with("wall_"), "{b} {p:?}: {name}");
                        assert_eq!(meta, side, "{b} {p:?}");
                    }
                }
            }
            assert!(walls >= 3, "{walls}");

            // names 1.8 has as another block, or as a part of one
            let all = |name: &str, want: &str| {
                for (p, got) in states(name) {
                    assert_eq!(got.0, want, "{name} {p:?}");
                }
            };
            all("pumpkin", "pumpkin");
            all("water_cauldron", "cauldron");
            all("lava_cauldron", "cauldron");
            all("powder_snow_cauldron", "cauldron");
            for (p, got) in states("water_cauldron") {
                assert_eq!(got.1.to_string(), value(&p, "level"));
            }
            // a stem next to its fruit: fully grown (the page turns it to the fruit)
            for (stem, want) in [
                ("attached_melon_stem", "melon_stem"),
                ("attached_pumpkin_stem", "pumpkin_stem"),
            ] {
                assert_eq!(states(stem).len(), 4);
                assert!(states(stem).iter().all(|s| s.1 == (want, 7)), "{stem}");
            }
            all("big_dripleaf_stem", "reeds");
            // 1.16.5's name of the iron chain
            all("chain", "iron_bars");
            all("iron_chain", "iron_bars");
            all("lantern", "glowstone");
            all("soul_lantern", "glowstone");
            all("deepslate_copper_ore", "iron_ore");
        }
    };
}

version!(blocks_1_16_5, v1_16_5);
#[cfg(feature = "v26_1")]
version!(blocks_26_1, v26_1);
#[cfg(feature = "v26_2")]
version!(blocks_26_2, v26_2);
#[cfg(feature = "v26_3")]
version!(blocks_26_3, v26_3);
#[cfg(feature = "v26_4")]
version!(blocks_26_4, v26_4);
