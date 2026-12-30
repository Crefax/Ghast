package ghast.oracle.v1_16_5;

import ghast.oracle.Json;
import ghast.oracle.Scenario;
import net.minecraft.client.network.ClientPlayerEntity;
import net.minecraft.network.Packet;
import net.minecraft.network.PacketByteBuf;
import net.minecraft.network.packet.c2s.play.ClientCommandC2SPacket;
import net.minecraft.network.packet.s2c.play.BlockUpdateS2CPacket;
import net.minecraft.network.packet.s2c.play.EntityTrackerUpdateS2CPacket;
import net.minecraft.util.math.BlockPos;

import java.util.ArrayList;
import java.util.List;
import java.util.function.Consumer;

import static ghast.oracle.Scenario.FORWARD;
import static ghast.oracle.Scenario.JUMP;
import static ghast.oracle.Scenario.LEFT;
import static ghast.oracle.Scenario.SNEAK;

/**
 * Sleeping through the real 1.16.5 client (golden {@code sleep.jsonl.gz}): the server's entity data for
 * our player as {@code LivingEntity.sleep} / {@code wakeUp} make it dirty (pose, index 6, and the
 * sleeping position, index 13, in one packet) through {@code ClientPlayNetworkHandler.onEntityTrackerUpdate}
 * (the pose's {@code calculateDimensions}: the 0.2 × 0.2 box; {@code onTrackedDataSet}:
 * {@code setPositionInBed}), ticks asleep with movement keys held and server velocity, the wake-up
 * (standing pose, no sleeping position, then the server's position packet as
 * {@code ServerPlayerEntity.wakeUp} sends it), the sleep screen's leave-bed packet and the bed broken
 * under the sleeper (block update packets). The same cases as the 1.8.9 / 1.12.2 dumps.
 *
 * <p>What is faked: the sleep screen ({@code MinecraftClient.tick} opens {@code SleepingChatScreen} while
 * the player sleeps; the harness releases every key and keeps the look on ticks that start asleep;
 * after the wake-up the case's keys apply again, as {@code KeyBinding.updatePressedStates} does when the
 * screen closes). The leave-bed button's packet is built as the screen builds it.
 */
final class Sleep {
    private Sleep() {}

    /** The server's entity data: asleep at {@code (x, y, z)} (the bed's head). */
    record Bed(int x, int y, int z) implements Scenario.VersionEvent {}

    /** The server's entity data of the wake-up: standing, no sleeping position. */
    record Wake() implements Scenario.VersionEvent {}

    /** The sleep screen's leave-bed button: the client's STOP_SLEEPING packet. */
    record Leave() implements Scenario.VersionEvent {}

    /** A block update packet (a global block state id). */
    record SetBlock(int x, int y, int z, int state) implements Scenario.VersionEvent {}

    /** The head of every case's bed. */
    static final int BX = 0, BY = 64, BZ = 0;

    /** Entity data serializer ids: optional block position, entity pose. */
    private static final int OPT_BLOCK_POS = 10, POSE = 18;
    /** {@code EntityPose} ordinals. */
    private static final int STANDING = 0, SLEEPING = 2;

    /** Our entity data: the pose (index 6) and the sleeping position (index 13, empty when null). */
    private static void data(int pose, BlockPos bed) {
        PacketByteBuf b = Harness.buf();
        b.writeVarInt(Harness.PLAYER_ENTITY_ID);
        b.writeByte(6);
        b.writeVarInt(POSE);
        b.writeVarInt(pose);
        b.writeByte(13);
        b.writeVarInt(OPT_BLOCK_POS);
        b.writeBoolean(bed != null);
        if (bed != null) {
            b.writeBlockPos(bed);
        }
        b.writeByte(255);
        Harness.net.onEntityTrackerUpdate(Harness.read(new EntityTrackerUpdateS2CPacket(), b));
    }

    /** Applies a sleep event; false for the events the harness itself handles. */
    static boolean apply(Harness.Run run, Scenario.Event e) {
        ClientPlayerEntity p = run.player;
        if (e instanceof Bed b) {
            data(SLEEPING, new BlockPos(b.x(), b.y(), b.z()));
        } else if (e instanceof Wake) {
            data(STANDING, null);
        } else if (e instanceof Leave) {
            Harness.net.sendPacket(new ClientCommandC2SPacket(p, ClientCommandC2SPacket.Mode.STOP_SLEEPING));
        } else if (e instanceof SetBlock s) {
            PacketByteBuf b = Harness.buf();
            b.writeBlockPos(new BlockPos(s.x(), s.y(), s.z()));
            b.writeVarInt(s.state());
            Harness.net.onBlockUpdate(Harness.read(new BlockUpdateS2CPacket(), b));
        } else if (e instanceof Combat.Respawn || e instanceof Combat.Lazy) {
            return Combat.apply(run, e);
        } else {
            return false;
        }
        return true;
    }

    // ---- running and recording ---------------------------------------------------------------------

    /** One case: header, tick 0, then one record per tick. */
    static void run(Scenario sc, Consumer<String> sink) {
        Harness.Run run = new Harness.Run(sc);
        sink.accept(Recorder.header(sc, run, Main.VERSION));
        sink.accept(record(run, null));
        for (Scenario.Tick t : sc.ticks) {
            List<Scenario.Event> rest = new ArrayList<>();
            for (Scenario.Event e : t.events()) {
                // Events in order: ours here, the harness's (velocity, teleport) after them in step().
                if (!apply(run, e)) {
                    rest.add(e);
                }
            }
            ClientPlayerEntity p = run.player;
            // The sleep screen: no keys, no mouse look while it is open.
            boolean screen = p.isSleeping();
            run.step(new Scenario.Tick(screen ? 0 : t.keys(), screen ? p.yaw : t.yaw(), screen ? p.pitch : t.pitch(), rest));
            sink.accept(record(run, t));
        }
        Harness.releaseKeys();
    }

    private static String record(Harness.Run run, Scenario.Tick input) {
        Json j = new Json().beginObject();
        j.field("type", "tick");
        j.field("t", run.tick);
        if (input != null) {
            j.key("input").beginObject();
            j.field("keys", Scenario.keyNames(input.keys()));
            j.fieldF32("yaw", input.yaw());
            j.fieldF32("pitch", input.pitch());
            j.key("events").beginArray();
            for (Scenario.Event e : input.events()) {
                event(j, e);
            }
            j.endArray();
            j.endObject();
        }
        ClientPlayerEntity p = run.player;
        j.key("state");
        Recorder.state(j, p);
        j.key("sleep").beginObject();
        j.field("sleeping", p.isSleeping());
        j.field("timer", p.getSleepTimer());
        j.fieldF32("eye_height", p.getStandingEyeHeight());
        j.fieldF32("width", p.getWidth());
        j.fieldF32("height", p.getHeight());
        j.field("pose", p.getPose().name().toLowerCase());
        j.endObject();
        j.key("packets").beginArray();
        for (Packet<?> pk : Harness.connection.sent) {
            Recorder.packet(j, pk);
        }
        j.endArray();
        Harness.connection.sent.clear();
        return j.endObject().toString();
    }

    private static void event(Json j, Scenario.Event e) {
        j.beginObject();
        if (e instanceof Bed b) {
            j.field("type", "bed").key("pos").beginArray().value(b.x()).value(b.y()).value(b.z()).endArray();
        } else if (e instanceof Wake) {
            j.field("type", "wake");
        } else if (e instanceof Leave) {
            j.field("type", "leave_bed");
        } else if (e instanceof SetBlock s) {
            j.field("type", "block").key("pos").beginArray().value(s.x()).value(s.y()).value(s.z()).endArray();
            j.field("state", s.state());
        } else if (e instanceof Combat.Respawn || e instanceof Combat.Lazy) {
            Combat.event(j, e);
        } else if (e instanceof Scenario.Velocity v) {
            j.field("type", "velocity").field("x", v.x()).field("y", v.y()).field("z", v.z());
        } else if (e instanceof Scenario.Teleport t) {
            j.field("type", "teleport");
            j.key("pos").beginArray().f64(t.x()).f64(t.y()).f64(t.z()).endArray();
            j.fieldF32("yaw", t.yaw()).fieldF32("pitch", t.pitch());
        } else {
            throw new IllegalArgumentException("sleep event " + e);
        }
        j.endObject();
    }

    // ---- cases (the 1.8.9 dump's) ------------------------------------------------------------------

    private static final int[][] DIRS = {{0, 1}, {-1, 0}, {0, -1}, {1, 0}};
    private static final String[] FACINGS = {"south", "west", "north", "east"};

    private static int bed(String facing, String part) {
        return States.id("minecraft:red_bed[facing=" + facing + ",part=" + part + "]");
    }

    /** A stone floor at y 63 and a bed with its head at (BX, BY, BZ) facing {@code f}. */
    private static Scenario world(String name, int f) {
        int[] d = DIRS[f];
        int stone = States.id("minecraft:stone");
        return new Scenario(name)
                .fill(-6, 63, -6, 6, 63, 6, stone)
                .block(BX, BY, BZ, bed(FACINGS[f], "head"))
                .block(BX - d[0], BY, BZ - d[1], bed(FACINGS[f], "foot"))
                .spawn(2.5, 64.0, 2.5, 30.0F, 10.0F);
    }

    /** Walls behind the bed's head (y 64 and 65) and beside it at head height. */
    private static Scenario walls(Scenario sc, int f) {
        int[] d = DIRS[f];
        int stone = States.id("minecraft:stone");
        int wx = BX + d[0], wz = BZ + d[1];
        sc.fill(wx, BY, wz, wx, BY + 1, wz, stone);
        sc.block(BX + d[1], BY + 1, BZ + d[0], stone);
        sc.block(BX - d[1], BY + 1, BZ - d[0], stone);
        return sc;
    }

    private static final int HELD = FORWARD | LEFT | JUMP | SNEAK;
    private static final Scenario.Teleport STAND_UP = new Scenario.Teleport(2.5, 64.1, 2.5, 30.0F, 10.0F);

    /** Asleep at tick 3 with keys held and turning, a server push at tick 10, woken at {@code wake}. */
    private static Scenario sleep(Scenario sc, int wake, boolean push) {
        sc.run(2, 0);
        sc.event(HELD, new Bed(BX, BY, BZ));
        for (int t = 3; t < wake; t++) {
            if (push && t == 10) {
                sc.event(HELD, new Scenario.Velocity(1600, 2400, -1200));
            } else {
                sc.turn(1, HELD, 7.5F, 3.0F);
            }
        }
        sc.event(FORWARD, new Wake(), STAND_UP);
        sc.run(6, FORWARD);
        return sc;
    }

    /** The wake-up animation of our player. */
    private static Combat.Lazy wakeAnimation() {
        return new Combat.Lazy(run -> Combat.animation(2));
    }

    /** The server's position packet of {@link #STAND_UP}, in order with the events of this class. */
    private static Combat.Lazy standUp() {
        return new Combat.Lazy(run -> Combat.position(run, 2.5, 64.1, 2.5, 30.0F, 10.0F));
    }

    static List<Scenario> cases() {
        List<Scenario> l = new ArrayList<>();
        for (int f = 0; f < 4; f++) {
            l.add(sleep(world("sleep_" + FACINGS[f], f), 24, true).desc("asleep facing " + FACINGS[f] + ", keys held, a push"));
            l.add(sleep(walls(world("sleep_walled_" + FACINGS[f], f), f), 24, true)
                    .desc("asleep facing " + FACINGS[f] + " against walls at head height"));
        }
        Scenario leave = world("sleep_leave", 0);
        leave.run(2, 0).event(HELD, new Bed(BX, BY, BZ)).run(8, HELD).event(HELD, new Leave()).run(2, HELD);
        leave.event(0, new Wake(), STAND_UP).run(4, FORWARD);
        l.add(leave.desc("leave bed: STOP_SLEEPING, the server wakes two ticks later"));
        Scenario broken = walls(world("sleep_bed_broken", 2), 2);
        int[] d = DIRS[2];
        broken.run(2, 0).event(HELD, new Bed(BX, BY, BZ)).run(6, HELD);
        broken.event(HELD, new SetBlock(BX, BY, BZ, 0), new SetBlock(BX - d[0], BY, BZ - d[1], 0));
        broken.run(3, HELD).event(0, new Wake(), STAND_UP).run(4, FORWARD);
        l.add(broken.desc("bed broken while asleep, woken three ticks later"));
        Scenario longer = world("sleep_long", 3);
        longer.run(1, 0).event(0, new Bed(BX, BY, BZ)).run(108, 0).event(0, new Wake(), STAND_UP).run(12, 0);
        l.add(longer.desc("the sleep timer stops at 100; after the wake-up it counts on to 110"));
        for (boolean keep : new boolean[] {false, true}) {
            // The server wakes a sleeper it moves to another world; its entity data follows the
            // respawn. The first tick puts the new player back on the bed (LivingEntity.baseTick).
            Scenario moved = world(keep ? "sleep_respawn_keep" : "sleep_respawn", 1);
            moved.run(2, 0).event(HELD, new Bed(BX, BY, BZ)).run(5, HELD);
            moved.event(HELD, new Combat.Respawn(keep), standUp()).run(4, HELD);
            moved.event(FORWARD, new Wake()).run(6, FORWARD);
            l.add(moved.desc("a respawn while asleep: the sleeping position comes with the entity data, woken five ticks later"));
        }
        // The order of ServerPlayerEntity.wakeUp: the animation and the position at once, the entity
        // data with the entity tracker's next tick (here later, so that ticks run in between).
        Scenario woken = world("sleep_animation", 0);
        woken.run(2, 0).event(HELD, new Bed(BX, BY, BZ)).run(5, HELD);
        woken.event(FORWARD, wakeAnimation(), standUp()).run(3, FORWARD);
        woken.event(FORWARD, new Wake()).run(4, FORWARD);
        l.add(woken.desc("woken by the animation packet, the entity data four ticks later"));
        Scenario sent = world("sleep_animation_respawn", 1);
        sent.run(2, 0).event(HELD, new Bed(BX, BY, BZ)).run(5, HELD);
        sent.event(FORWARD, wakeAnimation(), standUp(), new Combat.Respawn(true), standUp()).run(3, FORWARD);
        sent.event(FORWARD, new Wake()).run(4, FORWARD);
        l.add(sent.desc("a sleeper moved to another world: woken by the animation packet, then the respawn"));
        return l;
    }

    static void golden(Consumer<String> sink) {
        for (Scenario sc : cases()) {
            run(sc, sink);
        }
    }
}
