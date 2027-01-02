package ghast.oracle.modern;

import ghast.oracle.Json;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.InteractionResult;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;
import net.minecraft.world.item.alchemy.PotionContents;
import net.minecraft.world.item.alchemy.Potions;
import net.minecraft.world.level.EmptyBlockGetter;
import net.minecraft.world.level.GameType;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.BonemealableBlock;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.properties.BlockStateProperties;
import net.minecraft.world.level.block.state.properties.ChestType;
import net.minecraft.world.level.block.state.properties.DoubleBlockHalf;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.Vec3;

import java.util.ArrayList;
import java.util.List;
import java.util.Random;
import java.util.function.Consumer;

/**
 * What the items that work on a block do on the real client ({@code MultiPlayerGameMode.useItemOn} → the
 * item's {@code useOn}): tools, honeycomb, flint and steel, bone meal, ... Golden {@code item_use.jsonl.gz},
 * every modern version. Schema: oracle/README.md, "item_use.jsonl.gz".
 */
final class ItemUseDump {
    private ItemUseDump() {}

    /** The items clicked on every block. */
    private static final String[] ITEMS = {
        "iron_hoe", "iron_shovel", "iron_axe", "honeycomb", "flint_and_steel", "fire_charge", "bone_meal", "shears", "brush", "ender_eye",
    };
    /** At most this many states of a block in the `blocks` lines. */
    private static final int STATES = 6;
    /** The scenes fill {@code -R..R} around the clicked block on each axis (a portal frame reaches farther). */
    private static final int R = 2;
    private static final int SCENES = 5000;
    /** The clicked block of a scene (x, z; its y varies). */
    private static final int X = 1;
    private static final int Z = 2;

    private enum Situation {
        UP, DOWN, EAST, COVERED, OFF, SHIELD, SHIELD_SNEAKING, ADVENTURE
    }

    private static Harness.Run run;

    static void lines(Consumer<String> sink) {
        try {
            run = BlockUseDump.start();
            facts(sink);
            List<BlockState> states = new ArrayList<>();
            for (Block b : BuiltInRegistries.BLOCK) {
                List<BlockState> all = b.getStateDefinition().getPossibleStates();
                int count = Math.min(all.size(), STATES);
                int stride = all.size() <= STATES ? 1 : (all.size() / STATES) | 1;
                for (int i = 0; i < count; i++) {
                    states.add(all.get(i * stride % all.size()));
                }
            }
            Json j = new Json().beginObject().field("type", "states").key("states").beginArray();
            states.forEach(s -> j.value(States.id(s)));
            sink.accept(j.endArray().endObject().toString());
            for (String item : ITEMS) {
                for (Situation st : Situation.values()) {
                    blocksLine(sink, item, st, states);
                }
            }
            for (String s : new String[] {"minecraft:stone", "minecraft:dirt", "minecraft:grass_block", "minecraft:oak_log", "minecraft:weathered_copper",
                    "minecraft:waxed_copper_block", "minecraft:rail", "minecraft:white_banner", "minecraft:lodestone", "minecraft:end_portal_frame",
                    "minecraft:campfire", "minecraft:obsidian", "minecraft:wheat", "minecraft:kelp"}) {
                itemsLine(sink, state(s));
            }
            reach = 4;
            for (int i = 0; i < SCENES; i++) {
                scene(sink, new Random(i * 7919L + 1), i);
            }
            clear(80);
        } catch (Exception e) {
            throw new IllegalStateException(e);
        }
    }

    /** Per state id {@code 1} when its top face holds (`isFaceSturdy(UP)`) and when it lets the sky's light down, per block {@code 1} when fire burns on it. */
    private static void facts(Consumer<String> sink) throws ReflectiveOperationException {
        var canBurn = net.minecraft.world.level.block.FireBlock.class.getDeclaredMethod("canBurn", BlockState.class);
        canBurn.setAccessible(true);
        StringBuilder up = new StringBuilder();
        StringBuilder light = new StringBuilder();
        StringBuilder burns = new StringBuilder();
        for (BlockState s : Block.BLOCK_STATE_REGISTRY) {
            up.append(s.isFaceSturdy(EmptyBlockGetter.INSTANCE, BlockPos.ZERO, Direction.UP) ? '1' : '0');
            light.append(s.propagatesSkylightDown() ? '1' : '0');
        }
        for (Block b : BuiltInRegistries.BLOCK) {
            BlockState s = b.defaultBlockState();
            if (s.hasProperty(BlockStateProperties.WATERLOGGED)) {
                s = s.setValue(BlockStateProperties.WATERLOGGED, false);
            }
            burns.append((boolean) canBurn.invoke(Blocks.FIRE, s) ? '1' : '0');
        }
        sink.accept(new Json().beginObject().field("type", "facts").field("sturdy_up", up.toString()).field("light_down", light.toString()).field("burns", burns.toString())
                .endObject().toString());
    }

    private static BlockState state(String spec) {
        return States.byId(States.id(spec));
    }

    private static ItemStack stack(String name) {
        Item it = BuiltInRegistries.ITEM.getValue(Identifier.withDefaultNamespace(name));
        return new ItemStack(it, Math.min(16, it.getDefaultMaxStackSize()));
    }

    /** One letter per state; `changes`: `[index, dx, dy, dz, state]` for what the client changes around it. */
    private static void blocksLine(Consumer<String> sink, String item, Situation st, List<BlockState> states) {
        int y = 80;
        StringBuilder r = new StringBuilder();
        List<int[]> changes = new ArrayList<>();
        clear(y);
        for (int i = 0; i < states.size(); i++) {
            put(0, y, 0, states.get(i));
            put(0, y + 1, 0, st == Situation.COVERED ? Blocks.STONE.defaultBlockState() : Blocks.AIR.defaultBlockState());
            InteractionHand hand = st == Situation.OFF ? InteractionHand.OFF_HAND : InteractionHand.MAIN_HAND;
            hold(hand, stack(item), st == Situation.SHIELD || st == Situation.SHIELD_SNEAKING);
            CollisionDump.sneak(run, st == Situation.SHIELD_SNEAKING);
            run.player.setShiftKeyDown(st == Situation.SHIELD_SNEAKING);
            Direction face = st == Situation.DOWN ? Direction.DOWN : st == Situation.EAST ? Direction.EAST : Direction.UP;
            BlockState[] before = region(y);
            r.append(click(hand, y, face, st == Situation.ADVENTURE ? GameType.ADVENTURE : GameType.SURVIVAL));
            BlockState[] after = region(y);
            for (int k = 0; k < after.length; k++) {
                if (after[k] != before[k]) {
                    int[] d = at(k, reach);
                    changes.add(new int[] {i, d[0], d[1], d[2], States.id(after[k])});
                }
            }
            restore(y, before);
        }
        CollisionDump.sneak(run, false);
        run.player.setShiftKeyDown(false);
        Json j = new Json().beginObject().field("type", "blocks").field("item", item).field("situation", st.name().toLowerCase(java.util.Locale.ROOT))
                .field("results", r.toString()).key("changes").beginArray();
        for (int[] c : changes) {
            j.beginArray();
            for (int v : c) {
                j.value(v);
            }
            j.endArray();
        }
        sink.accept(j.endArray().endObject().toString());
    }

    /** One letter per item id (from 1) in the main hand, the state clicked on top; `water_bottle`: the letter of one. */
    private static void itemsLine(Consumer<String> sink, BlockState s) {
        int y = 80;
        StringBuilder r = new StringBuilder();
        clear(y);
        put(0, y, 0, s);
        BlockState[] before = region(y);
        for (Item it : BuiltInRegistries.ITEM) {
            if (it != Items.AIR) {
                hold(InteractionHand.MAIN_HAND, new ItemStack(it), false);
                r.append(click(InteractionHand.MAIN_HAND, y, Direction.UP, GameType.SURVIVAL));
                restore(y, before);
            }
        }
        hold(InteractionHand.MAIN_HAND, PotionContents.createItemStack(Items.POTION, Potions.WATER), false);
        char bottle = click(InteractionHand.MAIN_HAND, y, Direction.UP, GameType.SURVIVAL);
        int after = States.id(run.level.getBlockState(new BlockPos(X, y, Z)));
        restore(y, before);
        sink.accept(new Json().beginObject().field("type", "items").field("state", States.id(s)).field("results", r.toString())
                .field("water_bottle", String.valueOf(bottle)).field("water_bottle_block", after).endObject().toString());
    }

    // ---- scenes -----------------------------------------------------------------------------------

    private static final String[] SOILS = {"grass_block", "dirt", "podzol", "coarse_dirt", "mycelium", "rooted_dirt", "farmland", "moss_block",
        "pale_moss_block", "mud", "sand", "red_sand", "terracotta", "clay", "gravel", "crimson_nylium", "warped_nylium", "netherrack", "soul_soil",
        "soul_sand", "stone", "obsidian", "tube_coral_block", "dead_tube_coral_block", "muddy_mangrove_roots", "suspicious_sand", "dirt_path"};
    private static final String[] BURN = {"oak_planks", "oak_leaves", "oak_fence", "oak_slab", "oak_stairs", "white_wool", "hay_block", "bookshelf",
        "tnt", "vine", "short_grass", "white_carpet", "coal_block", "scaffolding", "stone", "glass", "netherrack", "soul_sand", "soul_soil",
        "stone_slab", "stone_stairs", "iron_bars", "ice", "magma_block", "snow", "campfire", "soul_campfire", "candle", "red_candle", "candle_cake",
        "obsidian", "water", "cobweb", "crimson_planks", "mud", "chest", "hopper", "big_dripleaf"};

    private static BlockState random(Random rng, String name) {
        List<BlockState> all = state("minecraft:" + name).getBlock().getStateDefinition().getPossibleStates();
        return rng.nextInt(3) == 0 ? all.get(rng.nextInt(all.size())) : all.get(0).getBlock().defaultBlockState();
    }

    private static String pick(Random rng, String[] of) {
        return of[rng.nextInt(of.length)];
    }

    private static void scene(Consumer<String> sink, Random rng, int n) {
        int y = switch (rng.nextInt(12)) {
            case 0 -> 319;
            case 1 -> -64;
            case 2 -> 318;
            default -> 80;
        };
        clear(y);
        Direction face = Direction.values()[rng.nextInt(6)];
        String item;
        switch (n % 6) {
            case 0 -> {
                item = "bone_meal";
                plant(rng, y);
            }
            case 1 -> {
                item = "bone_meal";
                column(rng, y);
            }
            case 2 -> {
                item = rng.nextBoolean() ? "flint_and_steel" : "fire_charge";
                for (int k = 0; k < SIZE * SIZE * SIZE; k++) {
                    int[] d = at(k);
                    if (rng.nextInt(Math.abs(d[0]) + Math.abs(d[1]) + Math.abs(d[2]) < 3 ? 3 : 8) == 0) {
                        put(d[0], y + d[1], d[2], random(rng, pick(rng, BURN)));
                    }
                }
                put(0, y, 0, random(rng, pick(rng, BURN)));
            }
            case 3 -> {
                item = rng.nextInt(4) != 0 ? "flint_and_steel" : "fire_charge";
                face = portal(rng, y);
            }
            case 4 -> item = pair(rng, y);
            default -> {
                item = "bone_meal";
                water(rng, y);
            }
        }
        // (so that a door does not open and a chest lets the tool at it)
        boolean sneaking = n % 6 == 4 && rng.nextInt(4) != 0;
        CollisionDump.sneak(run, sneaking);
        run.player.setShiftKeyDown(sneaking);
        float yaw = rng.nextInt(4) * 90.0F + rng.nextInt(40) - 20;
        run.player.setYRot(yaw);
        hold(InteractionHand.MAIN_HAND, stack(item), false);
        Json j = new Json().beginObject().field("type", "scene").field("item", item).field("y", y).field("face", face.get3DDataValue())
                .fieldF32("yaw", yaw).field("sneaking", sneaking);
        BlockState[] before = region(y);
        cells(j, "blocks", before, null);
        char r = click(InteractionHand.MAIN_HAND, y, face, GameType.SURVIVAL);
        cells(j, "changes", region(y), before);
        j.field("result", String.valueOf(r)).field("used", stack(item).getCount() - run.player.getMainHandItem().getCount());
        sink.accept(j.endObject().toString());
        restore(y, before);
        CollisionDump.sneak(run, false);
        run.player.setShiftKeyDown(false);
        run.player.setYRot(0.0F);
    }

    private static List<Block> growing;

    private static void plant(Random rng, int y) {
        if (growing == null) {
            growing = new ArrayList<>();
            for (Block b : BuiltInRegistries.BLOCK) {
                if (b instanceof BonemealableBlock) {
                    growing.add(b);
                }
            }
        }
        Block b = growing.get(rng.nextInt(growing.size()));
        List<BlockState> all = b.getStateDefinition().getPossibleStates();
        for (int x = -R; x <= R; x++) {
            for (int z = -R; z <= R; z++) {
                if (rng.nextInt(4) != 0) {
                    put(x, y - 1, z, random(rng, pick(rng, SOILS)));
                }
                if (rng.nextInt(3) == 0) {
                    put(x, y, z, rng.nextInt(3) == 0 ? all.get(rng.nextInt(all.size())) : random(rng, pick(rng, SOILS)));
                }
                if (rng.nextInt(4) == 0) {
                    put(x, y + 1, z, random(rng, pick(rng, rng.nextBoolean() ? SOILS : BURN)));
                }
            }
        }
        BlockState s = all.get(rng.nextInt(all.size()));
        put(0, y, 0, s);
        switch (rng.nextInt(7)) {
            case 0 -> put(0, y + 1, 0, Blocks.WATER.defaultBlockState());
            case 1 -> put(0, y + 1, 0, all.get(rng.nextInt(all.size())));
            case 2 -> put(0, y + 1, 0, Blocks.STONE.defaultBlockState());
            case 3 -> put(0, y + 1, 0, random(rng, pick(rng, BURN)));
            default -> put(0, y + 1, 0, Blocks.AIR.defaultBlockState());
        }
        switch (rng.nextInt(5)) {
            case 0 -> put(0, y - 1, 0, Blocks.AIR.defaultBlockState());
            case 1 -> put(0, y - 1, 0, all.get(rng.nextInt(all.size())));
            case 2 -> put(0, y - 1, 0, Blocks.GRASS_BLOCK.defaultBlockState());
            default -> { }
        }
        if (s.hasProperty(BlockStateProperties.DOUBLE_BLOCK_HALF) && rng.nextInt(3) != 0) {
            boolean lower = s.getValue(BlockStateProperties.DOUBLE_BLOCK_HALF) == DoubleBlockHalf.LOWER;
            put(0, lower ? y + 1 : y - 1, 0, s.cycle(BlockStateProperties.DOUBLE_BLOCK_HALF));
        }
    }

    /** A column of a plant that grows at its end, the end in another block or not. */
    private static void column(Random rng, int y) {
        String[][] kinds = {{"bamboo", "bamboo"}, {"kelp_plant", "kelp"}, {"twisting_vines_plant", "twisting_vines"},
            {"weeping_vines", "weeping_vines_plant"}, {"cave_vines", "cave_vines_plant"}, {"pale_hanging_moss", "pale_hanging_moss"},
            {"big_dripleaf_stem", "big_dripleaf"}, {"small_dripleaf", "small_dripleaf"}, {"pitcher_crop", "pitcher_crop"}};
        String[] kind = kinds[rng.nextInt(kinds.length)];
        int lo = -rng.nextInt(R + 1);
        int hi = rng.nextInt(R + 1);
        boolean hangs = kind[0].contains("weeping") || kind[0].contains("cave");
        for (int dy = -R; dy <= R; dy++) {
            BlockState s;
            if (dy >= lo && dy <= hi) {
                // the head at the end it grows to
                boolean head = hangs ? dy == lo : dy == hi;
                s = random(rng, kind[head != hangs ? 1 : 0]);
            } else {
                s = switch (rng.nextInt(4)) {
                    case 0 -> Blocks.WATER.defaultBlockState();
                    case 1 -> Blocks.STONE.defaultBlockState();
                    default -> Blocks.AIR.defaultBlockState();
                };
            }
            put(0, y + dy, 0, s);
        }
    }

    /** An obsidian frame around the clicked block's side, whole or with something wrong; the face clicked looks inside. */
    private static Direction portal(Random rng, int y) {
        boolean alongX = rng.nextBoolean();
        int width = 2 + rng.nextInt(2);
        // the frame's cells: u 0..width + 1, v 0..4; the clicked one is at the origin
        int[][] inside = {{0, 1 + rng.nextInt(3)}, {width + 1, 1 + rng.nextInt(3)}, {1 + rng.nextInt(width), 0}, {1 + rng.nextInt(width), 4}};
        int side = rng.nextInt(4);
        int[] c = inside[side];
        boolean corners = rng.nextBoolean();
        for (int u = 0; u <= width + 1; u++) {
            for (int v = 0; v <= 4; v++) {
                boolean edgeU = u == 0 || u == width + 1;
                boolean edgeV = v == 0 || v == 4;
                if (edgeU || edgeV) {
                    if (!(edgeU && edgeV) || corners) {
                        put(alongX ? u - c[0] : 0, y + v - c[1], alongX ? 0 : u - c[0], Blocks.OBSIDIAN.defaultBlockState());
                    }
                }
            }
        }
        int wrong = rng.nextInt(4);
        if (wrong < 2) {
            int k = rng.nextInt(SIZE * SIZE * SIZE);
            int[] d = at(k);
            put(d[0], y + d[1], d[2], wrong == 0 ? Blocks.AIR.defaultBlockState() : random(rng, pick(rng, BURN)));
            put(0, y, 0, Blocks.OBSIDIAN.defaultBlockState());
        }
        return switch (side) {
            case 0 -> alongX ? Direction.EAST : Direction.SOUTH;
            case 1 -> alongX ? Direction.WEST : Direction.NORTH;
            case 2 -> Direction.UP;
            default -> Direction.DOWN;
        };
    }

    /** A copper door with its other half, a pair of copper chests, or a soil under something: and a tool for it. */
    private static String pair(Random rng, int y) {
        String[] age = {"", "exposed_", "weathered_", "oxidized_"};
        String name = (rng.nextBoolean() ? "waxed_" : "") + pick(rng, age);
        String tool = rng.nextInt(3) == 0 ? "honeycomb" : "iron_axe";
        switch (rng.nextInt(3)) {
            case 0 -> {
                List<BlockState> all = state("minecraft:" + name + "copper_door").getBlock().getStateDefinition().getPossibleStates();
                BlockState s = all.get(rng.nextInt(all.size()));
                put(0, y, 0, s);
                boolean lower = s.getValue(BlockStateProperties.DOUBLE_BLOCK_HALF) == DoubleBlockHalf.LOWER;
                if (rng.nextInt(5) != 0) {
                    put(0, lower ? y + 1 : y - 1, 0, s.cycle(BlockStateProperties.DOUBLE_BLOCK_HALF));
                }
                put(0, lower ? y - 1 : y - 2, 0, Blocks.STONE.defaultBlockState());
            }
            case 1 -> {
                List<BlockState> all = state("minecraft:" + name + "copper_chest").getBlock().getStateDefinition().getPossibleStates();
                BlockState s = all.get(rng.nextInt(all.size()));
                put(0, y, 0, s);
                ChestType type = s.getValue(BlockStateProperties.CHEST_TYPE);
                if (type != ChestType.SINGLE) {
                    Direction f = s.getValue(BlockStateProperties.HORIZONTAL_FACING);
                    Direction d = type == ChestType.LEFT ? f.getClockWise() : f.getCounterClockWise();
                    put(d.getStepX(), y, d.getStepZ(), s.setValue(BlockStateProperties.CHEST_TYPE, type.getOpposite()));
                }
            }
            default -> {
                put(0, y, 0, random(rng, pick(rng, SOILS)));
                if (rng.nextInt(3) == 0) {
                    put(0, y + 1, 0, random(rng, pick(rng, BURN)));
                }
                tool = rng.nextBoolean() ? "diamond_hoe" : "golden_shovel";
            }
        }
        return tool;
    }

    /** Water around a solid block: bone meal grows sea plants from its faces. */
    private static void water(Random rng, int y) {
        for (int k = 0; k < SIZE * SIZE * SIZE; k++) {
            int[] d = at(k);
            if (rng.nextInt(3) != 0) {
                put(d[0], y + d[1], d[2], rng.nextInt(6) == 0 ? random(rng, "water") : Blocks.WATER.defaultBlockState());
            }
        }
        put(0, y, 0, random(rng, pick(rng, rng.nextBoolean() ? SOILS : BURN)));
    }

    // ---- the cells --------------------------------------------------------------------------------

    private static final int SIZE = 2 * R + 1;
    /** How far from the clicked block the cells are looked at: 1, in the scenes 4. */
    private static int reach = 1;

    /** The offset of cell {@code k} of the filled ones. */
    private static int[] at(int k) {
        return at(k, R);
    }

    private static int[] at(int k, int r) {
        int n = 2 * r + 1;
        return new int[] {k % n - r, k / (n * n) - r, k / n % n - r};
    }

    private static int looked() {
        int n = 2 * reach + 1;
        return n * n * n;
    }

    private static boolean inWorld(int y) {
        return y >= -64 && y < 320;
    }

    private static void put(int dx, int y, int dz, BlockState s) {
        if (inWorld(y)) {
            // (the client makes the new block's entity when it is asked for)
            BlockPos p = new BlockPos(X + dx, y, Z + dz);
            run.level.getChunkAt(p).removeBlockEntity(p);
            CollisionDump.place(run, X + dx, y, Z + dz, s);
        }
    }

    private static BlockState[] region(int y) {
        BlockState[] r = new BlockState[looked()];
        for (int k = 0; k < r.length; k++) {
            int[] d = at(k, reach);
            r[k] = run.level.getBlockState(new BlockPos(X + d[0], y + d[1], Z + d[2]));
        }
        return r;
    }

    private static void restore(int y, BlockState[] to) {
        run.level.handleBlockChangedAck(Integer.MAX_VALUE >> 1);
        for (int k = 0; k < to.length; k++) {
            int[] d = at(k, reach);
            put(d[0], y + d[1], d[2], to[k]);
        }
    }

    private static void clear(int y) {
        for (int k = 0; k < looked(); k++) {
            int[] d = at(k, reach);
            put(d[0], y + d[1], d[2], Blocks.AIR.defaultBlockState());
        }
    }

    /** {@code [cell, state, ...]} of the cells that are not air, or differ from {@code from}. */
    private static void cells(Json j, String key, BlockState[] s, BlockState[] from) {
        j.key(key).beginArray();
        for (int k = 0; k < s.length; k++) {
            if (from == null ? !s[k].is(Blocks.AIR) && !s[k].is(Blocks.VOID_AIR) : s[k] != from[k]) {
                j.value(k).value(States.id(s[k]));
            }
        }
        j.endArray();
    }

    private static void hold(InteractionHand hand, ItemStack stack, boolean shield) {
        BlockUseDump.hands(hand, stack);
        if (shield) {
            run.player.getInventory().setItem(40, new ItemStack(Items.SHIELD));
        }
    }

    private static char click(InteractionHand hand, int y, Direction face, GameType mode) {
        BlockPos pos = new BlockPos(X, y, Z);
        Harness.client.gameMode.setLocalMode(mode, null);
        run.player.stopUsingItem();
        Vec3 at = Vec3.atCenterOf(pos).add(face.getStepX() * 0.5, face.getStepY() * 0.5, face.getStepZ() * 0.5);
        Harness.connection.sent.clear();
        InteractionResult r;
        try {
            r = Harness.client.gameMode.useItemOn(run.player, hand, new BlockHitResult(at, face, pos, false));
        } catch (RuntimeException | LinkageError e) {
            if (Boolean.getBoolean("ghast.oracle.trace")) {
                e.printStackTrace();
            }
            return 'X';
        }
        return BlockUseDump.letter(run, r);
    }
}
