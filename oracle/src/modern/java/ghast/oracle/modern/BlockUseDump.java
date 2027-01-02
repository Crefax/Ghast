package ghast.oracle.modern;

import ghast.oracle.Json;
import ghast.oracle.Scenario;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.multiplayer.MultiPlayerGameMode;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.InteractionResult;
import net.minecraft.world.item.BlockItem;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;
import net.minecraft.world.level.GameType;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.Vec3;

import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.function.Consumer;

/**
 * What a right click on a block answers by the block itself on the real client
 * ({@code MultiPlayerGameMode.useItemOn} with the hand's stack cooling down, so that the item's own
 * {@code useOn} is left out): golden {@code block_use.jsonl.gz}, every modern version. One line per
 * block with a use of its own over its states, hands, held items and situations, then lines over
 * every item, then what the food block items do on every block (without the cooldown). Schema:
 * oracle/README.md, "block_use.jsonl.gz".
 */
final class BlockUseDump {
    private BlockUseDump() {}

    private static final BlockPos CLICKED = new BlockPos(1, 65, 2);
    /** At most this many states of a block. */
    private static final int STATES = 24;

    /** The items clicked with on every chosen state. */
    private static final String[] HELD = {
        "", "stone", "stick", "bone_meal", "ink_sac", "honeycomb", "oak_hanging_sign", "iron_axe", "flint_and_steel",
        "lava_bucket", "glowstone", "white_candle", "book", "dandelion",
    };

    /** The hand, the player and the blocks around: each with every item of {@link #HELD}. */
    private enum Situation {
        MAIN, OFF, HUNGRY, ADVENTURE, FUEL_IN_OFF_HAND, UNDER_WATER,
        /** (the food lines only) hungry, farmland below the clicked block and stone above it. */
        PLANTED
    }

    private static Harness.Run run;

    static void lines(Consumer<String> sink) {
        try {
            dump(sink);
        } catch (Exception e) {
            throw new IllegalStateException(e);
        }
    }

    /** A client in a small level whose level events (particles, sounds) do nothing. */
    static Harness.Run start() {
        Harness.init();
        Scenario sc = new Scenario("block_use").spawn(0.5, 64, 0.5, 0, 0);
        sc.fill(-4, 63, -4, 4, 63, 4, States.id("minecraft:stone"), 0);
        Harness.Run run = new Harness.Run(sc);
        // Level events (particles, sounds) need the renderer: no-op them.
        Reflect.set(ClientLevel.class, run.level, "levelEventHandler",
                new net.minecraft.client.renderer.LevelEventHandler(Harness.client, run.level) {
                    @Override
                    public void levelEvent(int type, BlockPos pos, int data) {}

                    @Override
                    public void globalLevelEvent(int type, BlockPos pos, int data) {}
                });
        BlockUseDump.run = run;
        return run;
    }

    private static void dump(Consumer<String> sink) throws Exception {
        start();
        for (Item it : BuiltInRegistries.ITEM) {
            if (it != Items.AIR) {
                run.player.getCooldowns().addCooldown(new ItemStack(it), 1 << 28);
            }
        }
        Map<Class<?>, Boolean> own = new LinkedHashMap<>();
        Set<Class<?>> seen = new LinkedHashSet<>();
        List<BlockState> itemStates = new ArrayList<>();
        int n = 0;
        for (Block b : BuiltInRegistries.BLOCK) {
            if (!own.computeIfAbsent(b.getClass(), BlockUseDump::hasOwnUse)) {
                continue;
            }
            List<BlockState> all = b.getStateDefinition().getPossibleStates();
            List<BlockState> some = new ArrayList<>();
            // an odd stride reaches every value of every property
            int count = Math.min(all.size(), STATES);
            int stride = all.size() <= STATES ? 1 : (all.size() / STATES) | 1;
            for (int i = 0; i < count; i++) {
                some.add(all.get(i * stride % all.size()));
            }
            blockLine(sink, b, some, n++);
            if (seen.add(b.getClass())) {
                itemStates.add(b.defaultBlockState());
                itemStates.addAll(fullStates(b));
            }
        }
        for (BlockState s : itemStates) {
            itemLine(sink, s);
        }
        for (Direction face : new Direction[] {Direction.UP, Direction.EAST}) {
            replaceableLine(sink, face);
        }
        for (Item it : BuiltInRegistries.ITEM) {
            if (it != Items.AIR) {
                run.player.getCooldowns().removeCooldown(BuiltInRegistries.ITEM.getKey(it));
            }
        }
        for (Item it : BuiltInRegistries.ITEM) {
            if (it instanceof BlockItem && it.components().has(DataComponents.CONSUMABLE)
                    || it == Items.LILY_PAD || it == Items.FROGSPAWN) {
                for (Direction face : new Direction[] {Direction.UP, Direction.DOWN, Direction.EAST}) {
                    for (Situation st : new Situation[] {Situation.HUNGRY, Situation.MAIN, Situation.PLANTED}) {
                        foodLine(sink, it, face, st);
                    }
                }
            }
        }
        for (String name : new String[] {"oak_door", "copper_door", "iron_door", "oak_trapdoor", "copper_trapdoor", "iron_trapdoor",
                "oak_fence_gate"}) {
            toggleLines(sink, BuiltInRegistries.BLOCK.getValue(Identifier.withDefaultNamespace(name)));
        }
        reset(Blocks.AIR.defaultBlockState(), Situation.MAIN, ItemStack.EMPTY, InteractionHand.MAIN_HAND);
    }

    /** States whose answer to an item differs from the default one's (by their properties' highest values). */
    private static List<BlockState> fullStates(Block b) {
        BlockState s = b.defaultBlockState();
        for (var p : s.getProperties()) {
            switch (p.getName()) {
                case "honey_level", "level", "charges", "age", "has_book", "has_record", "lit", "vault_state" -> s = last(s, p);
                default -> { }
            }
        }
        return s == b.defaultBlockState() ? List.of() : List.of(s);
    }

    private static <T extends Comparable<T>> BlockState last(BlockState s, net.minecraft.world.level.block.state.properties.Property<T> p) {
        // (a boolean's values are true, false)
        List<T> v = p.getPossibleValues();
        if (p.getName().equals("vault_state")) {
            return s.setValue(p, v.stream().filter(x -> x.toString().equalsIgnoreCase("active")).findFirst().orElseThrow());
        }
        return s.setValue(p, v.get(0) instanceof Boolean ? v.stream().filter(x -> (Boolean) x).findFirst().orElseThrow() : v.get(v.size() - 1));
    }

    /** Whether the class or one below {@link BlockBehaviour} overrides {@code useItemOn} / {@code useWithoutItem}. */
    private static boolean hasOwnUse(Class<?> c) {
        for (Class<?> k = c; k != null && k != BlockBehaviour.class; k = k.getSuperclass()) {
            for (Method m : k.getDeclaredMethods()) {
                if (m.getName().equals("useItemOn") || m.getName().equals("useWithoutItem")) {
                    return true;
                }
            }
        }
        return false;
    }

    private static void blockLine(Consumer<String> sink, Block b, List<BlockState> states, int n) {
        Json j = new Json().beginObject().field("type", "block").field("block", BuiltInRegistries.BLOCK.getKey(b).getPath());
        j.key("states").beginArray();
        for (BlockState s : states) {
            j.value(States.id(s));
        }
        j.endArray();
        // the click of each state: [face, u, v] (sixteenths and a half on the face)
        j.key("hits").beginArray();
        int[][] hits = new int[states.size()][];
        for (int i = 0; i < hits.length; i++) {
            hits[i] = new int[] {(i + n) % 6, (i * 7 + n * 3) % 16, (i * 5 + n) % 16};
            // half of the clicks on a block with a front go there
            var facing = net.minecraft.world.level.block.state.properties.BlockStateProperties.HORIZONTAL_FACING;
            if (i % 2 == 0 && states.get(i).hasProperty(facing)) {
                hits[i][0] = states.get(i).getValue(facing).get3DDataValue();
            }
            j.beginArray().value(hits[i][0]).value(hits[i][1]).value(hits[i][2]).endArray();
        }
        j.endArray();
        // per situation, per held item: one letter per state
        for (Situation st : Situation.values()) {
            if (st == Situation.PLANTED) {
                continue;
            }
            j.key(st.name().toLowerCase(java.util.Locale.ROOT)).beginArray();
            for (String held : HELD) {
                StringBuilder r = new StringBuilder();
                for (int i = 0; i < states.size(); i++) {
                    ItemStack stack = held.isEmpty() ? ItemStack.EMPTY : new ItemStack(item(held), 16 > item(held).getDefaultMaxStackSize() ? 1 : 16);
                    r.append(click(states.get(i), st, stack, hits[i][0], hits[i][1], hits[i][2]));
                }
                j.value(r.toString());
            }
            j.endArray();
        }
        sink.accept(j.endObject().toString());
    }

    /** One letter per item id (from 1), held in the main hand against the state's north side. */
    private static void itemLine(Consumer<String> sink, BlockState s) {
        StringBuilder r = new StringBuilder();
        for (Item it : BuiltInRegistries.ITEM) {
            if (it != Items.AIR) {
                r.append(click(s, Situation.MAIN, new ItemStack(it), 2, 8, 8));
            }
        }
        sink.accept(new Json().beginObject().field("type", "items").field("state", States.id(s)).field("results", r.toString())
                .endObject().toString());
    }

    /** {@code 1} per block whose default state a stone clicked on {@code face} takes the place of. */
    private static void replaceableLine(Consumer<String> sink, Direction face) {
        StringBuilder r = new StringBuilder();
        for (Block b : BuiltInRegistries.BLOCK) {
            ItemStack stone = new ItemStack(Items.STONE);
            reset(b.defaultBlockState(), Situation.MAIN, stone, InteractionHand.MAIN_HAND);
            var hit = new BlockHitResult(Vec3.atCenterOf(CLICKED), face, CLICKED, false);
            r.append(b.defaultBlockState().canBeReplaced(new net.minecraft.world.item.context.BlockPlaceContext(
                    run.player, InteractionHand.MAIN_HAND, stone, hit)) ? '1' : '0');
        }
        sink.accept(new Json().beginObject().field("type", "replaceable").field("face", face.get3DDataValue())
                .field("results", r.toString()).endObject().toString());
    }

    /** One letter per block (its default state clicked), {@code E}: the item's use started. */
    private static void foodLine(Consumer<String> sink, Item it, Direction face, Situation st) {
        StringBuilder r = new StringBuilder();
        for (Block b : BuiltInRegistries.BLOCK) {
            r.append(click(b.defaultBlockState(), st, new ItemStack(it, 16), face.get3DDataValue(), 8, 8));
        }
        sink.accept(new Json().beginObject().field("type", "food").field("item", BuiltInRegistries.ITEM.getKey(it).getPath())
                .field("face", face.get3DDataValue()).field("situation", st.name().toLowerCase(java.util.Locale.ROOT)).field("results", r.toString()).endObject().toString());
    }

    /**
     * An empty hand on every state of a door, trapdoor or gate (a door with its other half), from each side: the
     * clicked block, the one above and the one below before and after, as the client predicts them.
     */
    private static void toggleLines(Consumer<String> sink, Block b) {
        var half = net.minecraft.world.level.block.state.properties.BlockStateProperties.DOUBLE_BLOCK_HALF;
        BlockPos[] at = {CLICKED, CLICKED.above(), CLICKED.below()};
        for (BlockState s : b.getStateDefinition().getPossibleStates()) {
            for (float yaw : new float[] {0.0F, 90.0F, 180.0F, 270.0F, -45.0F, 44.9F}) {
                reset(s, Situation.MAIN, ItemStack.EMPTY, InteractionHand.MAIN_HAND);
                if (s.hasProperty(half)) {
                    boolean lower = s.getValue(half) == net.minecraft.world.level.block.state.properties.DoubleBlockHalf.LOWER;
                    BlockPos o = lower ? CLICKED.above() : CLICKED.below();
                    CollisionDump.place(run, o.getX(), o.getY(), o.getZ(), s.cycle(half));
                }
                run.player.setYRot(yaw);
                Json j = new Json().beginObject().field("type", "toggle").fieldF64("yaw", yaw);
                j.key("before").beginArray();
                for (BlockPos p : at) {
                    j.value(States.id(run.level.getBlockState(p)));
                }
                j.endArray();
                Harness.client.gameMode.useItemOn(run.player, InteractionHand.MAIN_HAND,
                        new BlockHitResult(Vec3.atCenterOf(CLICKED), Direction.NORTH, CLICKED, false));
                j.key("after").beginArray();
                for (BlockPos p : at) {
                    j.value(States.id(run.level.getBlockState(p)));
                }
                j.endArray();
                run.level.handleBlockChangedAck(Integer.MAX_VALUE >> 1);
                sink.accept(j.endObject().toString());
            }
        }
        run.player.setYRot(0.0F);
    }

    private static Item item(String name) {
        return BuiltInRegistries.ITEM.getValue(Identifier.withDefaultNamespace(name));
    }

    private static void reset(BlockState clicked, Situation st, ItemStack stack, InteractionHand hand) {
        for (int x = -1; x <= 3; x++) {
            for (int z = 0; z <= 4; z++) {
                CollisionDump.place(run, x, 63, z, Blocks.STONE.defaultBlockState());
                CollisionDump.place(run, x, 64, z, Blocks.AIR.defaultBlockState());
                CollisionDump.place(run, x, 65, z, Blocks.AIR.defaultBlockState());
                CollisionDump.place(run, x, 66, z, Blocks.AIR.defaultBlockState());
                CollisionDump.place(run, x, 67, z, Blocks.AIR.defaultBlockState());
            }
        }
        run.level.getChunkAt(CLICKED).removeBlockEntity(CLICKED);
        CollisionDump.place(run, CLICKED.getX(), CLICKED.getY(), CLICKED.getZ(), clicked);
        if (st == Situation.UNDER_WATER) {
            CollisionDump.place(run, CLICKED.getX(), CLICKED.getY() + 1, CLICKED.getZ(), Blocks.WATER.defaultBlockState());
        }
        if (st == Situation.PLANTED) {
            CollisionDump.place(run, CLICKED.getX(), CLICKED.getY() - 1, CLICKED.getZ(), Blocks.FARMLAND.defaultBlockState());
            CollisionDump.place(run, CLICKED.getX(), CLICKED.getY() + 1, CLICKED.getZ(), Blocks.STONE.defaultBlockState());
        }
        Harness.client.gameMode.setLocalMode(st == Situation.ADVENTURE ? GameType.ADVENTURE : GameType.SURVIVAL, null);
        run.player.stopUsingItem();
        run.player.getFoodData().setFoodLevel(st == Situation.HUNGRY || st == Situation.PLANTED ? 10 : 20);
        run.player.setPos(0.5, 64, 0.5);
        run.player.setShiftKeyDown(false);
        CollisionDump.sneak(run, false);
        var inv = hands(hand, stack);
        if (st == Situation.FUEL_IN_OFF_HAND) {
            inv.setItem(40, new ItemStack(Items.GLOWSTONE));
        }
    }

    /** The stack alone in that hand. */
    static net.minecraft.world.entity.player.Inventory hands(InteractionHand hand, ItemStack stack) {
        var inv = run.player.getInventory();
        inv.clearContent();
        int slot = inv.getSelectedSlot();
        Reflect.setInt(MultiPlayerGameMode.class, Harness.client.gameMode, "carriedIndex", slot);
        inv.setItem(hand == InteractionHand.MAIN_HAND ? slot : 40, stack);
        return inv;
    }

    /**
     * {@code S} success with the client's swing, {@code s} without (the server swings), {@code C} consumed,
     * {@code E} consumed and the hand uses the item, {@code P} passed, {@code F} failed, {@code X} the client
     * threw (a screen without a renderer).
     */
    private static char click(BlockState s, Situation st, ItemStack stack, int face, int u, int v) {
        InteractionHand hand = st == Situation.OFF ? InteractionHand.OFF_HAND : InteractionHand.MAIN_HAND;
        reset(s, st, stack, hand);
        Direction d = Direction.from3DDataValue(face);
        double a = (u + 0.5) / 16.0;
        double b = (v + 0.5) / 16.0;
        Vec3 o = switch (d) {
            case DOWN -> new Vec3(a, 0.0, b);
            case UP -> new Vec3(a, 1.0, b);
            case NORTH -> new Vec3(a, b, 0.0);
            case SOUTH -> new Vec3(a, b, 1.0);
            case WEST -> new Vec3(0.0, b, a);
            case EAST -> new Vec3(1.0, b, a);
        };
        Harness.connection.sent.clear();
        InteractionResult r;
        try {
            r = Harness.client.gameMode.useItemOn(run.player, hand,
                    new BlockHitResult(o.add(CLICKED.getX(), CLICKED.getY(), CLICKED.getZ()), d, CLICKED, false));
        } catch (RuntimeException | LinkageError e) {
            if (Boolean.getBoolean("ghast.oracle.trace")) {
                e.printStackTrace();
            }
            return 'X';
        } finally {
            run.level.handleBlockChangedAck(Integer.MAX_VALUE >> 1);
        }
        return letter(run, r);
    }

    static char letter(Harness.Run run, InteractionResult r) {
        if (r instanceof InteractionResult.Success ok) {
            return switch (ok.swingSource().ordinal()) {
                case 0 -> run.player.isUsingItem() ? 'E' : 'C';
                case 1 -> 'S';
                default -> 's';
            };
        }
        return r instanceof InteractionResult.Fail ? 'F' : 'P';
    }
}
