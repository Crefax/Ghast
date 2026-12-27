package ghast.oracle.v1_16_5;

import ghast.oracle.RenderFacts;
import ghast.oracle.Scenario;
import net.minecraft.block.AbstractBlock;
import net.minecraft.block.Block;
import net.minecraft.block.BlockRenderType;
import net.minecraft.block.BlockState;
import net.minecraft.block.Blocks;
import net.minecraft.block.entity.BlockEntity;
import net.minecraft.client.render.RenderLayer;
import net.minecraft.client.render.RenderLayers;
import net.minecraft.fluid.FluidState;
import net.minecraft.util.math.BlockPos;
import net.minecraft.util.math.Box;
import net.minecraft.util.math.Direction;
import net.minecraft.util.math.Vec3d;
import net.minecraft.util.registry.Registry;
import net.minecraft.util.shape.VoxelShape;
import net.minecraft.world.BlockView;

import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.function.Consumer;

/**
 * Render facts of every 1.16.5 block state ({@code render_facts.jsonl.gz}): light, ambient occlusion, face
 * culling and render layers as the client's chunk mesher and light engine read them, with fancy graphics.
 * Schema: oracle/README.md, "Render facts".
 *
 * <p>1.16.5 compares the side shapes of any state with those of an opaque neighbour, also when both are
 * empty (then the face is hidden). So the own sides here are always shapes, an empty one where the state
 * does not reach the edge, and only states that are not opaque cover with "no side".
 */
final class RenderDump implements RenderFacts.Version {
    private static final Direction[] FACES = Direction.values();

    private final List<Block> blocks = new ArrayList<>();
    private final RenderFacts.Sides sides = new RenderFacts.Sides();
    private final Map<Class<?>, Boolean> rules = new HashMap<>();
    private final View view = new View();

    private RenderDump() {
        Registry.BLOCK.forEach(blocks::add);
    }

    static void lines(Consumer<String> sink) {
        new Harness.Run(new Scenario("render_dump").spawn(0.5, 100, 0.5, 0, 0));
        RenderLayers.setFancyGraphicsOrBetter(true);
        RenderDump dump = new RenderDump();
        RenderFacts.write(Main.VERSION, dump, dump.sides, sink);
    }

    /** One state at the origin and one beside it; everything else is air. */
    private static final class View implements BlockView {
        private BlockState state = Blocks.AIR.getDefaultState(), neighbour = state;
        private BlockPos beside = BlockPos.ORIGIN;

        void set(BlockState state, BlockState neighbour, Direction face) {
            this.state = state;
            this.neighbour = neighbour;
            this.beside = BlockPos.ORIGIN.offset(face);
        }

        @Override
        public BlockEntity getBlockEntity(BlockPos pos) {
            return null;
        }

        @Override
        public BlockState getBlockState(BlockPos pos) {
            return pos.equals(BlockPos.ORIGIN) ? state : pos.equals(beside) ? neighbour : Blocks.AIR.getDefaultState();
        }

        @Override
        public FluidState getFluidState(BlockPos pos) {
            return getBlockState(pos).getFluidState();
        }
    }

    @Override
    public int blocks() {
        return blocks.size();
    }

    @Override
    public String name(int block) {
        return Registry.BLOCK.getId(blocks.get(block)).getPath();
    }

    @Override
    public int first(int block) {
        return States.id(blocks.get(block).getStateManager().getStates().get(0));
    }

    @Override
    public int size(int block) {
        return blocks.get(block).getStateManager().getStates().size();
    }

    @Override
    public RenderFacts.Facts read(int id) {
        BlockState s = States.byId(id);
        view.set(s, Blocks.AIR.getDefaultState(), Direction.UP);
        BlockPos pos = BlockPos.ORIGIN;
        RenderFacts.Facts f = new RenderFacts.Facts();
        f.emission = s.getLuminance();
        f.dampening = s.getOpacity(view, pos);
        f.shade = s.getAmbientOcclusionLightLevel(view, pos);
        f.model = s.getRenderType() == BlockRenderType.MODEL;
        f.solid = s.isOpaqueFullCube(view, pos);
        f.fullCollision = s.isFullCube(view, pos);
        f.propagatesSky = s.isTranslucent(view, pos);
        f.shapeLight = s.isOpaque() && s.hasSidedTransparency();
        f.permeable = s.getOpacity(view, pos) == 0;
        f.emissive = s.hasEmissiveLighting(view, pos);
        f.layer = layer(s.getFluidState().isEmpty() || f.model ? RenderLayers.getBlockLayer(s) : RenderLayers.getFluidLayer(s.getFluidState()));
        Vec3d offset = s.getModelOffset(view, pos);
        for (int i = 0; i < 6; i++) {
            VoxelShape side = s.getCullingFace(view, pos, FACES[i]);
            List<double[]> boxes = new ArrayList<>();
            for (Box shifted : side.getBoundingBoxes()) {
                Box b = shifted.offset(-offset.x, -offset.y, -offset.z);
                boxes.add(new double[] {b.minX, b.minY, b.minZ, b.maxX, b.maxY, b.maxZ});
            }
            if (s.isOpaque()) {
                int id16 = sides.mask(i, boxes);
                f.own[i] = f.cover[i] = sides.isFull(id16) ? RenderFacts.WHOLE : id16;
            } else {
                // Only compared with the sides of opaque blocks, which lie on the grid: cells it touches count.
                int id16 = sides.touched(i, boxes);
                f.own[i] = sides.isFull(id16) ? RenderFacts.WHOLE : id16;
                f.cover[i] = RenderFacts.NONE;
            }
        }
        return f;
    }

    /**
     * Blocks moved by their position (bamboo, plants): where bamboo's leaves reach over the block's edge the
     * client draws its end faces against an opaque block, elsewhere not. The table has the unmoved shape.
     */
    @Override
    public boolean asked(int state, int neighbour, int face) {
        return States.byId(state).getBlock().getOffsetType() == AbstractBlock.OffsetType.NONE;
    }

    private static String layer(RenderLayer l) {
        return l == RenderLayer.getSolid() ? "solid" : l == RenderLayer.getCutoutMipped() ? "cutout_mipped"
                : l == RenderLayer.getCutout() ? "cutout" : l == RenderLayer.getTranslucent() ? "translucent"
                : l == RenderLayer.getTripwire() ? "tripwire" : l.toString();
    }

    @Override
    public boolean hasRule(int id) {
        return rules.computeIfAbsent(States.byId(id).getBlock().getClass(), c -> {
            for (Class<?> k = c; k != AbstractBlock.class; k = k.getSuperclass()) {
                for (Method m : k.getDeclaredMethods()) {
                    if (m.getName().equals("isSideInvisible")) {
                        return true;
                    }
                }
            }
            return false;
        });
    }

    @Override
    public boolean skips(int state, int neighbour, int face) {
        return States.byId(state).isSideInvisible(States.byId(neighbour), FACES[face]);
    }

    @Override
    public boolean drawn(int state, int neighbour, int face) {
        view.set(States.byId(state), States.byId(neighbour), FACES[face]);
        return Block.shouldDrawSide(view.state, view, BlockPos.ORIGIN, FACES[face]);
    }
}
