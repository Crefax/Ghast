package ghast.oracle.modern;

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
import net.minecraft.network.protocol.game.ClientboundProjectilePowerPacket;
import net.minecraft.network.protocol.game.ClientboundRemoveEntitiesPacket;
import net.minecraft.network.protocol.game.ClientboundSetEntityDataPacket;
import net.minecraft.network.protocol.game.ClientboundSetEntityMotionPacket;
import net.minecraft.network.protocol.game.ClientboundTeleportEntityPacket;
import net.minecraft.network.syncher.EntityDataAccessor;
import net.minecraft.network.syncher.SynchedEntityData;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.EntityType;
import net.minecraft.world.entity.PositionMoveRotation;
import net.minecraft.world.entity.Relative;
import net.minecraft.world.entity.item.ItemEntity;
import net.minecraft.world.entity.item.PrimedTnt;
import net.minecraft.world.entity.projectile.arrow.AbstractArrow;
import net.minecraft.world.entity.projectile.hurtingprojectile.AbstractHurtingProjectile;
import net.minecraft.world.entity.projectile.hurtingprojectile.WitherSkull;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.phys.Vec3;

import java.util.ArrayList;
import java.util.List;
import java.util.Set;
import java.util.UUID;
import java.util.function.Consumer;

/**
 * The client-side physics of non-living entities through the real client: projectiles, item entities,
 * experience orbs, primed TNT and falling blocks are spawned with {@code add_entity} and then moved,
 * synced, teleported, given motion, entity data ({@code IN_GROUND}, fuses, dangerous skulls) and
 * projectile power by random packets, all handled by the real {@code ClientPacketListener}; between
 * batches the client level ticks them ({@code ClientLevel.tickEntities}: each entity's interpolation
 * step and its own client tick) over a stone floor with walls, a water pool and slippery or slow
 * patches. Each tick line lists the packets (name + body hex) and every entity as the client holds it
 * after the packets, before the tick: position, motion, rotation, ground flag (doubles and floats as
 * raw hex bits). The player is a spectator high above (no orb follows it, nothing hits it). Schema:
 * oracle/README.md, "nonliving_tracking.jsonl.gz".
 */
final class NonLivingTrackDump {
    static final int CASES = 12;
    static final int TICKS = 48;
    private static final int ID_BASE = 100;
    private static final int ID_COUNT = 14;
    private static final int MAX_ENTITIES = 9;

    private NonLivingTrackDump() {}

    /*
     * Entity hits are not part of this dump (a projectile hits pickable entities: primed TNT, falling blocks,
     * fireballs and wind charges), so a case holds either projectiles that nothing can hit, or the pickable
     * kinds without projectiles, or one fireball / wind charge at a time among items and orbs.
     */
    private static final String[] PROJECTILES = {
        "item", "experience_orb", "arrow", "spectral_arrow", "trident", "snowball", "egg", "ender_pearl", "splash_potion",
        "experience_bottle", "small_fireball", "dragon_fireball", "wither_skull", "fishing_bobber",
    };
    private static final String[] DROPS = {"item", "item", "experience_orb", "tnt", "falling_block"};
    private static final String[] FIREBALL = {"item", "experience_orb", "fireball"};
    private static final String[] WIND = {"item", "experience_orb", "wind_charge"};

    private static String[] pool(int index) {
        return switch (index % 6) {
            case 0, 1, 3 -> PROJECTILES;
            case 2, 4 -> DROPS;
            default -> index % 12 == 5 ? FIREBALL : WIND;
        };
    }

    private static EntityDataAccessor<ItemStack> ITEM_STACK;
    private static EntityDataAccessor<Boolean> ARROW_IN_GROUND;
    private static EntityDataAccessor<Integer> TNT_FUSE;
    private static EntityDataAccessor<Boolean> SKULL_DANGEROUS;

    @SuppressWarnings("unchecked")
    private static void init() {
        Harness.init();
        if (ITEM_STACK != null) {
            return;
        }
        ITEM_STACK = (EntityDataAccessor<ItemStack>) Reflect.get(ItemEntity.class, null, "DATA_ITEM");
        ARROW_IN_GROUND = (EntityDataAccessor<Boolean>) Reflect.get(AbstractArrow.class, null, "IN_GROUND");
        TNT_FUSE = (EntityDataAccessor<Integer>) Reflect.get(PrimedTnt.class, null, "DATA_FUSE_ID");
        SKULL_DANGEROUS = (EntityDataAccessor<Boolean>) Reflect.get(WitherSkull.class, null, "DATA_DANGEROUS");
    }

    static void lines(long seed, int cases, int ticks, Consumer<String> sink) {
        init();
        for (int c = 0; c < cases; c++) {
            one(seed, c, ticks, sink);
        }
    }

    private static final class Case {
        final Rng rng;
        final Harness.Run run;
        final List<String[]> packets = new ArrayList<>();
        final String[] pool;

        Case(Rng rng, Harness.Run run, String[] pool) {
            this.rng = rng;
            this.run = run;
            this.pool = pool;
        }
    }

    private static void one(long seed, int index, int ticks, Consumer<String> sink) {
        Rng rng = new Rng(seed * 0x9E3779B97F4A7C15L + index * 104729L + 31);
        Scenario sc = new Scenario("nonliving_tracking_" + index);
        sc.outside = Scenario.Outside.AIR;
        sc.gameMode = Scenario.GameMode.SPECTATOR;
        sc.flying = true;
        sc.spawn(0.5, 300, 0.5, 0, 0);
        for (int t = 0; t < ticks; t++) {
            sc.ticks.add(new Scenario.Tick(0, 0, 0, List.of()));
        }
        world(sc, rng);
        Harness.Run run = new Harness.Run(sc);
        Case c = new Case(rng, run, pool(index));
        String h = Recorder.header(sc, run, Main.VERSION);
        Json extra = new Json().beginObject().field("case", index).field("seed", seed)
                .field("player_id", Harness.PLAYER_ENTITY_ID).endObject();
        sink.accept(h.substring(0, h.length() - 1) + ",\"tracking\":" + extra + "}");
        try {
            for (int t = 0; t < ticks; t++) {
                c.packets.clear();
                int actions = t == 0 ? 4 : c.rng.chance(0.55) ? 0 : c.rng.range(1, 3);
                for (int a = 0; a < actions; a++) {
                    action(c);
                }
                sink.accept(record(c, t));
                run.step(sc.ticks.get(t));
            }
        } finally {
            Harness.releaseKeys();
        }
    }

    /** A stone floor at y 63 over the loaded area, with walls, a water pool and slippery / slow patches. */
    private static void world(Scenario sc, Rng r) {
        int stone = States.id("stone");
        // Harness.Run loads a square of 2 + ticks / 12 chunks around the spawn's chunk (0, 0).
        int k = 2 + sc.ticks.size() / 12;
        sc.fill(-16 * k, 63, -16 * k, 16 * k + 15, 63, 16 * k + 15, stone, 0);
        for (int i = r.range(0, 2); i > 0; i--) {
            int x = r.range(-10, 8), z = r.range(-10, 8);
            sc.fill(x, 60, z, x + 4, 60, z + 4, stone, 0);
            sc.fill(x, 61, z, x + 4, 63, z + 4, States.id("water"), 0);
        }
        String[] patches = {"ice", "packed_ice", "slime_block", "soul_sand", "honey_block", "blue_ice"};
        for (int i = r.range(1, 3); i > 0; i--) {
            int x = r.range(-14, 10), z = r.range(-14, 10);
            sc.fill(x, 63, z, x + r.range(2, 6), 63, z + r.range(2, 6), States.id(r.pick(patches)), 0);
        }
        String[] walls = {"stone", "glass", "oak_planks", "oak_fence", "smooth_stone_slab[type=bottom]", "cobweb"};
        for (int i = r.range(2, 5); i > 0; i--) {
            int x = r.range(-14, 14), z = r.range(-14, 14), h = r.range(1, 4), len = r.range(2, 10);
            int st = States.id(r.pick(walls));
            if (r.chance(0.5)) {
                sc.fill(x, 64, z, x + len, 63 + h, z, st, 0);
            } else {
                sc.fill(x, 64, z, x, 63 + h, z + len, st, 0);
            }
        }
    }

    // ---------------------------------------------------------------------------------------------
    // packets

    private static <P extends Packet<? super ClientGamePacketListener>> void send(Case c, String name,
            StreamCodec<? super RegistryFriendlyByteBuf, P> codec, Consumer<RegistryFriendlyByteBuf> body) {
        RegistryFriendlyByteBuf b = Harness.buf();
        body.accept(b);
        byte[] bytes = new byte[b.readableBytes()];
        b.getBytes(b.readerIndex(), bytes);
        P p = codec.decode(b);
        if (b.readableBytes() != 0) {
            throw new IllegalStateException("unread bytes in " + name);
        }
        c.packets.add(new String[] {name, ByteBufUtil.hexDump(bytes)});
        p.handle(Harness.listener);
    }

    private static <P extends Packet<? super ClientGamePacketListener>> void sendPacket(Case c, String name,
            StreamCodec<? super RegistryFriendlyByteBuf, P> codec, P packet) {
        send(c, name, codec, b -> codec.encode(b, packet));
    }

    private static List<Entity> entities(Case c) {
        List<Entity> out = new ArrayList<>();
        for (Entity e : c.run.level.entitiesForRendering()) {
            if (e.getId() != Harness.PLAYER_ENTITY_ID) {
                out.add(e);
            }
        }
        out.sort((a, b) -> Integer.compare(a.getId(), b.getId()));
        return out;
    }

    private static Entity anyEntity(Case c) {
        List<Entity> es = entities(c);
        return es.isEmpty() ? null : es.get(c.rng.nextInt(es.size()));
    }

    private static void action(Case c) {
        Rng r = c.rng;
        int n = entities(c).size();
        double w = r.nextDouble() * 100;
        Entity e = anyEntity(c);
        if (e == null || (n < MAX_ENTITIES && w < (n < 4 ? 45 : 18))) {
            spawn(c);
        } else if (w < 40) {
            move(c, e);
        } else if (w < 52) {
            sync(c, e);
        } else if (w < 60) {
            teleport(c, e);
        } else if (w < 74) {
            velocity(c, e);
        } else if (w < 86) {
            data(c, e);
        } else if (w < 92) {
            power(c, e);
        } else {
            int id = e.getId();
            send(c, "remove_entities", ClientboundRemoveEntitiesPacket.STREAM_CODEC, b -> {
                b.writeVarInt(1);
                b.writeVarInt(id);
            });
        }
    }

    private static double near(Rng r, double around, double spread) {
        return around + (r.nextDouble() * 2 - 1) * spread;
    }

    /** A motion a server could send for the kind (speeds of a throw, a shot, a drop). */
    private static Vec3 motion(Rng r, String kind) {
        double s = switch (kind) {
            case "item", "experience_orb" -> 0.2;
            case "tnt", "falling_block" -> 0.1;
            case "arrow", "spectral_arrow", "trident" -> 2.5;
            case "small_fireball", "fireball", "dragon_fireball", "wither_skull", "wind_charge" -> 0.8;
            case "fishing_bobber" -> 0.6;
            default -> 1.4;
        };
        if (r.chance(0.15)) {
            return Vec3.ZERO;
        }
        double up = kind.equals("tnt") ? 0.2 : kind.equals("falling_block") ? 0 : near(r, 0.1, s * 0.5);
        return new Vec3(near(r, 0, s), up, near(r, 0, s));
    }

    private static void spawn(Case c) {
        Rng r = c.rng;
        int id = ID_BASE + r.nextInt(ID_COUNT);
        String kind = r.pick(c.pool);
        if (kind.equals("fireball") || kind.equals("wind_charge")) {
            for (Entity e : entities(c)) {
                if (BuiltInRegistries.ENTITY_TYPE.getKey(e.getType()).getPath().equals(kind)) {
                    kind = "item"; // one at a time: two could hit each other
                }
            }
        }
        EntityType<?> type = Reg.entity(kind);
        UUID uuid = new UUID(r.nextLong(), r.nextLong());
        double x = near(r, 0.5, 11), y = 64 + r.nextDouble() * 7, z = near(r, 0.5, 11);
        Vec3 movement = motion(r, kind);
        byte xRot = (byte) r.nextInt(256), yRot = (byte) r.nextInt(256);
        int data = switch (kind) {
            case "falling_block" -> Block.getId(r.pick(new net.minecraft.world.level.block.Block[] {
                    net.minecraft.world.level.block.Blocks.SAND, net.minecraft.world.level.block.Blocks.GRAVEL,
                    net.minecraft.world.level.block.Blocks.ANVIL}).defaultBlockState());
            case "fishing_bobber" -> Harness.PLAYER_ENTITY_ID;
            default -> 0;
        };
        send(c, "add_entity", ClientboundAddEntityPacket.STREAM_CODEC, b -> {
            b.writeVarInt(id);
            b.writeUUID(uuid);
            b.writeVarInt(BuiltInRegistries.ENTITY_TYPE.getId(type));
            b.writeDouble(x);
            b.writeDouble(y);
            b.writeDouble(z);
            Vec3.LP_STREAM_CODEC.encode(b, movement);
            b.writeByte(xRot);
            b.writeByte(yRot);
            b.writeByte(yRot);
            b.writeVarInt(data);
        });
        Entity e = c.run.level.getEntity(id);
        if (e != null) {
            // A client entity's random is unseeded (a bobber's bobbing differs between two clients): the dump
            // seeds it with the entity id, as the Rust client does.
            Reflect.set(Entity.class, e, "random", net.minecraft.util.RandomSource.create(id));
        }
        if (e instanceof ItemEntity item) {
            ItemStack s = new ItemStack(r.pick(new net.minecraft.world.item.Item[] {
                    net.minecraft.world.item.Items.STONE, net.minecraft.world.item.Items.WHEAT,
                    net.minecraft.world.item.Items.NETHERITE_INGOT}), r.range(1, 64));
            sendPacket(c, "set_entity_data", ClientboundSetEntityDataPacket.STREAM_CODEC,
                    new ClientboundSetEntityDataPacket(item.getId(), List.of(SynchedEntityData.DataValue.create(ITEM_STACK, s))));
        } else if (e instanceof PrimedTnt tnt && r.chance(0.7)) {
            sendPacket(c, "set_entity_data", ClientboundSetEntityDataPacket.STREAM_CODEC,
                    new ClientboundSetEntityDataPacket(tnt.getId(), List.of(SynchedEntityData.DataValue.create(TNT_FUSE, r.range(5, 80)))));
        } else if (e instanceof AbstractHurtingProjectile hp && r.chance(0.6)) {
            double p = r.chance(0.5) ? 0.1 : r.nextDouble() * 0.3;
            sendPacket(c, "projectile_power", ClientboundProjectilePowerPacket.STREAM_CODEC,
                    new ClientboundProjectilePowerPacket(hp.getId(), p));
        }
    }

    private static short delta(Rng r) {
        return switch (r.nextInt(5)) {
            case 0 -> 0;
            default -> (short) r.range(-2500, 2500);
        };
    }

    private static void move(Case c, Entity e) {
        Rng r = c.rng;
        int id = e.getId();
        boolean ground = r.chance(0.3);
        byte yRot = (byte) r.nextInt(256), xRot = (byte) r.nextInt(256);
        short xa = delta(r), ya = delta(r), za = delta(r);
        switch (r.nextInt(4)) {
            case 0 -> send(c, "move_entity_pos", ClientboundMoveEntityPacket.Pos.STREAM_CODEC,
                    b -> Compat.writeMoveEntity(b, id, true, xa, ya, za, false, yRot, xRot, ground));
            case 1 -> send(c, "move_entity_rot", ClientboundMoveEntityPacket.Rot.STREAM_CODEC,
                    b -> Compat.writeMoveEntity(b, id, false, xa, ya, za, true, yRot, xRot, ground));
            default -> send(c, "move_entity_pos_rot", ClientboundMoveEntityPacket.PosRot.STREAM_CODEC,
                    b -> Compat.writeMoveEntity(b, id, true, xa, ya, za, true, yRot, xRot, ground));
        }
    }

    private static Vec3 target(Case c, Entity e) {
        Rng r = c.rng;
        Vec3 at = e.getPositionCodec().getBase();
        double s = r.chance(0.8) ? 0.4 : 3;
        return new Vec3(near(r, at.x, s), near(r, at.y, s), near(r, at.z, s));
    }

    private static float angle(Rng r) {
        return (float) near(r, 0, 180);
    }

    private static void sync(Case c, Entity e) {
        Rng r = c.rng;
        sendPacket(c, "entity_position_sync", ClientboundEntityPositionSyncPacket.STREAM_CODEC,
                Compat.positionSyncPacket(e.getId(), target(c, e), Vec3.ZERO, angle(r), angle(r), r.chance(0.3)));
    }

    private static void teleport(Case c, Entity e) {
        Rng r = c.rng;
        // Absolute position and rotation; sometimes a motion, sometimes a relative motion.
        int flags = r.chance(0.5) ? 0 : r.chance(0.5) ? 0x20 | 0x40 | 0x80 : 0x100;
        Set<Relative> rel = Relative.unpack(flags);
        Vec3 dm = r.chance(0.4) ? Vec3.ZERO : motion(r, BuiltInRegistries.ENTITY_TYPE.getKey(e.getType()).getPath());
        PositionMoveRotation v = new PositionMoveRotation(target(c, e), dm, angle(r), angle(r));
        sendPacket(c, "teleport_entity", ClientboundTeleportEntityPacket.STREAM_CODEC,
                new ClientboundTeleportEntityPacket(e.getId(), v, rel, r.chance(0.3)));
    }

    private static void velocity(Case c, Entity e) {
        Rng r = c.rng;
        Vec3 v = r.chance(0.15) ? Vec3.ZERO : motion(r, BuiltInRegistries.ENTITY_TYPE.getKey(e.getType()).getPath());
        sendPacket(c, "set_entity_motion", ClientboundSetEntityMotionPacket.STREAM_CODEC, new ClientboundSetEntityMotionPacket(e.getId(), v));
    }

    private static void data(Case c, Entity e) {
        Rng r = c.rng;
        SynchedEntityData.DataValue<?> v;
        if (e instanceof AbstractArrow) {
            v = SynchedEntityData.DataValue.create(ARROW_IN_GROUND, r.chance(0.5));
        } else if (e instanceof PrimedTnt) {
            v = SynchedEntityData.DataValue.create(TNT_FUSE, r.range(1, 40));
        } else if (e instanceof WitherSkull) {
            v = SynchedEntityData.DataValue.create(SKULL_DANGEROUS, r.chance(0.5));
        } else {
            return;
        }
        sendPacket(c, "set_entity_data", ClientboundSetEntityDataPacket.STREAM_CODEC,
                new ClientboundSetEntityDataPacket(e.getId(), List.of(v)));
    }

    private static void power(Case c, Entity e) {
        if (!(e instanceof AbstractHurtingProjectile)) {
            return;
        }
        double p = c.rng.nextDouble() * 0.3;
        sendPacket(c, "projectile_power", ClientboundProjectilePowerPacket.STREAM_CODEC, new ClientboundProjectilePowerPacket(e.getId(), p));
    }

    // ---------------------------------------------------------------------------------------------
    // record

    private static String hex64(double d) {
        return String.format("%016x", Double.doubleToRawLongBits(d));
    }

    private static String hex32(float f) {
        return String.format("%08x", Float.floatToRawIntBits(f));
    }

    private static String record(Case c, int tick) {
        Json j = new Json().beginObject().field("type", "tick").field("tick", tick);
        j.key("packets").beginArray();
        for (String[] p : c.packets) {
            j.beginArray().value(p[0]).value(p[1]).endArray();
        }
        j.endArray();
        j.key("entities").beginArray();
        for (Entity e : entities(c)) {
            j.beginObject().field("id", e.getId()).field("type", BuiltInRegistries.ENTITY_TYPE.getKey(e.getType()).getPath());
            Vec3 p = e.position();
            j.key("pos").beginArray().value(hex64(p.x)).value(hex64(p.y)).value(hex64(p.z)).endArray();
            Vec3 v = e.getDeltaMovement();
            j.key("vel").beginArray().value(hex64(v.x)).value(hex64(v.y)).value(hex64(v.z)).endArray();
            j.key("rot").beginArray().value(hex32(e.getYRot())).value(hex32(e.getXRot())).endArray();
            j.field("ground", e.onGround());
            j.endObject();
        }
        j.endArray();
        return j.endObject().toString();
    }
}
