package ghast.oracle.v1_12_2;

import net.minecraft.block.entity.BlockEntity;
import net.minecraft.block.entity.ShulkerBoxBlockEntity;
import net.minecraft.client.network.ClientPlayNetworkHandler;
import net.minecraft.client.world.ClientWorld;
import net.minecraft.entity.Entity;
import net.minecraft.entity.player.ClientPlayerEntity;
import net.minecraft.util.math.BlockPos;
import net.minecraft.util.math.Box;
import net.minecraft.util.profiler.Profiler;
import net.minecraft.world.Difficulty;
import net.minecraft.world.chunk.Chunk;
import net.minecraft.world.level.LevelInfo;

import java.util.List;
import java.util.Map;

/**
 * Debug switch (never golden content): prints to stderr, per tick, every collision query the client
 * player's own move makes ({@code World.doesBoxCollide(player, box)}: the query box and the boxes it
 * returns), and the shulker box block entities of the world (the ticking list against what
 * {@code World.getBlockEntity} and the chunk's block-entity map return for the same position).
 * Enabled by {@code shulker-boxes --probe true}.
 */
final class CollisionProbe {
    private CollisionProbe() {}

    static boolean enabled;
    static Harness.Run current;

    /** A client world that reports the player's collision queries. */
    static final class World extends ClientWorld {
        World(ClientPlayNetworkHandler net, LevelInfo info) {
            super(net, info, 0, Difficulty.NORMAL, new Profiler());
        }

        @Override
        public List<Box> doesBoxCollide(Entity entity, Box box) {
            List<Box> boxes = super.doesBoxCollide(entity, box);
            if (entity instanceof ClientPlayerEntity && current != null) {
                StringBuilder s = new StringBuilder();
                s.append("probe ").append(current.sc.name).append(" tick ").append(current.tick).append(" query ").append(str(box)).append(" ->");
                for (Box b : boxes) {
                    if (b.maxY > 63.0) {
                        s.append(' ').append(str(b));
                    }
                }
                System.err.println(s);
            }
            return boxes;
        }
    }

    private static String str(Box b) {
        return "[" + b.minX + "," + b.minY + "," + b.minZ + " .. " + b.maxX + "," + b.maxY + "," + b.maxZ + "]";
    }

    private static String xyz(BlockPos p) {
        return "(" + p.getX() + "," + p.getY() + "," + p.getZ() + ")";
    }

    /** After a tick: the shulker box block entities as the ticking list, the world and the chunk map see them. */
    static void blockEntities(Harness.Run run) {
        if (!enabled) {
            return;
        }
        for (BlockEntity be : run.world.tickingBlockEntities) {
            if (be instanceof ShulkerBoxBlockEntity s) {
                BlockPos pos = s.getPos();
                BlockPos at = new BlockPos(pos.getX(), pos.getY(), pos.getZ());
                Chunk chunk = run.world.getChunk(at);
                @SuppressWarnings("unchecked")
                Map<BlockPos, BlockEntity> map = (Map<BlockPos, BlockEntity>) Reflect.get(Chunk.class, chunk, "blockEntities");
                // The map lookup World.getBlockEntity starts with (without its create-if-missing step,
                // which would change the run).
                BlockEntity looked = map.get(at);
                StringBuilder keys = new StringBuilder();
                for (Map.Entry<BlockPos, BlockEntity> e : map.entrySet()) {
                    keys.append(' ').append(e.getKey().getClass().getSimpleName()).append(xyz(e.getKey()))
                            .append("=#").append(System.identityHashCode(e.getValue()));
                }
                System.err.println("probe " + run.sc.name + " tick " + run.tick + " ticking #" + System.identityHashCode(s) + " at "
                        + xyz(pos) + " removed " + s.isRemoved() + " stage " + s.method_13743() + " progress "
                        + Reflect.getFloat(ShulkerBoxBlockEntity.class, s, "field_15163") + "; chunk map get -> #"
                        + System.identityHashCode(looked) + "; chunk map:" + keys);
            }
        }
    }
}
