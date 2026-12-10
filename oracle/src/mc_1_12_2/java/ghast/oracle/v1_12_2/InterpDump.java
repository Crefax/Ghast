package ghast.oracle.v1_12_2;

import com.mojang.authlib.GameProfile;
import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import io.netty.buffer.Unpooled;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.network.ClientPlayNetworkHandler;
import net.minecraft.client.network.PlayerListEntry;
import net.minecraft.entity.Entity;
import net.minecraft.network.Packet;
import net.minecraft.network.listener.ClientPlayPacketListener;
import net.minecraft.network.packet.s2c.play.EntityPositionS2CPacket;
import net.minecraft.network.packet.s2c.play.EntityS2CPacket;
import net.minecraft.network.packet.s2c.play.EntitySpawnS2CPacket;
import net.minecraft.network.packet.s2c.play.MobSpawnS2CPacket;
import net.minecraft.network.packet.s2c.play.PlayerListS2CPacket;
import net.minecraft.network.packet.s2c.play.PlayerSpawnS2CPacket;
import net.minecraft.util.PacketByteBuf;
import net.minecraft.world.GameMode;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.UUID;
import java.util.function.Consumer;
import java.util.function.Supplier;

/**
 * 1.12.2 client-side interpolation of other entities (golden {@code interp.jsonl.gz}): players
 * ({@code OtherClientPlayerEntity}), zombies and an armor stand ({@code LivingEntity}) spawned by
 * real spawn packets, then random relative-move, look, move-look, bare {@code entity} and teleport
 * packets (some within 1/32 of the drawn position) handled by the real
 * {@code ClientPlayNetworkHandler}, and {@code World.tickEntities()} every tick. Each line is one
 * case: per tick the packets (id and body, hex) and every entity's position and rotation after the
 * tick (what the next tick's crosshair pick reads).
 */
final class InterpDump {
    static final int CASES = 40, TICKS = 60;
    /** Cases with boats, minecarts and their passengers (after the plain ones, own random streams). */
    static final int VEHICLE_CASES = 40;
    /** Cases with mob vehicles (after the vehicle ones; their own random streams). */
    static final int MOB_VEHICLE_CASES = 30;
    /** The chicken among the riders of the mob vehicle cases (it carries nobody). */
    private static final int CHICKEN_RIDER = 105;

    private InterpDump() {}

    private static final int SPAWN_PLAYER = 0x05, SPAWN_OBJECT = 0x00, SPAWN_MOB = 0x03, ENTITY = 0x25,
            REL_MOVE = 0x26, MOVE_LOOK = 0x27, LOOK = 0x28, TELEPORT = 0x4C, PASSENGERS = 0x43;

    /** One packet: its id, the body as written, and the vanilla packet that reads it. */
    private record Sent(int id, byte[] body, Supplier<Packet<?>> packet) {}

    static void lines(long seed, int cases, Consumer<String> sink) {
        try {
            run(seed, cases, sink);
            vehicles(seed, cases, VEHICLE_CASES, sink);
            mobVehicles(seed, cases + VEHICLE_CASES, MOB_VEHICLE_CASES, sink);
        } catch (Exception e) {
            throw new IllegalStateException(e);
        }
    }

    private static void run(long seed, int cases, Consumer<String> sink) throws Exception {
        Harness.init();
        for (int c = 0; c < cases; c++) {
            Rng rng = new Rng(seed * 1_000_003L + c ^ 0x696e74657270L);
            Scenario sc = new Scenario("interp").spawn(0.5, 65, 0.5, 0, 0);
            Harness.Run run = new Harness.Run(sc);
            run.player.setEntityId(1);
            client().interactionManager.setGameMode(GameMode.SURVIVAL);
            @SuppressWarnings("unchecked")
            Map<UUID, PlayerListEntry> tab =
                    (Map<UUID, PlayerListEntry>) Reflect.get(ClientPlayNetworkHandler.class, run.net, "playerListEntries");
            Json j = new Json().beginObject().field("type", "interp_case").field("case", c);
            j.key("ticks").beginArray();
            List<Integer> ids = new ArrayList<>();
            for (int t = 0; t < TICKS; t++) {
                List<Sent> packets = new ArrayList<>();
                if (t == 0) {
                    int n = 0;
                    for (int p = 0; p < 2; p++) {
                        int id = 100 + n++;
                        UUID uuid = new UUID(0x696e74L, id);
                        PlayerListS2CPacket list = new PlayerListS2CPacket();
                        tab.put(uuid, new PlayerListEntry(list.new Entry(new GameProfile(uuid, "P" + id), 0,
                                GameMode.SURVIVAL, null)));
                        PacketByteBuf b = buf();
                        b.writeVarInt(id);
                        b.writeUuid(uuid);
                        pos(b, rng);
                        b.writeByte(rng.range(-128, 127)).writeByte(rng.range(-128, 127));
                        // The flags byte: index 0, serializer 0 (byte), the value, the end.
                        b.writeByte(0).writeByte(0).writeByte(0).writeByte(0xff);
                        packets.add(new Sent(SPAWN_PLAYER, bytes(b), PlayerSpawnS2CPacket::new));
                        ids.add(id);
                    }
                    for (int m = 0; m < 2; m++) {
                        int id = 100 + n++;
                        PacketByteBuf b = buf();
                        b.writeVarInt(id);
                        b.writeUuid(new UUID(0x6d6f62L, id));
                        b.writeVarInt(54); // zombie
                        pos(b, rng);
                        b.writeByte(rng.range(-128, 127)).writeByte(rng.range(-128, 127)).writeByte(0);
                        b.writeShort(0).writeShort(0).writeShort(0);
                        b.writeByte(0).writeByte(0).writeByte(0).writeByte(0xff);
                        packets.add(new Sent(SPAWN_MOB, bytes(b), MobSpawnS2CPacket::new));
                        ids.add(id);
                    }
                    int id = 100 + n;
                    PacketByteBuf b = buf();
                    b.writeVarInt(id);
                    b.writeUuid(new UUID(0x6f626aL, id));
                    b.writeByte(78); // armor stand
                    pos(b, rng);
                    b.writeByte(0).writeByte(rng.range(-128, 127));
                    b.writeInt(0);
                    b.writeShort(0).writeShort(0).writeShort(0);
                    packets.add(new Sent(SPAWN_OBJECT, bytes(b), EntitySpawnS2CPacket::new));
                    ids.add(id);
                } else {
                    for (int id : ids) {
                        int events = rng.chance(0.15) ? 2 : rng.chance(0.55) ? 1 : 0;
                        for (int k = 0; k < events; k++) {
                            packets.add(event(run, rng, id));
                        }
                    }
                }
                j.beginObject();
                j.key("packets").beginArray();
                for (Sent s : packets) {
                    j.beginArray().value(s.id()).value(hex(s.body())).endArray();
                    PacketByteBuf b = new PacketByteBuf(Unpooled.wrappedBuffer(s.body()));
                    handle(run, s.packet().get(), b);
                }
                j.endArray();
                run.world.tickEntities();
                j.key("entities").beginArray();
                for (int id : ids) {
                    Entity e = run.world.getEntityById(id);
                    j.beginArray().value(id).f64(e.x).f64(e.y).f64(e.z).f32(e.yaw).f32(e.pitch).endArray();
                }
                j.endArray().endObject();
            }
            j.endArray();
            sink.accept(j.endObject().toString());
        }
    }

    private static MinecraftClient client() {
        return MinecraftClient.getInstance();
    }

    /**
     * Boats and a minecart of other entities with players and zombies as passengers: the boat's
     * 10-step interpolation, the minecart's packet steps + 2, set-passengers packets seating and
     * unseating them (a boat takes two: 0.2 ahead and 0.6 behind along its yaw), the boat keeping
     * its passengers' yaw within 105 degrees of its own.
     */
    private static void vehicles(long seed, int first, int cases, Consumer<String> sink) throws Exception {
        for (int c = first; c < first + cases; c++) {
            Rng rng = new Rng(seed * 1_000_003L + c ^ 0x7665686963L);
            Scenario sc = new Scenario("interp").spawn(0.5, 65, 0.5, 0, 0);
            Harness.Run run = new Harness.Run(sc);
            run.player.setEntityId(1);
            client().interactionManager.setGameMode(GameMode.SURVIVAL);
            @SuppressWarnings("unchecked")
            Map<UUID, PlayerListEntry> tab =
                    (Map<UUID, PlayerListEntry>) Reflect.get(ClientPlayNetworkHandler.class, run.net, "playerListEntries");
            Json j = new Json().beginObject().field("type", "interp_case").field("case", c);
            j.key("ticks").beginArray();
            List<Integer> riders = new ArrayList<>(), vehicles = new ArrayList<>(), ids = new ArrayList<>();
            Map<Integer, List<Integer>> seats = new java.util.HashMap<>();
            for (int t = 0; t < TICKS; t++) {
                List<Sent> packets = new ArrayList<>();
                if (t == 0) {
                    int n = 0;
                    for (int p = 0; p < 2; p++) {
                        int id = 100 + n++;
                        UUID uuid = new UUID(0x696e74L, id);
                        PlayerListS2CPacket list = new PlayerListS2CPacket();
                        tab.put(uuid, new PlayerListEntry(list.new Entry(new GameProfile(uuid, "P" + id), 0,
                                GameMode.SURVIVAL, null)));
                        PacketByteBuf b = buf();
                        b.writeVarInt(id);
                        b.writeUuid(uuid);
                        pos(b, rng);
                        b.writeByte(rng.range(-128, 127)).writeByte(0);
                        b.writeByte(0).writeByte(0).writeByte(0).writeByte(0xff);
                        packets.add(new Sent(SPAWN_PLAYER, bytes(b), PlayerSpawnS2CPacket::new));
                        riders.add(id);
                    }
                    for (int m = 0; m < 2; m++) {
                        int id = 100 + n++;
                        PacketByteBuf b = buf();
                        b.writeVarInt(id);
                        b.writeUuid(new UUID(0x6d6f62L, id));
                        b.writeVarInt(54);
                        pos(b, rng);
                        b.writeByte(rng.range(-128, 127)).writeByte(0).writeByte(0);
                        b.writeShort(0).writeShort(0).writeShort(0);
                        b.writeByte(0).writeByte(0).writeByte(0).writeByte(0xff);
                        packets.add(new Sent(SPAWN_MOB, bytes(b), MobSpawnS2CPacket::new));
                        riders.add(id);
                    }
                    for (int v = 0; v < 3; v++) {
                        int id = 100 + n++;
                        PacketByteBuf b = buf();
                        b.writeVarInt(id);
                        b.writeUuid(new UUID(0x6f626aL, id));
                        b.writeByte(v < 2 ? 1 : 10);
                        pos(b, rng);
                        b.writeByte(0).writeByte(rng.range(-128, 127));
                        b.writeInt(0);
                        b.writeShort(0).writeShort(0).writeShort(0);
                        packets.add(new Sent(SPAWN_OBJECT, bytes(b), EntitySpawnS2CPacket::new));
                        vehicles.add(id);
                        seats.put(id, new ArrayList<>());
                    }
                    ids.addAll(riders);
                    ids.addAll(vehicles);
                } else {
                    for (int id : vehicles) {
                        int events = rng.chance(0.1) ? 2 : rng.chance(0.4) ? 1 : 0;
                        for (int k = 0; k < events; k++) {
                            packets.add(event(run, rng, id));
                        }
                    }
                    for (int id : riders) {
                        Integer v = null;
                        for (Map.Entry<Integer, List<Integer>> e : seats.entrySet()) {
                            if (e.getValue().contains(id)) {
                                v = e.getKey();
                            }
                        }
                        if (v == null && rng.chance(0.08)) {
                            int vid = vehicles.get(rng.nextInt(vehicles.size()));
                            List<Integer> on = seats.get(vid);
                            if (on.size() < (vid == vehicles.get(2) ? 1 : 2)) {
                                on.add(id);
                                packets.add(passengers(vid, on));
                            }
                        } else if (v != null && rng.chance(0.05)) {
                            List<Integer> on = seats.get(v);
                            on.remove(Integer.valueOf(id));
                            packets.add(passengers(v, on));
                        } else if (rng.chance(0.2)) {
                            packets.add(event(run, rng, id));
                        }
                    }
                }
                j.beginObject();
                j.key("packets").beginArray();
                for (Sent s : packets) {
                    j.beginArray().value(s.id()).value(hex(s.body())).endArray();
                    PacketByteBuf b = new PacketByteBuf(Unpooled.wrappedBuffer(s.body()));
                    handle(run, s.packet().get(), b);
                }
                j.endArray();
                run.world.tickEntities();
                j.key("entities").beginArray();
                for (int id : ids) {
                    Entity e = run.world.getEntityById(id);
                    j.beginArray().value(id).f64(e.x).f64(e.y).f64(e.z).f32(e.yaw).f32(e.pitch).endArray();
                }
                j.endArray().endObject();
            }
            j.endArray();
            sink.accept(j.endObject().toString());
        }
    }

    /**
     * Mobs as vehicles: pigs, cows (some babies), spiders, cave spiders, slimes of sizes 1 to 3,
     * horses (not rearing), skeleton horses and donkeys carrying players, zombies (some babies),
     * skeletons, silverfish and chickens, which carry each other too (chains), all moved by random
     * packets; set-passengers packets seat
     * and unseat them ({@code updatePassengerPosition}: {@code getMountedHeightOffset} of the
     * vehicle plus {@code getHeightOffset} of the passenger). Chickens and llamas are left out as
     * vehicles (their seat follows the body yaw, which the view does not model).
     */
    private static void mobVehicles(long seed, int first, int cases, Consumer<String> sink) throws Exception {
        for (int c = first; c < first + cases; c++) {
            Rng rng = new Rng(seed * 1_000_003L + c ^ 0x6d6f62766568L);
            Scenario sc = new Scenario("interp").spawn(0.5, 65, 0.5, 0, 0);
            Harness.Run run = new Harness.Run(sc);
            run.player.setEntityId(1);
            client().interactionManager.setGameMode(GameMode.SURVIVAL);
            @SuppressWarnings("unchecked")
            Map<UUID, PlayerListEntry> tab =
                    (Map<UUID, PlayerListEntry>) Reflect.get(ClientPlayNetworkHandler.class, run.net, "playerListEntries");
            Json j = new Json().beginObject().field("type", "interp_case").field("case", c);
            j.key("ticks").beginArray();
            List<Integer> riders = new ArrayList<>(), vehicles = new ArrayList<>(), ids = new ArrayList<>();
            Map<Integer, Integer> seat = new java.util.HashMap<>();
            for (int t = 0; t < TICKS; t++) {
                List<Sent> packets = new ArrayList<>();
                if (t == 0) {
                    int n = 0;
                    int pid = 100 + n++;
                    UUID uuid = new UUID(0x696e74L, pid);
                    PlayerListS2CPacket list = new PlayerListS2CPacket();
                    tab.put(uuid, new PlayerListEntry(list.new Entry(new GameProfile(uuid, "P" + pid), 0,
                            GameMode.SURVIVAL, null)));
                    PacketByteBuf pb = buf();
                    pb.writeVarInt(pid);
                    pb.writeUuid(uuid);
                    pos(pb, rng);
                    pb.writeByte(rng.range(-128, 127)).writeByte(0);
                    pb.writeByte(0).writeByte(0).writeByte(0).writeByte(0xff);
                    packets.add(new Sent(SPAWN_PLAYER, bytes(pb), PlayerSpawnS2CPacket::new));
                    riders.add(pid);
                    // Zombie, baby zombie (boolean 12), skeleton, silverfish, chicken.
                    int[][] riderTypes = {{54, -1}, {54, 12}, {51, -1}, {60, -1}, {93, -1}};
                    for (int[] rt : riderTypes) {
                        int id = 100 + n++;
                        packets.add(mob(id, rt[0], rng, rt[1], 6, 1));
                        riders.add(id);
                    }
                    // Pig, cow (baby by chance), spider, cave spider, slime (size 1-3), horse,
                    // skeleton horse, donkey.
                    int[] vehicleTypes = {90, 92, 52, 59, 55, 100, 28, 31};
                    for (int vt : vehicleTypes) {
                        int id = 100 + n++;
                        Sent s;
                        if (vt == 92 && rng.chance(0.5)) {
                            s = mob(id, vt, rng, 12, 6, 1); // baby flag
                        } else if (vt == 55) {
                            s = mob(id, vt, rng, 12, 1, rng.range(1, 3)); // size varint
                        } else {
                            s = mob(id, vt, rng, -1, 0, 0);
                        }
                        packets.add(s);
                        vehicles.add(id);
                    }
                    ids.addAll(riders);
                    ids.addAll(vehicles);
                } else {
                    for (int id : vehicles) {
                        int events = rng.chance(0.1) ? 2 : rng.chance(0.4) ? 1 : 0;
                        for (int k = 0; k < events; k++) {
                            packets.add(event(run, rng, id));
                        }
                    }
                    for (int id : riders) {
                        Integer v = seat.get(id);
                        if (v == null && rng.chance(0.1)) {
                            List<Integer> free = new ArrayList<>();
                            for (int vid : vehicles) {
                                if (!seat.containsValue(vid)) {
                                    free.add(vid);
                                }
                            }
                            // Chains: a seated rider without a passenger (not the chicken) takes
                            // one that carries nobody (no loop can form).
                            if (!seat.containsValue(id)) {
                                for (int other : riders) {
                                    if (other != id && other != CHICKEN_RIDER && seat.containsKey(other)
                                            && !seat.containsValue(other)) {
                                        free.add(other);
                                    }
                                }
                            }
                            if (!free.isEmpty()) {
                                int vid = free.get(rng.nextInt(free.size()));
                                seat.put(id, vid);
                                packets.add(passengers(vid, List.of(id)));
                            }
                        } else if (v != null && rng.chance(0.04)) {
                            seat.remove(id);
                            packets.add(passengers(v, List.of()));
                        } else if (rng.chance(0.2)) {
                            packets.add(event(run, rng, id));
                        }
                    }
                }
                j.beginObject();
                j.key("packets").beginArray();
                for (Sent s : packets) {
                    j.beginArray().value(s.id()).value(hex(s.body())).endArray();
                    PacketByteBuf b = new PacketByteBuf(Unpooled.wrappedBuffer(s.body()));
                    handle(run, s.packet().get(), b);
                }
                j.endArray();
                run.world.tickEntities();
                j.key("entities").beginArray();
                for (int id : ids) {
                    Entity e = run.world.getEntityById(id);
                    j.beginArray().value(id).f64(e.x).f64(e.y).f64(e.z).f32(e.yaw).f32(e.pitch).endArray();
                }
                j.endArray().endObject();
            }
            j.endArray();
            sink.accept(j.endObject().toString());
        }
    }

    /**
     * A mob spawn packet of {@code type} near the player, with the flags entry and, when
     * {@code index >= 0}, one entry {@code index} of serializer {@code ser} (0 byte, 1 varint,
     * 6 boolean) = {@code value}.
     */
    private static Sent mob(int id, int type, Rng rng, int index, int ser, int value) {
        PacketByteBuf b = buf();
        b.writeVarInt(id);
        b.writeUuid(new UUID(0x6d6f62L, id));
        b.writeVarInt(type);
        pos(b, rng);
        int yaw = rng.range(-128, 127);
        b.writeByte(yaw).writeByte(0).writeByte(yaw);
        b.writeShort(0).writeShort(0).writeShort(0);
        b.writeByte(0).writeByte(0).writeByte(0);
        if (index >= 0) {
            b.writeByte(index).writeByte(ser);
            if (ser == 1) {
                b.writeVarInt(value);
            } else if (ser == 6) {
                b.writeBoolean(value != 0);
            } else {
                b.writeByte(value);
            }
        }
        b.writeByte(0xff);
        return new Sent(SPAWN_MOB, bytes(b), MobSpawnS2CPacket::new);
    }

    /** A set-passengers packet: the vehicle and its passengers in order. */
    private static Sent passengers(int vehicle, List<Integer> on) {
        PacketByteBuf b = buf();
        b.writeVarInt(vehicle);
        b.writeVarInt(on.size());
        for (int id : on) {
            b.writeVarInt(id);
        }
        return new Sent(PASSENGERS, bytes(b), net.minecraft.network.packet.s2c.play.SetPassengersS2CPacket::new);
    }

    /** A spawn position around the player (whole 1/4096 steps, as a server's tracker sends). */
    private static void pos(PacketByteBuf b, Rng rng) {
        b.writeDouble(rng.range(-20480, 20480) / 4096.0);
        b.writeDouble(64 + rng.range(-2048, 4096) / 4096.0);
        b.writeDouble(rng.range(-20480, 20480) / 4096.0);
    }

    /** One random movement packet for entity {@code id}. */
    private static Sent event(Harness.Run run, Rng rng, int id) {
        PacketByteBuf b = buf();
        b.writeVarInt(id);
        int kind = rng.nextInt(100);
        int big = rng.chance(0.2) ? 32000 : 3000;
        if (kind < 30) {
            b.writeShort(rng.range(-big, big)).writeShort(rng.range(-1024, 1024)).writeShort(rng.range(-big, big));
            b.writeBoolean(rng.chance(0.5));
            return new Sent(REL_MOVE, bytes(b), EntityS2CPacket.MoveRelative::new);
        }
        if (kind < 45) {
            b.writeByte(rng.range(-128, 127)).writeByte(rng.range(-64, 64)).writeBoolean(rng.chance(0.5));
            return new Sent(LOOK, bytes(b), EntityS2CPacket.Rotate::new);
        }
        if (kind < 65) {
            b.writeShort(rng.range(-big, big)).writeShort(rng.range(-1024, 1024)).writeShort(rng.range(-big, big));
            b.writeByte(rng.range(-128, 127)).writeByte(rng.range(-64, 64)).writeBoolean(rng.chance(0.5));
            return new Sent(MOVE_LOOK, bytes(b), EntityS2CPacket.RotateAndMoveRelative::new);
        }
        if (kind < 72) {
            return new Sent(ENTITY, bytes(b), EntityS2CPacket::new);
        }
        // Teleport: near the drawn position (the 1/32 rule keeps it) or anywhere around.
        Entity e = run.world.getEntityById(id);
        double x, y, z;
        if (kind < 86) {
            x = e.x + rng.range(-200, 200) / 4096.0;
            y = e.y + rng.range(-100, 100) / 4096.0;
            z = e.z + rng.range(-200, 200) / 4096.0;
        } else {
            x = rng.range(-40960, 40960) / 4096.0;
            y = 64 + rng.range(-4096, 8192) / 4096.0;
            z = rng.range(-40960, 40960) / 4096.0;
        }
        b.writeDouble(x);
        b.writeDouble(y);
        b.writeDouble(z);
        b.writeByte(rng.range(-128, 127)).writeByte(rng.range(-64, 64)).writeBoolean(rng.chance(0.5));
        return new Sent(TELEPORT, bytes(b), EntityPositionS2CPacket::new);
    }

    @SuppressWarnings("unchecked")
    private static void handle(Harness.Run run, Packet<?> p, PacketByteBuf b) {
        Object thread = Reflect.get(MinecraftClient.class, client(), "currentThread");
        Reflect.set(MinecraftClient.class, client(), "currentThread", Thread.currentThread());
        try {
            p.read(b);
            if (b.readableBytes() != 0) {
                throw new IllegalStateException(p.getClass().getSimpleName() + ": " + b.readableBytes() + " bytes left");
            }
            ((Packet<ClientPlayPacketListener>) p).apply(run.net);
        } catch (java.io.IOException ex) {
            throw new IllegalStateException(ex);
        } finally {
            Reflect.set(MinecraftClient.class, client(), "currentThread", thread);
        }
    }

    private static PacketByteBuf buf() {
        return new PacketByteBuf(Unpooled.buffer());
    }

    private static byte[] bytes(PacketByteBuf b) {
        byte[] out = new byte[b.readableBytes()];
        b.getBytes(b.readerIndex(), out);
        return out;
    }

    private static String hex(byte[] a) {
        StringBuilder sb = new StringBuilder(a.length * 2);
        for (byte x : a) {
            sb.append(Character.forDigit((x >> 4) & 15, 16)).append(Character.forDigit(x & 15, 16));
        }
        return sb.toString();
    }
}
