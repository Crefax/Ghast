package ghast.oracle.v1_8_9;

import ghast.oracle.BlockKeys;
import ghast.oracle.Json;
import ghast.oracle.RenderFacts;
import ghast.oracle.Scenario;
import net.minecraft.block.Block;
import net.minecraft.block.BlockState;
import net.minecraft.block.Blocks;
import net.minecraft.block.DoorBlock;
import net.minecraft.block.LeavesBlock;
import net.minecraft.block.NetherPortalBlock;
import net.minecraft.block.entity.BlockEntity;
import net.minecraft.block.entity.FlowerPotBlockEntity;
import net.minecraft.client.render.block.BlockModelShapes;
import net.minecraft.client.util.ModelIdentifier;
import net.minecraft.item.Item;
import net.minecraft.util.math.BlockPos;
import net.minecraft.util.math.Box;
import net.minecraft.util.math.Direction;
import net.minecraft.world.BlockView;
import net.minecraft.world.biome.Biome;
import net.minecraft.world.level.LevelGeneratorType;

import java.lang.reflect.Method;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.function.Consumer;

/**
 * Render facts ({@code render_facts.jsonl.gz}) and block keys ({@code block_keys.jsonl.gz}) of the 1.8.9
 * client, with fancy graphics. Schema: oracle/README.md, "Render facts" and "Block keys".
 *
 * <p>1.8.9 has no side shapes: a face is hidden when the block's bounds reach the edge there and an opaque
 * cube is behind it. The dump says the same with side shapes: the own side is full where an opaque cube
 * hides the face, and an opaque cube covers with a full side (not with {@link RenderFacts#WHOLE}, which
 * would also hide the faces that opaque cubes do not hide: the top of a bottom slab, glass, fences).
 */
final class RenderDump implements RenderFacts.Version, BlockKeys.Version {
    private static final Direction[] FACES = Direction.values();
    private static final BlockPos POS = new BlockPos(0, 64, 0);
    private static final int STONE = 1 << 4;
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

        void alone(int raw) {
            java.util.Arrays.fill(around, 0);
            around[BlockKeys.CENTRE] = raw;
        }

        void beside(int raw, int neighbour, Direction face) {
            alone(raw);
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
            return Biome.PLAINS;
        }

        @Override
        public boolean isEmpty() {
            return false;
        }

        @Override
        public int getStrongRedstonePower(BlockPos p, Direction direction) {
            BlockState s = getBlockState(p);
            return s.getBlock().getStrongRedstonePower(this, p, s, direction);
        }

        @Override
        public LevelGeneratorType getGeneratorType() {
            return LevelGeneratorType.DEFAULT;
        }
    }

    private static Block block(int raw) {
        return Block.BLOCK_STATES.fromId(raw).getBlock();
    }

    @Override
    public int blocks() {
        return 198;
    }

    @Override
    public int lastBlock() {
        return 197;
    }

    @Override
    public String name(int id) {
        return Block.REGISTRY.getIdentifier(Block.getById(id)).getPath();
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
        return Block.BLOCK_STATES.fromId(raw) != null;
    }

    @Override
    public RenderFacts.Facts read(int raw) {
        if (!registered(raw)) {
            return null;
        }
        Block b = block(raw);
        RenderFacts.Facts f = new RenderFacts.Facts();
        f.emission = b.getLightLevel();
        f.dampening = Math.min(b.getOpacity(), 15);
        f.shade = b.getAmbientOcclusionLightLevel();
        f.model = b.getBlockType() == 3;
        f.solid = b.hasTransparency(); // the Yarn name says the opposite of what it answers
        f.fullCollision = b.renderAsNormalBlock();
        f.propagatesSky = b.getOpacity() == 0;
        f.permeable = b.isTranslucent();
        f.neighbourLight = b.usesNeighbourLight();
        f.layer = b.getRenderLayerType().name().toLowerCase();
        for (int i = 0; i < 6; i++) {
            // Every culled face of a door's models lies on the block's edge; the bounds say so only with
            // both halves present.
            boolean culled = b instanceof DoorBlock || !(b instanceof NetherPortalBlock) && f.model && !drawn(raw, STONE, i);
            // Repeaters and comparators have a culled bottom face that the client never draws.
            boolean never = culled && !(b instanceof DoorBlock) && !drawn(raw, 0, i);
            f.own[i] = never ? RenderFacts.NEVER : culled ? sides.mask(i, CUBE) : RenderFacts.NONE;
            f.cover[i] = f.solid ? sides.mask(i, CUBE) : RenderFacts.NONE;
        }
        return f;
    }

    @Override
    public boolean hasRule(int raw) {
        for (Class<?> k = block(raw).getClass(); k != Block.class; k = k.getSuperclass()) {
            for (Method m : k.getDeclaredMethods()) {
                if (m.getName().equals("isSideInvisible")) {
                    return !(block(raw) instanceof NetherPortalBlock);
                }
            }
        }
        return false;
    }

    @Override
    public boolean skips(int raw, int neighbour, int face) {
        return !block(neighbour).hasTransparency() && !drawn(raw, neighbour, face) && drawn(raw, 0, face);
    }

    @Override
    public boolean drawn(int raw, int neighbour, int face) {
        view.beside(raw, neighbour, FACES[face]);
        return drawn(block(raw), FACES[face]);
    }

    /** As the chunk mesher asks (the Yarn name says the opposite of what it answers). */
    private boolean drawn(Block b, Direction face) {
        b.setBoundingBox(view, POS);
        return b.isSideInvisible(view, POS.offset(face), face);
    }

    /**
     * The portal's models have no culled face, and a door's have none on the sides its bounds do not reach:
     * the client never asks there.
     */
    @Override
    public boolean asked(int raw, int neighbour, int face) {
        Block b = block(raw);
        if (b instanceof DoorBlock) {
            view.beside(raw, STONE, FACES[face]);
            return !drawn(b, FACES[face]);
        }
        return !(b instanceof NetherPortalBlock);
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
        BlockState s = view.getBlockState(POS);
        Block b = s.getBlock();
        if (b.getBlockType() != 3) {
            return null;
        }
        ModelIdentifier id = models.get(b.getBlockState(s, view, POS));
        return id == null ? null : id.getPath() + "#" + id.getVariant();
    }

    @Override
    public int drawn(int[] around) {
        System.arraycopy(around, 0, view.around, 0, 27);
        Block b = view.getBlockState(POS).getBlock();
        int bits = 0;
        for (int i = 0; i < 6; i++) {
            bits |= drawn(b, FACES[i]) ? 1 << i : 0;
        }
        return bits;
    }

    /** Flower pots: the plant is in the block entity ({@code Item}, {@code Data}). */
    @Override
    public void extra(BlockKeys.Keys keys, Consumer<String> sink) {
        String empty = null;
        for (Item item : Item.REGISTRY) {
            for (int data = 0; data < 16; data++) {
                view.entity = new FlowerPotBlockEntity(item, data);
                String k = key(alone(Block.getIdByBlock(Blocks.FLOWER_POT) << 4));
                view.entity = null;
                if (empty == null) {
                    empty = key(alone(Block.getIdByBlock(Blocks.FLOWER_POT) << 4));
                }
                if (!k.equals(empty)) {
                    int id = keys.id(k);
                    sink.accept(new Json().beginObject().field("type", "flower_pot").field("item", Item.REGISTRY.getIdentifier(item).toString())
                            .field("data", data).field("key", id).endObject().toString());
                }
            }
        }
    }

    private static int[] alone(int raw) {
        int[] around = new int[27];
        around[BlockKeys.CENTRE] = raw;
        return around;
    }

    /**
     * The outline the client draws around the targeted block, with nothing around it, where it is not the
     * bounds the crosshair ray uses ({@code selection_boxes.jsonl.gz}).
     */
    private void outlines(Consumer<String> sink) {
        Map<String, Json> lines = new HashMap<>();
        for (int raw = 16; raw < 198 << 4; raw++) {
            if (!registered(raw)) {
                continue;
            }
            Harness.restoreBlockBounds();
            run.setRaw(0, 64, 0, raw);
            Block b = run.world.getBlockState(POS).getBlock();
            b.setBoundingBox(run.world, POS);
            Box ray = new Box(POS.getX() + b.getMinX(), POS.getY() + b.getMinY(), POS.getZ() + b.getMinZ(), POS.getX() + b.getMaxX(),
                    POS.getY() + b.getMaxY(), POS.getZ() + b.getMaxZ());
            Box o = b.getSelectionBox(run.world, POS);
            if (o.minX != ray.minX || o.minY != ray.minY || o.minZ != ray.minZ || o.maxX != ray.maxX || o.maxY != ray.maxY || o.maxZ != ray.maxZ) {
                Json j = new Json().beginObject().field("type", "outline").field("state", raw);
                j.key("box").beginArray().f64(o.minX).f64(o.minY - 64).f64(o.minZ).f64(o.maxX).f64(o.maxY - 64).f64(o.maxZ).endArray();
                sink.accept(j.endObject().toString());
            }
            Harness.restoreBlockBounds();
            run.setRaw(0, 64, 0, 0);
        }
    }
}
