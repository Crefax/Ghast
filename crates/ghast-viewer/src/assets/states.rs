//! What ghast-data knows of a version's block states, in one form for all versions: names and
//! properties for the blockstates files, and the render facts for the state table.

use ghast_data::render::RenderFacts;
use ghast_data::{Aabb, Fluid, FluidKind};

use super::rules;
use super::versions::AssetVersion;

/// A block's states.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockStates {
    pub name: &'static str,
    /// First state id and number of ids.
    pub first: u32,
    pub count: u32,
    /// Properties with their values, the slowest first (none before 1.13).
    pub props: Vec<(&'static str, &'static [&'static str])>,
    /// Largest shift by position, sideways and down.
    pub offset: Option<[f32; 2]>,
}

/// What a state is besides its look.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StateInfo {
    pub air: bool,
    /// Vanilla's `isSolid`: fluids keep their height next to it.
    pub solid: bool,
    pub stops_rain: bool,
    /// As in the state table.
    pub fluid: u8,
    pub outline: &'static [Aabb],
    /// What stops the third-person camera.
    pub camera: &'static [Aabb],
    pub facts: RenderFacts,
}

/// The states of a version.
pub trait States: Sync {
    /// Every block, by state id.
    fn blocks(&self) -> Vec<BlockStates>;
    /// Length of the state table.
    fn count(&self) -> u32;
    /// `None`: the version has no such state (unused metadata).
    fn get(&self, id: u32) -> Option<StateInfo>;
    /// Sides, and sets of six of them ([`RenderFacts::own`], [`RenderFacts::cover`]).
    fn sides(&self) -> (&'static [[u16; 16]], &'static [[u8; 6]]);
    /// Before 1.13: the blockstates file and variant of a state with nothing around it.
    fn legacy_key(&self, _id: u32) -> Option<(&'static str, &'static str)> {
        None
    }
}

/// Kind << 5 | falling << 4 | amount.
fn fluid(f: Option<Fluid>) -> u8 {
    f.map_or(0, |f| {
        let kind = match f.kind {
            FluidKind::Water => 1,
            FluidKind::Lava => 2,
        };
        kind << 5 | u8::from(f.falling()) << 4 | f.amount()
    })
}

/// The methods that read the same in every version since 1.13.
macro_rules! palette {
    ($d:ident, $offset:expr) => {
        fn blocks(&self) -> Vec<BlockStates> {
            let states = |b: $d::Block| {
                let l = b.layout();
                BlockStates {
                    name: b.name(),
                    first: l.min_state.into(),
                    count: l.state_count.into(),
                    props: b
                        .properties()
                        .map(|p| (p.property.name(), p.values))
                        .collect(),
                    offset: $offset(b),
                }
            };
            $d::Block::all().map(states).collect()
        }

        fn count(&self) -> u32 {
            $d::STATE_COUNT as u32
        }

        fn sides(&self) -> (&'static [[u16; 16]], &'static [[u8; 6]]) {
            ($d::render::sides(), $d::render::side_sets())
        }
    };
}

/// The methods of a numeric-id version.
macro_rules! numeric {
    ($d:ident) => {
        fn blocks(&self) -> Vec<BlockStates> {
            let states = |b: $d::Block| BlockStates {
                name: b.name(),
                first: u32::from(b.id()) << 4,
                count: 16,
                props: Vec::new(),
                offset: match b.name() {
                    "tallgrass" => Some([0.25, 0.2]),
                    "double_plant" | "yellow_flower" | "red_flower" => Some([0.25, 0.0]),
                    _ => None,
                },
            };
            $d::Block::all().map(states).collect()
        }

        fn count(&self) -> u32 {
            let last = $d::Block::all().last().map_or(0, |b| b.id());
            u32::from(last) + 1 << 4
        }

        fn get(&self, id: u32) -> Option<StateInfo> {
            let s = $d::BlockState::from_raw(u16::try_from(id).ok()?)?;
            if !s.is_registered() {
                return None;
            }
            let material = s.block().material();
            let outline: &[Aabb] = if s.selection().can_collide {
                $d::render::outline(s)
            } else {
                &[]
            };
            Some(StateInfo {
                air: s.is_air(),
                solid: material.solid,
                stops_rain: material.blocks_movement || s.fluid().is_some(),
                fluid: fluid(s.fluid()),
                outline,
                // (the camera asks for the same box as the crosshair)
                camera: outline,
                facts: $d::render::facts(s),
            })
        }

        fn sides(&self) -> (&'static [[u16; 16]], &'static [[u8; 6]]) {
            ($d::render::sides(), $d::render::side_sets())
        }

        fn legacy_key(&self, id: u32) -> Option<(&'static str, &'static str)> {
            $d::render::model_key($d::BlockState::from_raw(u16::try_from(id).ok()?)?)
        }
    };
}

mod v1_8_9 {
    use super::*;
    use ghast_data::v1_8 as d;

    pub(super) struct Source;
    impl States for Source {
        numeric!(d);
    }
}

mod v1_12_2 {
    use super::*;
    use ghast_data::v1_12 as d;

    pub(super) struct Source;
    impl States for Source {
        numeric!(d);
    }
}

mod v1_16_5 {
    use super::*;
    use ghast_data::v1_16_5 as d;

    /// The stalk in the middle of its block. ghast-data's table has it shifted as at x 0, z 0, and the
    /// page shifts it by position itself.
    static BAMBOO: [Aabb; 1] = [Aabb::new(
        6.5 / 16.0,
        0.0,
        6.5 / 16.0,
        9.5 / 16.0,
        1.0,
        9.5 / 16.0,
    )];

    pub(super) struct Source;
    impl States for Source {
        palette!(d, |b: d::Block| match b.vanilla().offset {
            d::OffsetType::None => None,
            d::OffsetType::Xz => Some([0.25, 0.0]),
            d::OffsetType::Xyz => Some([0.25, 0.2]),
        });

        fn get(&self, id: u32) -> Option<StateInfo> {
            let s = d::BlockState::from_id(u16::try_from(id).ok()?)?;
            Some(StateInfo {
                air: s.is_air(),
                solid: s.material_solid(),
                stops_rain: s.material_blocks_movement() || s.fluid().is_some(),
                fluid: fluid(s.fluid()),
                outline: d::render::outline(s),
                camera: if s.block().name() == "bamboo" {
                    &BAMBOO
                } else {
                    rules::camera(s.block().name(), s.shape(), d::render::outline(s))
                },
                facts: d::render::facts(s),
            })
        }
    }
}

macro_rules! modern {
    ($($module:ident $feature:literal),*) => { $(
        #[cfg(feature = $feature)]
        mod $module {
            use super::*;
            use ghast_data::$module as d;

            pub(super) struct Source;
            impl States for Source {
                palette!(d, |b: d::Block| {
                    let (side, down, xyz) = b.data().offset?;
                    Some([side, if xyz { down } else { 0.0 }])
                });

                fn get(&self, id: u32) -> Option<StateInfo> {
                    let s = d::BlockState::from_id(u16::try_from(id).ok()?)?;
                    let phys = s.phys();
                    // kind << 6 | falling << 4 | amount
                    let f = phys.fluid();
                    let blocks_motion = phys.has(d::state_flags::BLOCKS_MOTION);
                    // (solid blocks that never blocked motion, or from 26.3 on no longer do)
                    let name = s.block().name();
                    let passable =
                        matches!(name, "cobweb" | "bamboo_sapling") || name.ends_with("_sign");
                    Some(StateInfo {
                        air: s.is_air(),
                        solid: blocks_motion || passable,
                        stops_rain: f != 0 || blocks_motion,
                        fluid: f >> 6 << 5 | f & 0x1f,
                        outline: d::render::outline(s),
                        camera: rules::camera(name, s.voxel_shape().boxes, d::render::outline(s)),
                        facts: d::render::facts(s),
                    })
                }
            }
        }
    )* };
}
modern!(v26_1 "v26_1", v26_2 "v26_2", v26_3 "v26_3", v26_4 "v26_4");

/// The states of an asset version (`None`: its feature is off).
#[must_use]
pub fn of(v: &AssetVersion) -> Option<&'static dyn States> {
    Some(match v.id {
        "1.8.9" => &v1_8_9::Source,
        "1.12.2" => &v1_12_2::Source,
        "1.16.5" => &v1_16_5::Source,
        #[cfg(feature = "v26_1")]
        "26.1.2" => &v26_1::Source,
        #[cfg(feature = "v26_2")]
        "26.2" => &v26_2::Source,
        #[cfg(feature = "v26_3")]
        "26.3" => &v26_3::Source,
        #[cfg(feature = "v26_4")]
        "26.4.1" => &v26_4::Source,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_block_has_its_run_of_states() {
        for v in AssetVersion::ALL {
            let Some(s) = of(v) else { continue };
            let blocks = s.blocks();
            let mut next = 0;
            for b in &blocks {
                assert!(b.first >= next, "{}: {}", v.id, b.name);
                next = b.first + b.count;
                let states: usize = b.props.iter().map(|p| p.1.len()).product();
                assert!(
                    !b.props.is_empty() || b.count == 1 || v.patches.is_empty(),
                    "{}: {}",
                    v.id,
                    b.name
                );
                if !b.props.is_empty() {
                    assert_eq!(states, b.count as usize, "{}: {}", v.id, b.name);
                }
            }
            assert_eq!(next, s.count(), "{}", v.id);
            assert!(s.get(0).unwrap().air, "{}", v.id);
            assert!(s.get(s.count()).is_none());
        }
    }

    /// ghast-data has the state's own answer up to 26.2, a block tag from 26.3 on: they agree.
    #[cfg(all(feature = "v26_2", feature = "v26_3", feature = "v26_4"))]
    #[test]
    fn solid_means_the_same_before_and_after_26_3() {
        use std::collections::HashMap;
        let solid = |i: usize| {
            let s = of(AssetVersion::ALL[i]).unwrap();
            let mut out = HashMap::new();
            for b in s.blocks() {
                for i in 0..b.count {
                    let (mut rest, mut key) = (i as usize, format!("{}:", b.name));
                    for (name, values) in b.props.iter().rev() {
                        key += &format!("{name}={},", values[rest % values.len()]);
                        rest /= values.len();
                    }
                    out.insert(key, s.get(b.first + i).unwrap().solid);
                }
            }
            out
        };
        let (old, v26_3, v26_4) = (solid(4), solid(5), solid(6));
        assert!(old["cobweb:"] && old["stone:"] && !old["short_grass:"]);
        for (version, new) in [("26.3", &v26_3), ("26.4", &v26_4)] {
            // (26.2 forgot this one wall: without a post and sides it is not solid there)
            let differs = |(k, v): &(&String, &bool)| {
                !k.starts_with("resin_brick_wall:") && new.get(*k).is_some_and(|n| n != *v)
            };
            let wrong: Vec<_> = old.iter().filter(differs).collect();
            assert!(wrong.is_empty(), "{version}: {} {wrong:?}", wrong.len());
        }
        // blocks 26.2 does not have: at least the full ones are solid
        let known = of(AssetVersion::ALL[4]).unwrap().blocks();
        for v in &AssetVersion::ALL[5..] {
            let s = of(v).unwrap();
            for b in s.blocks() {
                let ok = |i| s.get(i).is_some_and(|i| i.solid || !i.facts.full_collision);
                let all = (b.first..b.first + b.count).all(ok);
                let old = known.iter().any(|k| k.name == b.name);
                assert!(all || old, "{}: {}", v.id, b.name);
            }
        }
    }

    #[test]
    fn the_camera_looks_through_glass_since_1_13() {
        for v in AssetVersion::ALL {
            let Some(s) = of(v) else { continue };
            let legacy = v.patches.is_empty();
            let blocks = s.blocks();
            let state = |name: &str| {
                let b = blocks.iter().find(|b| b.name == name);
                s.get(b.unwrap_or_else(|| panic!("{}: {name}", v.id)).first)
                    .unwrap()
            };
            let height = |name: &str| {
                let tops = state(name).camera.iter().map(|b| b.max_y);
                tops.fold(0.0, f64::max)
            };
            assert_eq!(height("stone"), 1.0, "{}", v.id);
            assert_eq!(height("water"), 0.0, "{}", v.id);
            assert_eq!(height("soul_sand"), 1.0, "{}", v.id);
            let through = if legacy { 1.0 } else { 0.0 };
            for name in ["glass", "glass_pane", "iron_bars"] {
                assert_eq!(height(name), through, "{}: {name}", v.id);
            }
            if !legacy {
                assert_eq!(height("oak_fence"), 1.0, "{}: not its collision", v.id);
                assert_eq!(height("cobblestone_wall"), 1.5, "{}", v.id);
                assert_eq!(height("oak_sapling"), 0.0, "{}", v.id);
                assert_eq!(height("snow"), 0.125, "{}", v.id);
                assert_eq!(height("scaffolding"), 0.0, "{}", v.id);
                let sides = state("bamboo").camera.iter().map(|b| (b.min_x, b.max_z));
                let middle = (6.5 / 16.0, 9.5 / 16.0);
                assert_eq!(sides.collect::<Vec<_>>(), [middle], "{}: unshifted", v.id);
            }
        }
    }

    #[test]
    fn fluids_read_the_same_in_every_version() {
        for v in AssetVersion::ALL {
            let Some(s) = of(v) else { continue };
            let water = s.blocks().into_iter().find(|b| b.name == "water").unwrap();
            let fluid = |meta| s.get(water.first + meta).unwrap().fluid;
            assert_eq!(fluid(0), 1 << 5 | 8, "{}: a source", v.id);
            assert_eq!(fluid(3), 1 << 5 | 5, "{}: three blocks away", v.id);
            assert_eq!(fluid(8), 1 << 5 | 1 << 4 | 8, "{}: falling", v.id);
            assert!(s.get(water.first).unwrap().stops_rain, "{}", v.id);
        }
    }
}
