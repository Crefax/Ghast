package ghast.oracle.v1_16_5;

import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import io.netty.buffer.Unpooled;
import net.minecraft.entity.Entity;
import net.minecraft.entity.EntityType;
import net.minecraft.network.NetworkSide;
import net.minecraft.network.NetworkState;
import net.minecraft.network.Packet;
import net.minecraft.network.PacketByteBuf;
import net.minecraft.network.listener.ClientPlayPacketListener;
import net.minecraft.network.packet.s2c.play.EntityPassengersSetS2CPacket;
import net.minecraft.network.packet.s2c.play.EntityPositionS2CPacket;
import net.minecraft.network.packet.s2c.play.EntityS2CPacket;
import net.minecraft.network.packet.s2c.play.EntitySpawnS2CPacket;
import net.minecraft.network.packet.s2c.play.MobSpawnS2CPacket;
import net.minecraft.network.packet.s2c.play.PlayerListS2CPacket;
import net.minecraft.network.packet.s2c.play.PlayerSpawnS2CPacket;
import net.minecraft.util.registry.Registry;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.UUID;
import java.util.function.Consumer;
import java.util.function.Supplier;

/**
 * 1.16.5 client-side interpolation of other entities (golden {@code interp.jsonl.gz}): players,
 * zombies and an armor stand, then boats and a minecart with players, a zombie and a pig as passengers,
 * spawned by real spawn packets; random relative-move, look, move-look and teleport packets and
 * set-passengers packets, each handled by the real {@code ClientPlayNetworkHandler}, and
 * {@code ClientWorld.tickEntities()} every tick (an entity outside the loaded columns of
 * {@code loaded_chunks} does not tick). Each line is one case: per tick the packets (id
 * and body, hex) and every entity's position and rotation after the tick (what the next tick's
 * crosshair pick reads).
 */
final class InterpDump {
    static final int CASES = 40, VEHICLE_CASES = 40, TICKS = 60;
    /** Cases with mob vehicles (after the vehicle ones; their own random streams). */
    static final int MOB_VEHICLE_CASES = 30;
    /** Cases with striders as the vehicles (after the mob vehicle ones; their own random streams). */
    static final int STRIDER_CASES = 15;

    private InterpDump() {}

    private record Sent(int id, byte[] body, Supplier<Packet<?>> packet) {}

    static void lines(long seed, Consumer<String> sink) {
        for (int c = 0; c < CASES + VEHICLE_CASES; c++) {
            sink.accept(one(seed, c, c >= CASES));
        }
        for (int c = CASES + VEHICLE_CASES; c < CASES + VEHICLE_CASES + MOB_VEHICLE_CASES; c++) {
            sink.accept(mobVehicles(seed, c, 0x6d6f62766568L, List.of(EntityType.PIG, EntityType.COW, EntityType.SPIDER,
                    EntityType.CAVE_SPIDER, EntityType.SLIME, EntityType.HORSE, EntityType.SKELETON_HORSE,
                    EntityType.DONKEY, EntityType.HOGLIN, EntityType.RAVAGER)));
        }
        int first = CASES + VEHICLE_CASES + MOB_VEHICLE_CASES;
        for (int c = first; c < first + STRIDER_CASES; c++) {
            sink.accept(mobVehicles(seed, c, 0x737472696465L, List.of(EntityType.STRIDER, EntityType.STRIDER, EntityType.STRIDER)));
        }
    }

    /**
     * Mobs as vehicles: pigs, cows (some babies), hoglins, spiders, cave spiders, slimes of
     * sizes 1 to 3, horses (not rearing), skeleton horses, donkeys and ravagers carrying players,
     * zombies (some babies), skeletons, silverfish, chickens and piglins, which carry each other
     * too (chains), all moved by random packets; set-passengers packets seat and unseat them ({@code updatePassengerPosition}:
     * {@code getMountedHeightOffset} of the vehicle plus {@code getHeightOffset} of the passenger).
     * Chickens and llamas are left out as vehicles (their seat follows the body yaw, which the
     * view does not model). Appended after them: the same with three striders as the vehicles,
     * whose seat bobs with their walk ({@code getMountedHeightOffset} reads the limb animation
     * that {@code LivingEntity.travel} advances by the tick's move).
     */
    private static String mobVehicles(long seed, int c, long salt, List<EntityType<?>> vehicleTypes) {
        Rng rng = new Rng(seed * 1_000_003L + c ^ salt);
        Scenario sc = new Scenario("interp").spawn(0.5, 65, 0.5, 0, 0);
        Harness.Run run = new Harness.Run(sc);
        Json j = new Json().beginObject().field("type", "interp_case").field("case", c);
        j.key("loaded_chunks").beginArray();
        for (int[] r : run.loadedRects) {
            j.beginArray().value(r[0]).value(r[1]).value(r[2]).value(r[3]).endArray();
        }
        j.endArray();
        j.key("ticks").beginArray();
        List<Integer> riders = new ArrayList<>(), carriers = new ArrayList<>(), ids = new ArrayList<>();
        Map<Integer, Integer> seat = new HashMap<>();
        for (int t = 0; t < TICKS; t++) {
            List<Sent> packets = new ArrayList<>();
            if (t == 0) {
                int n = 0;
                int pid = 100 + n++;
                UUID uuid = new UUID(0x696e74L, pid);
                PacketByteBuf l = Harness.buf();
                l.writeEnumConstant(PlayerListS2CPacket.Action.ADD_PLAYER);
                l.writeVarInt(1);
                l.writeUuid(uuid);
                l.writeString("P" + pid);
                l.writeVarInt(0);
                l.writeVarInt(0);
                l.writeVarInt(0);
                l.writeBoolean(false);
                packets.add(sent(new PlayerListS2CPacket(), l, PlayerListS2CPacket::new));
                PacketByteBuf pb = Harness.buf();
                pb.writeVarInt(pid);
                pb.writeUuid(uuid);
                pos(pb, rng);
                pb.writeByte(rng.range(-128, 127));
                pb.writeByte(0);
                packets.add(sent(new PlayerSpawnS2CPacket(), pb, PlayerSpawnS2CPacket::new));
                ids.add(pid);
                riders.add(pid);
                // The baby flag: index 15 (zombies, animals), 16 (piglins); a slime's size: 15.
                List<EntityType<?>> riderTypes = List.of(EntityType.ZOMBIE, EntityType.ZOMBIE, EntityType.SKELETON,
                        EntityType.SILVERFISH, EntityType.CHICKEN, EntityType.PIGLIN);
                for (int k = 0; k < riderTypes.size(); k++) {
                    int id = 100 + n++;
                    packets.add(mob(id, riderTypes.get(k), rng));
                    if (k == 1) {
                        packets.add(data(id, 15, 7, 1));
                    } else if (k == 5 && rng.chance(0.5)) {
                        packets.add(data(id, 16, 7, 1));
                    }
                    ids.add(id);
                    riders.add(id);
                }
                for (EntityType<?> vt : vehicleTypes) {
                    int id = 100 + n++;
                    packets.add(mob(id, vt, rng));
                    if (vt == EntityType.SLIME) {
                        packets.add(data(id, 15, 1, rng.range(1, 3)));
                    } else if (vt == EntityType.COW && rng.chance(0.5)) {
                        packets.add(data(id, 15, 7, 1));
                    }
                    ids.add(id);
                    carriers.add(id);
                }
            } else {
                for (int id : carriers) {
                    int events = rng.chance(0.1) ? 2 : rng.chance(0.4) ? 1 : 0;
                    for (int k = 0; k < events; k++) {
                        packets.add(event(run, rng, id));
                    }
                }
                for (int id : riders) {
                    Integer v = seat.get(id);
                    if (v == null && rng.chance(0.1)) {
                        List<Integer> free = new ArrayList<>();
                        for (int vid : carriers) {
                            if (!seat.containsValue(vid)) {
                                free.add(vid);
                            }
                        }
                        // Chains: a seated rider without a passenger (not the chicken, id 105)
                        // takes one that carries nobody (no loop can form).
                        if (!seat.containsValue(id)) {
                            for (int other : riders) {
                                if (other != id && other != 105 && seat.containsKey(other) && !seat.containsValue(other)) {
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
                j.beginArray().value(s.id()).value(Combat.hex(s.body())).endArray();
                handle(s);
            }
            j.endArray();
            run.world.tickEntities();
            j.key("entities").beginArray();
            for (int id : ids) {
                Entity e = run.world.getEntityById(id);
                j.beginArray().value(id).f64(e.getX()).f64(e.getY()).f64(e.getZ()).f32(e.yaw).f32(e.pitch).endArray();
            }
            j.endArray().endObject();
        }
        j.endArray();
        return j.endObject().toString();
    }

    /** A mob spawn packet of {@code type} near the player, its head turned like its body. */
    private static Sent mob(int id, EntityType<?> type, Rng rng) {
        PacketByteBuf b = Harness.buf();
        b.writeVarInt(id);
        b.writeUuid(new UUID(0x6d6f62L, id));
        b.writeVarInt(typeId(type));
        pos(b, rng);
        int yaw = rng.range(-128, 127);
        b.writeByte(yaw);
        b.writeByte(0);
        b.writeByte(yaw);
        b.writeShort(0);
        b.writeShort(0);
        b.writeShort(0);
        return sent(new MobSpawnS2CPacket(), b, MobSpawnS2CPacket::new);
    }

    /** An entity-data packet with one entry: {@code index} of serializer {@code ser} (1 varint, 7 boolean). */
    private static Sent data(int id, int index, int ser, int value) {
        PacketByteBuf b = Harness.buf();
        b.writeVarInt(id);
        b.writeByte(index);
        b.writeVarInt(ser);
        if (ser == 1) {
            b.writeVarInt(value);
        } else {
            b.writeBoolean(value != 0);
        }
        b.writeByte(0xff);
        return sent(new net.minecraft.network.packet.s2c.play.EntityTrackerUpdateS2CPacket(), b,
                net.minecraft.network.packet.s2c.play.EntityTrackerUpdateS2CPacket::new);
    }

    private static Sent sent(Packet<?> type, PacketByteBuf b, Supplier<Packet<?>> make) {
        byte[] out = new byte[b.readableBytes()];
        b.getBytes(b.readerIndex(), out);
        return new Sent(NetworkState.PLAY.getPacketId(NetworkSide.CLIENTBOUND, type), out, make);
    }

    private static int typeId(EntityType<?> t) {
        return Registry.ENTITY_TYPE.getRawId(t);
    }

    /** A spawn position around the player (whole 1/4096 steps, as a server's tracker sends). */
    private static void pos(PacketByteBuf b, Rng rng) {
        b.writeDouble(rng.range(-20480, 20480) / 4096.0);
        b.writeDouble(64 + rng.range(-2048, 4096) / 4096.0);
        b.writeDouble(rng.range(-20480, 20480) / 4096.0);
    }

    private static String one(long seed, int c, boolean vehicles) {
        Rng rng = new Rng(seed * 1_000_003L + c ^ (vehicles ? 0x7665686963L : 0x696e74657270L));
        Scenario sc = new Scenario("interp").spawn(0.5, 65, 0.5, 0, 0);
        Harness.Run run = new Harness.Run(sc);
        Json j = new Json().beginObject().field("type", "interp_case").field("case", c);
        // The loaded columns: an entity outside them does not tick (it stays where it is).
        j.key("loaded_chunks").beginArray();
        for (int[] r : run.loadedRects) {
            j.beginArray().value(r[0]).value(r[1]).value(r[2]).value(r[3]).endArray();
        }
        j.endArray();
        j.key("ticks").beginArray();
        List<Integer> movers = new ArrayList<>(), riders = new ArrayList<>(), carriers = new ArrayList<>(), ids = new ArrayList<>();
        Map<Integer, List<Integer>> seats = new HashMap<>();
        for (int t = 0; t < TICKS; t++) {
            List<Sent> packets = new ArrayList<>();
            if (t == 0) {
                int n = 0;
                for (int p = 0; p < 2; p++) {
                    int id = 100 + n++;
                    UUID uuid = new UUID(0x696e74L, id);
                    PacketByteBuf l = Harness.buf();
                    l.writeEnumConstant(PlayerListS2CPacket.Action.ADD_PLAYER);
                    l.writeVarInt(1);
                    l.writeUuid(uuid);
                    l.writeString("P" + id);
                    l.writeVarInt(0);
                    l.writeVarInt(0);
                    l.writeVarInt(0);
                    l.writeBoolean(false);
                    packets.add(sent(new PlayerListS2CPacket(), l, PlayerListS2CPacket::new));
                    PacketByteBuf b = Harness.buf();
                    b.writeVarInt(id);
                    b.writeUuid(uuid);
                    pos(b, rng);
                    b.writeByte(rng.range(-128, 127));
                    b.writeByte(vehicles ? 0 : rng.range(-64, 64));
                    packets.add(sent(new PlayerSpawnS2CPacket(), b, PlayerSpawnS2CPacket::new));
                    ids.add(id);
                    riders.add(id);
                }
                for (int m = 0; m < 2; m++) {
                    int id = 100 + n++;
                    PacketByteBuf b = Harness.buf();
                    b.writeVarInt(id);
                    b.writeUuid(new UUID(0x6d6f62L, id));
                    b.writeVarInt(typeId(vehicles && m == 1 ? EntityType.PIG : EntityType.ZOMBIE));
                    pos(b, rng);
                    b.writeByte(rng.range(-128, 127));
                    b.writeByte(vehicles ? 0 : rng.range(-64, 64));
                    b.writeByte(0);
                    b.writeShort(0);
                    b.writeShort(0);
                    b.writeShort(0);
                    packets.add(sent(new MobSpawnS2CPacket(), b, MobSpawnS2CPacket::new));
                    ids.add(id);
                    riders.add(id);
                }
                List<EntityType<?>> objects = vehicles ? List.of(EntityType.BOAT, EntityType.BOAT, EntityType.MINECART)
                        : List.of(EntityType.ARMOR_STAND);
                for (EntityType<?> type : objects) {
                    int id = 100 + n++;
                    PacketByteBuf b = Harness.buf();
                    b.writeVarInt(id);
                    b.writeUuid(new UUID(0x6f626aL, id));
                    b.writeVarInt(typeId(type));
                    pos(b, rng);
                    b.writeByte(0);
                    b.writeByte(rng.range(-128, 127));
                    b.writeInt(0);
                    b.writeShort(0);
                    b.writeShort(0);
                    b.writeShort(0);
                    packets.add(sent(new EntitySpawnS2CPacket(), b, EntitySpawnS2CPacket::new));
                    ids.add(id);
                    if (type != EntityType.ARMOR_STAND) {
                        carriers.add(id);
                        seats.put(id, new ArrayList<>());
                    }
                }
                movers.addAll(ids);
            } else {
                for (int id : vehicles ? carriers : movers) {
                    int events = vehicles ? (rng.chance(0.1) ? 2 : rng.chance(0.4) ? 1 : 0)
                            : (rng.chance(0.15) ? 2 : rng.chance(0.55) ? 1 : 0);
                    for (int k = 0; k < events; k++) {
                        packets.add(event(run, rng, id));
                    }
                }
                if (vehicles) {
                    for (int id : riders) {
                        Integer v = null;
                        for (Map.Entry<Integer, List<Integer>> e : seats.entrySet()) {
                            if (e.getValue().contains(id)) {
                                v = e.getKey();
                            }
                        }
                        if (v == null && rng.chance(0.08)) {
                            int vid = carriers.get(rng.nextInt(carriers.size()));
                            List<Integer> on = seats.get(vid);
                            if (on.size() < (vid == carriers.get(2) ? 1 : 2)) {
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
            }
            j.beginObject();
            j.key("packets").beginArray();
            for (Sent s : packets) {
                j.beginArray().value(s.id()).value(Combat.hex(s.body())).endArray();
                handle(s);
            }
            j.endArray();
            run.world.tickEntities();
            j.key("entities").beginArray();
            for (int id : ids) {
                Entity e = run.world.getEntityById(id);
                j.beginArray().value(id).f64(e.getX()).f64(e.getY()).f64(e.getZ()).f32(e.yaw).f32(e.pitch).endArray();
            }
            j.endArray().endObject();
        }
        j.endArray();
        return j.endObject().toString();
    }

    private static Sent passengers(int vehicle, List<Integer> on) {
        PacketByteBuf b = Harness.buf();
        b.writeVarInt(vehicle);
        b.writeVarInt(on.size());
        for (int id : on) {
            b.writeVarInt(id);
        }
        return sent(new EntityPassengersSetS2CPacket(), b, EntityPassengersSetS2CPacket::new);
    }

    /** One random movement packet for entity {@code id}. */
    private static Sent event(Harness.Run run, Rng rng, int id) {
        PacketByteBuf b = Harness.buf();
        b.writeVarInt(id);
        int kind = rng.nextInt(100);
        int big = rng.chance(0.2) ? 32767 : 6000;
        if (kind < 35) {
            b.writeShort(rng.range(-big, big));
            b.writeShort(rng.range(-1500, 1500));
            b.writeShort(rng.range(-big, big));
            b.writeBoolean(rng.chance(0.5));
            return sent(new EntityS2CPacket.MoveRelative(), b, EntityS2CPacket.MoveRelative::new);
        }
        if (kind < 50) {
            b.writeByte(rng.range(-128, 127));
            b.writeByte(rng.range(-64, 64));
            b.writeBoolean(rng.chance(0.5));
            return sent(new EntityS2CPacket.Rotate(), b, EntityS2CPacket.Rotate::new);
        }
        if (kind < 75) {
            b.writeShort(rng.range(-big, big));
            b.writeShort(rng.range(-1500, 1500));
            b.writeShort(rng.range(-big, big));
            b.writeByte(rng.range(-128, 127));
            b.writeByte(rng.range(-64, 64));
            b.writeBoolean(rng.chance(0.5));
            return sent(new EntityS2CPacket.RotateAndMoveRelative(), b, EntityS2CPacket.RotateAndMoveRelative::new);
        }
        // Teleport: near the drawn position or anywhere around.
        Entity e = run.world.getEntityById(id);
        double x, y, z;
        if (kind < 88) {
            x = e.getX() + rng.range(-100, 100) / 4096.0;
            y = e.getY() + rng.range(-60, 60) / 4096.0;
            z = e.getZ() + rng.range(-100, 100) / 4096.0;
        } else {
            x = rng.range(-81920, 81920) / 4096.0;
            y = 64 + rng.range(-4096, 8192) / 4096.0;
            z = rng.range(-81920, 81920) / 4096.0;
        }
        b.writeDouble(x);
        b.writeDouble(y);
        b.writeDouble(z);
        b.writeByte(rng.range(-128, 127));
        b.writeByte(rng.range(-64, 64));
        b.writeBoolean(rng.chance(0.5));
        return sent(new EntityPositionS2CPacket(), b, EntityPositionS2CPacket::new);
    }

    @SuppressWarnings("unchecked")
    private static void handle(Sent s) {
        Packet<ClientPlayPacketListener> p = (Packet<ClientPlayPacketListener>) s.packet().get();
        Harness.read(p, new PacketByteBuf(Unpooled.wrappedBuffer(s.body())));
        p.apply(Harness.net);
    }
}
