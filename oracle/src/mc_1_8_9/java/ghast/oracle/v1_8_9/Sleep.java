package ghast.oracle.v1_8_9;

import ghast.oracle.Json;
import ghast.oracle.Scenario;
import io.netty.buffer.Unpooled;
import net.minecraft.client.MinecraftClient;
import net.minecraft.entity.player.ClientPlayerEntity;
import net.minecraft.network.Packet;
import net.minecraft.network.listener.ClientPlayPacketListener;
import net.minecraft.network.packet.c2s.play.ClientCommandC2SPacket;
import net.minecraft.network.packet.s2c.play.BedSleepS2CPacket;
import net.minecraft.network.packet.s2c.play.BlockUpdateS2CPacket;
import net.minecraft.network.packet.s2c.play.EntityAnimationS2CPacket;
import net.minecraft.util.PacketByteBuf;
import net.minecraft.util.math.BlockPos;

import java.util.ArrayList;
import java.util.List;
import java.util.function.Consumer;

import static ghast.oracle.Scenario.FORWARD;
import static ghast.oracle.Scenario.JUMP;
import static ghast.oracle.Scenario.LEFT;
import static ghast.oracle.Scenario.SNEAK;

/**
 * Sleeping through the real 1.8.9 client (golden {@code sleep.jsonl.gz}): the server's bed packet
 * ({@code BedSleepS2CPacket} → {@code ClientPlayNetworkHandler.onBedSleep} →
 * {@code PlayerEntity.attemptSleep} on the client: the 0.2 × 0.2 box, the facing's offsets, velocity
 * zeroed), ticks asleep with movement keys held and server velocity, the wake-up (animation 2 →
 * {@code awaken(false, false, false)}, followed by the server's position packet as
 * {@code ServerPlayerEntity.awaken} sends it), the sleep screen's leave-bed packet and the bed broken
 * under the sleeper (block update packets). All packets go through their real read and handler.
 *
 * <p>What is faked: the sleep screen. {@code MinecraftClient.tick} opens {@code SleepingChatScreen}
 * while the player sleeps (before the world tick) and an open screen takes the keyboard and the mouse;
 * the harness models that by releasing every key and keeping the look on ticks that start asleep.
 * The leave-bed button's {@code ClientCommandC2SPacket(STOP_SLEEPING)} is built and sent the way the
 * screen does it. After the wake-up the case's keys apply again (as a bot pressing them; a real
 * keyboard delivers no new press for a key held through the screen).
 */
final class Sleep {
    private Sleep() {}

    /** The server's bed packet for our entity: asleep at {@code (x, y, z)} (the bed's head). */
    record Bed(int x, int y, int z) implements Scenario.VersionEvent {}

    /** Animation 2 (leave bed) for our entity. */
    record Wake() implements Scenario.VersionEvent {}

    /** The sleep screen's leave-bed button: the client's STOP_SLEEPING packet. */
    record Leave() implements Scenario.VersionEvent {}

    /** A block update packet (raw {@code id << 4 | meta}). */
    record SetBlock(int x, int y, int z, int id, int meta) implements Scenario.VersionEvent {}

    static final int BED = 26;
    /** The head of every case's bed. */
    static final int BX = 0, BY = 64, BZ = 0;

    // ---- packets ---------------------------------------------------------------------------------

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

    private static PacketByteBuf buf() {
        return new PacketByteBuf(Unpooled.buffer());
    }

    /** Applies a sleep event; false for the events the harness itself handles. */
    static boolean apply(Harness.Run run, Scenario.Event e) {
        ClientPlayerEntity p = run.player;
        if (e instanceof Bed b) {
            PacketByteBuf w = buf();
            w.writeVarInt(p.getEntityId());
            w.writeBlockPos(new BlockPos(b.x(), b.y(), b.z()));
            handle(run, new BedSleepS2CPacket(), w);
        } else if (e instanceof Wake) {
            PacketByteBuf w = buf();
            w.writeVarInt(p.getEntityId());
            w.writeByte(2);
            handle(run, new EntityAnimationS2CPacket(), w);
        } else if (e instanceof Leave) {
            run.net.sendPacket(new ClientCommandC2SPacket(p, ClientCommandC2SPacket.Mode.STOP_SLEEPING));
        } else if (e instanceof SetBlock s) {
            PacketByteBuf w = buf();
            w.writeBlockPos(new BlockPos(s.x(), s.y(), s.z()));
            w.writeVarInt(s.id() << 4 | (s.meta() & 15));
            handle(run, new BlockUpdateS2CPacket(), w);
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
        Recorder.state(j, p, false);
        j.key("sleep").beginObject();
        j.field("sleeping", p.isSleeping());
        j.field("timer", p.getSleepTimer());
        j.fieldF32("eye_height", p.getEyeHeight());
        j.fieldF32("width", p.width);
        j.fieldF32("height", p.height);
        j.endObject();
        j.key("packets").beginArray();
        for (Packet<?> pk : run.net.sent) {
            Recorder.packet(j, pk);
        }
        j.endArray();
        run.net.sent.clear();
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
            j.field("id", s.id()).field("meta", s.meta());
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

    // ---- cases -------------------------------------------------------------------------------------

    /** Facing meta of a 1.8 / 1.12 bed: 0 south, 1 west, 2 north, 3 east; +8 for the head. */
    private static final int[][] DIRS = {{0, 1}, {-1, 0}, {0, -1}, {1, 0}};
    private static final String[] FACINGS = {"south", "west", "north", "east"};

    /** A stone floor at y 63 and a bed with its head at (BX, BY, BZ) facing {@code f}. */
    private static Scenario world(String name, int f) {
        int[] d = DIRS[f];
        return new Scenario(name)
                .fill(-6, 63, -6, 6, 63, 6, Blocks.STONE)
                .block(BX, BY, BZ, BED, 8 | f)
                .block(BX - d[0], BY, BZ - d[1], BED, f)
                .spawn(2.5, 64.0, 2.5, 30.0F, 10.0F);
    }

    /** Walls behind the bed's head (y 64 and 65) and beside it at head height. */
    private static Scenario walls(Scenario sc, int f) {
        int[] d = DIRS[f];
        int wx = BX + d[0], wz = BZ + d[1];
        // the cell behind the head, two high, and the cells left / right of the head at y 65
        sc.fill(wx, BY, wz, wx, BY + 1, wz, Blocks.STONE);
        sc.block(BX + d[1], BY + 1, BZ + d[0], Blocks.STONE);
        sc.block(BX - d[1], BY + 1, BZ - d[0], Blocks.STONE);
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

    static List<Scenario> cases() {
        List<Scenario> l = new ArrayList<>();
        for (int f = 0; f < 4; f++) {
            l.add(sleep(world("sleep_" + FACINGS[f], f), 24, true).desc("asleep facing " + FACINGS[f] + ", keys held, a push"));
            l.add(sleep(walls(world("sleep_walled_" + FACINGS[f], f), f), 24, true)
                    .desc("asleep facing " + FACINGS[f] + " against walls at head height"));
        }
        // the sleep screen's leave-bed button, then the server's wake-up
        Scenario leave = world("sleep_leave", 0);
        leave.run(2, 0).event(HELD, new Bed(BX, BY, BZ)).run(8, HELD).event(HELD, new Leave()).run(2, HELD);
        leave.event(0, new Wake(), STAND_UP).run(4, FORWARD);
        l.add(leave.desc("leave bed: STOP_SLEEPING, the server wakes two ticks later"));
        // the bed is broken under the sleeper; the server wakes it on its next tick
        Scenario broken = walls(world("sleep_bed_broken", 2), 2);
        int[] d = DIRS[2];
        broken.run(2, 0).event(HELD, new Bed(BX, BY, BZ)).run(6, HELD);
        broken.event(HELD, new SetBlock(BX, BY, BZ, Blocks.AIR, 0), new SetBlock(BX - d[0], BY, BZ - d[1], Blocks.AIR, 0));
        broken.run(3, HELD).event(0, new Wake(), STAND_UP).run(4, FORWARD);
        l.add(broken.desc("bed broken while asleep, woken three ticks later"));
        // asleep for the full timer (100) and beyond
        Scenario longer = world("sleep_long", 3);
        longer.run(1, 0).event(0, new Bed(BX, BY, BZ)).run(108, 0).event(0, new Wake(), STAND_UP).run(12, 0);
        l.add(longer.desc("the sleep timer stops at 100; after the wake-up it counts on to 110"));
        return l;
    }

    static void golden(Consumer<String> sink) {
        for (Scenario sc : cases()) {
            run(sc, sink);
        }
    }
}
