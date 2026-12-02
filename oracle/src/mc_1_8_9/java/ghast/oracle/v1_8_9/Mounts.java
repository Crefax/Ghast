package ghast.oracle.v1_8_9;

import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import io.netty.buffer.Unpooled;
import net.minecraft.client.MinecraftClient;
import net.minecraft.entity.player.ClientPlayerEntity;
import net.minecraft.entity.Entity;
import net.minecraft.entity.LivingEntity;
import net.minecraft.entity.ai.control.BodyControl;
import net.minecraft.entity.mob.MobEntity;
import net.minecraft.entity.passive.HorseBaseEntity;
import net.minecraft.entity.passive.PigEntity;
import net.minecraft.item.ItemStack;
import net.minecraft.item.Items;
import net.minecraft.network.Packet;
import net.minecraft.network.listener.ClientPlayPacketListener;
import net.minecraft.network.packet.s2c.play.EntityPositionS2CPacket;
import net.minecraft.network.packet.s2c.play.EntityS2CPacket;
import net.minecraft.network.packet.s2c.play.EntitySetHeadYawS2CPacket;
import net.minecraft.network.packet.s2c.play.EntityTrackerUpdateS2CPacket;
import net.minecraft.network.packet.s2c.play.EntityVelocityUpdateS2CPacket;
import net.minecraft.network.packet.s2c.play.MobSpawnS2CPacket;
import net.minecraft.util.PacketByteBuf;
import net.minecraft.util.math.Box;

import java.util.ArrayList;
import java.util.List;

import static ghast.oracle.Scenario.BACK;
import static ghast.oracle.Scenario.FORWARD;
import static ghast.oracle.Scenario.JUMP;
import static ghast.oracle.Scenario.LEFT;
import static ghast.oracle.Scenario.RIGHT;
import static ghast.oracle.Scenario.SNEAK;
import static ghast.oracle.Scenario.SPRINT;

/**
 * 1.8.9 living mount cases (horse family, pig): the local player rides a mob the server moves. The mob is
 * spawned by the real spawn-mob handler at setup (with its entity data: horse flags and type, pig saddle),
 * the player boards it by the server's attach-entity packet ({@link Boats.Ride}), and the server moves it
 * with teleport, relative-move, look, move-look, bare entity, head-yaw, velocity and entity-data packets;
 * every packet is written as wire bytes, decoded by the packet's own {@code read} and handed to the real
 * client handler.
 *
 * <p>The 1.8 client does not move a living mount: {@code LivingEntity.travel} only runs on the server
 * ({@code canMoveVoluntarily}), so the mob follows the server's positions by the 3-step interpolation of
 * {@code LivingEntity.tickMovement}. A saddled horse takes its rider's yaw (pitch × 0.5) in its {@code
 * travel} on the client too, and its rearing ("angry", horse flag 64) animation lifts and shifts the rider
 * ({@code HorseBaseEntity.updatePassengerPosition}). The rider's own tick is the boat rider's ({@code
 * tickRiding}: motion zeroed, its own tick, {@code look} + {@code steer_vehicle}, then the seat); on a
 * saddled horse its tick also charges the jump bar and sends the riding-jump action when the jump key is
 * let go. The pig and every other mob only carry the rider ({@code height × 0.75 - 0.35} above them).
 *
 * <p>What is faked: nothing; the attach handler's overlay text needs a HUD the harness does not have, so
 * its steps are applied directly ({@link Boats#apply}). Tick records add {@code vehicle} (the mob after the
 * tick) and {@code jump_bar} (the player's counter and strength).
 */
final class Mounts {
    private Mounts() {}

    static final int GOLDEN_FUZZ = 60;
    static final int MOUNT = 100;
    /** Spawn-mob type ids. */
    static final int HORSE = 100, PIG = 90;

    /** Version setup of a mount case: the mob the server spawns. */
    static final class Setup {
        double x, y, z;
        float yaw, headYaw;
        int type = HORSE;
        /** Horse: entity data 19 (0 horse, 1 donkey, 2 mule, 3 zombie, 4 skeleton). */
        int horseType;
        /** Horse: entity data 16 (int flags: 2 tame, 4 saddled, 64 rearing). Pig: 16 (byte, 1 saddled). */
        int flags;
        /** The player holds a carrot on a stick. */
        boolean carrot;
    }

    static Setup of(Scenario sc) {
        return sc.versionSetup instanceof Setup s ? s : null;
    }

    /** Entity-teleport packet for the mount (absolute fixed-point position, angle bytes). */
    record MountTeleport(int x, int y, int z, int yaw, int pitch, boolean onGround) implements Scenario.VersionEvent {}

    /** Relative-move ({@code look == false}) or move-look packet for the mount (fixed-point bytes, angle bytes). */
    record MountMove(int dx, int dy, int dz, boolean look, int yaw, int pitch, boolean onGround) implements Scenario.VersionEvent {}

    /** Entity-look packet for the mount. */
    record MountLook(int yaw, int pitch, boolean onGround) implements Scenario.VersionEvent {}

    /** The bare entity packet for the mount (no move). */
    record MountIdle() implements Scenario.VersionEvent {}

    /** Head-yaw packet for the mount (angle byte). */
    record MountHeadYaw(int yaw) implements Scenario.VersionEvent {}

    /** Entity-velocity packet for the mount (1/8000 blocks per tick). */
    record MountVelocity(int x, int y, int z) implements Scenario.VersionEvent {}

    /** Entity-data packet for the mount: index 16 (horse: int flags, pig: saddle byte). */
    record MountFlags(int flags) implements Scenario.VersionEvent {}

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

    private static PacketByteBuf buf() {
        return new PacketByteBuf(Unpooled.buffer());
    }

    /** Entity data index 16 in the mob's own type (horse: int, pig: byte). */
    private static void writeFlags(PacketByteBuf b, int type, int flags) {
        if (type == PIG) {
            b.writeByte(16).writeByte(flags);
        } else {
            b.writeByte(2 << 5 | 16).writeInt(flags);
        }
    }

    private static byte angle(float deg) {
        return (byte) Math.floor(deg * 256.0F / 360.0F);
    }

    /** After the player's setup: the server spawns the mob (spawn-mob packet with its entity data). */
    static void setup(Harness.Run run) {
        Setup s = of(run.sc);
        if (s == null) {
            return;
        }
        run.player.setEntityId(1);
        if (s.carrot) {
            run.player.inventory.main[run.player.inventory.selectedSlot] = new ItemStack(Items.CARROT_ON_A_STICK);
        }
        PacketByteBuf b = buf();
        b.writeVarInt(MOUNT);
        b.writeByte(s.type);
        b.writeInt((int) Math.floor(s.x * 32.0)).writeInt((int) Math.floor(s.y * 32.0)).writeInt((int) Math.floor(s.z * 32.0));
        b.writeByte(angle(s.yaw)).writeByte(0).writeByte(angle(s.headYaw));
        b.writeShort(0).writeShort(0).writeShort(0);
        writeFlags(b, s.type, s.flags);
        if (s.type == HORSE) {
            b.writeByte(16 + 3).writeByte(s.horseType);
        }
        b.writeByte(127);
        handle(run, new MobSpawnS2CPacket(), b);
    }

    static boolean apply(Harness.Run run, Scenario.Event e) {
        Setup s = of(run.sc);
        if (e instanceof MountTeleport t) {
            PacketByteBuf b = buf();
            b.writeVarInt(MOUNT);
            b.writeInt(t.x()).writeInt(t.y()).writeInt(t.z());
            b.writeByte(t.yaw()).writeByte(t.pitch()).writeBoolean(t.onGround());
            handle(run, new EntityPositionS2CPacket(), b);
            return true;
        }
        if (e instanceof MountMove m) {
            PacketByteBuf b = buf();
            b.writeVarInt(MOUNT);
            b.writeByte(m.dx()).writeByte(m.dy()).writeByte(m.dz());
            if (m.look()) {
                b.writeByte(m.yaw()).writeByte(m.pitch());
            }
            b.writeBoolean(m.onGround());
            handle(run, m.look() ? new EntityS2CPacket.RotateAndMoveRelative() : new EntityS2CPacket.MoveRelative(), b);
            return true;
        }
        if (e instanceof MountLook l) {
            PacketByteBuf b = buf();
            b.writeVarInt(MOUNT);
            b.writeByte(l.yaw()).writeByte(l.pitch()).writeBoolean(l.onGround());
            handle(run, new EntityS2CPacket.Rotate(), b);
            return true;
        }
        if (e instanceof MountIdle) {
            PacketByteBuf b = buf();
            b.writeVarInt(MOUNT);
            handle(run, new EntityS2CPacket(), b);
            return true;
        }
        if (e instanceof MountHeadYaw h) {
            PacketByteBuf b = buf();
            b.writeVarInt(MOUNT);
            b.writeByte(h.yaw());
            handle(run, new EntitySetHeadYawS2CPacket(), b);
            return true;
        }
        if (e instanceof MountVelocity v) {
            PacketByteBuf b = buf();
            b.writeVarInt(MOUNT);
            b.writeShort(v.x()).writeShort(v.y()).writeShort(v.z());
            handle(run, new EntityVelocityUpdateS2CPacket(), b);
            return true;
        }
        if (e instanceof MountFlags f) {
            PacketByteBuf b = buf();
            b.writeVarInt(MOUNT);
            writeFlags(b, s == null ? HORSE : s.type, f.flags());
            b.writeByte(127);
            handle(run, new EntityTrackerUpdateS2CPacket(), b);
            return true;
        }
        return false;
    }

    // ---- recording --------------------------------------------------------------------------------

    /** The mob after the tick and the player's jump bar (mount cases, while the mob exists). */
    static void tickRecord(Json j, Harness.Run run) {
        if (of(run.sc) == null) {
            return;
        }
        ClientPlayerEntity p = run.player;
        j.key("jump_bar").beginObject().field("counter", Reflect.getInt(ClientPlayerEntity.class, p, "field_6449"))
                .fieldF32("strength", Reflect.getFloat(ClientPlayerEntity.class, p, "field_6450")).endObject();
        if (!(run.world.getEntityById(MOUNT) instanceof MobEntity m)) {
            return;
        }
        Class<?> lc = LivingEntity.class;
        j.key("vehicle").beginObject().field("id", MOUNT).field("type", m instanceof PigEntity ? "pig" : "horse")
                .field("riding", p.vehicle == m);
        j.key("pos").beginArray().f64(m.x).f64(m.y).f64(m.z).endArray();
        j.fieldF32("yaw", m.yaw).fieldF32("pitch", m.pitch).fieldF32("head_yaw", m.headYaw).fieldF32("body_yaw", m.bodyYaw);
        Box bb = m.getBoundingBox();
        j.key("bb").beginArray().f64(bb.minX).f64(bb.minY).f64(bb.minZ).f64(bb.maxX).f64(bb.maxY).f64(bb.maxZ).endArray();
        j.field("on_ground", m.onGround);
        j.fieldF32("height", m.height);
        j.field("lerp_steps", Reflect.getInt(lc, m, "bodyTrackingIncrements"));
        j.key("lerp_target").beginArray().f64(Reflect.getDouble(lc, m, "serverX")).f64(Reflect.getDouble(lc, m, "serverY"))
                .f64(Reflect.getDouble(lc, m, "serverZ")).f64(Reflect.getDouble(lc, m, "serverYaw"))
                .f64(Reflect.getDouble(lc, m, "serverPitch")).endArray();
        BodyControl bc = (BodyControl) Reflect.get(MobEntity.class, m, "bodyControl");
        j.field("body_ticks", Reflect.getInt(BodyControl.class, bc, "activeTicks"))
                .fieldF32("body_last_head_yaw", Reflect.getFloat(BodyControl.class, bc, "lastHeadYaw"));
        if (m instanceof HorseBaseEntity h) {
            j.field("flags", h.getDataTracker().getInt(16)).field("saddled", h.isSaddled());
            j.fieldF32("rearing", Reflect.getFloat(HorseBaseEntity.class, h, "angryAnimationProgress"))
                    .fieldF32("last_rearing", Reflect.getFloat(HorseBaseEntity.class, h, "lastAngryAnimationProgress"));
        } else if (m instanceof PigEntity pig) {
            j.field("saddled", pig.isSaddled());
        }
        j.endObject();
    }

    static boolean event(Json j, Scenario.Event e) {
        if (e instanceof MountTeleport t) {
            j.field("type", "mount_teleport").field("x", t.x()).field("y", t.y()).field("z", t.z()).field("yaw", t.yaw())
                    .field("pitch", t.pitch()).field("on_ground", t.onGround());
        } else if (e instanceof MountMove m) {
            j.field("type", m.look() ? "mount_move_look" : "mount_move").field("dx", m.dx()).field("dy", m.dy()).field("dz", m.dz());
            if (m.look()) {
                j.field("yaw", m.yaw()).field("pitch", m.pitch());
            }
            j.field("on_ground", m.onGround());
        } else if (e instanceof MountLook l) {
            j.field("type", "mount_look").field("yaw", l.yaw()).field("pitch", l.pitch()).field("on_ground", l.onGround());
        } else if (e instanceof MountIdle) {
            j.field("type", "mount_idle");
        } else if (e instanceof MountHeadYaw h) {
            j.field("type", "mount_head_yaw").field("yaw", h.yaw());
        } else if (e instanceof MountVelocity v) {
            j.field("type", "mount_velocity").field("x", v.x()).field("y", v.y()).field("z", v.z());
        } else if (e instanceof MountFlags f) {
            j.field("type", "mount_flags").field("flags", f.flags());
        } else {
            return false;
        }
        return true;
    }

    static Scenario.Event read(com.google.gson.JsonObject ev) {
        return switch (ev.get("type").getAsString()) {
            case "mount_teleport" -> new MountTeleport(ev.get("x").getAsInt(), ev.get("y").getAsInt(), ev.get("z").getAsInt(),
                    ev.get("yaw").getAsInt(), ev.get("pitch").getAsInt(), ev.get("on_ground").getAsBoolean());
            case "mount_move" -> new MountMove(ev.get("dx").getAsInt(), ev.get("dy").getAsInt(), ev.get("dz").getAsInt(), false, 0, 0,
                    ev.get("on_ground").getAsBoolean());
            case "mount_move_look" -> new MountMove(ev.get("dx").getAsInt(), ev.get("dy").getAsInt(), ev.get("dz").getAsInt(), true,
                    ev.get("yaw").getAsInt(), ev.get("pitch").getAsInt(), ev.get("on_ground").getAsBoolean());
            case "mount_look" -> new MountLook(ev.get("yaw").getAsInt(), ev.get("pitch").getAsInt(), ev.get("on_ground").getAsBoolean());
            case "mount_idle" -> new MountIdle();
            case "mount_head_yaw" -> new MountHeadYaw(ev.get("yaw").getAsInt());
            case "mount_velocity" -> new MountVelocity(ev.get("x").getAsInt(), ev.get("y").getAsInt(), ev.get("z").getAsInt());
            case "mount_flags" -> new MountFlags(ev.get("flags").getAsInt());
            default -> null;
        };
    }

    /** The header's {@code setup.ext} of a mount case: the mob's spawn. */
    static void header(Json j, Scenario sc) {
        Setup s = of(sc);
        if (s == null) {
            return;
        }
        j.key("ext").beginObject().key("mount").beginObject();
        j.field("kind", s.type == PIG ? "pig" : "horse").field("id", MOUNT);
        j.key("pos").beginArray().f64(s.x).f64(s.y).f64(s.z).endArray();
        j.fieldF32("yaw", s.yaw).fieldF32("head_yaw", s.headYaw);
        j.field("flags", s.flags);
        if (s.type == HORSE) {
            j.field("horse_type", s.horseType);
        }
        j.field("carrot", s.carrot);
        j.endObject().endObject();
    }

    static void readHeader(Scenario sc, com.google.gson.JsonObject ext) {
        if (!ext.has("mount")) {
            return;
        }
        com.google.gson.JsonObject o = ext.getAsJsonObject("mount");
        com.google.gson.JsonArray p = o.getAsJsonArray("pos");
        Setup s = new Setup();
        s.type = "pig".equals(o.get("kind").getAsString()) ? PIG : HORSE;
        s.x = ScenarioReader.f64(p.get(0));
        s.y = ScenarioReader.f64(p.get(1));
        s.z = ScenarioReader.f64(p.get(2));
        s.yaw = ScenarioReader.f32(o.get("yaw"));
        s.headYaw = ScenarioReader.f32(o.get("head_yaw"));
        s.flags = o.get("flags").getAsInt();
        s.horseType = o.has("horse_type") ? o.get("horse_type").getAsInt() : 0;
        s.carrot = o.get("carrot").getAsBoolean();
        sc.versionSetup = s;
    }

    // ---- cases ------------------------------------------------------------------------------------

    static final int SADDLED = 4, TAME = 2, REARING = 64;

    private static void addEvent(Scenario sc, int tick, Scenario.Event e) {
        Scenario.Tick tk = sc.ticks.get(tick);
        List<Scenario.Event> events = new ArrayList<>(tk.events());
        events.add(e);
        sc.ticks.set(tick, new Scenario.Tick(tk.keys(), tk.yaw(), tk.pitch(), List.copyOf(events)));
    }

    /** A case with a mob at a position; the player boards it in the first tick. */
    private static Scenario mount(Scenario sc, int type, int horseType, int flags, double x, double y, double z, float yaw) {
        Setup s = new Setup();
        s.type = type;
        s.horseType = horseType;
        s.flags = flags;
        s.x = x;
        s.y = y;
        s.z = z;
        s.yaw = yaw;
        s.headYaw = yaw;
        sc.versionSetup = s;
        addEvent(sc, 0, new Boats.Ride(true));
        return sc;
    }

    private static Scenario horse(Scenario sc, int flags, double x, double y, double z, float yaw) {
        return mount(sc, HORSE, 0, flags, x, y, z, yaw);
    }

    private static Scenario flat(String name) {
        return new Scenario(name).fill(-24, 63, -24, 24, 63, 24, Blocks.STONE, 0);
    }

    /** The server walking the mount: a relative move of (dx, dy, dz) / 32 blocks every tick in [from, to). */
    private static void walk(Scenario sc, int from, int to, int dx, int dy, int dz) {
        for (int t = from; t < to && t < sc.ticks.size(); t++) {
            addEvent(sc, t, new MountMove(dx, dy, dz, false, 0, 0, true));
        }
    }

    static List<Scenario> golden() {
        List<Scenario> l = new ArrayList<>(all());
        for (int i = 0; i < GOLDEN_FUZZ; i++) {
            l.add(fuzz(1, i, 60));
        }
        return l;
    }

    static List<Scenario> all() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        int saddled = TAME | SADDLED;

        Scenario walk = horse(flat("horse_walk").desc("a saddled horse the server walks and turns (move-look); the rider looks around")
                .spawn(1.5, 64, 0.5, 0, 0).run(5, 0).run(30, FORWARD, 20, 10).run(20, FORWARD | LEFT, -40, -30).run(15, BACK, 80, 0)
                .run(10, 0), saddled, 0.5, 64, 0.5, 0.0F);
        walk(walk, 3, 35, 2, 0, 9);
        for (int t = 35; t < 55; t += 2) {
            addEvent(walk, t, new MountMove(-6, 0, 5, true, 20 + t, 0, true));
        }
        l.add(walk);

        Scenario bar = horse(flat("horse_jump_bar").desc("the jump bar: holds of 1, 5, 9, 10, 11, 20 and 40 ticks, a re-press inside the cooldown")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(1, JUMP).run(3, 0).run(5, JUMP).run(12, 0).run(9, JUMP).run(12, 0).run(10, JUMP)
                .run(12, 0).run(11, JUMP).run(12, 0).run(20, JUMP | FORWARD).run(12, 0).run(40, JUMP).run(4, 0).run(6, JUMP).run(15, 0),
                saddled, 0.5, 64, 0.5, 0.0F);
        l.add(bar);

        Scenario rear = horse(flat("horse_rearing").desc("a saddled horse rears (flag 64) while the rider turns: the seat moves with the body yaw")
                .spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(10, 0, 45, 0).run(10, FORWARD, 170, 20).run(10, 0, -120, 0).run(20, 0, 10, 0),
                saddled, 0.5, 64, 0.5, 0.0F);
        addEvent(rear, 6, new MountFlags(saddled | REARING));
        addEvent(rear, 20, new MountFlags(saddled));
        addEvent(rear, 30, new MountFlags(saddled | REARING));
        addEvent(rear, 33, new MountFlags(saddled));
        walk(rear, 8, 30, 3, 0, -4);
        l.add(rear);

        Scenario wild = horse(flat("horse_untamed_rearing").desc("an untamed horse without saddle rears and turns by the server (taming)")
                .spawn(1.5, 64, 0.5, 0, 0).run(5, 0).run(15, FORWARD, 30, 0).run(10, JUMP, -30, 0).run(20, 0), 0, 0.5, 64, 0.5, 90.0F);
        addEvent(wild, 4, new MountHeadYaw(40));
        addEvent(wild, 8, new MountFlags(REARING));
        addEvent(wild, 9, new MountLook(-50, 0, true));
        addEvent(wild, 12, new MountHeadYaw(-90));
        addEvent(wild, 18, new MountFlags(0));
        walk(wild, 20, 26, 4, 0, 1);
        addEvent(wild, 30, new MountHeadYaw(100));
        addEvent(wild, 31, new MountFlags(REARING));
        addEvent(wild, 40, new Boats.Ride(false));
        l.add(wild);

        String[] kinds = {"horse", "donkey", "mule", "zombie_horse", "skeleton_horse"};
        for (int k = 1; k < kinds.length; k++) {
            Scenario sc = mount(flat(kinds[k] + "_ride").desc("ride a saddled " + kinds[k].replace('_', ' ') + ": walk, jump bar, rearing")
                    .spawn(0.5, 64, 1.5, 0, 0).run(4, 0).run(15, FORWARD | JUMP, -20, 0).run(10, 0).run(8, JUMP).run(5, 0), HORSE, k,
                    saddled, 0.5, 64, 0.5, 0.0F);
            walk(sc, 2, 20, -3, 0, 7);
            addEvent(sc, 22, new MountFlags(saddled | REARING));
            addEvent(sc, 28, new MountFlags(saddled));
            l.add(sc);
        }

        Scenario off = horse(flat("horse_saddle_removed").desc("the saddle goes (flags) mid-charge, comes back: the jump bar stops and restarts")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(12, JUMP).run(6, 0).run(14, JUMP).run(10, 0), saddled, 0.5, 64, 0.5, 0.0F);
        addEvent(off, 8, new MountFlags(TAME));
        addEvent(off, 20, new MountFlags(saddled));
        l.add(off);

        Scenario pig = mount(flat("pig_saddled").desc("a saddled pig without carrot on a stick: the server moves it, the rider looks around")
                .spawn(1.5, 64, 0.5, 0, 0).run(5, 0).run(20, FORWARD, 60, 30).run(10, JUMP | FORWARD, -100, -10).run(10, SNEAK), PIG, 0, 1,
                0.5, 64, 0.5, 0.0F);
        walk(pig, 3, 30, 4, 0, 2);
        l.add(pig);

        Scenario carrot = mount(flat("pig_carrot_on_a_stick").desc("a saddled pig steered with a carrot on a stick (moved by the server)")
                .spawn(1.5, 64, 0.5, 0, 0).run(5, 0).run(30, FORWARD, 30, 0).run(10, JUMP, -60, 0).run(5, 0), PIG, 0, 1, 0.5, 64, 0.5, 0.0F);
        of(carrot).carrot = true;
        walk(carrot, 3, 40, 3, 0, 6);
        addEvent(carrot, 20, new MountFlags(0));
        l.add(carrot);

        Scenario ceiling = horse(flat("horse_low_ceiling").desc("under a low ceiling and against a wall: the rider's own tick collides first")
                .fill(-3, 66, 3, 3, 66, 12, Blocks.STONE, 0).fill(-3, 64, 14, 3, 67, 14, Blocks.STONE, 0).spawn(0.5, 64, 0.5, 0, 0)
                .run(60, JUMP | FORWARD), saddled, 0.5, 64, 0.5, 0.0F);
        walk(ceiling, 3, 55, 0, 0, 7);
        l.add(ceiling);

        Scenario water = horse(flat("horse_water").desc("walked into and through water: the rider touches water, swims up in it")
                .fill(-3, 63, 4, 3, 63, 9, Blocks.WATER, 0).fill(-3, 64, 6, 3, 66, 7, Blocks.WATER, 0).spawn(0.5, 64, 0.5, 0, 0)
                .run(60, JUMP | FORWARD), saddled, 0.5, 64, 0.5, 0.0F);
        walk(water, 3, 50, 0, 0, 6);
        l.add(water);

        Scenario slope = horse(flat("horse_slope").desc("the server walks the horse up blocks and slabs and drops it (moves with dy)")
                .fill(-3, 64, 5, 3, 64, 6, Blocks.STONE_SLAB, 0).fill(-3, 64, 7, 3, 64, 12, Blocks.STONE, 0).spawn(0.5, 64, 0.5, 0, 0)
                .run(50, FORWARD), saddled, 0.5, 64, 0.5, 0.0F);
        walk(slope, 3, 18, 0, 0, 9);
        for (int t = 18; t < 22; t++) {
            addEvent(slope, t, new MountMove(0, 8, 9, false, 0, 0, true));
        }
        walk(slope, 22, 30, 0, 0, 9);
        walk(slope, 30, 34, 0, -24, 9);
        l.add(slope);

        Scenario moves = horse(flat("horse_server_moves").desc("teleports near and far, looks, bare entity packets, head yaw and velocity")
                .spawn(0.5, 64, 0.5, 0, 0).run(70, FORWARD, 30, 0), saddled, 0.5, 64, 0.5, 0.0F);
        addEvent(moves, 5, new MountVelocity(1500, 400, -900));
        addEvent(moves, 8, new MountTeleport(16, 64 * 32, 16, 10, 0, true));
        addEvent(moves, 9, new MountMove(3, 0, 5, false, 0, 0, true));
        addEvent(moves, 10, new MountIdle());
        addEvent(moves, 14, new MountTeleport(5 * 32, 64 * 32, 3 * 32, -60, 10, true));
        addEvent(moves, 15, new MountLook(30, -5, false));
        addEvent(moves, 20, new MountHeadYaw(100));
        addEvent(moves, 25, new MountMove(-40, 0, 20, true, 64, 0, true));
        addEvent(moves, 26, new MountIdle());
        addEvent(moves, 27, new MountIdle());
        addEvent(moves, 40, new MountTeleport(5 * 32 + 1, 64 * 32, 3 * 32, 0, 0, true));
        addEvent(moves, 50, new MountTeleport(-8 * 32, 66 * 32, -2 * 32, 100, 0, false));
        l.add(moves);

        Scenario dismount = horse(flat("horse_dismount").desc("sneak (only in steer_vehicle), the server takes the player off, the player walks on")
                .spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(15, FORWARD).run(5, FORWARD | SNEAK).run(20, FORWARD), saddled, 0.5, 64, 0.5, 0.0F);
        walk(dismount, 3, 22, 0, 0, 8);
        addEvent(dismount, 24, new Boats.Ride(false));
        l.add(dismount);

        Scenario charged = horse(flat("horse_dismount_charged").desc("off the horse with the jump bar charged, on again inside the cooldown")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(8, JUMP).run(2, 0).run(6, JUMP).run(3, 0).run(10, JUMP).run(5, 0),
                saddled, 0.5, 64, 0.5, 0.0F);
        addEvent(charged, 7, new Boats.Ride(false));
        addEvent(charged, 9, new Boats.Ride(true));
        addEvent(charged, 14, new Boats.Ride(false));
        addEvent(charged, 15, new Boats.Ride(true));
        l.add(charged);

        Scenario creative = horse(flat("horse_creative_flight_keys").desc("creative rider double-taps jump on a horse: abilities before the riding jump")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(1, JUMP).run(1, 0).run(4, JUMP).run(3, 0).run(1, JUMP).run(1, 0).run(1, JUMP)
                .run(10, 0), saddled, 0.5, 64, 0.5, 0.0F);
        creative.mode(Scenario.GameMode.CREATIVE);
        creative.allowFlying = true;
        l.add(creative);

        Scenario sprint = horse(flat("horse_rider_sprint").desc("sprint and sneak keys on a horse (the rider's own tick; no entity actions sent)")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(10, FORWARD | SPRINT).run(5, FORWARD).run(1, 0).run(3, FORWARD).run(1, 0)
                .run(8, FORWARD).run(6, SNEAK | FORWARD).run(5, 0), saddled, 0.5, 64, 0.5, 0.0F);
        walk(sprint, 3, 30, 0, 0, 10);
        l.add(sprint);
        return l;
    }

    /**
     * Dismount placements (golden {@code dismounts.jsonl.gz}): the server takes the player off a horse or
     * a pig standing on stone and teleports it above the ground (on the mount's back, to the side, high
     * up), in either order with the attach packet; then free ticks while the player falls through the
     * mount or next to it.
     */
    static List<Scenario> dismounts() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        int saddled = TAME | SADDLED;
        // {dx, y above the ground, dz}: the server's EntityPlayerMP.mountEntity(null) puts the player on
        // top of the mount (the mount's height: horse 1.6, pig 0.9); others to the side / higher.
        double[][] spots = {{0.0, 1.6, 0.0}, {0.0, 0.9, 0.0}, {1.2, 0.4, 0.0}, {0.0, 1.2, 0.6}, {0.0, 0.05, 0.0}, {0.0, 1.85, 0.0}, {0.4, 1.85, -0.5}};
        for (int k = 0; k < spots.length; k++) {
            for (int kind = 0; kind < 2; kind++) {
                boolean pig = kind == 1;
                for (int order = 0; order < 2; order++) {
                    double[] sp = spots[k];
                    Scenario sc = mount(flat("dismount_" + (pig ? "pig" : "horse") + "_" + k + (order == 0 ? "" : "_teleport_first"))
                            .desc("off the " + (pig ? "pig" : "horse") + " by the server, placed " + sp[1] + " above the ground")
                            .spawn(0.5, 64, 0.5, 0, 0).run(8, 0).run(30, 0), pig ? PIG : HORSE, 0, pig ? 1 : saddled, 0.5, 64, 0.5, 0.0F);
                    Scenario.Teleport tp = new Scenario.Teleport(0.5 + sp[0], 64 + sp[1], 0.5 + sp[2], 0.0F, 0.0F);
                    if (order == 0) {
                        addEvent(sc, 8, new Boats.Ride(false));
                        addEvent(sc, 8, tp);
                    } else {
                        addEvent(sc, 8, tp);
                        addEvent(sc, 8, new Boats.Ride(false));
                    }
                    l.add(sc);
                }
            }
        }
        return l;
    }

    /**
     * Randomized mount cases: stone with patches of slabs, water, soul sand, glass, cobwebs and ceilings around a
     * horse (any kind, saddled or not, tame or not) or a pig (saddled or not, with or without a carrot on a stick)
     * the player boards in the first tick; the server walks it with relative and move-look packets (every 1-4
     * ticks), teleports it near and far, turns its head and sends looks, bare entity packets, velocity and entity
     * data (saddle, rearing); random keys with jump holds of random length and looks; sometimes a dismount and a
     * re-board. Cases get a {@code _mt} suffix.
     */
    static Scenario fuzz(long seed, int index, int ticks) {
        Harness.init();
        Rng x = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x6d6f756e74L);
        Scenario sc = new Scenario("fuzz_s" + seed + "_" + index + "_mt");
        sc.fill(-32, 63, -32, 32, 63, 32, Blocks.STONE, 0);
        int[][] blocks = {{Blocks.WATER, 0}, {Blocks.STONE, 0}, {Blocks.STONE_SLAB, 0}, {Blocks.GLASS, 0}, {Blocks.SOUL_SAND, 0},
                {Blocks.WEB, 0}, {Blocks.LAVA, 0}, {Blocks.LADDER, 2}, {Blocks.AIR, 0}, {Blocks.FENCE, 0}};
        int patches = x.range(2, 10);
        for (int i = 0; i < patches; i++) {
            int cx = x.range(-12, 12), cz = x.range(-12, 12), r = x.range(1, 5);
            int[] b = blocks[x.nextInt(blocks.length)];
            int y0 = x.chance(0.5) ? 63 : 64, y1 = y0 + x.range(0, 2);
            sc.fill(cx - r, y0, cz - r, cx + r, y1, cz + r, b[0], b[1]);
        }
        if (x.chance(0.4)) {
            int cx = x.range(-8, 8), cz = x.range(-8, 8);
            int y = 65 + x.range(0, 2);
            sc.fill(cx - 4, y, cz - 4, cx + 4, y + 1, cz + 4, Blocks.STONE, 0);
        }
        boolean pig = x.chance(0.3);
        int type = pig ? PIG : HORSE;
        int flags;
        if (pig) {
            flags = x.chance(0.8) ? 1 : 0;
        } else {
            flags = (x.chance(0.8) ? SADDLED : 0) | (x.chance(0.8) ? TAME : 0) | (x.chance(0.15) ? REARING : 0);
        }
        double mx = x.range(-3, 3) + 0.5, mz = x.range(-3, 3) + 0.5;
        float yaw = (float) (x.nextDouble() * 360 - 180);
        sc.spawn(mx + x.range(-1, 1), 64.5, mz + x.range(-1, 1), yaw, 0);
        if (x.chance(0.1)) {
            sc.mode(Scenario.GameMode.CREATIVE);
            sc.allowFlying = true;
        }
        float look = yaw, pitch = 0;
        int[] keySets = {0, 0, FORWARD, FORWARD | LEFT, JUMP, JUMP, JUMP | FORWARD, SPRINT | FORWARD, BACK, LEFT | RIGHT, SNEAK, RIGHT};
        int keys = 0;
        for (int t = 0; t < ticks; t++) {
            if (x.chance(0.15)) {
                keys = keySets[x.nextInt(keySets.length)];
            }
            if (x.chance(0.25)) {
                look += (float) ((x.nextDouble() - 0.5) * 120);
                pitch = (float) Math.max(-90, Math.min(90, pitch + (x.nextDouble() - 0.5) * 50));
            }
            sc.run(1, keys, look, pitch);
        }
        mount(sc, type, pig ? 0 : x.range(0, 4), flags, mx, 64, mz, yaw);
        of(sc).headYaw = (float) (x.nextDouble() * 360 - 180);
        of(sc).carrot = pig && x.chance(0.5);
        int vx = x.range(-12, 12), vy = 0, vz = x.range(-12, 12);
        int every = x.chance(0.5) ? 1 : x.range(2, 4);
        for (int t = 2; t < ticks; t++) {
            if (x.chance(0.05)) {
                vx = x.range(-12, 12);
                vz = x.range(-12, 12);
                vy = x.chance(0.2) ? x.range(-10, 10) : 0;
            }
            if (t % every == 0) {
                int dx = Math.max(-128, Math.min(127, vx * every)), dy = Math.max(-128, Math.min(127, vy * every));
                int dz = Math.max(-128, Math.min(127, vz * every));
                boolean ground = x.chance(0.8);
                if (x.chance(0.3)) {
                    addEvent(sc, t, new MountMove(dx, dy, dz, true, x.range(-128, 127), x.range(-30, 30), ground));
                } else {
                    addEvent(sc, t, new MountMove(dx, dy, dz, false, 0, 0, ground));
                }
            }
            if (x.chance(0.02)) {
                double spread = x.chance(0.3) ? 0.01 : 8;
                addEvent(sc, t, new MountTeleport((int) Math.floor((mx + (x.nextDouble() - 0.5) * spread) * 32),
                        (int) Math.floor((64 + x.nextDouble() * Math.min(spread, 1)) * 32), (int) Math.floor((mz + (x.nextDouble() - 0.5) * spread) * 32),
                        x.range(-128, 127), 0, x.chance(0.8)));
            }
            if (x.chance(0.03)) {
                addEvent(sc, t, new MountLook(x.range(-128, 127), x.range(-30, 30), x.chance(0.8)));
            }
            if (x.chance(0.02)) {
                addEvent(sc, t, new MountIdle());
            }
            if (x.chance(0.05)) {
                addEvent(sc, t, new MountHeadYaw(x.range(-128, 127)));
            }
            if (x.chance(0.02)) {
                addEvent(sc, t, new MountVelocity(x.range(-3000, 3000), x.range(-800, 800), x.range(-3000, 3000)));
            }
            if (x.chance(0.03)) {
                int f = pig ? (x.chance(0.7) ? 1 : 0)
                        : (x.chance(0.8) ? SADDLED : 0) | (x.chance(0.8) ? TAME : 0) | (x.chance(0.35) ? REARING : 0);
                addEvent(sc, t, new MountFlags(f));
            }
        }
        if (x.chance(0.2)) {
            int off = x.range(ticks / 2, ticks - 2);
            addEvent(sc, off, new Boats.Ride(false));
            if (x.chance(0.5)) {
                addEvent(sc, Math.min(ticks - 1, off + x.range(0, 3)), new Boats.Ride(true));
            }
        }
        sc.description = "randomized mount case: horse kinds or a pig, saddle and rearing data; the server's moves, looks and teleports; keys";
        return sc;
    }

    // ---- boarding a mount the server has moved ---------------------------------------------------

    /** Board cases in the golden file ({@code mounts_board.jsonl.gz}): fuzz cases of seed 1. */
    static final int BOARD_GOLDEN = 24;

    static List<Scenario> boardGolden() {
        List<Scenario> l = new ArrayList<>();
        for (int i = 0; i < BOARD_GOLDEN; i++) {
            l.add(boardFuzz(1, i, 50));
        }
        return l;
    }

    /**
     * Randomized boarding cases ({@code _mb} suffix): the mob is spawned and watched for 1 to 40 ticks
     * while the server walks it (relative moves and move-looks every 1-3 ticks, looks, head yaw, bare
     * entity packets, velocity, teleports near and far, the saddle and rearing flags) with the player
     * standing next to it; the server seats the player at a random tick (often in the batch of a move)
     * and the case rides on with random keys and jump holds; sometimes a dismount and a re-board.
     */
    static Scenario boardFuzz(long seed, int index, int ticks) {
        Harness.init();
        Rng x = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x626f617264L);
        Scenario sc = new Scenario("fuzz_s" + seed + "_" + index + "_mb");
        sc.fill(-32, 63, -32, 32, 63, 32, Blocks.STONE, 0);
        boolean pig = x.chance(0.3);
        int flags = pig ? (x.chance(0.8) ? 1 : 0) : (x.chance(0.85) ? SADDLED : 0) | TAME | (x.chance(0.3) ? REARING : 0);
        double mx = x.range(-2, 2) + 0.5, mz = x.range(-2, 2) + 0.5;
        float yaw = (float) (x.nextDouble() * 360 - 180);
        double a = x.nextDouble() * Math.PI * 2, dist = 1.2 + x.nextDouble() * 1.5;
        double px = mx + Math.cos(a) * dist, pz = mz + Math.sin(a) * dist;
        float look = (float) Math.toDegrees(Math.atan2(-(mx - px), mz - pz)), pitch = 0;
        sc.spawn(px, 64, pz, look, 0);
        int watch = x.range(1, Math.min(40, ticks - 10));
        int[] keySets = {0, 0, FORWARD, FORWARD | LEFT, JUMP, JUMP, JUMP | FORWARD, SPRINT | FORWARD, BACK, RIGHT};
        int keys = 0;
        for (int t = 0; t < ticks; t++) {
            if (t >= watch && x.chance(0.15)) {
                keys = keySets[x.nextInt(keySets.length)];
            }
            if (x.chance(0.25)) {
                look += (float) ((x.nextDouble() - 0.5) * 120);
                pitch = (float) Math.max(-90, Math.min(90, pitch + (x.nextDouble() - 0.5) * 50));
            }
            sc.run(1, t < watch ? 0 : keys, look, pitch);
        }
        Setup s = new Setup();
        s.type = pig ? PIG : HORSE;
        s.horseType = pig ? 0 : x.range(0, 4);
        s.flags = flags;
        s.x = mx;
        s.y = 64;
        s.z = mz;
        s.yaw = yaw;
        s.headYaw = (float) (x.nextDouble() * 360 - 180);
        s.carrot = pig && x.chance(0.5);
        sc.versionSetup = s;
        int vx = 0, vz = 0;
        int every = x.chance(0.6) ? 1 : x.range(2, 3);
        int fx = (int) Math.floor(mx * 32), fz = (int) Math.floor(mz * 32);
        for (int t = 0; t < ticks; t++) {
            if (x.chance(0.15)) {
                if (x.chance(0.3)) {
                    vx = 0;
                    vz = 0;
                } else {
                    vx = x.range(-9, 9);
                    vz = x.range(-9, 9);
                }
                if (x.chance(0.5)) {
                    addEvent(sc, t, new MountVelocity(vx * 250, x.chance(0.7) ? -627 : x.range(-800, 800), vz * 250));
                }
            }
            if (t % every == 0 && (vx != 0 || vz != 0)) {
                int dx = vx * every, dz = vz * every, dy = x.chance(0.1) ? x.range(-4, 4) : 0;
                fx += dx;
                fz += dz;
                boolean ground = x.chance(0.85);
                if (x.chance(0.5)) {
                    addEvent(sc, t, new MountMove(dx, dy, dz, true, x.range(-128, 127), 0, ground));
                } else {
                    addEvent(sc, t, new MountMove(dx, dy, dz, false, 0, 0, ground));
                }
            } else if (x.chance(0.05)) {
                addEvent(sc, t, new MountLook(x.range(-128, 127), 0, x.chance(0.8)));
            } else if (x.chance(0.03)) {
                addEvent(sc, t, new MountIdle());
            }
            if (x.chance(0.2)) {
                addEvent(sc, t, new MountHeadYaw(x.range(-128, 127)));
            }
            if (x.chance(0.025)) {
                // Near (within 1/32: the client keeps its position) or a few blocks off.
                int sp = x.chance(0.5) ? 0 : 96;
                fx += sp == 0 ? 0 : x.range(-sp, sp);
                fz += sp == 0 ? 0 : x.range(-sp, sp);
                addEvent(sc, t, new MountTeleport(fx, 64 * 32, fz, x.range(-128, 127), 0, x.chance(0.8)));
            }
            if (x.chance(t < watch ? 0.05 : 0.02)) {
                int f = pig ? (x.chance(0.8) ? 1 : 0) : (flags & ~REARING) | (x.chance(0.5) ? REARING : 0);
                addEvent(sc, t, new MountFlags(f));
            }
        }
        addEvent(sc, watch, new Boats.Ride(true));
        if (x.chance(0.15)) {
            int off = x.range(watch + 5, ticks - 2);
            addEvent(sc, off, new Boats.Ride(false));
            if (x.chance(0.5)) {
                addEvent(sc, Math.min(ticks - 1, off + x.range(1, 6)), new Boats.Ride(true));
            }
        }
        sc.description = "randomized boarding: a " + (pig ? "pig" : "horse") + " watched for " + watch + " ticks while the server walks it";
        return sc;
    }
}
