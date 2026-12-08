package ghast.oracle.v1_16_5;

import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import net.minecraft.block.Block;
import net.minecraft.block.BlockState;
import net.minecraft.block.PistonBlock;
import net.minecraft.block.entity.BlockEntity;
import net.minecraft.block.entity.PistonBlockEntity;
import net.minecraft.network.PacketByteBuf;
import net.minecraft.network.packet.s2c.play.BlockEventS2CPacket;
import net.minecraft.network.packet.s2c.play.BlockUpdateS2CPacket;
import net.minecraft.util.math.BlockPos;
import net.minecraft.util.registry.Registry;

import java.util.ArrayList;
import java.util.List;
import java.util.function.Consumer;

import static ghast.oracle.Scenario.BACK;
import static ghast.oracle.Scenario.FORWARD;
import static ghast.oracle.Scenario.JUMP;
import static ghast.oracle.Scenario.LEFT;
import static ghast.oracle.Scenario.RIGHT;
import static ghast.oracle.Scenario.SNEAK;
import static ghast.oracle.Scenario.SPRINT;

/**
 * 1.16.5 piston cases (added for ghast 0.4.8): pistons around the player move blocks through the real
 * client code. The server's block-action packet (extend / retract) and block-update packets are written
 * as wire bytes, decoded by the packet's own {@code read} and handed to the real client handler, which
 * runs the client branch of {@code PistonBlock.onEvent}: the real {@code PistonHandler} picks the moved
 * and broken blocks, the moving blocks become {@code piston_extension} blocks with a real
 * {@code PistonBlockEntity}, and the real {@code World.tickEntities()} ticks the player first and the
 * block entities after it ({@code pushEntities} moves the player with the real {@code Entity.move}).
 *
 * <p>The 1.16 block entity pushes by the overlap of the moving block's boxes with the entity (plus 0.01)
 * with the piston move type (at most 0.51 per axis per world tick), drags entities standing on a honey
 * block it moves sideways, and on the client keeps a finished block moving for 5 more ticks. Cases are
 * written with 1.8-style ids and metas ({@link #st}) and converted to 1.16 state ids.
 *
 * <p>What is faked: the world time. The client's {@code ClientWorld.tick()} (after the entity tick)
 * advances it by one; the harness does only that part of it (the rest is chunk and block ticking that
 * does not touch movement). No sounds are heard; neighbour updates run on the client world. Tick records add {@code pistons}: the live piston block entities in
 * ticking order and the blocks of the watched region that changed during the tick.
 *
 * <p>Fuzz cases ({@code _pi}) are driven: before each tick the driver looks at the client world the way a
 * server in lockstep would (a piston base that is a piston, extended or not) and sends extend / retract
 * actions, the server's echo block updates and some foreign block updates. The events end up in the tick
 * records, so a replay of a recorded case does not drive again.
 */
final class Pistons {
    private Pistons() {}

    static final int GOLDEN_FUZZ = 100;
    static final int MOVING = 36;
    static final int STICKY_PISTON = 29;
    /** Honey block (no 1.8 id: a made-up one for the case builder). */
    static final int HONEY = 1000;
    /** Ripe sweet berry bush (no 1.8 id: a made-up one for the case builder). */
    static final int BERRY = 1300;

    /** 1.8-style block ids of the case builder ({@link #st} converts them). */
    static final class L {
        static final int AIR = 0, STONE = 1, DIRT = 3, PLANKS = 5, GLASS = 20, WEB = 30, PISTON = 33, PISTON_HEAD = 34,
                SLIME = 165, WHITE_GLAZED_TERRACOTTA = 235;

        private L() {}
    }

    private static final String[] FACING = {"down", "up", "north", "south", "west", "east"};

    /** Pseudo ids (from {@link #NON_FULL_ID}) of blocks that are not full cubes, as 1.16 states. */
    static final int NON_FULL_ID = 1000;
    static final String[] NON_FULL = {
        "stone_slab[type=bottom]", "stone_slab[type=top]", "oak_stairs[facing=east,half=bottom,shape=outer_left]",
        "oak_stairs[facing=north,half=top,shape=straight]", "oak_fence[north=true,south=true]", "oak_fence[east=true]",
        "glass_pane[east=true,west=true]", "cobblestone_wall[north=low,south=tall,up=true]", "iron_bars[north=true]",
        "snow[layers=3]", "white_carpet", "soul_sand", "oak_trapdoor[facing=north,half=top,open=true]", "farmland[moisture=0]",
        "oak_fence_gate[facing=east,open=false]", "cobblestone_wall[up=true]",
    };

    /**
     * Pseudo ids (from {@link #SHAPED_ID}) of the blocks the shape-update cases use: blocks whose
     * state the client recomputes from their neighbours.
     */
    static final int SHAPED_ID = 1100;
    static final String[] SHAPED = {
        "oak_fence", "glass_pane", "cobblestone_wall", "oak_fence_gate[facing=east]", "oak_stairs[facing=east]",
        "oak_stairs[facing=north]", "grass_block[snowy=false]", "snow_block", "white_carpet", "iron_bars",
        "nether_brick_fence", "cobblestone_wall[up=false,north=low,south=low]", "stone_slab[type=bottom]", "dead_tube_coral",
        // 14..: doors, beds, chests, mushroom blocks, stems, campfires, chorus plants, concrete powder.
        "oak_door[half=lower,facing=east]", "oak_door[half=upper,facing=east]", "red_bed[part=foot,facing=east]",
        "red_bed[part=head,facing=east]", "chest[type=left,facing=north]", "chest[type=right,facing=north]",
        "chest[type=left,facing=east]", "brown_mushroom_block", "attached_pumpkin_stem[facing=east]", "pumpkin",
        "campfire[signal_fire=false]", "hay_block", "chorus_plant[north=true,down=true]", "end_stone", "white_concrete_powder", "water",
        "red_mushroom_block", "campfire[signal_fire=true]",
        // 32..: corner stairs, a dead coral wall fan, single and right chest halves, a chorus plant
        // linked sideways (appended cases).
        "oak_stairs[facing=south]", "oak_stairs[facing=west]", "dead_tube_coral_wall_fan[facing=east]",
        "chest[type=single,facing=north]", "chest[type=right,facing=north]", "oak_stairs[facing=south,half=top]",
        "oak_stairs[facing=east,half=top]", "chorus_plant[east=true,west=true]",
    };

    /** The 1.16.5 state id of a 1.8-style id + meta of the case builder. */
    static int st(int id, int meta) {
        String f = FACING[Math.min(meta & 7, 5)];
        return switch (id) {
            case L.AIR -> States.id("air");
            case L.STONE -> States.id("stone");
            case L.DIRT -> States.id("dirt");
            case L.PLANKS -> States.id("oak_planks");
            case L.GLASS -> States.id("glass");
            case L.WEB -> States.id("cobweb");
            case 31 -> States.id("grass");
            case 49 -> States.id("obsidian");
            case 29, L.PISTON -> States.id((id == 29 ? "sticky_piston" : "piston") + "[facing=" + f + ",extended=" + ((meta & 8) != 0) + "]");
            case L.PISTON_HEAD -> States.id("piston_head[facing=" + f + ",type=" + ((meta & 8) != 0 ? "sticky" : "normal") + "]");
            case MOVING -> States.id("moving_piston[facing=" + f + ",type=" + ((meta & 8) != 0 ? "sticky" : "normal") + "]");
            case L.SLIME -> States.id("slime_block");
            case HONEY -> States.id("honey_block");
            case BERRY -> States.id("sweet_berry_bush[age=3]");
            case L.WHITE_GLAZED_TERRACOTTA -> States.id("white_glazed_terracotta");
            default -> {
                if (id >= NON_FULL_ID && id < NON_FULL_ID + NON_FULL.length) {
                    yield States.id(NON_FULL[id - NON_FULL_ID]);
                }
                if (id >= SHAPED_ID && id < SHAPED_ID + SHAPED.length) {
                    yield States.id(SHAPED[id - SHAPED_ID]);
                }
                throw new IllegalArgumentException("no 1.16 state for id " + id);
            }
        };
    }

    /** Rewrites a case built with 1.8-style ids to 1.16 state ids (fills, piston events, block updates). */
    static Scenario convert(Scenario sc) {
        for (int k = 0; k < sc.fills.size(); k++) {
            Scenario.Fill f = sc.fills.get(k);
            sc.fills.set(k, new Scenario.Fill(f.x0(), f.y0(), f.z0(), f.x1(), f.y1(), f.z1(), st(f.id(), f.meta()), 0));
        }
        for (int k = 0; k < sc.ticks.size(); k++) {
            Scenario.Tick t = sc.ticks.get(k);
            List<Scenario.Event> ev = new ArrayList<>();
            for (Scenario.Event e : t.events()) {
                if (e instanceof BlockAction a) {
                    net.minecraft.block.Block b = a.block() == STICKY_PISTON ? net.minecraft.block.Blocks.STICKY_PISTON : net.minecraft.block.Blocks.PISTON;
                    ev.add(new BlockAction(a.x(), a.y(), a.z(), a.type(), a.data(), Registry.BLOCK.getRawId(b)));
                } else if (e instanceof BlockChange c) {
                    ev.add(new BlockChange(c.x(), c.y(), c.z(), st(c.raw() >> 4, c.raw() & 15)));
                } else {
                    ev.add(e);
                }
            }
            sc.ticks.set(k, new Scenario.Tick(t.keys(), t.yaw(), t.pitch(), List.copyOf(ev)));
        }
        return sc;
    }
    /** The region whose block changes are recorded (inclusive). */
    static final int[] WATCH = {-8, 58, -8, 8, 72, 8};

    /** Direction offsets by 1.8 direction id (down, up, north, south, west, east). */
    static final int[][] OFFSET = {{0, -1, 0}, {0, 1, 0}, {0, 0, -1}, {0, 0, 1}, {-1, 0, 0}, {1, 0, 0}};

    /** Version setup of a piston case. */
    static final class Setup extends Ext.Setup {
        /** Fuzz driver (generation only; a case read back from records is not driven). */
        Driver driver;
        /** Shulker box case ({@link ShulkerBoxes}): tick records also hold the lids. */
        boolean lids;
    }

    static Setup of(Scenario sc) {
        return sc.versionSetup instanceof Setup s ? s : null;
    }

    /** Block-event packet for a piston: type 0 extend, 1 retract, 2 retract without pulling, data = facing. */
    record BlockAction(int x, int y, int z, int type, int data, int block) implements Scenario.VersionEvent {}

    /** Block-update packet: a raw block state id at a position. */
    record BlockChange(int x, int y, int z, int raw) implements Scenario.VersionEvent {}

    /** World-time packet (the server's world age; the time of day follows it here). */
    record WorldTime(long time) implements Scenario.VersionEvent {}

    // ---- packets ----------------------------------------------------------------------------------

    static boolean apply(Harness.Run run, Scenario.Event e) {
        if (ShulkerBoxes.apply(run, e)) {
            return true;
        }
        if (e instanceof BlockAction a) {
            PacketByteBuf b = Harness.buf();
            b.writeBlockPos(new BlockPos(a.x(), a.y(), a.z()));
            b.writeByte(a.type()).writeByte(a.data());
            b.writeVarInt(a.block());
            // The world block handles it (a non-piston ignores piston events).
            Harness.net.onBlockEvent(Harness.read(new BlockEventS2CPacket(), b));
            return true;
        }
        if (e instanceof WorldTime w) {
            PacketByteBuf b = Harness.buf();
            b.writeLong(w.time()).writeLong(w.time());
            Harness.net.onWorldTimeUpdate(Harness.read(new net.minecraft.network.packet.s2c.play.WorldTimeUpdateS2CPacket(), b));
            return true;
        }
        if (e instanceof BlockChange c) {
            PacketByteBuf b = Harness.buf();
            b.writeBlockPos(new BlockPos(c.x(), c.y(), c.z()));
            b.writeVarInt(c.raw());
            Harness.net.onBlockUpdate(Harness.read(new BlockUpdateS2CPacket(), b));
            return true;
        }
        return false;
    }

    // ---- world access -----------------------------------------------------------------------------

    static int raw(Harness.Run run, int x, int y, int z) {
        return Block.getRawIdFromState(run.world.getBlockState(new BlockPos(x, y, z)));
    }

    private static int[] snapshot;

    private static int[] snapshot(Harness.Run run) {
        int[] w = WATCH;
        int n = (w[3] - w[0] + 1) * (w[4] - w[1] + 1) * (w[5] - w[2] + 1);
        int[] s = new int[n];
        int i = 0;
        for (int x = w[0]; x <= w[3]; x++) {
            for (int y = w[1]; y <= w[4]; y++) {
                for (int z = w[2]; z <= w[5]; z++) {
                    s[i++] = raw(run, x, y, z);
                }
            }
        }
        return s;
    }

    /** After the player's setup: the world snapshot changes are recorded against. */
    static void setup(Harness.Run run) {
        if (PROBE != null) {
            PROBE.seen.clear();
        }
        snapshot = of(run.sc) == null ? null : snapshot(run);
        if (of(run.sc) != null && of(run.sc).driver != null) {
            of(run.sc).driver.reset(run.sc);
        }
    }

    // ---- driver -----------------------------------------------------------------------------------

    /** The fuzz driver: sends piston actions the way a server in lockstep with this client would. */
    static final class Driver {
        final long seed;
        final int index;
        /** Pistons: x, y, z, facing, sticky (0/1). */
        final List<int[]> pistons = new ArrayList<>();
        Rng rng;
        int[] next;
        /** Pending echo updates: tick, x, y, z, raw. */
        final List<int[]> echoes = new ArrayList<>();
        /** The case's ticks before driving (a rerun of the same case starts from these). */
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
                BlockState st = run.world.getBlockState(new BlockPos(p[0], p[1], p[2]));
                net.minecraft.block.Block want = p[4] == 1 ? net.minecraft.block.Blocks.STICKY_PISTON : net.minecraft.block.Blocks.PISTON;
                if (!st.isOf(want)) {
                    continue;
                }
                int block = Registry.BLOCK.getRawId(want);
                int facing = p[3];
                if (!st.get(PistonBlock.EXTENDED)) {
                    ev.add(new BlockAction(p[0], p[1], p[2], 0, facing, block));
                    if (rng.chance(0.5)) {
                        // The server's echo of the base, one or two ticks later.
                        echoes.add(new int[] {i + rng.range(1, 2), p[0], p[1], p[2], Block.getRawIdFromState(st.with(PistonBlock.EXTENDED, true))});
                    }
                    next[k] = i + rng.range(1, 7);
                } else {
                    if (rng.chance(0.7)) {
                        // tryMove sets extended=false before it queues the retract event.
                        ev.add(new BlockChange(p[0], p[1], p[2], Block.getRawIdFromState(st.with(PistonBlock.EXTENDED, false))));
                    }
                    // Type 2: the server's fast retract (the head was still moving), no pull.
                    ev.add(new BlockAction(p[0], p[1], p[2], rng.chance(0.25) ? 2 : 1, facing, block));
                    next[k] = i + rng.range(3, 9);
                }
            }
            if (rng.chance(0.06)) {
                // A world-time packet: the time moves on, repeats or goes back.
                ev.add(new WorldTime(run.world.getTime() + rng.range(-2, 1)));
            }
            if (rng.chance(0.04)) {
                // A foreign block update somewhere near the player (a block placed or broken by someone).
                int x = rng.range(-3, 3), y = rng.range(62, 67), z = rng.range(-3, 3);
                int[] pal = {st(L.AIR, 0), st(L.STONE, 0), st(L.PLANKS, 0), st(L.SLIME, 0), st(HONEY, 0)};
                ev.add(new BlockChange(x, y, z, pal[rng.nextInt(pal.length)]));
            }
            return new Scenario.Tick(t.keys(), t.yaw(), t.pitch(), List.copyOf(ev));
        }
    }

    /** After {@code World.tickEntities()}: the part of {@code ClientWorld.tick()} that matters here. */
    static void afterTick(Harness.Run run) {
        if (of(run.sc) != null) {
            run.world.tickingBlockEntities.remove(PROBE);
            run.world.method_29089(run.world.getTime() + 1L);
        }
    }

    /** A block-entity type that accepts air (the probe sits on an air block). */
    private static net.minecraft.block.entity.BlockEntityType<Probe> probeType;

    private static net.minecraft.block.entity.BlockEntityType<Probe> probeType() {
        if (probeType == null) {
            probeType = new net.minecraft.block.entity.BlockEntityType<>(Probe::new, java.util.Set.of(net.minecraft.block.Blocks.AIR), null);
        }
        return probeType;
    }

    /**
     * Records the other entities as they are when the block entities start ticking (after every
     * entity's tick, before the pistons move anything): what the entities' own pushes used. A
     * harness device: a block entity of ours on an air block, first in the tick list, that only reads.
     */
    static final class Probe extends BlockEntity implements net.minecraft.util.Tickable {
        final List<double[]> seen = new ArrayList<>();
        /** The entities (the player too) in {@code World.getOtherEntities} order at that moment. */
        final List<Integer> order = new ArrayList<>();
        /** The chunk entity section the player is filed in. */
        final int[] playerSection = new int[3];
        Harness.Run run;

        Probe() {
            super(probeType());
        }

        @Override
        public void tick() {
            seen.clear();
            order.clear();
            playerSection[0] = run.player.chunkX;
            playerSection[1] = run.player.chunkY;
            playerSection[2] = run.player.chunkZ;
            for (net.minecraft.entity.Entity e : run.world.getEntities()) {
                if (e == run.player) {
                    continue;
                }
                net.minecraft.util.math.Box b = e.getBoundingBox();
                // What a piston push reads of it: on the ground, step height, collidable, pushable,
                // piston behaviour (0 normal, 3 ignore).
                seen.add(new double[] {e.getEntityId(), e.getX(), e.getY(), e.getZ(), b.minX, b.minY, b.minZ, b.maxX, b.maxY, b.maxZ,
                        e.isOnGround() ? 1 : 0, e.stepHeight, e.isCollidable() ? 1 : 0, e.isPushable() ? 1 : 0, e.getPistonBehavior().ordinal(),
                        e.chunkX, e.chunkY, e.chunkZ});
            }
            for (net.minecraft.entity.Entity e : run.world.getOtherEntities(null, run.player.getBoundingBox().expand(48.0))) {
                order.add(e.getEntityId());
            }
        }
    }

    private static Probe probe;

    /** Before the world tick: the probe goes first in the block-entity tick list. */
    static void beforeTick(Harness.Run run) {
        if (probe != null) {
            probe.seen.clear();
        }
        Setup s = of(run.sc);
        if (s == null || s.entities.isEmpty()) {
            return;
        }
        if (probe == null) {
            probe = new Probe();
        }
        PROBE = probe;
        probe.run = run;
        probe.setLocation(run.world, new BlockPos(0, 250, 0));
        run.world.tickingBlockEntities.add(0, probe);
    }

    private static Probe PROBE;

    /** Called before every tick: a driven case gets its events for the tick. */
    static Scenario.Tick drive(Harness.Run run, int i, Scenario.Tick t) {
        Setup s = of(run.sc);
        if (s == null || s.driver == null) {
            return t;
        }
        Scenario.Tick d = s.driver.drive(run, i);
        run.sc.ticks.set(i, d);
        return d;
    }

    // ---- recording --------------------------------------------------------------------------------

    /** Live piston block entities in ticking order, and the watched blocks changed during the tick. */
    static void tickRecord(Json j, Harness.Run run) {
        if (of(run.sc) == null) {
            return;
        }
        j.key("pistons").beginObject();
        j.key("moving").beginArray();
        for (BlockEntity be : run.world.tickingBlockEntities) {
            if (be instanceof PistonBlockEntity p && !p.isRemoved()) {
                BlockPos pos = p.getPos();
                j.beginObject();
                j.key("pos").beginArray().value(pos.getX()).value(pos.getY()).value(pos.getZ()).endArray();
                j.field("pushed", Block.getRawIdFromState(p.getPushedBlock()));
                j.field("facing", p.getFacing().getId());
                j.field("extending", p.isExtending()).field("source", p.isSource());
                j.fieldF32("progress", Reflect.getFloat(PistonBlockEntity.class, p, "progress"));
                j.fieldF32("last_progress", Reflect.getFloat(PistonBlockEntity.class, p, "lastProgress"));
                j.field("hold", Reflect.getInt(PistonBlockEntity.class, p, "field_26705"));
                j.endObject();
            }
        }
        j.endArray();
        if (PROBE != null && !PROBE.seen.isEmpty()) {
            j.key("entities_mid").beginArray();
            for (double[] v : PROBE.seen) {
                j.beginObject().field("id", (long) v[0]);
                j.key("pos").beginArray().f64(v[1]).f64(v[2]).f64(v[3]).endArray();
                j.key("post").beginArray().f64(v[4]).f64(v[5]).f64(v[6]).f64(v[7]).f64(v[8]).f64(v[9]).endArray();
                j.field("on_ground", v[10] != 0).fieldF32("step", (float) v[11]).field("collidable", v[12] != 0);
                j.field("pushable", v[13] != 0).field("piston", (int) v[14]);
                // The chunk entity section it is filed in (searches look at the sections of their area).
                j.key("section").beginArray().value((int) v[15]).value((int) v[16]).value((int) v[17]).endArray();
                j.endObject();
            }
            j.endArray();
            j.key("query").beginArray();
            for (int id : PROBE.order) {
                j.value(id);
            }
            j.endArray();
            j.key("player_section").beginArray().value(PROBE.playerSection[0]).value(PROBE.playerSection[1]).value(PROBE.playerSection[2]).endArray();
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

    static boolean event(Json j, Scenario.Event e) {
        if (e instanceof Scenario.VersionEvent ve && ShulkerBoxes.event(j, ve)) {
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

    static Scenario.Event read(com.google.gson.JsonObject ev) {
        return switch (ev.get("type").getAsString()) {
            case "block_action" -> {
                com.google.gson.JsonArray p = ev.getAsJsonArray("pos");
                yield new BlockAction(p.get(0).getAsInt(), p.get(1).getAsInt(), p.get(2).getAsInt(), ev.get("action").getAsInt(),
                        ev.get("data").getAsInt(), ev.get("block").getAsInt());
            }
            case "world_time" -> new WorldTime(ev.get("time").getAsLong());
            case "block_change" -> {
                com.google.gson.JsonArray p = ev.getAsJsonArray("pos");
                yield new BlockChange(p.get(0).getAsInt(), p.get(1).getAsInt(), p.get(2).getAsInt(), ev.get("raw").getAsInt());
            }
            default -> ShulkerBoxes.read(ev);
        };
    }

    /** The header's {@code setup.ext} of a piston case: the watched region (written by
     * {@link Ents#header}, which owns the {@code ext} object, through {@link #extFields}). */
    static void header(Json j, Scenario sc) {
        if (of(sc) == null || Ents.of(sc) != null) {
            return;
        }
        j.key("ext").beginObject().key("pistons").beginObject();
        j.key("watch").beginArray();
        for (int v : WATCH) {
            j.value(v);
        }
        j.endArray();
        if (of(sc).lids) {
            j.field("lids", true);
        }
        j.endObject().endObject();
    }

    /** The {@code pistons} field inside the {@code ext} object of the header. */
    static void extFields(Json j, Scenario sc) {
        if (of(sc) == null) {
            return;
        }
        j.key("pistons").beginObject().key("watch").beginArray();
        for (int v : WATCH) {
            j.value(v);
        }
        j.endArray();
        if (of(sc).lids) {
            j.field("lids", true);
        }
        j.endObject();
    }

    static void readHeader(Scenario sc, com.google.gson.JsonObject ext) {
        if (ext.has("pistons")) {
            Setup s = new Setup();
            s.lids = ext.getAsJsonObject("pistons").has("lids");
            sc.versionSetup = s;
        }
    }

    // ---- facts ------------------------------------------------------------------------------------

    /**
     * What the client's {@code PistonHandler} / {@code PistonBlock.isMovable} read of each block: air,
     * hardness -1, piston behaviour (0 normal, 1 destroy, 2 block, 3 ignore, 4 push only), block entity,
     * whether every state agrees, and the block's state id range. One line per block.
     */
    static void facts(Consumer<String> sink) {
        Harness.init();
        for (net.minecraft.block.Block b : Registry.BLOCK) {
            BlockState st = b.getDefaultState();
            Json j = new Json().beginObject();
            j.field("type", "piston_fact");
            j.field("block", Registry.BLOCK.getRawId(b));
            j.field("name", Registry.BLOCK.getId(b).getPath());
            j.field("air", st.isAir());
            j.field("unbreakable", st.getHardness(null, null) == -1.0F);
            j.field("piston", st.getPistonBehavior().ordinal());
            j.field("block_entity", b.hasBlockEntity());
            boolean same = true;
            for (BlockState o : b.getStateManager().getStates()) {
                same &= o.getPistonBehavior() == st.getPistonBehavior() && o.isAir() == st.isAir();
            }
            j.field("same_for_all_states", same);
            j.field("first_state", Block.getRawIdFromState(b.getStateManager().getStates().get(0)));
            j.field("states", b.getStateManager().getStates().size());
            // What the client's shape updates read (moving blocks start / finish next to it): the
            // class whose getStateForNeighborUpdate the block runs, the tags and kinds the
            // connecting blocks test.
            j.field("shape_update", shapeUpdateClass(b));
            j.field("walls", b.isIn(net.minecraft.tag.BlockTags.WALLS)).field("fences", b.isIn(net.minecraft.tag.BlockTags.FENCES));
            j.field("wooden_fences", b.isIn(net.minecraft.tag.BlockTags.WOODEN_FENCES));
            j.field("wall_post_override", b.isIn(net.minecraft.tag.BlockTags.WALL_POST_OVERRIDE));
            j.field("cannot_connect", Block.cannotConnect(b));
            j.field("pane", b instanceof net.minecraft.block.PaneBlock).field("fence_gate", b instanceof net.minecraft.block.FenceGateBlock);
            j.field("stairs_block", b instanceof net.minecraft.block.StairsBlock).field("wall_block", b instanceof net.minecraft.block.WallBlock);
            j.field("dynamic_bounds", st.getBlock().hasDynamicBounds());
            sink.accept(j.endObject().toString());
        }
    }

    /** The simple name of the class that declares the block's {@code getStateForNeighborUpdate}. */
    private static String shapeUpdateClass(Block b) {
        for (Class<?> c = b.getClass(); c != null; c = c.getSuperclass()) {
            try {
                c.getDeclaredMethod("getStateForNeighborUpdate", BlockState.class, net.minecraft.util.math.Direction.class, BlockState.class,
                        net.minecraft.world.WorldAccess.class, BlockPos.class, BlockPos.class);
                return c.getSimpleName();
            } catch (NoSuchMethodException e) {
                // the superclass then
            }
        }
        throw new IllegalStateException("no getStateForNeighborUpdate for " + b);
    }

    /**
     * The collision shapes of the piston's own moving parts as {@code PistonBlockEntity.getCollisionShape}
     * builds them (a union of shapes, re-simplified: its grid has boundaries no single box has): the
     * extending head and the retracting base (normal and sticky), every facing, progress 0, 0.5 and 1.
     */
    static void shapes(Consumer<String> sink) {
        Harness.init();
        try {
            java.lang.reflect.Method points = net.minecraft.util.shape.VoxelShape.class.getDeclaredMethod("getPointPositions",
                    net.minecraft.util.math.Direction.Axis.class);
            points.setAccessible(true);
            java.lang.reflect.Field voxelsField = net.minecraft.util.shape.VoxelShape.class.getDeclaredField("voxels");
            voxelsField.setAccessible(true);
            String[] kinds = {"head", "base", "sticky_base"};
            float[] progress = {0.0F, 0.5F, 1.0F};
            for (int f = 0; f < 6; f++) {
                net.minecraft.util.math.Direction dir = net.minecraft.util.math.Direction.byId(f);
                for (String kind : kinds) {
                    for (float pr : progress) {
                        BlockState pushed;
                        boolean extending;
                        if (kind.equals("head")) {
                            pushed = net.minecraft.block.Blocks.PISTON_HEAD.getDefaultState().with(net.minecraft.block.PistonHeadBlock.FACING, dir);
                            extending = true;
                        } else {
                            net.minecraft.block.Block b = kind.equals("base") ? net.minecraft.block.Blocks.PISTON : net.minecraft.block.Blocks.STICKY_PISTON;
                            pushed = b.getDefaultState().with(PistonBlock.FACING, dir);
                            extending = false;
                        }
                        PistonBlockEntity be = new PistonBlockEntity(pushed, dir, extending, true);
                        Reflect.set(PistonBlockEntity.class, be, "progress", pr);
                        Reflect.set(PistonBlockEntity.class, be, "lastProgress", pr);
                        net.minecraft.util.shape.VoxelShape shape = be.getCollisionShape(null, BlockPos.ORIGIN);
                        net.minecraft.util.shape.VoxelSet v = (net.minecraft.util.shape.VoxelSet) voxelsField.get(shape);
                        int nx = v.getXSize(), ny = v.getYSize(), nz = v.getZSize();
                        StringBuilder filled = new StringBuilder();
                        for (int x = 0; x < nx; x++) {
                            for (int y = 0; y < ny; y++) {
                                for (int z = 0; z < nz; z++) {
                                    filled.append(v.contains(x, y, z) ? '1' : '0');
                                }
                            }
                        }
                        Json j = new Json().beginObject().field("type", "piston_shape").field("facing", f).field("kind", kind);
                        j.fieldF32("progress", pr);
                        j.field("class", shape instanceof net.minecraft.util.shape.SimpleVoxelShape ? "simple" : shape.getClass().getSimpleName());
                        j.key("sizes").beginArray().value(nx).value(ny).value(nz).endArray();
                        for (net.minecraft.util.math.Direction.Axis axis : net.minecraft.util.math.Direction.Axis.values()) {
                            it.unimi.dsi.fastutil.doubles.DoubleList list = (it.unimi.dsi.fastutil.doubles.DoubleList) points.invoke(shape, axis);
                            j.key("points_" + axis.getName()).beginArray();
                            for (int i = 0; i < list.size(); i++) {
                                j.f64(list.getDouble(i));
                            }
                            j.endArray();
                        }
                        j.field("filled", filled.toString());
                        sink.accept(j.endObject().toString());
                    }
                }
            }
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
    }

    /**
     * The collision shapes of moved (not source) blocks as {@code PistonBlockEntity.getCollisionShape}
     * builds them: the pushed state's shape offset by the progress and re-simplified by the union. For
     * every distinct collision shape of a movable state with more than one box (one state per shape,
     * the first in id order), each facing, extending or retracting, progress 0, 0.5 and 1: the grid
     * (boundaries and filled cells) the moving block collides with.
     */
    static void movingShapes(Consumer<String> sink) {
        Harness.init();
        try {
            java.lang.reflect.Method points = net.minecraft.util.shape.VoxelShape.class.getDeclaredMethod("getPointPositions",
                    net.minecraft.util.math.Direction.Axis.class);
            points.setAccessible(true);
            java.lang.reflect.Field voxelsField = net.minecraft.util.shape.VoxelShape.class.getDeclaredField("voxels");
            voxelsField.setAccessible(true);
            net.minecraft.world.BlockView view = net.minecraft.world.EmptyBlockView.INSTANCE;
            java.util.Set<String> seen = new java.util.HashSet<>();
            float[] progress = {0.0F, 0.5F, 1.0F};
            for (BlockState st : Block.STATE_IDS) {
                if (st.getHardness(view, BlockPos.ORIGIN) == -1.0F || st.getPistonBehavior() == net.minecraft.block.piston.PistonBehavior.BLOCK
                        || st.getPistonBehavior() == net.minecraft.block.piston.PistonBehavior.DESTROY || st.getBlock().hasBlockEntity()) {
                    continue;
                }
                net.minecraft.util.shape.VoxelShape base = st.getCollisionShape(view, BlockPos.ORIGIN);
                if (base.getBoundingBoxes().size() < 2 || !seen.add(base.getBoundingBoxes().toString())) {
                    continue;
                }
                for (int f = 0; f < 6; f++) {
                    net.minecraft.util.math.Direction dir = net.minecraft.util.math.Direction.byId(f);
                    for (boolean extending : new boolean[] {true, false}) {
                        for (float pr : progress) {
                            PistonBlockEntity be = new PistonBlockEntity(st, dir, extending, false);
                            Reflect.set(PistonBlockEntity.class, be, "progress", pr);
                            Reflect.set(PistonBlockEntity.class, be, "lastProgress", pr);
                            net.minecraft.util.shape.VoxelShape shape = be.getCollisionShape(view, BlockPos.ORIGIN);
                            net.minecraft.util.shape.VoxelSet v = (net.minecraft.util.shape.VoxelSet) voxelsField.get(shape);
                            int nx = v.getXSize(), ny = v.getYSize(), nz = v.getZSize();
                            StringBuilder filled = new StringBuilder();
                            for (int x = 0; x < nx; x++) {
                                for (int y = 0; y < ny; y++) {
                                    for (int z = 0; z < nz; z++) {
                                        filled.append(v.contains(x, y, z) ? '1' : '0');
                                    }
                                }
                            }
                            Json j = new Json().beginObject().field("type", "moving_shape").field("state", Block.getRawIdFromState(st));
                            j.field("facing", f).field("extending", extending);
                            j.fieldF32("progress", pr);
                            j.key("sizes").beginArray().value(nx).value(ny).value(nz).endArray();
                            for (net.minecraft.util.math.Direction.Axis axis : net.minecraft.util.math.Direction.Axis.values()) {
                                it.unimi.dsi.fastutil.doubles.DoubleList list = (it.unimi.dsi.fastutil.doubles.DoubleList) points.invoke(shape, axis);
                                j.key("points_" + axis.getName()).beginArray();
                                for (int i = 0; i < list.size(); i++) {
                                    j.f64(list.getDouble(i));
                                }
                                j.endArray();
                            }
                            j.field("filled", filled.toString());
                            sink.accept(j.endObject().toString());
                        }
                    }
                }
            }
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
    }

    // ---- cases ------------------------------------------------------------------------------------

    private static void addEvent(Scenario sc, int tick, Scenario.Event e) {
        Scenario.Tick tk = sc.ticks.get(tick);
        List<Scenario.Event> events = new ArrayList<>(tk.events());
        events.add(e);
        sc.ticks.set(tick, new Scenario.Tick(tk.keys(), tk.yaw(), tk.pitch(), List.copyOf(events)));
    }

    private static Scenario piston(String name) {
        Scenario sc = new Scenario(name).fill(-8, 62, -8, 8, 63, 8, L.STONE, 0);
        sc.versionSetup = new Setup();
        return sc;
    }

    private static void extend(Scenario sc, int tick, int x, int y, int z, int facing, boolean sticky) {
        addEvent(sc, tick, new BlockAction(x, y, z, 0, facing, sticky ? STICKY_PISTON : L.PISTON));
    }

    private static void retract(Scenario sc, int tick, int x, int y, int z, int facing, boolean sticky) {
        int block = sticky ? STICKY_PISTON : L.PISTON;
        addEvent(sc, tick, new BlockChange(x, y, z, block << 4 | facing));
        addEvent(sc, tick, new BlockAction(x, y, z, 1, facing, block));
    }

    static final int DOWN = 0, UP = 1, NORTH = 2, SOUTH = 3, WEST = 4, EAST = 5;

    static List<Scenario> golden() {
        List<Scenario> l = new ArrayList<>(all());
        for (int i = 0; i < GOLDEN_FUZZ; i++) {
            l.add(fuzz(1, i, 60));
        }
        // Appended after the fuzz so the older records stay where they were.
        List<Scenario> more = new ArrayList<>();
        selfColliding(more);
        neighbourShapeCases(more);
        riding(more);
        slowingBlocks(more);
        more.replaceAll(Pistons::convert);
        l.addAll(more);
        return l;
    }

    /**
     * Slime and honey structures whose sticky branches run forward into blocks the push already
     * holds (the handler moves the branch in front of them), pushed and pulled by a sticky piston
     * facing east, up and north, next to the player.
     */
    private static void selfColliding(List<Scenario> l) {
        int b = L.STONE, sp = STICKY_PISTON;
        int[][][] rows = {
                {{EAST}, {-6, 64, -3}, {1, 0, 0}, {0, 1, 0}, {0, 0, 1}},
                {{UP}, {-3, 63, -4}, {0, 1, 0}, {1, 0, 0}, {0, 0, 1}},
                {{NORTH}, {3, 64, 4}, {0, 0, -1}, {0, 1, 0}, {1, 0, 0}}};
        String[] names = {"east", "up", "north"};
        for (int s : new int[] {L.SLIME, HONEY}) {
            // Cells (forward, first side axis, second side axis) from the piston base, and the block.
            int[][] push = {{1, 0, 0, s}, {1, 1, 0, b}, {2, 1, 0, s}, {1, 0, 1, s}, {1, 1, 1, b}, {2, 1, 1, b}};
            int[][] pull = {{2, 0, 0, s}, {2, 1, 0, s}, {2, 0, 1, s}, {3, 0, 1, s}, {2, 1, 1, b}, {3, 1, 1, s}};
            String sticky = s == HONEY ? "honey_" : "";
            for (int r = 0; r < rows.length; r++) {
                int f = rows[r][0][0];
                int[] base = rows[r][1], fw = rows[r][2], u = rows[r][3], v = rows[r][4];
                for (boolean pulled : new boolean[] {false, true}) {
                    Scenario sc = piston("self_colliding_" + sticky + (pulled ? "pull_" : "push_") + names[r])
                            .desc("a " + (s == HONEY ? "honey" : "slime") + " structure whose sticky branch runs into blocks already moved, "
                                    + (pulled ? "pulled, pushed and pulled again" : "pushed, pulled and pushed again"))
                            .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(40, 0);
                    sc.block(base[0], base[1], base[2], sp, f | (pulled ? 8 : 0));
                    if (pulled) {
                        sc.block(base[0] + fw[0], base[1] + fw[1], base[2] + fw[2], L.PISTON_HEAD, f | 8);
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
     * The local player rides a boat, a minecart or a pig (boarded in the first tick) while pistons
     * work around it: a zombie pushed by a moved block beside the vehicle and blocks moved next to
     * it, a block pushed at the rider's head height, the vehicle pushed by a head and by a moved
     * block.
     */
    /**
     * Other entities pushed by pistons into cobwebs and sweet berry bushes (appended cases): the
     * block contact after a piston move slows the next one (a berry bush only living entities). A
     * piston under the entity pushes it up into the slowing blocks; a block pushed sideways shoves
     * it into them.
     */
    private static void slowingBlocks(List<Scenario> l) {
        int pi = L.PISTON;
        for (int slow : new int[] {L.WEB, BERRY}) {
            String what = slow == L.WEB ? "web" : "berry";
            for (String mob : new String[] {"zombie", "cow", "boat"}) {
                Scenario up = piston("piston_" + what + "_up_" + mob)
                        .desc("a " + mob + " on a piston is pushed up into " + what + " blocks")
                        .block(0, 63, 0, pi, UP).block(0, 65, 0, slow, 0).block(0, 66, 0, slow, 0)
                        .spawn(3.5, 64, 3.5, 0, 0).run(30, 0);
                Ext.Setup su = Ext.setup(up);
                su.withEntities = true;
                su.entities.add(new Ents.Spawn(300, mob, 0.5, 64, 0.5, 0, 0));
                extend(up, 3, 0, 63, 0, UP, false);
                retract(up, 15, 0, 63, 0, UP, false);
                extend(up, 20, 0, 63, 0, UP, false);
                l.add(up);
                Scenario side = piston("piston_" + what + "_side_" + mob)
                        .desc("a block pushed east shoves a " + mob + " into " + what + " blocks")
                        .block(-1, 64, 0, pi, EAST).block(0, 64, 0, L.STONE, 0)
                        .block(2, 64, 0, slow, 0).block(2, 65, 0, slow, 0).block(3, 64, 0, slow, 0)
                        .spawn(3.5, 64, 3.5, 0, 0).run(30, 0);
                Ext.Setup ss = Ext.setup(side);
                ss.withEntities = true;
                ss.entities.add(new Ents.Spawn(300, mob, 1.5, 64, 0.5, 0, 0));
                extend(side, 3, -1, 64, 0, EAST, false);
                retract(side, 15, -1, 64, 0, EAST, false);
                l.add(side);
            }
        }
    }

    private static void riding(List<Scenario> l) {
        int pi = L.PISTON, sp = STICKY_PISTON;
        for (String kind : new String[] {"boat", "minecart", "pig"}) {
            String[] parts = {"near", "head", "pushed", "moved_block"};
            for (String part : parts) {
                Scenario sc = piston("piston_ride_" + kind + "_" + part)
                        .desc("the player rides a " + kind + " while pistons work: " + part.replace('_', ' '))
                        .spawn(0.5, 64, 0.5, 0, 0);
                Ext.Setup st = Ext.setup(sc);
                st.ride = true;
                st.withEntities = true;
                st.entities.add(new Ents.Spawn(100, kind, 0.5, 64, 0.5, 0, 0));
                switch (part) {
                    case "near" -> {
                        sc.block(-2, 64, 3, pi, EAST).block(-1, 64, 3, L.STONE, 0).block(3, 63, -2, sp, UP).block(3, 64, -2, L.STONE, 0)
                                .block(-3, 64, -2, sp, EAST).block(-2, 64, -2, L.PLANKS, 0);
                        st.entities.add(new Ents.Spawn(101, "zombie", 0.5, 64, 3.5, 0, 0));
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
                        sc.block(-2, 65, 0, pi, EAST).block(-1, 65, 0, L.STONE, 0).run(20, 0);
                        extend(sc, 3, -2, 65, 0, EAST, false);
                        retract(sc, 10, -2, 65, 0, EAST, false);
                    }
                    case "pushed" -> {
                        sc.block(-1, 64, 0, pi, EAST).run(14, 0);
                        extend(sc, 4, -1, 64, 0, EAST, false);
                    }
                    default -> {
                        sc.block(-2, 64, 0, pi, EAST).block(-1, 64, 0, L.STONE, 0).run(14, 0);
                        extend(sc, 4, -2, 64, 0, EAST, false);
                    }
                }
                addEvent(sc, 0, new Ext.Ride(100, new int[] {Harness.PLAYER_ENTITY_ID}));
                l.add(sc);
            }
        }
    }

    /**
     * Neighbour shape updates of more block kinds (appended cases): stairs that turn into inner
     * and outer corners when a pushed stairs block arrives beside them (and straight again when it
     * is pulled away), a chest half pushed between single chests, a dead coral wall fan and a dead
     * coral whose support a piston moves away, and a chorus plant held by its sideways neighbour
     * when the block under it moves.
     */
    private static void neighbourShapeCases(List<Scenario> l) {
        int sp = STICKY_PISTON, k = SHAPED_ID;
        // Stairs: a stairs block facing east (bottom, then top) pushed east along z = 0 between
        // stairs facing south at z = -1 (its front: outer) and z = 1 (its back: inner).
        for (boolean top : new boolean[] {false, true}) {
            int moved = top ? k + 38 : k + 4, fixed = top ? k + 37 : k + 32;
            Scenario sc = piston("shape_update_stair_corners" + (top ? "_top" : ""))
                    .block(-3, 64, 0, sp, EAST).block(-2, 64, 0, moved, 0)
                    .block(-1, 64, -1, fixed, 0).block(-1, 64, 1, fixed, 0).block(0, 64, -1, fixed, 0).block(0, 64, 1, k + 33, 0)
                    .block(-1, 64, 0, L.AIR, 0).block(0, 64, 0, L.AIR, 0)
                    .desc("a stairs block pushed between stairs facing south (outer and inner corners) and pulled back")
                    .spawn(3.5, 64, 3.5, 0, 0).run(3, 0).run(30, 0);
            extend(sc, 3, -3, 64, 0, EAST, true);
            retract(sc, 14, -3, 64, 0, EAST, true);
            extend(sc, 22, -3, 64, 0, EAST, true);
            l.add(sc);
        }
        // Chests facing north: a left and a right half pushed north between single chests.
        Scenario chests = piston("shape_update_chest_pairing")
                .block(-3, 64, 6, sp, NORTH).block(-3, 64, 5, k + 18, 0).block(-4, 64, 4, k + 35, 0).block(-2, 64, 4, k + 35, 0)
                .block(1, 64, 6, sp, NORTH).block(1, 64, 5, k + 36, 0).block(0, 64, 4, k + 35, 0).block(2, 64, 4, k + 35, 0)
                .block(-3, 64, 4, L.AIR, 0).block(1, 64, 4, L.AIR, 0)
                .desc("chest halves pushed north between single chests (they pair) and pulled back")
                .spawn(-6.5, 64, -5.5, 0, 0).run(3, 0).run(30, 0);
        extend(chests, 3, -3, 64, 6, NORTH, true);
        extend(chests, 4, 1, 64, 6, NORTH, true);
        retract(chests, 15, -3, 64, 6, NORTH, true);
        retract(chests, 16, 1, 64, 6, NORTH, true);
        l.add(chests);
        // A dead coral wall fan on a block a piston below lifts away; a dead coral on a block a
        // piston pushes sideways; a chorus plant on a block a piston pushes away, held by the
        // chorus plant beside it on end stone.
        Scenario coral = piston("shape_update_coral_chorus")
                .block(1, 63, -4, sp, UP).block(1, 64, -4, L.STONE, 0).block(2, 64, -4, k + 34, 0)
                .block(3, 64, -6, sp, EAST).block(4, 64, -6, L.STONE, 0).block(4, 65, -6, k + 13, 0).block(5, 64, -6, L.AIR, 0)
                .block(-3, 64, -6, k + 27, 0).block(-3, 65, -6, k + 39, 0).block(-4, 65, -6, k + 39, 0)
                .block(-4, 64, -6, L.STONE, 0).block(-4, 64, -7, sp, SOUTH).block(-4, 64, -5, L.AIR, 0)
                // Slabs pushed under dead corals: a top slab's face holds one, a bottom slab's not.
                .block(-2, 64, -8, L.PISTON, EAST).block(-1, 64, -8, NON_FULL_ID + 1, 0).block(0, 64, -8, L.AIR, 0)
                .block(0, 65, -8, k + 13, 0).block(5, 64, -8, L.PISTON, WEST).block(4, 64, -8, k + 12, 0)
                .block(3, 64, -8, L.AIR, 0).block(3, 65, -8, k + 13, 0)
                .desc("supports of a dead coral wall fan, a dead coral and a chorus plant moved away by pistons")
                .spawn(3.5, 64, 3.5, 0, 0).run(3, 0).run(30, 0);
        extend(coral, 3, 1, 63, -4, UP, true);
        extend(coral, 4, 3, 64, -6, EAST, true);
        extend(coral, 5, -4, 64, -7, SOUTH, true);
        extend(coral, 6, -2, 64, -8, EAST, false);
        extend(coral, 7, 5, 64, -8, WEST, false);
        retract(coral, 15, 1, 63, -4, UP, true);
        retract(coral, 16, 3, 64, -6, EAST, true);
        retract(coral, 17, -4, 64, -7, SOUTH, true);
        l.add(coral);
    }

    static List<Scenario> all() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        int pi = L.PISTON, sp = STICKY_PISTON;

        // Up, under the player.
        for (int[] v : new int[][] {{0, 0}, {JUMP, 1}, {SNEAK, 2}, {FORWARD, 3}, {FORWARD | SPRINT | JUMP, 4}}) {
            String[] names = {"idle", "jump", "sneak", "walk", "sprint_jump"};
            Scenario sc = piston("piston_up_under_player_" + names[v[1]]).block(0, 63, 0, pi, UP)
                    .desc("a piston under the player's feet extends up and retracts (" + names[v[1]] + ")")
                    .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(40, v[0], v[1] == 3 ? 180 : 0, 0);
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
                Scenario sc = piston("piston_push_block_" + hn[k] + (sticky ? "_sticky" : ""))
                        .block(px, 64, pz, sticky ? sp : pi, f).block(px + o[0], 64, pz + o[2], L.STONE, 0)
                        .desc("a piston pushes a stone into the player standing in front of it, " + hn[k] + (sticky ? ", sticky: pulls it back" : ""))
                        .spawn(0.5, 64, 0.5, 30, 0).run(3, 0).run(30, 0);
                extend(sc, 3, px, 64, pz, f, sticky);
                retract(sc, 15, px, 64, pz, f, sticky);
                l.add(sc);
            }
        }
        // The head itself hits a player standing close to the piston face, and one just beside it.
        Scenario head = piston("piston_head_west_close").block(2, 64, 0, pi, WEST)
                .desc("the head of a west piston reaches a player standing 0.3 into its head cell")
                .spawn(1.3, 64, 0.5, 90, 0).run(3, 0).run(25, 0);
        extend(head, 3, 2, 64, 0, WEST, false);
        retract(head, 14, 2, 64, 0, WEST, false);
        l.add(head);
        Scenario beside = piston("piston_beside_player").block(2, 64, 1, pi, WEST).block(-1, 63, 1, pi, UP)
                .desc("pistons next to the player (not in the swept cells): no push")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(25, 0);
        extend(beside, 3, 2, 64, 1, WEST, false);
        extend(beside, 5, -1, 63, 1, UP, false);
        retract(beside, 15, 2, 64, 1, WEST, false);
        l.add(beside);
        // Squeezed against a wall.
        Scenario wall = piston("piston_squeeze_wall").block(-2, 64, 0, pi, EAST).block(-1, 64, 0, L.STONE, 0)
                .fill(1, 64, -1, 1, 66, 1, L.STONE, 0)
                .desc("a pushed stone squeezes the player against a wall; the stone lands where the player stands")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(30, FORWARD, -90, 0);
        extend(wall, 3, -2, 64, 0, EAST, false);
        l.add(wall);
        // Down.
        Scenario down = piston("piston_down_into_head").block(0, 66, 0, pi, DOWN)
                .desc("a piston above the player extends down into the player's head")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(25, 0);
        extend(down, 3, 0, 66, 0, DOWN, false);
        retract(down, 14, 0, 66, 0, DOWN, false);
        l.add(down);
        Scenario downJump = piston("piston_down_jumping").block(0, 67, 0, pi, DOWN)
                .desc("a piston two blocks above extends down while the player jumps into the head cell")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(40, JUMP);
        for (int t = 4; t < 37; t += 6) {
            extend(downJump, t, 0, 67, 0, DOWN, false);
            retract(downJump, t + 3, 0, 67, 0, DOWN, false);
        }
        l.add(downJump);
        // Slime launches.
        Scenario slimeUp = piston("slime_launch_up").block(0, 62, 0, pi, UP).block(0, 63, 0, L.SLIME, 0)
                .desc("a piston pushes the slime block the player stands on: velocity y = 1")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(60, 0);
        extend(slimeUp, 3, 0, 62, 0, UP, false);
        l.add(slimeUp);
        Scenario slimeEast = piston("slime_launch_east").block(-2, 64, 0, pi, EAST).block(-1, 64, 0, L.SLIME, 0)
                .desc("a slime block pushed east into the player: velocity x = 1")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(40, 0);
        extend(slimeEast, 3, -2, 64, 0, EAST, false);
        l.add(slimeEast);
        Scenario chain = piston("slime_chain_sticky").block(0, 61, 0, sp, UP).block(0, 60, 0, L.STONE, 0)
                .fill(0, 62, 0, 0, 63, 0, L.SLIME, 0).block(-1, 63, 0, L.PLANKS, 0).block(0, 63, 1, L.GLASS, 0)
                .desc("a sticky piston moves two slime blocks with the ground blocks they drag; it retracts and pulls them back")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(50, 0);
        extend(chain, 3, 0, 61, 0, UP, true);
        retract(chain, 25, 0, 61, 0, UP, true);
        l.add(chain);
        // Fast retract and sticky pulls.
        Scenario fast = piston("retract_during_extend").block(0, 63, 0, sp, UP).block(-2, 64, 0, pi, EAST).block(-1, 64, 0, L.STONE, 0)
                .desc("retract actions one tick after the extend: the moving head is finished, the sticky one pulls")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(30, 0);
        extend(fast, 3, 0, 63, 0, UP, true);
        retract(fast, 4, 0, 63, 0, UP, true);
        extend(fast, 10, -2, 64, 0, EAST, false);
        retract(fast, 11, -2, 64, 0, EAST, false);
        l.add(fast);
        Scenario pull = piston("sticky_pull_under_feet").fill(-1, 62, -1, 1, 62, 1, L.AIR, 0).block(1, 63, 0, L.AIR, 0)
                .block(-2, 63, 0, sp, EAST | 8).block(-1, 63, 0, L.PISTON_HEAD, EAST | 8).block(0, 63, 0, L.STONE, 0)
                .desc("an extended sticky piston pulls the block the player stands on away; the player falls")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(40, 0);
        retract(pull, 3, -2, 63, 0, EAST, true);
        l.add(pull);
        // The server overwrites a moving block, and echoes the client's own changes.
        Scenario over = piston("server_overwrites_moving").block(0, 63, 0, pi, UP).block(-2, 64, 0, pi, EAST).block(-1, 64, 0, L.STONE, 0)
                .desc("block updates arrive over moving blocks: a different block ends the move, the same state is a no-op")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(30, 0);
        extend(over, 3, 0, 63, 0, UP, false);
        addEvent(over, 4, new BlockChange(0, 64, 0, L.PISTON_HEAD << 4 | UP));
        extend(over, 12, -2, 64, 0, EAST, false);
        addEvent(over, 13, new BlockChange(0, 64, 0, MOVING << 4 | EAST));
        addEvent(over, 13, new BlockChange(-2, 64, 0, pi << 4 | EAST | 8));
        addEvent(over, 15, new BlockChange(0, 64, 0, L.STONE << 4));
        l.add(over);
        // Walking into an extending head, breakable / immovable / too many blocks.
        Scenario walkIn = piston("walk_into_extending").block(0, 64, 3, pi, NORTH)
                .desc("the player walks south into a head that extends north towards it")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(30, FORWARD);
        extend(walkIn, 6, 0, 64, 3, NORTH, false);
        retract(walkIn, 18, 0, 64, 3, NORTH, false);
        l.add(walkIn);
        Scenario grass = piston("breakable_in_front").block(-2, 64, 0, pi, EAST).block(-1, 64, 0, 31, 1)
                .desc("tall grass in front of the piston is destroyed by the push; the head reaches the next cell")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(20, 0);
        extend(grass, 3, -2, 64, 0, EAST, false);
        l.add(grass);
        Scenario obs = piston("immovable_obsidian").block(-2, 64, 0, pi, EAST).block(-1, 64, 0, 49, 0)
                .block(0, 63, -3, pi, UP).fill(0, 64, -3, 0, 76, -3, L.STONE, 0)
                .desc("obsidian and a 13-block column cannot be pushed: nothing moves")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(15, 0);
        extend(obs, 3, -2, 64, 0, EAST, false);
        extend(obs, 5, 0, 63, -3, UP, false);
        l.add(obs);
        Scenario limit = piston("push_limit_12").block(0, 63, 0, pi, UP).block(1, 63, 0, pi, UP).fill(1, 64, 0, 1, 75, 0, L.STONE, 0)
                .desc("a piston next to the player lifts a 12-block column (the limit) while another lifts the player")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(20, 0);
        extend(limit, 3, 0, 63, 0, UP, false);
        extend(limit, 3, 1, 63, 0, UP, false);
        l.add(limit);
        Scenario spec = piston("piston_spectator").block(0, 63, 0, pi, UP)
                .desc("a spectator is not pushed").mode(Scenario.GameMode.SPECTATOR).flying(true)
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(15, 0);
        extend(spec, 3, 0, 63, 0, UP, false);
        l.add(spec);
        Scenario web = piston("piston_in_web").block(-2, 64, 0, pi, EAST).block(-1, 64, 0, L.STONE, 0).block(0, 65, 0, L.WEB, 0)
                .desc("a player in a cobweb is pushed (the web scales the push move)")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(20, 0);
        extend(web, 5, -2, 64, 0, EAST, false);
        l.add(web);
        Scenario two = piston("two_pistons_one_tick").block(0, 63, 0, pi, UP).block(-2, 64, 0, pi, EAST).block(-1, 64, 0, L.STONE, 0)
                .desc("two pistons push the player in the same tick (block entities tick in creation order)")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(25, LEFT | BACK);
        extend(two, 3, -2, 64, 0, EAST, false);
        extend(two, 3, 0, 63, 0, UP, false);
        l.add(two);
        Scenario ride = piston("ride_head_up_down").block(0, 63, 0, pi, UP)
                .desc("stand on the head while it retracts and extends repeatedly, walking and jumping")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(20, FORWARD, 45, 0).run(20, JUMP | RIGHT).run(20, BACK);
        for (int t = 3; t < 55; t += 7) {
            extend(ride, t, 0, 63, 0, UP, false);
            retract(ride, t + 4, 0, 63, 0, UP, false);
        }
        l.add(ride);
        // Honey (1.15+): it drags what stands on it when moved sideways, and does not stick to slime.
        Scenario honey = piston("honey_drag_east").fill(-4, 62, -2, 4, 63, 2, L.AIR, 0).block(-2, 63, 0, pi, EAST).block(-1, 63, 0, HONEY, 0).block(0, 63, 0, HONEY, 0)
                .block(1, 63, 0, L.AIR, 0).block(2, 63, 0, L.AIR, 0)
                .desc("the player stands on honey a piston pushes east; it is dragged along")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(30, 0);
        extend(honey, 3, -2, 63, 0, EAST, false);
        l.add(honey);
        Scenario honeySticky = piston("honey_sticky_north").fill(-2, 62, -4, 2, 63, 4, L.AIR, 0).block(0, 63, 2, sp, NORTH).block(0, 63, 1, HONEY, 0).block(0, 63, 0, HONEY, 0)
                .block(1, 63, 0, L.SLIME, 0).block(0, 63, -1, L.AIR, 0).block(0, 63, -2, L.AIR, 0)
                .desc("a sticky piston moves honey under the player north and pulls it back; slime next to honey stays")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(40, SNEAK);
        extend(honeySticky, 3, 0, 63, 2, NORTH, true);
        retract(honeySticky, 20, 0, 63, 2, NORTH, true);
        l.add(honeySticky);
        Scenario honeyUp = piston("honey_up_under_player").block(0, 62, 0, pi, UP).block(0, 63, 0, HONEY, 0)
                .desc("a honey block pushed up under the player (no slime launch)")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(25, 0);
        extend(honeyUp, 3, 0, 62, 0, UP, false);
        l.add(honeyUp);
        Scenario fastNoPull = piston("fast_retract_type2").block(0, 63, 0, sp, UP).block(0, 64, 0, L.AIR, 0)
                .desc("the server's fast retract (event type 2): the sticky piston drops what it was pushing")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(25, 0);
        extend(fastNoPull, 3, 0, 63, 0, UP, true);
        addEvent(fastNoPull, 4, new BlockChange(0, 63, 0, STICKY_PISTON << 4 | UP));
        addEvent(fastNoPull, 4, new BlockAction(0, 63, 0, 2, UP, STICKY_PISTON));
        l.add(fastNoPull);
        // World-time packets during a push: a repeated time keeps the 0.51 budget of the last push.
        for (int k = 0; k < 3; k++) {
            Scenario tm = piston("piston_time_packet_" + new String[] {"repeat", "back", "ahead"}[k]).block(0, 63, 0, pi, UP)
                    .block(-2, 64, 0, pi, EAST).block(-1, 64, 0, L.STONE, 0)
                    .desc("a world-time packet lands between the ticks of a push (" + new String[] {"same time again", "an earlier time", "a later time"}[k] + ")")
                    .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(20, 0);
            extend(tm, 4, 0, 63, 0, UP, false);
            extend(tm, 4, -2, 64, 0, EAST, false);
            long[] t6 = {4, 2, 9};
            addEvent(tm, 5, new WorldTime(t6[k]));
            addEvent(tm, 6, new WorldTime(t6[k]));
            l.add(tm);
        }
        // Blocks that are not full cubes pushed into the player (east, beside the post / up).
        for (int k = 0; k < NON_FULL.length; k++) {
            Scenario side = piston("push_non_full_side_" + k).block(-2, 64, 0, pi, EAST).block(-1, 64, 0, NON_FULL_ID + k, 0)
                    .desc("a piston pushes " + NON_FULL[k] + " east into the player")
                    .spawn(0.5, 64, 1.0, 90, 0).run(3, 0).run(20, 0);
            extend(side, 3, -2, 64, 0, EAST, false);
            l.add(side);
            Scenario up = piston("push_non_full_up_" + k).block(0, 62, 0, pi, UP).block(0, 63, 0, NON_FULL_ID + k, 0)
                    .desc("a piston below pushes " + NON_FULL[k] + " up under the player")
                    .spawn(0.1, 64, 0.5, 0, 0).run(3, 0).run(20, FORWARD);
            extend(up, 3, 0, 62, 0, UP, false);
            l.add(up);
        }
        shapeUpdateCases(l);
        l.replaceAll(Pistons::convert);
        return l;
    }

    /**
     * The client's shape updates around moving blocks: connecting blocks next to the cells a
     * piston writes (moving blocks, vacated air, the placed block) recompute their state, a moved
     * block is placed as its {@code postProcessState}, and an unsupported block a fast retract
     * finishes becomes air. The world changes of every tick are recorded.
     */
    static void shapeUpdateCases(List<Scenario> l) {
        int pi = L.PISTON, sp = STICKY_PISTON;
        String[] beside = {"fence", "pane", "wall", "gate", "stairs", "iron_bars", "nether_fence", "low_wall"};
        int[] besideId = {0, 1, 2, 3, 4, 9, 10, 11};
        for (int k = 0; k < beside.length; k++) {
            int id = SHAPED_ID + besideId[k];
            // A stone is pushed east along z = 0 past the shaped blocks at z = 1 and z = -1 (one on
            // each side of the path, one at the end), then pulled back.
            Scenario sc = piston("shape_update_beside_" + beside[k]).block(-3, 64, 0, sp, EAST).block(-2, 64, 0, L.STONE, 0)
                    .block(-1, 64, 1, id, 0).block(-1, 64, -1, id, 0).block(0, 64, 0, id, 0).block(-2, 64, 1, id, 0)
                    .block(-1, 65, 0, id, 0)
                    .desc("a stone moves east past " + SHAPED[besideId[k]] + " and is pulled back: their connections follow the moving cells")
                    .spawn(3.5, 64, 3.5, 0, 0).run(3, 0).run(30, 0);
            sc.fill(0, 64, 0, 0, 64, 0, L.AIR, 0).block(0, 64, 0, id, 0);
            sc.block(-1, 64, 0, L.AIR, 0);
            extend(sc, 3, -3, 64, 0, EAST, true);
            retract(sc, 14, -3, 64, 0, EAST, true);
            extend(sc, 22, -3, 64, 0, EAST, true);
            // A fast retract one tick after: the pulled stone's move finishes at once.
            retract(sc, 23, -3, 64, 0, EAST, true);
            l.add(sc);
        }
        // Moved connecting blocks are placed as their post-processed state.
        for (int k : new int[] {0, 1, 2, 4, 5, 9, 11, 12}) {
            Scenario sc = piston("shape_update_moved_" + k).block(-3, 64, 2, pi, EAST).block(-2, 64, 2, SHAPED_ID + k, 0)
                    .block(0, 64, 3, SHAPED_ID + 2, 0).block(0, 64, 1, SHAPED_ID + 0, 0).block(1, 64, 2, L.PLANKS, 0)
                    .block(-1, 65, 2, L.STONE, 0).block(0, 65, 2, SHAPED_ID + 5, 0)
                    .desc("a piston moves " + SHAPED[k] + " east between a wall, a fence and planks: placed as its post-processed state")
                    .spawn(3.5, 64, -2.5, 0, 0).run(3, 0).run(25, 0);
            extend(sc, 3, -3, 64, 2, EAST, false);
            retract(sc, 14, -3, 64, 2, EAST, false);
            l.add(sc);
        }
        // Walls under a moving block: side heights and the post follow the block above.
        for (int k : new int[] {12, 0, 7}) {
            Scenario sc = piston("shape_update_wall_top_" + k).block(-2, 65, -2, sp, EAST).block(-1, 65, -2, SHAPED_ID + k, 0)
                    .block(0, 64, -2, SHAPED_ID + 11, 0).block(0, 64, -1, SHAPED_ID + 2, 0).block(0, 64, -3, SHAPED_ID + 2, 0)
                    .block(1, 64, -2, SHAPED_ID + 11, 0).block(-1, 64, -2, SHAPED_ID + 11, 0)
                    .desc("a sticky piston moves " + SHAPED[k] + " onto walls and pulls it back")
                    .spawn(3.5, 64, 3.5, 0, 0).run(3, 0).run(30, 0);
            extend(sc, 3, -2, 65, -2, EAST, true);
            retract(sc, 15, -2, 65, -2, EAST, true);
            l.add(sc);
        }
        // Snow on grass, and blocks without support where a move finishes.
        Scenario snowy = piston("shape_update_snowy_grass").block(2, 63, -2, SHAPED_ID + 6, 0).block(2, 63, -3, SHAPED_ID + 6, 0)
                .block(0, 64, -2, sp, EAST).block(1, 64, -2, SHAPED_ID + 7, 0)
                .desc("a sticky piston moves a snow block onto grass and pulls it back: snowy follows")
                .spawn(3.5, 64, 3.5, 0, 0).run(3, 0).run(30, 0);
        extend(snowy, 3, 0, 64, -2, EAST, true);
        retract(snowy, 15, 0, 64, -2, EAST, true);
        l.add(snowy);
        for (boolean fast : new boolean[] {false, true}) {
            for (int k : new int[] {8, 13}) {
                Scenario sc = piston("shape_update_unsupported_" + k + (fast ? "_fast" : "")).fill(-3, 63, -3, 3, 63, -1, L.AIR, 0)
                        .block(-3, 64, -2, sp, EAST).block(-2, 64, -2, SHAPED_ID + k, 0).block(-2, 63, -2, L.STONE, 0)
                        .block(-3, 63, -2, L.STONE, 0)
                        .desc("a sticky piston moves " + SHAPED[k] + " off its support" + (fast ? " and retracts at once (the move finishes)" : ""))
                        .spawn(3.5, 64, 3.5, 0, 0).run(3, 0).run(25, 0);
                extend(sc, 3, -3, 64, -2, EAST, true);
                if (fast) {
                    addEvent(sc, 4, new BlockChange(-3, 64, -2, STICKY_PISTON << 4 | EAST));
                    addEvent(sc, 4, new BlockAction(-3, 64, -2, 2, EAST, STICKY_PISTON));
                }
                l.add(sc);
            }
        }
        moreShapeUpdateCases(l);
    }

    /**
     * Shape updates of doors, beds, chests, mushroom blocks, attached stems, campfires, chorus
     * plants and concrete powder next to a piston's writes (added for ghast 0.4.8).
     */
    private static void moreShapeUpdateCases(List<Scenario> l) {
        int pi = L.PISTON, sp = STICKY_PISTON, k0 = SHAPED_ID + 14;
        // A sticky piston moves a stone east along z = 0 (cells -2 .. -1 .. 0) and pulls it back;
        // the blocks under test stand at z = 1 and z = -1 next to the path.
        Scenario doors = piston("shape_update_doors_beds").block(-3, 64, 0, sp, EAST).block(-2, 64, 0, L.STONE, 0)
                .block(-1, 64, 1, k0, 0).block(-1, 65, 1, k0 + 1, 0).block(-1, 64, -1, k0 + 2, 0).block(0, 64, -1, k0 + 3, 0)
                .block(0, 63, 1, L.AIR, 0).block(-1, 64, 0, L.AIR, 0).block(0, 64, 0, L.AIR, 0)
                .desc("a stone moves east past a door and a bed and back; a door loses the block under it")
                .spawn(3.5, 64, 3.5, 0, 0).run(3, 0).run(30, 0);
        doors.block(0, 64, 1, k0, 0).block(0, 65, 1, k0 + 1, 0).block(0, 63, 3, sp, NORTH | 8)
                .block(0, 63, 2, L.PISTON_HEAD, NORTH | 8).block(0, 63, 1, L.STONE, 0);
        extend(doors, 3, -3, 64, 0, EAST, true);
        retract(doors, 14, -3, 64, 0, EAST, true);
        // The sticky piston below pulls the stone under the second door away (a fast retract).
        retract(doors, 5, 0, 63, 3, NORTH, true);
        l.add(doors);
        // Chests: a double chest beside the path, and a chest marked as the left half of a double
        // chest whose other half's cell is on the path (it becomes single when the stone comes).
        Scenario chests = piston("shape_update_chests").block(-3, 64, 0, sp, EAST).block(-2, 64, 0, L.STONE, 0)
                .block(-1, 64, 1, k0 + 4, 0).block(0, 64, 1, k0 + 5, 0).block(-1, 64, -1, k0 + 6, 0)
                .block(-1, 64, 0, L.AIR, 0).block(0, 64, 0, L.AIR, 0)
                .desc("a stone moves east past a double chest and into the cell of a lone chest half's partner, and back")
                .spawn(3.5, 64, 3.5, 0, 0).run(3, 0).run(30, 0);
        extend(chests, 3, -3, 64, 0, EAST, true);
        retract(chests, 14, -3, 64, 0, EAST, true);
        l.add(chests);
        // Mushroom blocks: a moved mushroom block next to mushroom blocks hides the faces between.
        Scenario mush = piston("shape_update_mushrooms").block(-3, 64, 0, sp, EAST).block(-2, 64, 0, k0 + 7, 0)
                .block(-1, 64, 1, k0 + 7, 0).block(0, 64, -1, k0 + 7, 0).block(-1, 65, 0, k0 + 16, 0)
                .block(-1, 64, 0, L.AIR, 0).block(0, 64, 0, L.AIR, 0)
                .desc("a sticky piston moves a brown mushroom block between mushroom blocks and back")
                .spawn(3.5, 64, 3.5, 0, 0).run(3, 0).run(30, 0);
        extend(mush, 3, -3, 64, 0, EAST, true);
        retract(mush, 14, -3, 64, 0, EAST, true);
        l.add(mush);
        // A pumpkin a piston breaks off its attached stem; a hay bale moved out from under a
        // campfire.
        Scenario stem = piston("shape_update_stem_campfire").block(-1, 64, 2, k0 + 8, 0).block(0, 64, 2, k0 + 9, 0)
                .block(1, 64, 2, pi, WEST)
                .block(-3, 64, -2, sp, EAST).block(-2, 64, -2, k0 + 11, 0).block(-2, 65, -2, k0 + 17, 0)
                .block(-1, 64, -2, L.AIR, 0).block(-1, 65, -2, k0 + 10, 0)
                .desc("a piston breaks the pumpkin on an attached stem; a sticky piston moves a hay bale under campfires")
                .spawn(3.5, 64, 3.5, 0, 0).run(3, 0).run(30, 0);
        extend(stem, 3, 1, 64, 2, WEST, false);
        retract(stem, 14, 1, 64, 2, WEST, false);
        extend(stem, 4, -3, 64, -2, EAST, true);
        retract(stem, 16, -3, 64, -2, EAST, true);
        l.add(stem);
        // Chorus plants on end stone beside the path; concrete powder next to water.
        Scenario chorus = piston("shape_update_chorus_powder").block(-3, 64, 0, sp, EAST).block(-2, 64, 0, L.STONE, 0)
                .block(-1, 63, 1, k0 + 13, 0).block(-1, 64, 1, k0 + 12, 0).block(-1, 65, 1, k0 + 12, 0)
                .block(-1, 64, -1, k0 + 14, 0).block(-1, 64, -2, k0 + 15, 0).block(0, 64, -1, k0 + 14, 0)
                .block(-1, 64, 0, L.AIR, 0).block(0, 64, 0, L.AIR, 0)
                .block(2, 64, -2, pi, WEST).block(1, 64, -2, k0 + 14, 0).block(0, 64, -2, L.AIR, 0)
                .desc("a stone moves past chorus plants and concrete powder by water; a piston pushes powder into the water's side")
                .spawn(3.5, 64, 3.5, 0, 0).run(3, 0).run(30, 0);
        chorus.block(-1, 64, -2, k0 + 15, 0);
        extend(chorus, 3, -3, 64, 0, EAST, true);
        retract(chorus, 14, -3, 64, 0, EAST, true);
        extend(chorus, 6, 2, 64, -2, WEST, false);
        l.add(chorus);
    }

    /**
     * Randomized piston cases: 1-4 pistons (any facing, sticky or not) aimed at the cells around the
     * player, with 0-3 blocks of a palette in front (stone, planks, glass, slime, obsidian, tall grass),
     * some walls, random keys and looks, and the driver's actions. Cases get a {@code _pi} suffix.
     */
    static Scenario fuzz(long seed, int index, int ticks) {
        Harness.init();
        Rng x = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x7069737466L);
        Scenario sc = new Scenario("fuzz_s" + seed + "_" + index + "_pi");
        sc.fill(-8, 60, -8, 8, 63, 8, L.STONE, 0);
        Setup s = new Setup();
        s.driver = new Driver(seed, index);
        sc.versionSetup = s;
        int[][] palette = {{L.STONE, 0}, {L.PLANKS, 0}, {L.GLASS, 0}, {L.SLIME, 0}, {L.SLIME, 0},
                {49, 0}, {31, 1}, {L.DIRT, 0}, {L.WHITE_GLAZED_TERRACOTTA, 0}, {HONEY, 0}, {HONEY, 0}};
        // A quarter of the cases also push blocks that are not full cubes.
        boolean nonFullCase = x.chance(0.25);
        int walls = x.range(0, 4);
        for (int i = 0; i < walls; i++) {
            int wx = x.range(-3, 3), wz = x.range(-3, 3);
            if (Math.abs(wx) + Math.abs(wz) < 2) {
                continue;
            }
            sc.fill(wx, 64, wz, wx, 64 + x.range(0, 2), wz, L.STONE, 0);
        }
        int n = x.range(1, 4);
        List<Long> used = new ArrayList<>();
        for (int i = 0; i < n; i++) {
            int facing = x.nextInt(6);
            int[] o = OFFSET[facing];
            // The target cell: the player's feet / head cell or a neighbour of it.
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
            sc.block(bx, by, bz, sticky ? STICKY_PISTON : L.PISTON, facing);
            for (int k = 1; k <= between; k++) {
                int[] p = nonFullCase && x.chance(0.5) ? new int[] {NON_FULL_ID + x.nextInt(NON_FULL.length), 0}
                        : palette[x.nextInt(palette.length)];
                sc.block(bx + o[0] * k, by + o[1] * k, bz + o[2] * k, p[0], p[1]);
            }
            // The cells the head and the pushed blocks move into are cleared.
            for (int k = between + 1; k <= between + 2; k++) {
                int cx = bx + o[0] * k, cy = by + o[1] * k, cz = bz + o[2] * k;
                if (cy >= 64 && !used.contains(Scenario.posKey(cx, cy, cz))) {
                    sc.block(cx, cy, cz, L.AIR, 0);
                }
            }
            s.driver.pistons.add(new int[] {bx, by, bz, facing, sticky ? 1 : 0});
        }
        double px = 0.5 + (x.nextDouble() - 0.5) * 0.8, pz = 0.5 + (x.nextDouble() - 0.5) * 0.8;
        sc.spawn(px, 64, pz, (float) (x.nextDouble() * 360.0 - 180.0), 0);
        sc.fill(0, 64, 0, 0, 65, 0, L.AIR, 0);
        if (x.chance(0.5)) {
            // Mobs, boats or shulkers next to the player: their pushes and collisions compose
            // with the moving blocks (entities tick after the player, block entities last).
            String[] pool = {"zombie", "villager", "cow", "pig", "iron_golem", "boat", "boat", "shulker", "slime", "spider",
                    "wolf", "armor_stand", "minecart", "horse"};
            int mobs = x.range(1, 3);
            for (int i = 0; i < mobs; i++) {
                String type = x.pick(pool);
                boolean shulker = type.equals("shulker");
                double ex = shulker ? Math.floor(sc.x + (x.nextDouble() - 0.5) * 3) + 0.5 : sc.x + (x.nextDouble() - 0.5) * 3;
                double ez = shulker ? Math.floor(sc.z + (x.nextDouble() - 0.5) * 3) + 0.5 : sc.z + (x.nextDouble() - 0.5) * 3;
                s.entities.add(new Ents.Spawn(300 + i, type, ex, 64, ez, (float) (x.nextDouble() * 360), 0));
            }
            s.withEntities = true;
        }
        int[] keySets = {0, 0, FORWARD, JUMP, SNEAK, FORWARD | JUMP, FORWARD | SPRINT, BACK, LEFT, RIGHT | JUMP, SNEAK | FORWARD};
        int t = 0;
        while (t < ticks) {
            int len = Math.min(ticks - t, x.range(2, 12));
            float yaw = (float) (x.nextDouble() * 360.0 - 180.0);
            sc.run(len, keySets[x.nextInt(keySets.length)], yaw, 0);
            t += len;
        }
        return convert(sc);
    }
}
