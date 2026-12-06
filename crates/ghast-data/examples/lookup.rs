//! What `ghast-data` gives on its own: static game facts per version, no parsing at run time.
//!
//! Looks up the same things on 1.8.9 (`v1_8`, `id << 4 | meta` states), 1.16.5 (`v1_16_5`,
//! global palette with properties) and 26.1 (`v26_1`, facts from the jar): a block state's
//! collision boxes, a block's movement facts (ice friction, soul sand speed), a neighbour-dependent
//! shape, an item's stack size and durability, a food, an entity's vanilla size, and on 26.1 how
//! many ticks a block takes to break with a given tool.
//!
//! ```sh
//! cargo run -p ghast-data --example lookup
//! ```

use ghast_data::{Aabb, BreakTime, ShapeDependency, VanillaEntitySize};

fn main() {
    v1_8();
    v1_16_5();
    v26_1();
}

fn boxes(label: &str, boxes: &[Aabb]) {
    println!("  {label}: {} box(es)", boxes.len());
    for b in boxes {
        println!(
            "    [{} {} {}] .. [{} {} {}]",
            b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z
        );
    }
}

/// The oracle-measured size right after spawning, and the baby variant as the client applies it.
fn entity(label: &str, size: Option<&VanillaEntitySize>) {
    let Some(size) = size else { return };
    if let Some(d) = size.default_dimensions() {
        println!(
            "  {label}: {} x {}, eyes at {}",
            d.width, d.height, d.eye_height
        );
    }
    if let Some(d) = size.baby() {
        println!("  {label} baby: {} x {}", d.width, d.height);
    }
}

fn v1_8() {
    use ghast_data::v1_8::{self, Block, BlockState, Item};
    println!("== 1.8.9");

    // A state is `id << 4 | meta`; meta 8 of the stone slab is the top half.
    let top_slab = BlockState::from_raw(44 << 4 | 8).expect("registered state");
    boxes("stone_slab meta 8 (top half)", top_slab.shape());
    // Soul sand's box is 0.875 high (the landing height anticheats check).
    boxes("soul_sand", BlockState::new(Block::SOUL_SAND, 0).shape());

    let ice = Block::ICE.physics();
    println!("  ice slipperiness {}", ice.slipperiness);
    // Fences take their shape from the neighbours: the table never pretends it is static.
    if let ShapeDependency::Neighbours(rule) = Block::FENCE.shape_dependency() {
        println!("  fence shape depends on its neighbours ({rule:?})");
    }

    let pick = Item::from_name("diamond_pickaxe").expect("known item");
    let info = pick.info();
    println!(
        "  item {} (id {}): stack {}, durability {:?}",
        info.name, info.id, info.stack_size, info.max_durability
    );
    if let Some(food) = v1_8::food(Item::from_name("bread").expect("known item").id()) {
        println!(
            "  food {}: {} points, saturation {}",
            food.name, food.food_points, food.saturation
        );
    }
    // 1.8 entity sizes are keyed by the legacy registry name. A 1.8.9 baby zombie keeps the
    // adult box on the client.
    entity("Zombie", v1_8::vanilla_entity_size("Zombie"));
}

fn v1_16_5() {
    use ghast_data::v1_16_5::{Block, Property};
    println!("== 1.16.5");

    let stairs = Block::OAK_STAIRS
        .state_with(&[(Property::Facing, "east"), (Property::Half, "top")])
        .expect("valid properties");
    println!("  {stairs}");
    let c = stairs.collision();
    boxes("its collision", c.boxes);
    println!(
        "  soul_sand speed factor {}",
        Block::SOUL_SAND.physics().speed_factor
    );
    entity("zombie", ghast_data::v1_16_5::vanilla_entity_size("zombie"));
}

fn v26_1() {
    use ghast_data::v26_1::dig::{DigConditions, break_time, destroy_progress_with};
    use ghast_data::v26_1::{BlockState, Item};
    println!("== 26.1");

    // States parse from the vanilla string form.
    let slab = BlockState::parse("oak_slab[type=top]").expect("valid state");
    println!("  {slab} (palette id {})", slab.id());
    boxes("its collision", slab.voxel_shape().boxes);

    let ice = BlockState::parse("ice").expect("valid state").block();
    println!("  ice friction {}", ice.data().friction);

    let pick = Item::from_name("iron_pickaxe").expect("known item");
    let data = pick.data();
    println!(
        "  item {}: stack {}, durability {:?}",
        data.name, data.max_stack_size, data.max_damage
    );
    if let Some(food) = Item::from_name("bread").and_then(|i| i.food()) {
        println!(
            "  bread: {} nutrition, saturation {}",
            food.nutrition, food.saturation
        );
    }
    entity("zombie", ghast_data::v26_1::vanilla_entity_size("zombie"));

    // Breaking stone: progress per tick from the tool, then vanilla's tick count.
    let stone = BlockState::parse("stone").expect("valid state");
    for held in [None, Some(pick)] {
        let per_tick = destroy_progress_with(stone, held, &DigConditions::default());
        let ticks = match break_time(per_tick, 0, 10_000) {
            BreakTime::Instant => "instant".to_string(),
            BreakTime::Ticks(n) => format!("broken on tick {n}"),
            BreakTime::Never => "never".to_string(),
        };
        let with = held.map_or("hand", |i| i.name());
        println!("  stone with {with}: {per_tick} per tick -> {ticks}");
    }
}
