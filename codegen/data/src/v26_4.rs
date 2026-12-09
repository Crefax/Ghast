//! Minecraft 26.4 (protocol 778) inputs.
//!
//! Generated like 26.2 and 26.3 ([`crate::v26_2`], whose machinery this reuses): ids, names,
//! state layout and every movement fact come from the 26.4 jar through the committed oracle
//! dumps (`tests/golden/26.4/`); display fields (display names, blast resistance, light,
//! transparency) come from minecraft-data `pc/26.1` by registry name, and the blocks, items and
//! entities that are not in 26.1 take them from the 26.2 and 26.3 tables plus the 26.4 tables
//! below.
//!
//! Sources of the 26.4 tables: display names are `block.minecraft.<name>`,
//! `item.minecraft.<name>` and `entity.minecraft.<name>` of the 26.4 `en_us` language file.
//! Every block's analogue (with its strength override) was checked against the 26.4 jar's own
//! `Block.getExplosionResistance()`, `defaultDestroyTime()`, default-state light emission,
//! light dampening and `canOcclude()`, and each analogue's minecraft-data fields against the
//! same jar values (a local dump, not committed): all 25 equal. Destroy times are also checked
//! at generation time against the committed item dump (`v26_2::synthesise`).

use crate::v26_2::{NewBlock, Spec, nb, nbs};

/// Oracle dumps of the 26.4 jar.
pub const ORACLE_VOXELS: &str = "tests/golden/26.4/voxel_shapes.jsonl.gz";

/// 26.4: the 26.2 and 26.3 tables plus the 26.4 ones.
pub const SPEC: Spec = Spec {
    label: "26.4",
    module: "v26_4",
    voxels: ORACLE_VOXELS,
    source: "codegen/data/src/v26_4.rs",
    new_blocks: &[
        crate::v26_2::NEW_BLOCKS,
        crate::v26_3::NEW_BLOCKS,
        NEW_BLOCKS,
    ],
    new_items: &[crate::v26_2::NEW_ITEMS, crate::v26_3::NEW_ITEMS, NEW_ITEMS],
    new_entities: &[
        crate::v26_2::NEW_ENTITIES,
        crate::v26_3::NEW_ENTITIES,
        NEW_ENTITIES,
    ],
};

/// Blocks new in 26.4 (the order here is free; ids come from the dump).
///
/// - Snow bricks are `strength(0.6)` + `requiresCorrectToolForDrops` full cubes (with an
///   explicit `friction(0.6)`), packed ice bricks `strength(0.5)` ones (also `friction(0.6)`:
///   unlike packed ice they are not slippery); chiseled packed ice is `ofFullCopy` of packed ice
///   bricks. Their slabs, stairs and walls are `registerSlab/Stair/Wall` of the base block and
///   take stone brick ones' fields with the base strength.
/// - The calcite pillar, polished calcite and polished calcite bricks are `ofFullCopy` of
///   calcite (`strength(0.75)`); their slabs, stairs and walls likewise with stone brick ones'
///   fields.
/// - Chiseled soulshale is a plain `strength(2, 6)` full cube like cobblestone.
/// - Brittle ice (`BrittleIceBlock`) has the ice property set (`strength(0.5)`,
///   `friction(0.98)`, `noOcclusion`); the ice crystal (`IceCrystalBlock`, light 4,
///   `strength(1.5)`) has a large amethyst bud's fields; the icicle (`IcicleBlock`,
///   `noOcclusion`, `dynamicShape`, `pushReaction(POPPED)`) has pointed dripstone's with
///   `strength(0.5)`.
pub const NEW_BLOCKS: &[NewBlock] = &[
    nbs("snow_bricks", "Snow Bricks", "stone_bricks", 0.6, 0.6),
    nbs(
        "snow_brick_slab",
        "Snow Brick Slab",
        "stone_brick_slab",
        0.6,
        0.6,
    ),
    nbs(
        "snow_brick_stairs",
        "Snow Brick Stairs",
        "stone_brick_stairs",
        0.6,
        0.6,
    ),
    nbs(
        "snow_brick_wall",
        "Snow Brick Wall",
        "stone_brick_wall",
        0.6,
        0.6,
    ),
    nb("packed_ice_bricks", "Packed Ice Bricks", "packed_ice"),
    nbs(
        "packed_ice_brick_slab",
        "Packed Ice Brick Slab",
        "stone_brick_slab",
        0.5,
        0.5,
    ),
    nbs(
        "packed_ice_brick_stairs",
        "Packed Ice Brick Stairs",
        "stone_brick_stairs",
        0.5,
        0.5,
    ),
    nbs(
        "packed_ice_brick_wall",
        "Packed Ice Brick Wall",
        "stone_brick_wall",
        0.5,
        0.5,
    ),
    nb("chiseled_packed_ice", "Chiseled Packed Ice", "packed_ice"),
    nb("brittle_ice", "Brittle Ice", "ice"),
    nb("ice_crystal", "Ice Crystal", "large_amethyst_bud"),
    nb("calcite_pillar", "Calcite Pillar", "calcite"),
    nbs(
        "calcite_slab",
        "Calcite Slab",
        "stone_brick_slab",
        0.75,
        0.75,
    ),
    nbs(
        "calcite_stairs",
        "Calcite Stairs",
        "stone_brick_stairs",
        0.75,
        0.75,
    ),
    nbs(
        "calcite_wall",
        "Calcite Wall",
        "stone_brick_wall",
        0.75,
        0.75,
    ),
    nb("polished_calcite", "Polished Calcite", "calcite"),
    nbs(
        "polished_calcite_slab",
        "Polished Calcite Slab",
        "stone_brick_slab",
        0.75,
        0.75,
    ),
    nbs(
        "polished_calcite_stairs",
        "Polished Calcite Stairs",
        "stone_brick_stairs",
        0.75,
        0.75,
    ),
    nbs(
        "polished_calcite_wall",
        "Polished Calcite Wall",
        "stone_brick_wall",
        0.75,
        0.75,
    ),
    nb(
        "polished_calcite_bricks",
        "Polished Calcite Bricks",
        "calcite",
    ),
    nbs(
        "polished_calcite_brick_slab",
        "Polished Calcite Brick Slab",
        "stone_brick_slab",
        0.75,
        0.75,
    ),
    nbs(
        "polished_calcite_brick_stairs",
        "Polished Calcite Brick Stairs",
        "stone_brick_stairs",
        0.75,
        0.75,
    ),
    nbs(
        "polished_calcite_brick_wall",
        "Polished Calcite Brick Wall",
        "stone_brick_wall",
        0.75,
        0.75,
    ),
    nb("chiseled_soulshale", "Chiseled Soulshale", "cobblestone"),
    nbs("icicle", "Icicle", "pointed_dripstone", 0.5, 0.5),
];

/// Display names of the non-block items new in 26.4 (`item.minecraft.<name>`; every music
/// disc is "Music Disc", as in minecraft-data).
pub const NEW_ITEMS: &[(&str, &str)] = &[
    ("frostbite_spawn_egg", "Frostbite Spawn Egg"),
    ("ice_ball", "Ice Ball"),
    ("music_disc_flurry", "Music Disc"),
];

/// Entities new in 26.4: `(name, display name, minecraft-data type, category)`. The frostbite
/// (`world.entity.monster.zombie.Frostbite`) is `MobCategory.MONSTER` and filed like the other
/// zombies; the ice ball (`world.entity.projectile.throwableitemprojectile.IceBall`) is `MISC`
/// and filed like the snowball.
pub const NEW_ENTITIES: &[(&str, &str, &str, &str)] = &[
    ("frostbite", "Frostbite", "hostile", "Hostile mobs"),
    ("ice_ball", "Ice Ball", "projectile", "Projectiles"),
];
