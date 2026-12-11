package ghast.oracle.modern;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.SectionPos;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.protocol.game.ClientboundBlockEventPacket;
import net.minecraft.network.protocol.game.ClientboundBlockUpdatePacket;
import net.minecraft.network.protocol.game.ClientboundSetTimePacket;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.level.EmptyBlockGetter;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.entity.TickingBlockEntity;
import net.minecraft.world.level.block.piston.PistonBaseBlock;
import net.minecraft.world.level.block.piston.PistonHeadBlock;
import net.minecraft.world.level.block.piston.PistonMovingBlockEntity;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.material.PushReaction;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.shapes.CubeVoxelShape;
import net.minecraft.world.phys.shapes.DiscreteVoxelShape;
import net.minecraft.world.phys.shapes.VoxelShape;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.function.Consumer;

import static ghast.oracle.Scenario.BACK;
import static ghast.oracle.Scenario.FORWARD;
import static ghast.oracle.Scenario.JUMP;
import static ghast.oracle.Scenario.LEFT;
import static ghast.oracle.Scenario.RIGHT;
import static ghast.oracle.Scenario.SNEAK;
import static ghast.oracle.Scenario.SPRINT;

/**
 * Piston cases of the modern client (added for ghast 0.4.9): pistons around the player move blocks
 * through the real client code. The server's block-event packet (extend / retract), block-update
 * packets and set-time packets are encoded with their stream codecs, decoded again and handed to the
 * real {@code ClientPacketListener}; the client runs {@code PistonBaseBlock.triggerEvent} on the block
 * in its own level (the real {@code PistonStructureResolver}, moving-piston blocks with real
 * {@code PistonMovingBlockEntity}s, the client's shape updates through the real neighbour updater).
 * Each tick the harness runs the part of {@code Minecraft.tick} after the entities that matters here:
 * the level's {@code tickBlockEntities()} (the moving blocks advance and push entities with the real
 * {@code Entity.move(PISTON, ..)}) and {@code ClientLevel.tick}'s game-time step.
 *
 * <p>What is faked: level events draw nothing (the particles and sounds of what a push destroys, as in the
 * dig and place dumps); a set-time packet sets the level's game time (the handler's telemetry and
 * world-clock parts do not touch movement); of {@code ClientLevel.tick} only the game-time step
 * runs (the rest is sky, flashes, light and the border, which piston cases do not change). Tick records
 * add {@code pistons}: the live piston block entities in ticking order, the blocks of the watched region
 * that changed during the tick and, for cases with other entities, the entities as the block entities
 * found them ({@code entities_mid}: after every entity's tick, before the moving blocks).
 *
 * <p>Fuzz cases ({@code _pi}) are driven like the 1.16.5 ones: before each tick the driver looks at the
 * client level as a server in lockstep would and sends extend / retract events, the server's echo
 * block updates, set-time packets and foreign block updates. Recorded cases are not driven again.
 */
final class Pistons {
    private Pistons() {}

    static final int GOLDEN_FUZZ = 100;

    /** A piston case (non-null in {@link Ext.Setup#pistons}). */
    static final class Config {
        /** Fuzz driver (generation only; a case read back from records is not driven). */
        Driver driver;
        /** Moving pistons the server's chunk data carries (header key {@code chunk_moving} when not empty). */
        final List<ChunkMoving> chunkMoving = new ArrayList<>();
        /** Shulker box case ({@link ShulkerBoxes}): tick records also hold the lids (header key {@code lids}). */
        boolean lids;
    }

    /**
     * A moving piston in a column as the server holds it: a moving-piston block whose
     * {@code PistonMovingBlockEntity} (moved state, direction, progress, extending, source) goes into the
     * chunk packet's block-entity list with its update tag.
     */
    record ChunkMoving(int x, int y, int z, int pushed, int facing, float progress, boolean extending, boolean source) {}

    /**
     * {@code Harness.loadChunk}: the case's moving pistons of column {@code (cx, cz)} become block
     * entities of the server-side column before it is serialised; the client then decodes the chunk
     * packet with them (its {@code LevelChunk.replaceWithPacketData}).
     */
    static void chunkBlockEntities(Scenario sc, net.minecraft.world.level.chunk.LevelChunk source, int cx, int cz) {
        Config c = of(sc);
        if (c == null) {
            return;
        }
        for (ChunkMoving m : c.chunkMoving) {
            if (m.x() >> 4 != cx || m.z() >> 4 != cz) {
                continue;
            }
            BlockPos pos = new BlockPos(m.x(), m.y(), m.z());
            BlockState here = source.getBlockState(pos);
            if (!here.is(Blocks.MOVING_PISTON)) {
                throw new IllegalArgumentException("chunk moving piston without a moving-piston block: " + m);
            }
            PistonMovingBlockEntity be = new PistonMovingBlockEntity(pos, here, States.byId(m.pushed()),
                    Direction.from3DDataValue(m.facing()), m.extending(), m.source());
            Reflect.set(PistonMovingBlockEntity.class, be, "progress", m.progress());
            Reflect.set(PistonMovingBlockEntity.class, be, "progressO", m.progress());
            source.setBlockEntity(be);
            if (source.getBlockEntity(pos) != be) {
                throw new IllegalStateException("block entity not kept: " + m);
            }
            // The chunk packet carries the block entity's update tag (PistonMovingBlockEntity.getUpdateTag).
            var tag = be.getUpdateTag(source.getLevel().registryAccess());
            if (!tag.contains("blockState") || !tag.contains("progress") || !tag.contains("facing")) {
                throw new IllegalStateException("moving piston without its update tag: " + tag);
            }
        }
    }

    /** Block-event packet: type 0 extend, 1 retract, 2 retract without pulling, data = facing; block = registry id. */
    record BlockAction(int x, int y, int z, int type, int data, int block) implements Scenario.VersionEvent {}

    /** Block-update packet: a block state id at a position. */
    record BlockChange(int x, int y, int z, int raw) implements Scenario.VersionEvent {}

    /** Set-time packet (game time; no clock updates). */
    record WorldTime(long time) implements Scenario.VersionEvent {}

    /** The region whose block changes are recorded (inclusive). */
    static final int[] WATCH = {-8, 58, -8, 8, 72, 8};

    /** Direction offsets by 3D data value (down, up, north, south, west, east). */
    static final int[][] OFFSET = {{0, -1, 0}, {0, 1, 0}, {0, 0, -1}, {0, 0, 1}, {-1, 0, 0}, {1, 0, 0}};
    static final String[] FACING = {"down", "up", "north", "south", "west", "east"};
    static final int DOWN = 0, UP = 1, NORTH = 2, SOUTH = 3, WEST = 4, EAST = 5;

    static Config of(Scenario sc) {
        Ext.Setup s = Ext.of(sc);
        return s == null ? null : s.pistons;
    }

    private static int s(String spec) {
        return States.id(spec);
    }

    private static int piston(boolean sticky, int facing, boolean extended) {
        return s((sticky ? "sticky_piston" : "piston") + "[facing=" + FACING[facing] + ",extended=" + extended + "]");
    }

    private static int blockId(boolean sticky) {
        return BuiltInRegistries.BLOCK.getId(sticky ? Blocks.STICKY_PISTON : Blocks.PISTON);
    }

    // ---- packets ----------------------------------------------------------------------------------

    static boolean apply(Harness.Run run, Scenario.VersionEvent e) {
        if (ShulkerBoxes.apply(e)) {
            return true;
        }
        if (e instanceof BlockAction a) {
            ClientboundBlockEventPacket p = new ClientboundBlockEventPacket(new BlockPos(a.x(), a.y(), a.z()),
                    BuiltInRegistries.BLOCK.byId(a.block()), a.type(), a.data());
            Harness.listener.handleBlockEvent(Harness.roundTrip(ClientboundBlockEventPacket.STREAM_CODEC, p));
            return true;
        }
        if (e instanceof BlockChange c) {
            ClientboundBlockUpdatePacket p = new ClientboundBlockUpdatePacket(new BlockPos(c.x(), c.y(), c.z()), States.byId(c.raw()));
            Harness.listener.handleBlockUpdate(Harness.roundTrip(ClientboundBlockUpdatePacket.STREAM_CODEC, p));
            return true;
        }
        if (e instanceof WorldTime w) {
            // handleSetTime: the level's game time (its telemetry and world-clock parts do not touch
            // movement; the harness has no telemetry manager and the packet carries no clocks).
            ClientboundSetTimePacket p = Harness.roundTrip(ClientboundSetTimePacket.STREAM_CODEC, new ClientboundSetTimePacket(w.time(), Map.of()));
            run.level.setTimeFromServer(p.gameTime());
            return true;
        }
        return false;
    }

    // ---- the block-entity half of the tick ---------------------------------------------------------

    @SuppressWarnings("unchecked")
    private static List<TickingBlockEntity> tickers(Harness.Run run) {
        return (List<TickingBlockEntity>) Reflect.get(Level.class, run.level, "blockEntityTickers");
    }

    /**
     * After the entities: {@code Level.tickBlockEntities()} (with the probe first for cases with other
     * entities), the player's sync where the version sends it after the block entities
     * ({@code Compat.afterBlockEntities}), then the border step of the plain harness, then
     * {@code ClientLevel.tickTime()}.
     */
    static void afterEntities(Harness.Run run, Runnable border) {
        if (of(run.sc) == null) {
            Compat.afterBlockEntities(run.player);
            border.run();
            return;
        }
        PROBE.seen.clear();
        PROBE.order.clear();
        Ext.Setup s = Ext.of(run.sc);
        boolean probe = s.entities != null && !s.entities.isEmpty();
        if (probe) {
            PROBE.run = run;
            tickers(run).add(0, PROBE);
        }
        run.level.tickBlockEntities();
        if (probe) {
            tickers(run).remove(PROBE);
        }
        Compat.afterBlockEntities(run.player);
        border.run();
        // ClientLevel.tickTime (the tick rate manager runs normally).
        run.level.setTimeFromServer(run.level.getGameTime() + 1L);
    }

    /**
     * Records the other entities as the block entities find them (after every entity's tick, before
     * the moving blocks move anything): a harness device in the block-entity tick list, first, that
     * only reads.
     */
    static final class Probe implements TickingBlockEntity {
        final List<double[]> seen = new ArrayList<>();
        /** Entity ids (the player too) in {@code Level.getEntities} order at that moment. */
        final List<Integer> order = new ArrayList<>();
        final long[] playerSection = new long[3];
        Harness.Run run;

        @Override
        public void tick() {
            long[] ps = section(run.player);
            System.arraycopy(ps, 0, playerSection, 0, 3);
            for (Entity e : run.level.entitiesForRendering()) {
                if (e == run.player) {
                    continue;
                }
                AABB b = e.getBoundingBox();
                long[] sec = section(e);
                seen.add(new double[] {e.getId(), e.getX(), e.getY(), e.getZ(), b.minX, b.minY, b.minZ, b.maxX, b.maxY, b.maxZ,
                        e.onGround() ? 1 : 0, e.maxUpStep(), e.canBeCollidedWith(null) ? 1 : 0, e.isPushable() ? 1 : 0,
                        e.getPistonPushReaction().ordinal(), sec[0], sec[1], sec[2], e.isLocalInstanceAuthoritative() ? 1 : 0});
            }
            for (Entity e : run.level.getEntities((Entity) null, run.player.getBoundingBox().inflate(48.0))) {
                order.add(e.getId());
            }
        }

        @Override
        public boolean isRemoved() {
            return false;
        }

        @Override
        public BlockPos getPos() {
            return BlockPos.ZERO;
        }

        @Override
        public String getType() {
            return "ghast:probe";
        }
    }

    private static final Probe PROBE = new Probe();

    /** The entity section an entity is filed in (section x, y, z). */
    static long[] section(Entity e) {
        Object cb = Reflect.get(Entity.class, e, "levelCallback");
        try {
            java.lang.reflect.Field f = cb.getClass().getDeclaredField("currentSectionKey");
            f.setAccessible(true);
            long key = f.getLong(cb);
            return new long[] {SectionPos.x(key), SectionPos.y(key), SectionPos.z(key)};
        } catch (ReflectiveOperationException ex) {
            throw new IllegalStateException("no entity section for " + e, ex);
        }
    }

    // ---- world access -----------------------------------------------------------------------------

    private static int[] snapshot;

    private static int[] snapshot(Harness.Run run) {
        int[] w = WATCH;
        int[] out = new int[(w[3] - w[0] + 1) * (w[4] - w[1] + 1) * (w[5] - w[2] + 1)];
        int i = 0;
        for (int x = w[0]; x <= w[3]; x++) {
            for (int y = w[1]; y <= w[4]; y++) {
                for (int z = w[2]; z <= w[5]; z++) {
                    out[i++] = States.id(run.level.getBlockState(new BlockPos(x, y, z)));
                }
            }
        }
        return out;
    }

    /**
     * Forgets what the probe saw last (a set written after another one in the same JVM starts as in
     * a fresh JVM: the probe's last tick is otherwise printed by the next set's first piston case).
     */
    static void resetProbe() {
        PROBE.seen.clear();
        PROBE.order.clear();
        java.util.Arrays.fill(PROBE.playerSection, 0L);
        PROBE.run = null;
    }

    /** End of setup: the snapshot changes are recorded against; the driver starts over. */
    static void setup(Harness.Run run) {
        // Each case starts with an empty probe where the shim says so (Compat.freshProbePerCase).
        if (Compat.freshProbePerCase()) {
            resetProbe();
        }
        Config c = of(run.sc);
        if (c == null) {
            return;
        }
        // Level events (block-break particles and sounds of what a push destroys) only draw: a
        // handler that shows nothing, as in the dig and place dumps.
        Reflect.set(net.minecraft.client.multiplayer.ClientLevel.class, run.level, "levelEventHandler",
                new net.minecraft.client.renderer.LevelEventHandler(Harness.client, run.level) {
                    @Override
                    public void levelEvent(int type, BlockPos pos, int data) {}

                    @Override
                    public void globalLevelEvent(int type, BlockPos pos, int data) {}
                });
        snapshot = snapshot(run);
        if (c.driver != null) {
            c.driver.reset(run.sc);
        }
    }

    /** Before each tick: a driven case gets its events for the tick. */
    static Scenario.Tick drive(Harness.Run run, int i, Scenario.Tick t) {
        Config c = of(run.sc);
        if (c == null || c.driver == null) {
            return t;
        }
        Scenario.Tick d = c.driver.drive(run, i);
        run.sc.ticks.set(i, d);
        return d;
    }

    /** The fuzz driver: piston events the way a server in lockstep with this client would send them. */
    static final class Driver {
        final long seed;
        final int index;
        /** Pistons: x, y, z, facing, sticky (0/1). */
        final List<int[]> pistons = new ArrayList<>();
        Rng rng;
        int[] next;
        /** Pending echo updates: tick, x, y, z, raw. */
        final List<int[]> echoes = new ArrayList<>();
        List<Scenario.Tick> base;

        Driver(long seed, int index) {
            this.seed = seed;
            this.index = index;
        }

        void reset(Scenario sc) {
            if (base == null) {
                base = List.copyOf(sc.ticks);
            }
            rng = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x70697374L);
            next = new int[pistons.size()];
            for (int k = 0; k < next.length; k++) {
                next[k] = rng.range(1, 8);
            }
            echoes.clear();
        }

        Scenario.Tick drive(Harness.Run run, int i) {
            Scenario.Tick t = base.get(i);
            List<Scenario.Event> ev = new ArrayList<>(t.events());
            for (int k = echoes.size() - 1; k >= 0; k--) {
                int[] e = echoes.get(k);
                if (e[0] == i) {
                    ev.add(new BlockChange(e[1], e[2], e[3], e[4]));
                    echoes.remove(k);
                }
            }
            for (int k = 0; k < pistons.size(); k++) {
                int[] p = pistons.get(k);
                if (i < next[k]) {
                    continue;
                }
                BlockState st = run.level.getBlockState(new BlockPos(p[0], p[1], p[2]));
                Block want = p[4] == 1 ? Blocks.STICKY_PISTON : Blocks.PISTON;
                if (!st.is(want)) {
                    continue;
                }
                int facing = p[3];
                if (!st.getValue(PistonBaseBlock.EXTENDED)) {
                    ev.add(new BlockAction(p[0], p[1], p[2], 0, facing, blockId(p[4] == 1)));
                    if (rng.chance(0.5)) {
                        echoes.add(new int[] {i + rng.range(1, 2), p[0], p[1], p[2], States.id(st.setValue(PistonBaseBlock.EXTENDED, true))});
                    }
                    next[k] = i + rng.range(1, 7);
                } else {
                    if (rng.chance(0.7)) {
                        // The server sets extended=false before it queues the retract event.
                        ev.add(new BlockChange(p[0], p[1], p[2], States.id(st.setValue(PistonBaseBlock.EXTENDED, false))));
                    }
                    // Type 2: the server's fast retract (the head was still moving), no pull.
                    ev.add(new BlockAction(p[0], p[1], p[2], rng.chance(0.25) ? 2 : 1, facing, blockId(p[4] == 1)));
                    next[k] = i + rng.range(3, 9);
                }
            }
            if (rng.chance(0.06)) {
                ev.add(new WorldTime(run.level.getGameTime() + rng.range(-2, 1)));
            }
            if (rng.chance(0.04)) {
                // A foreign block update near the player (a block placed or broken by someone).
                int x = rng.range(-3, 3), y = rng.range(62, 67), z = rng.range(-3, 3);
                int[] pal = {s("air"), s("stone"), s("oak_planks"), s("slime_block"), s("honey_block")};
                ev.add(new BlockChange(x, y, z, pal[rng.nextInt(pal.length)]));
            }
            return new Scenario.Tick(t.keys(), t.yaw(), t.pitch(), List.copyOf(ev));
        }
    }

    // ---- recording --------------------------------------------------------------------------------

    /** The block entity a level ticker runs (the rebindable wrapper's bound ticker), or null. */
    private static Object boundEntity(TickingBlockEntity t) {
        try {
            java.lang.reflect.Field f = t.getClass().getDeclaredField("ticker");
            f.setAccessible(true);
            Object bound = f.get(t);
            java.lang.reflect.Field g = bound.getClass().getDeclaredField("blockEntity");
            g.setAccessible(true);
            return g.get(bound);
        } catch (NoSuchFieldException e) {
            return null;
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
    }

    /** Live piston block entities in ticking order, the watched blocks changed during the tick, the probe. */
    static void tickRecord(Json j, Harness.Run run) {
        if (of(run.sc) == null) {
            return;
        }
        j.key("pistons").beginObject();
        j.key("moving").beginArray();
        Class<?> c = PistonMovingBlockEntity.class;
        for (TickingBlockEntity t : tickers(run)) {
            if (t.isRemoved() || !(boundEntity(t) instanceof PistonMovingBlockEntity p) || p.isRemoved()) {
                continue;
            }
            BlockPos pos = p.getBlockPos();
            j.beginObject();
            j.key("pos").beginArray().value(pos.getX()).value(pos.getY()).value(pos.getZ()).endArray();
            j.field("pushed", States.id(p.getMovedState()));
            j.field("facing", p.getDirection().get3DDataValue());
            j.field("extending", p.isExtending()).field("source", p.isSourcePiston());
            j.fieldF32("progress", Reflect.getFloat(c, p, "progress"));
            j.fieldF32("last_progress", Reflect.getFloat(c, p, "progressO"));
            j.field("hold", Reflect.getInt(c, p, "deathTicks"));
            j.endObject();
        }
        j.endArray();
        if (!PROBE.seen.isEmpty()) {
            j.key("entities_mid").beginArray();
            for (double[] v : PROBE.seen) {
                j.beginObject().field("id", (long) v[0]);
                j.key("pos").beginArray().f64(v[1]).f64(v[2]).f64(v[3]).endArray();
                j.key("post").beginArray().f64(v[4]).f64(v[5]).f64(v[6]).f64(v[7]).f64(v[8]).f64(v[9]).endArray();
                j.field("on_ground", v[10] != 0).fieldF32("step", (float) v[11]).field("collidable", v[12] != 0);
                j.field("pushable", v[13] != 0).field("piston", (int) v[14]);
                j.key("section").beginArray().value((long) v[15]).value((long) v[16]).value((long) v[17]).endArray();
                j.field("authoritative", v[18] != 0);
                j.endObject();
            }
            j.endArray();
            j.key("query").beginArray();
            for (int id : PROBE.order) {
                j.value(id);
            }
            j.endArray();
            j.key("player_section").beginArray().value(PROBE.playerSection[0]).value(PROBE.playerSection[1]).value(PROBE.playerSection[2])
                    .endArray();
        }
        if (of(run.sc).lids) {
            ShulkerBoxes.record(j, run);
        }
        j.key("changes").beginArray();
        int[] now = snapshot(run);
        int[] w = WATCH;
        int i = 0;
        for (int x = w[0]; x <= w[3]; x++) {
            for (int y = w[1]; y <= w[4]; y++) {
                for (int z = w[2]; z <= w[5]; z++) {
                    if (now[i] != snapshot[i]) {
                        j.beginArray().value(x).value(y).value(z).value(now[i]).endArray();
                    }
                    i++;
                }
            }
        }
        snapshot = now;
        j.endArray();
        j.endObject();
    }

    static boolean event(Json j, Scenario.VersionEvent e) {
        if (ShulkerBoxes.event(j, e)) {
            return true;
        }
        if (e instanceof BlockAction a) {
            j.field("type", "block_action");
            j.key("pos").beginArray().value(a.x()).value(a.y()).value(a.z()).endArray();
            j.field("action", a.type()).field("data", a.data()).field("block", a.block());
        } else if (e instanceof WorldTime w) {
            j.field("type", "world_time").field("time", w.time());
        } else if (e instanceof BlockChange c) {
            j.field("type", "block_change");
            j.key("pos").beginArray().value(c.x()).value(c.y()).value(c.z()).endArray();
            j.field("raw", c.raw());
        } else {
            return false;
        }
        return true;
    }

    static Scenario.VersionEvent read(JsonObject ev) {
        return switch (ev.get("type").getAsString()) {
            case "block_action" -> {
                JsonArray p = ev.getAsJsonArray("pos");
                yield new BlockAction(p.get(0).getAsInt(), p.get(1).getAsInt(), p.get(2).getAsInt(), ev.get("action").getAsInt(),
                        ev.get("data").getAsInt(), ev.get("block").getAsInt());
            }
            case "world_time" -> new WorldTime(ev.get("time").getAsLong());
            case "block_change" -> {
                JsonArray p = ev.getAsJsonArray("pos");
                yield new BlockChange(p.get(0).getAsInt(), p.get(1).getAsInt(), p.get(2).getAsInt(), ev.get("raw").getAsInt());
            }
            default -> ShulkerBoxes.read(ev);
        };
    }

    /** The {@code pistons} field of the header's {@code ext} object. */
    static void header(Json j, Scenario sc) {
        if (of(sc) == null) {
            return;
        }
        j.key("pistons").beginObject().key("watch").beginArray();
        for (int v : WATCH) {
            j.value(v);
        }
        j.endArray();
        Config c = of(sc);
        if (c.lids) {
            j.field("lids", true);
        }
        if (!c.chunkMoving.isEmpty()) {
            j.key("chunk_moving").beginArray();
            for (ChunkMoving m : c.chunkMoving) {
                j.beginObject();
                j.key("pos").beginArray().value(m.x()).value(m.y()).value(m.z()).endArray();
                j.field("pushed", m.pushed()).field("facing", m.facing()).fieldF32("progress", m.progress());
                j.field("extending", m.extending()).field("source", m.source());
                j.endObject();
            }
            j.endArray();
        }
        j.endObject();
    }

    static void readHeader(JsonObject ext, Ext.Setup st) {
        if (ext.has("pistons")) {
            st.pistons = new Config();
            JsonObject p = ext.getAsJsonObject("pistons");
            st.pistons.lids = p.has("lids");
            if (p.has("chunk_moving")) {
                for (var e : p.getAsJsonArray("chunk_moving")) {
                    JsonObject m = e.getAsJsonObject();
                    JsonArray pos = m.getAsJsonArray("pos");
                    st.pistons.chunkMoving.add(new ChunkMoving(pos.get(0).getAsInt(), pos.get(1).getAsInt(), pos.get(2).getAsInt(),
                            m.get("pushed").getAsInt(), m.get("facing").getAsInt(), ScenarioReader.f32(m.get("progress")),
                            m.get("extending").getAsBoolean(), m.get("source").getAsBoolean()));
                }
            }
        }
    }

    // ---- facts and shapes -------------------------------------------------------------------------

    /**
     * What the client's {@code PistonStructureResolver} / {@code PistonBaseBlock.isPushable} and its shape
     * updates read of each block: air, destroy speed -1, push reaction (0 normal, 1 destroy, 2 block, 3
     * ignore, 4 push only), block entity, whether every state agrees, the state id range, the class whose
     * {@code updateShape} the block runs, and the tags / kinds the connecting blocks test.
     */
    static void facts(Consumer<String> sink) {
        Harness.init();
        for (Block b : BuiltInRegistries.BLOCK) {
            BlockState st = b.defaultBlockState();
            Json j = new Json().beginObject();
            j.field("type", "piston_fact");
            j.field("block", BuiltInRegistries.BLOCK.getId(b));
            j.field("name", BuiltInRegistries.BLOCK.getKey(b).getPath());
            j.field("air", st.isAir());
            j.field("unbreakable", st.getDestroySpeed(EmptyBlockGetter.INSTANCE, BlockPos.ZERO) == -1.0F);
            j.field("piston", st.getPistonPushReaction().ordinal());
            j.field("block_entity", st.hasBlockEntity());
            boolean same = true;
            for (BlockState o : b.getStateDefinition().getPossibleStates()) {
                same &= o.getPistonPushReaction() == st.getPistonPushReaction() && o.isAir() == st.isAir()
                        && o.hasBlockEntity() == st.hasBlockEntity()
                        && (o.getDestroySpeed(EmptyBlockGetter.INSTANCE, BlockPos.ZERO) == -1.0F)
                        == (st.getDestroySpeed(EmptyBlockGetter.INSTANCE, BlockPos.ZERO) == -1.0F);
            }
            j.field("same_for_all_states", same);
            j.field("first_state", States.id(b.getStateDefinition().getPossibleStates().get(0)));
            j.field("states", b.getStateDefinition().getPossibleStates().size());
            j.field("shape_update", shapeUpdateClass(b));
            j.field("walls", st.is(net.minecraft.tags.BlockTags.WALLS)).field("fences", st.is(net.minecraft.tags.BlockTags.FENCES));
            j.field("wooden_fences", st.is(net.minecraft.tags.BlockTags.WOODEN_FENCES));
            j.field("wall_post_override", st.is(net.minecraft.tags.BlockTags.WALL_POST_OVERRIDE));
            j.field("cannot_connect", Block.isExceptionForConnection(st));
            j.field("snow", st.is(net.minecraft.tags.BlockTags.SNOW));
            j.field("dynamic_shape", b.hasDynamicShape());
            sink.accept(j.endObject().toString());
        }
    }

    /**
     * What the moving blocks read of other entities, per entity type, from a fresh client
     * instance ({@code EntityType.create}): step height ({@code maxUpStep}), push reaction,
     * {@code isPushable}, {@code canBeCollidedWith}, whether it is attached to a block (its
     * {@code move} does nothing on the client) and whether it is living.
     */
    static void entityFacts(Consumer<String> sink) {
        Harness.init();
        Scenario sc = new Scenario("piston_entity_facts").fill(-2, 63, -2, 2, 63, 2, s("stone"), 0).spawn(0.5, 64, 0.5, 0, 0);
        Harness.Run run = new Harness.Run(sc);
        for (net.minecraft.world.entity.EntityType<?> t : BuiltInRegistries.ENTITY_TYPE) {
            Entity e;
            try {
                e = t.create(run.level, net.minecraft.world.entity.EntitySpawnReason.LOAD);
            } catch (RuntimeException ex) {
                e = null;
            }
            Json j = new Json().beginObject().field("type", "piston_entity").field("name", BuiltInRegistries.ENTITY_TYPE.getKey(t).getPath());
            j.field("instance", e != null);
            if (e != null) {
                j.fieldF32("step", e.maxUpStep());
                j.field("piston", e.getPistonPushReaction().ordinal());
                j.field("pushable", e.isPushable()).field("collidable", e.canBeCollidedWith(null));
                j.field("attached", e instanceof net.minecraft.world.entity.decoration.BlockAttachedEntity);
                j.field("living", e instanceof net.minecraft.world.entity.LivingEntity);
            }
            sink.accept(j.endObject().toString());
        }
    }

    /** The simple name of the class that declares the block's {@code updateShape}. */
    private static String shapeUpdateClass(Block b) {
        for (Class<?> c = b.getClass(); c != null; c = c.getSuperclass()) {
            for (java.lang.reflect.Method m : c.getDeclaredMethods()) {
                if (m.getName().equals("updateShape") && m.getParameterCount() == 8) {
                    return c.getSimpleName();
                }
            }
        }
        throw new IllegalStateException("no updateShape for " + b);
    }

    private static void shapeJson(Json j, VoxelShape shape) {
        DiscreteVoxelShape v = (DiscreteVoxelShape) Reflect.get(VoxelShape.class, shape, "shape");
        int nx = v.getXSize(), ny = v.getYSize(), nz = v.getZSize();
        StringBuilder filled = new StringBuilder();
        for (int x = 0; x < nx; x++) {
            for (int y = 0; y < ny; y++) {
                for (int z = 0; z < nz; z++) {
                    filled.append(v.isFull(x, y, z) ? '1' : '0');
                }
            }
        }
        j.field("class", shape instanceof CubeVoxelShape ? "simple" : shape.getClass().getSimpleName());
        j.key("sizes").beginArray().value(nx).value(ny).value(nz).endArray();
        for (Direction.Axis axis : Direction.Axis.values()) {
            j.key("points_" + axis.getName()).beginArray();
            it.unimi.dsi.fastutil.doubles.DoubleList list = shape.getCoords(axis);
            for (int i = 0; i < list.size(); i++) {
                j.f64(list.getDouble(i));
            }
            j.endArray();
        }
        j.field("filled", filled.toString());
    }

    private static VoxelShape movingShape(BlockState moved, Direction dir, boolean extending, boolean source, float progress) {
        PistonMovingBlockEntity be = new PistonMovingBlockEntity(BlockPos.ZERO, Blocks.MOVING_PISTON.defaultBlockState(), moved, dir, extending, source);
        Reflect.set(PistonMovingBlockEntity.class, be, "progress", progress);
        Reflect.set(PistonMovingBlockEntity.class, be, "progressO", progress);
        return be.getCollisionShape(EmptyBlockGetter.INSTANCE, BlockPos.ZERO);
    }

    /**
     * The collision shapes of the piston's own moving parts ({@code PistonMovingBlockEntity.getCollisionShape}:
     * re-simplified unions): the extending head and the retracting base (normal and sticky), every facing,
     * progress 0, 0.5 and 1.
     */
    static void shapes(Consumer<String> sink) {
        Harness.init();
        String[] kinds = {"head", "base", "sticky_base"};
        float[] progress = {0.0F, 0.5F, 1.0F};
        for (int f = 0; f < 6; f++) {
            Direction dir = Direction.from3DDataValue(f);
            for (String kind : kinds) {
                for (float pr : progress) {
                    BlockState moved;
                    boolean extending;
                    if (kind.equals("head")) {
                        moved = Blocks.PISTON_HEAD.defaultBlockState().setValue(PistonHeadBlock.FACING, dir);
                        extending = true;
                    } else {
                        moved = (kind.equals("base") ? Blocks.PISTON : Blocks.STICKY_PISTON).defaultBlockState().setValue(PistonBaseBlock.FACING, dir);
                        extending = false;
                    }
                    Json j = new Json().beginObject().field("type", "piston_shape").field("facing", f).field("kind", kind);
                    j.fieldF32("progress", pr);
                    shapeJson(j, movingShape(moved, dir, extending, true, pr));
                    sink.accept(j.endObject().toString());
                }
            }
        }
    }

    /**
     * The collision shapes of moved (not source) blocks: for every distinct collision shape of a movable
     * state with more than one box (the first state of each shape in id order), each facing, extending or
     * retracting, progress 0, 0.5 and 1: the grid the moving block collides with.
     */
    static void movingShapes(Consumer<String> sink) {
        Harness.init();
        java.util.Set<String> seen = new java.util.HashSet<>();
        float[] progress = {0.0F, 0.5F, 1.0F};
        for (BlockState st : Block.BLOCK_STATE_REGISTRY) {
            PushReaction r = st.getPistonPushReaction();
            if (st.getDestroySpeed(EmptyBlockGetter.INSTANCE, BlockPos.ZERO) == -1.0F || Compat.immovableOrPopped(r)
                    || st.hasBlockEntity()) {
                continue;
            }
            VoxelShape base = st.getCollisionShape(EmptyBlockGetter.INSTANCE, BlockPos.ZERO);
            if (base.toAabbs().size() < 2 || !seen.add(base.toAabbs().toString())) {
                continue;
            }
            for (int f = 0; f < 6; f++) {
                for (boolean extending : new boolean[] {true, false}) {
                    for (float pr : progress) {
                        Json j = new Json().beginObject().field("type", "moving_shape").field("state", States.id(st));
                        j.field("facing", f).field("extending", extending);
                        j.fieldF32("progress", pr);
                        shapeJson(j, movingShape(st, Direction.from3DDataValue(f), extending, false, pr));
                        sink.accept(j.endObject().toString());
                    }
                }
            }
        }
    }

    // ---- cases ------------------------------------------------------------------------------------

    private static void addEvent(Scenario sc, int tick, Scenario.Event e) {
        Scenario.Tick tk = sc.ticks.get(tick);
        List<Scenario.Event> events = new ArrayList<>(tk.events());
        events.add(e);
        sc.ticks.set(tick, new Scenario.Tick(tk.keys(), tk.yaw(), tk.pitch(), List.copyOf(events)));
    }

    private static Scenario base(String name) {
        Scenario sc = new Scenario(name).fill(-8, 62, -8, 8, 63, 8, s("stone"), 0);
        Ext.setup(sc).pistons = new Config();
        return sc;
    }

    private static Scenario pistonAt(Scenario sc, int x, int y, int z, boolean sticky, int facing) {
        return sc.block(x, y, z, piston(sticky, facing, false), 0);
    }

    private static void extend(Scenario sc, int tick, int x, int y, int z, int facing, boolean sticky) {
        addEvent(sc, tick, new BlockAction(x, y, z, 0, facing, blockId(sticky)));
    }

    private static void retract(Scenario sc, int tick, int x, int y, int z, int facing, boolean sticky) {
        addEvent(sc, tick, new BlockChange(x, y, z, piston(sticky, facing, false)));
        addEvent(sc, tick, new BlockAction(x, y, z, 1, facing, blockId(sticky)));
    }

    /** Blocks that are not full cubes, pushed into the player. */
    static final String[] NON_FULL = {
        "stone_slab[type=bottom]", "stone_slab[type=top]", "oak_stairs[facing=east,half=bottom,shape=outer_left]",
        "oak_stairs[facing=north,half=top,shape=straight]", "oak_fence[north=true,south=true]", "oak_fence[east=true]",
        "glass_pane[east=true,west=true]", "cobblestone_wall[north=low,south=tall,up=true]", "iron_bars[north=true]",
        "snow[layers=3]", "white_carpet", "soul_sand", "oak_trapdoor[facing=north,half=top,open=true]", "farmland[moisture=0]",
        "oak_fence_gate[facing=east,open=false]", "cobblestone_wall[up=true]", "mud", "copper_grate",
    };

    /** Blocks whose state the client recomputes from their neighbours (the shape-update cases). */
    static final String[] SHAPED = {
        "oak_fence", "glass_pane", "cobblestone_wall", "oak_fence_gate[facing=east]", "oak_stairs[facing=east]",
        "oak_stairs[facing=north]", "grass_block[snowy=false]", "snow_block", "white_carpet", "iron_bars",
        "nether_brick_fence", "cobblestone_wall[up=false,north=low,south=low]", "stone_slab[type=bottom]", "dead_tube_coral",
    };

    static List<Scenario> golden() {
        List<Scenario> l = new ArrayList<>(all());
        for (int i = 0; i < GOLDEN_FUZZ; i++) {
            l.add(fuzz(1, i, 60));
        }
        chunkCases(l);
        // Appended after the chunk cases so the older records stay where they were.
        selfColliding(l);
        neighbourShapeCases(l);
        riding(l);
        slowingBlocks(l);
        chestChorusCases(l);
        ridingLids(l);
        l.add(ridingLid("oak_boat", "lid_pushed"));
        ridingLidsOwn(l);
        l.add(lidWalls());
        lidReplaced(l);
        l.add(mushroomCase());
        return l;
    }

    /**
     * Huge mushroom blocks moved next to blocks of the same kind and of another kind (appended):
     * {@code HugeMushroomBlock.updateShape} hides the face towards the same kind only.
     */
    private static Scenario mushroomCase() {
        int brown = s("brown_mushroom_block"), red = s("red_mushroom_block"), air = s("air");
        Scenario sc = base("shape_update_mushroom");
        pistonAt(sc, -3, 64, 0, false, EAST).block(-2, 64, 0, brown, 0).block(-1, 64, 0, air, 0)
                .block(0, 64, 0, brown, 0).block(-1, 65, 0, brown, 0).block(-1, 64, 1, red, 0);
        pistonAt(sc, 2, 63, -3, true, UP).block(2, 64, -3, red, 0).block(2, 65, -3, air, 0)
                .block(2, 66, -3, red, 0).block(3, 65, -3, brown, 0);
        sc.desc("huge mushroom blocks pushed next to the same kind and another kind, one pulled back")
                .spawn(3.5, 64, 3.5, 0, 0).run(3, 0).run(30, 0);
        extend(sc, 3, -3, 64, 0, EAST, false);
        extend(sc, 4, 2, 63, -3, UP, true);
        retract(sc, 15, 2, 63, -3, UP, true);
        return sc;
    }

    /**
     * A box facing up under the player whose lid opens; while it opens the server replaces the box
     * with stone and puts it back in the same tick, or swaps it for a box of another colour
     * (appended). Either way the block entity is new and closed, so the lid stops pushing.
     */
    private static void lidReplaced(List<Scenario> l) {
        int up = s("shulker_box[facing=up]");
        int block = BuiltInRegistries.BLOCK.getId(States.byId(up).getBlock());
        for (String part : new String[] {"restored", "recoloured"}) {
            Scenario sc = base("lid_replaced_" + part)
                    .desc("a box opening under the player is replaced and " + (part.equals("restored") ? "put back" : "swapped for a red box")
                            + " by the server in one tick")
                    .spawn(0.5, 64, 0.5, 0, 0);
            sc.block(0, 63, 0, up, 0).run(3, 0).run(30, 0);
            of(sc).lids = true;
            addEvent(sc, 3, new BlockAction(0, 63, 0, 1, 1, block));
            if (part.equals("restored")) {
                addEvent(sc, 7, new BlockChange(0, 63, 0, s("stone")));
                addEvent(sc, 7, new BlockChange(0, 63, 0, up));
            } else {
                addEvent(sc, 7, new BlockChange(0, 63, 0, s("red_shulker_box[facing=up]")));
            }
            l.add(sc);
        }
    }

    /**
     * Walls directly below shulker boxes facing down whose lids open and close (appended): the
     * client's {@code ShulkerBoxBlockEntity.doNeighborUpdates} when a lid starts and stops moving
     * runs the walls' {@code updateShape} against the box's shape (a wall's post reads the face
     * above it).
     */
    private static Scenario lidWalls() {
        int down = s("shulker_box[facing=down]");
        int block = BuiltInRegistries.BLOCK.getId(States.byId(down).getBlock());
        Scenario sc = base("shape_update_lid_walls")
                .desc("walls below shulker boxes facing down while their lids open and close");
        // A straight wall (its post depends on the face above) and a lone wall (a post).
        sc.block(0, 66, 0, down, 0).block(0, 65, 0, s("cobblestone_wall[east=tall,west=tall,up=false]"), 0)
                .block(-1, 65, 0, s("cobblestone_wall[east=tall]"), 0).block(1, 65, 0, s("cobblestone_wall[west=tall]"), 0)
                .block(3, 66, 0, down, 0).block(3, 65, 0, s("cobblestone_wall"), 0)
                .spawn(3.5, 64, 4.5, 0, 0).run(3, 0).run(40, 0);
        of(sc).lids = true;
        for (int x : new int[] {0, 3}) {
            addEvent(sc, 3, new BlockAction(x, 66, 0, 1, 1, block));
            addEvent(sc, 22, new BlockAction(x, 66, 0, 1, 0, block));
        }
        return sc;
    }

    /**
     * Shulker box lids opening into the vehicle the client moves itself (appended after
     * {@link #ridingLid}): a saddled horse the player controls pushed in the open, and a boat and a
     * horse pushed against a two-block wall (the move collides: collision flags and the motion cut;
     * the horse may not step up).
     */
    private static void ridingLidsOwn(List<Scenario> l) {
        l.add(ridingLidMount("lid_pushed", false));
        l.add(ridingLidMount("lid_pushed_wall", true));
        int east = s("shulker_box[facing=east]");
        int block = BuiltInRegistries.BLOCK.getId(States.byId(east).getBlock());
        Scenario boat = base("piston_ride_oak_boat_lid_pushed_wall")
                .desc("the player rides a oak_boat; a shulker box lid opens into it and pushes it against a wall")
                .spawn(0.5, 64, 0.5, 0, 0);
        boat.block(-1, 64, 0, east, 0).fill(2, 64, -1, 2, 65, 1, s("stone"), 0).run(30, 0);
        of(boat).lids = true;
        Ext.setup(boat).entities = new ArrayList<>(List.of(new Ext.Spawn(100, "oak_boat", 0.5, 64, 0.5, 0.0F)));
        addEvent(boat, 0, new Ext.Ride(100, new int[] {Harness.PLAYER_ENTITY_ID}));
        addEvent(boat, 4, new BlockAction(-1, 64, 0, 1, 1, block));
        addEvent(boat, 20, new BlockAction(-1, 64, 0, 1, 0, block));
        l.add(boat);
    }

    /** {@link #ridingLid} with a saddled horse the player controls. */
    private static Scenario ridingLidMount(String part, boolean wall) {
        int east = s("shulker_box[facing=east]");
        int block = BuiltInRegistries.BLOCK.getId(States.byId(east).getBlock());
        Scenario sc = base("piston_ride_horse_" + part)
                .desc("the player rides a saddled horse it controls; a shulker box lid opens into it"
                        + (wall ? " and pushes it against a wall" : ""))
                .spawn(0.5, 64, 0.5, 0, 0);
        sc.block(-1, 64, 0, east, 0);
        if (wall) {
            sc.fill(2, 64, -1, 2, 65, 1, s("stone"), 0);
        }
        sc.run(30, 0);
        of(sc).lids = true;
        Mounts.mount(sc, "horse", 0.5, 64, 0.5, 0.0F, true);
        addEvent(sc, 4, new BlockAction(-1, 64, 0, 1, 1, block));
        addEvent(sc, 20, new BlockAction(-1, 64, 0, 1, 0, block));
        return sc;
    }

    /**
     * Shulker box lids around the riding player (appended; named {@code piston_ride_*} so the
     * physics replay leaves them to the engine's): a box beside the vehicle opens towards it (the
     * lid pushes the vehicle), and one opens next to it without reaching it. The pushed boat
     * (the vehicle the client moves itself) is appended last, after these, then
     * {@link #ridingLidsOwn}.
     */
    private static void ridingLids(List<Scenario> l) {
        for (String kind : new String[] {"oak_boat", "minecart", "pig"}) {
            for (String part : new String[] {"lid_near", "lid_pushed"}) {
                if (kind.equals("oak_boat") && part.equals("lid_pushed")) {
                    continue;
                }
                l.add(ridingLid(kind, part));
            }
        }
    }

    private static Scenario ridingLid(String kind, String part) {
        int east = s("shulker_box[facing=east]"), up = s("shulker_box[facing=up]");
        int block = BuiltInRegistries.BLOCK.getId(States.byId(east).getBlock());
        boolean pushed = part.equals("lid_pushed");
        Scenario sc = base("piston_ride_" + kind + "_" + part)
                .desc("the player rides a " + kind + "; a shulker box lid opens " + (pushed ? "into it" : "beside it"))
                .spawn(0.5, 64, 0.5, 0, 0);
        int[] at = pushed ? new int[] {-1, 64, 0} : new int[] {-2, 64, 2};
        sc.block(at[0], at[1], at[2], pushed ? east : up, 0).run(30, 0);
        of(sc).lids = true;
        Ext.setup(sc).entities = new ArrayList<>(List.of(new Ext.Spawn(100, kind, 0.5, 64, 0.5, 0.0F)));
        addEvent(sc, 0, new Ext.Ride(100, new int[] {Harness.PLAYER_ENTITY_ID}));
        addEvent(sc, 4, new BlockAction(at[0], at[1], at[2], 1, 1, block));
        addEvent(sc, 20, new BlockAction(at[0], at[1], at[2], 1, 0, block));
        return sc;
    }

    /**
     * Shape updates of chests and chorus plants next to moving blocks (appended cases): pistons
     * change the cells beside a double chest and a single chest (a chest only pairs with a chest
     * half, so the halves stay as they are), push end stone under a chorus plant held by its
     * neighbour (it connects down) and pull it away again, and push a block into a chorus plant
     * (destroyed: its neighbour loses the connection, or only schedules a tick when it can no
     * longer stay).
     */
    private static void chestChorusCases(List<Scenario> l) {
        int stone = s("stone"), endStone = s("end_stone"), air = s("air");
        Scenario chests = base("shape_update_chest_neighbours");
        chests.block(0, 64, -4, s("chest[facing=north,type=left]"), 0).block(1, 64, -4, s("chest[facing=north,type=right]"), 0)
                .block(3, 64, -4, s("chest[facing=north,type=single]"), 0).block(5, 64, -4, s("trapped_chest[facing=east,type=single]"), 0);
        pistonAt(chests, -3, 64, -4, true, EAST).block(-2, 64, -4, stone, 0).block(-1, 64, -4, air, 0);
        pistonAt(chests, 2, 63, -4, true, UP).block(2, 64, -4, stone, 0).block(2, 65, -4, air, 0);
        pistonAt(chests, 4, 63, -4, true, UP).block(4, 64, -4, stone, 0).block(4, 65, -4, air, 0);
        pistonAt(chests, 5, 64, -7, true, SOUTH).block(5, 64, -6, stone, 0).block(5, 64, -5, air, 0);
        chests.desc("pistons change the cells beside a double chest, a single chest and a single trapped chest")
                .spawn(3.5, 64, 3.5, 0, 0).run(3, 0).run(30, 0);
        extend(chests, 3, -3, 64, -4, EAST, true);
        extend(chests, 4, 2, 63, -4, UP, true);
        extend(chests, 5, 4, 63, -4, UP, true);
        extend(chests, 6, 5, 64, -7, SOUTH, true);
        retract(chests, 15, -3, 64, -4, EAST, true);
        retract(chests, 16, 2, 63, -4, UP, true);
        retract(chests, 17, 4, 63, -4, UP, true);
        retract(chests, 18, 5, 64, -7, SOUTH, true);
        l.add(chests);
        Scenario chorus = base("shape_update_chorus");
        // A held by B on end stone; end stone pushed under A and pulled back.
        chorus.block(0, 65, 2, s("chorus_plant[east=true]"), 0).block(1, 65, 2, s("chorus_plant[west=true,down=true]"), 0)
                .block(1, 64, 2, endStone, 0).block(0, 64, 2, air, 0);
        pistonAt(chorus, -2, 64, 2, true, EAST).block(-1, 64, 2, endStone, 0);
        // C on end stone with D beside it (held by C); a block pushed into C destroys it.
        chorus.block(4, 65, -2, s("chorus_plant[down=true,east=true]"), 0).block(5, 65, -2, s("chorus_plant[west=true]"), 0)
                .block(4, 64, -2, endStone, 0).block(5, 64, -2, air, 0);
        pistonAt(chorus, 2, 65, -2, false, EAST).block(3, 65, -2, stone, 0);
        // E standing on end stone that a piston pushes away (E can no longer stay).
        chorus.block(-4, 65, -2, s("chorus_plant[down=true]"), 0).block(-4, 64, -2, endStone, 0).block(-5, 64, -2, air, 0);
        pistonAt(chorus, -3, 64, -2, false, WEST);
        chorus.desc("chorus plants next to moving blocks: end stone pushed under and pulled away, a plant destroyed by a push")
                .spawn(3.5, 64, 3.5, 0, 0).run(3, 0).run(30, 0);
        extend(chorus, 3, -2, 64, 2, EAST, true);
        extend(chorus, 4, 2, 65, -2, EAST, false);
        retract(chorus, 15, -2, 64, 2, EAST, true);
        extend(chorus, 16, -3, 64, -2, WEST, false);
        l.add(chorus);
        // A double extender: a piston pushes a retracted piston and the stone in front of it
        // (a moving piston that is not a source), the pushed piston extends, both retract, next
        // to the player walking along.
        Scenario dbl = base("double_extender");
        pistonAt(dbl, -4, 64, 1, true, EAST);
        pistonAt(dbl, -3, 64, 1, true, EAST).block(-2, 64, 1, stone, 0).block(-1, 64, 1, air, 0).block(0, 64, 1, air, 0);
        dbl.desc("a sticky piston pushes a sticky piston and its stone; the pushed piston extends; both pull back")
                .spawn(-3.5, 64, 2.3, -90, 0).run(3, 0).run(30, FORWARD);
        extend(dbl, 3, -4, 64, 1, EAST, true);
        extend(dbl, 7, -2, 64, 1, EAST, true);
        retract(dbl, 13, -2, 64, 1, EAST, true);
        retract(dbl, 18, -4, 64, 1, EAST, true);
        l.add(dbl);
    }

    /**
     * Other entities pushed by pistons into cobwebs and sweet berry bushes, and an unridden boat
     * standing in a cobweb (appended cases): on 26.x a piston move clears the stuck multiplier
     * without being scaled by it, and the boat's own tick applies its block effects
     * ({@code AbstractBoat.tick}: {@code applyEffectsFromBlocks}).
     */
    private static void slowingBlocks(List<Scenario> l) {
        int stone = s("stone");
        for (String slow : new String[] {"cobweb", "sweet_berry_bush[age=3]"}) {
            String what = slow.equals("cobweb") ? "web" : "berry";
            int id = s(slow);
            for (String mob : new String[] {"zombie", "cow", "oak_boat"}) {
                Scenario up = pistonAt(base("piston_" + what + "_up_" + mob), 0, 63, 0, false, UP).block(0, 65, 0, id, 0)
                        .block(0, 66, 0, id, 0).desc("a " + mob + " on a piston is pushed up into " + what + " blocks")
                        .spawn(3.5, 64, 3.5, 0, 0).run(30, 0);
                Ext.setup(up).entities = new ArrayList<>(List.of(new Ext.Spawn(300, mob, 0.5, 64, 0.5, 0.0F)));
                extend(up, 3, 0, 63, 0, UP, false);
                retract(up, 15, 0, 63, 0, UP, false);
                extend(up, 20, 0, 63, 0, UP, false);
                l.add(up);
                Scenario side = pistonAt(base("piston_" + what + "_side_" + mob), -1, 64, 0, false, EAST).block(0, 64, 0, stone, 0)
                        .block(2, 64, 0, id, 0).block(2, 65, 0, id, 0).block(3, 64, 0, id, 0)
                        .desc("a block pushed east shoves a " + mob + " into " + what + " blocks").spawn(3.5, 64, 3.5, 0, 0).run(30, 0);
                Ext.setup(side).entities = new ArrayList<>(List.of(new Ext.Spawn(300, mob, 1.5, 64, 0.5, 0.0F)));
                extend(side, 3, -1, 64, 0, EAST, false);
                retract(side, 15, -1, 64, 0, EAST, false);
                l.add(side);
            }
        }
        Scenario parked = pistonAt(base("piston_web_parked_oak_boat"), -1, 64, 0, false, EAST).block(0, 64, 0, s("cobweb"), 0)
                .block(1, 64, 0, s("cobweb"), 0).desc("an unridden boat standing in cobwebs, pushed east by a piston head")
                .spawn(3.5, 64, 3.5, 0, 0).run(20, 0);
        Ext.setup(parked).entities = new ArrayList<>(List.of(new Ext.Spawn(300, "oak_boat", 0.5, 64, 0.5, 0.0F)));
        extend(parked, 3, -1, 64, 0, EAST, false);
        l.add(parked);
    }

    /**
     * Slime and honey structures whose sticky branches run forward into blocks the push already
     * holds (the resolver moves the branch in front of them: {@code reorderListAtCollision}),
     * pushed and pulled by a sticky piston facing east, up and north, next to the player.
     */
    private static void selfColliding(List<Scenario> l) {
        int[][][] rows = {
                {{EAST}, {-6, 64, -3}, {1, 0, 0}, {0, 1, 0}, {0, 0, 1}},
                {{UP}, {-3, 63, -4}, {0, 1, 0}, {1, 0, 0}, {0, 0, 1}},
                {{NORTH}, {3, 64, 4}, {0, 0, -1}, {0, 1, 0}, {1, 0, 0}}};
        String[] names = {"east", "up", "north"};
        int b = s("stone");
        for (String glue : new String[] {"slime_block", "honey_block"}) {
            int g = s(glue);
            int[][] push = {{1, 0, 0, g}, {1, 1, 0, b}, {2, 1, 0, g}, {1, 0, 1, g}, {1, 1, 1, b}, {2, 1, 1, b}};
            int[][] pull = {{2, 0, 0, g}, {2, 1, 0, g}, {2, 0, 1, g}, {3, 0, 1, g}, {2, 1, 1, b}, {3, 1, 1, g}};
            String tag = glue.equals("honey_block") ? "honey_" : "";
            for (int r = 0; r < rows.length; r++) {
                int f = rows[r][0][0];
                int[] base = rows[r][1], fw = rows[r][2], u = rows[r][3], v = rows[r][4];
                for (boolean pulled : new boolean[] {false, true}) {
                    Scenario sc = base("self_colliding_" + tag + (pulled ? "pull_" : "push_") + names[r])
                            .desc("a " + glue + " structure whose sticky branch runs into blocks already moved, "
                                    + (pulled ? "pulled, pushed and pulled again" : "pushed, pulled and pushed again"))
                            .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(40, 0);
                    sc.block(base[0], base[1], base[2], piston(true, f, pulled), 0);
                    if (pulled) {
                        sc.block(base[0] + fw[0], base[1] + fw[1], base[2] + fw[2],
                                s("piston_head[facing=" + FACING[f] + ",type=sticky]"), 0);
                    }
                    for (int[] c : pulled ? pull : push) {
                        sc.block(base[0] + fw[0] * c[0] + u[0] * c[1] + v[0] * c[2], base[1] + fw[1] * c[0] + u[1] * c[1] + v[1] * c[2],
                                base[2] + fw[2] * c[0] + u[2] * c[1] + v[2] * c[2], c[3], 0);
                    }
                    if (pulled) {
                        retract(sc, 3, base[0], base[1], base[2], f, true);
                        extend(sc, 15, base[0], base[1], base[2], f, true);
                        retract(sc, 27, base[0], base[1], base[2], f, true);
                    } else {
                        extend(sc, 3, base[0], base[1], base[2], f, true);
                        retract(sc, 15, base[0], base[1], base[2], f, true);
                        extend(sc, 27, base[0], base[1], base[2], f, true);
                    }
                    l.add(sc);
                }
            }
        }
    }

    /**
     * Neighbour shape updates of more block kinds: stairs that turn into inner and outer corners
     * when a pushed stairs block arrives beside them (and straight again when it is pulled away),
     * a dead coral wall fan and a dead coral whose support a piston moves away.
     */
    private static void neighbourShapeCases(List<Scenario> l) {
        for (boolean top : new boolean[] {false, true}) {
            String half = top ? ",half=top" : "";
            int moved = s("oak_stairs[facing=east" + half + "]"), fixed = s("oak_stairs[facing=south" + half + "]");
            Scenario sc = base("shape_update_stair_corners" + (top ? "_top" : ""));
            pistonAt(sc, -3, 64, 0, true, EAST).block(-2, 64, 0, moved, 0)
                    .block(-1, 64, -1, fixed, 0).block(-1, 64, 1, fixed, 0).block(0, 64, -1, fixed, 0)
                    .block(0, 64, 1, s("oak_stairs[facing=west" + half + "]"), 0)
                    .block(-1, 64, 0, s("air"), 0).block(0, 64, 0, s("air"), 0)
                    .desc("a stairs block pushed between stairs facing south (outer and inner corners) and pulled back")
                    .spawn(3.5, 64, 3.5, 0, 0).run(3, 0).run(30, 0);
            extend(sc, 3, -3, 64, 0, EAST, true);
            retract(sc, 14, -3, 64, 0, EAST, true);
            extend(sc, 22, -3, 64, 0, EAST, true);
            l.add(sc);
        }
        Scenario coral = base("shape_update_coral_supports");
        pistonAt(coral, 1, 63, -4, true, UP).block(1, 64, -4, s("stone"), 0)
                .block(2, 64, -4, s("dead_tube_coral_wall_fan[facing=east,waterlogged=false]"), 0);
        pistonAt(coral, 3, 64, -6, true, EAST).block(4, 64, -6, s("stone"), 0)
                .block(4, 65, -6, s("dead_tube_coral[waterlogged=false]"), 0).block(5, 64, -6, s("air"), 0);
        // Slabs pushed under dead corals: a top slab's face holds one, a bottom slab's does not.
        pistonAt(coral, -2, 64, -6, false, EAST).block(-1, 64, -6, s("stone_slab[type=top]"), 0).block(0, 64, -6, s("air"), 0)
                .block(0, 65, -6, s("dead_tube_coral[waterlogged=false]"), 0);
        pistonAt(coral, -2, 64, -8, false, EAST).block(-1, 64, -8, s("stone_slab[type=bottom]"), 0).block(0, 64, -8, s("air"), 0)
                .block(0, 65, -8, s("dead_tube_coral[waterlogged=false]"), 0);
        coral.desc("supports of a dead coral wall fan and a dead coral moved away by pistons")
                .spawn(3.5, 64, 3.5, 0, 0).run(3, 0).run(30, 0);
        extend(coral, 3, 1, 63, -4, UP, true);
        extend(coral, 4, 3, 64, -6, EAST, true);
        extend(coral, 5, -2, 64, -6, EAST, false);
        extend(coral, 6, -2, 64, -8, EAST, false);
        retract(coral, 15, 1, 63, -4, UP, true);
        retract(coral, 16, 3, 64, -6, EAST, true);
        l.add(coral);
    }

    /**
     * The local player rides a boat, a minecart or a pig (boarded in the first tick) while pistons
     * work around it: a zombie pushed by a moved block beside the vehicle and blocks moved next to
     * it, a block pushed at the rider's head height, the vehicle pushed by a head and by a moved
     * block.
     */
    private static void riding(List<Scenario> l) {
        for (String kind : new String[] {"oak_boat", "minecart", "pig"}) {
            for (String part : new String[] {"near", "head", "pushed", "moved_block"}) {
                Scenario sc = base("piston_ride_" + kind + "_" + part)
                        .desc("the player rides a " + kind + " while pistons work: " + part.replace('_', ' '))
                        .spawn(0.5, 64, 0.5, 0, 0);
                List<Ext.Spawn> list = new ArrayList<>();
                list.add(new Ext.Spawn(100, kind, 0.5, 64, 0.5, 0.0F));
                switch (part) {
                    case "near" -> {
                        pistonAt(sc, -2, 64, 3, false, EAST).block(-1, 64, 3, s("stone"), 0);
                        pistonAt(sc, 3, 63, -2, true, UP).block(3, 64, -2, s("stone"), 0);
                        pistonAt(sc, -3, 64, -2, true, EAST).block(-2, 64, -2, s("oak_planks"), 0);
                        list.add(new Ext.Spawn(101, "zombie", 0.5, 64, 3.5, 0.0F));
                        sc.run(40, 0);
                        extend(sc, 3, -2, 64, 3, EAST, false);
                        extend(sc, 5, 3, 63, -2, UP, true);
                        extend(sc, 6, -3, 64, -2, EAST, true);
                        retract(sc, 15, -2, 64, 3, EAST, false);
                        retract(sc, 17, 3, 63, -2, UP, true);
                        retract(sc, 19, -3, 64, -2, EAST, true);
                        extend(sc, 25, 3, 63, -2, UP, true);
                    }
                    case "head" -> {
                        pistonAt(sc, -2, 65, 0, false, EAST).block(-1, 65, 0, s("stone"), 0).run(20, 0);
                        extend(sc, 3, -2, 65, 0, EAST, false);
                        retract(sc, 10, -2, 65, 0, EAST, false);
                    }
                    case "pushed" -> {
                        pistonAt(sc, -1, 64, 0, false, EAST).run(14, 0);
                        extend(sc, 4, -1, 64, 0, EAST, false);
                    }
                    default -> {
                        pistonAt(sc, -2, 64, 0, false, EAST).block(-1, 64, 0, s("stone"), 0).run(14, 0);
                        extend(sc, 4, -2, 64, 0, EAST, false);
                    }
                }
                Ext.setup(sc).entities = list;
                addEvent(sc, 0, new Ext.Ride(100, new int[] {Harness.PLAYER_ENTITY_ID}));
                l.add(sc);
            }
        }
    }

    /** A moving piston at a cell of the case's chunk data (moving-piston block + block entity). */
    private static void chunkMoving(Scenario sc, int x, int y, int z, String pushed, int facing, float progress, boolean extending,
            boolean source, boolean sticky) {
        sc.block(x, y, z, s("moving_piston[facing=" + FACING[facing] + ",type=" + (sticky ? "sticky" : "normal") + "]"), 0);
        of(sc).chunkMoving.add(new ChunkMoving(x, y, z, s(pushed), facing, progress, extending, source));
    }

    /**
     * Moving pistons that arrive in chunk data (the player joins or loads a column while a piston
     * moves): the player stands on, walks through, sneaks next to and stands beside them. Added after
     * the golden fuzz cases (the older cases keep their place in the file).
     */
    static void chunkCases(List<Scenario> l) {
        int stone = s("stone");
        Scenario under = base("chunk_moving_under_player")
                .desc("a stone moving up into the floor cell under the player arrives in chunk data (progress 0.5)")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(25, 0);
        chunkMoving(under, 0, 63, 0, "stone", UP, 0.5F, true, false, false);
        l.add(under);

        Scenario walk = base("chunk_moving_walk_through").fill(-1, 64, 6, 1, 66, 6, stone, 0)
                .desc("the player walks south through moving blocks of chunk data; the server's block update ends one")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(35, FORWARD, 0, 0);
        chunkMoving(walk, 0, 64, 2, "stone", NORTH, 0.0F, true, false, false);
        chunkMoving(walk, 0, 65, 2, "oak_planks", NORTH, 1.0F, false, false, false);
        chunkMoving(walk, 0, 64, 4, "slime_block", SOUTH, 0.5F, true, false, false);
        addEvent(walk, 30, new BlockChange(0, 64, 2, stone));
        l.add(walk);

        for (boolean sticky : new boolean[] {false, true}) {
            Scenario head = base("chunk_moving_head" + (sticky ? "_sticky" : ""))
                    .block(2, 64, 0, piston(sticky, WEST, true), 0)
                    .desc("a piston head extending west toward the player arrives in chunk data; the player walks into it")
                    .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(25, FORWARD, -90, 0);
            chunkMoving(head, 1, 64, 0, "piston_head[facing=west,short=false,type=" + (sticky ? "sticky" : "normal") + "]", WEST, 0.5F,
                    true, true, sticky);
            l.add(head);
        }

        for (float progress : new float[] {0.0F, 0.5F}) {
            Scenario base = base("chunk_moving_retracting_base_" + (int) (progress * 10))
                    .desc("a retracting piston base (its head pushes) arrives in chunk data north of the player; the player walks into it")
                    .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(25, FORWARD, 180, 0);
            chunkMoving(base, 0, 64, -2, "piston[facing=south,extended=false]", SOUTH, progress, false, true, false);
            l.add(base);
        }

        Scenario sneak = base("chunk_moving_sneak_edge")
                .desc("the player sneaks east toward a floor cell that holds a moving block of chunk data")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(25, FORWARD | SNEAK, -90, 0).run(10, JUMP);
        chunkMoving(sneak, 1, 63, 0, "stone", EAST, 0.5F, true, false, false);
        l.add(sneak);
    }

    static List<Scenario> all() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        int stone = s("stone"), planks = s("oak_planks"), glass = s("glass"), slime = s("slime_block"), honey = s("honey_block");
        int air = s("air");

        // Up, under the player.
        String[] names = {"idle", "jump", "sneak", "walk", "sprint_jump"};
        int[] keys = {0, JUMP, SNEAK, FORWARD, FORWARD | SPRINT | JUMP};
        for (int k = 0; k < names.length; k++) {
            Scenario sc = pistonAt(base("piston_up_under_player_" + names[k]), 0, 63, 0, false, UP)
                    .desc("a piston under the player's feet extends up and retracts (" + names[k] + ")")
                    .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(40, keys[k], k == 3 ? 180 : 0, 0);
            extend(sc, 4, 0, 63, 0, UP, false);
            retract(sc, 20, 0, 63, 0, UP, false);
            extend(sc, 30, 0, 63, 0, UP, false);
            l.add(sc);
        }
        // Horizontal: a block pushed into the player, each direction.
        int[][] hor = {{NORTH, 0, 2}, {SOUTH, 0, -2}, {WEST, 2, 0}, {EAST, -2, 0}};
        String[] hn = {"north", "south", "west", "east"};
        for (int k = 0; k < 4; k++) {
            int f = hor[k][0], px = hor[k][1], pz = hor[k][2];
            int[] o = OFFSET[f];
            for (boolean sticky : new boolean[] {false, true}) {
                Scenario sc = pistonAt(base("piston_push_block_" + hn[k] + (sticky ? "_sticky" : "")), px, 64, pz, sticky, f)
                        .block(px + o[0], 64, pz + o[2], stone, 0)
                        .desc("a piston pushes a stone into the player standing in front of it, " + hn[k] + (sticky ? ", sticky: pulls it back" : ""))
                        .spawn(0.5, 64, 0.5, 30, 0).run(3, 0).run(30, 0);
                extend(sc, 3, px, 64, pz, f, sticky);
                retract(sc, 15, px, 64, pz, f, sticky);
                l.add(sc);
            }
        }
        Scenario head = pistonAt(base("piston_head_west_close"), 2, 64, 0, false, WEST)
                .desc("the head of a west piston reaches a player standing 0.3 into its head cell")
                .spawn(1.3, 64, 0.5, 90, 0).run(3, 0).run(25, 0);
        extend(head, 3, 2, 64, 0, WEST, false);
        retract(head, 14, 2, 64, 0, WEST, false);
        l.add(head);
        Scenario beside = pistonAt(pistonAt(base("piston_beside_player"), 2, 64, 1, false, WEST), -1, 63, 1, false, UP)
                .desc("pistons next to the player (not in the swept cells): no push")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(25, 0);
        extend(beside, 3, 2, 64, 1, WEST, false);
        extend(beside, 5, -1, 63, 1, UP, false);
        retract(beside, 15, 2, 64, 1, WEST, false);
        l.add(beside);
        Scenario wall = pistonAt(base("piston_squeeze_wall"), -2, 64, 0, false, EAST).block(-1, 64, 0, stone, 0)
                .fill(1, 64, -1, 1, 66, 1, stone, 0)
                .desc("a pushed stone squeezes the player against a wall; the stone lands where the player stands")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(30, FORWARD, -90, 0);
        extend(wall, 3, -2, 64, 0, EAST, false);
        l.add(wall);
        Scenario down = pistonAt(base("piston_down_into_head"), 0, 66, 0, false, DOWN)
                .desc("a piston above the player extends down into the player's head")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(25, 0);
        extend(down, 3, 0, 66, 0, DOWN, false);
        retract(down, 14, 0, 66, 0, DOWN, false);
        l.add(down);
        Scenario downJump = pistonAt(base("piston_down_jumping"), 0, 67, 0, false, DOWN)
                .desc("a piston two blocks above extends down while the player jumps into the head cell")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(40, JUMP);
        for (int t = 4; t < 37; t += 6) {
            extend(downJump, t, 0, 67, 0, DOWN, false);
            retract(downJump, t + 3, 0, 67, 0, DOWN, false);
        }
        l.add(downJump);
        Scenario slimeUp = pistonAt(base("slime_launch_up"), 0, 62, 0, false, UP).block(0, 63, 0, slime, 0)
                .desc("a piston pushes the slime block the player stands on: velocity y = 1")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(60, 0);
        extend(slimeUp, 3, 0, 62, 0, UP, false);
        l.add(slimeUp);
        Scenario slimeEast = pistonAt(base("slime_launch_east"), -2, 64, 0, false, EAST).block(-1, 64, 0, slime, 0)
                .desc("a slime block pushed east into the player: velocity x = 1")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(40, 0);
        extend(slimeEast, 3, -2, 64, 0, EAST, false);
        l.add(slimeEast);
        Scenario chain = pistonAt(base("slime_chain_sticky"), 0, 61, 0, true, UP).block(0, 60, 0, stone, 0)
                .fill(0, 62, 0, 0, 63, 0, slime, 0).block(-1, 63, 0, planks, 0).block(0, 63, 1, glass, 0)
                .desc("a sticky piston moves two slime blocks with the ground blocks they drag; it retracts and pulls them back")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(50, 0);
        extend(chain, 3, 0, 61, 0, UP, true);
        retract(chain, 25, 0, 61, 0, UP, true);
        l.add(chain);
        Scenario fast = pistonAt(pistonAt(base("retract_during_extend"), 0, 63, 0, true, UP), -2, 64, 0, false, EAST).block(-1, 64, 0, stone, 0)
                .desc("retract events one tick after the extend: the moving head is finished, the sticky one pulls")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(30, 0);
        extend(fast, 3, 0, 63, 0, UP, true);
        retract(fast, 4, 0, 63, 0, UP, true);
        extend(fast, 10, -2, 64, 0, EAST, false);
        retract(fast, 11, -2, 64, 0, EAST, false);
        l.add(fast);
        Scenario pull = base("sticky_pull_under_feet").fill(-1, 62, -1, 1, 62, 1, air, 0).block(1, 63, 0, air, 0)
                .block(-2, 63, 0, piston(true, EAST, true), 0).block(-1, 63, 0, s("piston_head[facing=east,type=sticky]"), 0)
                .block(0, 63, 0, stone, 0)
                .desc("an extended sticky piston pulls the block the player stands on away; the player falls")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(40, 0);
        retract(pull, 3, -2, 63, 0, EAST, true);
        l.add(pull);
        Scenario over = pistonAt(pistonAt(base("server_overwrites_moving"), 0, 63, 0, false, UP), -2, 64, 0, false, EAST)
                .block(-1, 64, 0, stone, 0)
                .desc("block updates arrive over moving blocks: a different block ends the move, the same state is a no-op")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(30, 0);
        extend(over, 3, 0, 63, 0, UP, false);
        addEvent(over, 4, new BlockChange(0, 64, 0, s("piston_head[facing=up]")));
        extend(over, 12, -2, 64, 0, EAST, false);
        addEvent(over, 13, new BlockChange(0, 64, 0, s("moving_piston[facing=east]")));
        addEvent(over, 13, new BlockChange(-2, 64, 0, piston(false, EAST, true)));
        addEvent(over, 15, new BlockChange(0, 64, 0, stone));
        l.add(over);
        Scenario walkIn = pistonAt(base("walk_into_extending"), 0, 64, 3, false, NORTH)
                .desc("the player walks south into a head that extends north towards it")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(30, FORWARD);
        extend(walkIn, 6, 0, 64, 3, NORTH, false);
        retract(walkIn, 18, 0, 64, 3, NORTH, false);
        l.add(walkIn);
        Scenario grass = pistonAt(base("breakable_in_front"), -2, 64, 0, false, EAST).block(-1, 64, 0, s("short_grass"), 0)
                .desc("short grass in front of the piston is destroyed by the push; the head reaches the next cell")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(20, 0);
        extend(grass, 3, -2, 64, 0, EAST, false);
        l.add(grass);
        Scenario obs = pistonAt(pistonAt(base("immovable_obsidian"), -2, 64, 0, false, EAST), 0, 63, -3, false, UP).block(-1, 64, 0, s("obsidian"), 0)
                .fill(0, 64, -3, 0, 76, -3, stone, 0).block(2, 64, 2, s("reinforced_deepslate"), 0)
                .block(2, 64, 3, piston(false, NORTH, false), 0)
                .desc("obsidian, reinforced deepslate and a 13-block column cannot be pushed: nothing moves")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(15, 0);
        extend(obs, 3, -2, 64, 0, EAST, false);
        extend(obs, 5, 0, 63, -3, UP, false);
        extend(obs, 6, 2, 64, 3, NORTH, false);
        l.add(obs);
        Scenario limit = pistonAt(pistonAt(base("push_limit_12"), 0, 63, 0, false, UP), 1, 63, 0, false, UP).fill(1, 64, 0, 1, 75, 0, stone, 0)
                .desc("a piston next to the player lifts a 12-block column (the limit) while another lifts the player")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(20, 0);
        extend(limit, 3, 0, 63, 0, UP, false);
        extend(limit, 3, 1, 63, 0, UP, false);
        l.add(limit);
        Scenario spec = pistonAt(base("piston_spectator"), 0, 63, 0, false, UP)
                .desc("a spectator is not pushed").mode(Scenario.GameMode.SPECTATOR).flying(true)
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(15, 0);
        extend(spec, 3, 0, 63, 0, UP, false);
        l.add(spec);
        Scenario web = pistonAt(base("piston_in_web"), -2, 64, 0, false, EAST).block(-1, 64, 0, stone, 0).block(0, 65, 0, s("cobweb"), 0)
                .desc("a player in a cobweb is pushed (the piston move is not scaled; it clears the stuck multiplier)")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(20, 0);
        extend(web, 5, -2, 64, 0, EAST, false);
        l.add(web);
        Scenario webPush = pistonAt(base("piston_pushes_into_web"), -2, 64, 0, false, EAST).block(-1, 64, 0, stone, 0).block(1, 64, 0, s("cobweb"), 0)
                .desc("a push moves the player into a cobweb (the piston move applies the block effects at once)")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(20, FORWARD, -90, 0);
        extend(webPush, 4, -2, 64, 0, EAST, false);
        l.add(webPush);
        Scenario two = pistonAt(pistonAt(base("two_pistons_one_tick"), 0, 63, 0, false, UP), -2, 64, 0, false, EAST).block(-1, 64, 0, stone, 0)
                .desc("two pistons push the player in the same tick (block entities tick in creation order)")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(25, LEFT | BACK);
        extend(two, 3, -2, 64, 0, EAST, false);
        extend(two, 3, 0, 63, 0, UP, false);
        l.add(two);
        Scenario ride = pistonAt(base("ride_head_up_down"), 0, 63, 0, false, UP)
                .desc("stand on the head while it retracts and extends repeatedly, walking and jumping")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(20, FORWARD, 45, 0).run(20, JUMP | RIGHT).run(20, BACK);
        for (int t = 3; t < 55; t += 7) {
            extend(ride, t, 0, 63, 0, UP, false);
            retract(ride, t + 4, 0, 63, 0, UP, false);
        }
        l.add(ride);
        Scenario honeyDrag = pistonAt(base("honey_drag_east").fill(-4, 62, -2, 4, 63, 2, air, 0), -2, 63, 0, false, EAST)
                .block(-1, 63, 0, honey, 0).block(0, 63, 0, honey, 0).block(1, 63, 0, air, 0).block(2, 63, 0, air, 0)
                .desc("the player stands on honey a piston pushes east; it is dragged along")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(30, 0);
        extend(honeyDrag, 3, -2, 63, 0, EAST, false);
        l.add(honeyDrag);
        Scenario honeySticky = pistonAt(base("honey_sticky_north").fill(-2, 62, -4, 2, 63, 4, air, 0), 0, 63, 2, true, NORTH)
                .block(0, 63, 1, honey, 0).block(0, 63, 0, honey, 0).block(1, 63, 0, slime, 0).block(0, 63, -1, air, 0).block(0, 63, -2, air, 0)
                .desc("a sticky piston moves honey under the player north and pulls it back; slime next to honey stays")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(40, SNEAK);
        extend(honeySticky, 3, 0, 63, 2, NORTH, true);
        retract(honeySticky, 20, 0, 63, 2, NORTH, true);
        l.add(honeySticky);
        Scenario honeyUp = pistonAt(base("honey_up_under_player"), 0, 62, 0, false, UP).block(0, 63, 0, honey, 0)
                .desc("a honey block pushed up under the player (no slime launch)")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(25, 0);
        extend(honeyUp, 3, 0, 62, 0, UP, false);
        l.add(honeyUp);
        Scenario fastNoPull = pistonAt(base("fast_retract_type2"), 0, 63, 0, true, UP).block(0, 64, 0, air, 0)
                .desc("the server's fast retract (event type 2): the sticky piston drops what it was pushing")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(25, 0);
        extend(fastNoPull, 3, 0, 63, 0, UP, true);
        addEvent(fastNoPull, 4, new BlockChange(0, 63, 0, piston(true, UP, false)));
        addEvent(fastNoPull, 4, new BlockAction(0, 63, 0, 2, UP, blockId(true)));
        l.add(fastNoPull);
        // Set-time packets during a push: a repeated time keeps the 0.51 budget of the last push.
        String[] tn = {"repeat", "back", "ahead"};
        long[] t6 = {4, 2, 9};
        for (int k = 0; k < 3; k++) {
            Scenario tm = pistonAt(pistonAt(base("piston_time_packet_" + tn[k]), 0, 63, 0, false, UP), -2, 64, 0, false, EAST)
                    .block(-1, 64, 0, stone, 0)
                    .desc("a set-time packet lands between the ticks of a push (" + tn[k] + ")")
                    .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(20, 0);
            extend(tm, 4, 0, 63, 0, UP, false);
            extend(tm, 4, -2, 64, 0, EAST, false);
            addEvent(tm, 5, new WorldTime(t6[k]));
            addEvent(tm, 6, new WorldTime(t6[k]));
            l.add(tm);
        }
        // Blocks that are not full cubes pushed into the player (east, beside; up, under the player).
        for (int k = 0; k < NON_FULL.length; k++) {
            Scenario side = pistonAt(base("push_non_full_side_" + k), -2, 64, 0, false, EAST).block(-1, 64, 0, s(NON_FULL[k]), 0)
                    .desc("a piston pushes " + NON_FULL[k] + " east into the player")
                    .spawn(0.5, 64, 1.0, 90, 0).run(3, 0).run(20, 0);
            extend(side, 3, -2, 64, 0, EAST, false);
            l.add(side);
            Scenario up = pistonAt(base("push_non_full_up_" + k), 0, 62, 0, false, UP).block(0, 63, 0, s(NON_FULL[k]), 0)
                    .desc("a piston below pushes " + NON_FULL[k] + " up under the player")
                    .spawn(0.1, 64, 0.5, 0, 0).run(3, 0).run(20, FORWARD);
            extend(up, 3, 0, 62, 0, UP, false);
            l.add(up);
        }
        shapeUpdateCases(l);
        // Other entities next to the moving blocks: the pistons move their client copies too.
        String[] mobs = {"zombie", "oak_boat", "shulker", "armor_stand", "minecart", "cow"};
        for (int k = 0; k < mobs.length; k++) {
            Scenario sc = pistonAt(pistonAt(base("piston_moves_" + mobs[k]), -2, 64, 0, false, EAST), 2, 63, 1, false, UP)
                    .block(-1, 64, 0, stone, 0)
                    .desc("pistons push a " + mobs[k] + " next to the player and the player into it")
                    .spawn(0.5, 64, 0.3, 0, 0).run(3, 0).run(30, 0);
            boolean shulker = mobs[k].equals("shulker");
            Ext.setup(sc).entities = new ArrayList<>(List.of(new Ext.Spawn(300, mobs[k], shulker ? 1.5 : 1.4, 64, shulker ? 0.5 : 0.6, 90.0F),
                    new Ext.Spawn(301, "pig", 2.5, 64, 1.5, 0.0F)));
            extend(sc, 4, -2, 64, 0, EAST, false);
            extend(sc, 5, 2, 63, 1, UP, false);
            retract(sc, 16, 2, 63, 1, UP, false);
            l.add(sc);
        }
        return l;
    }

    /**
     * The client's shape updates around moving blocks: connecting blocks next to the cells a piston
     * writes recompute their state, a moved block is placed as its neighbour-updated state, and an
     * unsupported block a fast retract finishes becomes air.
     */
    static void shapeUpdateCases(List<Scenario> l) {
        int stone = s("stone"), planks = s("oak_planks"), air = s("air");
        String[] beside = {"fence", "pane", "wall", "gate", "stairs", "iron_bars", "nether_fence", "low_wall"};
        int[] besideId = {0, 1, 2, 3, 4, 9, 10, 11};
        for (int k = 0; k < beside.length; k++) {
            int id = s(SHAPED[besideId[k]]);
            Scenario sc = pistonAt(base("shape_update_beside_" + beside[k]), -3, 64, 0, true, EAST).block(-2, 64, 0, stone, 0)
                    .block(-1, 64, 1, id, 0).block(-1, 64, -1, id, 0).block(0, 64, 0, id, 0).block(-2, 64, 1, id, 0)
                    .block(-1, 65, 0, id, 0)
                    .desc("a stone moves east past " + SHAPED[besideId[k]] + " and is pulled back: their connections follow the moving cells")
                    .spawn(3.5, 64, 3.5, 0, 0).run(3, 0).run(30, 0);
            sc.block(-1, 64, 0, air, 0);
            extend(sc, 3, -3, 64, 0, EAST, true);
            retract(sc, 14, -3, 64, 0, EAST, true);
            extend(sc, 22, -3, 64, 0, EAST, true);
            retract(sc, 23, -3, 64, 0, EAST, true);
            l.add(sc);
        }
        for (int k : new int[] {0, 1, 2, 4, 5, 9, 11, 12}) {
            Scenario sc = pistonAt(base("shape_update_moved_" + k), -3, 64, 2, false, EAST).block(-2, 64, 2, s(SHAPED[k]), 0)
                    .block(0, 64, 3, s(SHAPED[2]), 0).block(0, 64, 1, s(SHAPED[0]), 0).block(1, 64, 2, planks, 0)
                    .block(-1, 65, 2, stone, 0).block(0, 65, 2, s(SHAPED[5]), 0)
                    .desc("a piston moves " + SHAPED[k] + " east between a wall, a fence and planks: placed as its neighbour-updated state")
                    .spawn(3.5, 64, -2.5, 0, 0).run(3, 0).run(25, 0);
            extend(sc, 3, -3, 64, 2, EAST, false);
            retract(sc, 14, -3, 64, 2, EAST, false);
            l.add(sc);
        }
        for (int k : new int[] {12, 0, 7}) {
            Scenario sc = pistonAt(base("shape_update_wall_top_" + k), -2, 65, -2, true, EAST).block(-1, 65, -2, s(SHAPED[k]), 0)
                    .block(0, 64, -2, s(SHAPED[11]), 0).block(0, 64, -1, s(SHAPED[2]), 0).block(0, 64, -3, s(SHAPED[2]), 0)
                    .block(1, 64, -2, s(SHAPED[11]), 0).block(-1, 64, -2, s(SHAPED[11]), 0)
                    .desc("a sticky piston moves " + SHAPED[k] + " onto walls and pulls it back")
                    .spawn(3.5, 64, 3.5, 0, 0).run(3, 0).run(30, 0);
            extend(sc, 3, -2, 65, -2, EAST, true);
            retract(sc, 15, -2, 65, -2, EAST, true);
            l.add(sc);
        }
        Scenario snowy = pistonAt(base("shape_update_snowy_grass").block(2, 63, -2, s(SHAPED[6]), 0).block(2, 63, -3, s(SHAPED[6]), 0), 0, 64, -2, true, EAST)
                .block(1, 64, -2, s(SHAPED[7]), 0)
                .desc("a sticky piston moves a snow block onto grass and pulls it back: snowy follows")
                .spawn(3.5, 64, 3.5, 0, 0).run(3, 0).run(30, 0);
        extend(snowy, 3, 0, 64, -2, EAST, true);
        retract(snowy, 15, 0, 64, -2, EAST, true);
        l.add(snowy);
        for (boolean fast : new boolean[] {false, true}) {
            for (int k : new int[] {8, 13}) {
                Scenario sc = pistonAt(base("shape_update_unsupported_" + k + (fast ? "_fast" : "")).fill(-3, 63, -3, 3, 63, -1, air, 0),
                        -3, 64, -2, true, EAST).block(-2, 64, -2, s(SHAPED[k]), 0).block(-2, 63, -2, stone, 0).block(-3, 63, -2, stone, 0)
                        .desc("a sticky piston moves " + SHAPED[k] + " off its support" + (fast ? " and retracts at once (the move finishes)" : ""))
                        .spawn(3.5, 64, 3.5, 0, 0).run(3, 0).run(25, 0);
                extend(sc, 3, -3, 64, -2, EAST, true);
                if (fast) {
                    addEvent(sc, 4, new BlockChange(-3, 64, -2, piston(true, EAST, false)));
                    addEvent(sc, 4, new BlockAction(-3, 64, -2, 2, EAST, blockId(true)));
                }
                l.add(sc);
            }
        }
    }

    /**
     * Randomized piston cases: 1-4 pistons (any facing, sticky or not) aimed at the cells around the
     * player with 0-3 blocks of a palette in front, some walls, half the cases with mobs, boats or
     * shulkers next to the player, random keys and looks, and the driver's events. Suffix {@code _pi}.
     */
    static Scenario fuzz(long seed, int index, int ticks) {
        Harness.init();
        Rng x = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x7069737466L);
        Scenario sc = new Scenario("fuzz_s" + seed + "_" + index + "_pi");
        sc.desc("random pistons around the player");
        sc.fill(-8, 60, -8, 8, 63, 8, s("stone"), 0);
        Config c = new Config();
        c.driver = new Driver(seed, index);
        Ext.setup(sc).pistons = c;
        String[] palette = {"stone", "oak_planks", "glass", "slime_block", "slime_block", "obsidian", "short_grass", "dirt",
            "white_glazed_terracotta", "honey_block", "honey_block"};
        boolean nonFullCase = x.chance(0.25);
        int walls = x.range(0, 4);
        for (int i = 0; i < walls; i++) {
            int wx = x.range(-3, 3), wz = x.range(-3, 3);
            if (Math.abs(wx) + Math.abs(wz) < 2) {
                continue;
            }
            sc.fill(wx, 64, wz, wx, 64 + x.range(0, 2), wz, s("stone"), 0);
        }
        int n = x.range(1, 4);
        List<Long> used = new ArrayList<>();
        for (int i = 0; i < n; i++) {
            int facing = x.nextInt(6);
            int[] o = OFFSET[facing];
            int tx = x.range(-1, 1), ty = 64 + x.range(0, 1), tz = x.range(-1, 1);
            if (x.chance(0.5)) {
                tx = 0;
                tz = 0;
            }
            int between = x.range(0, 3);
            int bx = tx - o[0] * (between + 1), by = ty - o[1] * (between + 1), bz = tz - o[2] * (between + 1);
            long key = Scenario.posKey(bx, by, bz);
            if (used.contains(key) || by < 59 || by > 70) {
                continue;
            }
            used.add(key);
            boolean sticky = x.chance(0.5);
            sc.block(bx, by, bz, piston(sticky, facing, false), 0);
            for (int k = 1; k <= between; k++) {
                String b = nonFullCase && x.chance(0.5) ? NON_FULL[x.nextInt(NON_FULL.length)] : palette[x.nextInt(palette.length)];
                sc.block(bx + o[0] * k, by + o[1] * k, bz + o[2] * k, s(b), 0);
            }
            for (int k = between + 1; k <= between + 2; k++) {
                int cx = bx + o[0] * k, cy = by + o[1] * k, cz = bz + o[2] * k;
                if (cy >= 64 && !used.contains(Scenario.posKey(cx, cy, cz))) {
                    sc.block(cx, cy, cz, s("air"), 0);
                }
            }
            c.driver.pistons.add(new int[] {bx, by, bz, facing, sticky ? 1 : 0});
        }
        double px = 0.5 + (x.nextDouble() - 0.5) * 0.8, pz = 0.5 + (x.nextDouble() - 0.5) * 0.8;
        sc.spawn(px, 64, pz, (float) (x.nextDouble() * 360.0 - 180.0), 0);
        sc.fill(0, 64, 0, 0, 65, 0, s("air"), 0);
        if (x.chance(0.5)) {
            String[] pool = {"zombie", "villager", "cow", "pig", "iron_golem", "oak_boat", "oak_boat", "shulker", "slime", "spider",
                "wolf", "armor_stand", "minecart", "horse"};
            int mobs = x.range(1, 3);
            List<Ext.Spawn> list = new ArrayList<>();
            for (int i = 0; i < mobs; i++) {
                String type = x.pick(pool);
                boolean shulker = type.equals("shulker");
                double ex = shulker ? Math.floor(sc.x + (x.nextDouble() - 0.5) * 3) + 0.5 : sc.x + (x.nextDouble() - 0.5) * 3;
                double ez = shulker ? Math.floor(sc.z + (x.nextDouble() - 0.5) * 3) + 0.5 : sc.z + (x.nextDouble() - 0.5) * 3;
                list.add(new Ext.Spawn(300 + i, type, ex, 64, ez, (float) (x.nextDouble() * 360)));
            }
            Ext.setup(sc).entities = list;
        }
        int[] keySets = {0, 0, FORWARD, JUMP, SNEAK, FORWARD | JUMP, FORWARD | SPRINT, BACK, LEFT, RIGHT | JUMP, SNEAK | FORWARD};
        int t = 0;
        while (t < ticks) {
            int len = Math.min(ticks - t, x.range(2, 12));
            float yaw = (float) (x.nextDouble() * 360.0 - 180.0);
            sc.run(len, keySets[x.nextInt(keySets.length)], yaw, 0);
            t += len;
        }
        return sc;
    }
}
