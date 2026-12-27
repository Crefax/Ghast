package ghast.oracle.modern;

import ghast.oracle.RenderFacts;
import ghast.oracle.Scenario;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.world.level.BlockGetter;
import net.minecraft.world.level.EmptyBlockGetter;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.LeavesBlock;
import net.minecraft.world.level.block.RenderShape;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.shapes.Shapes;
import net.minecraft.world.phys.shapes.VoxelShape;

import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.function.Consumer;

/**
 * Render facts of every modern block state ({@code render_facts.jsonl.gz}): light, ambient occlusion and
 * face culling as the client's chunk mesher and light engine read them, with see-through leaves (the
 * default graphics). Schema: oracle/README.md, "Render facts".
 */
final class RenderDump implements RenderFacts.Version {
    private static final Direction[] FACES = Direction.values();
    private static final BlockGetter NOWHERE = EmptyBlockGetter.INSTANCE;

    private final List<Block> blocks = new ArrayList<>();
    private final RenderFacts.Sides sides = new RenderFacts.Sides();
    private final Map<Class<?>, Boolean> rules = new HashMap<>();
    /** The state's own answer (26.3 and later), or null where the mesher combines two other facts. */
    private final Method permeable = method("isLightPermeable");
    private final Method viewBlocking = method("isViewBlocking", BlockGetter.class, BlockPos.class);
    private final Method emissive = method("emissiveRendering");
    private final Method emissiveAt = method("emissiveRendering", BlockGetter.class, BlockPos.class);

    private RenderDump() {
        BuiltInRegistries.BLOCK.forEach(blocks::add);
    }

    static void lines(Consumer<String> sink) {
        // A joined client: block tags are bound (the ice and bars rules read them).
        new Harness.Run(new Scenario("render_dump").spawn(0.5, 100, 0.5, 0, 0));
        LeavesBlock.setCutoutLeaves(true);
        RenderDump dump = new RenderDump();
        RenderFacts.write(Main.VERSION, dump, dump.sides, sink);
    }

    @Override
    public int blocks() {
        return blocks.size();
    }

    @Override
    public String name(int block) {
        return BuiltInRegistries.BLOCK.getKey(blocks.get(block)).getPath();
    }

    @Override
    public int first(int block) {
        return States.id(blocks.get(block).getStateDefinition().getPossibleStates().get(0));
    }

    @Override
    public int size(int block) {
        return blocks.get(block).getStateDefinition().getPossibleStates().size();
    }

    @Override
    public RenderFacts.Facts read(int id) {
        BlockState s = States.byId(id);
        RenderFacts.Facts f = new RenderFacts.Facts();
        f.emission = s.getLightEmission();
        f.dampening = s.getLightDampening();
        f.shade = s.getShadeBrightness(NOWHERE, BlockPos.ZERO);
        f.model = s.getRenderShape() == RenderShape.MODEL;
        f.solid = s.isSolidRender();
        f.fullCollision = s.isCollisionShapeFullBlock(NOWHERE, BlockPos.ZERO);
        f.propagatesSky = s.propagatesSkylightDown();
        f.shapeLight = s.canOcclude() && s.useShapeForLightOcclusion();
        f.permeable = permeable != null ? ask(permeable, s) : !ask(viewBlocking, s, NOWHERE, BlockPos.ZERO) || s.getLightDampening() == 0;
        f.emissive = emissive != null ? ask(emissive, s) : ask(emissiveAt, s, NOWHERE, BlockPos.ZERO);
        for (int i = 0; i < 6; i++) {
            f.own[i] = f.cover[i] = side(s.getFaceOcclusionShape(FACES[i]), i);
        }
        return f;
    }

    /** Vanilla compares side shapes with the two constants by identity before it looks at their cells. */
    private int side(VoxelShape shape, int face) {
        if (shape == Shapes.empty()) {
            return RenderFacts.NONE;
        }
        if (shape == Shapes.block()) {
            return RenderFacts.WHOLE;
        }
        List<double[]> boxes = new ArrayList<>();
        for (AABB b : shape.toAabbs()) {
            boxes.add(new double[] {b.minX, b.minY, b.minZ, b.maxX, b.maxY, b.maxZ});
        }
        return sides.mask(face, boxes);
    }

    @Override
    public boolean hasRule(int id) {
        return rules.computeIfAbsent(States.byId(id).getBlock().getClass(), c -> {
            for (Class<?> k = c; k != BlockBehaviour.class; k = k.getSuperclass()) {
                for (Method m : k.getDeclaredMethods()) {
                    if (m.getName().equals("skipRendering")) {
                        return true;
                    }
                }
            }
            return false;
        });
    }

    @Override
    public boolean skips(int state, int neighbour, int face) {
        return States.byId(state).skipRendering(States.byId(neighbour), FACES[face]);
    }

    @Override
    public boolean drawn(int state, int neighbour, int face) {
        return Block.shouldRenderFace(States.byId(state), States.byId(neighbour), FACES[face]);
    }

    private static Method method(String name, Class<?>... parameters) {
        try {
            return BlockBehaviour.BlockStateBase.class.getMethod(name, parameters);
        } catch (NoSuchMethodException e) {
            return null;
        }
    }

    private static boolean ask(Method m, BlockState s, Object... args) {
        try {
            return (boolean) m.invoke(s, args);
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
    }
}
