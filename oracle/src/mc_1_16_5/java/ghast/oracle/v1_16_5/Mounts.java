package ghast.oracle.v1_16_5;

import com.google.gson.JsonObject;
import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import net.minecraft.entity.Entity;
import net.minecraft.entity.LivingEntity;
import net.minecraft.entity.attribute.EntityAttributes;
import net.minecraft.entity.data.TrackedData;
import net.minecraft.entity.data.TrackedDataHandlerRegistry;
import net.minecraft.entity.passive.HorseBaseEntity;
import net.minecraft.entity.passive.PigEntity;
import net.minecraft.entity.passive.StriderEntity;
import net.minecraft.item.ItemStack;
import net.minecraft.network.PacketByteBuf;
import net.minecraft.util.Identifier;
import net.minecraft.util.registry.Registry;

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
 * Living mounts on 1.16.5 (added for ghast 0.5.2): the local player rides a horse, donkey, mule,
 * skeleton or zombie horse, llama, trader llama, saddled pig or saddled strider.
 *
 * <p>Everything the client does goes through the real classes: the mount is built the way a server
 * holds it ({@code EntityType.create}, then the horse flags tame / saddled, a pig's or strider's
 * saddle, the movement speed and jump strength attribute bases), the client gets its spawn packet,
 * its full entity data and the attributes packet a server sends at spawn
 * ({@code EntityTrackerEntry.sendPackets}: {@code getAttributesToSend}), then the set-passengers
 * packet seats the player. The held item (a carrot or warped fungus on a stick: what lets the rider
 * steer a pig or strider) is put straight into the client's selected hotbar slot. Each tick the
 * client world ticks the mount and then its passenger ({@code ClientWorld.tickEntities}), so the
 * mount's own travel ({@code HorseBaseEntity.travel}, {@code ItemSteerable.travel}), the rider's
 * jump bar ({@code ClientPlayerEntity.tickMovement}) and the riding packets are vanilla's.
 *
 * <p>What is faked: no server answers. The server's packets are events of the case: corrections
 * ({@code VehicleMoveS2CPacket}), the mount's velocity ({@code EntityVelocityUpdateS2CPacket}), a
 * boost ({@code BOOST_TIME} entity data, what the server sends after a stick use), relative moves and
 * teleports of a mount the client does not control, and set-passengers. The server's own answers to
 * a horse jump (its entity data of the horse flags, its velocity packet) are not sent. Sounds,
 * particles and the mount's random (tail wagging, sounds) run but change no recorded state.
 *
 * <p>Golden file {@code mounts.jsonl.gz}: the hand cases plus {@link #GOLDEN_FUZZ} fuzz cases of seed
 * 1 ({@code _mo} suffix). The tick records carry the mount ({@code vehicle}) while the player rides.
 */
final class Mounts {
    private Mounts() {}

    static final int GOLDEN_FUZZ = 100;
    /** The mount's entity id. */
    static final int MOUNT = 100;

    /** The mount of a case (header {@code setup.ext.mount}). */
    static final class Setup {
        /** Saddled (horse flag 4, or a pig's / strider's saddle). */
        boolean saddled = true;
        /** Horse flag 2 (horse family only). */
        boolean tame = true;
        /** Item in the player's selected hotbar slot (null: empty). */
        String hand;
        /** Movement speed attribute base (null: the type's default). */
        Double speed;
        /** Horse jump strength attribute base (null: the type's default; horse family only). */
        Double jump;
        /** The velocity of the spawn packet (1/8000 block per tick; null: none). */
        int[] spawnVelocity;
        /**
         * The player boards later (header {@code watch}): until then the tick records carry the
         * mount as the client watches it ({@code watched}).
         */
        boolean watch;
    }

    /** The server's {@code BOOST_TIME} entity data for the mount (a pig or strider). */
    record Boost(int time) implements Scenario.VersionEvent {}

    /** The server's velocity packet for the mount (units of 1/8000 block per tick). */
    record MountVelocity(int x, int y, int z) implements Scenario.VersionEvent {}

    /** The server's head-yaw packet for the mount. */
    record MountHead(float yaw) implements Scenario.VersionEvent {}

    /** The server's horse flags entity data (index 16, horse family: 2 tame, 4 saddled, 32 rearing). */
    record MountFlags(int flags) implements Scenario.VersionEvent {}

    /**
     * The item in the player's selected hotbar slot changes (null: empty), as the server's slot
     * update packet does it between ticks.
     */
    record MountHand(String item) implements Scenario.VersionEvent {}

    /** The server's relative move with a look (deltas in 1/4096 blocks, pitch 0). */
    record MountMoveLook(short dx, short dy, short dz, float yaw, boolean onGround) implements Scenario.VersionEvent {}

    /**
     * A clientbound entity packet as its wire bytes ({@code name}: minecraft-data's 1.16 name):
     * ghast-client recordings of riding sessions ({@code oracle/run.sh replay --in}) carry every
     * packet of a living mount from its spawn on, the player's entity id being the harness's.
     * The real packet class decodes the bytes and the real network handler applies it;
     * set-passengers goes through {@link Ext.Ride} (the handler without its overlay message).
     */
    record EntityPacket(String name, String hex) implements Scenario.VersionEvent {}

    static Setup of(Scenario sc) {
        Ext.Setup s = Ext.of(sc);
        return s == null ? null : s.mount;
    }

    // ---- harness hooks -----------------------------------------------------------------------------

    /** Before the spawn packet: the server's state of the mount. */
    static void prepare(Harness.Run run, Entity server, Ents.Spawn sp) {
        Setup m = of(run.sc);
        if (m == null || sp.id() != MOUNT || !(server instanceof LivingEntity le)) {
            return;
        }
        if (server instanceof HorseBaseEntity h) {
            h.setTame(m.tame);
            try {
                java.lang.reflect.Method f = HorseBaseEntity.class.getDeclaredMethod("setHorseFlag", int.class, boolean.class);
                f.setAccessible(true);
                f.invoke(h, 4, m.saddled);
            } catch (ReflectiveOperationException e) {
                throw new IllegalStateException(e);
            }
            if (m.jump != null) {
                le.getAttributeInstance(EntityAttributes.HORSE_JUMP_STRENGTH).setBaseValue(m.jump);
            }
        } else if (server instanceof PigEntity p) {
            if (m.saddled) {
                p.saddle(null);
            }
        } else if (server instanceof StriderEntity s) {
            if (m.saddled) {
                s.saddle(null);
            }
        }
        if (m.speed != null) {
            le.getAttributeInstance(EntityAttributes.GENERIC_MOVEMENT_SPEED).setBaseValue(m.speed);
        }
        if (m.spawnVelocity != null) {
            le.setVelocity(m.spawnVelocity[0] / 8000.0, m.spawnVelocity[1] / 8000.0, m.spawnVelocity[2] / 8000.0);
        }
    }

    /** After the spawn and entity data packets: the attributes packet of a living entity's spawn. */
    static void afterSpawn(Harness.Run run, Entity server, Ents.Spawn sp) {
        if (of(run.sc) == null || sp.id() != MOUNT || !(server instanceof LivingEntity le)) {
            return;
        }
        net.minecraft.network.packet.s2c.play.EntityAttributesS2CPacket p =
                new net.minecraft.network.packet.s2c.play.EntityAttributesS2CPacket(sp.id(), le.getAttributes().getAttributesToSend());
        PacketByteBuf b = Harness.buf();
        try {
            p.write(b);
        } catch (java.io.IOException e) {
            throw new IllegalStateException(e);
        }
        Harness.net.onEntityAttributes(Harness.read(new net.minecraft.network.packet.s2c.play.EntityAttributesS2CPacket(), b));
    }

    /** End of setup: the held item. */
    static void finishSetup(Harness.Run run) {
        Setup m = of(run.sc);
        if (m == null || m.hand == null) {
            return;
        }
        run.player.inventory.main.set(run.player.inventory.selectedSlot, new ItemStack(
                Registry.ITEM.getOrEmpty(new Identifier(m.hand)).orElseThrow(() -> new IllegalArgumentException("item " + m.hand))));
    }

    /**
     * Before each tick: the mount never plays its ambient sound. A real client's mob plays it at
     * random ({@code MobEntity.baseTick}: the entity's unseeded random against
     * {@code ambientSoundChance}), and a horse's ambient sound makes it rear one time in ten
     * ({@code HorseBaseEntity.getAmbientSound} -> {@code updateAnger}): no client can predict that,
     * so the cases leave it out (the random is still drawn).
     */
    static void beforeTick(Harness.Run run) {
        if (of(run.sc) != null && run.world.getEntityById(MOUNT) instanceof net.minecraft.entity.mob.MobEntity mob) {
            mob.ambientSoundChance = -1_000_000;
        }
        if (run.entityPackets) {
            // A recording's mounts: the same (ghast does not model the random rearing either).
            for (Entity e : run.world.getEntities()) {
                if (e instanceof net.minecraft.entity.mob.MobEntity mob) {
                    mob.ambientSoundChance = -1_000_000;
                }
            }
        }
    }

    @SuppressWarnings("unchecked")
    static boolean apply(Harness.Run run, Scenario.VersionEvent e) {
        if (e instanceof EntityPacket p) {
            entityPacket(run, p);
            return true;
        }
        if (e instanceof Boost bo) {
            Entity v = run.world.getEntityById(MOUNT);
            Class<?> owner = v instanceof PigEntity ? PigEntity.class : StriderEntity.class;
            TrackedData<Integer> data = (TrackedData<Integer>) Reflect.get(owner, null, "BOOST_TIME");
            PacketByteBuf b = Harness.buf();
            b.writeVarInt(MOUNT);
            b.writeByte(data.getId());
            b.writeVarInt(TrackedDataHandlerRegistry.getId(TrackedDataHandlerRegistry.INTEGER));
            b.writeVarInt(bo.time());
            b.writeByte(255);
            Harness.net.onEntityTrackerUpdate(Harness.read(new net.minecraft.network.packet.s2c.play.EntityTrackerUpdateS2CPacket(), b));
            return true;
        }
        if (e instanceof MountHand h) {
            run.player.inventory.main.set(run.player.inventory.selectedSlot, h.item() == null ? ItemStack.EMPTY
                    : new ItemStack(Registry.ITEM.getOrEmpty(new Identifier(h.item())).orElseThrow(() -> new IllegalArgumentException("item " + h.item()))));
            return true;
        }
        if (e instanceof MountHead h) {
            PacketByteBuf b = Harness.buf();
            b.writeVarInt(MOUNT);
            b.writeByte(angle(h.yaw()));
            Harness.net.onEntitySetHeadYaw(Harness.read(new net.minecraft.network.packet.s2c.play.EntitySetHeadYawS2CPacket(), b));
            return true;
        }
        if (e instanceof MountFlags f) {
            TrackedData<Byte> data = (TrackedData<Byte>) Reflect.get(HorseBaseEntity.class, null, "HORSE_FLAGS");
            PacketByteBuf b = Harness.buf();
            b.writeVarInt(MOUNT);
            b.writeByte(data.getId());
            b.writeVarInt(TrackedDataHandlerRegistry.getId(TrackedDataHandlerRegistry.BYTE));
            b.writeByte(f.flags());
            b.writeByte(255);
            Harness.net.onEntityTrackerUpdate(Harness.read(new net.minecraft.network.packet.s2c.play.EntityTrackerUpdateS2CPacket(), b));
            return true;
        }
        if (e instanceof MountMoveLook r) {
            PacketByteBuf b = Harness.buf();
            b.writeVarInt(MOUNT);
            b.writeShort(r.dx());
            b.writeShort(r.dy());
            b.writeShort(r.dz());
            b.writeByte(angle(r.yaw()));
            b.writeByte(0);
            b.writeBoolean(r.onGround());
            Harness.net.onEntityUpdate(Harness.read(new net.minecraft.network.packet.s2c.play.EntityS2CPacket.RotateAndMoveRelative(), b));
            return true;
        }
        if (e instanceof MountVelocity mv) {
            PacketByteBuf b = Harness.buf();
            b.writeVarInt(MOUNT);
            b.writeShort(mv.x());
            b.writeShort(mv.y());
            b.writeShort(mv.z());
            Harness.net.onVelocityUpdate(Harness.read(new net.minecraft.network.packet.s2c.play.EntityVelocityUpdateS2CPacket(), b));
            return true;
        }
        return false;
    }

    private static void entityPacket(Harness.Run run, EntityPacket p) {
        run.entityPackets = true;
        PacketByteBuf b = new PacketByteBuf(io.netty.buffer.Unpooled.wrappedBuffer(io.netty.buffer.ByteBufUtil.decodeHexDump(p.hex())));
        if (p.name().equals("set_passengers")) {
            int vehicle = b.readVarInt();
            int[] passengers = b.readIntArray();
            if (b.readableBytes() != 0) {
                throw new IllegalStateException("unread bytes in set_passengers");
            }
            Ext.apply(run, new Ext.Ride(vehicle, passengers));
            return;
        }
        net.minecraft.network.Packet<net.minecraft.network.listener.ClientPlayPacketListener> packet = switch (p.name()) {
            case "spawn_entity_living" -> new net.minecraft.network.packet.s2c.play.MobSpawnS2CPacket();
            case "entity_metadata" -> new net.minecraft.network.packet.s2c.play.EntityTrackerUpdateS2CPacket();
            case "entity_update_attributes" -> new net.minecraft.network.packet.s2c.play.EntityAttributesS2CPacket();
            case "entity_velocity" -> new net.minecraft.network.packet.s2c.play.EntityVelocityUpdateS2CPacket();
            case "rel_entity_move" -> new net.minecraft.network.packet.s2c.play.EntityS2CPacket.MoveRelative();
            case "entity_move_look" -> new net.minecraft.network.packet.s2c.play.EntityS2CPacket.RotateAndMoveRelative();
            case "entity_look" -> new net.minecraft.network.packet.s2c.play.EntityS2CPacket.Rotate();
            case "entity_teleport" -> new net.minecraft.network.packet.s2c.play.EntityPositionS2CPacket();
            case "entity_head_rotation" -> new net.minecraft.network.packet.s2c.play.EntitySetHeadYawS2CPacket();
            case "entity_equipment" -> new net.minecraft.network.packet.s2c.play.EntityEquipmentUpdateS2CPacket();
            case "entity_destroy" -> new net.minecraft.network.packet.s2c.play.EntitiesDestroyS2CPacket();
            case "vehicle_move" -> new net.minecraft.network.packet.s2c.play.VehicleMoveS2CPacket();
            default -> throw new IllegalArgumentException("entity packet " + p.name());
        };
        Harness.read(packet, b).apply(Harness.net);
    }

    /** The angle byte of the harness's packets: {@code (int) (yaw * 256 / 360)}. */
    private static int angle(float yaw) {
        return (int) (yaw * 256.0F / 360.0F);
    }

    // ---- recording ---------------------------------------------------------------------------------

    /** The {@code vehicle} of a tick record while the player rides a living mount. */
    static void vehicleRecord(Json j, Harness.Run run, LivingEntity m) {
        vehicleRecord(j, run, m, "vehicle");
    }

    /**
     * Before boarding ({@link Setup#watch}): the mount as the client watches it, under the key
     * {@code watched} (the same fields).
     */
    static void watchedRecord(Json j, Harness.Run run) {
        Setup m = of(run.sc);
        if (m != null && m.watch && run.world.getEntityById(MOUNT) instanceof LivingEntity le) {
            vehicleRecord(j, run, le, "watched");
        }
    }

    private static void vehicleRecord(Json j, Harness.Run run, LivingEntity m, String key) {
        Class<?> le = LivingEntity.class;
        j.key(key).beginObject().field("id", m.getEntityId()).field("type", Registry.ENTITY_TYPE.getId(m.getType()).getPath());
        j.key("pos").beginArray().f64(m.getX()).f64(m.getY()).f64(m.getZ()).endArray();
        net.minecraft.util.math.Vec3d vel = m.getVelocity();
        j.key("vel").beginArray().f64(vel.x).f64(vel.y).f64(vel.z).endArray();
        j.fieldF32("yaw", m.yaw).fieldF32("pitch", m.pitch);
        j.fieldF32("body_yaw", m.bodyYaw).fieldF32("head_yaw", m.headYaw);
        net.minecraft.util.math.Box bb = m.getBoundingBox();
        j.key("bb").beginArray().f64(bb.minX).f64(bb.minY).f64(bb.minZ).f64(bb.maxX).f64(bb.maxY).f64(bb.maxZ).endArray();
        j.field("on_ground", m.isOnGround()).field("horizontal_collision", m.horizontalCollision).field("vertical_collision", m.verticalCollision);
        j.fieldF32("fall_distance", m.fallDistance);
        j.field("touching_water", m.isTouchingWater());
        j.fieldF32("step_height", m.stepHeight);
        j.fieldF32("flying_speed", m.flyingSpeed).fieldF32("movement_speed", m.getMovementSpeed());
        j.fieldF32("limb_distance", m.limbDistance).fieldF32("limb_angle", m.limbAngle);
        j.field("controlled", m.isLogicalSideForUpdatingMovement());
        j.field("lerp_steps", Reflect.getInt(le, m, "bodyTrackingIncrements"));
        if (key.equals("watched")) {
            j.field("head_steps", Reflect.getInt(le, m, "headTrackingIncrements"));
        }
        if (m instanceof HorseBaseEntity h) {
            Class<?> c = HorseBaseEntity.class;
            j.key("horse").beginObject();
            j.fieldF32("jump_strength", Reflect.getFloat(c, h, "jumpStrength"));
            j.field("in_air", h.isInAir());
            j.field("jumping", Reflect.getBoolean(c, h, "jumping"));
            j.field("angry", h.isAngry());
            j.field("angry_ticks", Reflect.getInt(c, h, "angryTicks"));
            j.fieldF32("angry_progress", Reflect.getFloat(c, h, "angryAnimationProgress"));
            j.fieldF32("last_angry_progress", Reflect.getFloat(c, h, "lastAngryAnimationProgress"));
            j.endObject();
        }
        Object sc = m instanceof PigEntity ? Reflect.get(PigEntity.class, m, "saddledComponent")
                : m instanceof StriderEntity ? Reflect.get(StriderEntity.class, m, "saddledComponent") : null;
        if (sc instanceof net.minecraft.entity.SaddledComponent s) {
            j.key("boost").beginObject().field("boosted", s.boosted).field("ticks", s.field_23216).field("time", s.currentBoostTime).endObject();
        }
        if (m instanceof StriderEntity s) {
            j.field("cold", s.isCold());
        }
        Class<?> cp = net.minecraft.client.network.ClientPlayerEntity.class;
        j.key("rider_jump").beginArray().value(Reflect.getInt(cp, run.player, "field_3938")).f32(Reflect.getFloat(cp, run.player, "field_3922"))
                .endArray();
        j.endObject();
    }

    static void header(Json j, Setup m) {
        j.key("mount").beginObject().field("saddled", m.saddled).field("tame", m.tame);
        if (m.hand != null) {
            j.field("hand", m.hand);
        }
        if (m.speed != null) {
            j.fieldF64("speed", m.speed);
        }
        if (m.jump != null) {
            j.fieldF64("jump", m.jump);
        }
        if (m.watch) {
            j.field("watch", true);
        }
        if (m.spawnVelocity != null) {
            j.key("spawn_velocity").beginArray().value(m.spawnVelocity[0]).value(m.spawnVelocity[1]).value(m.spawnVelocity[2]).endArray();
        }
        j.endObject();
    }

    static Setup readSetup(JsonObject o) {
        Setup m = new Setup();
        m.saddled = o.get("saddled").getAsBoolean();
        m.tame = o.get("tame").getAsBoolean();
        m.hand = o.has("hand") ? o.get("hand").getAsString() : null;
        m.speed = o.has("speed") ? ScenarioReader.f64(o.get("speed")) : null;
        m.jump = o.has("jump") ? ScenarioReader.f64(o.get("jump")) : null;
        m.watch = o.has("watch") && o.get("watch").getAsBoolean();
        if (o.has("spawn_velocity")) {
            com.google.gson.JsonArray v = o.getAsJsonArray("spawn_velocity");
            m.spawnVelocity = new int[] {v.get(0).getAsInt(), v.get(1).getAsInt(), v.get(2).getAsInt()};
        }
        return m;
    }

    static boolean event(Json j, Scenario.VersionEvent e) {
        if (e instanceof Boost b) {
            j.field("type", "mount_boost").field("time", b.time());
            return true;
        }
        if (e instanceof MountVelocity v) {
            j.field("type", "mount_velocity").field("x", v.x()).field("y", v.y()).field("z", v.z());
            return true;
        }
        if (e instanceof MountHead h) {
            j.field("type", "mount_head").fieldF32("yaw", h.yaw());
            return true;
        }
        if (e instanceof MountHand h) {
            j.field("type", "mount_hand");
            if (h.item() != null) {
                j.field("item", h.item());
            }
            return true;
        }
        if (e instanceof MountFlags f) {
            j.field("type", "mount_flags").field("flags", f.flags());
            return true;
        }
        if (e instanceof EntityPacket p) {
            j.field("type", "entity_packet").field("packet", p.name()).field("hex", p.hex());
            return true;
        }
        if (e instanceof MountMoveLook r) {
            j.field("type", "mount_move_look").key("delta").beginArray().value(r.dx()).value(r.dy()).value(r.dz()).endArray();
            j.fieldF32("yaw", r.yaw()).field("on_ground", r.onGround());
            return true;
        }
        return false;
    }

    static Scenario.VersionEvent readEvent(JsonObject ev) {
        return switch (ev.get("type").getAsString()) {
            case "mount_boost" -> new Boost(ev.get("time").getAsInt());
            case "mount_velocity" -> new MountVelocity(ev.get("x").getAsInt(), ev.get("y").getAsInt(), ev.get("z").getAsInt());
            case "mount_head" -> new MountHead(ScenarioReader.f32(ev.get("yaw")));
            case "mount_hand" -> new MountHand(ev.has("item") ? ev.get("item").getAsString() : null);
            case "mount_flags" -> new MountFlags(ev.get("flags").getAsInt());
            case "entity_packet" -> new EntityPacket(ev.get("packet").getAsString(), ev.get("hex").getAsString());
            case "mount_move_look" -> {
                com.google.gson.JsonArray d = ev.getAsJsonArray("delta");
                yield new MountMoveLook(d.get(0).getAsShort(), d.get(1).getAsShort(), d.get(2).getAsShort(),
                        ScenarioReader.f32(ev.get("yaw")), ev.get("on_ground").getAsBoolean());
            }
            default -> null;
        };
    }

    // ---- cases -------------------------------------------------------------------------------------

    private static int s(String spec) {
        return States.id(spec);
    }

    private static void addEvent(Scenario sc, int tick, Scenario.Event e) {
        Scenario.Tick tk = sc.ticks.get(tick);
        List<Scenario.Event> events = new ArrayList<>(tk.events());
        events.add(e);
        sc.ticks.set(tick, new Scenario.Tick(tk.keys(), tk.yaw(), tk.pitch(), List.copyOf(events)));
    }

    /** The case rides {@code type} at a position: spawned at setup, boarded in the first tick. */
    static Setup mount(Scenario sc, String type, double x, double y, double z, float yaw) {
        Ext.Setup st = Ext.setup(sc);
        st.ride = true;
        st.withEntities = true;
        st.mount = new Setup();
        st.entities.add(new Ents.Spawn(MOUNT, type, x, y, z, yaw, 0));
        addEvent(sc, 0, new Ext.Ride(MOUNT, new int[] {Harness.PLAYER_ENTITY_ID}));
        return st.mount;
    }

    private static Scenario flat(String name) {
        return new Scenario(name).fill(-24, 63, -24, 24, 63, 24, s("stone"), 0);
    }

    /** The server moves the mount by {@code (dx, dy, dz)} blocks every tick from {@code from} on. */
    private static void roll(Scenario sc, int from, int to, double dx, double dy, double dz) {
        for (int t = from; t < to && t < sc.ticks.size(); t++) {
            addEvent(sc, t, new Ents.Rel(MOUNT, (short) Math.round(dx * 4096), (short) Math.round(dy * 4096), (short) Math.round(dz * 4096), true));
        }
    }

    static List<Scenario> golden() {
        List<Scenario> l = new ArrayList<>(cases());
        for (int i = 0; i < GOLDEN_FUZZ; i++) {
            l.add(fuzz(1, i, 60));
        }
        l.addAll(RideBlocks.mounts());
        return l;
    }

    static List<Scenario> cases() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();

        Scenario walk = flat("horse_walk").desc("ride a saddled horse: forward, strafe, turn, back, idle (speed attribute)")
                .spawn(0.5, 65, 0.5, 0, 0).run(5, 0).run(30, FORWARD).run(15, FORWARD | LEFT, 40, 0).run(10, RIGHT, 80, 10)
                .run(15, BACK, 60, -20).run(10, FORWARD | SPRINT, 0, 0).run(20, 0);
        Setup m = mount(walk, "horse", 0.5, 64, 0.5, 0.0F);
        m.speed = 0.3;
        m.jump = 0.7;
        l.add(walk);

        Scenario jump = flat("horse_jump_bar").desc("charge and release the jump bar: short, full and over-charged presses, standing and running")
                .fill(-3, 64, 12, 3, 65, 12, s("stone"), 0)
                .spawn(0.5, 65, 0.5, 0, 0).run(5, 0).run(1, JUMP).run(20, 0).run(5, JUMP).run(20, 0).run(9, JUMP).run(20, 0)
                .run(25, JUMP).run(20, 0).run(5, FORWARD).run(8, FORWARD | JUMP).run(30, FORWARD).run(12, FORWARD | JUMP).run(30, FORWARD);
        m = mount(jump, "horse", 0.5, 64, 0.5, 0.0F);
        m.speed = 0.25;
        m.jump = 0.9;
        l.add(jump);

        Scenario steps = flat("horse_steps").desc("a horse steps up full blocks (step height 1), not two; slabs, stairs, a fence")
                .fill(-4, 64, 4, 4, 64, 5, s("stone"), 0).fill(-4, 64, 8, 4, 65, 9, s("oak_planks"), 0)
                .fill(-4, 65, 10, 4, 65, 11, s("smooth_stone_slab"), 0).fill(-4, 64, 10, 4, 64, 11, s("stone"), 0)
                .fill(-4, 64, 14, 4, 67, 14, s("stone"), 0).fill(6, 64, -6, 6, 64, 6, s("oak_fence"), 0)
                .spawn(0.5, 65, 0.5, 0, 0).run(3, 0).run(60, FORWARD).run(30, FORWARD, -90, 0).run(20, BACK, -90, 0);
        m = mount(steps, "horse", 0.5, 64, 0.5, 0.0F);
        m.speed = 0.3;
        l.add(steps);

        Scenario water = flat("horse_water").desc("ride into deep and flowing water and out again (the horse's water travel)")
                .fill(-6, 60, 4, 6, 63, 16, s("water"), 0).fill(-6, 63, 17, 6, 63, 20, s("water[level=2]"), 0)
                .spawn(0.5, 65, 0.5, 0, 0).run(3, 0).run(70, FORWARD).run(20, FORWARD | JUMP).run(20, BACK).run(10, 0);
        m = mount(water, "horse", 0.5, 64, 0.5, 0.0F);
        m.speed = 0.25;
        l.add(water);

        Scenario ground = flat("horse_grounds").desc("ice, blue ice, soul sand, slime and honey under a horse")
                .fill(-4, 63, 3, 4, 63, 8, s("ice"), 0).fill(-4, 63, 9, 4, 63, 12, s("blue_ice"), 0)
                .fill(-4, 63, 13, 4, 63, 16, s("soul_sand"), 0).fill(-4, 63, 17, 4, 63, 20, s("slime_block"), 0)
                .fill(-4, 63, 21, 4, 63, 23, s("honey_block"), 0)
                .spawn(0.5, 65, 0.5, 0, 0).run(3, 0).run(80, FORWARD).run(10, JUMP).run(20, 0);
        m = mount(ground, "horse", 0.5, 64, 0.5, 0.0F);
        m.speed = 0.3;
        l.add(ground);

        Scenario ceiling = flat("horse_low_ceiling").desc("a ceiling 2.5 blocks up: jumps hit it; a 1-block step under it")
                .fill(-6, 66, -6, 6, 66, 12, s("stone"), 0).fill(-6, 64, 6, 6, 64, 7, s("stone"), 0)
                .spawn(0.5, 65, 0.5, 0, 0).run(3, 0).run(12, JUMP).run(20, 0).run(40, FORWARD).run(10, FORWARD | JUMP).run(20, FORWARD);
        m = mount(ceiling, "horse", 0.5, 64, 0.5, 0.0F);
        m.speed = 0.3;
        m.jump = 1.0;
        l.add(ceiling);

        Scenario drop = flat("horse_drop").desc("ride off a ledge and fall four blocks")
                .fill(-6, 59, 5, 6, 63, 20, s("air"), 0).fill(-6, 59, 5, 6, 59, 20, s("stone"), 0)
                .spawn(0.5, 65, 0.5, 0, 0).run(3, 0).run(50, FORWARD).run(10, 0);
        m = mount(drop, "horse", 0.5, 64, 0.5, 0.0F);
        m.speed = 0.3;
        l.add(drop);

        Scenario plain = flat("horse_unsaddled").desc("a tame horse without a saddle: the client still moves it, the keys do not")
                .spawn(0.5, 65, 0.5, 0, 0).run(3, 0).run(20, FORWARD).run(10, JUMP).run(10, 0);
        m = mount(plain, "horse", 0.5, 66, 0.5, 0.0F);
        m.saddled = false;
        l.add(plain);

        Scenario fix = flat("horse_server_correction").desc("the server corrects the horse (move-vehicle) and pushes it (velocity)")
                .spawn(0.5, 65, 0.5, 0, 0).run(5, 0).run(40, FORWARD);
        m = mount(fix, "horse", 0.5, 64, 0.5, 0.0F);
        m.speed = 0.3;
        addEvent(fix, 12, new Ext.VehicleMove(0.5, 64, 2.0, 10.0F, 0.0F));
        addEvent(fix, 20, new MountVelocity(2000, 3000, -1000));
        addEvent(fix, 30, new Ext.VehicleMove(1.5, 65.5, 3.0, -30.0F, 5.0F));
        l.add(fix);

        Scenario off = flat("horse_dismount").desc("sneak while riding: the client gets off by itself; then walk")
                .spawn(0.5, 65, 0.5, 0, 0).run(5, 0).run(15, FORWARD).run(3, FORWARD | SNEAK).run(20, FORWARD);
        m = mount(off, "horse", 0.5, 64, 0.5, 0.0F);
        m.speed = 0.3;
        l.add(off);

        Scenario kicked = flat("horse_server_dismount").desc("the server takes the player off (set-passengers without it)")
                .spawn(0.5, 65, 0.5, 0, 0).run(5, 0).run(25, FORWARD);
        m = mount(kicked, "horse", 0.5, 64, 0.5, 0.0F);
        m.speed = 0.3;
        addEvent(kicked, 15, new Ext.Ride(MOUNT, new int[0]));
        l.add(kicked);

        String[] family = {"donkey", "mule", "skeleton_horse", "zombie_horse"};
        for (String f : family) {
            Scenario c = flat(f + "_ride").desc("ride a saddled " + f + ": walk, jump, a step, water")
                    .fill(-4, 64, 8, 4, 64, 9, s("stone"), 0).fill(-6, 60, 14, 6, 63, 22, s("water"), 0)
                    .spawn(0.5, 65, 0.5, 0, 0).run(3, 0).run(30, FORWARD).run(8, FORWARD | JUMP).run(40, FORWARD).run(20, FORWARD | LEFT);
            m = mount(c, f, 0.5, 64, 0.5, 0.0F);
            l.add(c);
        }

        for (String f : new String[] {"llama", "trader_llama"}) {
            Scenario c = flat(f + "_ride").desc("sit on a " + f + " the server moves (relative moves, a teleport, a look)")
                    .spawn(0.5, 65, 0.5, 0, 0).run(5, 0).run(50, FORWARD);
            mount(c, f, 0.5, 64, 0.5, 0.0F);
            roll(c, 3, 25, 0.1, 0.0, 0.2);
            addEvent(c, 30, new Ents.Move(MOUNT, 4.5, 64, 6.25, 90.0F, true));
            addEvent(c, 40, new Ents.Look(MOUNT, 200.0F));
            l.add(c);
        }

        Scenario pig = flat("pig_carrot").desc("a saddled pig steered with a carrot on a stick: it walks where the rider looks; steps; a boost")
                .fill(-4, 64, 8, 4, 64, 9, s("stone"), 0).fill(-4, 64, 14, 4, 65, 15, s("stone"), 0)
                .spawn(0.5, 65, 0.5, 0, 0).run(3, 0).run(40, 0).run(20, BACK, 60, 10).run(30, FORWARD, -30, -10).run(40, 0, 10, 0);
        m = mount(pig, "pig", 0.5, 64, 0.5, 0.0F);
        m.hand = "carrot_on_a_stick";
        addEvent(pig, 60, new Boost(140));
        l.add(pig);

        Scenario pigWater = flat("pig_water").desc("a steered pig walks into water and out")
                .fill(-6, 61, 6, 6, 63, 14, s("water"), 0).spawn(0.5, 65, 0.5, 0, 0).run(3, 0).run(80, 0);
        m = mount(pigWater, "pig", 0.5, 64, 0.5, 0.0F);
        m.hand = "carrot_on_a_stick";
        l.add(pigWater);

        Scenario pigServer = flat("pig_no_stick").desc("a saddled pig without the stick: the server moves it")
                .spawn(0.5, 65, 0.5, 0, 0).run(5, 0).run(40, FORWARD);
        mount(pigServer, "pig", 0.5, 64, 0.5, 0.0F);
        roll(pigServer, 3, 30, 0.15, 0.0, -0.05);
        l.add(pigServer);

        Scenario lava = new Scenario("strider_lava").fill(-24, 59, -24, 24, 59, 24, s("netherrack"), 0)
                .fill(-24, 60, -24, 24, 63, 24, s("lava"), 0).fill(-24, 60, 10, 24, 63, 24, s("netherrack"), 0)
                .fill(-3, 64, 18, 3, 64, 19, s("netherrack"), 0)
                .desc("a strider on a lava lake (it walks on lava sources), onto land (cold: slower), a step, a boost")
                .spawn(0.5, 65.5, 0.5, 0, 0).run(5, 0).run(80, 0).run(20, 0, 90, 0).run(20, 0, 0, 0);
        Ext.setup(lava).dimension = "the_nether";
        m = mount(lava, "strider", 0.5, 64, 0.5, 0.0F);
        m.hand = "warped_fungus_on_a_stick";
        addEvent(lava, 30, new Boost(200));
        l.add(lava);

        Scenario sink = new Scenario("strider_flowing_lava").fill(-24, 59, -24, 24, 59, 24, s("netherrack"), 0)
                .fill(-24, 60, -24, 24, 62, 24, s("lava"), 0).fill(-24, 63, 4, 24, 63, 24, s("lava[level=2]"), 0)
                .fill(-24, 63, -24, 24, 63, 3, s("lava"), 0).fill(-3, 63, -3, 3, 64, -3, s("lava"), 0)
                .desc("a strider on flowing lava (no floor: it floats up) and under lava")
                .spawn(0.5, 65.5, 0.5, 0, 0).run(5, 0).run(60, 0).run(30, 0, 180, 0);
        Ext.setup(sink).dimension = "the_nether";
        m = mount(sink, "strider", 0.5, 64, 0.5, 0.0F);
        m.hand = "warped_fungus_on_a_stick";
        l.add(sink);

        Scenario cold = flat("strider_overworld").desc("a steered strider on stone and water in the overworld (cold)")
                .fill(-6, 61, 8, 6, 63, 14, s("water"), 0).spawn(0.5, 65.5, 0.5, 0, 0).run(3, 0).run(60, 0);
        m = mount(cold, "strider", 0.5, 64, 0.5, 0.0F);
        m.hand = "warped_fungus_on_a_stick";
        l.add(cold);

        Scenario sServer = new Scenario("strider_no_stick").fill(-24, 59, -24, 24, 63, 24, s("lava"), 0)
                .desc("a strider without the stick on lava: the server moves it (the rider's height follows its legs)")
                .spawn(0.5, 65.5, 0.5, 0, 0).run(5, 0).run(40, 0);
        Ext.setup(sServer).dimension = "the_nether";
        mount(sServer, "strider", 0.5, 64, 0.5, 0.0F);
        roll(sServer, 3, 30, 0.0, 0.0, 0.2);
        l.add(sServer);
        return l;
    }

    private static final String[] TYPES = {"horse", "horse", "horse", "horse", "horse", "donkey", "mule", "skeleton_horse", "zombie_horse",
        "pig", "pig", "strider", "strider", "strider", "llama", "trader_llama"};

    /**
     * Randomized mount cases ({@code _mo} suffix): a mount type, saddle and held stick; a terrain of steps,
     * walls, slabs, fences, water, lava (striders, mostly in the nether), slippery and sticky blocks and
     * low ceilings; random keys (jump bar presses of random lengths), looks, server corrections, mount
     * velocities, boosts, relative moves for mounts the server moves, and dismounts.
     */
    static Scenario fuzz(long seed, int index, int ticks) {
        Harness.init();
        Rng x = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x6d6f756e74L);
        Scenario sc = new Scenario("fuzz_s" + seed + "_" + index + "_mo");
        String type = x.pick(TYPES);
        boolean strider = type.equals("strider");
        boolean nether = strider && x.chance(0.7);
        String floor = nether ? "netherrack" : "stone";
        sc.fill(-32, 59, -32, 32, 59, 32, s(floor), 0).fill(-32, 60, -32, 32, 63, 32, s(floor), 0);
        String[] grounds = strider
                ? new String[] {"lava", "lava", "lava", "lava[level=3]", "water", "netherrack", "soul_sand", "magma_block", "basalt"}
                : new String[] {"water", "water", "stone", "grass_block", "ice", "packed_ice", "blue_ice", "soul_sand", "slime_block",
                    "honey_block", "sand", "water[level=3]", "farmland", "lava"};
        int patches = x.range(3, 12);
        for (int i = 0; i < patches; i++) {
            int cx = x.range(-12, 12), cz = x.range(-12, 12), r = x.range(1, 6);
            String g = x.pick(grounds);
            if (g.startsWith("water") || g.startsWith("lava")) {
                int bottom = x.range(60, 63);
                String fluid = g.startsWith("water") ? "water" : "lava";
                sc.fill(cx - r, bottom, cz - r, cx + r, 63, cz + r, s(fluid), 0);
                if (!g.equals(fluid)) {
                    sc.fill(cx - r, 63, cz - r, cx + r, 63, cz + r, s(g), 0);
                }
            } else {
                sc.fill(cx - r, 63, cz - r, cx + r, 63, cz + r, s(g), 0);
            }
        }
        int walls = x.range(0, 7);
        String[] wallBlocks = {"stone", "oak_planks", "oak_fence", "cobblestone_wall", "smooth_stone_slab", "oak_slab[type=top]",
            "stone_stairs", "glass_pane", "snow[layers=4]", "oak_trapdoor", "white_carpet"};
        for (int i = 0; i < walls; i++) {
            int cx = x.range(-10, 10), cz = x.range(-10, 10), len = x.range(1, 6);
            String w = x.pick(wallBlocks);
            int h = x.chance(0.6) ? 0 : x.range(1, 2);
            if (x.chance(0.5)) {
                sc.fill(cx, 64, cz, cx + len, 64 + h, cz + x.range(0, 1), s(w), 0);
            } else {
                sc.fill(cx, 64, cz, cx + x.range(0, 1), 64 + h, cz + len, s(w), 0);
            }
        }
        if (x.chance(0.25)) {
            int cx = x.range(-8, 8), cz = x.range(-8, 8), y = x.range(66, 67);
            sc.fill(cx - 5, y, cz - 5, cx + 5, y, cz + 5, s(floor), 0);
        }
        if (x.chance(0.15)) {
            int cx = x.range(-8, 8), cz = x.range(-8, 8);
            sc.fill(cx - 3, 59, cz - 3, cx + 3, 63, cz + 3, s("air"), 0).fill(cx - 3, 58, cz - 3, cx + 3, 58, cz + 3, s(floor), 0);
        }
        double mx = x.range(-3, 3) + 0.5, mz = x.range(-3, 3) + 0.5;
        // Clear the mount's spot (a fluid spot stays: striders start on lava).
        sc.fill((int) Math.floor(mx) - 1, 64, (int) Math.floor(mz) - 1, (int) Math.floor(mx) + 1, 66, (int) Math.floor(mz) + 1, s("air"), 0);
        double my = x.chance(0.85) ? 64 : 64 + x.range(1, 3);
        float yaw = (float) (x.nextDouble() * 360 - 180);
        sc.spawn(mx, my + 1.5, mz, yaw, 0);
        if (nether) {
            Ext.setup(sc).dimension = "the_nether";
        }
        float look = yaw, pitch = 0;
        int[] keySets = {0, FORWARD, FORWARD, FORWARD, FORWARD | LEFT, FORWARD | RIGHT, LEFT, RIGHT, BACK, BACK | LEFT, LEFT | RIGHT,
            FORWARD | SPRINT, JUMP, FORWARD | JUMP, JUMP, FORWARD | JUMP};
        int keys = 0;
        boolean sneaked = false;
        for (int t = 0; t < ticks; t++) {
            if (x.chance(0.12)) {
                keys = keySets[x.nextInt(keySets.length)];
                if ((keys & JUMP) != 0 && x.chance(0.5)) {
                    keys &= ~JUMP;
                }
            }
            int k = keys;
            // Jump bar presses: hold the jump key for a random number of ticks.
            if ((keys & JUMP) != 0 && x.chance(0.15)) {
                keys &= ~JUMP;
            }
            if (!sneaked && t > 10 && x.chance(0.004)) {
                k |= SNEAK;
                sneaked = true;
            }
            if (x.chance(0.2)) {
                look += (float) ((x.nextDouble() - 0.5) * 90);
                pitch = (float) Math.max(-90, Math.min(90, pitch + (x.nextDouble() - 0.5) * 40));
            }
            sc.run(1, k, look, pitch);
        }
        Setup m = mount(sc, type, mx, my, mz, yaw);
        boolean horse = !type.equals("pig") && !strider && !type.endsWith("llama");
        if (horse) {
            m.saddled = x.chance(0.85);
            m.speed = 0.1125 + x.nextDouble() * 0.225;
            m.jump = 0.4 + x.nextDouble() * 0.6;
        } else if (!type.endsWith("llama")) {
            if (x.chance(0.8)) {
                m.hand = strider ? "warped_fungus_on_a_stick" : "carrot_on_a_stick";
            }
            if (x.chance(0.3)) {
                m.speed = (strider ? 0.175 : 0.25) * (0.7 + x.nextDouble() * 0.6);
            }
        }
        boolean controlled = horse || m.hand != null;
        double vx = (x.nextDouble() - 0.5) * 0.5, vz = (x.nextDouble() - 0.5) * 0.5, vy = 0;
        int every = x.chance(0.5) ? 1 : x.range(2, 4);
        for (int t = 2; t < ticks; t++) {
            if (controlled) {
                if (t > 4 && x.chance(0.015)) {
                    addEvent(sc, t, new Ext.VehicleMove(mx + (x.nextDouble() - 0.5) * 6, 64 + x.nextDouble() * 2, mz + (x.nextDouble() - 0.5) * 6,
                            (float) (x.nextDouble() * 360 - 180), (float) ((x.nextDouble() - 0.5) * 60)));
                }
                if (x.chance(0.01)) {
                    addEvent(sc, t, new MountVelocity(x.range(-4000, 4000), x.range(-2000, 4000), x.range(-4000, 4000)));
                }
            } else {
                if (x.chance(0.05)) {
                    vx = (x.nextDouble() - 0.5) * 0.5;
                    vz = (x.nextDouble() - 0.5) * 0.5;
                    vy = x.chance(0.2) ? (x.nextDouble() - 0.5) * 0.4 : 0;
                }
                if (t % every == 0) {
                    if (x.chance(0.15)) {
                        addEvent(sc, t, new Ents.Look(MOUNT, (float) (x.nextDouble() * 360 - 180)));
                    } else {
                        addEvent(sc, t, new Ents.Rel(MOUNT, (short) Math.round(vx * every * 4096), (short) Math.round(vy * every * 4096),
                                (short) Math.round(vz * every * 4096), x.chance(0.8)));
                    }
                }
                if (x.chance(0.02)) {
                    addEvent(sc, t, new Ents.Move(MOUNT, mx + (x.nextDouble() - 0.5) * 8, 64 + x.nextDouble(), mz + (x.nextDouble() - 0.5) * 8,
                            (float) (x.nextDouble() * 360 - 180), true));
                }
            }
            if ((type.equals("pig") || strider) && x.chance(0.012)) {
                addEvent(sc, t, new Boost(x.range(140, 980)));
            }
        }
        if (x.chance(0.08)) {
            addEvent(sc, x.range(ticks / 2, ticks - 1), new Ext.Ride(MOUNT, new int[0]));
        }
        sc.description = "randomized mount case: " + type + "; steps, walls, fluids, grounds, ceilings; keys, jump bar, looks, corrections";
        return sc;
    }

    // ---- boarding a mount the server has moved -------------------------------------------------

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
     * Randomized boarding cases ({@code _mb} suffix): the mount is spawned and watched for 1 to 40
     * ticks while the server moves it as it wanders (relative moves with and without a look, looks,
     * head yaw, velocity packets, the odd teleport, the horse flags with rearing, a boost); the
     * player stands next to it or touches it (the mob's own pushes), then the server seats the
     * player and the case rides on (random keys, corrections, server moves of a mount it does not
     * control). Every tick before the ride records the watched mount.
     */
    static Scenario boardFuzz(long seed, int index, int ticks) {
        Harness.init();
        Rng x = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x626f617264L);
        Scenario sc = new Scenario("fuzz_s" + seed + "_" + index + "_mb");
        String type = x.pick(TYPES);
        boolean strider = type.equals("strider");
        boolean nether = strider && x.chance(0.7);
        String floor = nether ? "netherrack" : "stone";
        sc.fill(-32, 59, -32, 32, 63, 32, s(floor), 0);
        String[] grounds = strider ? new String[] {"lava", "lava", "lava", "netherrack", "soul_sand", "water"}
                : new String[] {"stone", "grass_block", "ice", "soul_sand", "water", "sand", "slime_block", "honey_block", "lava"};
        int patches = x.range(0, 5);
        for (int i = 0; i < patches; i++) {
            int cx = x.range(-6, 6), cz = x.range(-6, 6), r = x.range(1, 4);
            String g = x.pick(grounds);
            if (g.equals("water") || g.equals("lava")) {
                sc.fill(cx - r, x.range(60, 63), cz - r, cx + r, 63, cz + r, s(g), 0);
            } else {
                sc.fill(cx - r, 63, cz - r, cx + r, 63, cz + r, s(g), 0);
            }
        }
        int walls = x.range(0, 3);
        String[] wallBlocks = {"stone", "oak_fence", "smooth_stone_slab", "stone_stairs", "snow[layers=4]"};
        for (int i = 0; i < walls; i++) {
            int cx = x.range(-8, 8), cz = x.range(-8, 8), len = x.range(1, 5);
            sc.fill(cx, 64, cz, cx + (x.chance(0.5) ? len : 0), 64, cz + (x.chance(0.5) ? 0 : len), s(x.pick(wallBlocks)), 0);
        }
        double mx = x.range(-2, 2) + 0.5, mz = x.range(-2, 2) + 0.5;
        // The mount's spot and the player's (a fluid spot stays).
        sc.fill((int) Math.floor(mx) - 2, 64, (int) Math.floor(mz) - 2, (int) Math.floor(mx) + 2, 66, (int) Math.floor(mz) + 2, s("air"), 0);
        float yaw = (float) (x.nextDouble() * 360 - 180);
        // The player stands next to the mount, or touches it (the mob pushes it and itself).
        double dist = x.chance(0.35) ? 0.3 + x.nextDouble() * 0.6 : 1.2 + x.nextDouble() * 1.5;
        double a = x.nextDouble() * Math.PI * 2;
        double px = mx + Math.cos(a) * dist, pz = mz + Math.sin(a) * dist;
        float look = (float) Math.toDegrees(Math.atan2(-(mx - px), mz - pz));
        sc.spawn(px, 64, pz, look, 0);
        if (nether) {
            Ext.setup(sc).dimension = "the_nether";
        }
        int watch = x.range(1, Math.min(40, ticks - 10));
        float pitch = 0;
        int[] keySets = {0, FORWARD, FORWARD, FORWARD | LEFT, FORWARD | RIGHT, LEFT, RIGHT, BACK, FORWARD | SPRINT, JUMP, FORWARD | JUMP};
        int keys = 0;
        boolean sneaked = false;
        for (int t = 0; t < ticks; t++) {
            int k;
            if (t < watch) {
                // Walking up to it now and then, mostly standing.
                k = x.chance(0.15) ? x.pick(new int[] {FORWARD, LEFT, RIGHT, BACK}) : 0;
            } else {
                if (x.chance(0.12)) {
                    keys = keySets[x.nextInt(keySets.length)];
                }
                k = keys;
                if ((keys & JUMP) != 0 && x.chance(0.2)) {
                    keys &= ~JUMP;
                }
                if (!sneaked && t > watch + 10 && x.chance(0.004)) {
                    k |= SNEAK;
                    sneaked = true;
                }
            }
            if (x.chance(0.2)) {
                look += (float) ((x.nextDouble() - 0.5) * 60);
                pitch = (float) Math.max(-60, Math.min(60, pitch + (x.nextDouble() - 0.5) * 30));
            }
            sc.run(1, k, look, pitch);
        }
        Ext.Setup st = Ext.setup(sc);
        st.ride = true;
        st.withEntities = true;
        st.mount = new Setup();
        st.mount.watch = true;
        st.entities.add(new Ents.Spawn(MOUNT, type, mx, 64, mz, yaw, 0));
        Setup m = st.mount;
        boolean horse = !type.equals("pig") && !strider && !type.endsWith("llama");
        if (horse) {
            m.saddled = x.chance(0.85);
            m.tame = x.chance(0.9);
            m.speed = 0.1125 + x.nextDouble() * 0.225;
            m.jump = 0.4 + x.nextDouble() * 0.6;
        } else if (!type.endsWith("llama")) {
            if (x.chance(0.75)) {
                m.hand = strider ? "warped_fungus_on_a_stick" : "carrot_on_a_stick";
            }
            if (x.chance(0.3)) {
                m.speed = (strider ? 0.175 : 0.25) * (0.7 + x.nextDouble() * 0.6);
            }
        }
        if (x.chance(0.4)) {
            // Spawned while walking (it came into view).
            m.spawnVelocity = new int[] {x.range(-2400, 2400), x.chance(0.6) ? -627 : x.range(-1500, 1500), x.range(-2400, 2400)};
        }
        boolean controlled = horse || m.hand != null;
        // The wander: a walk the server reports with relative moves (every tick or every few),
        // velocity packets, head turns; stops and turns.
        double vx = 0, vz = 0;
        double sx = mx, sy = 64, sz = mz;
        float face = yaw;
        int every = x.chance(0.6) ? 1 : x.range(2, 3);
        boolean steerable = type.equals("pig") || strider;
        String stick = strider ? "warped_fungus_on_a_stick" : "carrot_on_a_stick";
        boolean holding = m.hand != null;
        for (int t = 0; t < ticks; t++) {
            boolean before = t < watch;
            if (!before && steerable && t > watch) {
                // The stick comes and goes (the server's slot updates) in the batch of the server's
                // moves of the pig / strider: each move packet asks whether the rider controls it.
                if (x.chance(0.06)) {
                    holding = !holding;
                    addEvent(sc, t, new MountHand(holding ? stick : null));
                }
                if (x.chance(0.5)) {
                    short dx = (short) Math.round((x.nextDouble() - 0.5) * 0.4 * 4096), dz = (short) Math.round((x.nextDouble() - 0.5) * 0.4 * 4096);
                    if (x.chance(0.5)) {
                        addEvent(sc, t, new Ents.Rel(MOUNT, dx, (short) 0, dz, x.chance(0.85)));
                    } else {
                        addEvent(sc, t, new MountMoveLook(dx, (short) 0, dz, (float) (x.nextDouble() * 360 - 180), x.chance(0.85)));
                    }
                }
                if (x.chance(0.3)) {
                    holding = !holding;
                    if (x.chance(0.2)) {
                        addEvent(sc, t, new MountHand(holding ? stick : null));
                    } else {
                        holding = !holding;
                    }
                }
                if (x.chance(0.01)) {
                    addEvent(sc, t, new MountVelocity(x.range(-3000, 3000), x.range(-1000, 2000), x.range(-3000, 3000)));
                }
                if (x.chance(0.02)) {
                    addEvent(sc, t, new Boost(x.range(140, 980)));
                }
                continue;
            }
            if (!before && controlled && t > watch) {
                // While the client moves it: the odd correction and push, as in the ride fuzz.
                if (x.chance(0.015)) {
                    addEvent(sc, t, new Ext.VehicleMove(mx + (x.nextDouble() - 0.5) * 4, 64 + x.nextDouble(), mz + (x.nextDouble() - 0.5) * 4,
                            (float) (x.nextDouble() * 360 - 180), 0.0F));
                }
                if (x.chance(0.01)) {
                    addEvent(sc, t, new MountVelocity(x.range(-3000, 3000), x.range(-1000, 2000), x.range(-3000, 3000)));
                }
                if (horse && x.chance(0.02)) {
                    // The server's horse flags (its own rearing) while the client moves it.
                    addEvent(sc, t, new MountFlags((m.tame ? 2 : 0) | (m.saddled ? 4 : 0) | (x.chance(0.5) ? 32 : 0)));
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
                    addEvent(sc, t, new MountVelocity((int) Math.round(vx * 8000), vy, (int) Math.round(vz * 8000)));
                }
            }
            if (t % every == 0 && (vx != 0 || vz != 0)) {
                short dx = (short) Math.round(vx * every * 4096), dz = (short) Math.round(vz * every * 4096);
                short dy = (short) (x.chance(0.1) ? x.range(-600, 600) : 0);
                sx += dx / 4096.0;
                sy += dy / 4096.0;
                sz += dz / 4096.0;
                boolean ground = x.chance(0.85);
                if (x.chance(0.5)) {
                    addEvent(sc, t, new MountMoveLook(dx, dy, dz, face, ground));
                } else {
                    addEvent(sc, t, new Ents.Rel(MOUNT, dx, dy, dz, ground));
                }
            } else if (x.chance(0.06)) {
                addEvent(sc, t, new Ents.Look(MOUNT, (float) (x.nextDouble() * 360 - 180)));
            }
            if (x.chance(0.2)) {
                addEvent(sc, t, new MountHead(face + (float) ((x.nextDouble() - 0.5) * 120)));
            }
            if (x.chance(0.025)) {
                double tx = sx + (x.chance(0.5) ? (x.nextDouble() - 0.5) / 20 : (x.nextDouble() - 0.5) * 3);
                double tz = sz + (x.chance(0.5) ? (x.nextDouble() - 0.5) / 20 : (x.nextDouble() - 0.5) * 3);
                sx = tx;
                sz = tz;
                addEvent(sc, t, new Ents.Move(MOUNT, tx, sy, tz, face, x.chance(0.8)));
            }
            if (horse && x.chance(before ? 0.04 : 0.01)) {
                int flags = (m.tame ? 2 : 0) | (m.saddled ? 4 : 0) | (x.chance(0.6) ? 32 : 0);
                addEvent(sc, t, new MountFlags(flags));
            }
            if ((type.equals("pig") || strider) && x.chance(0.02)) {
                addEvent(sc, t, new Boost(x.range(140, 980)));
            }
        }
        // Seated at the end of the watch's packets.
        addEvent(sc, watch, new Ext.Ride(MOUNT, new int[] {Harness.PLAYER_ENTITY_ID}));
        if (x.chance(0.06)) {
            addEvent(sc, x.range(watch + 5, ticks - 1), new Ext.Ride(MOUNT, new int[0]));
        }
        sc.description = "randomized boarding: " + type + " watched for " + watch + " ticks while the server moves it, then ridden";
        return sc;
    }

    // ---- the server's dismount of a living mount ------------------------------------------------

    /**
     * The server takes the player off a horse (the client moves it) or a pig (the server moves it:
     * no stick) and places it 0.05 to 1.85 above the ground on, beside or off the mount's centre,
     * the teleport before or after the set-passengers packet; then the free ticks (the 1.8.9
     * {@code dismount_*} cases on 1.16.5's living mounts). File {@code mounts_dismounts.jsonl.gz}.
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
                    Setup m = mount(sc, type, 0.5, 64, 0.5, 0.0F);
                    m.speed = 0.2;
                    Scenario.Teleport tp = new Scenario.Teleport(0.5 + sp[0], 64 + sp[1], 0.5 + sp[2], 0.0F, 0.0F, 0);
                    if (order == 0) {
                        addEvent(sc, 8, new Ext.Ride(MOUNT, new int[0]));
                        addEvent(sc, 8, tp);
                    } else {
                        addEvent(sc, 8, tp);
                        addEvent(sc, 8, new Ext.Ride(MOUNT, new int[0]));
                    }
                    l.add(sc);
                }
            }
        }
        return l;
    }
}
