package ghast.oracle.v1_12_2;

import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import io.netty.buffer.Unpooled;
import net.minecraft.client.MinecraftClient;
import net.minecraft.entity.Entity;
import net.minecraft.entity.EntityType;
import net.minecraft.entity.LivingEntity;
import net.minecraft.entity.attribute.EntityAttributeInstance;
import net.minecraft.entity.attribute.EntityAttributes;
import net.minecraft.entity.ai.control.BodyControl;
import net.minecraft.entity.data.TrackedData;
import net.minecraft.entity.AbstractHorseEntity;
import net.minecraft.entity.mob.MobEntity;
import net.minecraft.entity.passive.PigEntity;
import net.minecraft.entity.player.ClientPlayerEntity;
import net.minecraft.network.Packet;
import net.minecraft.network.listener.ClientPlayPacketListener;
import net.minecraft.network.packet.s2c.play.EntityAttributesS2CPacket;
import net.minecraft.network.packet.s2c.play.EntityTrackerUpdateS2CPacket;
import net.minecraft.network.packet.s2c.play.MobSpawnS2CPacket;
import net.minecraft.util.PacketByteBuf;
import net.minecraft.util.math.Box;
import net.minecraft.world.World;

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
 * 1.12.2 living mounts: the local player rides a horse, donkey, mule, skeleton or zombie horse, a
 * llama or a pig. The mount is spawned by the real spawn-mob handler (its entity data in the packet:
 * the horse status byte, the pig's saddle) and gets its movement speed and jump strength from the
 * real entity-properties handler; the player boards it by the server's set-passengers packet
 * ({@link Boats.Ride}), the server corrects it with move-vehicle packets ({@link Boats.VehicleMove}),
 * may change its entity data (the pig's boost time, the horse status byte) and the player's held item
 * ({@link Elytra.Equip}, a carrot on a stick for the pig). Every packet is written as wire bytes and
 * decoded by the packet's own {@code read}, then handed to the real client handler.
 *
 * <p>The client then ticks the mount in {@code World.tickEntities}: the first passenger is the main
 * player, so {@code Entity.method_13003} (the passenger steers) holds and the mount ignores the
 * server's position interpolation and runs its own travel ({@code LivingEntity.method_2657} via the
 * overrides of {@code AbstractHorseEntity} and {@code PigEntity}); the player ticks as its passenger
 * right after it ({@code tickRiding}: the jump bar of a saddled horse, {@code look},
 * {@code steer_vehicle} and {@code vehicle_move}), then the mount seats it.
 *
 * <p>What is faked: nothing beyond {@link Ent}'s. The spawn and entity-data packets are built from a
 * template entity of the same type in the client world (never added to it), so the packet carries
 * exactly the entity data a server entity in that state would send. The server's own entity-data
 * echoes (the rearing bit after a riding jump) are not sent. The mount's ambient sound timer is held
 * back: the client plays a mob's ambient sound when its unseeded entity random says so, and a horse's
 * ambient sound makes it rear one time in ten ({@code AbstractHorseEntity.ambientSound}), which no
 * replay can predict (a real client's horse rears at random moments the server cannot know either). Tick records carry {@code vehicle}: the
 * mount's state after the tick, and {@code rider}: the player's jump bar.
 */
final class Mounts {
    private Mounts() {}

    static final int GOLDEN_FUZZ = 80;
    static final int MOUNT = 100;

    /** Horse status bits ({@code AbstractHorseEntity.field_15496}). */
    static final int TAME = 2, SADDLED = 4, REARING = 32;

    /** Version setup of a mount case. */
    static final class Setup extends Ent.Setup {
        /**
         * The player boards later (header {@code watch}): until then the tick records carry the
         * mount as the client watches it ({@code watched}).
         */
        boolean watch;
        /** The velocity of the mount's spawn packet (1/8000 block per tick; null: none). */
        int[] spawnVelocity;
    }

    static Setup of(Scenario sc) {
        return sc.versionSetup instanceof Setup s ? s : null;
    }

    static Setup setup(Scenario sc) {
        if (!(sc.versionSetup instanceof Setup)) {
            Ent.Setup old = Ent.of(sc);
            Setup s = new Setup();
            if (old != null) {
                s.events.addAll(old.events);
            }
            sc.versionSetup = s;
        }
        return (Setup) sc.versionSetup;
    }

    /**
     * Spawn-mob packet of a mount with its entity data ({@code flags}: the horse status byte;
     * {@code saddle}: the pig's saddle), then the entity-properties packet with the movement speed
     * base and, for the horse family, the jump strength base.
     */
    record Mount(int id, String type, double x, double y, double z, float yaw, int flags, boolean saddle, double speed, double jump)
            implements Scenario.VersionEvent {}

    /** Entity-data packet: the horse status byte of entity {@code id}. */
    record HorseFlags(int id, int flags) implements Scenario.VersionEvent {}

    /** Entity-data packet: the pig's boost time (what the server sends when a carrot on a stick is used). */
    record Boost(int id, int time) implements Scenario.VersionEvent {}

    /** Velocity packet of entity {@code id} (1/8000 block per tick). */
    record Velocity(int id, int x, int y, int z) implements Scenario.VersionEvent {}

    /** Head-yaw packet of entity {@code id}. */
    record HeadYaw(int id, float yaw) implements Scenario.VersionEvent {}

    /** Relative move with a look (deltas in 1/4096 blocks, pitch 0) of entity {@code id}. */
    record MoveLook(int id, int dx, int dy, int dz, float yaw, boolean onGround) implements Scenario.VersionEvent {}

    /** Look packet (pitch 0) of entity {@code id}. */
    record Look(int id, float yaw, boolean onGround) implements Scenario.VersionEvent {}

    /**
     * A clientbound entity packet as its wire bytes ({@code name}: minecraft-data's 1.12.2 name):
     * ghast-client recordings of riding sessions ({@code oracle/run.sh replay --in}) carry every
     * packet of a living mount from its spawn on (the setup has the player's real entity id). The
     * real packet class decodes the bytes and the real network handler applies it; set-passengers
     * goes through {@link Boats.Ride} (the handler without its overlay message). A spawned mob never
     * plays its ambient sound (as in the cases: a horse's makes it rear at random).
     */
    record EntityPacket(String name, String hex) implements Scenario.VersionEvent {}

    /** The harness's angle byte: {@code floor(yaw * 256 / 360)}. */
    private static int angle(float yaw) {
        return (byte) Math.floor(yaw * 256.0F / 360.0F);
    }

    // ---- packets --------------------------------------------------------------------------------

    @SuppressWarnings("unchecked")
    private static void handle(Packet<?> p, PacketByteBuf b, Harness.Run run) {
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

    private static void entityPacket(Harness.Run run, EntityPacket p) {
        byte[] bytes = new byte[p.hex().length() / 2];
        for (int i = 0; i < bytes.length; i++) {
            bytes[i] = (byte) Integer.parseInt(p.hex().substring(2 * i, 2 * i + 2), 16);
        }
        PacketByteBuf b = new PacketByteBuf(Unpooled.wrappedBuffer(bytes));
        if (p.name().equals("set_passengers")) {
            int vehicle = b.readVarInt();
            int[] passengers = new int[b.readVarInt()];
            for (int i = 0; i < passengers.length; i++) {
                passengers[i] = b.readVarInt();
            }
            if (b.readableBytes() != 0) {
                throw new IllegalStateException("unread bytes in set_passengers");
            }
            Boats.apply(run, new Boats.Ride(vehicle, passengers));
            return;
        }
        if (p.name().equals("vehicle_move")) {
            // Through Boats.VehicleMove: the handler's answer goes to the connection, which the
            // harness captures there.
            Boats.apply(run, new Boats.VehicleMove(b.readDouble(), b.readDouble(), b.readDouble(), b.readFloat(), b.readFloat()));
            return;
        }
        Packet<?> packet = switch (p.name()) {
            case "spawn_entity_living" -> new MobSpawnS2CPacket();
            case "entity_metadata" -> new EntityTrackerUpdateS2CPacket();
            case "entity_update_attributes" -> new EntityAttributesS2CPacket();
            case "entity_velocity" -> new net.minecraft.network.packet.s2c.play.EntityVelocityUpdateS2CPacket();
            case "rel_entity_move" -> new net.minecraft.network.packet.s2c.play.EntityS2CPacket.MoveRelative();
            case "entity_move_look" -> new net.minecraft.network.packet.s2c.play.EntityS2CPacket.RotateAndMoveRelative();
            case "entity_look" -> new net.minecraft.network.packet.s2c.play.EntityS2CPacket.Rotate();
            case "entity_teleport" -> new net.minecraft.network.packet.s2c.play.EntityPositionS2CPacket();
            case "entity_head_rotation" -> new net.minecraft.network.packet.s2c.play.EntitySetHeadYawS2CPacket();
            case "entity_equipment" -> new net.minecraft.network.packet.s2c.play.EntityEquipmentUpdateS2CPacket();
            case "entity_destroy" -> new net.minecraft.network.packet.s2c.play.EntitiesDestroyS2CPacket();
            default -> throw new IllegalArgumentException("entity packet " + p.name());
        };
        handle(packet, b, run);
        if (packet instanceof MobSpawnS2CPacket s && run.world.getEntityById(s.getId()) instanceof MobEntity mob) {
            mob.ambientSoundChance = -1_000_000_000;
        }
    }

    private static PacketByteBuf write(Packet<?> p) {
        PacketByteBuf b = new PacketByteBuf(Unpooled.buffer());
        try {
            p.write(b);
        } catch (java.io.IOException e) {
            throw new IllegalStateException(e);
        }
        return b;
    }

    /** A template entity of {@code type} in the client world (not added to it). */
    private static LivingEntity template(Harness.Run run, String type) {
        Class<? extends Entity> cls = EntityType.getEntityType(type);
        if (cls == null) {
            throw new IllegalArgumentException("entity " + type);
        }
        try {
            return (LivingEntity) cls.getConstructor(World.class).newInstance(run.world);
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
    }

    @SuppressWarnings("unchecked")
    private static TrackedData<Byte> horseFlagsData() {
        return (TrackedData<Byte>) Reflect.get(AbstractHorseEntity.class, null, "field_15496");
    }

    @SuppressWarnings("unchecked")
    private static TrackedData<Integer> boostData() {
        return (TrackedData<Integer>) Reflect.get(PigEntity.class, null, "field_15485");
    }

    private static void spawn(Harness.Run run, Mount m) {
        LivingEntity t = template(run, m.type());
        t.setEntityId(m.id());
        t.setUuid(Ent.uuid(m.id(), false));
        t.updatePositionAndAngles(m.x(), m.y(), m.z(), m.yaw(), 0.0F);
        t.headYaw = m.yaw();
        t.velocityX = t.velocityY = t.velocityZ = 0.0;
        Setup st = of(run.sc);
        if (m.id() == MOUNT && st != null && st.spawnVelocity != null) {
            t.velocityX = st.spawnVelocity[0] / 8000.0;
            t.velocityY = st.spawnVelocity[1] / 8000.0;
            t.velocityZ = st.spawnVelocity[2] / 8000.0;
        }
        if (t instanceof AbstractHorseEntity) {
            t.getDataTracker().set(horseFlagsData(), (byte) m.flags());
        }
        if (t instanceof PigEntity pig) {
            pig.setSaddled(m.saddle());
        }
        handle(new MobSpawnS2CPacket(), write(new MobSpawnS2CPacket(t)), run);
        // The client's mob ambient sounds draw from the entity's unseeded random; a horse's makes it
        // rear one time in ten. Held back for the whole case (see the class docs).
        ((MobEntity) run.world.getEntityById(m.id())).ambientSoundChance = -1_000_000_000;
        List<EntityAttributeInstance> attrs = new ArrayList<>();
        EntityAttributeInstance speed = t.initializeAttribute(EntityAttributes.GENERIC_MOVEMENT_SPEED);
        speed.setBaseValue(m.speed());
        attrs.add(speed);
        if (t instanceof AbstractHorseEntity) {
            EntityAttributeInstance jump = t.getAttributeContainer().get("horse.jumpStrength");
            jump.setBaseValue(m.jump());
            attrs.add(jump);
        }
        handle(new EntityAttributesS2CPacket(), write(new EntityAttributesS2CPacket(m.id(), attrs)), run);
    }

    private static void horseFlags(Harness.Run run, HorseFlags f) {
        LivingEntity t = template(run, "horse");
        t.getDataTracker().clearDirty(); // a fresh tracker marks every entry changed
        t.getDataTracker().set(horseFlagsData(), (byte) f.flags());
        handle(new EntityTrackerUpdateS2CPacket(), write(new EntityTrackerUpdateS2CPacket(f.id(), t.getDataTracker(), false)), run);
    }

    private static void boost(Harness.Run run, Boost b) {
        LivingEntity t = template(run, "pig");
        t.getDataTracker().clearDirty(); // a fresh tracker marks every entry changed
        t.getDataTracker().set(boostData(), b.time());
        handle(new EntityTrackerUpdateS2CPacket(), write(new EntityTrackerUpdateS2CPacket(b.id(), t.getDataTracker(), false)), run);
    }

    static boolean apply(Harness.Run run, Scenario.Event e) {
        if (e instanceof EntityPacket p) {
            entityPacket(run, p);
        } else if (e instanceof Mount m) {
            spawn(run, m);
        } else if (e instanceof HorseFlags f) {
            horseFlags(run, f);
        } else if (e instanceof Boost b) {
            boost(run, b);
        } else if (e instanceof Velocity v) {
            PacketByteBuf b = new PacketByteBuf(Unpooled.buffer());
            b.writeVarInt(v.id()).writeShort(v.x()).writeShort(v.y()).writeShort(v.z());
            handle(new net.minecraft.network.packet.s2c.play.EntityVelocityUpdateS2CPacket(), b, run);
        } else if (e instanceof HeadYaw h) {
            PacketByteBuf b = new PacketByteBuf(Unpooled.buffer());
            b.writeVarInt(h.id()).writeByte(angle(h.yaw()));
            handle(new net.minecraft.network.packet.s2c.play.EntitySetHeadYawS2CPacket(), b, run);
        } else if (e instanceof MoveLook r) {
            PacketByteBuf b = new PacketByteBuf(Unpooled.buffer());
            b.writeVarInt(r.id()).writeShort(r.dx()).writeShort(r.dy()).writeShort(r.dz());
            b.writeByte(angle(r.yaw())).writeByte(0).writeBoolean(r.onGround());
            handle(new net.minecraft.network.packet.s2c.play.EntityS2CPacket.RotateAndMoveRelative(), b, run);
        } else if (e instanceof Look l) {
            PacketByteBuf b = new PacketByteBuf(Unpooled.buffer());
            b.writeVarInt(l.id()).writeByte(angle(l.yaw())).writeByte(0).writeBoolean(l.onGround());
            handle(new net.minecraft.network.packet.s2c.play.EntityS2CPacket.Rotate(), b, run);
        } else {
            return false;
        }
        return true;
    }

    // ---- recording --------------------------------------------------------------------------------

    /** The mount after the tick ({@code vehicle}) and the rider's jump bar ({@code rider}). */
    static void tickRecord(Json j, Harness.Run run) {
        if (of(run.sc) == null) {
            return;
        }
        ClientPlayerEntity pl = run.player;
        j.key("rider").beginObject();
        j.fieldF32("jump_bar", Reflect.getFloat(ClientPlayerEntity.class, pl, "field_6450"));
        j.field("jump_ticks", Reflect.getInt(ClientPlayerEntity.class, pl, "field_6449"));
        j.endObject();
        String key = "vehicle";
        LivingEntity m;
        if (pl.getVehicle() instanceof LivingEntity v) {
            m = v;
        } else if (pl.getVehicle() == null && of(run.sc).watch && run.world.getEntityById(MOUNT) instanceof LivingEntity w) {
            // Before boarding (and after getting off): the mount the client watches.
            m = w;
            key = "watched";
        } else {
            return;
        }
        Class<?> le = LivingEntity.class, en = Entity.class;
        j.key(key).beginObject().field("id", m.getEntityId()).field("type", Ent.typeName(m));
        j.key("pos").beginArray().f64(m.x).f64(m.y).f64(m.z).endArray();
        j.key("vel").beginArray().f64(m.velocityX).f64(m.velocityY).f64(m.velocityZ).endArray();
        j.fieldF32("yaw", m.yaw).fieldF32("pitch", m.pitch).fieldF32("body_yaw", m.bodyYaw).fieldF32("head_yaw", m.headYaw);
        Box bb = m.getBoundingBox();
        j.key("bb").beginArray().f64(bb.minX).f64(bb.minY).f64(bb.minZ).f64(bb.maxX).f64(bb.maxY).f64(bb.maxZ).endArray();
        j.field("on_ground", m.onGround).field("horizontal_collision", m.horizontalCollision).field("vertical_collision", m.verticalCollision);
        j.fieldF32("fall_distance", m.fallDistance);
        j.field("touching_water", m.isTouchingWater()).field("in_web", Reflect.getBoolean(en, m, "inWeb"));
        j.fieldF32("step_height", m.stepHeight);
        j.fieldF32("movement_speed", m.getMovementSpeed()).fieldF32("flying_speed", m.flyingSpeed);
        j.field("jump_cooldown", Reflect.getInt(le, m, "jumpingCooldown"));
        j.fieldF32("sideways_speed", m.sidewaysSpeed).fieldF32("upward_speed", m.forwardSpeed).fieldF32("forward_speed", m.field_16513);
        j.fieldF64("speed_attr", m.initializeAttribute(EntityAttributes.GENERIC_MOVEMENT_SPEED).getValue());
        j.field("steers", m.method_13003());
        if (m instanceof MobEntity mob) {
            j.field("controlled", mob.canBeControlledByRider());
        }
        if (m instanceof MobEntity mob) {
            BodyControl bc = (BodyControl) Reflect.get(MobEntity.class, mob, "bodyControl");
            j.field("body_ticks", Reflect.getInt(BodyControl.class, bc, "activeTicks"));
            j.fieldF32("body_last_head_yaw", Reflect.getFloat(BodyControl.class, bc, "lastHeadYaw"));
        }
        if (m instanceof AbstractHorseEntity h) {
            Class<?> c = AbstractHorseEntity.class;
            j.field("flags", h.getDataTracker().get(horseFlagsData()) & 0xFF);
            j.fieldF64("jump_strength", h.method_13999());
            j.fieldF32("jump_power", Reflect.getFloat(c, h, "field_15492"));
            j.field("horse_jumping", Reflect.getBoolean(c, h, "field_15489"));
            j.field("stand_sliding", Reflect.getBoolean(c, h, "field_15501"));
            j.field("rear_ticks", Reflect.getInt(c, h, "field_15500"));
            j.fieldF32("rear_amount", Reflect.getFloat(c, h, "field_15504"));
            j.fieldF32("prev_rear_amount", Reflect.getFloat(c, h, "field_15505"));
        }
        if (m instanceof PigEntity p) {
            Class<?> c = PigEntity.class;
            j.field("saddled", p.isSaddled());
            j.field("boosting", Reflect.getBoolean(c, p, "field_14617"));
            j.field("boost_ticks", Reflect.getInt(c, p, "field_14613"));
            j.field("boost_total", Reflect.getInt(c, p, "field_14614"));
        }
        j.endObject();
    }

    static boolean event(Json j, Scenario.Event e) {
        if (e instanceof Mount m) {
            j.field("type", "mount").field("id", m.id()).field("entity", m.type());
            j.key("pos").beginArray().f64(m.x()).f64(m.y()).f64(m.z()).endArray();
            j.fieldF32("yaw", m.yaw()).field("flags", m.flags()).field("saddle", m.saddle());
            j.fieldF64("speed", m.speed()).fieldF64("jump", m.jump());
            return true;
        }
        if (e instanceof HorseFlags f) {
            j.field("type", "horse_flags").field("id", f.id()).field("flags", f.flags());
            return true;
        }
        if (e instanceof Boost b) {
            j.field("type", "pig_boost").field("id", b.id()).field("time", b.time());
            return true;
        }
        if (e instanceof Velocity v) {
            j.field("type", "mount_velocity").field("id", v.id()).field("x", v.x()).field("y", v.y()).field("z", v.z());
            return true;
        }
        if (e instanceof HeadYaw h) {
            j.field("type", "mount_head").field("id", h.id()).fieldF32("yaw", h.yaw());
            return true;
        }
        if (e instanceof MoveLook r) {
            j.field("type", "mount_move_look").field("id", r.id()).field("dx", r.dx()).field("dy", r.dy()).field("dz", r.dz());
            j.fieldF32("yaw", r.yaw()).field("on_ground", r.onGround());
            return true;
        }
        if (e instanceof Look l) {
            j.field("type", "mount_look").field("id", l.id()).fieldF32("yaw", l.yaw()).field("on_ground", l.onGround());
            return true;
        }
        if (e instanceof EntityPacket p) {
            j.field("type", "entity_packet").field("packet", p.name()).field("hex", p.hex());
            return true;
        }
        return false;
    }

    static Scenario.Event read(com.google.gson.JsonObject ev) {
        return switch (ev.get("type").getAsString()) {
            case "mount" -> {
                com.google.gson.JsonArray p = ev.getAsJsonArray("pos");
                yield new Mount(ev.get("id").getAsInt(), ev.get("entity").getAsString(), ScenarioReader.f64(p.get(0)),
                        ScenarioReader.f64(p.get(1)), ScenarioReader.f64(p.get(2)), ScenarioReader.f32(ev.get("yaw")),
                        ev.get("flags").getAsInt(), ev.get("saddle").getAsBoolean(), ScenarioReader.f64(ev.get("speed")),
                        ScenarioReader.f64(ev.get("jump")));
            }
            case "horse_flags" -> new HorseFlags(ev.get("id").getAsInt(), ev.get("flags").getAsInt());
            case "pig_boost" -> new Boost(ev.get("id").getAsInt(), ev.get("time").getAsInt());
            case "mount_velocity" -> new Velocity(ev.get("id").getAsInt(), ev.get("x").getAsInt(), ev.get("y").getAsInt(), ev.get("z").getAsInt());
            case "mount_head" -> new HeadYaw(ev.get("id").getAsInt(), ScenarioReader.f32(ev.get("yaw")));
            case "mount_move_look" -> new MoveLook(ev.get("id").getAsInt(), ev.get("dx").getAsInt(), ev.get("dy").getAsInt(),
                    ev.get("dz").getAsInt(), ScenarioReader.f32(ev.get("yaw")), ev.get("on_ground").getAsBoolean());
            case "mount_look" -> new Look(ev.get("id").getAsInt(), ScenarioReader.f32(ev.get("yaw")), ev.get("on_ground").getAsBoolean());
            case "entity_packet" -> new EntityPacket(ev.get("packet").getAsString(), ev.get("hex").getAsString());
            default -> null;
        };
    }

    /** The header's {@code setup.ext} object of a mount case. */
    static boolean header(Json j, Scenario sc) {
        if (of(sc) == null) {
            return false;
        }
        Setup s = of(sc);
        j.key("ext").beginObject().field("mount", true);
        if (s.watch) {
            j.field("watch", true);
        }
        if (s.spawnVelocity != null) {
            j.key("spawn_velocity").beginArray().value(s.spawnVelocity[0]).value(s.spawnVelocity[1]).value(s.spawnVelocity[2]).endArray();
        }
        j.endObject();
        return true;
    }

    /** Reads the header fields {@link #header} writes. */
    static void readHeader(com.google.gson.JsonObject x, Scenario sc) {
        Setup s = setup(sc);
        s.watch = x.has("watch") && x.get("watch").getAsBoolean();
        if (x.has("spawn_velocity")) {
            com.google.gson.JsonArray v = x.getAsJsonArray("spawn_velocity");
            s.spawnVelocity = new int[] {v.get(0).getAsInt(), v.get(1).getAsInt(), v.get(2).getAsInt()};
        }
    }

    // ---- cases ------------------------------------------------------------------------------------

    private static void addEvent(Scenario sc, int tick, Scenario.Event e) {
        Scenario.Tick tk = sc.ticks.get(tick);
        List<Scenario.Event> events = new ArrayList<>(tk.events());
        events.add(e);
        sc.ticks.set(tick, new Scenario.Tick(tk.keys(), tk.yaw(), tk.pitch(), List.copyOf(events)));
    }

    /** Default movement speed base of a type (a typical server value for the horse family). */
    private static double speedOf(String type) {
        return switch (type) {
            case "pig" -> 0.25;
            case "llama" -> 0.175;
            case "skeleton_horse" -> 0.2;
            case "zombie_horse" -> 0.2;
            case "donkey", "mule" -> 0.175;
            default -> 0.225;
        };
    }

    /** A case with a mount; the player boards it in the first tick (set-passengers). */
    private static Scenario mount(Scenario sc, String type, double x, double y, double z, float yaw, int flags, boolean saddle,
            double speed, double jump) {
        Setup st = setup(sc);
        st.events.add(new Mount(MOUNT, type, x, y, z, yaw, flags, saddle, speed, jump));
        addEvent(sc, 0, new Boats.Ride(MOUNT, new int[] {Ent.PLAYER_ENTITY_ID}));
        return sc;
    }

    /** A saddled, tame mount of the horse family with its default speed and a jump strength of 0.7. */
    private static Scenario horse(Scenario sc, String type, double x, double y, double z, float yaw) {
        return mount(sc, type, x, y, z, yaw, TAME | SADDLED, false, speedOf(type), 0.7);
    }

    /** A saddled pig; with {@code carrot} the player holds a carrot on a stick from the setup on. */
    private static Scenario pig(Scenario sc, double x, double y, double z, float yaw, boolean carrot) {
        if (carrot) {
            setup(sc).events.add(new Elytra.Equip("mainhand", "carrot_on_a_stick", 0));
        }
        return mount(sc, "pig", x, y, z, yaw, 0, true, 0.25, 0);
    }

    /** The server moving the mount: a relative move of (dx, dy, dz) blocks every tick in [from, to). */
    private static void roll(Scenario sc, int from, int to, double dx, double dy, double dz, boolean onGround) {
        for (int t = from; t < to && t < sc.ticks.size(); t++) {
            addEvent(sc, t, new Ent.Rel(MOUNT, (int) Math.round(dx * 4096), (int) Math.round(dy * 4096), (int) Math.round(dz * 4096), onGround));
        }
    }

    private static Scenario flat(String name) {
        return new Scenario(name).fill(-24, 63, -24, 24, 63, 24, Blocks.GRASS, 0);
    }

    static List<Scenario> golden() {
        List<Scenario> l = new ArrayList<>(all());
        for (int i = 0; i < GOLDEN_FUZZ; i++) {
            l.add(fuzz(1, i, 80));
        }
        return l;
    }

    static List<Scenario> all() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        l.add(horse(flat("horse_walk").desc("ride a saddled horse on grass: forward, strafe, back (x0.25), turns, sprint and sneak keys")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(30, FORWARD).run(10, FORWARD | LEFT, 40, 0).run(10, RIGHT, 80, 0)
                .run(10, BACK).run(10, FORWARD | SPRINT).run(10, FORWARD | SNEAK).run(15, 0), "horse", 0.5, 64, 0.5, 0.0F));
        Scenario jumps = flat("horse_jump_charge").desc("charge the jump bar for 1, 3, 9, 10, 11, 20 and 40 ticks, standing and running")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0);
        for (int n : new int[] {1, 3, 9, 10, 11, 20, 40}) {
            jumps.run(n, JUMP).run(25, 0);
        }
        for (int n : new int[] {1, 6, 12, 30}) {
            jumps.run(n, JUMP | FORWARD).run(25, FORWARD);
        }
        l.add(horse(jumps, "horse", 0.5, 64, 0.5, 0.0F));
        Scenario retap = flat("horse_jump_retap").desc("tap jump again during the 10-tick cool-down and in the air; rearing blocks walking")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(2, JUMP).run(2, 0).run(2, JUMP).run(3, 0).run(1, JUMP).run(20, FORWARD)
                .run(5, JUMP | FORWARD).run(1, FORWARD).run(1, JUMP | FORWARD).run(30, FORWARD);
        l.add(horse(retap, "horse", 0.5, 64, 0.5, 0.0F));
        Scenario steps = flat("horse_steps").desc("step height 1.0: a block, a slab on a block, stairs, a fence (1.5, no step)")
                .fill(-3, 64, 4, 3, 64, 4, Blocks.STONE, 0).fill(-3, 64, 8, 3, 65, 8, Blocks.STONE, 0).fill(-3, 66, 8, 3, 66, 8, Blocks.STONE_SLAB, 0)
                .fill(-3, 64, 12, 3, 66, 14, Blocks.STONE, 0).fill(-3, 67, 15, 3, 67, 15, Blocks.FENCE, 0)
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(70, FORWARD).run(10, FORWARD | JUMP).run(20, FORWARD);
        l.add(horse(steps, "horse", 0.5, 64, 0.5, 0.0F));
        Scenario water = flat("horse_water").desc("walk into a pool, swim (x0.8), jump in water, climb out at a ledge")
                .fill(-4, 60, 4, 4, 63, 12, Blocks.WATER, 0).fill(-4, 59, 4, 4, 59, 12, Blocks.STONE, 0)
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(60, FORWARD).run(10, FORWARD | JUMP).run(30, FORWARD);
        l.add(horse(water, "horse", 0.5, 64, 0.5, 0.0F));
        Scenario ground = new Scenario("horse_grounds").fill(-24, 63, -24, 24, 63, 24, Blocks.STONE, 0).fill(-2, 63, 3, 2, 63, 6, Blocks.ICE, 0)
                .fill(-2, 63, 7, 2, 63, 9, Blocks.SOUL_SAND, 0).fill(-2, 63, 10, 2, 63, 12, Blocks.SLIME, 0).fill(-2, 64, 14, 2, 64, 15, Blocks.WEB, 0)
                .fill(-2, 63, 17, 2, 63, 19, Blocks.PACKED_ICE, 0);
        l.add(horse(ground.desc("ice, soul sand, slime, cobweb, packed ice under a horse").spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(80, FORWARD)
                .run(10, 0), "horse", 0.5, 64, 0.5, 0.0F));
        Scenario fall = flat("horse_fall").desc("ride off a 6-block cliff, then jump down a 3-block step")
                .fill(-24, 63, 4, 24, 63, 24, Blocks.AIR, 0).fill(-24, 57, 4, 24, 57, 24, Blocks.STONE, 0)
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(40, FORWARD).run(8, JUMP | FORWARD).run(20, FORWARD);
        l.add(horse(fall, "horse", 0.5, 64, 0.5, 0.0F));
        Scenario ceiling = flat("horse_low_ceiling").desc("jump under a 2.5-block ceiling and into a wall")
                .fill(-4, 66, -4, 4, 66, 8, Blocks.STONE_SLAB, 0).fill(-4, 64, 9, 4, 67, 9, Blocks.STONE, 0)
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(15, JUMP).run(10, 0).run(30, FORWARD).run(15, FORWARD | JUMP).run(10, FORWARD);
        l.add(horse(ceiling, "horse", 0.5, 64, 0.5, 0.0F));
        l.add(mount(flat("horse_strong_jump").desc("jump strength 2.0 and speed 0.3375 (the attribute maxima of bred horses)")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(30, JUMP).run(30, FORWARD).run(20, JUMP | FORWARD).run(30, FORWARD),
                "horse", 0.5, 64, 0.5, 0.0F, TAME | SADDLED, false, 0.3375, 2.0));
        for (String t : new String[] {"donkey", "mule", "skeleton_horse", "zombie_horse"}) {
            Scenario s = flat(t + "_ride").desc("ride a saddled " + t + ": walk, turn, a charged jump, water")
                    .fill(-4, 60, 8, 4, 63, 14, Blocks.WATER, 0).fill(-4, 59, 8, 4, 59, 14, Blocks.STONE, 0)
                    .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(20, FORWARD).run(10, FORWARD | RIGHT, 30, 0).run(12, JUMP, 0, 0).run(40, FORWARD);
            l.add(horse(s, t, 0.5, 64, 0.5, 0.0F));
        }
        l.add(mount(flat("horse_unsaddled").desc("a horse without a saddle: the rider's keys do nothing, the client still moves it")
                .fill(-24, 63, 2, 24, 63, 24, Blocks.AIR, 0).fill(-24, 60, 2, 24, 60, 24, Blocks.STONE, 0)
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(20, FORWARD | JUMP).run(20, 0), "horse", 0.5, 64, 1.6, 0.0F, TAME, false, 0.225, 0.7));
        Scenario unsaddle = horse(flat("horse_saddle_removed").desc("the server takes the saddle off mid-ride, then puts it back")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(60, FORWARD), "horse", 0.5, 64, 0.5, 0.0F);
        addEvent(unsaddle, 20, new HorseFlags(MOUNT, TAME));
        addEvent(unsaddle, 40, new HorseFlags(MOUNT, TAME | SADDLED));
        l.add(unsaddle);
        Scenario rear = horse(flat("horse_server_rearing").desc("the server sets the rearing bit: the horse stands, keys blocked on the ground")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(40, FORWARD), "horse", 0.5, 64, 0.5, 0.0F);
        addEvent(rear, 10, new HorseFlags(MOUNT, TAME | SADDLED | REARING));
        addEvent(rear, 30, new HorseFlags(MOUNT, TAME | SADDLED));
        l.add(rear);
        Scenario fix = horse(flat("horse_server_correction").desc("the server corrects the horse (move-vehicle packets)")
                .spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(40, FORWARD), "horse", 0.5, 64, 0.5, 0.0F);
        addEvent(fix, 15, new Boats.VehicleMove(0.5, 64, 2.0, 10.0F, 0.0F));
        addEvent(fix, 25, new Boats.VehicleMove(0.5, 65.5, 3.0, -30.0F, 0.0F));
        l.add(fix);
        Scenario off = horse(flat("horse_dismount").desc("sneak (sent in steer_vehicle only), then the server takes the player off")
                .spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(20, FORWARD).run(5, FORWARD | SNEAK).run(30, FORWARD), "horse", 0.5, 64, 0.5, 0.0F);
        addEvent(off, 28, new Boats.Ride(MOUNT, new int[0]));
        l.add(off);
        Scenario llama = mount(flat("llama_ride").desc("a llama is never steered: the server moves it (relative moves, a teleport), the client interpolates")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(20, FORWARD | JUMP, 60, 10).run(20, LEFT, -50, 0).run(10, 0), "llama", 0.5, 64, 1.2, 30.0F, TAME, false, 0.175, 0.5);
        roll(llama, 3, 25, 0.1, 0.0, 0.15, true);
        addEvent(llama, 30, new Ent.Move(MOUNT, 4.5, 64, 6.0, 120.0F, true));
        addEvent(llama, 40, new Ent.Move(MOUNT, 4.51, 64, 6.0, -100.0F, true));
        l.add(llama);
        l.add(pig(flat("pig_carrot").desc("a saddled pig with a carrot on a stick: always forward, steered by the look; a step and a wall")
                .fill(-3, 64, 6, 3, 64, 6, Blocks.STONE, 0).fill(-6, 64, 14, 6, 66, 14, Blocks.STONE, 0)
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(40, 0).run(20, BACK, 40, 0).run(20, 0, -60, 0), 0.5, 64, 0.5, 0.0F, true));
        Scenario boost = pig(flat("pig_boost").desc("the server boosts the pig (carrot on a stick used): the boost curve, then a second one")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(100, 0, 90, 0), 0.5, 64, 0.5, 90.0F, true);
        addEvent(boost, 10, new Boost(MOUNT, 140));
        addEvent(boost, 70, new Boost(MOUNT, 30));
        l.add(boost);
        Scenario noCarrot = pig(flat("pig_no_carrot").desc("a saddled pig without a carrot on a stick: the server moves it, every second tick")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(30, FORWARD | JUMP), 0.5, 64, 1.7, 0.0F, false);
        for (int t = 2; t < 30; t += 2) {
            addEvent(noCarrot, t, new Ent.Rel(MOUNT, 410, t < 16 ? 0 : -200, 205, t < 16));
        }
        l.add(noCarrot);
        Scenario switchItem = pig(flat("pig_carrot_switch").desc("the carrot on a stick arrives mid-ride, then goes to the off hand, then away")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(60, 0, 20, 0), 0.5, 64, 0.5, 0.0F, false);
        addEvent(switchItem, 10, new Elytra.Equip("mainhand", "carrot_on_a_stick", 0));
        addEvent(switchItem, 25, new Elytra.Equip("mainhand", null, 0));
        addEvent(switchItem, 26, new Elytra.Equip("offhand", "carrot_on_a_stick", 0));
        addEvent(switchItem, 45, new Elytra.Equip("offhand", null, 0));
        roll(switchItem, 2, 60, 0.05, 0.0, 0.1, true);
        l.add(switchItem);
        Scenario ladder = pig(flat("pig_ladder").desc("a steered pig climbs ladders (living entities climb, horses never)")
                .fill(-1, 64, 5, 1, 68, 5, Blocks.STONE, 0).fill(0, 64, 4, 0, 68, 4, Blocks.LADDER, 2)
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(60, 0), 0.5, 64, 0.5, 0.0F, true);
        l.add(ladder);
        Scenario pigWater = pig(flat("pig_water").desc("a steered pig swims and leaves the pool at a ledge")
                .fill(-4, 60, 3, 4, 63, 9, Blocks.WATER, 0).fill(-4, 59, 3, 4, 59, 9, Blocks.STONE, 0)
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(80, 0), 0.5, 64, 0.5, 0.0F, true);
        l.add(pigWater);
        return l;
    }

    /**
     * Randomized mount cases: a terrain of steps, slabs, water, ice, soul sand, slime, cobwebs, walls and
     * ceilings around a mount the player boards in the first tick (a random type, saddle, speed and jump
     * strength); random keys with held and tapped jumps, looks, server corrections, saddle and boost
     * changes, held carrots on a stick, dismounts. Cases get a {@code _mo} suffix.
     */
    static Scenario fuzz(long seed, int index, int ticks) {
        Harness.init();
        Rng x = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x6d6f756e74L);
        Scenario sc = new Scenario("fuzz_s" + seed + "_" + index + "_mo");
        sc.fill(-32, 63, -32, 32, 63, 32, Blocks.GRASS, 0);
        int[][] blocks = {{Blocks.STONE, 0}, {Blocks.STONE, 0}, {Blocks.STONE_SLAB, 0}, {Blocks.STONE_SLAB, 8}, {Blocks.OAK_STAIRS, 0},
                {Blocks.WATER, 0}, {Blocks.WATER, 0}, {Blocks.ICE, 0}, {Blocks.PACKED_ICE, 0}, {Blocks.SOUL_SAND, 0}, {Blocks.SLIME, 0},
                {Blocks.WEB, 0}, {Blocks.FENCE, 0}, {Blocks.AIR, 0}, {Blocks.LADDER, 2}, {Blocks.LAVA, 0}, {Blocks.SNOW_LAYER, 3}};
        int patches = x.range(3, 12);
        for (int i = 0; i < patches; i++) {
            int cx = x.range(-12, 12), cz = x.range(-12, 12), r = x.range(1, 5);
            int[] b = blocks[x.nextInt(blocks.length)];
            int y0 = b[0] == Blocks.WATER || b[0] == Blocks.AIR || b[0] == Blocks.LAVA ? x.range(59, 63) : x.chance(0.5) ? 63 : 64;
            int y1 = b[0] == Blocks.WATER || b[0] == Blocks.AIR || b[0] == Blocks.LAVA ? 63 : y0 + x.range(0, 2);
            if (b[0] == Blocks.AIR) {
                sc.fill(cx - r, 58, cz - r, cx + r, 58, cz + r, Blocks.STONE, 0);
            }
            sc.fill(cx - r, y0, cz - r, cx + r, y1, cz + r, b[0], b[1]);
        }
        if (x.chance(0.3)) {
            int cx = x.range(-8, 8), cz = x.range(-8, 8);
            sc.fill(cx - 4, 66 + x.range(0, 2), cz - 4, cx + 4, 68, cz + 4, x.chance(0.5) ? Blocks.STONE : Blocks.STONE_SLAB, 0);
        }
        String[] types = {"horse", "horse", "horse", "donkey", "mule", "skeleton_horse", "zombie_horse", "llama", "pig", "pig"};
        String type = types[x.nextInt(types.length)];
        double mx = x.range(-3, 3) + 0.5, mz = x.range(-3, 3) + 0.5;
        double my = x.chance(0.85) ? 64 : 64 + x.range(1, 4);
        float yaw = (float) (x.nextDouble() * 360 - 180);
        sc.spawn(mx, my + 1, mz, yaw, 0);
        // The air above the spawn column, so the mount does not start inside a block.
        sc.fill((int) Math.floor(mx) - 1, 64, (int) Math.floor(mz) - 1, (int) Math.floor(mx) + 1, 66, (int) Math.floor(mz) + 1, Blocks.AIR, 0);
        float look = yaw, pitch = 0;
        int[] keySets = {0, FORWARD, FORWARD, FORWARD, FORWARD | LEFT, FORWARD | RIGHT, LEFT, RIGHT, BACK, BACK | LEFT, LEFT | RIGHT,
                FORWARD | BACK, FORWARD | JUMP, JUMP, FORWARD | SPRINT, SNEAK, FORWARD | SNEAK};
        int keys = 0;
        for (int t = 0; t < ticks; t++) {
            if (x.chance(0.12)) {
                keys = keySets[x.nextInt(keySets.length)];
            }
            int k = keys;
            if (x.chance(0.05)) {
                k ^= JUMP; // taps and releases
            }
            if (x.chance(0.2)) {
                look += (float) ((x.nextDouble() - 0.5) * 90);
                pitch = (float) Math.max(-90, Math.min(90, pitch + (x.nextDouble() - 0.5) * 40));
            }
            sc.run(1, k, look, pitch);
        }
        boolean horseFamily = !type.equals("pig");
        if (horseFamily) {
            int flags = TAME | (x.chance(0.85) ? SADDLED : 0) | (x.chance(0.05) ? REARING : 0);
            double speed = x.chance(0.5) ? speedOf(type) : 0.1125 + x.nextDouble() * 0.225;
            double jump = x.chance(0.5) ? 0.7 : 0.4 + x.nextDouble() * 0.6 * (x.chance(0.2) ? 2.5 : 1);
            mount(sc, type, mx, my, mz, yaw, flags, false, speed, jump);
        } else {
            boolean carrot = x.chance(0.75);
            pig(sc, mx, my, mz, yaw, carrot);
        }
        if (x.chance(0.25)) {
            // Entities near the mount: boats are solid for it and its rider, boats and mobs push the
            // rider (a ridden mount is never pushed).
            String[] others = {"boat", "boat", "zombie", "item"};
            int n = x.range(1, 2);
            for (int i = 0; i < n; i++) {
                setup(sc).events.add(new Ent.Spawn(MOUNT + 1 + i, others[x.nextInt(others.length)], mx + (x.nextDouble() - 0.5) * 6, 64.0,
                        mz + (x.nextDouble() - 0.5) * 6, (float) (x.nextDouble() * 360)));
            }
        }
        for (int t = 5; t < ticks; t++) {
            if (x.chance(0.015)) {
                addEvent(sc, t, new Boats.VehicleMove(mx + (x.nextDouble() - 0.5) * 6, 64 + x.nextDouble() * 2, mz + (x.nextDouble() - 0.5) * 6,
                        (float) (x.nextDouble() * 360 - 180), 0.0F));
            }
            if (horseFamily && x.chance(0.01)) {
                addEvent(sc, t, new HorseFlags(MOUNT, TAME | (x.chance(0.7) ? SADDLED : 0) | (x.chance(0.2) ? REARING : 0)));
            }
            if (!horseFamily && x.chance(0.02)) {
                addEvent(sc, t, new Boost(MOUNT, x.range(140, 980)));
            }
            if (!horseFamily && x.chance(0.01)) {
                addEvent(sc, t, new Elytra.Equip(x.chance(0.5) ? "mainhand" : "offhand", x.chance(0.6) ? "carrot_on_a_stick" : null, 0));
            }
        }
        // The server's own moves of the mount (what a steered mount ignores, an unsteered one follows).
        if (x.chance(0.6)) {
            double vx = (x.nextDouble() - 0.5) * 0.6, vz = (x.nextDouble() - 0.5) * 0.6, vy = 0;
            int every = x.chance(0.5) ? 1 : x.range(2, 4);
            for (int t = 2; t < ticks; t++) {
                if (x.chance(0.05)) {
                    vx = (x.nextDouble() - 0.5) * 0.6;
                    vz = (x.nextDouble() - 0.5) * 0.6;
                    vy = x.chance(0.2) ? (x.nextDouble() - 0.5) * 0.4 : 0;
                }
                if (t % every == 0) {
                    addEvent(sc, t, new Ent.Rel(MOUNT, (int) Math.round(vx * every * 4096), (int) Math.round(vy * every * 4096),
                            (int) Math.round(vz * every * 4096), x.chance(0.8)));
                }
                if (x.chance(0.015)) {
                    double near = x.chance(0.3) ? 0.01 : 6;
                    addEvent(sc, t, new Ent.Move(MOUNT, mx + (x.nextDouble() - 0.5) * near, 64 + x.nextDouble() * Math.min(near, 1),
                            mz + (x.nextDouble() - 0.5) * near, (float) (x.nextDouble() * 360 - 180), x.chance(0.7)));
                }
            }
        }
        if (x.chance(0.12)) {
            addEvent(sc, x.range(ticks / 2, ticks - 1), new Boats.Ride(MOUNT, new int[0]));
        }
        sc.description = "randomized mount case: steps, slabs, water, ice, walls, ceilings; a random mount; keys, jumps, looks, corrections";
        return sc;
    }

    // ---- boarding a mount the server has moved ---------------------------------------------------

    /** Board cases in the golden file ({@code mounts_board.jsonl.gz}): fuzz cases of seed 1. */
    static final int BOARD_GOLDEN = 16;

    static List<Scenario> boardGolden() {
        List<Scenario> l = new ArrayList<>();
        for (int i = 0; i < BOARD_GOLDEN; i++) {
            l.add(boardFuzz(1, i, 50));
        }
        return l;
    }

    /**
     * Randomized boarding cases ({@code _mb} suffix): the mount is spawned (with a velocity at
     * times) and watched for 1 to 40 ticks while the server moves it as it wanders (relative moves
     * with and without a look, looks, head yaw, velocity packets, the odd teleport, horse flags with
     * rearing, boosts); the player stands next to it or touches it (the mob's own pushes); then the
     * server seats the player and the case rides on (random keys, a carrot on a stick, corrections,
     * the server's moves of a mount it does not steer). The tick records carry the watched mount
     * until the ride.
     */
    static Scenario boardFuzz(long seed, int index, int ticks) {
        Harness.init();
        Rng x = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x626f617264L);
        Scenario sc = new Scenario("fuzz_s" + seed + "_" + index + "_mb");
        sc.fill(-32, 63, -32, 32, 63, 32, Blocks.GRASS, 0);
        int[][] blocks = {{Blocks.STONE, 0}, {Blocks.WATER, 0}, {Blocks.ICE, 0}, {Blocks.SOUL_SAND, 0}, {Blocks.SLIME, 0}, {Blocks.LAVA, 0}};
        int patches = x.range(0, 5);
        for (int i = 0; i < patches; i++) {
            int cx = x.range(-6, 6), cz = x.range(-6, 6), r = x.range(1, 4);
            int[] b = blocks[x.nextInt(blocks.length)];
            boolean fluid = b[0] == Blocks.WATER || b[0] == Blocks.LAVA;
            sc.fill(cx - r, fluid ? x.range(60, 63) : 63, cz - r, cx + r, 63, cz + r, b[0], b[1]);
        }
        int walls = x.range(0, 3);
        int[][] wallBlocks = {{Blocks.STONE, 0}, {Blocks.FENCE, 0}, {Blocks.STONE_SLAB, 0}, {Blocks.OAK_STAIRS, 0}, {Blocks.SNOW_LAYER, 3}};
        for (int i = 0; i < walls; i++) {
            int cx = x.range(-8, 8), cz = x.range(-8, 8), len = x.range(1, 5);
            int[] w = wallBlocks[x.nextInt(wallBlocks.length)];
            sc.fill(cx, 64, cz, cx + (x.chance(0.5) ? len : 0), 64, cz + (x.chance(0.5) ? 0 : len), w[0], w[1]);
        }
        String[] types = {"horse", "horse", "horse", "donkey", "mule", "skeleton_horse", "zombie_horse", "llama", "pig", "pig", "pig"};
        String type = types[x.nextInt(types.length)];
        double mx = x.range(-2, 2) + 0.5, mz = x.range(-2, 2) + 0.5;
        sc.fill((int) Math.floor(mx) - 2, 64, (int) Math.floor(mz) - 2, (int) Math.floor(mx) + 2, 66, (int) Math.floor(mz) + 2, Blocks.AIR, 0);
        float yaw = (float) (x.nextDouble() * 360 - 180);
        double dist = x.chance(0.35) ? 0.3 + x.nextDouble() * 0.6 : 1.2 + x.nextDouble() * 1.5;
        double a = x.nextDouble() * Math.PI * 2;
        double px = mx + Math.cos(a) * dist, pz = mz + Math.sin(a) * dist;
        float look = (float) Math.toDegrees(Math.atan2(-(mx - px), mz - pz));
        sc.spawn(px, 64, pz, look, 0);
        int watch = x.range(1, Math.min(40, ticks - 10));
        float pitch = 0;
        int[] keySets = {0, FORWARD, FORWARD, FORWARD | LEFT, FORWARD | RIGHT, LEFT, RIGHT, BACK, FORWARD | SPRINT, JUMP, FORWARD | JUMP};
        int keys = 0;
        for (int t = 0; t < ticks; t++) {
            int k;
            if (t < watch) {
                k = x.chance(0.15) ? new int[] {FORWARD, LEFT, RIGHT, BACK}[x.nextInt(4)] : 0;
            } else {
                if (x.chance(0.12)) {
                    keys = keySets[x.nextInt(keySets.length)];
                }
                k = keys;
                if ((keys & JUMP) != 0 && x.chance(0.2)) {
                    keys &= ~JUMP;
                }
            }
            if (x.chance(0.2)) {
                look += (float) ((x.nextDouble() - 0.5) * 60);
                pitch = (float) Math.max(-60, Math.min(60, pitch + (x.nextDouble() - 0.5) * 30));
            }
            sc.run(1, k, look, pitch);
        }
        boolean horseFamily = !type.equals("pig");
        int flags = TAME | (x.chance(0.85) ? SADDLED : 0);
        boolean carrot = false;
        if (horseFamily) {
            double speed = x.chance(0.5) ? speedOf(type) : 0.1125 + x.nextDouble() * 0.225;
            mount(sc, type, mx, 64, mz, yaw, flags, false, speed, 0.4 + x.nextDouble() * 0.6);
        } else {
            carrot = x.chance(0.75);
            pig(sc, mx, 64, mz, yaw, carrot);
        }
        Setup st = setup(sc);
        st.watch = true;
        if (x.chance(0.4)) {
            st.spawnVelocity = new int[] {x.range(-2400, 2400), x.chance(0.6) ? -627 : x.range(-1500, 1500), x.range(-2400, 2400)};
        }
        // Boarded at the watch tick, not the first (mount() put the ride at tick 0).
        Scenario.Tick t0 = sc.ticks.get(0);
        sc.ticks.set(0, new Scenario.Tick(t0.keys(), t0.yaw(), t0.pitch(), List.of()));
        boolean steered = horseFamily ? !type.equals("llama") : carrot;
        double vx = 0, vz = 0;
        double sx = mx, sy = 64, sz = mz;
        float face = yaw;
        int every = x.chance(0.6) ? 1 : x.range(2, 3);
        for (int t = 0; t < ticks; t++) {
            boolean before = t < watch;
            if (!before && steered && t > watch) {
                if (x.chance(0.015)) {
                    addEvent(sc, t, new Boats.VehicleMove(mx + (x.nextDouble() - 0.5) * 4, 64 + x.nextDouble(), mz + (x.nextDouble() - 0.5) * 4,
                            (float) (x.nextDouble() * 360 - 180), 0.0F));
                }
                if (x.chance(0.01)) {
                    addEvent(sc, t, new Velocity(MOUNT, x.range(-3000, 3000), x.range(-1000, 2000), x.range(-3000, 3000)));
                }
                if (horseFamily && x.chance(0.02)) {
                    addEvent(sc, t, new HorseFlags(MOUNT, flags | (x.chance(0.5) ? REARING : 0)));
                }
                if (!horseFamily && x.chance(0.01)) {
                    addEvent(sc, t, new HeadYaw(MOUNT, (float) (x.nextDouble() * 360 - 180)));
                }
                continue;
            }
            if (x.chance(0.15)) {
                if (x.chance(0.3)) {
                    vx = 0;
                    vz = 0;
                } else {
                    double sp = 0.05 + x.nextDouble() * 0.25, dir = x.nextDouble() * Math.PI * 2;
                    vx = Math.cos(dir) * sp;
                    vz = Math.sin(dir) * sp;
                    face = (float) Math.toDegrees(Math.atan2(-vx, vz));
                }
                if (x.chance(0.7)) {
                    int vy = x.chance(0.7) ? -627 : x.range(-1500, 1500);
                    addEvent(sc, t, new Velocity(MOUNT, (int) Math.round(vx * 8000), vy, (int) Math.round(vz * 8000)));
                }
            }
            if (t % every == 0 && (vx != 0 || vz != 0)) {
                int dx = (int) Math.round(vx * every * 4096), dz = (int) Math.round(vz * every * 4096);
                int dy = x.chance(0.1) ? x.range(-600, 600) : 0;
                sx += dx / 4096.0;
                sy += dy / 4096.0;
                sz += dz / 4096.0;
                boolean ground = x.chance(0.85);
                if (x.chance(0.5)) {
                    addEvent(sc, t, new MoveLook(MOUNT, dx, dy, dz, face, ground));
                } else {
                    addEvent(sc, t, new Ent.Rel(MOUNT, dx, dy, dz, ground));
                }
            } else if (x.chance(0.06)) {
                addEvent(sc, t, new Look(MOUNT, (float) (x.nextDouble() * 360 - 180), x.chance(0.8)));
            }
            if (x.chance(0.2)) {
                addEvent(sc, t, new HeadYaw(MOUNT, face + (float) ((x.nextDouble() - 0.5) * 120)));
            }
            if (x.chance(0.025)) {
                double tx = sx + (x.chance(0.5) ? (x.nextDouble() - 0.5) / 20 : (x.nextDouble() - 0.5) * 3);
                double tz = sz + (x.chance(0.5) ? (x.nextDouble() - 0.5) / 20 : (x.nextDouble() - 0.5) * 3);
                sx = tx;
                sz = tz;
                addEvent(sc, t, new Ent.Move(MOUNT, tx, sy, tz, face, x.chance(0.8)));
            }
            if (horseFamily && x.chance(before ? 0.04 : 0.01)) {
                addEvent(sc, t, new HorseFlags(MOUNT, flags | (x.chance(0.6) ? REARING : 0)));
            }
            if (!horseFamily && x.chance(0.02)) {
                addEvent(sc, t, new Boost(MOUNT, x.range(140, 980)));
            }
        }
        addEvent(sc, watch, new Boats.Ride(MOUNT, new int[] {Ent.PLAYER_ENTITY_ID}));
        if (x.chance(0.06)) {
            addEvent(sc, x.range(watch + 5, ticks - 1), new Boats.Ride(MOUNT, new int[0]));
        }
        sc.description = "randomized boarding: " + type + " watched for " + watch + " ticks while the server moves it, then ridden";
        return sc;
    }

    // ---- the server's dismount of a living mount ------------------------------------------------

    /**
     * The server takes the player off a horse (the client moves it) or a pig (the server moves it:
     * no carrot) and places it 0.05 to 1.85 above the ground on, beside or off the mount's centre,
     * the teleport before or after the set-passengers packet; then the free ticks (the 1.8.9
     * {@code dismount_*} cases on 1.12.2's living mounts). File {@code mounts_dismounts.jsonl.gz}.
     */
    static List<Scenario> dismounts() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        double[][] spots = {{0.0, 1.6, 0.0}, {0.0, 0.9, 0.0}, {1.2, 0.4, 0.0}, {0.0, 1.2, 0.6}, {0.0, 0.05, 0.0}, {0.0, 1.85, 0.0},
            {0.4, 1.85, -0.5}};
        for (int k = 0; k < spots.length; k++) {
            for (String type : new String[] {"horse", "pig"}) {
                for (int order = 0; order < 2; order++) {
                    double[] sp = spots[k];
                    Scenario sc = flat("dismount_" + type + "_" + k + (order == 0 ? "" : "_teleport_first"))
                            .desc("off the " + type + " by the server, placed " + sp[1] + " above the ground")
                            .spawn(0.5, 65, 0.5, 0, 0).run(8, FORWARD).run(30, 0);
                    if (type.equals("pig")) {
                        pig(sc, 0.5, 64, 0.5, 0.0F, false);
                    } else {
                        horse(sc, "horse", 0.5, 64, 0.5, 0.0F);
                    }
                    Scenario.Teleport tp = new Scenario.Teleport(0.5 + sp[0], 64 + sp[1], 0.5 + sp[2], 0.0F, 0.0F);
                    if (order == 0) {
                        addEvent(sc, 8, new Boats.Ride(MOUNT, new int[0]));
                        addEvent(sc, 8, tp);
                    } else {
                        addEvent(sc, 8, tp);
                        addEvent(sc, 8, new Boats.Ride(MOUNT, new int[0]));
                    }
                    l.add(sc);
                }
            }
        }
        return l;
    }
}
