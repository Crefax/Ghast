package ghast.oracle.v1_12_2;

import ghast.oracle.BlockKeys;
import ghast.oracle.Json;
import ghast.oracle.RenderFacts;
import ghast.oracle.Scenario;
import net.minecraft.block.Block;
import net.minecraft.block.BlockRenderType;
import net.minecraft.block.BlockState;
import net.minecraft.block.Blocks;
import net.minecraft.block.DoorBlock;
import net.minecraft.block.LeavesBlock;
import net.minecraft.block.NetherPortalBlock;
import net.minecraft.block.PaneBlock;
import net.minecraft.block.RedstoneWireBlock;
import net.minecraft.block.ShulkerBoxBlock;
import net.minecraft.block.SnowLayerBlock;
import net.minecraft.block.entity.BlockEntity;
import net.minecraft.block.entity.FlowerPotBlockEntity;
import net.minecraft.block.entity.ShulkerBoxBlockEntity;
import net.minecraft.client.render.block.BlockModelShapes;
import net.minecraft.client.util.ModelIdentifier;
import net.minecraft.item.Item;
import net.minecraft.util.math.BlockPos;
import net.minecraft.util.math.Box;
import net.minecraft.util.math.Direction;
import net.minecraft.world.BlockView;
import net.minecraft.world.biome.Biome;
import net.minecraft.world.biome.Biomes;
import net.minecraft.world.level.LevelGeneratorType;

import java.lang.reflect.Method;
import java.util.List;
import java.util.Map;
import java.util.function.Consumer;

/**
 * Render facts ({@code render_facts.jsonl.gz}) and block keys ({@code block_keys.jsonl.gz}) of the 1.12.2
 * client, with fancy graphics; the 1.8.9 dump over the 1.12.2 classes. Schema: oracle/README.md, "Render
 * facts" and "Block keys"; for the side shapes see the 1.8.9 {@code RenderDump}.
 *
 * <p>Unnamed members used here (Legacy Yarn): {@code method_11730} full cube, {@code method_11712} packed
 * light, {@code method_11724} "draw this side", {@code method_11722} outline box.
 */
final class RenderDump implements RenderFacts.Version, BlockKeys.Version {
    private static final Direction[] FACES = Direction.values();
    private static final BlockPos POS = new BlockPos(0, 64, 0);
    private static final int STONE = 1 << 4;
    /** What the renderer reads as full brightness. */
    private static final int FULL_BRIGHT = 0xf000f0;
    private static final List<double[]> CUBE = List.of(new double[] {0, 0, 0, 1, 1, 1});

    private final RenderFacts.Sides sides = new RenderFacts.Sides();
    private final View view = new View();
    private final Map<BlockState, ModelIdentifier> models;
    private final Harness.Run run;

    private RenderDump() {
        run = new Harness.Run(new Scenario("render_dump").spawn(40.5, 100, 40.5, 0, 0));
        for (Block b : Block.REGISTRY) {
            if (b instanceof LeavesBlock leaves) {
                leaves.setGraphics(true);
            }
        }
        models = new BlockModelShapes(null).getBlockStateMapper().getBlockStateMap();
    }

    static void facts(Consumer<String> sink) {
        RenderDump dump = new RenderDump();
        RenderFacts.write(Main.VERSION, dump, dump.sides, sink);
        dump.outlines(sink);
    }

    static void keys(Consumer<String> sink) {
        BlockKeys.write(Main.VERSION, new RenderDump(), sink);
    }

    /** The block at {@link #POS} and what is around it; everything else is air. */
    private static final class View implements BlockView {
        private final int[] around = new int[27];
        private BlockEntity entity;

        void beside(int raw, int neighbour, Direction face) {
            java.util.Arrays.fill(around, 0);
            around[BlockKeys.CENTRE] = raw;
            around[BlockKeys.index(face.getOffsetX(), face.getOffsetY(), face.getOffsetZ())] = neighbour;
        }

        @Override
        public BlockState getBlockState(BlockPos p) {
            int x = p.getX() - POS.getX(), y = p.getY() - POS.getY(), z = p.getZ() - POS.getZ();
            boolean near = Math.abs(x) <= 1 && Math.abs(y) <= 1 && Math.abs(z) <= 1;
            return Block.BLOCK_STATES.fromId(near ? around[BlockKeys.index(x, y, z)] : 0);
        }

        @Override
        public BlockEntity getBlockEntity(BlockPos p) {
            if (getBlockState(p).getBlock() instanceof ShulkerBoxBlock) {
                return new ShulkerBoxBlockEntity(); // closed; connecting blocks ask it
            }
            return p.equals(POS) ? entity : null;
        }

        @Override
        public int getLight(BlockPos p, int minBlockLight) {
            return 0;
        }

        @Override
        public boolean isAir(BlockPos p) {
            return getBlockState(p).getBlock() == Blocks.AIR;
        }

        @Override
        public Biome getBiome(BlockPos p) {
            return Biomes.PLAINS;
        }

        @Override
        public int getStrongRedstonePower(BlockPos p, Direction direction) {
            return getBlockState(p).getStrongRedstonePower(this, p, direction);
        }

        @Override
        public LevelGeneratorType getGeneratorType() {
            return LevelGeneratorType.DEFAULT;
        }

        /** The block in the middle as the mesher sees it. */
        BlockState actual() {
            return getBlockState(POS).getBlockState(this, POS);
        }
    }

    private static BlockState state(int raw) {
        return Block.BLOCK_STATES.fromId(raw);
    }

    @Override
    public int blocks() {
        return 256;
    }

    @Override
    public int lastBlock() {
        return 255;
    }

    @Override
    public String name(int id) {
        Block b = Block.getById(id);
        return Block.getIdByBlock(b) == id ? Block.REGISTRY.getIdentifier(b).getPath() : null;
    }

    @Override
    public int first(int block) {
        return block << 4;
    }

    @Override
    public int size(int block) {
        return 16;
    }

    @Override
    public boolean registered(int raw) {
        return state(raw) != null;
    }

    @Override
    public RenderFacts.Facts read(int raw) {
        if (name(raw >> 4) == null || !registered(raw)) {
            return null;
        }
        BlockState s = state(raw);
        Block b = s.getBlock();
        RenderFacts.Facts f = new RenderFacts.Facts();
        f.emission = s.getLuminance();
        f.dampening = Math.min(s.getOpacity(), 15);
        f.shade = s.getAmbientOcclusionLightLevel();
        f.model = s.getRenderType() == BlockRenderType.MODEL;
        f.solid = s.isFullBoundsCubeForCulling();
        f.fullCollision = s.method_11730();
        f.propagatesSky = s.getOpacity() == 0;
        f.permeable = s.isTranslucent();
        f.neighbourLight = s.useNeighbourLight();
        view.beside(raw, 0, FACES[0]);
        f.emissive = s.method_11712(view, POS) == FULL_BRIGHT;
        f.layer = b.getRenderLayerType().name().toLowerCase();
        for (int i = 0; i < 6; i++) {
            // Every culled face of the door and pane models lies on the block's edge; the bounds say so
            // only with both halves present, or connected.
            boolean edge = b instanceof DoorBlock || b instanceof PaneBlock;
            boolean culled = edge || !(b instanceof NetherPortalBlock) && f.model && !drawn(raw, STONE, i);
            // Repeaters and comparators have a culled bottom face that the client never draws.
            boolean never = culled && !edge && !drawn(raw, 0, i);
            f.own[i] = never ? RenderFacts.NEVER : culled ? sides.mask(i, CUBE) : RenderFacts.NONE;
            f.cover[i] = f.solid ? sides.mask(i, CUBE) : RenderFacts.NONE;
            if (b instanceof SnowLayerBlock) {
                f.cover[i] = layers(s, i);
                f.own[i] = i == 1 ? RenderFacts.NONE : f.cover[i];
            }
        }
        return f;
    }

    /**
     * Snow layers hide the faces of snow that is not higher (its own rule), and only of snow: the side is
     * one row lower than the block, so that eight layers do not cover what an opaque cube covers.
     */
    private int layers(BlockState s, int face) {
        double height = (s.get(SnowLayerBlock.LAYERS) * 2 - 1) / 16.0;
        return sides.mask(face, List.of(new double[] {0, 0, 0, 1, face < 2 ? 1 : height, face < 2 ? height : 1}));
    }

    @Override
    public boolean hasRule(int raw) {
        Block b = state(raw).getBlock();
        if (b == Blocks.CHORUS_FLOWER) {
            return true;
        }
        for (Class<?> k = b.getClass(); k != Block.class; k = k.getSuperclass()) {
            for (Method m : k.getDeclaredMethods()) {
                if (m.getName().equals("method_8654")) {
                    return !(b instanceof NetherPortalBlock) && !(b instanceof SnowLayerBlock);
                }
            }
        }
        return false;
    }

    @Override
    public boolean skips(int raw, int neighbour, int face) {
        if (state(raw).getBlock() == Blocks.CHORUS_FLOWER) {
            // Chorus plants leave out the faces against a flower; the flower's models have no culled
            // face, so the rule may as well hold both ways.
            return state(neighbour).getBlock() == Blocks.CHORUS_PLANT;
        }
        return !state(neighbour).isFullBoundsCubeForCulling() && !drawn(raw, neighbour, face) && drawn(raw, 0, face);
    }

    @Override
    public boolean drawn(int raw, int neighbour, int face) {
        view.beside(raw, neighbour, FACES[face]);
        return view.actual().method_11724(view, POS, FACES[face]);
    }

    /**
     * The client never asks for the nether portal, redstone wire and the chorus flower (no culled face), nor on the sides
     * a door's or pane's bounds do not reach. It leaves out the bottom of a chorus plant on end stone,
     * which the table does not: that face lies on the stone's top, where nobody can see it.
     */
    @Override
    public boolean asked(int raw, int neighbour, int face) {
        Block b = state(raw).getBlock();
        if (b instanceof DoorBlock || b instanceof PaneBlock) {
            view.beside(raw, neighbour, FACES[face]);
            Box box = view.actual().getCollisionBox(view, POS);
            double[] c = {box.minY, 1 - box.maxY, box.minZ, 1 - box.maxZ, box.minX, 1 - box.maxX};
            return c[face] <= 0;
        }
        if (b == Blocks.CHORUS_PLANT) {
            return face != 0 || state(neighbour).getBlock() != Blocks.END_STONE;
        }
        return !(b instanceof NetherPortalBlock) && !(b instanceof RedstoneWireBlock) && b != Blocks.CHORUS_FLOWER;
    }

    @Override
    public boolean asks(int id) {
        for (Class<?> k = Block.getById(id).getClass(); k != Block.class; k = k.getSuperclass()) {
            for (Method m : k.getDeclaredMethods()) {
                if (m.getName().equals("getBlockState") && m.getParameterCount() == 3) {
                    return true;
                }
            }
        }
        return false;
    }

    @Override
    public String key(int[] around) {
        System.arraycopy(around, 0, view.around, 0, 27);
        if (view.getBlockState(POS).getRenderType() != BlockRenderType.MODEL) {
            return null;
        }
        ModelIdentifier id = models.get(view.actual());
        return id == null ? null : id.getPath() + "#" + id.getVariant();
    }

    @Override
    public int drawn(int[] around) {
        System.arraycopy(around, 0, view.around, 0, 27);
        BlockState s = view.actual();
        int bits = 0;
        for (int i = 0; i < 6; i++) {
            bits |= s.method_11724(view, POS, FACES[i]) ? 1 << i : 0;
        }
        return bits;
    }

    /** Flower pots: the plant is in the block entity ({@code Item}, {@code Data}). */
    @Override
    public void extra(BlockKeys.Keys keys, Consumer<String> sink) {
        int[] pot = new int[27];
        pot[BlockKeys.CENTRE] = Block.getIdByBlock(Blocks.FLOWER_POT) << 4;
        String empty = key(pot);
        for (Item item : Item.REGISTRY) {
            for (int data = 0; data < 16; data++) {
                view.entity = new FlowerPotBlockEntity(item, data);
                String k = key(pot);
                view.entity = null;
                if (!k.equals(empty)) {
                    int id = keys.id(k);
                    sink.accept(new Json().beginObject().field("type", "flower_pot").field("item", Item.REGISTRY.getIdentifier(item).toString())
                            .field("data", data).field("key", id).endObject().toString());
                }
            }
        }
    }

    /**
     * The outline the client draws around the targeted block, with nothing around it, where it is not the
     * bounds the crosshair ray uses ({@code selection_boxes.jsonl.gz}).
     */
    private void outlines(Consumer<String> sink) {
        for (int raw = 16; raw < 256 << 4; raw++) {
            if (name(raw >> 4) == null || !registered(raw)) {
                continue;
            }
            run.setRaw(0, 64, 0, raw);
            BlockState s = run.world.getBlockState(POS);
            Box ray = s.getCollisionBox(run.world, POS).offset(POS);
            Box o = s.method_11722(run.world, POS);
            if (o.minX != ray.minX || o.minY != ray.minY || o.minZ != ray.minZ || o.maxX != ray.maxX || o.maxY != ray.maxY || o.maxZ != ray.maxZ) {
                Json j = new Json().beginObject().field("type", "outline").field("state", raw);
                j.key("box").beginArray().f64(o.minX).f64(o.minY - 64).f64(o.minZ).f64(o.maxX).f64(o.maxY - 64).f64(o.maxZ).endArray();
                sink.accept(j.endObject().toString());
            }
            run.setRaw(0, 64, 0, 0);
        }
    }
}
