package ghast.oracle.modern;

import com.google.gson.JsonObject;
import com.mojang.datafixers.util.Pair;
import ghast.oracle.Json;
import ghast.oracle.Scenario;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.protocol.game.ClientboundAddEntityPacket;
import net.minecraft.network.protocol.game.ClientboundRemoveEntitiesPacket;
import net.minecraft.network.protocol.game.ClientboundSetEntityDataPacket;
import net.minecraft.network.protocol.game.ClientboundSetEquipmentPacket;
import net.minecraft.network.syncher.EntityDataAccessor;
import net.minecraft.network.syncher.SynchedEntityData;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.EntityType;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.entity.projectile.FireworkRocketEntity;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;
import net.minecraft.world.phys.Vec3;

import java.util.ArrayList;
import java.util.List;
import java.util.UUID;

/**
 * Movement mechanics beyond the plain player (added for ghast 0.4.1): equipment that enables them, the
 * server packets that drive them, and their scenarios. Everything here goes through the real client:
 * equipment through {@code handleSetEquipment}, shared entity flags through {@code handleSetEntityData},
 * other entities through {@code handleAddEntity} / {@code handleRemoveEntities}; the client then ticks
 * them in the level's own order. A case uses this only when {@link Scenario#versionSetup} is a
 * {@link Setup}, so the bytes of every older golden file stay the same.
 */
final class Ext {
    private Ext() {}

    /** Version setup of a case (header key {@code ext} inside {@code setup}). */
    static final class Setup {
        /** Item in the chest slot ({@code elytra}), null for none. */
        String chest;
        /** Damage value of the chest item (an elytra at max damage - 1 cannot glide). */
        int chestDamage;
        /** Item in the selected hotbar slot for the use key instead of the shield ({@code firework_rocket}). */
        String hand;
        /** The server has the player gliding at the start (shared flag 7 in the setup entity data). */
        boolean fallFlying;
        /** Main arm left (the player's main hand entity data, from the client information). */
        boolean leftHanded;
        /** Riptide level of the hand item (a trident). */
        int riptide;
        /** It rains (the server's start-raining and rain-level game events at setup). */
        boolean raining;
        /** The case changes the world border (the level's border then ticks after the entities). */
        boolean border;
        /** Dimension type of the level ({@code the_nether}); null: the overworld. */
        String dimension;
        /**
         * Other entities spawned at setup (after the player, so they tick after it); non-null also when
         * empty: tick records then list every other entity ({@code entities}).
         */
        List<Spawn> entities;
        /** A piston case ({@link Pistons}): non-null; header key {@code pistons}. */
        Pistons.Config pistons;
    }

    static Setup setup(Scenario sc) {
        if (sc.versionSetup == null) {
            sc.versionSetup = new Setup();
        }
        return (Setup) sc.versionSetup;
    }

    static Setup of(Scenario sc) {
        return sc.versionSetup instanceof Setup s ? s : null;
    }

    // ---- events ------------------------------------------------------------------------------------

    /**
     * The server's entity data for the player's shared flags byte: the client's current byte with the
     * {@code clear} bits cleared and the {@code set} bits set (bit 3 sprinting, 4 swimming, 7 fall flying).
     */
    record SharedFlags(int set, int clear) implements Scenario.VersionEvent {}

    /**
     * The server's entity data for the player's living-entity flags byte (index 8): the client's current
     * byte with its item use (bits 1, 2) as the server sees it, then {@code clear} cleared and {@code set}
     * set (value 4: riptide spin attack).
     */
    record LivingFlags(int set, int clear) implements Scenario.VersionEvent {}

    /** Equipment packet for the player: {@code item} (null = empty) in {@code slot} with a damage value. */
    record Equip(String slot, String item, int damage) implements Scenario.VersionEvent {}

    /** A firework rocket the server spawned attached to the player (add entity + entity data). */
    record Firework(int id) implements Scenario.VersionEvent {}

    /** Remove entities packet. */
    record Remove(int id) implements Scenario.VersionEvent {}

    /** Entity event packet: event {@code event} for entity {@code id} (e.g. 71 / 72, a boat's bubble column). */
    record EntityEvent(int id, int event) implements Scenario.VersionEvent {}

    /** Set-passengers packet: {@code passengers} (entity ids, the player is {@link Harness#PLAYER_ENTITY_ID}) ride {@code vehicle}. */
    record Ride(int vehicle, int[] passengers) implements Scenario.VersionEvent {}

    /** Move-vehicle packet: the server's correction of the player's vehicle. */
    record VehicleMove(double x, double y, double z, float yaw, float pitch) implements Scenario.VersionEvent {}

    /** Set-border-center packet. */
    record BorderCenter(double x, double z) implements Scenario.VersionEvent {}

    /** Set-border-size packet (a static border). */
    record BorderSize(double size) implements Scenario.VersionEvent {}

    /** Set-border-lerp-size packet: from, to, over {@code ticks} game ticks. */
    record BorderLerp(double from, double to, long ticks) implements Scenario.VersionEvent {}

    /**
     * Our entity motion as exact doubles (ghast-client recordings: a value that came off the wire
     * as an LpVec3 survives this, while the classic 1/8000 {@code velocity} event would round it).
     */
    record Motion(double x, double y, double z) implements Scenario.VersionEvent {}

    /** An add-entity packet: {@code type} (registry name without namespace) at a position, no motion. */
    record Spawn(int id, String type, double x, double y, double z, float yaw) implements Scenario.VersionEvent {}

    /** A teleport-entity packet (absolute position, yaw, on ground): the client interpolates there. */
    record Move(int id, double x, double y, double z, float yaw, boolean onGround) implements Scenario.VersionEvent {}

    /**
     * A set-player-team packet: mode 0 create (rule and members), 1 remove, 2 update the rule, 3 add one
     * member, 4 remove one member. Members are scoreboard names: the player's name, a mob's UUID string
     * ({@link #scoreName}). The record also carries the packet body as the server encodes it.
     */
    record Team(String name, int mode, String rule, List<String> members) implements Scenario.VersionEvent {}

    /** The scoreboard name of a spawned entity (its UUID string, see {@link #spawn}). */
    static String scoreName(int id) {
        return new UUID(0x656e74L, id).toString();
    }

    private static net.minecraft.network.protocol.game.ClientboundSetPlayerTeamPacket teamPacket(Team t) {
        net.minecraft.world.scores.Scoreboard sb = new net.minecraft.world.scores.Scoreboard();
        net.minecraft.world.scores.PlayerTeam team = sb.addPlayerTeam(t.name());
        if (t.rule() != null) {
            team.setCollisionRule(switch (t.rule()) {
                case "always" -> net.minecraft.world.scores.Team.CollisionRule.ALWAYS;
                case "never" -> net.minecraft.world.scores.Team.CollisionRule.NEVER;
                case "pushOtherTeams" -> net.minecraft.world.scores.Team.CollisionRule.PUSH_OTHER_TEAMS;
                case "pushOwnTeam" -> net.minecraft.world.scores.Team.CollisionRule.PUSH_OWN_TEAM;
                default -> throw new IllegalArgumentException("collision rule " + t.rule());
            });
        }
        return switch (t.mode()) {
            case 0 -> {
                for (String m : t.members()) {
                    sb.addPlayerToTeam(m, team);
                }
                yield net.minecraft.network.protocol.game.ClientboundSetPlayerTeamPacket.createAddOrModifyPacket(team, true);
            }
            case 1 -> net.minecraft.network.protocol.game.ClientboundSetPlayerTeamPacket.createRemovePacket(team);
            case 2 -> net.minecraft.network.protocol.game.ClientboundSetPlayerTeamPacket.createAddOrModifyPacket(team, false);
            case 3, 4 -> {
                if (t.members().size() != 1) {
                    throw new IllegalArgumentException("one member per add / remove event");
                }
                yield net.minecraft.network.protocol.game.ClientboundSetPlayerTeamPacket.createPlayerPacket(team, t.members().get(0),
                        t.mode() == 3 ? net.minecraft.network.protocol.game.ClientboundSetPlayerTeamPacket.Action.ADD
                                : net.minecraft.network.protocol.game.ClientboundSetPlayerTeamPacket.Action.REMOVE);
            }
            default -> throw new IllegalArgumentException("team mode " + t.mode());
        };
    }

    /** The team packet's body bytes as the server's codec writes them. */
    private static byte[] teamBody(Team t) {
        net.minecraft.network.RegistryFriendlyByteBuf b = Harness.buf();
        net.minecraft.network.protocol.game.ClientboundSetPlayerTeamPacket.STREAM_CODEC.encode(b, teamPacket(t));
        byte[] out = new byte[b.readableBytes()];
        b.readBytes(out);
        return out;
    }

    // ---- harness hooks -----------------------------------------------------------------------------

    static net.minecraft.resources.ResourceKey<net.minecraft.world.level.Level> dimensionKey(Scenario sc) {
        Setup s = of(sc);
        return s != null && "the_nether".equals(s.dimension) ? net.minecraft.world.level.Level.NETHER
                : net.minecraft.world.level.Level.OVERWORLD;
    }

    static net.minecraft.core.Holder<net.minecraft.world.level.dimension.DimensionType> dimensionType(Scenario sc) {
        Setup s = of(sc);
        if (s == null || s.dimension == null) {
            return Harness.overworld;
        }
        return Harness.registries.lookupOrThrow(net.minecraft.core.registries.Registries.DIMENSION_TYPE)
                .getOrThrow(net.minecraft.resources.ResourceKey.create(net.minecraft.core.registries.Registries.DIMENSION_TYPE,
                        Identifier.withDefaultNamespace(s.dimension)));
    }

    /** The hand item for the use key ({@code null}: the harness's shield). */
    static ItemStack handItem(Scenario sc) {
        Setup s = of(sc);
        if (s == null || s.hand == null) {
            return null;
        }
        ItemStack stack = new ItemStack(item(s.hand));
        if (s.riptide > 0) {
            stack.enchant(Harness.registries.lookupOrThrow(net.minecraft.core.registries.Registries.ENCHANTMENT)
                    .getOrThrow(net.minecraft.world.item.enchantment.Enchantments.RIPTIDE), s.riptide);
        }
        return stack;
    }

    /** Applied in setup after equipment, before the position packet. */
    static void applySetup(Harness.Run run) {
        Setup s = of(run.sc);
        if (s == null) {
            return;
        }
        if (s.chest != null) {
            equip(run, "chest", s.chest, s.chestDamage);
        }
        if (s.raining) {
            Harness.listener.handleGameEvent(Harness.roundTrip(net.minecraft.network.protocol.game.ClientboundGameEventPacket.STREAM_CODEC,
                    new net.minecraft.network.protocol.game.ClientboundGameEventPacket(
                            net.minecraft.network.protocol.game.ClientboundGameEventPacket.START_RAINING, 0.0F)));
            Harness.listener.handleGameEvent(Harness.roundTrip(net.minecraft.network.protocol.game.ClientboundGameEventPacket.STREAM_CODEC,
                    new net.minecraft.network.protocol.game.ClientboundGameEventPacket(
                            net.minecraft.network.protocol.game.ClientboundGameEventPacket.RAIN_LEVEL_CHANGE, 1.0F)));
        }
        if (s.leftHanded) {
            @SuppressWarnings("unchecked")
            EntityDataAccessor<net.minecraft.world.entity.HumanoidArm> arm = (EntityDataAccessor<net.minecraft.world.entity.HumanoidArm>)
                    Reflect.get(net.minecraft.world.entity.Avatar.class, null, "DATA_PLAYER_MAIN_HAND");
            Harness.listener.handleSetEntityData(Harness.roundTrip(ClientboundSetEntityDataPacket.STREAM_CODEC,
                    new ClientboundSetEntityDataPacket(Harness.PLAYER_ENTITY_ID,
                            List.of(SynchedEntityData.DataValue.create(arm, net.minecraft.world.entity.HumanoidArm.LEFT)))));
        }
    }

    /** Applied at the end of setup (after the scenario's state overrides). */
    static void finishSetup(Harness.Run run) {
        // The initial record lists no entity ticks (the lists are per tick; without this the first
        // record of a case showed the previous case's last tick).
        PRE.clear();
        ORDER.clear();
        QUERY_ORDER.clear();
        Setup s = of(run.sc);
        Pistons.setup(run);
        if (s != null && s.fallFlying) {
            sharedFlags(run, 0x80, 0);
        }
        if (s != null && s.entities != null) {
            for (Spawn sp : s.entities) {
                spawn(sp);
            }
        }
    }

    private static void spawn(Spawn s) {
        EntityType<?> type = BuiltInRegistries.ENTITY_TYPE.getOptional(Identifier.withDefaultNamespace(s.type()))
                .orElseThrow(() -> new IllegalArgumentException("entity " + s.type()));
        byte yRot = (byte) Math.floor(s.yaw() * 256.0F / 360.0F);
        ClientboundAddEntityPacket add = new ClientboundAddEntityPacket(s.id(), new UUID(0x656e74L, s.id()), s.x(), s.y(), s.z(),
                0.0F, s.yaw(), type, 0, Vec3.ZERO, s.yaw());
        Harness.listener.handleAddEntity(Harness.roundTrip(ClientboundAddEntityPacket.STREAM_CODEC, add));
    }

    private static void move(Move m) {
        Harness.listener.handleTeleportEntity(Harness.roundTrip(net.minecraft.network.protocol.game.ClientboundTeleportEntityPacket.STREAM_CODEC,
                new net.minecraft.network.protocol.game.ClientboundTeleportEntityPacket(m.id(),
                        new net.minecraft.world.entity.PositionMoveRotation(new Vec3(m.x(), m.y(), m.z()), Vec3.ZERO, m.yaw(), 0.0F),
                        java.util.Set.of(), m.onGround())));
    }

    // ---- other entities around the player: boxes before the player's tick and after each tick ----

    private static final java.util.Map<Integer, net.minecraft.world.phys.AABB> PRE = new java.util.HashMap<>();
    private static final List<Entity> ORDER = new ArrayList<>();
    /** Position of each entity in the level's own {@code getEntities} order (sections, then insertion). */
    private static final java.util.Map<Integer, Integer> QUERY_ORDER = new java.util.HashMap<>();

    static void beforeEntities(Harness.Run run) {
        PRE.clear();
        ORDER.clear();
        QUERY_ORDER.clear();
        Setup s = of(run.sc);
        if (s == null || s.entities == null) {
            return;
        }
        for (Entity e : run.level.entitiesForRendering()) {
            if (e.getId() != Harness.PLAYER_ENTITY_ID) {
                PRE.put(e.getId(), e.getBoundingBox());
            }
        }
        // Tick order: the level's ticking list (insertion order).
        Object list = Reflect.get(net.minecraft.client.multiplayer.ClientLevel.class, run.level, "tickingEntities");
        @SuppressWarnings("unchecked")
        it.unimi.dsi.fastutil.ints.Int2ObjectMap<Entity> active = (it.unimi.dsi.fastutil.ints.Int2ObjectMap<Entity>)
                Reflect.get(net.minecraft.world.level.entity.EntityTickList.class, list, "active");
        ORDER.addAll(active.values());
        int k = 0;
        for (Entity e : run.level.getEntities((Entity) run.player, run.player.getBoundingBox().inflate(64.0))) {
            QUERY_ORDER.put(e.getId(), k++);
        }
    }

    /** {@code ClientLevel.tick}'s border step (after the entities in {@code Minecraft.tick}). */
    static void afterEntities(Harness.Run run) {
        Setup s = of(run.sc);
        Pistons.afterEntities(run, () -> {
            if (s != null && s.border) {
                run.level.getWorldBorder().tick();
            }
        });
        MountsCamel.afterEntities(run);
    }

    /** The {@code entities} of a tick record: every other ticking entity in tick order (cases with entities). */
    static void tickRecord(Json j, Harness.Run run) {
        Setup s = of(run.sc);
        Pistons.tickRecord(j, run);
        if (s == null || s.entities == null) {
            return;
        }
        if (run.player.getVehicle() instanceof net.minecraft.world.entity.vehicle.boat.AbstractBoat boat) {
            boat(j.key("vehicle"), boat);
        } else if (MountsFly.record(j, run)) {
            // a flying or swimming mount (MountsFly)
        } else if (Mounts.record(j, run)) {
            // a living mount (Mounts)
        } else if (run.player.getVehicle() != null) {
            // A vehicle the client does not move (a minecart): where it is after its tick.
            Entity v = run.player.getVehicle();
            j.key("vehicle").beginObject().field("id", v.getId()).field("type", BuiltInRegistries.ENTITY_TYPE.getKey(v.getType()).getPath());
            j.key("pos").beginArray().f64(v.getX()).f64(v.getY()).f64(v.getZ()).endArray();
            j.fieldF32("yaw", v.getYRot()).fieldF32("pitch", v.getXRot());
            box(j.key("bb"), v.getBoundingBox());
            j.field("authoritative", v.isLocalInstanceAuthoritative());
            j.endObject();
        }
        j.key("entities").beginArray();
        for (Entity e : ORDER) {
            if (e.getId() == Harness.PLAYER_ENTITY_ID) {
                j.beginObject().field("id", e.getId()).field("player", true).endObject();
                continue;
            }
            j.beginObject().field("id", e.getId()).field("type", BuiltInRegistries.ENTITY_TYPE.getKey(e.getType()).getPath());
            net.minecraft.world.phys.AABB pre = PRE.get(e.getId());
            if (pre != null) {
                box(j.key("pre"), pre);
            }
            if (!e.isRemoved()) {
                box(j.key("post"), e.getBoundingBox());
                j.key("pos").beginArray().f64(e.getX()).f64(e.getY()).f64(e.getZ()).endArray();
            }
            j.field("alive", e.isAlive());
            Integer q = QUERY_ORDER.get(e.getId());
            if (q != null) {
                j.field("query_order", q);
            }
            j.endObject();
        }
        j.endArray();
    }

    /** The player's boat after the tick: everything its client tick reads and writes. */
    private static void boat(Json j, net.minecraft.world.entity.vehicle.boat.AbstractBoat b) {
        Class<?> c = net.minecraft.world.entity.vehicle.boat.AbstractBoat.class;
        j.beginObject().field("id", b.getId()).field("type", BuiltInRegistries.ENTITY_TYPE.getKey(b.getType()).getPath());
        j.key("pos").beginArray().f64(b.getX()).f64(b.getY()).f64(b.getZ()).endArray();
        Vec3 v = b.getDeltaMovement();
        j.key("vel").beginArray().f64(v.x).f64(v.y).f64(v.z).endArray();
        j.fieldF32("yaw", b.getYRot()).fieldF32("pitch", b.getXRot());
        box(j.key("bb"), b.getBoundingBox());
        j.field("on_ground", b.onGround()).field("horizontal_collision", b.horizontalCollision).field("vertical_collision", b.verticalCollision);
        j.fieldF64("fall_distance", b.fallDistance);
        Object st = Reflect.get(c, b, "status"), old = Reflect.get(c, b, "oldStatus");
        j.field("status", st == null ? null : st.toString().toLowerCase());
        j.field("old_status", old == null ? null : old.toString().toLowerCase());
        j.fieldF32("delta_rotation", (Float) Reflect.get(c, b, "deltaRotation"));
        j.fieldF32("out_of_control", (Float) Reflect.get(c, b, "outOfControlTicks"));
        j.fieldF64("water_level", (Double) Reflect.get(c, b, "waterLevel"));
        j.fieldF32("land_friction", (Float) Reflect.get(c, b, "landFriction"));
        j.fieldF64("last_yd", (Double) Reflect.get(c, b, "lastYd"));
        j.key("input").beginArray().value((Boolean) Reflect.get(c, b, "inputLeft")).value((Boolean) Reflect.get(c, b, "inputRight"))
                .value((Boolean) Reflect.get(c, b, "inputUp")).value((Boolean) Reflect.get(c, b, "inputDown")).endArray();
        j.key("paddle").beginArray().value(b.getPaddleState(0)).value(b.getPaddleState(1)).endArray();
        j.field("interpolating", b.isInterpolating());
        // The player's seat among the passengers (MountsSeat).
        Entity me = net.minecraft.client.Minecraft.getInstance().player;
        j.field("seat", b.getPassengers().indexOf(me)).field("passengers", b.getPassengers().size());
        j.endObject();
    }

    /** Mouse turning of a passenger ({@code Entity.turn}): the vehicle then clamps the rotation. */
    static void afterTurn(Harness.Run run) {
        Entity v = run.player.getVehicle();
        if (v != null) {
            v.onPassengerTurned(run.player);
        }
    }

    private static void box(Json j, net.minecraft.world.phys.AABB b) {
        j.beginArray().f64(b.minX).f64(b.minY).f64(b.minZ).f64(b.maxX).f64(b.maxY).f64(b.maxZ).endArray();
    }

    static void apply(Harness.Run run, Scenario.VersionEvent e) {
        if (HeldDig.apply(run, e) || Pistons.apply(run, e) || Mounts.apply(run, e) || MountsFly.apply(run, e)
                || MountsWander.apply(run, e)) {
            return;
        }
        if (e instanceof SharedFlags f) {
            sharedFlags(run, f.set(), f.clear());
        } else if (e instanceof LivingFlags f) {
            livingFlags(run, f.set(), f.clear());
        } else if (e instanceof Equip q) {
            equip(run, q.slot(), q.item(), q.damage());
        } else if (e instanceof Firework f) {
            firework(run, f.id());
        } else if (e instanceof Motion m) {
            Harness.listener.handleSetEntityMotion(Harness.roundTrip(
                    net.minecraft.network.protocol.game.ClientboundSetEntityMotionPacket.STREAM_CODEC,
                    new net.minecraft.network.protocol.game.ClientboundSetEntityMotionPacket(Harness.PLAYER_ENTITY_ID,
                            new net.minecraft.world.phys.Vec3(m.x(), m.y(), m.z()))));
        } else if (e instanceof BorderCenter c) {
            net.minecraft.world.level.border.WorldBorder wb = new net.minecraft.world.level.border.WorldBorder();
            wb.setCenter(c.x(), c.z());
            Harness.listener.handleSetBorderCenter(Harness.roundTrip(net.minecraft.network.protocol.game.ClientboundSetBorderCenterPacket.STREAM_CODEC,
                    new net.minecraft.network.protocol.game.ClientboundSetBorderCenterPacket(wb)));
        } else if (e instanceof BorderSize z) {
            net.minecraft.world.level.border.WorldBorder wb = new net.minecraft.world.level.border.WorldBorder();
            wb.setSize(z.size());
            Harness.listener.handleSetBorderSize(Harness.roundTrip(net.minecraft.network.protocol.game.ClientboundSetBorderSizePacket.STREAM_CODEC,
                    new net.minecraft.network.protocol.game.ClientboundSetBorderSizePacket(wb)));
        } else if (e instanceof BorderLerp b) {
            net.minecraft.world.level.border.WorldBorder wb = new net.minecraft.world.level.border.WorldBorder();
            wb.lerpSizeBetween(b.from(), b.to(), b.ticks(), 0L);
            Harness.listener.handleSetBorderLerpSize(Harness.roundTrip(net.minecraft.network.protocol.game.ClientboundSetBorderLerpSizePacket.STREAM_CODEC,
                    new net.minecraft.network.protocol.game.ClientboundSetBorderLerpSizePacket(wb)));
        } else if (e instanceof Spawn sp) {
            spawn(sp);
        } else if (e instanceof Move m) {
            move(m);
        } else if (e instanceof Ride r) {
            // Boarding shows (and narrates) the "press sneak to dismount" message: a narrator that
            // narrates nothing (narrator option off).
            net.minecraft.client.Minecraft mc = net.minecraft.client.Minecraft.getInstance();
            if (mc.getNarrator() == null) {
                net.minecraft.client.GameNarrator n = Reflect.allocate(net.minecraft.client.GameNarrator.class);
                Reflect.set(net.minecraft.client.GameNarrator.class, n, "minecraft", mc);
                Reflect.set(net.minecraft.client.Minecraft.class, mc, "narrator", n);
            }
            net.minecraft.network.RegistryFriendlyByteBuf b = Harness.buf();
            b.writeVarInt(r.vehicle());
            b.writeVarIntArray(r.passengers());
            Harness.listener.handleSetEntityPassengersPacket(net.minecraft.network.protocol.game.ClientboundSetPassengersPacket.STREAM_CODEC.decode(b));
        } else if (e instanceof VehicleMove m) {
            Harness.listener.handleMoveVehicle(Harness.roundTrip(net.minecraft.network.protocol.game.ClientboundMoveVehiclePacket.STREAM_CODEC,
                    Compat.moveVehiclePacket(new Vec3(m.x(), m.y(), m.z()), m.yaw(), m.pitch())));
        } else if (e instanceof EntityEvent v) {
            net.minecraft.world.entity.Entity target = Harness.client.level.getEntity(v.id());
            if (target == null) {
                throw new IllegalStateException("entity_event for missing entity " + v.id());
            }
            Harness.listener.handleEntityEvent(new net.minecraft.network.protocol.game.ClientboundEntityEventPacket(target, (byte) v.event()));
        } else if (e instanceof Remove r) {
            Harness.listener.handleRemoveEntities(Harness.roundTrip(ClientboundRemoveEntitiesPacket.STREAM_CODEC,
                    new ClientboundRemoveEntitiesPacket(r.id())));
        } else if (e instanceof Team t) {
            net.minecraft.network.RegistryFriendlyByteBuf b = Harness.buf();
            b.writeBytes(teamBody(t));
            Harness.listener.handleSetPlayerTeamPacket(net.minecraft.network.protocol.game.ClientboundSetPlayerTeamPacket.STREAM_CODEC.decode(b));
        } else {
            throw new IllegalArgumentException("event " + e);
        }
    }

    @SuppressWarnings("unchecked")
    private static void sharedFlags(Harness.Run run, int set, int clear) {
        EntityDataAccessor<Byte> flags = (EntityDataAccessor<Byte>) Reflect.get(Entity.class, null, "DATA_SHARED_FLAGS_ID");
        int cur = run.player.getEntityData().get(flags);
        byte next = (byte) ((cur & ~clear) | set);
        List<SynchedEntityData.DataValue<?>> values = List.of(SynchedEntityData.DataValue.create(flags, next));
        Harness.listener.handleSetEntityData(Harness.roundTrip(ClientboundSetEntityDataPacket.STREAM_CODEC,
                new ClientboundSetEntityDataPacket(Harness.PLAYER_ENTITY_ID, values)));
    }

    @SuppressWarnings("unchecked")
    private static void livingFlags(Harness.Run run, int set, int clear) {
        EntityDataAccessor<Byte> flags = (EntityDataAccessor<Byte>) Reflect.get(net.minecraft.world.entity.LivingEntity.class, null,
                "DATA_LIVING_ENTITY_FLAGS");
        int cur = run.player.getEntityData().get(flags);
        // The server's byte carries its own view of the item use (bits 1 and 2): a server that agrees
        // with the client (a cleared bit 1 would stop the client's use).
        int use = run.player.isUsingItem() ? 1 | (run.player.getUsedItemHand() == net.minecraft.world.InteractionHand.OFF_HAND ? 2 : 0) : 0;
        byte next = (byte) ((((cur & ~3) | use) & ~clear) | set);
        Harness.listener.handleSetEntityData(Harness.roundTrip(ClientboundSetEntityDataPacket.STREAM_CODEC,
                new ClientboundSetEntityDataPacket(Harness.PLAYER_ENTITY_ID, List.of(SynchedEntityData.DataValue.create(flags, next)))));
    }

    private static void equip(Harness.Run run, String slot, String item, int damage) {
        ItemStack stack = item == null ? ItemStack.EMPTY : new ItemStack(item(item));
        if (damage != 0) {
            stack.setDamageValue(damage);
        }
        EquipmentSlot s = EquipmentSlot.byName(slot);
        Harness.listener.handleSetEquipment(Harness.roundTrip(ClientboundSetEquipmentPacket.STREAM_CODEC,
                new ClientboundSetEquipmentPacket(Harness.PLAYER_ENTITY_ID, List.of(Pair.of(s, stack)))));
    }

    /**
     * What the server sends when a gliding player uses a rocket: the entity built by the server's own
     * constructor ({@code new FireworkRocketEntity(level, stack, player)}: at the player, attached to it,
     * owned by it) as an add-entity packet (owner id as its data) plus its non-default entity data.
     */
    private static void firework(Harness.Run run, int id) {
        ItemStack stack = new ItemStack(Items.FIREWORK_ROCKET);
        FireworkRocketEntity server = new FireworkRocketEntity(run.level, stack, run.player);
        Vec3 pos = server.position();
        ClientboundAddEntityPacket add = new ClientboundAddEntityPacket(id, new UUID(0x66697265L, id), pos.x, pos.y, pos.z,
                server.getXRot(), server.getYRot(), Reg.entity("firework_rocket"), Harness.PLAYER_ENTITY_ID, server.getDeltaMovement(), 0.0);
        Harness.listener.handleAddEntity(Harness.roundTrip(ClientboundAddEntityPacket.STREAM_CODEC, add));
        List<SynchedEntityData.DataValue<?>> values = server.getEntityData().getNonDefaultValues();
        if (values != null) {
            Harness.listener.handleSetEntityData(Harness.roundTrip(ClientboundSetEntityDataPacket.STREAM_CODEC,
                    new ClientboundSetEntityDataPacket(id, values)));
        }
    }

    static Item item(String name) {
        return BuiltInRegistries.ITEM.getOptional(Identifier.withDefaultNamespace(name))
                .orElseThrow(() -> new IllegalArgumentException("item " + name));
    }

    // ---- recording ---------------------------------------------------------------------------------

    /** The {@code ext} object of the header's setup (only for cases that use it). */
    static void header(Json j, Scenario sc) {
        Setup s = of(sc);
        if (s == null) {
            return;
        }
        j.key("ext").beginObject();
        if (s.chest != null) {
            j.field("chest", s.chest);
            if (s.chestDamage != 0) {
                j.field("chest_damage", s.chestDamage);
            }
        }
        if (s.hand != null) {
            j.field("hand", s.hand);
        }
        if (s.fallFlying) {
            j.field("fall_flying", true);
        }
        if (s.leftHanded) {
            j.field("left_handed", true);
        }
        if (s.riptide != 0) {
            j.field("riptide", s.riptide);
        }
        if (s.raining) {
            j.field("raining", true);
        }
        if (s.dimension != null) {
            j.field("dimension", s.dimension);
        }
        if (s.border) {
            j.field("border", true);
        }
        if (s.entities != null) {
            j.key("entities").beginArray();
            for (Spawn sp : s.entities) {
                spawnJson(j.beginObject(), sp).endObject();
            }
            j.endArray();
        }
        Pistons.header(j, sc);
        j.endObject();
    }

    static void event(Json j, Scenario.VersionEvent e) {
        if (HeldDig.event(j, e) || Pistons.event(j, e) || Mounts.event(j, e) || MountsFly.event(j, e)
                || MountsWander.event(j, e)) {
            return;
        }
        if (e instanceof SharedFlags f) {
            j.field("type", "shared_flags").field("set", f.set()).field("clear", f.clear());
        } else if (e instanceof LivingFlags f) {
            j.field("type", "living_flags").field("set", f.set()).field("clear", f.clear());
        } else if (e instanceof Equip q) {
            j.field("type", "equipment").field("slot", q.slot()).field("item", q.item());
            if (q.damage() != 0) {
                j.field("damage", q.damage());
            }
        } else if (e instanceof Firework f) {
            j.field("type", "firework").field("id", f.id());
        } else if (e instanceof Motion m) {
            j.field("type", "motion").key("motion").beginArray().f64(m.x()).f64(m.y()).f64(m.z()).endArray();
        } else if (e instanceof BorderCenter c) {
            j.field("type", "border_center").fieldF64("x", c.x()).fieldF64("z", c.z());
        } else if (e instanceof BorderSize z) {
            j.field("type", "border_size").fieldF64("size", z.size());
        } else if (e instanceof BorderLerp b) {
            j.field("type", "border_lerp").fieldF64("from", b.from()).fieldF64("to", b.to()).field("ticks", b.ticks());
        } else if (e instanceof Spawn sp) {
            spawnJson(j.field("type", "spawn"), sp);
        } else if (e instanceof Move m) {
            j.field("type", "entity_move").field("id", m.id());
            j.key("pos").beginArray().f64(m.x()).f64(m.y()).f64(m.z()).endArray();
            j.fieldF32("yaw", m.yaw()).field("on_ground", m.onGround());
        } else if (e instanceof Remove r) {
            j.field("type", "remove_entity").field("id", r.id());
        } else if (e instanceof Team t) {
            j.field("type", "team").field("name", t.name()).field("mode", t.mode());
            if (t.rule() != null) {
                j.field("rule", t.rule());
            }
            j.key("members").beginArray();
            for (String m : t.members()) {
                j.value(m);
            }
            j.endArray();
            j.field("body", java.util.HexFormat.of().formatHex(teamBody(t)));
        } else if (e instanceof EntityEvent v) {
            j.field("type", "entity_event").field("id", v.id()).field("event", v.event());
        } else if (e instanceof Ride r) {
            j.field("type", "ride").field("vehicle", r.vehicle()).key("passengers").beginArray();
            for (int id : r.passengers()) {
                j.value(id);
            }
            j.endArray();
        } else if (e instanceof VehicleMove m) {
            j.field("type", "vehicle_move").key("pos").beginArray().f64(m.x()).f64(m.y()).f64(m.z()).endArray();
            j.fieldF32("yaw", m.yaw()).fieldF32("pitch", m.pitch());
        } else {
            throw new IllegalArgumentException("event " + e);
        }
    }

    private static Json spawnJson(Json j, Spawn sp) {
        j.field("id", sp.id()).field("entity", sp.type());
        j.key("pos").beginArray().f64(sp.x()).f64(sp.y()).f64(sp.z()).endArray();
        return j.fieldF32("yaw", sp.yaw());
    }

    private static Spawn readSpawn(JsonObject o) {
        com.google.gson.JsonArray p = o.getAsJsonArray("pos");
        return new Spawn(o.get("id").getAsInt(), o.get("entity").getAsString(), ScenarioReader.f64(p.get(0)), ScenarioReader.f64(p.get(1)),
                ScenarioReader.f64(p.get(2)), ScenarioReader.f32(o.get("yaw")));
    }

    static void readSetup(JsonObject s, Scenario sc) {
        if (!s.has("ext")) {
            return;
        }
        JsonObject x = s.getAsJsonObject("ext");
        Setup st = setup(sc);
        if (x.has("chest")) {
            st.chest = x.get("chest").getAsString();
            st.chestDamage = x.has("chest_damage") ? x.get("chest_damage").getAsInt() : 0;
        }
        if (x.has("hand")) {
            st.hand = x.get("hand").getAsString();
        }
        st.fallFlying = x.has("fall_flying") && x.get("fall_flying").getAsBoolean();
        st.leftHanded = x.has("left_handed") && x.get("left_handed").getAsBoolean();
        st.riptide = x.has("riptide") ? x.get("riptide").getAsInt() : 0;
        st.raining = x.has("raining") && x.get("raining").getAsBoolean();
        st.border = x.has("border") && x.get("border").getAsBoolean();
        if (x.has("dimension")) {
            st.dimension = x.get("dimension").getAsString();
        }
        if (x.has("entities")) {
            st.entities = new ArrayList<>();
            for (com.google.gson.JsonElement e : x.getAsJsonArray("entities")) {
                st.entities.add(readSpawn(e.getAsJsonObject()));
            }
        }
        Pistons.readHeader(x, st);
    }

    /** An event this class knows, or null. */
    static Scenario.VersionEvent readEvent(JsonObject ev) {
        Scenario.VersionEvent piston = Pistons.read(ev);
        if (piston != null) {
            return piston;
        }
        Scenario.VersionEvent mount = Mounts.read(ev);
        if (mount != null) {
            return mount;
        }
        Scenario.VersionEvent fly = MountsFly.read(ev);
        if (fly != null) {
            return fly;
        }
        if ("entity_packet".equals(ev.get("type").getAsString())) {
            return MountsWander.read(ev);
        }
        return switch (ev.get("type").getAsString()) {
            case "shared_flags" -> new SharedFlags(ev.get("set").getAsInt(), ev.get("clear").getAsInt());
            case "living_flags" -> new LivingFlags(ev.get("set").getAsInt(), ev.get("clear").getAsInt());
            case "equipment" -> new Equip(ev.get("slot").getAsString(), ev.get("item").isJsonNull() ? null : ev.get("item").getAsString(),
                    ev.has("damage") ? ev.get("damage").getAsInt() : 0);
            case "firework" -> new Firework(ev.get("id").getAsInt());
            case "remove_entity" -> new Remove(ev.get("id").getAsInt());
            case "team" -> {
                List<String> members = new ArrayList<>();
                for (com.google.gson.JsonElement m : ev.getAsJsonArray("members")) {
                    members.add(m.getAsString());
                }
                yield new Team(ev.get("name").getAsString(), ev.get("mode").getAsInt(),
                        ev.has("rule") ? ev.get("rule").getAsString() : null, List.copyOf(members));
            }
            case "entity_event" -> new EntityEvent(ev.get("id").getAsInt(), ev.get("event").getAsInt());
            case "spawn" -> readSpawn(ev);
            case "border_center" -> new BorderCenter(ScenarioReader.f64(ev.get("x")), ScenarioReader.f64(ev.get("z")));
            case "border_size" -> new BorderSize(ScenarioReader.f64(ev.get("size")));
            case "motion" -> {
                com.google.gson.JsonArray m = ev.getAsJsonArray("motion");
                yield new Motion(ScenarioReader.f64(m.get(0)), ScenarioReader.f64(m.get(1)), ScenarioReader.f64(m.get(2)));
            }
            case "border_lerp" -> new BorderLerp(ScenarioReader.f64(ev.get("from")), ScenarioReader.f64(ev.get("to")), ev.get("ticks").getAsLong());
            case "entity_move" -> {
                com.google.gson.JsonArray p = ev.getAsJsonArray("pos");
                yield new Move(ev.get("id").getAsInt(), ScenarioReader.f64(p.get(0)), ScenarioReader.f64(p.get(1)), ScenarioReader.f64(p.get(2)),
                        ScenarioReader.f32(ev.get("yaw")), ev.get("on_ground").getAsBoolean());
            }
            case "ride" -> {
                com.google.gson.JsonArray p = ev.getAsJsonArray("passengers");
                int[] ids = new int[p.size()];
                for (int k = 0; k < ids.length; k++) {
                    ids[k] = p.get(k).getAsInt();
                }
                yield new Ride(ev.get("vehicle").getAsInt(), ids);
            }
            case "vehicle_move" -> {
                com.google.gson.JsonArray p = ev.getAsJsonArray("pos");
                yield new VehicleMove(ScenarioReader.f64(p.get(0)), ScenarioReader.f64(p.get(1)), ScenarioReader.f64(p.get(2)),
                        ScenarioReader.f32(ev.get("yaw")), ScenarioReader.f32(ev.get("pitch")));
            }
            default -> null;
        };
    }

    static List<Scenario> copyList(List<Scenario> l) {
        return new ArrayList<>(l);
    }
}
