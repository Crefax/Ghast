package ghast.oracle.modern;

import ghast.oracle.Io;
import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import io.netty.buffer.ByteBufUtil;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.RegistryFriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.Packet;
import net.minecraft.network.protocol.game.ClientGamePacketListener;
import net.minecraft.network.protocol.game.ClientboundAddEntityPacket;
import net.minecraft.network.protocol.game.ClientboundEntityPositionSyncPacket;
import net.minecraft.network.protocol.game.ClientboundMoveEntityPacket;
import net.minecraft.network.protocol.game.ClientboundSetEntityMotionPacket;
import net.minecraft.network.protocol.game.ClientboundTeleportEntityPacket;
import net.minecraft.network.protocol.game.VecDeltaCodec;
import net.minecraft.resources.Identifier;
import net.minecraft.util.Mth;
import net.minecraft.world.entity.EntityType;
import net.minecraft.world.entity.PositionMoveRotation;
import net.minecraft.world.phys.Vec3;

import java.io.IOException;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Set;
import java.util.UUID;
import java.util.function.Consumer;

import static ghast.oracle.Scenario.FORWARD;
import static ghast.oracle.Scenario.JUMP;
import static ghast.oracle.Scenario.LEFT;
import static ghast.oracle.Scenario.RIGHT;
import static ghast.oracle.Scenario.SPRINT;

/**
 * The state of an unridden mount at the boarding when the server moved it before (added for ghast
 * 0.5.2): the lab's "it wandered" finding. A watched mob's client copy keeps a motion of its own
 * between the server's packets: the add-entity packet's motion and every set-entity-motion set it,
 * a teleport sets it to the packet's delta, {@code LivingEntity.aiStep} slows it by 0.98 on each
 * tick without a running interpolation and cuts components under 0.003, and the local player's
 * box pushes it ({@code pushEntities} -> {@code Entity.push}). The ridden mount starts its first
 * tick from that motion and from the last position packet's ground flag.
 *
 * <p>The server side is generated the way {@code ServerEntity.sendChanges} sends a wandering mob:
 * every third tick (update interval 3) a set-entity-motion when the motion changed by more than
 * 1e-7 (or became zero), then a relative move / rotation from its {@link VecDeltaCodec}, or an
 * entity-position-sync when its ground flag changed or after 400 ticks. A standing mob's motion is
 * the server's gravity step (0, -0.0784, 0), as its add-entity packet carries it.
 *
 * <p>Not here (not modelled by ghast): an unridden strider in lava ({@code Strider.floatStrider} on the
 * client copy sets its ground flag on the surface and lifts its motion below it) and the currents of
 * flowing water or lava on an unridden mount ({@code Entity.updateFluidInteraction}).
 *
 * <p>The same {@code entity_packet} event replays ghast-client recordings of riding sessions
 * ({@code oracle/run.sh replay --in}): the vehicles' packets as the client got them, with the
 * player's entity id as the harness's.
 *
 * <p>Every input is a real packet, built here and written as its wire bytes into the event
 * ({@code entity_packet}: the packet's name and hex body), so replays feed the same bytes.
 * {@code mounts_wander.jsonl.gz} and {@code mounts_board_yaw.jsonl.gz} ({@link #yawCases}: finding D, the
 * rider's yaw past +-180 while the mount or boat still interpolates; commands {@code mounts-wander},
 * {@code mounts-board-yaw}) and {@code mounts-wander-fuzz [--seed N] [--count N]
 * [--ticks N]} (into {@code cache/<version>/fuzz-mounts-wander/}). Replayed through the engine only
 * (the motion is the client's state of an entity the physics replay does not track).
 */
final class MountsWander {
    private MountsWander() {}

    static final int MOUNT = Mounts.MOUNT;
    static final int ME = Harness.PLAYER_ENTITY_ID;
    /** A standing mob's server motion: one gravity step on the ground ({@code (0 - 0.08) * 0.98}). */
    static final double REST_Y = -0.0784000015258789;

    /** A clientbound entity packet as wire bytes: {@code name} is the vanilla packet name. */
    record EntityPacket(String name, String hex) implements Scenario.VersionEvent {}

    private static int s(String spec) {
        return States.id(spec);
    }

    private static void addEvent(Scenario sc, int tick, Scenario.Event e) {
        MountsSteer.addEvent(sc, tick, e);
    }

    // ---- packets ----------------------------------------------------------------------------------

    private static EntityPacket packet(String name, Consumer<RegistryFriendlyByteBuf> body) {
        RegistryFriendlyByteBuf b = Harness.buf();
        body.accept(b);
        byte[] bytes = new byte[b.readableBytes()];
        b.getBytes(b.readerIndex(), bytes);
        return new EntityPacket(name, ByteBufUtil.hexDump(bytes));
    }

    private static <P extends Packet<?>> EntityPacket encoded(String name, StreamCodec<? super RegistryFriendlyByteBuf, P> codec, P p) {
        return packet(name, b -> codec.encode(b, p));
    }

    static EntityPacket addEntity(int id, String type, Vec3 pos, float yaw, Vec3 motion) {
        EntityType<?> t = BuiltInRegistries.ENTITY_TYPE.getOptional(Identifier.withDefaultNamespace(type))
                .orElseThrow(() -> new IllegalArgumentException("entity " + type));
        return encoded("add_entity", ClientboundAddEntityPacket.STREAM_CODEC,
                new ClientboundAddEntityPacket(id, new UUID(0x656e74L, id), pos.x, pos.y, pos.z, 0.0F, yaw, t, 0, motion, yaw));
    }

    static EntityPacket motion(int id, Vec3 v) {
        return encoded("set_entity_motion", ClientboundSetEntityMotionPacket.STREAM_CODEC, new ClientboundSetEntityMotionPacket(id, v));
    }

    static EntityPacket move(int id, boolean pos, long xa, long ya, long za, boolean rot, byte yRot, byte xRot, boolean ground) {
        String name = pos && rot ? "move_entity_pos_rot" : pos ? "move_entity_pos" : "move_entity_rot";
        return packet(name, b -> Compat.writeMoveEntity(b, id, pos, (short) xa, (short) ya, (short) za, rot, yRot, xRot, ground));
    }

    static EntityPacket sync(int id, Vec3 pos, Vec3 motion, float yaw, boolean ground) {
        return encoded("entity_position_sync", ClientboundEntityPositionSyncPacket.STREAM_CODEC,
                Compat.positionSyncPacket(id, pos, motion, yaw, 0.0F, yaw, ground));
    }

    static EntityPacket teleport(int id, Vec3 pos, Vec3 delta, float yaw, boolean ground) {
        return encoded("teleport_entity", ClientboundTeleportEntityPacket.STREAM_CODEC,
                new ClientboundTeleportEntityPacket(id, new PositionMoveRotation(pos, delta, yaw, 0.0F), Set.of(), ground));
    }

    // ---- the server's copy of a wandering mob ------------------------------------------------------

    /** {@code ServerEntity} of one mob: what it sent, and the mob's own state. */
    static final class Server {
        final int id;
        Vec3 pos;
        Vec3 motion;
        float yaw;
        boolean ground;
        final VecDeltaCodec codec = new VecDeltaCodec();
        Vec3 lastMotion;
        byte lastYRot;
        int tickCount;
        int teleportDelay;
        boolean wasOnGround;

        Server(int id, Vec3 pos, Vec3 motion, float yaw, boolean ground, int phase) {
            this.id = id;
            this.pos = pos;
            this.motion = motion;
            this.yaw = yaw;
            this.ground = ground;
            this.codec.setBase(pos);
            this.lastMotion = motion;
            this.lastYRot = Mth.packDegrees(yaw);
            this.tickCount = phase;
            this.wasOnGround = ground;
        }

        /** {@code ServerEntity.sendChanges} after the mob's tick: the packets of this server tick. */
        void send(Scenario sc, int tick) {
            if (tickCount++ % 3 != 0) {
                return;
            }
            byte yRot = Mth.packDegrees(yaw);
            boolean rot = Math.abs(yRot - lastYRot) >= 1;
            teleportDelay++;
            boolean changed = codec.delta(pos).lengthSqr() >= 7.6293945E-6F;
            boolean p = changed || tickCount % 60 == 0;
            long xa = codec.encodeX(pos), ya = codec.encodeY(pos), za = codec.encodeZ(pos);
            boolean tooBig = xa < -32768L || xa > 32767L || ya < -32768L || ya > 32767L || za < -32768L || za > 32767L;
            EntityPacket position = null;
            boolean sentPos = false, sentRot = false;
            if (tooBig || teleportDelay > 400 || wasOnGround != ground) {
                wasOnGround = ground;
                teleportDelay = 0;
                position = sync(id, pos, motion, yaw, ground);
                sentPos = sentRot = true;
            } else if (!p || !rot) {
                if (p) {
                    position = move(id, true, xa, ya, za, false, yRot, (byte) 0, ground);
                    sentPos = true;
                } else if (rot) {
                    position = move(id, false, 0, 0, 0, true, yRot, (byte) 0, ground);
                    sentRot = true;
                }
            } else {
                position = move(id, true, xa, ya, za, true, yRot, (byte) 0, ground);
                sentPos = sentRot = true;
            }
            double diff = motion.distanceToSqr(lastMotion);
            if (diff > 1.0E-7 || diff > 0.0 && motion.lengthSqr() == 0.0) {
                lastMotion = motion;
                addEvent(sc, tick, motion(id, motion));
            }
            if (position != null) {
                addEvent(sc, tick, position);
            }
            if (sentPos) {
                codec.setBase(pos);
            }
            if (sentRot) {
                lastYRot = yRot;
            }
        }
    }

    /** Where a kind stands and how it moves on its own. */
    private record Kind(String type, String world, double y, boolean ground, double vy) {}

    private static final Kind[] KINDS = {
        new Kind("horse", "flat", 64, true, REST_Y),
        new Kind("camel", "flat", 64, true, REST_Y),
        new Kind("pig", "flat", 64, true, REST_Y),
        new Kind("strider", "flat", 64, true, REST_Y),
        new Kind("happy_ghast", "flat", 66, false, 0.0),
        new Kind("nautilus", "sea", 57, false, -0.005),
        new Kind("donkey", "flat", 64, true, REST_Y),
    };

    private static Scenario world(String name, String world) {
        Scenario sc = new Scenario(name).fill(-32, 63, -32, 32, 63, 32, s("stone"), 0);
        return switch (world) {
            case "sea" -> sc.fill(-24, 49, -24, 24, 49, 24, s("stone"), 0).fill(-24, 50, -24, 24, 63, 24, s("water"), 0);
            case "pond" -> sc.fill(-8, 58, -8, 8, 58, 8, s("stone"), 0).fill(-8, 59, -8, 8, 63, 8, s("water"), 0);
            default -> sc;
        };
    }

    /** The saddle, harness, tame flags, stick and game time a kind needs to be ridden. */
    private static void rideable(Scenario sc, String type) {
        if (type.endsWith("_boat")) {
            return;
        }
        switch (type) {
            case "happy_ghast" -> addEvent(sc, 0, new Mounts.Equip(MOUNT, "body", "white_harness"));
            case "nautilus" -> {
                addEvent(sc, 0, new MountsFly.TameFlags(MOUNT, MountsFly.TAME));
                addEvent(sc, 0, new Mounts.Equip(MOUNT, "saddle", "saddle"));
            }
            case "horse", "donkey" -> {
                addEvent(sc, 0, new Mounts.HorseFlags(MOUNT, 2));
                addEvent(sc, 0, new Mounts.Equip(MOUNT, "saddle", "saddle"));
            }
            default -> addEvent(sc, 0, new Mounts.Equip(MOUNT, "saddle", "saddle"));
        }
        if (type.equals("camel")) {
            addEvent(sc, 0, new MountsCamel.GameTime(MountsCamel.START));
        }
        if (type.equals("pig") || type.equals("strider")) {
            addEvent(sc, 0, new Mounts.Hand(type.equals("pig") ? MountsSteer.CARROT : MountsSteer.FUNGUS));
        }
    }

    /** A grid position (1/4096) near {@code (x, z)}: the add-entity packet's doubles are exact. */
    private static double grid(double v) {
        return Math.round(v * 4096.0) / 4096.0;
    }

    /**
     * One case: the mount of {@code k} spawned with {@code spawnMotion}; the server walks it from
     * tick {@code from} to {@code to} ({@code speed} blocks per tick, turning {@code turn} degrees
     * per tick), stopping with {@code stopMotion}; a teleport with {@code teleportDelta} at
     * {@code teleportAt} (-1: none); the player stands at {@code (px, pz)} and walks
     * {@code walk} ticks toward the mount (pushes when they touch); boarded at {@code board}, then
     * ridden with {@code keys} for {@code after} ticks.
     */
    static Scenario wander(String name, Kind k, Rng r, int from, int to, double speed, float turn, Vec3 spawnMotion, Vec3 stopMotion,
            int teleportAt, Vec3 teleportDelta, double px, double pz, int walk, int board, int keys, int after, float rideYaw) {
        return wander(name, k, r, from, to, speed, turn, spawnMotion, stopMotion, teleportAt, teleportDelta, px, pz, walk, board, keys, after,
                rideYaw, 0, false);
    }

    /**
     * {@link #wander} with the player's look before the boarding unwrapped by {@code turns} full
     * turns (the same direction, a yaw past +-180), and with {@code sendAtBoard} the server's move
     * packet in the boarding tick itself (before the set-passengers: the mount still interpolates
     * when the player starts steering).
     */
    static Scenario wander(String name, Kind k, Rng r, int from, int to, double speed, float turn, Vec3 spawnMotion, Vec3 stopMotion,
            int teleportAt, Vec3 teleportDelta, double px, double pz, int walk, int board, int keys, int after, float rideYaw, int turns,
            boolean sendAtBoard) {
        return wander(name, k, r, from, to, speed, turn, spawnMotion, stopMotion, teleportAt, teleportDelta, px, pz, walk, board, keys, after,
                rideYaw, turns, sendAtBoard, false);
    }

    /**
     * {@link #wander} with {@code ridden}: the server's packets of the mount after the boarding
     * (in the boarding tick and while the player steers it).
     */
    static Scenario wander(String name, Kind k, Rng r, int from, int to, double speed, float turn, Vec3 spawnMotion, Vec3 stopMotion,
            int teleportAt, Vec3 teleportDelta, double px, double pz, int walk, int board, int keys, int after, float rideYaw, int turns,
            boolean sendAtBoard, boolean ridden) {
        Scenario sc = world(name, k.world());
        double mx = grid(0.5), mz = grid(0.5), my = k.y();
        float myaw = r.nextInt(360) - 180.0F;
        double py = k.world().equals("sea") ? 59.0 : 64.0;
        float pyaw = (float) Math.toDegrees(Math.atan2(-(mx - px), mz - pz)) + 360.0F * turns;
        sc.desc("a " + k.type() + " the server " + (to > from ? "walks" : "keeps still") + " before the player boards it")
                .spawn(px, py, pz, pyaw, 10.0F);
        sc.run(walk, FORWARD, pyaw, 10.0F);
        sc.run(Math.max(0, board - walk), 0, pyaw, 10.0F);
        sc.run(after, keys, rideYaw, 0.0F);
        int total = sc.ticks.size();
        Ext.setup(sc).entities = new ArrayList<>();
        addEvent(sc, 0, addEntity(MOUNT, k.type(), new Vec3(mx, my, mz), myaw, spawnMotion));
        rideable(sc, k.type());
        int phase = r.nextInt(3);
        if (sendAtBoard) {
            phase = Math.floorMod(1 - board, 3);
        }
        Server s = new Server(MOUNT, new Vec3(mx, my, mz), spawnMotion, myaw, k.ground(), phase);
        for (int t = 1; t < board || sendAtBoard && t == board; t++) {
            if (t == teleportAt) {
                s.pos = new Vec3(grid(s.pos.x + 0.37), s.pos.y, grid(s.pos.z - 0.21));
                s.motion = teleportDelta;
                s.codec.setBase(s.pos);
                addEvent(sc, t, teleport(MOUNT, s.pos, teleportDelta, s.yaw, s.ground));
                continue;
            }
            if (t >= from && t < to) {
                s.yaw += turn;
                double a = Math.toRadians(s.yaw);
                s.motion = new Vec3(-Math.sin(a) * speed, k.vy(), Math.cos(a) * speed);
                double dy = k.ground() ? 0.0 : k.vy();
                s.pos = s.pos.add(s.motion.x, dy, s.motion.z);
            } else if (t == to) {
                s.motion = stopMotion;
            }
            s.send(sc, t);
        }
        addEvent(sc, board, new Ext.Ride(MOUNT, new int[] {ME}));
        if (ridden) {
            // What a server sends of the mount after the boarding (lab, Paper): its motion (it
            // zeroed it, then its own), relative moves of its copy (only the packet base on the
            // client: the player steers it), head rotations, and now and then a new motion
            // (lerpMotion sets the steered mount's motion too).
            addEvent(sc, board, motion(MOUNT, Vec3.ZERO));
            addEvent(sc, board, motion(MOUNT, new Vec3(r.nextDouble() * 0.2 - 0.1, r.nextDouble() * 0.1 - 0.05, r.nextDouble() * 0.2 - 0.1)));
            addEvent(sc, board, move(MOUNT, false, 0, 0, 0, true, (byte) r.nextInt(256), (byte) 0, k.ground()));
            for (int t = board + 1 + r.nextInt(3); t < total; t += 3) {
                if (r.chance(0.3)) {
                    addEvent(sc, t, motion(MOUNT, new Vec3(r.nextDouble() * 0.3 - 0.15, r.nextDouble() * 0.1 - 0.05,
                            r.nextDouble() * 0.3 - 0.15)));
                }
                addEvent(sc, t, move(MOUNT, true, r.nextInt(400) - 200, 0, r.nextInt(400) - 200, true, (byte) r.nextInt(256), (byte) 0,
                        r.chance(0.5)));
                int head = r.nextInt(256);
                addEvent(sc, t, packet("rotate_head", b -> {
                    b.writeVarInt(MOUNT);
                    b.writeByte(head);
                }));
            }
        }
        if (sc.ticks.size() != total) {
            throw new IllegalStateException(name);
        }
        return sc;
    }

    /** A boat on a pond (not a motion type: an unridden boat's client copy has no motion of its own). */
    private static final Kind BOAT = new Kind("oak_boat", "pond", 63.4, false, 0.0);

    /**
     * Finding D: boarding a mount or boat the server moves in the boarding tick (it still
     * interpolates: the first {@code vehicle_move} carries the target), with the rider's yaw unwrapped
     * by full turns, then steering it on: what vanilla sends on the tick the interpolation ends.
     */
    static List<Scenario> yawCases() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        int[] turnsList = {-1, 0, 2};
        List<Kind> kinds = new ArrayList<>(List.of(KINDS));
        kinds.add(BOAT);
        for (Kind k : kinds) {
            int ride = k.type().equals("pig") || k.type().equals("strider") ? 0 : FORWARD;
            if (k == BOAT) {
                ride = FORWARD | LEFT;
            }
            for (int turns : turnsList) {
                Rng r = new Rng((k.type() + turns).hashCode());
                Vec3 still = new Vec3(0, k.vy(), 0);
                l.add(wander(k.type() + "_board_unwrapped_" + (turns < 0 ? "m" : turns == 0 ? "" : "p") + Math.abs(turns), k, r, 2, 40, 0.12, 9.0F,
                        still, still, -1, Vec3.ZERO, -3.5, 0.5, 0, 16, ride, 10, -181.95F + 360.0F * turns, turns, true, turns == 0));
            }
        }
        // The lab's nudged pig: boarded without the stick in the hand while it still moves, the
        // stick selected in the boarding tick or 1 - 2 ticks later (it starts steering then).
        for (String type : new String[] {"pig", "strider"}) {
            Kind k = type.equals("pig") ? KINDS[2] : KINDS[3];
            for (int d = 0; d <= 2; d++) {
                Rng r = new Rng((type + "late" + d).hashCode());
                Vec3 still = new Vec3(0, k.vy(), 0);
                Scenario sc = wander(type + "_board_stick_late_" + d, k, r, 2, 40, 0.15, 6.0F, still, still, -1, Vec3.ZERO, -3.0, 1.5,
                        0, 16, 0, 12, 60.0F, 0, true, true);
                moveHand(sc, 16 + d);
                l.add(sc);
            }
        }
        return l;
    }

    /** Takes the stick out of the hand at the start and puts it there at {@code tick} instead. */
    private static void moveHand(Scenario sc, int tick) {
        Scenario.Tick tk = sc.ticks.get(0);
        List<Scenario.Event> events = new ArrayList<>(tk.events());
        Scenario.Event hand = events.stream().filter(e -> e instanceof Mounts.Hand).findFirst().orElseThrow();
        events.remove(hand);
        sc.ticks.set(0, new Scenario.Tick(tk.keys(), tk.yaw(), tk.pitch(), List.copyOf(events)));
        addEvent(sc, tick, hand);
    }

    static List<Scenario> cases() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        Vec3 rest = new Vec3(0, REST_Y, 0);
        for (Kind k : KINDS) {
            String n = k.type();
            int ride = k.type().equals("pig") || k.type().equals("strider") ? 0 : FORWARD;
            Rng r = new Rng(n.hashCode());
            Vec3 still = new Vec3(0, k.vy(), 0);
            // A: spawned standing (its add-entity carries the gravity step), boarded 12 ticks later.
            l.add(wander(n + "_stood_board", k, r, 0, 0, 0, 0, still, still, -1, Vec3.ZERO, 0.5, 3.5, 0, 12, ride, 12, 180.0F));
            // B: walked by the server, stopped, boarded while the motion still decays.
            l.add(wander(n + "_wandered_board", k, r, 2, 26, 0.11, 7.0F, still, still, -1, Vec3.ZERO, 3.5, 2.5, 0, 34, ride | JUMP, 12,
                    150.0F));
            // B: boarded while it still walks (its last motion and interpolation).
            l.add(wander(n + "_walking_board", k, r, 2, 60, 0.13, -5.0F, rest, rest, -1, Vec3.ZERO, -3.5, 1.5, 0, 22, ride, 12, -330.0F));
            // B: the player walks into it before boarding (pushes on both).
            l.add(wander(n + "_pushed_board", k, r, 0, 0, 0, 0, still, still, -1, Vec3.ZERO, 0.5, -1.4, 6, 16, ride, 12, -10.0F));
            // A teleport with a delta (the motion it sets), boarded soon after.
            l.add(wander(n + "_teleported_board", k, r, 2, 8, 0.1, 3.0F, rest, rest, 12, new Vec3(0.12, 0.0, -0.08), 3.0, -2.0, 0, 15,
                    ride | SPRINT, 12, 450.0F));
        }
        return l;
    }

    /** A randomized case: a random kind, timings, speeds, a push or a teleport, keys after the boarding. */
    static Scenario fuzz(long seed, int index, int ticks) {
        Harness.init();
        Rng r = new Rng(seed * 1_000_003L + index * 7919L + 17);
        Kind k = r.chance(0.1) ? BOAT : KINDS[r.nextInt(KINDS.length)];
        int board = 5 + r.nextInt(Math.max(1, ticks / 2));
        int after = Math.max(5, ticks - board);
        int from = r.nextInt(board);
        int to = from + r.nextInt(board - from + 1);
        double speed = 0.02 + r.nextDouble() * 0.2;
        float turn = (float) (r.nextDouble() * 20.0 - 10.0);
        Vec3 still = new Vec3(0, k.vy(), 0);
        Vec3 spawn = r.chance(0.6) ? still : new Vec3(r.nextDouble() * 0.2 - 0.1, k.vy(), r.nextDouble() * 0.2 - 0.1);
        Vec3 stop = r.chance(0.7) ? still : Vec3.ZERO;
        int teleportAt = r.chance(0.25) ? 1 + r.nextInt(board) : -1;
        Vec3 delta = new Vec3(r.nextDouble() * 0.3 - 0.15, r.chance(0.5) ? 0.0 : r.nextDouble() * 0.2 - 0.1, r.nextDouble() * 0.3 - 0.15);
        boolean push = r.chance(0.35);
        double a = r.nextDouble() * Math.PI * 2;
        double dist = push ? 1.6 + r.nextDouble() * 0.6 : 2.5 + r.nextDouble() * 2.5;
        double px = grid(0.5 + Math.sin(a) * dist), pz = grid(0.5 + Math.cos(a) * dist);
        int walk = push ? Math.min(board, 3 + r.nextInt(8)) : 0;
        int[] keySets = {0, FORWARD, FORWARD | JUMP, FORWARD | SPRINT, FORWARD | LEFT, RIGHT, JUMP};
        int keys = keySets[r.nextInt(keySets.length)];
        if (k.type().equals("pig") || k.type().equals("strider")) {
            keys = 0;
        }
        String name = "fuzz_wander_s" + seed + "_" + index;
        int turns = r.nextInt(7) - 3;
        boolean sendAtBoard = r.chance(0.3);
        boolean ridden = r.chance(0.5);
        Scenario sc = wander(name, k, r, from, to, speed, turn, spawn, stop, teleportAt, delta, px, pz, walk, board, keys, after,
                (float) (r.nextDouble() * 2160.0 - 1080.0), turns, sendAtBoard, ridden);
        sc.description = "randomized: a " + k.type() + " moved by the server, pushed or teleported, then boarded and ridden";
        return sc;
    }

    // ---- events -----------------------------------------------------------------------------------

    static boolean apply(Harness.Run run, Scenario.VersionEvent e) {
        if (!(e instanceof EntityPacket p)) {
            return false;
        }
        RegistryFriendlyByteBuf b = Harness.buf();
        b.writeBytes(ByteBufUtil.decodeHexDump(p.hex()));
        if (p.name().equals("set_passengers")) {
            // Through the ride event (it sets up what boarding shows).
            int vehicle = b.readVarInt();
            int[] passengers = b.readVarIntArray();
            Ext.apply(run, new Ext.Ride(vehicle, passengers));
            return true;
        }
        Packet<ClientGamePacketListener> packet = switch (p.name()) {
            case "add_entity" -> ClientboundAddEntityPacket.STREAM_CODEC.decode(b);
            case "set_entity_motion" -> ClientboundSetEntityMotionPacket.STREAM_CODEC.decode(b);
            case "move_entity_pos" -> ClientboundMoveEntityPacket.Pos.STREAM_CODEC.decode(b);
            case "move_entity_rot" -> ClientboundMoveEntityPacket.Rot.STREAM_CODEC.decode(b);
            case "move_entity_pos_rot" -> ClientboundMoveEntityPacket.PosRot.STREAM_CODEC.decode(b);
            case "entity_position_sync" -> ClientboundEntityPositionSyncPacket.STREAM_CODEC.decode(b);
            case "teleport_entity" -> ClientboundTeleportEntityPacket.STREAM_CODEC.decode(b);
            // ghast-client recordings of riding sessions (the vehicles' other packets).
            case "rotate_head" -> net.minecraft.network.protocol.game.ClientboundRotateHeadPacket.STREAM_CODEC.decode(b);
            case "set_entity_data" -> net.minecraft.network.protocol.game.ClientboundSetEntityDataPacket.STREAM_CODEC.decode(b);
            case "set_equipment" -> net.minecraft.network.protocol.game.ClientboundSetEquipmentPacket.STREAM_CODEC.decode(b);
            case "update_attributes" -> net.minecraft.network.protocol.game.ClientboundUpdateAttributesPacket.STREAM_CODEC.decode(b);
            case "remove_entities" -> net.minecraft.network.protocol.game.ClientboundRemoveEntitiesPacket.STREAM_CODEC.decode(b);
            case "move_vehicle" -> net.minecraft.network.protocol.game.ClientboundMoveVehiclePacket.STREAM_CODEC.decode(b);
            default -> throw new IllegalArgumentException("entity packet " + p.name());
        };
        if (b.readableBytes() != 0) {
            throw new IllegalStateException("unread bytes in " + p.name());
        }
        packet.handle(Harness.listener);
        return true;
    }

    static boolean event(Json j, Scenario.VersionEvent e) {
        if (!(e instanceof EntityPacket p)) {
            return false;
        }
        j.field("type", "entity_packet").field("packet", p.name()).field("hex", p.hex());
        return true;
    }

    static Scenario.VersionEvent read(com.google.gson.JsonObject ev) {
        return new EntityPacket(ev.get("packet").getAsString(), ev.get("hex").getAsString());
    }

    // ---- golden files and commands ------------------------------------------------------------------

    static void writeGolden(Path dir) throws IOException {
        Io.write(dir.resolve("mounts_wander.jsonl.gz"), sink -> Main.runAll(cases(), sink));
        Io.write(dir.resolve("mounts_board_yaw.jsonl.gz"), sink -> Main.runAll(yawCases(), sink));
    }

    static boolean command(String cmd, Io.Args a, Path golden) throws IOException {
        switch (cmd) {
            case "mounts-wander" -> {
                Io.bestCompression = true;
                Io.write(a.path("--out", golden.resolve("mounts_wander.jsonl.gz")), sink -> Main.runAll(cases(), sink));
            }
            case "mounts-board-yaw" -> {
                Io.bestCompression = true;
                Io.write(a.path("--out", golden.resolve("mounts_board_yaw.jsonl.gz")), sink -> Main.runAll(yawCases(), sink));
            }
            case "mounts-wander-fuzz" -> {
                long seed = a.lng("--seed", 1);
                int count = (int) a.lng("--count", 100);
                int ticks = (int) a.lng("--ticks", 120);
                Path out = a.path("--out", Path.of("cache", Main.VERSION, "fuzz-mounts-wander", "mounts_wander_s" + seed + ".jsonl.gz"));
                Io.write(out, sink -> {
                    for (int i = 0; i < count; i++) {
                        Main.run(fuzz(seed, i, ticks), sink);
                    }
                });
            }
            default -> {
                return false;
            }
        }
        return true;
    }
}
