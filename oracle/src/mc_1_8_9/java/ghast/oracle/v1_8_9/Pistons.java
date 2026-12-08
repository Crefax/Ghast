package ghast.oracle.v1_8_9;

import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import io.netty.buffer.Unpooled;
import net.minecraft.block.Block;
import net.minecraft.block.BlockEntityProvider;
import net.minecraft.block.entity.BlockEntity;
import net.minecraft.block.entity.PistonBlockEntity;
import net.minecraft.block.material.Material;
import net.minecraft.client.MinecraftClient;
import net.minecraft.network.Packet;
import net.minecraft.network.listener.ClientPlayPacketListener;
import net.minecraft.network.packet.s2c.play.BlockActionS2CPacket;
import net.minecraft.network.packet.s2c.play.BlockUpdateS2CPacket;
import net.minecraft.util.PacketByteBuf;
import net.minecraft.util.math.BlockPos;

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
 * 1.8.9 piston cases (added for ghast 0.4.8): pistons around the player move blocks through the real
 * client code. The server's block-action packet (extend / retract) and block-update packets are written
 * as wire bytes, decoded by the packet's own {@code read} and handed to the real client handler, which
 * runs the client branch of {@code PistonBlock.onEvent}: the real {@code PistonHandler} picks the moved
 * and broken blocks, the moving blocks become {@code piston_extension} blocks with a real
 * {@code PistonBlockEntity}, and the real {@code World.tickEntities()} ticks the player first and the
 * block entities after it ({@code pushEntities} moves the player with the real {@code Entity.move}).
 *
 * <p>What is faked: nothing beyond the plain harness (no sounds are heard; neighbour updates run on the
 * client world as they do in the game). Tick records add {@code pistons}: the live piston block entities in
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
    /** The region whose block changes are recorded (inclusive). */
    static final int[] WATCH = {-8, 58, -8, 8, 72, 8};

    /** Direction offsets by 1.8 direction id (down, up, north, south, west, east). */
    static final int[][] OFFSET = {{0, -1, 0}, {0, 1, 0}, {0, 0, -1}, {0, 0, 1}, {-1, 0, 0}, {1, 0, 0}};

    /** Version setup of a piston case. */
    static final class Setup {
        /** Fuzz driver (generation only; a case read back from records is not driven). */
        Driver driver;
    }

    static Setup of(Scenario sc) {
        return sc.versionSetup instanceof Setup s ? s : WITH_COMBAT.get(sc);
    }

    /**
     * Piston setups of combat cases ({@link PistonEntities}: other entities, the crosshair and the
     * attack key around moving pistons), whose version setup is the combat one.
     */
    static final java.util.Map<Scenario, Setup> WITH_COMBAT = new java.util.WeakHashMap<>();

    /** Block-action packet for a piston at a position: type 0 extend, 1 retract, data = facing. */
    record BlockAction(int x, int y, int z, int type, int data, int block) implements Scenario.VersionEvent {}

    /** Block-update packet: a raw {@code id << 4 | meta} state at a position. */
    record BlockChange(int x, int y, int z, int raw) implements Scenario.VersionEvent {}

    // ---- packets ----------------------------------------------------------------------------------

    @SuppressWarnings("unchecked")
    private static void handle(Harness.Run run, Packet<?> p, PacketByteBuf b) {
        Object thread = Reflect.get(MinecraftClient.class, MinecraftClient.getInstance(), "currentThread");
        Reflect.set(MinecraftClient.class, MinecraftClient.getInstance(), "currentThread", Thread.currentThread());
        try {
            p.read(b);
            if (b.readableBytes() != 0) {
                throw new IllegalStateException(p.getClass().getSimpleName() + ": " + b.readableBytes() + " bytes left");
            }
            ((Packet<ClientPlayPacketListener>) p).apply(run.net);
        } catch (java.io.IOException e) {
            throw new IllegalStateException(e);
        } finally {
            Reflect.set(MinecraftClient.class, MinecraftClient.getInstance(), "currentThread", thread);
        }
    }

    static boolean apply(Harness.Run run, Scenario.Event e) {
        if (e instanceof BlockAction a) {
            PacketByteBuf b = new PacketByteBuf(Unpooled.buffer());
            b.writeBlockPos(new BlockPos(a.x(), a.y(), a.z()));
            b.writeByte(a.type()).writeByte(a.data());
            b.writeVarInt(a.block());
            try {
                handle(run, new BlockActionS2CPacket(), b);
            } catch (IllegalArgumentException ex) {
                // A piston action for a block that is no longer a piston on this client: onEvent throws
                // at its first line (reading the facing), before it changes anything; the real client's
                // task runner logs and drops the exception.
                System.err.println("block action dropped in " + run.sc.name + " tick " + run.tick + ": " + ex.getMessage());
            }
            return true;
        }
        if (e instanceof BlockChange c) {
            PacketByteBuf b = new PacketByteBuf(Unpooled.buffer());
            b.writeBlockPos(new BlockPos(c.x(), c.y(), c.z()));
            b.writeVarInt(c.raw());
            handle(run, new BlockUpdateS2CPacket(), b);
            return true;
        }
        return false;
    }

    // ---- world access -----------------------------------------------------------------------------

    static int raw(Harness.Run run, int x, int y, int z) {
        return Block.BLOCK_STATES.getId(run.world.getBlockState(new BlockPos(x, y, z)));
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

    /**
     * The block part of {@code GameRenderer.updateTargetedEntity(1.0F)}, which {@code MinecraftClient.tick}
     * runs before the world tick: the crosshair ray. It matters here because a ray through a piston head
     * leaves that head's bounds in the shared {@code PistonHeadBlock} (its plate), and a moving head's
     * box is built from those bounds.
     */
    static void beforeTick(Harness.Run run) {
        if (of(run.sc) == null) {
            return;
        }
        rayHeadYaw = run.player.headYaw;
        if (Combat.of(run.sc) != null) {
            // The combat key handling already ran GameRenderer.updateTargetedEntity (this ray).
            return;
        }
        run.player.rayTrace(net.minecraft.client.MinecraftClient.getInstance().interactionManager.getReachDistance(), 1.0F);
    }

    /** The head yaw the crosshair ray of this tick used (the look vector's yaw in 1.8). */
    private static float rayHeadYaw;

    /** After the player's setup: the world snapshot changes are recorded against. */
    static void setup(Harness.Run run) {
        if (Combat.of(run.sc) != null) {
            // A fresh client's block breaking (the interaction manager is shared by the cases:
            // a break that finished in an earlier case left its 5-tick cooldown).
            Class<?> m = net.minecraft.client.network.ClientPlayerInteractionManager.class;
            Object im = net.minecraft.client.MinecraftClient.getInstance().interactionManager;
            Reflect.set(m, im, "blockBreakingCooldown", 0);
            Reflect.set(m, im, "breakingBlock", false);
            Reflect.set(m, im, "currentBreakingProgress", 0.0F);
            Reflect.set(m, im, "blockBreakingSoundCooldown", 0.0F);
        }
        if (of(run.sc) != null) {
            // LivingEntity's constructor draws the head yaw from Math.random (unseeded); the first
            // tick's crosshair ray would use it. Faked: the head starts at the spawn yaw.
            run.player.headYaw = run.player.yaw;
            // Tick 0's record: this case's head yaw (not the last case's ray).
            rayHeadYaw = run.player.headYaw;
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
                int r = raw(run, p[0], p[1], p[2]);
                int id = r >> 4;
                int block = p[4] == 1 ? STICKY_PISTON : Blocks.PISTON;
                if (id != block) {
                    continue;
                }
                boolean extended = (r & 8) != 0;
                int facing = p[3];
                if (!extended) {
                    ev.add(new BlockAction(p[0], p[1], p[2], 0, facing, block));
                    if (rng.chance(0.5)) {
                        // The server's echo of the base, one or two ticks later.
                        echoes.add(new int[] {i + rng.range(1, 2), p[0], p[1], p[2], block << 4 | facing | 8});
                    }
                    next[k] = i + rng.range(1, 7);
                } else {
                    if (rng.chance(0.7)) {
                        // tryMove sets extended=false before it queues the retract action.
                        ev.add(new BlockChange(p[0], p[1], p[2], block << 4 | facing));
                    }
                    ev.add(new BlockAction(p[0], p[1], p[2], 1, facing, block));
                    next[k] = i + rng.range(3, 9);
                }
            }
            if (rng.chance(0.04)) {
                // A foreign block update somewhere near the player (a block placed or broken by someone).
                int x = rng.range(-3, 3), y = rng.range(62, 67), z = rng.range(-3, 3);
                int[] pal = {Blocks.AIR << 4, Blocks.STONE << 4, Blocks.PLANKS << 4, Blocks.SLIME << 4};
                ev.add(new BlockChange(x, y, z, pal[rng.nextInt(pal.length)]));
            }
            return new Scenario.Tick(t.keys(), t.yaw(), t.pitch(), List.copyOf(ev));
        }
    }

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
                j.field("pushed", Block.BLOCK_STATES.getId(p.getPushedBlock()));
                j.field("facing", p.getFacing().getId());
                j.field("extending", p.isExtending()).field("source", p.isSource());
                j.fieldF32("progress", Reflect.getFloat(PistonBlockEntity.class, p, "progress"));
                j.fieldF32("last_progress", Reflect.getFloat(PistonBlockEntity.class, p, "lastProgress"));
                j.endObject();
            }
        }
        j.endArray();
        // The crosshair ray's head yaw, and the shared piston head bounds after the tick.
        j.fieldF32("ray_head_yaw", rayHeadYaw);
        j.key("head_bounds").beginArray();
        for (String f : new String[] {"boundingBoxMinX", "boundingBoxMinY", "boundingBoxMinZ", "boundingBoxMaxX", "boundingBoxMaxY", "boundingBoxMaxZ"}) {
            j.f64(Reflect.getDouble(Block.class, net.minecraft.block.Blocks.PISTON_HEAD, f));
        }
        j.endArray();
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
        if (Combat.of(run.sc) != null) {
            // The crosshair's block hit of this tick (position, side, the state there now).
            net.minecraft.util.hit.BlockHitResult r = net.minecraft.client.MinecraftClient.getInstance().result;
            if (r != null && r.type == net.minecraft.util.hit.BlockHitResult.Type.BLOCK) {
                BlockPos bp = r.getBlockPos();
                j.key("target").beginArray().value(bp.getX()).value(bp.getY()).value(bp.getZ())
                        .value(r.direction.getId()).value(raw(run, bp.getX(), bp.getY(), bp.getZ())).endArray();
            }
            // The other entities after the tick: box, ground and web state, and the chunk entity
            // section they are filed in (chunk x, section y, chunk z).
            j.key("others").beginArray();
            for (Object o : run.world.loadedEntities) {
                net.minecraft.entity.Entity e = (net.minecraft.entity.Entity) o;
                if (e == run.player) {
                    continue;
                }
                net.minecraft.util.math.Box b = e.getBoundingBox();
                j.beginArray().value(e.getEntityId()).f64(b.minX).f64(b.minY).f64(b.minZ).f64(b.maxX).f64(b.maxY).f64(b.maxZ)
                        .value(e.onGround).value(Reflect.getBoolean(net.minecraft.entity.Entity.class, e, "inWeb"))
                        .value(e.chunkX).value(e.chunkY).value(e.chunkZ).endArray();
            }
            j.endArray();
        }
        j.endObject();
    }

    static boolean event(Json j, Scenario.Event e) {
        if (e instanceof BlockAction a) {
            j.field("type", "block_action");
            j.key("pos").beginArray().value(a.x()).value(a.y()).value(a.z()).endArray();
            j.field("action", a.type()).field("data", a.data()).field("block", a.block());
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
            case "block_change" -> {
                com.google.gson.JsonArray p = ev.getAsJsonArray("pos");
                yield new BlockChange(p.get(0).getAsInt(), p.get(1).getAsInt(), p.get(2).getAsInt(), ev.get("raw").getAsInt());
            }
            default -> null;
        };
    }

    /** The header's {@code setup.ext} of a piston case: the watched region. */
    static void header(Json j, Scenario sc) {
        if (of(sc) == null || Combat.of(sc) != null) {
            // A combat case writes its own ext (the watched region is the default one).
            return;
        }
        j.key("ext").beginObject().key("pistons").beginObject();
        j.key("watch").beginArray();
        for (int v : WATCH) {
            j.value(v);
        }
        j.endArray();
        j.endObject().endObject();
    }

    static void readHeader(Scenario sc, com.google.gson.JsonObject ext) {
        if (ext.has("pistons")) {
            sc.versionSetup = new Setup();
        }
    }

    // ---- facts ------------------------------------------------------------------------------------

    /**
     * What the client's {@code PistonHandler} / {@code PistonBlock.isMovable} read of each block: air
     * material, strength -1, piston interaction type (0 normal, 1 destroyed, 2 blocks), block entity
     * provider. One line per registered block id.
     */
    static void facts(Consumer<String> sink) {
        Harness.init();
        for (Block b : Block.REGISTRY) {
            Json j = new Json().beginObject();
            j.field("type", "piston_fact");
            j.field("id", Block.getIdByBlock(b));
            j.field("air", b.getMaterial() == Material.AIR);
            j.field("unbreakable", b.getStrength(null, null) == -1.0F);
            j.field("piston", b.getPistonInteractionType());
            j.field("block_entity", b instanceof BlockEntityProvider);
            sink.accept(j.endObject().toString());
        }
    }

    // ---- cases ------------------------------------------------------------------------------------

    static void addEvent(Scenario sc, int tick, Scenario.Event e) {
        Scenario.Tick tk = sc.ticks.get(tick);
        List<Scenario.Event> events = new ArrayList<>(tk.events());
        events.add(e);
        sc.ticks.set(tick, new Scenario.Tick(tk.keys(), tk.yaw(), tk.pitch(), List.copyOf(events)));
    }

    private static Scenario piston(String name) {
        Scenario sc = new Scenario(name).fill(-8, 62, -8, 8, 63, 8, Blocks.STONE, 0);
        sc.versionSetup = new Setup();
        return sc;
    }

    static void extend(Scenario sc, int tick, int x, int y, int z, int facing, boolean sticky) {
        addEvent(sc, tick, new BlockAction(x, y, z, 0, facing, sticky ? STICKY_PISTON : Blocks.PISTON));
    }

    static void retract(Scenario sc, int tick, int x, int y, int z, int facing, boolean sticky) {
        int block = sticky ? STICKY_PISTON : Blocks.PISTON;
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
        l.addAll(selfColliding());
        l.addAll(sharedBoundsKinds());
        return l;
    }

    /**
     * Every stairs, fence and pane block (their moving boxes come from the block's shared bounds),
     * each pushed east by its own piston in lanes beside the player, pulled back by the sticky ones,
     * while the player walks along the lanes' end.
     */
    static List<Scenario> sharedBoundsKinds() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        int[][] groups = {
                {53, 67, 108, 109, 114, 128, 134, 135, 136},
                {156, 163, 164, 180, 85, 113, 188, 189, 190},
                {191, 192, 101, 102, 160, 44, 126, 182, 96}};
        for (int g = 0; g < groups.length; g++) {
            Scenario sc = piston("shared_bounds_kinds_" + g)
                    .desc("stairs, fences, panes, slabs and trapdoors pushed east in lanes and pulled back; the player walks past")
                    .spawn(-1.5, 64, -5.5, 0, 0).run(3, 0).run(40, FORWARD, 0, 0);
            for (int k = 0; k < groups[g].length; k++) {
                int z = -5 + k;
                boolean sticky = k % 2 == 0;
                sc.block(-6, 64, z, sticky ? STICKY_PISTON : Blocks.PISTON, EAST);
                // Stairs facings and halves, slab halves, trapdoor states vary by lane.
                sc.block(-5, 64, z, groups[g][k], (k * 5 + g) & 7);
                extend(sc, 3 + (k % 3), -6, 64, z, EAST, sticky);
                retract(sc, 16 + (k % 3), -6, 64, z, EAST, sticky);
            }
            l.add(sc);
        }
        return l;
    }

    /**
     * Slime structures whose sticky branches run forward into blocks the push already holds (the
     * handler moves the branch in front of them: {@code setMovedBlocks}), pushed and pulled by a
     * sticky piston facing east, up and north, next to the player.
     */
    static List<Scenario> selfColliding() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        int s = Blocks.SLIME, b = Blocks.STONE, sp = STICKY_PISTON;
        // Cells (forward, first side axis, second side axis) from the piston base, and the block.
        int[][] push = {{1, 0, 0, s}, {1, 1, 0, b}, {2, 1, 0, s}, {1, 0, 1, s}, {1, 1, 1, b}, {2, 1, 1, b}};
        int[][] pull = {{2, 0, 0, s}, {2, 1, 0, s}, {2, 0, 1, s}, {3, 0, 1, s}, {2, 1, 1, b}, {3, 1, 1, s}};
        // facing, base, forward / side / side vectors
        int[][][] rows = {
                {{EAST}, {-6, 64, -3}, {1, 0, 0}, {0, 1, 0}, {0, 0, 1}},
                {{UP}, {-3, 63, -4}, {0, 1, 0}, {1, 0, 0}, {0, 0, 1}},
                {{NORTH}, {3, 64, 4}, {0, 0, -1}, {0, 1, 0}, {1, 0, 0}}};
        String[] names = {"east", "up", "north"};
        for (int r = 0; r < rows.length; r++) {
            int f = rows[r][0][0];
            int[] base = rows[r][1], fw = rows[r][2], u = rows[r][3], v = rows[r][4];
            for (boolean pulled : new boolean[] {false, true}) {
                Scenario sc = piston("self_colliding_" + (pulled ? "pull_" : "push_") + names[r])
                        .desc("a slime structure whose sticky branch runs into blocks already moved, "
                                + (pulled ? "pulled, pushed and pulled again" : "pushed, pulled and pushed again"))
                        .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(40, 0);
                sc.block(base[0], base[1], base[2], sp, f | (pulled ? 8 : 0));
                if (pulled) {
                    sc.block(base[0] + fw[0], base[1] + fw[1], base[2] + fw[2], Blocks.PISTON_HEAD, f | 8);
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
        return l;
    }

    static List<Scenario> all() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        int pi = Blocks.PISTON, sp = STICKY_PISTON;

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
                        .block(px, 64, pz, sticky ? sp : pi, f).block(px + o[0], 64, pz + o[2], Blocks.STONE, 0)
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
        Scenario wall = piston("piston_squeeze_wall").block(-2, 64, 0, pi, EAST).block(-1, 64, 0, Blocks.STONE, 0)
                .fill(1, 64, -1, 1, 66, 1, Blocks.STONE, 0)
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
        Scenario slimeUp = piston("slime_launch_up").block(0, 62, 0, pi, UP).block(0, 63, 0, Blocks.SLIME, 0)
                .desc("a piston pushes the slime block the player stands on: velocity y = 1")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(60, 0);
        extend(slimeUp, 3, 0, 62, 0, UP, false);
        l.add(slimeUp);
        Scenario slimeEast = piston("slime_launch_east").block(-2, 64, 0, pi, EAST).block(-1, 64, 0, Blocks.SLIME, 0)
                .desc("a slime block pushed east into the player: velocity x = 1")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(40, 0);
        extend(slimeEast, 3, -2, 64, 0, EAST, false);
        l.add(slimeEast);
        Scenario chain = piston("slime_chain_sticky").block(0, 61, 0, sp, UP).block(0, 60, 0, Blocks.STONE, 0)
                .fill(0, 62, 0, 0, 63, 0, Blocks.SLIME, 0).block(-1, 63, 0, Blocks.PLANKS, 0).block(0, 63, 1, Blocks.GLASS, 0)
                .desc("a sticky piston moves two slime blocks with the ground blocks they drag; it retracts and pulls them back")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(50, 0);
        extend(chain, 3, 0, 61, 0, UP, true);
        retract(chain, 25, 0, 61, 0, UP, true);
        l.add(chain);
        // Fast retract and sticky pulls.
        Scenario fast = piston("retract_during_extend").block(0, 63, 0, sp, UP).block(-2, 64, 0, pi, EAST).block(-1, 64, 0, Blocks.STONE, 0)
                .desc("retract actions one tick after the extend: the moving head is finished, the sticky one pulls")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(30, 0);
        extend(fast, 3, 0, 63, 0, UP, true);
        retract(fast, 4, 0, 63, 0, UP, true);
        extend(fast, 10, -2, 64, 0, EAST, false);
        retract(fast, 11, -2, 64, 0, EAST, false);
        l.add(fast);
        Scenario pull = piston("sticky_pull_under_feet").fill(-1, 62, -1, 1, 62, 1, Blocks.AIR, 0).block(1, 63, 0, Blocks.AIR, 0)
                .block(-2, 63, 0, sp, EAST | 8).block(-1, 63, 0, Blocks.PISTON_HEAD, EAST | 8).block(0, 63, 0, Blocks.STONE, 0)
                .desc("an extended sticky piston pulls the block the player stands on away; the player falls")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(40, 0);
        retract(pull, 3, -2, 63, 0, EAST, true);
        l.add(pull);
        // The server overwrites a moving block, and echoes the client's own changes.
        Scenario over = piston("server_overwrites_moving").block(0, 63, 0, pi, UP).block(-2, 64, 0, pi, EAST).block(-1, 64, 0, Blocks.STONE, 0)
                .desc("block updates arrive over moving blocks: a different block ends the move, the same state is a no-op")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(30, 0);
        extend(over, 3, 0, 63, 0, UP, false);
        addEvent(over, 4, new BlockChange(0, 64, 0, Blocks.PISTON_HEAD << 4 | UP));
        extend(over, 12, -2, 64, 0, EAST, false);
        addEvent(over, 13, new BlockChange(0, 64, 0, MOVING << 4 | EAST));
        addEvent(over, 13, new BlockChange(-2, 64, 0, pi << 4 | EAST | 8));
        addEvent(over, 15, new BlockChange(0, 64, 0, Blocks.STONE << 4));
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
                .block(0, 63, -3, pi, UP).fill(0, 64, -3, 0, 76, -3, Blocks.STONE, 0)
                .desc("obsidian and a 13-block column cannot be pushed: nothing moves")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(15, 0);
        extend(obs, 3, -2, 64, 0, EAST, false);
        extend(obs, 5, 0, 63, -3, UP, false);
        l.add(obs);
        Scenario limit = piston("push_limit_12").block(0, 63, 0, pi, UP).block(1, 63, 0, pi, UP).fill(1, 64, 0, 1, 75, 0, Blocks.STONE, 0)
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
        Scenario web = piston("piston_in_web").block(-2, 64, 0, pi, EAST).block(-1, 64, 0, Blocks.STONE, 0).block(0, 65, 0, Blocks.WEB, 0)
                .desc("a player in a cobweb is pushed (the web scales the push move)")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(20, 0);
        extend(web, 5, -2, 64, 0, EAST, false);
        l.add(web);
        Scenario two = piston("two_pistons_one_tick").block(0, 63, 0, pi, UP).block(-2, 64, 0, pi, EAST).block(-1, 64, 0, Blocks.STONE, 0)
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
        // The crosshair on a static piston head (its plate bounds stay in the shared head block)
        // while a moving head pushes the player: one case per facing of the static head.
        String[] fn = {"down", "up", "north", "south", "west", "east"};
        for (int f = 0; f < 6; f++) {
            int[] o = OFFSET[f];
            int hx = 1, hy = 65, hz = 2;
            Scenario hh = piston("head_bounds_history_" + fn[f]).block(hx - o[0], hy - o[1], hz - o[2], pi, f | 8)
                    .block(hx, hy, hz, Blocks.PISTON_HEAD, f).block(0, 63, 0, pi, UP).block(-2, 64, 0, pi, EAST)
                    .desc("the player looks at a static " + fn[f] + " piston head while moving heads push it")
                    .spawn(0.5, 64, 0.5, 0, 0).run(3, 0, -30, 20).run(30, 0, -30, 20);
            extend(hh, 3, 0, 63, 0, UP, false);
            extend(hh, 12, -2, 64, 0, EAST, false);
            retract(hh, 20, 0, 63, 0, UP, false);
            l.add(hh);
        }
        // A second retract packet at the block a sticky piston just pulled: the new block entity
        // replaces the pulled one, which stays in the tick list and takes the new one with it
        // (an orphan moving-piston block is left). The player walks into the spot.
        Scenario rr = piston("piston_replaced_block_entity").block(-3, 64, 0, STICKY_PISTON, EAST | 8)
                .block(-2, 64, 0, Blocks.PISTON_HEAD, EAST | 8).block(-1, 64, 0, STICKY_PISTON, EAST)
                .desc("a retract packet at the position a sticky piston just pulled a sticky piston into")
                .spawn(0.5, 64, 0.5, 90, 0).run(3, 0).run(20, FORWARD);
        retract(rr, 3, -3, 64, 0, EAST, true);
        addEvent(rr, 3, new BlockAction(-2, 64, 0, 1, EAST, STICKY_PISTON));
        l.add(rr);
        // The lab layouts (lab/pistons.sh) as oracle cases: clocked pistons, 30 ticks extended and
        // 30 retracted, the player walking, sprinting or jumping as the lab probe does.
        for (int mode = 0; mode < 2; mode++) {
            int keys = mode == 0 ? FORWARD : FORWARD | SPRINT;
            Scenario row = piston("lab_row_" + (mode == 0 ? "walk" : "sprint")).fill(-4, 63, 0, 5, 63, 0, pi, UP)
                    .desc("the player " + (mode == 0 ? "walks" : "sprints") + " across a row of 10 clocked pistons facing up, turning back every 40 ticks")
                    .spawn(-4.5, 64, 0.5, -90, 0).run(10, 0).run(40, keys, -90, 0).run(40, keys, 90, 0).run(40, keys, -90, 0).run(40, keys, 90, 0);
            for (int t = 15; t < 140; t += 60) {
                for (int x = -4; x <= 5; x++) {
                    extend(row, t, x, 63, 0, UP, false);
                    retract(row, t + 30, x, 63, 0, UP, false);
                }
            }
            l.add(row);
        }
        Scenario sj = piston("lab_slime_jump").block(0, 63, 0, sp, UP).block(0, 64, 0, Blocks.SLIME, 0)
                .desc("the player holds jump on a slime block on a clocked sticky piston facing up")
                .spawn(0.5, 65, 0.5, 0, 0).run(10, 0).run(190, JUMP);
        for (int t = 15; t < 160; t += 60) {
            extend(sj, t, 0, 63, 0, UP, true);
            retract(sj, t + 30, 0, 63, 0, UP, true);
        }
        l.add(sj);
        Scenario sk = piston("lab_sticky_pull").block(1, 63, 0, Blocks.AIR, 0)
                .block(-2, 63, 0, sp, EAST | 8).block(-1, 63, 0, Blocks.PISTON_HEAD, EAST | 8).block(0, 63, 0, Blocks.STONE, 0)
                .desc("the player stands on a block a clocked sticky piston pulls away and pushes back")
                .spawn(0.5, 64, 0.5, 90, 0).run(10, 0).run(190, 0);
        for (int t = 15; t < 160; t += 60) {
            retract(sk, t, -2, 63, 0, EAST, true);
            extend(sk, t + 30, -2, 63, 0, EAST, true);
        }
        l.add(sk);
        // Non-full blocks pushed into the player (their moving box comes from the block's bounds).
        int[][] nonFull = {{Blocks.STONE_SLAB, 0}, {Blocks.STONE_SLAB, 8}, {Blocks.OAK_STAIRS, 1}, {Blocks.FENCE, 0},
                {Blocks.COBBLESTONE_WALL, 0}, {Blocks.SNOW_LAYER, 3}, {Blocks.TRAPDOOR, 4}, {Blocks.SOUL_SAND, 0}};
        for (int[] nb : nonFull) {
            Scenario nf = piston("push_non_full_" + nb[0] + "_" + nb[1]).block(-2, 64, 0, pi, EAST).block(-1, 64, 0, nb[0], nb[1])
                    .block(0, 63, 0, pi, UP).block(0, 64, 0, Blocks.AIR, 0).block(2, 64, 0, Blocks.STONE_SLAB, 0)
                    .desc("a piston pushes a non-full block (" + nb[0] + ":" + nb[1] + ") into the player; a slab stands nearby")
                    .spawn(0.5, 64, 0.5, 90, 0).run(3, 0).run(25, FORWARD);
            extend(nf, 3, -2, 64, 0, EAST, false);
            l.add(nf);
        }
        // The crosshair ray passes stairs (facing and half by meta): the shared stairs bounds keep
        // the sub-cube of its last pass, which then is the box of stairs pushed into the player
        // (standing where some sub-cubes miss it).
        for (int meta = 0; meta < 5; meta++) {
            Scenario st = piston("push_stairs_after_ray_" + meta).block(-2, 64, 0, pi, EAST).block(-1, 64, 0, Blocks.OAK_STAIRS, 0)
                    .block(0, 63, 0, pi, UP).block(0, 64, 0, Blocks.AIR, 0).block(-1, 65, 0, Blocks.OAK_STAIRS, meta)
                    .desc("the crosshair ray passes stairs (meta " + meta + ") above a piston that pushes stairs into the player")
                    .spawn(0.5, 64, 0.85, 90, 0).run(3, 0).run(25, FORWARD);
            extend(st, 3, -2, 64, 0, EAST, false);
            l.add(st);
        }
        return l;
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
        sc.fill(-8, 60, -8, 8, 63, 8, Blocks.STONE, 0);
        Setup s = new Setup();
        s.driver = new Driver(seed, index);
        sc.versionSetup = s;
        int[][] palette = {{Blocks.STONE, 0}, {Blocks.PLANKS, 0}, {Blocks.GLASS, 0}, {Blocks.SLIME, 0}, {Blocks.SLIME, 0},
                {49, 0}, {31, 1}, {Blocks.DIRT, 0},
                // Blocks that are not full cubes (their moving box comes from the block's bounds).
                {Blocks.STONE_SLAB, 0}, {Blocks.STONE_SLAB, 8}, {Blocks.OAK_STAIRS, x.range(0, 7)}, {Blocks.FENCE, 0},
                {Blocks.COBBLESTONE_WALL, 0}, {Blocks.GLASS_PANE, 0}, {Blocks.SNOW_LAYER, x.range(0, 7)}, {Blocks.CARPET, 0},
                {Blocks.SOUL_SAND, 0}, {Blocks.TRAPDOOR, x.range(0, 15)}, {Blocks.FARMLAND, 0}, {Blocks.IRON_BARS, 0}};
        // A quarter of the cases also push non-full blocks (the client model ends those cases
        // where such a block moves near the player).
        boolean nonFullCase = x.chance(0.25);
        if (x.chance(0.5)) {
            // A fully extended piston with its head near the player (the crosshair may pass it).
            int f = x.nextInt(6);
            int[] o = OFFSET[f];
            int hx = x.range(-2, 2), hy = 64 + x.range(0, 2), hz = x.range(-2, 2);
            if (Math.abs(hx) + Math.abs(hz) >= 2) {
                sc.block(hx - o[0], hy - o[1], hz - o[2], x.chance(0.5) ? STICKY_PISTON : Blocks.PISTON, f | 8);
                sc.block(hx, hy, hz, Blocks.PISTON_HEAD, f | (x.chance(0.5) ? 8 : 0));
            }
        }
        int walls = x.range(0, 4);
        for (int i = 0; i < walls; i++) {
            int wx = x.range(-3, 3), wz = x.range(-3, 3);
            if (Math.abs(wx) + Math.abs(wz) < 2) {
                continue;
            }
            sc.fill(wx, 64, wz, wx, 64 + x.range(0, 2), wz, Blocks.STONE, 0);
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
            sc.block(bx, by, bz, sticky ? STICKY_PISTON : Blocks.PISTON, facing);
            for (int k = 1; k <= between; k++) {
                int[] p = palette[x.nextInt(nonFullCase ? palette.length : 8)];
                sc.block(bx + o[0] * k, by + o[1] * k, bz + o[2] * k, p[0], p[1]);
            }
            // The cells the head and the pushed blocks move into are cleared.
            for (int k = between + 1; k <= between + 2; k++) {
                int cx = bx + o[0] * k, cy = by + o[1] * k, cz = bz + o[2] * k;
                if (cy >= 64 && !used.contains(Scenario.posKey(cx, cy, cz))) {
                    sc.block(cx, cy, cz, Blocks.AIR, 0);
                }
            }
            s.driver.pistons.add(new int[] {bx, by, bz, facing, sticky ? 1 : 0});
        }
        double px = 0.5 + (x.nextDouble() - 0.5) * 0.8, pz = 0.5 + (x.nextDouble() - 0.5) * 0.8;
        sc.spawn(px, 64, pz, (float) (x.nextDouble() * 360.0 - 180.0), 0);
        sc.fill(0, 64, 0, 0, 65, 0, Blocks.AIR, 0);
        int[] keySets = {0, 0, FORWARD, JUMP, SNEAK, FORWARD | JUMP, FORWARD | SPRINT, BACK, LEFT, RIGHT | JUMP, SNEAK | FORWARD};
        int t = 0;
        while (t < ticks) {
            int len = Math.min(ticks - t, x.range(2, 12));
            float yaw = (float) (x.nextDouble() * 360.0 - 180.0);
            // Looking down at the blocks around sometimes: the crosshair ray passes heads too.
            float pitch = x.chance(0.5) ? 0 : (float) (x.nextDouble() * 120.0 - 60.0);
            sc.run(len, keySets[x.nextInt(keySets.length)], yaw, pitch);
            t += len;
        }
        return sc;
    }
}
