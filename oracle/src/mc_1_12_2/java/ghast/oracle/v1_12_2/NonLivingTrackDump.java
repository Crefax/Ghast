package ghast.oracle.v1_12_2;

import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import net.minecraft.client.MinecraftClient;
import net.minecraft.entity.Entity;
import net.minecraft.entity.ItemEntity;
import net.minecraft.entity.TntEntity;
import net.minecraft.entity.data.DataTracker;
import net.minecraft.entity.data.TrackedData;
import net.minecraft.entity.projectile.ArrowEntity;
import net.minecraft.entity.projectile.WitherSkullEntity;
import net.minecraft.item.ItemStack;
import net.minecraft.item.Items;
import net.minecraft.network.Packet;
import net.minecraft.network.listener.ClientPlayPacketListener;
import net.minecraft.network.packet.s2c.play.EntitiesDestroyS2CPacket;
import net.minecraft.network.packet.s2c.play.EntityPositionS2CPacket;
import net.minecraft.network.packet.s2c.play.EntityS2CPacket;
import net.minecraft.network.packet.s2c.play.EntitySpawnS2CPacket;
import net.minecraft.network.packet.s2c.play.EntityTrackerUpdateS2CPacket;
import net.minecraft.network.packet.s2c.play.EntityVelocityUpdateS2CPacket;
import net.minecraft.network.packet.s2c.play.ExperienceOrbSpawnS2CPacket;
import net.minecraft.util.PacketByteBuf;

import java.io.IOException;
import java.util.ArrayList;
import java.util.List;
import java.util.Random;
import java.util.UUID;
import java.util.function.Consumer;
import java.util.function.Supplier;

/**
 * 1.12.2 client-side physics of non-living entities through the real client: projectiles, item entities,
 * experience orbs, primed TNT and falling blocks are spawned with {@code spawn_entity} /
 * {@code spawn_entity_experience_orb} (object data as a server sends it, sometimes 0; each spawn followed by
 * the entity data and the velocity packet a server sends after it) and then moved, looked, teleported (some
 * within 1/32 of the client's position), given motion and entity data (no gravity, fuses, charged skulls,
 * arrow colours) and destroyed by random packets, all handled by the real {@code ClientPlayNetworkHandler};
 * between batches the client world ticks ({@code World.tickEntities}) over a stone floor with walls, a water
 * pool and slippery or slow patches. Each tick line lists the packets (name + body hex) and every entity the
 * client world ticks as it holds it after the packets, before the tick: position, motion, rotation, ground
 * flag (raw hex bits). The player (entity id 1) is a spectator high above. A client entity's random is
 * unseeded: the dump reseeds it with the entity id after the spawn, as the Rust client seeds its copy.
 * Schema: oracle/README.md, "nonliving_tracking.jsonl.gz".
 */
final class NonLivingTrackDump {
    static final int CASES = 12;
    static final int TICKS = 48;
    private static final int ID_BASE = 100;
    private static final int ID_COUNT = 14;
    private static final int MAX_ENTITIES = 9;
    private static final int PLAYER_ID = 1;

    private NonLivingTrackDump() {}

    /*
     * Entity hits are not part of this dump (a projectile hits entities that can be collided with: primed TNT,
     * falling blocks and fireballs; a fishing bobber also hits items), so a case holds either projectiles that
     * nothing can hit, or the collidable kinds without projectiles, or one hurting projectile among items and
     * orbs.
     */
    private static final String[] PROJECTILES = {
        "experience_orb", "arrow", "spectral_arrow", "snowball", "egg", "ender_pearl", "potion",
        "experience_bottle", "fishing_bobber",
    };
    private static final String[] DROPS = {"item", "item", "experience_orb", "tnt", "falling_block"};
    private static final String[] HURTING = {"small_fireball", "fireball", "dragon_fireball", "wither_skull"};

    private static String[] pool(int index, Rng r) {
        return switch (index % 6) {
            case 0, 1, 3 -> PROJECTILES;
            case 2, 4 -> DROPS;
            default -> new String[] {"item", "experience_orb", r.pick(HURTING)};
        };
    }

    /** The 1.12 object type of a kind. */
    private static int objectType(String kind) {
        return switch (kind) {
            case "item" -> 2;
            case "tnt" -> 50;
            case "falling_block" -> 70;
            case "arrow" -> 60;
            case "spectral_arrow" -> 91;
            case "snowball" -> 61;
            case "egg" -> 62;
            case "ender_pearl" -> 65;
            case "potion" -> 73;
            case "experience_bottle" -> 75;
            case "fireball" -> 63;
            case "small_fireball" -> 64;
            case "wither_skull" -> 66;
            case "dragon_fireball" -> 93;
            case "fishing_bobber" -> 90;
            default -> throw new IllegalArgumentException(kind);
        };
    }

    private static TrackedData<Boolean> NO_GRAVITY;
    private static TrackedData<ItemStack> ITEM_STACK;
    private static TrackedData<Integer> TNT_FUSE;
    private static TrackedData<Boolean> SKULL_DANGEROUS;
    private static TrackedData<Integer> ARROW_COLOR;

    @SuppressWarnings("unchecked")
    private static void init() {
        Harness.init();
        if (ITEM_STACK != null) {
            return;
        }
        NO_GRAVITY = (TrackedData<Boolean>) Reflect.get(Entity.class, null, "NO_GRAVITY");
        ITEM_STACK = (TrackedData<ItemStack>) Reflect.get(ItemEntity.class, null, "STACK");
        TNT_FUSE = (TrackedData<Integer>) Reflect.get(TntEntity.class, null, "FUSE");
        SKULL_DANGEROUS = (TrackedData<Boolean>) Reflect.get(WitherSkullEntity.class, null, "CHARGED");
        ARROW_COLOR = (TrackedData<Integer>) Reflect.get(ArrowEntity.class, null, "COLOR");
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
        run.player.setEntityId(PLAYER_ID);
        Case c = new Case(rng, run, pool(index, rng));
        String h = Recorder.header(sc, run, Main.VERSION);
        Json extra = new Json().beginObject().field("case", index).field("seed", seed)
                .field("player_id", PLAYER_ID).endObject();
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

    /** A stone floor at y 63 around the spawn, with walls, a water pool and slippery / slow patches. */
    private static void world(Scenario sc, Rng r) {
        int k = 2 + sc.ticks.size() / 12;
        sc.fill(-16 * k, 63, -16 * k, 16 * k + 15, 63, 16 * k + 15, Blocks.STONE, 0);
        for (int i = r.range(0, 2); i > 0; i--) {
            int x = r.range(-10, 8), z = r.range(-10, 8);
            sc.fill(x, 60, z, x + 4, 60, z + 4, Blocks.STONE, 0);
            sc.fill(x, 61, z, x + 4, 63, z + 4, Blocks.WATER, 0);
        }
        int[] patches = {Blocks.ICE, Blocks.PACKED_ICE, Blocks.SLIME, Blocks.SOUL_SAND};
        for (int i = r.range(1, 3); i > 0; i--) {
            int x = r.range(-14, 10), z = r.range(-14, 10);
            sc.fill(x, 63, z, x + r.range(2, 6), 63, z + r.range(2, 6), r.pick(patches), 0);
        }
        int[] walls = {Blocks.STONE, Blocks.GLASS, Blocks.PLANKS, Blocks.FENCE, Blocks.STONE_SLAB, Blocks.WEB};
        for (int i = r.range(2, 5); i > 0; i--) {
            int x = r.range(-14, 14), z = r.range(-14, 14), h = r.range(1, 4), len = r.range(2, 10);
            int id = r.pick(walls);
            if (r.chance(0.5)) {
                sc.fill(x, 64, z, x + len, 63 + h, z, id, 0);
            } else {
                sc.fill(x, 64, z, x, 63 + h, z + len, id, 0);
            }
        }
    }

    // ---------------------------------------------------------------------------------------------
    // packets

    /** Writes a packet body, reads it into a fresh packet and lets the real handler apply it. */
    @SuppressWarnings("unchecked")
    private static void send(Case c, String name, Supplier<Packet<?>> make, Consumer<PacketByteBuf> body) {
        PacketByteBuf b = new PacketByteBuf(io.netty.buffer.Unpooled.buffer());
        body.accept(b);
        byte[] bytes = new byte[b.readableBytes()];
        b.getBytes(b.readerIndex(), bytes);
        Packet<?> p = make.get();
        Object thread = Reflect.get(MinecraftClient.class, MinecraftClient.getInstance(), "currentThread");
        Reflect.set(MinecraftClient.class, MinecraftClient.getInstance(), "currentThread", Thread.currentThread());
        try {
            p.read(b);
            if (b.readableBytes() != 0) {
                throw new IllegalStateException("unread bytes in " + name);
            }
            c.packets.add(new String[] {name, hex(bytes)});
            ((Packet<ClientPlayPacketListener>) p).apply(c.run.net);
        } catch (IOException ex) {
            throw new IllegalStateException(ex);
        } finally {
            Reflect.set(MinecraftClient.class, MinecraftClient.getInstance(), "currentThread", thread);
        }
    }

    private static String hex(byte[] a) {
        StringBuilder sb = new StringBuilder(a.length * 2);
        for (byte x : a) {
            sb.append(Character.forDigit((x >> 4) & 15, 16)).append(Character.forDigit(x & 15, 16));
        }
        return sb.toString();
    }

    /**
     * The entities the client world ticks (not the player, not one a destroy packet removed: it leaves the
     * list at the next tick), by id.
     */
    private static List<Entity> entities(Case c) {
        List<Entity> out = new ArrayList<>();
        for (Entity e : c.run.world.loadedEntities) {
            if (e != c.run.player && !e.removed) {
                out.add(e);
            }
        }
        out.sort((a, b) -> Integer.compare(a.getEntityId(), b.getEntityId()));
        return out;
    }

    private static Entity anyEntity(Case c) {
        List<Entity> es = entities(c);
        return es.isEmpty() ? null : es.get(c.rng.nextInt(es.size()));
    }

    private static final java.util.Map<Integer, String> KINDS = new java.util.HashMap<>();

    private static String kind(Entity e) {
        return KINDS.get(e.getEntityId());
    }

    private static void action(Case c) {
        Rng r = c.rng;
        int n = entities(c).size();
        double w = r.nextDouble() * 100;
        Entity e = anyEntity(c);
        if (e == null || (n < MAX_ENTITIES && w < (n < 4 ? 45 : 18))) {
            spawn(c);
        } else if (w < 46) {
            move(c, e);
        } else if (w < 58) {
            teleport(c, e);
        } else if (w < 74) {
            velocity(c, e.getEntityId(), motion(r, kind(e)));
        } else if (w < 92) {
            data(c, e);
        } else {
            int id = e.getEntityId();
            send(c, "entity_destroy", EntitiesDestroyS2CPacket::new, b -> {
                b.writeVarInt(1);
                b.writeVarInt(id);
            });
        }
    }

    private static double near(Rng r, double around, double spread) {
        return around + (r.nextDouble() * 2 - 1) * spread;
    }

    private static boolean hurting(String kind) {
        return List.of(HURTING).contains(kind);
    }

    /** A motion a server could send for the kind (speeds of a throw, a shot, a drop). */
    private static double[] motion(Rng r, String kind) {
        double s = switch (kind) {
            case "item", "experience_orb" -> 0.2;
            case "tnt", "falling_block" -> 0.1;
            case "arrow", "spectral_arrow" -> 2.5;
            case "small_fireball", "fireball", "dragon_fireball", "wither_skull" -> 0.8;
            case "fishing_bobber" -> 0.6;
            default -> 1.4;
        };
        // A hurting projectile always moves (its client constructor divides by the motion's length).
        if (!hurting(kind) && r.chance(0.15)) {
            return new double[3];
        }
        double up = kind.equals("tnt") ? 0.2 : kind.equals("falling_block") ? 0 : near(r, 0.1, s * 0.5);
        return new double[] {near(r, 0, s), up, near(r, 0, s)};
    }

    /** The packet's motion unit: {@code (int) (clamp(v, -3.9, 3.9) * 8000)}. */
    private static int unit(double v) {
        return (int) (Math.max(-3.9, Math.min(3.9, v)) * 8000.0);
    }

    private static void spawn(Case c) {
        Rng r = c.rng;
        int id = ID_BASE + r.nextInt(ID_COUNT);
        String kind = r.pick(c.pool);
        if (hurting(kind)) {
            for (Entity e : entities(c)) {
                if (hurting(kind(e))) {
                    kind = "item"; // one at a time: two could hit each other
                }
            }
        }
        String k = kind;
        UUID uuid = new UUID(r.nextLong(), r.nextLong());
        double x = near(r, 0.5, 11), y = 64 + r.nextDouble() * 7, z = near(r, 0.5, 11);
        double[] movement = motion(r, kind);
        byte pitch = (byte) r.nextInt(256), yaw = (byte) r.nextInt(256);
        if (kind.equals("experience_orb")) {
            int amount = r.range(1, 20);
            send(c, "spawn_entity_experience_orb", ExperienceOrbSpawnS2CPacket::new, b -> {
                b.writeVarInt(id);
                b.writeDouble(x);
                b.writeDouble(y);
                b.writeDouble(z);
                b.writeShort(amount);
            });
        } else {
            int data = switch (kind) {
                // id | meta << 12: sand, red sand, gravel, anvil
                case "falling_block" -> r.pick(new int[] {Blocks.SAND, Blocks.SAND | 1 << 12, Blocks.GRAVEL, Blocks.ANVIL});
                case "fishing_bobber" -> PLAYER_ID;
                // The shooter's id + 1 (0: none); a thrown item's or an item entity's data: 0 or 1.
                case "arrow", "spectral_arrow" -> r.chance(0.7) ? PLAYER_ID + 1 : 0;
                case "item" -> r.chance(0.8) ? 1 : 0;
                default -> r.chance(0.5) ? PLAYER_ID : 0;
            };
            send(c, "spawn_entity", EntitySpawnS2CPacket::new, b -> {
                b.writeVarInt(id);
                b.writeUuid(uuid);
                b.writeByte(objectType(k));
                b.writeDouble(x);
                b.writeDouble(y);
                b.writeDouble(z);
                b.writeByte(pitch);
                b.writeByte(yaw);
                b.writeInt(data);
                b.writeShort(unit(movement[0]));
                b.writeShort(unit(movement[1]));
                b.writeShort(unit(movement[2]));
            });
        }
        Entity e = c.run.world.getEntityById(id);
        if (e == null || e == c.run.player) {
            return;
        }
        KINDS.put(id, kind);
        // A client entity's random is unseeded: the dump seeds it with the entity id, as the Rust client does.
        Reflect.set(Entity.class, e, "random", new Random(id));
        // EntityTrackerEntry.sendPackets: the entity data, then the motion.
        List<DataTracker.DataEntry<?>> meta = new ArrayList<>();
        if (e instanceof ItemEntity) {
            meta.add(new DataTracker.DataEntry<>(ITEM_STACK, new ItemStack(r.chance(0.5) ? Items.WHEAT : Items.STONE_SWORD, r.range(1, 64))));
        } else if (e instanceof TntEntity && r.chance(0.7)) {
            meta.add(new DataTracker.DataEntry<>(TNT_FUSE, r.range(5, 80)));
        } else if (e instanceof ArrowEntity && r.chance(0.4)) {
            meta.add(new DataTracker.DataEntry<>(ARROW_COLOR, r.nextInt(0x1000000)));
        }
        if (!meta.isEmpty()) {
            metadata(c, id, meta);
        }
        // Items, orbs and TNT start with a random motion of the client's own: the server's motion follows.
        boolean always = e instanceof ItemEntity || e instanceof TntEntity || kind.equals("experience_orb");
        if (always || r.chance(0.7)) {
            velocity(c, id, movement);
        }
    }

    private static void metadata(Case c, int id, List<DataTracker.DataEntry<?>> entries) {
        send(c, "entity_metadata", EntityTrackerUpdateS2CPacket::new, b -> {
            b.writeVarInt(id);
            try {
                DataTracker.method_12749(entries, b);
            } catch (IOException ex) {
                throw new IllegalStateException(ex);
            }
        });
    }

    private static void velocity(Case c, int id, double[] v) {
        send(c, "entity_velocity", EntityVelocityUpdateS2CPacket::new, b -> {
            b.writeVarInt(id);
            b.writeShort(unit(v[0]));
            b.writeShort(unit(v[1]));
            b.writeShort(unit(v[2]));
        });
    }

    private static short delta(Rng r) {
        return switch (r.nextInt(5)) {
            case 0 -> 0;
            default -> (short) r.range(-2500, 2500);
        };
    }

    private static void move(Case c, Entity e) {
        Rng r = c.rng;
        int id = e.getEntityId();
        boolean ground = r.chance(0.3);
        byte yaw = (byte) r.nextInt(256), pitch = (byte) r.nextInt(256);
        short dx = delta(r), dy = delta(r), dz = delta(r);
        switch (r.nextInt(9)) {
            case 0, 1 -> send(c, "rel_entity_move", EntityS2CPacket.MoveRelative::new, b -> {
                b.writeVarInt(id);
                b.writeShort(dx);
                b.writeShort(dy);
                b.writeShort(dz);
                b.writeBoolean(ground);
            });
            case 2, 3 -> send(c, "entity_look", EntityS2CPacket.Rotate::new, b -> {
                b.writeVarInt(id);
                b.writeByte(yaw);
                b.writeByte(pitch);
                b.writeBoolean(ground);
            });
            case 4 -> send(c, "entity", EntityS2CPacket::new, b -> b.writeVarInt(id));
            default -> send(c, "entity_move_look", EntityS2CPacket.RotateAndMoveRelative::new, b -> {
                b.writeVarInt(id);
                b.writeShort(dx);
                b.writeShort(dy);
                b.writeShort(dz);
                b.writeByte(yaw);
                b.writeByte(pitch);
                b.writeBoolean(ground);
            });
        }
    }

    private static void teleport(Case c, Entity e) {
        Rng r = c.rng;
        int id = e.getEntityId();
        // Near the tracked position, or within 1/32 of the client's own (the client keeps its position).
        double x, y, z;
        if (r.chance(0.3)) {
            x = near(r, e.x, 0.04);
            y = near(r, e.y, 0.02);
            z = near(r, e.z, 0.04);
        } else {
            double s = r.chance(0.8) ? 0.4 : 3;
            x = near(r, e.tracedX / 4096.0, s);
            y = near(r, e.tracedY / 4096.0, s);
            z = near(r, e.tracedZ / 4096.0, s);
        }
        byte yaw = (byte) r.nextInt(256), pitch = (byte) r.nextInt(256);
        boolean ground = r.chance(0.3);
        send(c, "entity_teleport", EntityPositionS2CPacket::new, b -> {
            b.writeVarInt(id);
            b.writeDouble(x);
            b.writeDouble(y);
            b.writeDouble(z);
            b.writeByte(yaw);
            b.writeByte(pitch);
            b.writeBoolean(ground);
        });
    }

    private static void data(Case c, Entity e) {
        Rng r = c.rng;
        List<DataTracker.DataEntry<?>> v = new ArrayList<>();
        if (r.chance(0.25)) {
            v.add(new DataTracker.DataEntry<>(NO_GRAVITY, r.chance(0.5)));
        } else if (e instanceof TntEntity) {
            v.add(new DataTracker.DataEntry<>(TNT_FUSE, r.range(1, 40)));
        } else if (e instanceof WitherSkullEntity) {
            v.add(new DataTracker.DataEntry<>(SKULL_DANGEROUS, r.chance(0.5)));
        } else if (e instanceof ArrowEntity) {
            v.add(new DataTracker.DataEntry<>(ARROW_COLOR, r.chance(0.5) ? -1 : r.nextInt(0x1000000)));
        } else {
            return;
        }
        metadata(c, e.getEntityId(), v);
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
            j.beginObject().field("id", e.getEntityId()).field("type", kind(e));
            j.key("pos").beginArray().value(hex64(e.x)).value(hex64(e.y)).value(hex64(e.z)).endArray();
            j.key("vel").beginArray().value(hex64(e.velocityX)).value(hex64(e.velocityY)).value(hex64(e.velocityZ)).endArray();
            j.key("rot").beginArray().value(hex32(e.yaw)).value(hex32(e.pitch)).endArray();
            j.field("ground", e.onGround);
            j.endObject();
        }
        j.endArray();
        return j.endObject().toString();
    }
}
