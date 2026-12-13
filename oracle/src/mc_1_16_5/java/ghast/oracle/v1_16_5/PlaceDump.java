package ghast.oracle.v1_16_5;

import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import io.netty.buffer.Unpooled;
import net.minecraft.block.BlockState;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.network.ClientPlayerEntity;
import net.minecraft.client.render.GameRenderer;
import net.minecraft.client.render.item.HeldItemRenderer;
import net.minecraft.entity.EntityPose;
import net.minecraft.item.Item;
import net.minecraft.item.ItemStack;
import net.minecraft.item.ItemUsageContext;
import net.minecraft.network.Packet;
import net.minecraft.network.PacketByteBuf;
import net.minecraft.network.packet.c2s.play.PlayerInteractBlockC2SPacket;
import net.minecraft.util.Identifier;
import net.minecraft.util.hit.BlockHitResult;
import net.minecraft.util.hit.HitResult;
import net.minecraft.util.math.BlockPos;
import net.minecraft.util.math.Direction;
import net.minecraft.util.registry.Registry;
import net.minecraft.world.GameMode;
import net.minecraft.world.chunk.ChunkSection;
import net.minecraft.world.chunk.WorldChunk;

import java.io.IOException;
import java.io.UncheckedIOException;
import java.lang.reflect.Method;
import java.util.function.Consumer;

/**
 * 1.16.5 right clicks on blocks through the real client: {@code place.jsonl.gz}.
 *
 * <p>The scenario of the 1.8.9 / 1.12.2 dumps with 1.16.5 blocks and items: per case the area
 * x -4..4, y 63..69, z -2..6 is rewritten (a stone floor at y 63, the clicked block at (0, 64 or 65,
 * 2), the block next to the clicked face, random blocks around it, no block entity of an earlier
 * case), the player near it (sometimes in the way) looking at a random point of a random face,
 * sneaking (the crouching pose and its box: the pose a tick of sneaking gives) or not, in a random
 * game mode, a random stack in the main hand and sometimes one in the off hand. Real: the
 * crosshair ({@code GameRenderer.updateTargetedEntity}), the use key ({@code
 * MinecraftClient.doItemUse}: {@code interactBlock} per hand with the block's {@code onUse}, the
 * stack's {@code useOnBlock} on the client world, the swing, {@code interactItem}). Faked: the
 * area is written straight into the chunk sections (no light, no neighbour updates: the client
 * world as a chunk packet leaves it), the game renderer is allocated (the use key only resets its
 * held item renderer's equip progress), the particle manager is silent.
 *
 * <p>First the facts lines {@code {"type":"use","id","class","own"}} (whether the item's class
 * has its own {@code useOnBlock}). Then per case: {@code {"case","mode","sneaking","pos","yaw",
 * "pitch","selected","held":hex,"offhand":hex,"blocks":[[x,y,z,state]...],"target":{...},
 * "packets":[...],"changed":[[x,y,z,before,after]...],"slot_after":hex,"offhand_after":hex}}.
 * Packets: {@code "p"} + the {@code block_place} body, {@code "o:"} + any other packet's class,
 * {@code ':'} and its body. After the {@code count} random cases come {@code count / 4} focused ones
 * (clicked blocks and held items from {@link #FOCUS_CLICKED} / {@link #FOCUS_HELD} more often, a random
 * food level, written as {@code "food"}).
 */
final class PlaceDump {
    private PlaceDump() {}

    static final int CASES = 4000;
    static final BlockPos BASE = new BlockPos(0, 64, 2);

    static final String[] CLICKED = {
        "stone", "grass_block", "dirt", "cobblestone", "oak_planks", "birch_planks", "bedrock", "sand", "gravel",
        "oak_log", "oak_log[axis=x]", "oak_leaves", "glass", "sandstone", "red_wool", "gold_block", "bricks", "tnt",
        "mossy_cobblestone", "obsidian", "snow_block", "clay", "netherrack", "glowstone", "stone_bricks",
        "nether_bricks", "end_stone", "quartz_block", "orange_terracotta", "terracotta",
        // partial / special
        "oak_slab", "oak_slab[type=top]", "oak_stairs", "oak_stairs[half=top]", "oak_fence", "iron_bars",
        "glass_pane", "snow", "snow[layers=4]", "grass", "dead_bush", "vine[south=true]", "torch", "redstone_wire",
        "farmland", "soul_sand", "cauldron", "white_carpet", "stone_pressure_plate", "oak_pressure_plate",
        "oak_trapdoor", "hopper", "anvil", "end_portal_frame", "cactus", "brown_mushroom", "dandelion",
        "tall_grass", "tall_grass[half=upper]", "seagrass", "cobblestone_wall", "scaffolding",
        // activated
        "chest[facing=north]", "crafting_table", "furnace[facing=north]", "dispenser", "note_block",
        "lever[face=wall,facing=east]", "stone_button[face=wall,facing=east]", "oak_door", "oak_fence_gate",
        "jukebox", "enchanting_table", "brewing_stand", "ender_chest", "beacon", "trapped_chest", "dropper",
        "red_bed", "repeater", "comparator", "cake", "dragon_egg", "barrel", "smoker", "lectern", "grindstone",
        "stonecutter", "bell", "composter", "campfire", "loom", "cartography_table", "smithing_table",
        "fletching_table", "respawn_anchor", "iron_door", "iron_trapdoor", "daylight_detector", "flower_pot",
        "white_shulker_box", "command_block", "structure_block", "redstone_ore",
        // fluids (the crosshair passes them)
        "water", "lava",
        // 1.9 - 1.16
        "end_rod", "purpur_block", "purpur_pillar", "red_nether_bricks", "bone_block", "observer",
        "white_concrete", "white_glazed_terracotta", "magma_block", "grass_path", "honey_block", "target",
        "crying_obsidian", "chain", "lodestone", "crimson_nylium", "basalt", "blackstone", "soul_soil",
        "lantern", "sea_pickle", "kelp", "brain_coral_block", "packed_ice", "ice", "slime_block", "podzol",
        "mycelium", "coarse_dirt",
    };

    static final String[] TARGET = {
        "air", "air", "air", "air", "air", "air", "air", "air", "water", "water[level=3]", "lava", "lava[level=2]",
        "grass", "dead_bush", "snow", "snow[layers=6]", "vine[north=true]", "fire", "stone", "dirt", "glass", "torch",
        "redstone_wire", "white_carpet", "tall_grass", "tall_grass[half=upper]", "seagrass", "fern", "kelp",
        "scaffolding",
    };

    static final String[] AROUND = {
        "stone", "dirt", "oak_planks", "glass", "oak_slab", "oak_fence", "oak_leaves", "grass_block", "sand",
        "water", "cactus", "chest",
    };

    static final String[] HELD = {
        "stone", "grass_block", "dirt", "cobblestone", "oak_planks", "sand", "gravel", "oak_log", "glass",
        "sandstone", "white_wool", "bricks", "tnt", "mossy_cobblestone", "obsidian", "ice", "snow_block", "clay",
        "netherrack", "glowstone", "stone_bricks", "nether_bricks", "quartz_block", "terracotta", "acacia_log",
        "hay_block", "coal_block", "packed_ice", "oak_sapling", "oak_leaves", "dispenser", "note_block",
        "powered_rail", "detector_rail", "sticky_piston", "cobweb", "grass", "dead_bush", "piston", "dandelion",
        "brown_mushroom", "red_mushroom", "oak_slab", "torch", "oak_stairs", "chest", "crafting_table", "furnace",
        "ladder", "rail", "cobblestone_stairs", "lever", "stone_pressure_plate", "oak_pressure_plate",
        "redstone_torch", "stone_button", "snow", "cactus", "oak_fence", "pumpkin", "jack_o_lantern", "oak_trapdoor",
        "iron_bars", "glass_pane", "vine", "oak_fence_gate", "brick_stairs", "lily_pad", "nether_brick_stairs",
        "enchanting_table", "end_portal_frame", "stone_slab", "ender_chest", "tripwire_hook", "spruce_stairs",
        "beacon", "cobblestone_wall", "oak_button", "anvil", "trapped_chest", "daylight_detector", "hopper",
        "dropper", "iron_trapdoor", "white_carpet", "sunflower", "tall_grass", "red_sandstone_slab", "white_banner",
        "end_rod", "chorus_flower", "purpur_block", "purpur_pillar", "purpur_stairs", "purpur_slab", "magma_block",
        "bone_block", "observer", "white_shulker_box", "white_concrete", "white_glazed_terracotta",
        "white_concrete_powder", "structure_block", "command_block", "scaffolding", "lantern", "campfire", "bell",
        "barrel", "lectern", "composter", "chain", "honey_block", "target", "seagrass", "kelp", "sea_pickle",
        "turtle_egg", "conduit", "crimson_fungus", "weeping_vines", "twisting_vines", "soul_torch",
        "polished_blackstone_button", "respawn_anchor", "smooth_stone_slab", "oak_sign", "player_head",
        "skeleton_skull", "flower_pot", "repeater", "comparator", "cake", "redstone", "string", "sugar_cane",
        "brewing_stand", "cauldron", "red_bed", "oak_door", "iron_door",
        // items that use the clicked block or place a non-block
        "bucket", "water_bucket", "lava_bucket", "flint_and_steel", "fire_charge", "bone_meal", "cocoa_beans",
        "wheat_seeds", "carrot", "potato", "beetroot_seeds", "nether_wart", "melon_seeds", "pumpkin_seeds",
        "wooden_hoe", "iron_shovel", "iron_axe", "shears", "painting", "item_frame", "armor_stand", "minecart",
        "oak_boat", "lead", "music_disc_cat", "ender_eye", "firework_rocket", "pig_spawn_egg", "glass_bottle",
        "honeycomb", "end_crystal", "filled_map", "map", "egg", "snowball", "apple", "stick",
        "diamond_sword", "bow", "shield", "elytra", "iron_chestplate", "totem_of_undying", "experience_bottle",
    };

    /**
     * The focused cases' clicked blocks (appended after the random ones): blocks whose {@code onUse}
     * reads the hunger, the held item, its own state or the hit point.
     */
    static final String[] FOCUS_CLICKED = {
        "cake", "cake[bites=3]", "cake[bites=6]", "cauldron", "cauldron[level=1]", "cauldron[level=2]",
        "cauldron[level=3]", "bell", "bell[facing=east]", "bell[attachment=ceiling]",
        "bell[attachment=single_wall,facing=east]", "bell[attachment=double_wall,facing=north]",
        "sweet_berry_bush", "sweet_berry_bush[age=1]", "sweet_berry_bush[age=2]", "sweet_berry_bush[age=3]",
        "flower_pot", "potted_poppy", "potted_cactus", "redstone_ore", "beehive", "beehive[honey_level=5]",
        "bee_nest[honey_level=5]", "lectern", "lectern[has_book=true]", "respawn_anchor",
        "respawn_anchor[charges=2]", "respawn_anchor[charges=4]", "composter", "composter[level=3]",
        "composter[level=7]", "composter[level=8]",
    };

    /** The focused cases' held items: the items those blocks read, the place-rule gap families. */
    static final String[] FOCUS_HELD = {
        "water_bucket", "bucket", "glass_bottle", "potion", "leather_chestplate", "white_banner", "glowstone",
        "shears", "poppy", "oak_sapling", "cactus", "bone_meal", "sweet_berries", "wheat_seeds",
        "kelp", "apple", "oak_leaves", "white_shulker_box", "stone", "cake", "bread",
        "oak_door", "iron_door", "red_bed", "white_bed", "rail", "powered_rail", "detector_rail", "activator_rail",
        "oak_trapdoor", "iron_trapdoor", "oak_fence_gate", "torch", "soul_torch", "redstone_torch", "oak_sign",
        "skeleton_skull", "player_head", "lever", "oak_button", "stone_button", "ladder", "tripwire_hook",
    };

    static GameRenderer renderer;
    static Method doItemUse;
    static Method syncSelectedSlot;

    static void cases(long seed, int count, Consumer<String> sink) {
        Harness.init();
        Scenario sc = new Scenario("place").spawn(0.5, 64, 0.5, 0, 0);
        sc.fill(-4, 63, -3, 4, 63, 7, States.id("minecraft:stone"), 0);
        Harness.Run run = new Harness.Run(sc);
        MinecraftClient c = MinecraftClient.getInstance();
        prepare(c);
        PlaceDump.facts(sink);
        for (int i = 0; i < count; i++) {
            sink.accept(one(run, c, new Rng(seed * 1_000_117L + i + 11), i, false));
        }
        // the focused cases, appended (the lines above stay as they were): a random food level,
        // the gap blocks and items more often
        for (int i = count; i < count + count / 4; i++) {
            sink.accept(one(run, c, new Rng(seed * 1_000_117L + i + 11), i, true));
        }
        // the bell's hit height, appended: BellBlock.isPointOnBell compares the double
        // `hit.y - pos.y` with 0.8124F, so a hit up to one float step above it (which the float
        // cursor rounds down to 0.8124F) passes; an empty hand clicks the north face of a floor
        // bell at that height (pitch 0: the hit's y is the eyes' y)
        int k = count + count / 4;
        for (double eps : BELL_EPS) {
            sink.accept(one(run, c, new Rng(seed * 1_000_117L + k + 11), k, false, eps));
            k++;
        }
        run.player.getHungerManager().setFoodLevel(20);
        run.player.input.sneaking = false;
        run.player.setPose(EntityPose.STANDING);
        run.player.inventory.offHand.set(0, ItemStack.EMPTY);
        c.interactionManager.setGameMode(GameMode.SURVIVAL);
    }

    /** The stub game renderer, the reflected use key and slot sync, the dummy profiler. */
    static void prepare(MinecraftClient c) {
        if (renderer == null) {
            renderer = Reflect.allocate(GameRenderer.class);
            Reflect.set(GameRenderer.class, renderer, "client", c);
            Reflect.set(GameRenderer.class, renderer, "camera", Reflect.get(GameRenderer.class, c.gameRenderer, "camera"));
            Reflect.set(GameRenderer.class, renderer, "firstPersonRenderer", Reflect.allocate(HeldItemRenderer.class));
            try {
                doItemUse = MinecraftClient.class.getDeclaredMethod("doItemUse");
                doItemUse.setAccessible(true);
                syncSelectedSlot = net.minecraft.client.network.ClientPlayerInteractionManager.class.getDeclaredMethod("syncSelectedSlot");
                syncSelectedSlot.setAccessible(true);
            } catch (NoSuchMethodException e) {
                throw new IllegalStateException(e);
            }
        }
        if (c.getProfiler() == null) {
            Reflect.set(MinecraftClient.class, c, "profiler", net.minecraft.util.profiler.DummyProfiler.INSTANCE);
        }
        // FlowableFluid caches a fluid state's ray shape (items' rays with fluids) the first time
        // it is asked for, with the height at that position (a full block under the same fluid):
        // ask for every state once with nothing above, as a client sees most fluids first, so no
        // case depends on an earlier one
        for (net.minecraft.fluid.Fluid f : new net.minecraft.fluid.Fluid[] {net.minecraft.fluid.Fluids.WATER,
                net.minecraft.fluid.Fluids.FLOWING_WATER, net.minecraft.fluid.Fluids.LAVA, net.minecraft.fluid.Fluids.FLOWING_LAVA}) {
            for (net.minecraft.fluid.FluidState fs : f.getStateManager().getStates()) {
                fs.getShape(c.world, new BlockPos(0, 120, 0));
            }
        }
    }

    private static void facts(Consumer<String> sink) {
        // facts: per item whether its class has its own use on a block (`useOnBlock`)
        for (Item item : Registry.ITEM) {
            boolean own;
            try {
                own = item.getClass().getMethod("useOnBlock", ItemUsageContext.class).getDeclaringClass() != Item.class;
            } catch (NoSuchMethodException e) {
                throw new IllegalStateException(e);
            }
            sink.accept("{\"type\":\"use\",\"id\":" + Registry.ITEM.getRawId(item) + ",\"class\":\"" + item.getClass().getSimpleName()
                    + "\",\"own\":" + own + "}");
        }
        // facts: per block item its block and which placement methods the block's class overrides
        for (Item item : Registry.ITEM) {
            if (item instanceof net.minecraft.item.BlockItem bi) {
                net.minecraft.block.Block bl = bi.getBlock();
                sink.accept("{\"type\":\"block_item\",\"id\":" + Registry.ITEM.getRawId(item)
                        + ",\"block\":\"" + Registry.BLOCK.getId(bl).getPath()
                        + "\",\"item_class\":\"" + item.getClass().getSimpleName()
                        + "\",\"block_class\":\"" + bl.getClass().getSimpleName()
                        + "\",\"can_place_at\":\"" + declaring(bl.getClass(), "canPlaceAt", BlockState.class,
                                net.minecraft.world.WorldView.class, BlockPos.class)
                        + "\",\"placement\":\"" + declaring(bl.getClass(), "getPlacementState",
                                net.minecraft.item.ItemPlacementContext.class)
                        + "\",\"can_replace\":\"" + declaring(bl.getClass(), "canReplace", BlockState.class,
                                net.minecraft.item.ItemPlacementContext.class)
                        + "\",\"on_use\":\"" + declaring(bl.getClass(), "onUse", BlockState.class,
                                net.minecraft.world.World.class, BlockPos.class, net.minecraft.entity.player.PlayerEntity.class,
                                net.minecraft.util.Hand.class, BlockHitResult.class)
                        + "\"}");
            }
        }
    }

    static String pick(Rng r, String[] a) {
        return a[r.nextInt(a.length)];
    }

    static int state(String spec) {
        return States.id(spec.contains(":") ? spec : "minecraft:" + spec);
    }

    static void set(Harness.Run run, int x, int y, int z, int id) {
        WorldChunk chunk = run.world.getChunk(x >> 4, z >> 4);
        ChunkSection[] sections = chunk.getSectionArray();
        if (sections[y >> 4] == null) {
            sections[y >> 4] = new ChunkSection((y >> 4) << 4);
        }
        sections[y >> 4].setBlockState(x & 15, y & 15, z & 15, States.byId(id), false);
    }

    static Item item(String name) {
        return Registry.ITEM.get(new Identifier("minecraft", name));
    }

    /** The bell cases' hit heights above {@code (double) 0.8124F}. */
    static final double[] BELL_EPS = {-1e-8, 0.0, 1e-8, 2.9e-8, 4e-8};

    private static String one(Harness.Run run, MinecraftClient c, Rng r, int index, boolean focus) {
        return one(run, c, r, index, focus, Double.NaN);
    }

    /** {@code bellEps} not NaN: the random case is replaced by a bell case at that height. */
    private static String one(Harness.Run run, MinecraftClient c, Rng r, int index, boolean focus, double bellEps) {
        ClientPlayerEntity player = run.player;
        int food = focus ? r.nextInt(21) : 20;
        player.getHungerManager().setFoodLevel(food);
        for (int x = -4; x <= 4; x++) {
            for (int z = -2; z <= 6; z++) {
                for (int y = 63; y <= 69; y++) {
                    run.world.removeBlockEntity(new BlockPos(x, y, z));
                }
                set(run, x, 63, z, r.chance(0.1) ? state(pick(r, AROUND)) : state("stone"));
                for (int y = 64; y <= 69; y++) {
                    set(run, x, y, z, 0);
                }
            }
        }
        BlockPos pos = r.chance(0.6) ? BASE : BASE.up();
        String clicked = focus && r.chance(0.6) ? pick(r, FOCUS_CLICKED) : pick(r, CLICKED);
        set(run, pos.getX(), pos.getY(), pos.getZ(), state(clicked));
        if (pos.getY() == 65) {
            set(run, pos.getX(), 64, pos.getZ(), r.chance(0.7) ? state("stone") : state(pick(r, AROUND)));
        }
        int face = r.nextInt(6);
        Direction dir = Direction.byId(face);
        BlockPos target = pos.offset(dir);
        if (target.getY() >= 64) {
            set(run, target.getX(), target.getY(), target.getZ(), state(pick(r, TARGET)));
        }
        for (int k = r.nextInt(6); k > 0; k--) {
            BlockPos q = target.add(r.nextInt(3) - 1, r.nextInt(3) - 1, r.nextInt(3) - 1);
            if (!q.equals(pos) && !q.equals(target) && q.getY() >= 64) {
                set(run, q.getX(), q.getY(), q.getZ(), state(pick(r, AROUND)));
            }
        }
        // a block entity for the clicked block that has one (as a chunk packet brings it)
        BlockState cs = run.world.getBlockState(pos);
        if (cs.getBlock() instanceof net.minecraft.block.BlockEntityProvider p) {
            net.minecraft.block.entity.BlockEntity be = p.createBlockEntity(run.world);
            if (be != null) {
                run.world.setBlockEntity(pos, be);
            }
        }
        double m = r.nextDouble();
        GameMode mode = m < 0.7 ? GameMode.SURVIVAL : m < 0.9 ? GameMode.CREATIVE : m < 0.95 ? GameMode.ADVENTURE : GameMode.SPECTATOR;
        c.interactionManager.setGameMode(mode);
        boolean sneaking = r.chance(0.2);
        player.input.sneaking = sneaking;
        // the pose a tick of sneaking gives (its eyes and its box)
        player.setPose(sneaking && mode != GameMode.SPECTATOR ? EntityPose.CROUCHING : EntityPose.STANDING);
        ItemStack held = ItemStack.EMPTY;
        if (r.chance(0.92)) {
            Item it = item(focus && r.chance(0.6) ? pick(r, FOCUS_HELD) : pick(r, HELD));
            int n = r.chance(0.3) ? 1 : r.range(1, Math.max(1, it.getMaxCount()));
            held = new ItemStack(it, n);
            if (it.isDamageable() && r.chance(0.2)) {
                held.setDamage(r.nextInt(it.getMaxDamage()));
            }
        }
        // no armor an earlier case equipped
        for (int k = 0; k < player.inventory.armor.size(); k++) {
            player.inventory.armor.set(k, ItemStack.EMPTY);
        }
        player.inventory.selectedSlot = r.nextInt(9);
        player.inventory.main.set(player.inventory.selectedSlot, held);
        player.inventory.offHand.set(0, r.chance(0.15) ? new ItemStack(item(pick(r, HELD))) : ItemStack.EMPTY);
        double px, py = 64.0, pz;
        if (r.chance(0.25)) {
            px = target.getX() + 0.5 + (r.nextDouble() - 0.5) * 1.8;
            pz = target.getZ() + 0.5 + (r.nextDouble() - 0.5) * 1.8;
            py = r.chance(0.5) ? 64.0 : 64.0 + r.nextInt(2);
        } else {
            px = -1.5 + r.nextDouble() * 3.0;
            pz = -0.5 + r.nextDouble() * 1.5;
        }
        for (int y = (int) Math.floor(py); y <= (int) Math.floor(py) + 1; y++) {
            BlockPos q = new BlockPos(Math.floor(px), y, Math.floor(pz));
            if (!q.equals(pos) && !q.equals(target)) {
                set(run, q.getX(), q.getY(), q.getZ(), 0);
            }
        }
        player.updatePosition(px, py, pz);
        player.setOnGround(true);
        double eyeY = py + player.getStandingEyeHeight();
        Direction lookFace = r.chance(0.7) ? dir : Direction.byId(r.nextInt(6));
        double hx = pos.getX() + 0.5 + lookFace.getOffsetX() * 0.5 + (lookFace.getOffsetX() == 0 ? r.nextDouble() - 0.5 : 0) * 0.98;
        double hy = pos.getY() + 0.5 + lookFace.getOffsetY() * 0.5 + (lookFace.getOffsetY() == 0 ? r.nextDouble() - 0.5 : 0) * 0.98;
        double hz = pos.getZ() + 0.5 + lookFace.getOffsetZ() * 0.5 + (lookFace.getOffsetZ() == 0 ? r.nextDouble() - 0.5 : 0) * 0.98;
        double dx = hx - px, dy = hy - eyeY, dz = hz - pz;
        float yaw = (float) (Math.toDegrees(Math.atan2(dz, dx)) - 90.0);
        float pitch = (float) -Math.toDegrees(Math.atan2(dy, Math.sqrt(dx * dx + dz * dz)));
        player.yaw = yaw;
        player.pitch = pitch;
        player.prevYaw = yaw;
        player.prevPitch = pitch;
        player.headYaw = yaw;
        if (!Double.isNaN(bellEps)) {
            for (int x = -4; x <= 4; x++) {
                for (int z = -2; z <= 6; z++) {
                    for (int y = 63; y <= 69; y++) {
                        run.world.removeBlockEntity(new BlockPos(x, y, z));
                        set(run, x, y, z, y == 63 ? state("stone") : 0);
                    }
                }
            }
            // the bell a block up (on stone), so that the eyes at its 0.8124 keep the feet in the air
            set(run, BASE.getX(), BASE.getY(), BASE.getZ(), state("stone"));
            set(run, BASE.getX(), BASE.getY() + 1, BASE.getZ(), state("bell"));
            run.world.setBlockEntity(BASE.up(), new net.minecraft.block.entity.BellBlockEntity());
            mode = GameMode.SURVIVAL;
            c.interactionManager.setGameMode(mode);
            sneaking = false;
            player.input.sneaking = false;
            player.setPose(EntityPose.STANDING);
            held = ItemStack.EMPTY;
            player.inventory.main.set(player.inventory.selectedSlot, held);
            player.inventory.offHand.set(0, ItemStack.EMPTY);
            px = 0.5;
            pz = 0.5;
            py = 65.0 + (double) 0.8124F + bellEps - player.getStandingEyeHeight();
            player.updatePosition(px, py, pz);
            player.setOnGround(true);
            yaw = 0.0F;
            pitch = 0.0F;
            player.yaw = yaw;
            player.pitch = pitch;
            player.prevYaw = yaw;
            player.prevPitch = pitch;
            player.headYaw = yaw;
        }

        StringBuilder b = new StringBuilder(4096);
        b.append("{\"case\":").append(index).append(",\"mode\":\"").append(mode.getName()).append("\",\"sneaking\":").append(sneaking);
        b.append(",\"pos\":[").append(f64(px)).append(',').append(f64(py)).append(',').append(f64(pz)).append(']');
        b.append(",\"yaw\":").append(f32(yaw)).append(",\"pitch\":").append(f32(pitch));
        if (focus) {
            b.append(",\"food\":").append(food);
        }
        b.append(",\"selected\":").append(player.inventory.selectedSlot);
        b.append(",\"held\":\"").append(ClickDump.hex(held)).append('"');
        b.append(",\"offhand\":\"").append(ClickDump.hex(player.inventory.offHand.get(0))).append('"');
        int[][] before = area(run);
        b.append(",\"blocks\":[");
        boolean first = true;
        for (int[] q : before) {
            if (q[3] != 0) {
                b.append(first ? "" : ",").append('[').append(q[0]).append(',').append(q[1]).append(',').append(q[2]).append(',').append(q[3]).append(']');
                first = false;
            }
        }
        b.append(']');

        Object was = c.gameRenderer;
        net.minecraft.client.particle.ParticleManager particles = c.particleManager;
        Reflect.set(MinecraftClient.class, c, "gameRenderer", renderer);
        Reflect.set(MinecraftClient.class, c, "particleManager", SilentParticleManager.get());
        CapturingConnection net = Harness.connection;
        try {
            c.crosshairTarget = null;
            renderer.updateTargetedEntity(1.0F);
            HitResult t = c.crosshairTarget;
            b.append(",\"target\":");
            if (t == null) {
                b.append("null");
            } else {
                b.append("{\"type\":\"").append(t.getType().name()).append('"');
                if (t instanceof BlockHitResult bh && t.getType() == HitResult.Type.BLOCK) {
                    BlockPos tp = bh.getBlockPos();
                    b.append(",\"pos\":[").append(tp.getX()).append(',').append(tp.getY()).append(',').append(tp.getZ())
                            .append("],\"face\":").append(bh.getSide().getId()).append(",\"inside\":").append(bh.isInsideBlock());
                }
                b.append(",\"hit\":[").append(f64(t.getPos().x)).append(',').append(f64(t.getPos().y)).append(',').append(f64(t.getPos().z)).append(']');
                b.append('}');
            }
            syncSelectedSlot.invoke(c.interactionManager);
            net.sent.clear();
            Reflect.setInt(MinecraftClient.class, c, "itemUseCooldown", 0);
            if (t != null) {
                doItemUse.invoke(c);
            }
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        } finally {
            Reflect.set(MinecraftClient.class, c, "gameRenderer", was);
            Reflect.set(MinecraftClient.class, c, "particleManager", particles);
        }
        b.append(",\"packets\":[");
        for (int k = 0; k < net.sent.size(); k++) {
            Packet<?> p = net.sent.get(k);
            b.append(k > 0 ? "," : "").append('"');
            if (p instanceof PlayerInteractBlockC2SPacket q) {
                b.append('p').append(body(q));
            } else {
                b.append("o:").append(p.getClass().getSimpleName()).append(':').append(body(p));
            }
            b.append('"');
        }
        b.append(']');
        net.sent.clear();
        int[][] after = area(run);
        b.append(",\"changed\":[");
        first = true;
        for (int k = 0; k < before.length; k++) {
            if (before[k][3] != after[k][3]) {
                int[] q = after[k];
                b.append(first ? "" : ",").append('[').append(q[0]).append(',').append(q[1]).append(',').append(q[2]).append(',')
                        .append(before[k][3]).append(',').append(q[3]).append(']');
                first = false;
            }
        }
        b.append(']');
        b.append(",\"slot_after\":\"").append(ClickDump.hex(player.inventory.main.get(player.inventory.selectedSlot))).append('"');
        b.append(",\"offhand_after\":\"").append(ClickDump.hex(player.inventory.offHand.get(0))).append("\"}");
        player.inventory.main.set(player.inventory.selectedSlot, ItemStack.EMPTY);
        return b.toString();
    }

    static int[][] area(Harness.Run run) {
        int[][] out = new int[9 * 7 * 9][];
        int k = 0;
        for (int x = -4; x <= 4; x++) {
            for (int y = 63; y <= 69; y++) {
                for (int z = -2; z <= 6; z++) {
                    out[k++] = new int[] {x, y, z, States.id(run.world.getBlockState(new BlockPos(x, y, z)))};
                }
            }
        }
        return out;
    }

    /** The simple name of the class that declares {@code name} for {@code c}. */
    private static String declaring(Class<?> c, String name, Class<?>... args) {
        for (Class<?> k = c; k != null; k = k.getSuperclass()) {
            try {
                k.getDeclaredMethod(name, args);
                return k.getSimpleName();
            } catch (NoSuchMethodException e) {
                // the superclass then
            }
        }
        return "?";
    }

        static String body(Packet<?> p) {
        PacketByteBuf buf = new PacketByteBuf(Unpooled.buffer());
        try {
            p.write(buf);
        } catch (IOException e) {
            throw new UncheckedIOException(e);
        }
        StringBuilder s = new StringBuilder();
        while (buf.isReadable()) {
            int v = buf.readUnsignedByte();
            s.append(Character.forDigit(v >> 4, 16)).append(Character.forDigit(v & 15, 16));
        }
        return s.toString();
    }

    static String f64(double v) {
        return "[" + v + ",\"" + String.format("%016x", Double.doubleToRawLongBits(v)) + "\"]";
    }

    static String f32(float v) {
        return "[" + v + ",\"" + String.format("%08x", Float.floatToRawIntBits(v)) + "\"]";
    }
}
