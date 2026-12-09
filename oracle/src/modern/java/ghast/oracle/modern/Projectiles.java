package ghast.oracle.modern;

import ghast.oracle.Io;
import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.util.RandomSource;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.EntitySpawnReason;
import net.minecraft.world.entity.ExperienceOrb;
import net.minecraft.world.entity.item.FallingBlockEntity;
import net.minecraft.world.entity.item.ItemEntity;
import net.minecraft.world.entity.item.PrimedTnt;
import net.minecraft.world.entity.projectile.FishingHook;
import net.minecraft.world.entity.projectile.Projectile;
import net.minecraft.world.entity.projectile.arrow.AbstractArrow;
import net.minecraft.world.entity.projectile.hurtingprojectile.AbstractHurtingProjectile;
import net.minecraft.world.entity.projectile.hurtingprojectile.WitherSkull;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.level.Level;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.HitResult;
import net.minecraft.world.phys.Vec3;

import java.io.IOException;
import java.lang.reflect.Method;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.function.Consumer;

/**
 * Projectiles and other non-living moving entities of the modern client and server (added for ghast
 * 0.5.3): thrown items, arrows, hurting projectiles (fireballs, skulls, wind charges), the fishing
 * bobber, item entities, experience orbs, primed TNT and falling blocks. Each case builds a world
 * with the real harness ({@link Harness.Run}: real chunk data, real client level), creates the REAL
 * entity in that level, and ticks it with the level's own {@code tickNonPassenger} (the client's and
 * the server's per-entity tick have the same shape). The player of the run is a spectator far above
 * the case (or, for a fishing bobber, its owner nearby) and is never ticked.
 *
 * <p>Sides. The client tick ({@code "side":"client"}) is the real client: what a vanilla client
 * shows between server updates. The server tick ({@code "side":"server"}) runs the same entity code
 * on the same level with {@code Level.isClientSide} reporting {@code false}: every
 * {@code isClientSide()} branch takes its server path. Branches that test {@code instanceof
 * ServerLevel} (sounds sent to players, particles, game events, damage, explosions, loot) are not
 * taken; none of them moves the entity, with two exceptions handled by the harness: (1) a thrown or
 * hurting projectile that hits a block is removed by the server (some kinds only inside an {@code
 * instanceof ServerLevel} branch), so a server case ends at its first block hit with
 * {@code "removed":true}; (2) lava damage (an experience orb or an item that is not fire resistant
 * burns up on a server) does not happen, so server cases keep those entities out of lava. Not
 * covered on the server: a bobber in water (its bite timers need the server level) and falling
 * blocks (the landing places the block).
 *
 * <p>Schema: oracle/README.md, "26.x projectiles". Every case's entity random is a
 * {@code LegacyRandomSource} seeded with the case's {@code random_seed}.
 */
final class Projectiles {
    private Projectiles() {}

    /** Entity id of the case's entity (the player is 1). */
    static final int ENTITY_ID = 100;
    static final int FLOOR_Y = 63;

    /** What one case runs. */
    static final class Case {
        final String name;
        String desc = "";
        String kind;
        boolean server;
        long seed;
        final Scenario world;
        double x, y, z, vx, vy, vz;
        float yaw, pitch;
        int ticks = 40;
        int id = ENTITY_ID;
        /** Hurting projectiles: acceleration power (NaN: the type's default). */
        double accel = Double.NaN;
        boolean dangerous;
        String item;
        int fuse = 80;
        String block = "sand";
        boolean onGround;
        double fallDistance;
        /** The owner (a bobber's player) stands near the case. */
        boolean ownerNear;
        /** Fishing cases ({@code fishing.jsonl.gz}, added for ghast 0.5.4): the bobber's UUID (least
         *  significant bits; null: not a fishing case) and the level's game time at tick 0. */
        Long uuidLsb;
        long gameTime0;
        /** Fishing cases: the ticks before which the synced {@code DATA_BITING} changes, and its value. */
        final java.util.TreeMap<Integer, Boolean> bites = new java.util.TreeMap<>();
        /** Fishing cases: the tick before which the bobber is hooked to an armor stand (-1: never), the
         *  tick before which the stand is removed (-1: never), the stand's random walk. */
        int hookAt = -1;
        int unhookAt = -1;
        long hookSeed;

        Case(String name, String kind) {
            this.name = name;
            this.kind = kind;
            this.world = new Scenario(name);
        }

        Case at(double x, double y, double z) {
            this.x = x;
            this.y = y;
            this.z = z;
            return this;
        }

        Case vel(double vx, double vy, double vz) {
            this.vx = vx;
            this.vy = vy;
            this.vz = vz;
            return this;
        }

        Case rot(float yaw, float pitch) {
            this.yaw = yaw;
            this.pitch = pitch;
            return this;
        }

        Case ticks(int t) {
            this.ticks = t;
            return this;
        }

        Case desc(String d) {
            this.desc = d;
            return this;
        }

        Case fill(int x0, int y0, int z0, int x1, int y1, int z1, String state) {
            world.fill(x0, y0, z0, x1, y1, z1, States.id(state), 0);
            return this;
        }

        Case copy(boolean server) {
            Case c = new Case(name + (server ? "_server" : "_client"), kind);
            c.desc = desc;
            c.server = server;
            c.seed = seed;
            c.world.fills.addAll(world.fills);
            c.x = x;
            c.y = y;
            c.z = z;
            c.vx = vx;
            c.vy = vy;
            c.vz = vz;
            c.yaw = yaw;
            c.pitch = pitch;
            c.ticks = ticks;
            c.id = id;
            c.accel = accel;
            c.dangerous = dangerous;
            c.item = item;
            c.fuse = fuse;
            c.block = block;
            c.onGround = onGround;
            c.fallDistance = fallDistance;
            c.ownerNear = ownerNear;
            c.airAt.addAll(airAt);
            c.borderSize = borderSize;
            c.borderX = borderX;
            c.borderZ = borderZ;
            c.uuidLsb = uuidLsb;
            c.gameTime0 = gameTime0;
            return c;
        }

        /** Blocks set to air during the case: {tick, x, y, z} (before that tick's entity tick). */
        final List<int[]> airAt = new ArrayList<>();
        /** A world border of this size (NaN: the default one) around ({@code borderX}, {@code borderZ}). */
        double borderSize = Double.NaN;
        double borderX, borderZ;
    }

    // ------------------------------------------------------------------------------------------
    // Kinds

    static final String[] THROWN = {"snowball", "egg", "ender_pearl", "experience_bottle", "splash_potion", "lingering_potion", "ice_ball"};
    static final String[] ARROWS = {"arrow", "spectral_arrow", "trident"};
    static final String[] HURTING = {"small_fireball", "fireball", "dragon_fireball", "wither_skull", "wind_charge"};

    static boolean thrown(String k) {
        return List.of(THROWN).contains(k);
    }

    static boolean arrow(String k) {
        return List.of(ARROWS).contains(k);
    }

    static boolean hurting(String k) {
        return List.of(HURTING).contains(k);
    }

    /** Kinds that burn (a fireball sets itself on fire every tick). */
    static boolean burns(String k) {
        return k.equals("small_fireball") || k.equals("fireball") || k.equals("wither_skull");
    }

    /** Kinds the server side is recorded for. */
    static boolean serverSide(Case c) {
        return !c.kind.equals("falling_block");
    }

    // ------------------------------------------------------------------------------------------
    // Clip capture: the recording level reports every clipIncludingBorder result here.

    private static BlockHitResult lastClip;

    static BlockHitResult clip(BlockHitResult r) {
        lastClip = r;
        return r;
    }

    // ------------------------------------------------------------------------------------------
    // Running one case

    static void run(Case c, Consumer<String> sink) {
        Harness.init();
        Scenario sc = c.world;
        sc.outside = Scenario.Outside.AIR;
        // A spectator far above (never ticked); a bobber's owner holds a rod nearby (creative, flying).
        int ox = (int) Math.floor(c.x), oz = (int) Math.floor(c.z);
        if (c.ownerNear) {
            sc.gameMode = Scenario.GameMode.CREATIVE;
            sc.spawn(ox + 0.5, FLOOR_Y + 12, oz + 20.5, 0, 0);
        } else {
            sc.gameMode = Scenario.GameMode.SPECTATOR;
            sc.spawn(ox + 0.5, 300, oz + 0.5, 0, 0);
        }
        sc.flying = true;
        sc.ticks.clear();
        // The loaded area grows with the case length (Harness: radius 2 + ticks / 12 chunks, at most 15).
        for (int i = 0; i < 12; i++) {
            sc.ticks.add(new Scenario.Tick(0, 0, 0, List.of()));
        }
        Harness.recordClips = true;
        Harness.Run run;
        try {
            run = new Harness.Run(sc);
        } finally {
            Harness.recordClips = false;
        }
        ClientLevel level = run.level;
        if (!Double.isNaN(c.borderSize)) {
            level.getWorldBorder().setCenter(c.borderX, c.borderZ);
            level.getWorldBorder().setSize(c.borderSize);
        }
        if (c.ownerNear) {
            run.player.getInventory().setItem(run.player.getInventory().getSelectedSlot(), new ItemStack(Reg.item("fishing_rod")));
        }
        if (c.server) {
            Reflect.set(Level.class, level, "isClientSide", false);
        }
        try {
            Entity e = create(c, run);
            Fishing f = c.uuidLsb != null ? new Fishing(c, level, e) : null;
            sink.accept(header(c, run, e));
            sink.accept(record(0, e, null, false));
            for (int t = 1; t <= c.ticks; t++) {
                // Neither side ticks an entity whose chunk is not loaded (the client level reports every
                // chunk as present, so the run checks the loaded area itself): the case ends there.
                if (!loaded(run, e)) {
                    break;
                }
                String pre = f != null ? f.before(t) : null;
                lastClip = null;
                StringBuilder set = new StringBuilder();
                for (int[] a : c.airAt) {
                    if (a[0] == t) {
                        // The block is removed (broken, or the server's block update): the level's
                        // own setBlock with neighbour updates.
                        level.setBlock(new net.minecraft.core.BlockPos(a[1], a[2], a[3]),
                                net.minecraft.world.level.block.Blocks.AIR.defaultBlockState(), 3);
                        set.append(set.length() == 0 ? "" : ",").append('[').append(a[1]).append(',').append(a[2]).append(',')
                                .append(a[3]).append(',').append(a[1]).append(',').append(a[2]).append(',').append(a[3])
                                .append(",0,0]");
                    }
                }
                level.tickNonPassenger(e);
                BlockHitResult hit = lastClip != null && lastClip.getType() != HitResult.Type.MISS ? lastClip : null;
                boolean removed = e.isRemoved();
                // The server removes a thrown or hurting projectile on its first block hit.
                if (c.server && hit != null && (thrown(c.kind) || hurting(c.kind))) {
                    removed = true;
                }
                // A server bobber in water starts its bite timers (they need the server level): the case ends there.
                boolean bobbing = c.server && e instanceof FishingHook
                        && ((Enum<?>) Reflect.get(FishingHook.class, e, "currentState")).ordinal() == 2;
                String rec = record(t, e, hit, removed);
                if (pre != null) {
                    // Splice: {...tick record...} + "pre": {...what happened before the tick...}
                    rec = rec.substring(0, rec.length() - 1) + ",\"pre\":" + pre + "}";
                }
                if (set.length() > 0) {
                    // The fills (header format) applied before this tick.
                    rec = rec.substring(0, rec.length() - 1) + ",\"set_blocks\":[" + set + "]}";
                }
                sink.accept(rec);
                if (removed || bobbing) {
                    break;
                }
            }
        } finally {
            Reflect.set(Level.class, level, "isClientSide", true);
            Harness.releaseKeys();
            if (!Double.isNaN(c.borderSize)) {
                level.getWorldBorder().setCenter(0.0, 0.0);
                level.getWorldBorder().setSize(5.9999968E7);
            }
        }
    }

    private static boolean loaded(Harness.Run run, Entity e) {
        int cx = e.getBlockX() >> 4, cz = e.getBlockZ() >> 4;
        for (int[] r : run.loadedRects) {
            if (cx >= r[0] && cx <= r[2] && cz >= r[1] && cz <= r[3]) {
                return true;
            }
        }
        return false;
    }

    private static Entity create(Case c, Harness.Run run) {
        ClientLevel level = run.level;
        String type = c.kind;
        Entity e = Reg.entity(type).create(level, EntitySpawnReason.COMMAND);
        if (e == null) {
            throw new IllegalStateException("cannot create " + type);
        }
        e.setId(c.id);
        Reflect.set(Entity.class, e, "random", RandomSource.create(c.seed));
        e.snapTo(c.x, c.y, c.z, c.yaw, c.pitch);
        e.setDeltaMovement(c.vx, c.vy, c.vz);
        e.setOnGround(c.onGround);
        e.fallDistance = c.fallDistance;
        if (e instanceof AbstractHurtingProjectile h && !Double.isNaN(c.accel)) {
            h.accelerationPower = c.accel;
        }
        if (e instanceof WitherSkull w) {
            w.setDangerous(c.dangerous);
        }
        if (e instanceof ItemEntity it) {
            it.setItem(new ItemStack(Reg.item(c.item != null ? c.item : "stone")));
        }
        if (e instanceof PrimedTnt tnt) {
            tnt.setFuse(c.fuse);
        }
        if (e instanceof FallingBlockEntity) {
            Reflect.set(FallingBlockEntity.class, e, "blockState", States.byId(States.id(c.block)));
        }
        if (e instanceof FishingHook && c.ownerNear) {
            ((Projectile) e).setOwner(run.player);
        }
        if (c.uuidLsb != null) {
            e.setUUID(new java.util.UUID(0x6A1A5700F15E4000L, c.uuidLsb));
        }
        level.addEntity(e);
        return e;
    }

    private static String header(Case c, Harness.Run run, Entity e) {
        String h = Recorder.header(c.world, run, Main.VERSION);
        // Recorder's header is the player scenario's; the entity part is appended to it.
        Json j = new Json().beginObject();
        j.field("kind", c.kind);
        j.field("side", c.server ? "server" : "client");
        j.field("desc", c.desc);
        j.field("id", c.id);
        j.field("random_seed", c.seed);
        j.key("size").beginArray().f32(e.getBbWidth()).f32(e.getBbHeight()).endArray();
        j.key("pos").beginArray().f64(c.x).f64(c.y).f64(c.z).endArray();
        j.key("vel").beginArray().f64(c.vx).f64(c.vy).f64(c.vz).endArray();
        j.fieldF32("yaw", c.yaw).fieldF32("pitch", c.pitch);
        j.field("on_ground", c.onGround);
        j.fieldF64("fall_distance", c.fallDistance);
        if (e instanceof AbstractHurtingProjectile hp) {
            j.fieldF64("acceleration_power", hp.accelerationPower);
        }
        if (e instanceof WitherSkull) {
            j.field("dangerous", c.dangerous);
        }
        if (e instanceof ItemEntity it) {
            j.field("item", c.item != null ? c.item : "stone");
            j.field("fire_immune", it.fireImmune());
        }
        if (e instanceof PrimedTnt) {
            j.field("fuse", c.fuse);
        }
        if (e instanceof FallingBlockEntity) {
            j.field("block", States.id(c.block));
        }
        if (c.uuidLsb != null) {
            j.field("uuid_lsb", c.uuidLsb);
            j.field("game_time", c.gameTime0);
        }
        if (e instanceof FishingHook) {
            j.field("owner", c.ownerNear);
            j.key("owner_pos").beginArray().f64(run.player.getX()).f64(run.player.getY()).f64(run.player.getZ()).endArray();
        }
        j.endObject();
        String border = "";
        if (!Double.isNaN(c.borderSize)) {
            // The header's world border (what the physics replay's world reads): centre and size.
            Json b = new Json().beginObject();
            b.key("center").beginArray().f64(c.borderX).f64(c.borderZ).endArray();
            b.fieldF64("size", c.borderSize);
            border = ",\"border\":" + b.endObject();
        }
        // Splice: {...player header...} + "entity": {...}
        return h.substring(0, h.length() - 1) + ",\"entity\":" + j + border + "}";
    }

    private static final Method ARROW_IN_GROUND = method(AbstractArrow.class, "isInGround");

    private static Method method(Class<?> c, String name) {
        try {
            Method m = c.getDeclaredMethod(name);
            m.setAccessible(true);
            return m;
        } catch (NoSuchMethodException ex) {
            throw new IllegalStateException(ex);
        }
    }

    private static boolean call(Method m, Object o) {
        try {
            return (Boolean) m.invoke(o);
        } catch (ReflectiveOperationException ex) {
            throw new IllegalStateException(ex);
        }
    }

    /** Bit-exact double as hex only (the tick records keep to the hex half of the usual pair). */
    private static Json hex(Json j, double d) {
        return j.value(String.format("%016x", Double.doubleToRawLongBits(d)));
    }

    private static Json hex3(Json j, String key, double x, double y, double z) {
        j.key(key).beginArray();
        hex(j, x);
        hex(j, y);
        hex(j, z);
        return j.endArray();
    }

    private static String record(int tick, Entity e, BlockHitResult hit, boolean removed) {
        Json j = new Json().beginObject();
        j.field("tick", tick);
        hex3(j, "pos", e.getX(), e.getY(), e.getZ());
        Vec3 v = e.getDeltaMovement();
        hex3(j, "vel", v.x, v.y, v.z);
        j.key("rot").beginArray().value(String.format("%08x", Float.floatToRawIntBits(e.getYRot()) & 0xffffffffL))
                .value(String.format("%08x", Float.floatToRawIntBits(e.getXRot()) & 0xffffffffL)).endArray();
        j.field("ground", e.onGround());
        j.field("water", e.isInWater());
        j.field("removed", removed);
        if (hit != null) {
            j.key("clip").beginObject();
            j.key("pos").beginArray().value(hit.getBlockPos().getX()).value(hit.getBlockPos().getY()).value(hit.getBlockPos().getZ()).endArray();
            j.field("face", hit.getDirection().getSerializedName());
            hex3(j, "loc", hit.getLocation().x, hit.getLocation().y, hit.getLocation().z);
            j.field("inside", hit.isInside());
            j.field("border", hit.isWorldBorderHit());
            j.endObject();
        }
        if (e instanceof AbstractArrow a) {
            j.field("in_ground", call(ARROW_IN_GROUND, a));
            j.field("in_ground_time", Reflect.getInt(AbstractArrow.class, a, "inGroundTime"));
            j.field("life", Reflect.getInt(AbstractArrow.class, a, "life"));
        }
        if (e instanceof ItemEntity it) {
            j.field("age", it.getAge());
            j.field("no_physics", it.noPhysics);
        }
        if (e instanceof ExperienceOrb) {
            j.field("age", Reflect.getInt(ExperienceOrb.class, e, "age"));
        }
        if (e instanceof FishingHook) {
            j.field("state", ((Enum<?>) Reflect.get(FishingHook.class, e, "currentState")).ordinal());
            j.field("life", Reflect.getInt(FishingHook.class, e, "life"));
        }
        if (e instanceof PrimedTnt tnt) {
            j.field("fuse", tnt.getFuse());
        }
        if (e instanceof FallingBlockEntity fb) {
            j.field("time", fb.time);
        }
        if (!(e instanceof Projectile)) {
            hex(j.key("fall"), e.fallDistance);
            j.field("hcol", e.horizontalCollision).field("vcol", e.verticalCollision);
        }
        return j.endObject().toString();
    }

    // ------------------------------------------------------------------------------------------
    // Hand-written cases

    static List<Case> hand() {
        Harness.init();
        List<Case> l = new ArrayList<>();
        // --- thrown items ---
        l.add(flat("snowball_arc", "snowball").at(0.5, 66, 0.5).vel(0.6, 0.45, 0.25).ticks(60).desc("an arc over open ground onto the stone floor"));
        l.add(flat("egg_wall", "egg").at(0.5, 65.2, 0.5).vel(0.9, 0.1, 0.05).fill(6, 64, -3, 6, 68, 3, "stone").desc("into a stone wall"));
        l.add(pool("ender_pearl_water", "ender_pearl", "water").at(0.5, 67, 0.5).vel(0.3, -0.2, 0.1).ticks(50).desc("into a water pool"));
        l.add(flat("experience_bottle_slab", "experience_bottle").at(0.5, 66, 0.5).vel(0.25, 0.2, 0.0)
                .fill(1, 64, -2, 4, 64, 2, "smooth_stone_slab[type=bottom]").desc("onto bottom slabs"));
        l.add(flat("splash_potion_fence", "splash_potion").at(0.5, 65.5, 0.5).vel(0.5, 0.05, 0.31)
                .fill(4, 64, -3, 4, 65, 4, "oak_fence[north=true,south=true]").desc("against a fence line"));
        l.add(column("lingering_potion_bubble_up", "lingering_potion", false).at(0.5, 61.2, 0.5).vel(0.0, 0.05, 0.0).ticks(50)
                .desc("up a bubble column and out of the water"));
        l.add(column("snowball_bubble_down", "snowball", true).at(0.5, 66, 0.5).vel(0.0, -0.1, 0.0).ticks(40)
                .desc("down into a dragging bubble column"));
        l.add(flat("snowball_cobweb", "snowball").at(0.5, 65.2, 0.5).vel(0.4, 0.0, 0.0).fill(3, 64, -1, 4, 66, 1, "cobweb")
                .desc("through cobwebs (no slowdown for a projectile)"));
        l.add(flat("snowball_honey_side", "snowball").at(1.69, 70, 0.5).vel(0.0, -0.6, 0.0).fill(2, 64, 0, 2, 68, 0, "honey_block")
                .desc("falling along the side of a honey pillar (slides)"));
        l.add(flat("egg_powder_snow", "egg").at(0.5, 66.5, 0.5).vel(0.3, -0.1, 0.0).fill(2, 64, -2, 6, 65, 2, "powder_snow")
                .desc("into powder snow (no collision for projectiles)"));
        l.add(flat("ender_pearl_ceiling", "ender_pearl").at(0.5, 64.5, 0.5).vel(0.1, 0.9, 0.0).fill(-3, 68, -3, 3, 68, 3, "stone")
                .desc("up into a ceiling"));
        l.add(flat("snowball_hopper", "snowball").at(0.5, 66.5, 0.5).vel(0.0, -0.4, 0.0).fill(0, 64, 0, 0, 64, 0, "hopper")
                .desc("down into a hopper (collision vs interaction shape)"));
        // --- wind charge (hurting, no drag) ---
        l.add(flat("wind_charge_wall", "wind_charge").at(0.5, 65.5, 0.5).vel(1.2, 0.02, 0.4).fill(12, 64, -6, 12, 70, 6, "stone")
                .desc("a straight line into a wall"));
        l.add(pool("wind_charge_water", "wind_charge", "water").at(0.5, 67, 0.5).vel(0.3, -0.3, 0.2).desc("through water (no drag either)"));
        // --- arrows ---
        l.add(flat("arrow_floor", "arrow").at(0.5, 66.5, 0.5).vel(1.8, -0.5, 0.7).ticks(50).desc("shot into the floor, then stuck"));
        l.add(flat("arrow_wall", "arrow").at(0.5, 65.5, 0.5).vel(2.5, 0.2, 0.0).fill(8, 64, -3, 8, 70, 3, "stone").ticks(40)
                .desc("into a wall"));
        l.add(flat("arrow_high_arc", "arrow").at(0.5, 65.0, 0.5).vel(1.0, 1.2, -0.6).ticks(80).desc("a high arc"));
        l.add(pool("arrow_water", "arrow", "water").at(0.5, 67, 0.5).vel(1.5, -0.6, 0.0).ticks(40).desc("into water (inertia 0.6)"));
        l.add(pool("trident_water", "trident", "water").at(0.5, 67, 0.5).vel(1.5, -0.6, 0.0).ticks(40).desc("a trident into water (0.99)"));
        l.add(flat("spectral_arrow_slab", "spectral_arrow").at(0.5, 66.5, 0.5).vel(0.9, -0.6, 0.2)
                .fill(1, 64, -2, 4, 64, 2, "smooth_stone_slab[type=bottom]").desc("into a bottom slab"));
        l.add(flat("arrow_ceiling", "arrow").at(0.5, 64.5, 0.5).vel(0.3, 1.5, 0.1).fill(-3, 69, -3, 3, 69, 3, "stone").ticks(30)
                .desc("up into a ceiling (hangs there: no gravity in the ground)"));
        l.add(flat("arrow_fence_post", "arrow").at(0.5, 65.3, 0.47).vel(1.2, 0.0, 0.0).fill(4, 64, 0, 4, 66, 0, "oak_fence")
                .desc("into a fence post"));
        l.add(flat("arrow_block_edge", "arrow").at(0.5, 65.7, 0.5).vel(1.0, -0.2, 0.0).fill(3, 64, -2, 3, 64, 2, "stone").ticks(40)
                .desc("grazes the top edge of a block"));
        l.add(column("arrow_bubble_up", "arrow", false).at(0.5, 61.5, 0.5).vel(0.0, 0.2, 0.0).ticks(40).desc("up a bubble column"));
        l.add(flat("arrow_inside_block", "arrow").at(2.5, 64.5, 0.5).vel(0.4, 0.1, 0.0).fill(2, 64, 0, 2, 64, 0, "stone").ticks(10)
                .desc("starts inside a block (stuck at once)"));
        l.add(flat("trident_floor", "trident").at(0.5, 67.0, 0.5).vel(1.4, -0.3, 1.1).ticks(40).desc("a trident into the floor"));
        // --- hurting projectiles ---
        l.add(flat("small_fireball_line", "small_fireball").at(0.5, 65.5, 0.5).vel(0.1, 0.0, 0.05).ticks(40)
                .fill(14, 64, -6, 14, 70, 6, "stone").desc("accelerating towards a wall"));
        l.add(flat("fireball_down", "fireball").at(0.5, 70, 0.5).vel(0.05, -0.08, 0.0).ticks(40).desc("a large fireball down to the floor"));
        l.add(pool("fireball_water", "fireball", "water").at(0.5, 66, 0.5).vel(0.05, -0.1, 0.02).ticks(40)
                .desc("through water (liquid inertia 0.8)"));
        l.add(flat("dragon_fireball", "dragon_fireball").at(0.5, 66, 0.5).vel(0.3, 0.0, 0.3).ticks(30).desc("a dragon fireball"));
        l.add(flat("wither_skull", "wither_skull").at(0.5, 66, 0.5).vel(0.2, -0.02, -0.1).ticks(30).desc("a wither skull"));
        Case dangerous = flat("wither_skull_dangerous", "wither_skull").at(0.5, 66, 0.5).vel(0.2, -0.02, -0.1).ticks(30)
                .desc("a dangerous (blue) wither skull: inertia 0.73");
        dangerous.dangerous = true;
        l.add(dangerous);
        Case still = flat("fireball_no_motion", "small_fireball").at(0.5, 66, 0.5).vel(0, 0, 0).ticks(10).desc("no motion: nothing to accelerate");
        l.add(still);
        Case accel = flat("fireball_power", "fireball").at(0.5, 66, 0.5).vel(0.4, 0.0, 0.0).ticks(30).desc("a large fireball with power 0.3");
        accel.accel = 0.3;
        l.add(accel);
        // --- fishing bobber ---
        Case bob = pool("bobber_water", "fishing_bobber", "water").at(0.5, 67, 0.5).vel(0.2, 0.1, 0.1).ticks(60)
                .desc("cast into water: flying, then bobbing (client only on the bobbing part)");
        bob.ownerNear = true;
        l.add(bob);
        Case bobGround = flat("bobber_ground", "fishing_bobber").at(0.5, 66, 0.5).vel(0.3, 0.2, 0.1).ticks(40)
                .desc("cast onto the ground: stops on landing");
        bobGround.ownerNear = true;
        l.add(bobGround);
        Case bobWall = flat("bobber_wall", "fishing_bobber").at(0.5, 65.5, 0.5).vel(0.6, 0.1, 0.0).ticks(30)
                .fill(4, 64, -2, 4, 68, 2, "stone").desc("cast into a wall");
        bobWall.ownerNear = true;
        l.add(bobWall);
        // --- item entities ---
        l.add(item(flat("item_drop", "item").at(0.5, 66, 0.5).vel(0.1, 0.2, 0.05).ticks(40).desc("dropped, bounces and slides to rest"), "stone"));
        l.add(item(flat("item_ice", "item").at(0.5, 65.2, 0.5).vel(0.3, 0.0, 0.1).ticks(60).fill(-6, 63, -6, 12, 63, 6, "ice")
                .desc("slides on ice"), "stone"));
        l.add(item(flat("item_blue_ice", "item").at(0.5, 65.2, 0.5).vel(0.3, 0.0, 0.1).ticks(60).fill(-6, 63, -6, 16, 63, 6, "blue_ice")
                .desc("slides on blue ice"), "stone"));
        l.add(item(flat("item_slime", "item").at(0.5, 70, 0.5).vel(0.02, 0.0, 0.0).ticks(60).fill(-3, 63, -3, 3, 63, 3, "slime_block")
                .desc("falls onto slime"), "stone"));
        l.add(item(flat("item_bed", "item").at(0.5, 70, 0.5).vel(0.0, 0.0, 0.0).ticks(50).fill(0, 64, 0, 0, 64, 0, "red_bed[part=foot]")
                .desc("falls onto a bed"), "stone"));
        l.add(item(pool("item_water", "item", "water").at(0.5, 67, 0.5).vel(0.05, 0.0, 0.0).ticks(80).desc("falls into water and floats up"), "stone"));
        l.add(item(flowing("item_flowing", "item").at(0.5, 65.1, 0.5).vel(0.0, 0.0, 0.0).ticks(60).desc("carried by flowing water"), "stone"));
        l.add(item(pool("item_lava", "item", "lava").at(0.5, 67, 0.5).vel(0.05, 0.0, 0.0).ticks(80).desc("a fire-resistant item in lava"),
                "netherite_ingot"));
        l.add(item(flat("item_in_block", "item").at(2.5, 64.2, 0.5).vel(0.0, 0.0, 0.0).ticks(30).fill(1, 64, -1, 3, 65, 1, "stone")
                .fill(2, 65, 0, 2, 65, 0, "air").desc("spawned inside stone: the server pushes it out"), "stone"));
        l.add(item(flat("item_soul_sand", "item").at(0.5, 65.0, 0.5).vel(0.25, 0.0, 0.0).ticks(40).fill(-3, 63, -3, 6, 63, 3, "soul_sand")
                .desc("on soul sand"), "stone"));
        l.add(item(flat("item_honey", "item").at(0.5, 65.0, 0.5).vel(0.25, 0.0, 0.0).ticks(40).fill(-3, 63, -3, 6, 63, 3, "honey_block")
                .desc("on honey"), "stone"));
        l.add(item(flat("item_cobweb", "item").at(0.5, 67.0, 0.5).vel(0.1, 0.0, 0.0).ticks(40).fill(0, 64, 0, 1, 66, 0, "cobweb")
                .desc("falls through cobwebs"), "stone"));
        l.add(item(flat("item_powder_snow_fall", "item").at(0.5, 72.0, 0.5).vel(0.0, 0.0, 0.0).ticks(40).fill(-1, 64, -1, 1, 65, 1, "powder_snow")
                .desc("falls 6 blocks onto powder snow (fall distance > 2.5)"), "stone"));
        l.add(item(column("item_bubble_up", "item", false).at(0.5, 61.5, 0.5).vel(0.0, 0.0, 0.0).ticks(50).desc("up a bubble column"), "stone"));
        l.add(item(column("item_bubble_down", "item", true).at(0.5, 67, 0.5).vel(0.0, 0.0, 0.0).ticks(50).desc("into a dragging bubble column"), "stone"));
        l.add(item(flat("item_scaffolding", "item").at(0.5, 67, 0.5).vel(0.0, 0.0, 0.0).ticks(30).fill(0, 64, 0, 0, 65, 0, "scaffolding[distance=0]")
                .desc("lands on scaffolding"), "stone"));
        l.add(item(flat("item_slab_edge", "item").at(0.5, 64.7, 0.5).vel(0.12, 0.0, 0.0).ticks(40).fill(-1, 64, -1, 1, 64, 1, "smooth_stone_slab[type=bottom]")
                .desc("slides off a slab edge"), "stone"));
        l.add(item(flat("item_wall_bounce", "item").at(0.5, 65.0, 0.5).vel(0.4, 0.1, 0.13).ticks(40).fill(3, 64, -3, 3, 66, 3, "stone")
                .desc("into a wall"), "stone"));
        // --- experience orbs ---
        l.add(flat("orb_drop", "experience_orb").at(0.5, 66, 0.5).vel(0.1, 0.2, 0.05).ticks(40).desc("an orb falls and slides"));
        l.add(pool("orb_water", "experience_orb", "water").at(0.5, 66, 0.5).vel(0.0, 0.0, 0.0).ticks(60).desc("an orb under water rises"));
        Case orbLava = pool("orb_lava", "experience_orb", "lava").at(0.5, 66, 0.5).vel(0.0, 0.0, 0.0).ticks(30)
                .desc("an orb in lava jumps randomly (client only: a server burns it)");
        orbLava.seed = 7;
        if (Compat.syncedOrbRandom()) {
            // 26.4: the jump draws from a random seeded by the UUID and the game time (Entity.setSynchronizedRandomSeed),
            // so the case fixes both (as the fishing cases do) and records them.
            orbLava.uuidLsb = 0x0B1A7A5L;
            orbLava.gameTime0 = 4242;
        }
        l.add(orbLava);
        l.add(flat("orb_in_block", "experience_orb").at(2.5, 64.0, 0.5).vel(0.0, 0.0, 0.0).ticks(30).fill(1, 64, -1, 3, 65, 1, "stone")
                .desc("an orb inside stone"));
        l.add(flat("orb_slime", "experience_orb").at(0.5, 69, 0.5).vel(0.0, 0.0, 0.0).ticks(50).fill(-2, 63, -2, 2, 63, 2, "slime_block")
                .desc("an orb onto slime"));
        // --- primed TNT and falling blocks ---
        l.add(flat("tnt_drop", "tnt").at(0.5, 66, 0.5).vel(0.02, 0.2, -0.02).ticks(60).desc("primed TNT hops and settles"));
        l.add(pool("tnt_water", "tnt", "water").at(0.5, 66, 0.5).vel(0.0, 0.0, 0.0).ticks(40).desc("primed TNT in water"));
        Case sand = flat("falling_sand", "falling_block").at(0.5, 70, 0.5).vel(0.0, 0.0, 0.0).ticks(30).desc("falling sand (client)");
        l.add(sand);
        Case gravel = pool("falling_gravel_water", "falling_block", "water").at(0.5, 70, 0.5).vel(0.0, 0.0, 0.0).ticks(40)
                .desc("falling gravel into water (client)");
        gravel.block = "gravel";
        l.add(gravel);
        // --- 26.4: the ice ball (a thrown ball like the snowball) --- (last: earlier cases keep their seeds)
        if (net.minecraft.core.registries.BuiltInRegistries.ENTITY_TYPE.containsKey(
                net.minecraft.resources.Identifier.withDefaultNamespace("ice_ball"))) {
            l.add(flat("ice_ball_arc", "ice_ball").at(0.5, 66, 0.5).vel(0.7, 0.4, -0.2).ticks(60).desc("an ice ball arc onto the stone floor"));
            l.add(pool("ice_ball_water", "ice_ball", "water").at(0.5, 67, 0.5).vel(0.3, -0.3, 0.1).ticks(50).desc("an ice ball into a water pool"));
        }
        List<Case> out = new ArrayList<>();
        long seed = 1;
        for (Case c : l) {
            if (c.seed == 0) {
                c.seed = seed++;
            }
            out.add(c.copy(false));
            if (serverSide(c) && !(c.kind.equals("experience_orb") && c.name.contains("lava"))) {
                out.add(c.copy(true));
            }
        }
        return out;
    }

    private static Case item(Case c, String item) {
        c.item = item;
        return c;
    }

    /** A stone floor (top at y 64) of 33 x 33 blocks. */
    private static Case flat(String name, String kind) {
        Case c = new Case(name, kind);
        c.fill(-16, FLOOR_Y, -16, 16, FLOOR_Y, 16, "stone");
        return c;
    }

    /** A floor with a 9 x 9 pool of the fluid, 4 deep, its surface at the floor's top. */
    private static Case pool(String name, String kind, String fluid) {
        Case c = flat(name, kind);
        c.fill(-4, FLOOR_Y - 4, -4, 4, FLOOR_Y - 4, 4, "stone");
        c.fill(-4, FLOOR_Y - 3, -4, 4, FLOOR_Y, 4, fluid);
        return c;
    }

    /** A pool with a bubble column from its bottom up (drag: down). */
    private static Case column(String name, String kind, boolean drag) {
        Case c = pool(name, kind, "water");
        c.fill(0, FLOOR_Y - 3, 0, 0, FLOOR_Y, 0, "bubble_column[drag=" + drag + "]");
        return c;
    }

    /** A floor with a water source on a raised block at x = -3 flowing east over it. */
    private static Case flowing(String name, String kind) {
        Case c = flat(name, kind);
        c.fill(-4, FLOOR_Y + 1, -1, -3, FLOOR_Y + 1, 1, "stone");
        c.fill(-3, FLOOR_Y + 2, 0, -3, FLOOR_Y + 2, 0, "water");
        c.fill(-2, FLOOR_Y + 1, 0, -2, FLOOR_Y + 1, 0, "water[level=1]");
        for (int x = -1; x <= 5; x++) {
            c.fill(x, FLOOR_Y + 1, 0, x, FLOOR_Y + 1, 0, "water[level=" + Math.min(7, x + 3) + "]");
        }
        return c;
    }

    // ------------------------------------------------------------------------------------------
    // Seeded random cases

    private record Entry(String block, int weight) {}

    /** Floor materials (projectile-inert blocks only: nothing a hit or a touch changes). */
    private static final Entry[] FLOOR = {
            new Entry("stone", 30), new Entry("grass_block", 4), new Entry("ice", 5), new Entry("packed_ice", 3),
            new Entry("blue_ice", 3), new Entry("slime_block", 5), new Entry("honey_block", 4), new Entry("soul_sand", 4),
            new Entry("soul_soil", 2), new Entry("dirt_path", 2), new Entry("glass", 2), new Entry("water", 6),
            new Entry("lava", 2), new Entry("air", 3), new Entry("smooth_stone_slab", 4), new Entry("oak_leaves", 1),
            new Entry("snow_block", 1), new Entry("powder_snow", 2), new Entry("mud", 2),
    };

    /** Obstacles (random state each). */
    private static final Entry[] FEATURE = {
            new Entry("stone", 12), new Entry("smooth_stone_slab", 8), new Entry("oak_slab", 3), new Entry("oak_stairs", 6),
            new Entry("oak_fence", 5), new Entry("cobblestone_wall", 3), new Entry("glass_pane", 4), new Entry("iron_bars", 2),
            new Entry("snow", 4), new Entry("white_carpet", 2), new Entry("cobweb", 3), new Entry("ladder", 3),
            new Entry("scaffolding", 3), new Entry("honey_block", 2), new Entry("soul_sand", 2), new Entry("slime_block", 2),
            new Entry("cactus", 1), new Entry("cake", 1), new Entry("enchanting_table", 1), new Entry("oak_trapdoor", 3),
            new Entry("hopper", 2), new Entry("anvil", 1), new Entry("chest", 1), new Entry("end_portal_frame", 1),
            new Entry("cauldron", 2), new Entry("composter", 2), new Entry("red_bed", 1), new Entry("lily_pad", 1),
            new Entry("water", 4), new Entry("iron_chain", 1), new Entry("lantern", 1), new Entry("grindstone", 1),
            new Entry("stonecutter", 1), new Entry("powder_snow", 2), new Entry("bamboo", 1), new Entry("air", 3),
    };

    private static final String[] KINDS = {
            "snowball", "egg", "ender_pearl", "experience_bottle", "splash_potion", "lingering_potion", "wind_charge",
            "arrow", "arrow", "spectral_arrow", "trident", "small_fireball", "fireball", "dragon_fireball", "wither_skull",
            "fishing_bobber", "item", "item", "item", "experience_orb", "experience_orb", "tnt", "falling_block",
    };

    private static String pick(Rng r, Entry[] table) {
        int total = 0;
        for (Entry e : table) {
            total += e.weight;
        }
        int x = r.nextInt(total);
        for (Entry e : table) {
            x -= e.weight;
            if (x < 0) {
                return e.block;
            }
        }
        throw new AssertionError();
    }

    private static int randomState(Rng r, String block) {
        var states = States.block(block).getStateDefinition().getPossibleStates();
        return States.id(states.get(r.nextInt(states.size())));
    }

    private static double between(Rng r, double lo, double hi) {
        return lo + (hi - lo) * r.nextDouble();
    }

    private static final int[][] ORIGINS = {{0, 0}, {0, 0}, {137, -54}, {-1000, 3000}, {123_456, -654_321}, {-4_000_000, 8_000_000}};

    /** Case {@code index} of {@code seed}: depends only on (seed, index). */
    static Case fuzz(long seed, int index, int ticks) {
        Harness.init();
        Rng r = new Rng(seed * 0x9E3779B97F4A7C15L + index);
        r.nextLong();
        String kind = r.pick(KINDS);
        boolean server = r.chance(0.5);
        Case c = new Case("proj_s" + seed + "_" + index + "_" + kind, kind);
        if (kind.equals("falling_block")) {
            server = false;
        }
        c.server = server;
        c.seed = r.nextLong();
        c.ticks = ticks;
        int[] o = ORIGINS[r.nextInt(ORIGINS.length)];
        int ox = o[0] + r.range(-20, 20), oz = o[1] + r.range(-20, 20);
        int floorY = FLOOR_Y;
        // Lava only where nothing burns up or burns something: not for orbs or plain items on a server,
        // never together with powder snow (a burning entity melts it on a server).
        boolean lavaOk = !(server && (kind.equals("experience_orb") || kind.equals("item"))) && !arrow(kind);
        // No powder snow for burning kinds (a server melts it) nor for falling blocks (their
        // collision context makes it a full cube, which the shared shape context does not model).
        boolean burning = burns(kind) || kind.equals("falling_block");
        int size = r.range(6, 12);
        c.world.fill(ox - size, floorY, oz - size, ox + size, floorY, oz + size, States.id("stone"), 0);
        boolean usedLava = false, usedSnow = false;
        for (int i = r.range(0, 8); i > 0; i--) {
            String b = pick(r, FLOOR);
            if (b.equals("lava") && (!lavaOk || usedSnow)) {
                b = "water";
            }
            if (b.equals("powder_snow") && (burning || usedLava)) {
                b = "snow_block";
            }
            usedLava |= b.equals("lava");
            usedSnow |= b.equals("powder_snow");
            int x0 = ox + r.range(-size, size), z0 = oz + r.range(-size, size);
            c.world.fill(x0, floorY, z0, x0 + r.range(0, 5), floorY, z0 + r.range(0, 5), randomState(r, b), 0);
        }
        for (int i = r.range(0, 10); i > 0; i--) {
            String b = pick(r, FEATURE);
            if (b.equals("powder_snow") && (burning || usedLava)) {
                b = "snow";
            }
            usedSnow |= b.equals("powder_snow");
            int st = randomState(r, b);
            int x = ox + r.range(-size + 1, size - 1), z = oz + r.range(-size + 1, size - 1), y = floorY + 1 + r.range(0, 3);
            switch (r.nextInt(4)) {
                case 0 -> c.world.fill(x, y, z, x + r.range(0, 4), y, z, st, 0);
                case 1 -> c.world.fill(x, y, z, x, y, z + r.range(0, 4), st, 0);
                case 2 -> c.world.fill(x, floorY + 1, z, x, floorY + r.range(1, 5), z, st, 0);
                default -> c.world.fill(x, y, z, x, y, z, st, 0);
            }
        }
        if (r.chance(0.35)) {
            // A pool, sometimes with a bubble column, sometimes lava.
            boolean lava = lavaOk && !usedSnow && r.chance(0.25);
            usedLava |= lava;
            int px = ox + r.range(-4, 4), pz = oz + r.range(-4, 4), w = r.range(1, 3), d = r.range(1, 4);
            c.world.fill(px - w - 1, floorY - d - 1, pz - w - 1, px + w + 1, floorY, pz + w + 1, States.id("stone"), 0);
            c.world.fill(px - w, floorY - d, pz - w, px + w, floorY + r.range(-1, 1), pz + w, States.id(lava ? "lava" : "water"), 0);
            if (!lava && r.chance(0.4)) {
                c.world.fill(px, floorY - d, pz, px, floorY, pz, States.id("bubble_column[drag=" + r.chance(0.5) + "]"), 0);
            }
        }
        if (r.chance(0.2)) {
            // Flowing water down a step.
            int fx = ox + r.range(-5, 5), fz = oz + r.range(-5, 5);
            c.world.fill(fx, floorY + 1, fz, fx, floorY + 1, fz, States.id("stone"), 0);
            c.world.fill(fx, floorY + 2, fz, fx, floorY + 2, fz, States.id("water"), 0);
            for (int i = 1; i <= r.range(2, 6); i++) {
                int[] dir = {(i & 1) == 0 ? 0 : 1, 0};
                c.world.fill(fx + i, floorY + 1, fz + dir[0], fx + i, floorY + 1, fz + dir[0], States.id("water[level=" + Math.min(7, i) + "]"), 0);
            }
        }
        if (r.chance(0.3)) {
            // Walls around part of the area.
            String wall = r.pick(new String[] {"stone", "glass", "oak_planks", "smooth_stone_slab", "oak_fence", "cobweb", "slime_block"});
            int wx = ox + (r.chance(0.5) ? size : -size), h = r.range(1, 6);
            c.world.fill(wx, floorY + 1, oz - size, wx, floorY + h, oz + size, randomState(r, wall), 0);
        }
        if (r.chance(0.15)) {
            int cy = floorY + r.range(4, 9);
            c.world.fill(ox - size, cy, oz - size, ox + size, cy, oz + size, randomState(r, r.pick(new String[] {"stone", "slime_block", "glass"})), 0);
        }
        // The entity.
        c.x = ox + 0.5 + between(r, -3, 3);
        c.z = oz + 0.5 + between(r, -3, 3);
        c.y = floorY + 1 + between(r, 0, 6);
        if (r.chance(0.1)) {
            // Exactly on a block surface or a block boundary.
            c.y = floorY + 1 + r.range(0, 3);
            c.x = ox + r.range(-3, 3) + (r.chance(0.5) ? 0.5 : 0.0);
        }
        c.yaw = (float) between(r, -180, 180);
        c.pitch = (float) between(r, -90, 90);
        double speed;
        if (thrown(kind)) {
            speed = between(r, 0.0, 1.6);
        } else if (arrow(kind)) {
            speed = between(r, 0.0, 3.2);
        } else if (hurting(kind)) {
            speed = between(r, 0.0, 1.5);
            if (!kind.equals("wind_charge") && r.chance(0.3)) {
                c.accel = r.pick(new Double[] {0.0, 0.05, 0.1, 0.2});
            }
            c.dangerous = kind.equals("wither_skull") && r.chance(0.4);
        } else if (kind.equals("fishing_bobber")) {
            speed = between(r, 0.0, 1.0);
            c.ownerNear = true;
        } else if (kind.equals("falling_block")) {
            speed = between(r, 0.0, 0.3);
            c.block = r.pick(new String[] {"sand", "gravel", "red_sand", "anvil", "pointed_dripstone", "white_concrete_powder"});
        } else {
            speed = between(r, 0.0, 0.6);
            c.fuse = r.range(10, 120);
        }
        double yaw = between(r, 0, 2 * Math.PI), pitch = between(r, -1.2, 1.2);
        c.vx = Math.cos(yaw) * Math.cos(pitch) * speed;
        c.vz = Math.sin(yaw) * Math.cos(pitch) * speed;
        c.vy = Math.sin(pitch) * speed;
        if (kind.equals("item")) {
            c.item = r.chance(0.5) ? "netherite_ingot" : r.pick(new String[] {"stone", "diamond", "oak_boat", "tnt"});
            if (server && usedLava) {
                c.item = "netherite_ingot";
            }
        }
        if (r.chance(0.15)) {
            c.onGround = true;
        }
        if (r.chance(0.15)) {
            c.fallDistance = between(r, 0, 8);
        }
        c.id = ENTITY_ID + r.range(0, 3);
        c.desc = "random " + kind + " at " + ox + "," + oz;
        if (usedLava && kind.equals("experience_orb") && Compat.syncedOrbRandom()) {
            // 26.4: an orb's jump in lava draws from a random seeded by the UUID and the game time, so
            // the case fixes and records both (like orb_lava). Not drawn from r: the case stays the same.
            c.uuidLsb = (seed * 0x9E3779B97F4A7C15L + index) ^ 0x5DEECE66DL;
            c.gameTime0 = 1000L + index;
        }
        return c;
    }

    // ------------------------------------------------------------------------------------------
    // Launch velocities (Projectile.shootFromRotation and LivingEntity.createItemStackToDrop)

    /**
     * Per line: a projectile shot by the run's player through the real {@code shootFromRotation}
     * (the player's rotation, known movement = its delta movement, on-ground flag): the resulting
     * delta movement with no spread ({@code uncertainty} 0) and with spread from a seeded projectile
     * random; and item drops through the real {@code createItemStackToDrop} with a seeded player random.
     */
    static void launches(long seed, int count, Consumer<String> sink) {
        Harness.init();
        Case base = flat("launch", "snowball").at(0.5, 70, 0.5);
        Scenario sc = base.world;
        sc.gameMode = Scenario.GameMode.CREATIVE;
        sc.spawn(0.5, 64, 0.5, 0, 0);
        Harness.Run run = new Harness.Run(sc);
        Rng r = new Rng(seed);
        String[] kinds = {"snowball", "egg", "ender_pearl", "experience_bottle", "splash_potion", "wind_charge", "arrow", "trident"};
        for (int i = 0; i < count; i++) {
            float yaw = (float) between(r, -720, 720), pitch = (float) between(r, -90, 90);
            if (i % 10 == 0) {
                pitch = r.pick(new Float[] {-90.0f, 90.0f, 0.0f});
            }
            float offset = r.pick(new Float[] {0.0f, -20.0f, 0.0f});
            float power = (float) between(r, 0.1, 3.2);
            float uncertainty = r.pick(new Float[] {1.0f, 0.0f, 1.0f, 14.0f - 3.0f});
            double mx = between(r, -0.6, 0.6), my = between(r, -0.8, 0.5), mz = between(r, -0.6, 0.6);
            boolean onGround = r.chance(0.5);
            long rseed = r.nextLong();
            String kind = r.pick(kinds);
            run.player.setYRot(yaw);
            run.player.setXRot(pitch);
            run.player.setDeltaMovement(mx, my, mz);
            run.player.setOnGround(onGround);
            Projectile p = (Projectile) Reg.entity(kind).create(run.level, EntitySpawnReason.COMMAND);
            Reflect.set(Entity.class, p, "random", RandomSource.create(rseed));
            p.shootFromRotation(run.player, pitch, yaw, offset, power, 0.0f);
            Vec3 exact = p.getDeltaMovement();
            float pyaw = p.getYRot(), ppitch = p.getXRot();
            Reflect.set(Entity.class, p, "random", RandomSource.create(rseed));
            p.shootFromRotation(run.player, pitch, yaw, offset, power, uncertainty);
            Vec3 spread = p.getDeltaMovement();
            Json j = new Json().beginObject();
            j.field("type", "launch").field("kind", kind);
            j.fieldF32("yaw", yaw).fieldF32("pitch", pitch).fieldF32("offset", offset).fieldF32("power", power)
                    .fieldF32("uncertainty", uncertainty);
            j.key("shooter_motion").beginArray().f64(mx).f64(my).f64(mz).endArray();
            j.field("on_ground", onGround).field("random_seed", rseed);
            j.key("vel").beginArray().f64(exact.x).f64(exact.y).f64(exact.z).endArray();
            j.fieldF32("rot_yaw", pyaw).fieldF32("rot_pitch", ppitch);
            j.key("vel_spread").beginArray().f64(spread.x).f64(spread.y).f64(spread.z).endArray();
            sink.accept(j.endObject().toString());
        }
        for (int i = 0; i < count; i++) {
            float yaw = (float) between(r, -720, 720), pitch = (float) between(r, -90, 90);
            long rseed = r.nextLong();
            boolean randomly = i % 4 == 3;
            run.player.setYRot(yaw);
            run.player.setXRot(pitch);
            Reflect.set(Entity.class, run.player, "random", RandomSource.create(rseed));
            ItemEntity it;
            try {
                Method drop = net.minecraft.world.entity.LivingEntity.class.getDeclaredMethod("createItemStackToDrop", ItemStack.class,
                        boolean.class, boolean.class);
                drop.setAccessible(true);
                it = (ItemEntity) drop.invoke(run.player, new ItemStack(Reg.item("stone")), randomly, true);
            } catch (ReflectiveOperationException ex) {
                throw new IllegalStateException(ex);
            }
            Json j = new Json().beginObject();
            j.field("type", "drop").fieldF32("yaw", yaw).fieldF32("pitch", pitch).field("randomly", randomly).field("random_seed", rseed);
            j.key("pos").beginArray().f64(it.getX()).f64(it.getY()).f64(it.getZ()).endArray();
            Vec3 v = it.getDeltaMovement();
            j.key("vel").beginArray().f64(v.x).f64(v.y).f64(v.z).endArray();
            j.key("player_pos").beginArray().f64(run.player.getX()).f64(run.player.getY()).f64(run.player.getZ()).endArray();
            j.fieldF32("eye_height", run.player.getEyeHeight());
            sink.accept(j.endObject().toString());
        }
        Reflect.set(Entity.class, run.player, "random", RandomSource.create(0L));
        Harness.releaseKeys();
    }

    // ------------------------------------------------------------------------------------------
    // Fishing (added for ghast 0.5.4): the bite and the hooked entity on the client

    /**
     * The fishing extras of a case, applied before each tick the way the client's packet handlers
     * apply them: the level's game time ({@code setTimeFromServer}: the bobber seeds its synchronized
     * random from the UUID and the game time at the start of its tick), the synced {@code DATA_BITING}
     * and {@code DATA_HOOKED_ENTITY} through {@code assignValues} (so {@code onSyncedDataUpdated} runs:
     * the bite's jerk, {@code hookedIn}), and an armor stand the bobber is hooked to, moved by a random
     * walk each tick and discarded at {@code unhookAt}. The tick record gets a {@code "pre"} object:
     * {@code game_time}, {@code biting} when it changed, {@code hook} (the stand's position and box
     * height, or {@code removed}) while hooked.
     */
    private static final class Fishing {
        static final int STAND_ID = 200;
        final Case c;
        final ClientLevel level;
        final Entity bobber;
        final Rng walk;
        Entity stand;

        Fishing(Case c, ClientLevel level, Entity bobber) {
            this.c = c;
            this.level = level;
            this.bobber = bobber;
            this.walk = new Rng(c.hookSeed);
            level.setTimeFromServer(c.gameTime0);
        }

        @SuppressWarnings("unchecked")
        private void assign(String field, Object value) {
            net.minecraft.network.syncher.EntityDataAccessor<Object> a =
                    (net.minecraft.network.syncher.EntityDataAccessor<Object>) Reflect.get(FishingHook.class, null, field);
            bobber.getEntityData().assignValues(List.of(net.minecraft.network.syncher.SynchedEntityData.DataValue.create(a, value)));
        }

        String before(int t) {
            long gt = c.gameTime0 + t;
            level.setTimeFromServer(gt);
            Json j = new Json().beginObject();
            j.field("game_time", gt);
            Boolean b = c.bites.get(t);
            if (b != null) {
                assign("DATA_BITING", b);
                j.field("biting", b);
            }
            if (t == c.hookAt) {
                stand = Reg.entity("armor_stand").create(level, EntitySpawnReason.COMMAND);
                stand.setId(STAND_ID);
                stand.snapTo(bobber.getX() + 0.3, bobber.getY() - 0.5, bobber.getZ() + 0.2, 0, 0);
                level.addEntity(stand);
                assign("DATA_HOOKED_ENTITY", STAND_ID + 1);
            }
            if (stand != null) {
                if (t == c.unhookAt) {
                    stand.discard();
                    stand = null;
                    j.key("hook").beginObject().field("removed", true).endObject();
                } else {
                    if (t > c.hookAt) {
                        stand.setPos(stand.getX() + walk.nextDouble() * 0.6 - 0.3, stand.getY() + walk.nextDouble() * 0.2 - 0.1,
                                stand.getZ() + walk.nextDouble() * 0.6 - 0.3);
                    }
                    j.key("hook").beginObject();
                    hex3(j, "pos", stand.getX(), stand.getY(), stand.getZ());
                    j.key("height").value(String.format("%08x", Float.floatToRawIntBits(stand.getBbHeight()) & 0xffffffffL));
                    j.field("removed", false);
                    j.endObject();
                }
            }
            return j.endObject().toString();
        }
    }

    /** A client bobber case with an owner, a UUID and a game time. */
    private static Case bobber(Case c, long seed, long uuidLsb, long gameTime) {
        c.ownerNear = true;
        c.seed = seed;
        c.uuidLsb = uuidLsb;
        c.gameTime0 = gameTime;
        return c;
    }

    static List<Case> fishingHand() {
        Harness.init();
        List<Case> l = new ArrayList<>();
        Case bite = bobber(pool("fish_bite", "fishing_bobber", "water").at(0.5, 64.6, 0.5).vel(0.1, -0.1, 0.05).ticks(80),
                7, 0x3C6EF372FE94F82BL, 123456L).desc("bobbing; bites before ticks 20 and 55, the fish gets away before 45");
        bite.bites.put(20, true);
        bite.bites.put(45, false);
        bite.bites.put(55, true);
        l.add(bite);
        Case early = bobber(pool("fish_bite_flying", "fishing_bobber", "water").at(0.5, 67, 0.5).vel(0.2, 0.1, 0.1).ticks(50),
                11, -0x61C8864680B583EBL, 9_000_000_000L).desc("the bite flag while still flying, then into the water");
        early.bites.put(3, true);
        l.add(early);
        Case hook = bobber(flat("fish_hooked", "fishing_bobber").at(0.5, 66, 0.5).vel(0.3, 0.2, 0.1).ticks(45),
                3, 0x1234_5678_9ABC_DEF0L, 77L).desc("hooked to an armor stand while flying; the stand walks, then is removed");
        hook.hookAt = 4;
        hook.unhookAt = 25;
        hook.hookSeed = 5;
        l.add(hook);
        Case hookBob = bobber(pool("fish_hooked_bobbing", "fishing_bobber", "water").at(0.5, 64.6, 0.5).vel(0.0, -0.05, 0.0).ticks(50),
                9, 42L, 1000L).desc("hooked while bobbing (the state stays BOBBING), bites, the stand is removed");
        hookBob.hookAt = 15;
        hookBob.unhookAt = 35;
        hookBob.hookSeed = 6;
        hookBob.bites.put(20, true);
        l.add(hookBob);
        return l;
    }

    /** Seeded random fishing cases: a pool or open ground, random bite toggles, a random hook schedule. */
    static Case fishingFuzz(long seed, int index, int ticks) {
        Harness.init();
        Rng r = new Rng(seed * 0x9E3779B97F4A7C15L + index + 77);
        r.nextLong();
        boolean water = r.chance(0.7);
        String name = "fish_s" + seed + "_" + index;
        Case c = water ? pool(name, "fishing_bobber", "water") : flat(name, "fishing_bobber");
        c.at(r.nextDouble() * 4 - 2, FLOOR_Y + 0.6 + r.nextDouble() * 3, r.nextDouble() * 4 - 2)
                .vel(r.nextDouble() * 0.6 - 0.3, r.nextDouble() * 0.5 - 0.2, r.nextDouble() * 0.6 - 0.3).ticks(ticks);
        bobber(c, r.nextLong(), r.nextLong(), r.nextLong() >>> 20);
        int toggles = r.nextInt(4);
        boolean on = false;
        for (int k = 0; k < toggles; k++) {
            on = !on;
            // Not before tick 2: the synchronized random is seeded at the start of the bobber's
            // first tick, a bite flag before it draws from an unseeded random (not reproducible).
            c.bites.put(Math.max(2, 1 + r.nextInt(ticks)), on);
        }
        if (r.chance(0.5)) {
            c.hookAt = 1 + r.nextInt(ticks);
            c.unhookAt = r.chance(0.6) ? c.hookAt + 1 + r.nextInt(ticks) : -1;
            c.hookSeed = r.nextLong();
        }
        return c;
    }

    static final int FISHING_COUNT = 40;
    static final int FISHING_TICKS = 60;

    static void fishingGolden(Consumer<String> sink) {
        for (Case c : fishingHand()) {
            run(c, sink);
        }
        for (int i = 0; i < FISHING_COUNT; i++) {
            run(fishingFuzz(1, i, FISHING_TICKS), sink);
        }
    }

    // ------------------------------------------------------------------------------------------
    // Files and commands

    static final long GOLDEN_SEED = 1;
    static final int GOLDEN_COUNT = 40;
    static final int GOLDEN_TICKS = 40;

    static void golden(Consumer<String> sink) {
        for (Case c : hand()) {
            run(c, sink);
        }
        for (int i = 0; i < GOLDEN_COUNT; i++) {
            run(fuzz(GOLDEN_SEED, i, GOLDEN_TICKS), sink);
        }
        // Appended after the fuzz so the older records stay where they were.
        for (Case c : unstuck()) {
            run(c, sink);
        }
        for (Case c : bordered()) {
            run(c, sink);
        }
    }

    /**
     * Projectiles crossing a small world border (appended last): a move from inside to outside the
     * border ends at the border ({@code clipIncludingBorder}: a block hit at the border's face); from
     * outside nothing stops it. Arrows, a trident, a snowball, an egg and a fireball, square and
     * off-centre borders.
     */
    static List<Case> bordered() {
        List<Case> l = new ArrayList<>();
        l.add(border(flat("border_arrow_x", "arrow").at(0.5, 66.5, 0.5).vel(1.6, 0.05, 0.1).ticks(40), 0.0, 0.0, 10.0)
                .desc("an arrow flies +x through a border of size 10"));
        l.add(border(flat("border_arrow_corner", "arrow").at(1.2, 66.5, 1.7).vel(1.3, 0.2, 1.1).ticks(40), 0.0, 0.0, 10.0)
                .desc("an arrow flies at the border's corner"));
        l.add(border(flat("border_arrow_from_outside", "arrow").at(8.5, 66.5, 0.5).vel(-1.5, 0.1, 0.05).ticks(30), 0.0, 0.0, 10.0)
                .desc("an arrow from outside flies in through the border (not stopped)"));
        l.add(border(flat("border_trident_z", "trident").at(0.5, 66.5, 0.5).vel(0.1, 0.1, -2.2).ticks(30), 0.0, 0.0, 10.0)
                .desc("a trident flies -z through the border"));
        l.add(border(flat("border_snowball_offset", "snowball").at(2.0, 66.5, -1.0).vel(1.2, 0.3, -0.9).ticks(30), 2.25, -1.75, 8.5)
                .desc("a snowball through an off-centre border of size 8.5"));
        l.add(border(flat("border_egg_down", "egg").at(3.9, 70.5, 0.5).vel(0.4, -0.2, 0.0).ticks(30), 0.0, 0.0, 9.0)
                .desc("an egg arcs slowly over the border's edge"));
        l.add(border(flat("border_fireball_x", "fireball").at(0.5, 66.5, 0.5).vel(0.3, 0.0, 0.05).ticks(40), 0.0, 0.0, 10.0)
                .desc("a fireball accelerates through the border"));
        Case bob = border(flat("border_bobber_x", "fishing_bobber").at(0.5, 66.0, 0.5).vel(1.4, 0.2, 0.1).ticks(30), 0.0, 0.0, 10.0)
                .desc("a bobber cast at the border");
        bob.ownerNear = true;
        l.add(bob);
        List<Case> out = new ArrayList<>();
        long seed = 2001;
        for (Case c : l) {
            c.seed = seed++;
            out.add(c.copy(false));
            out.add(c.copy(true));
        }
        return out;
    }

    private static Case border(Case c, double x, double z, double size) {
        c.borderX = x;
        c.borderZ = z;
        c.borderSize = size;
        return c;
    }

    /**
     * Arrows stuck in a block that is then removed (vanilla: no longer stuck once its block's state
     * changed and nothing else is within its grown box, so it falls with its motion scaled by three
     * random factors): into a wall, a floor and a ceiling, then into lone blocks, the block set to
     * air after a few ticks or long after it stuck.
     */
    static List<Case> unstuck() {
        List<Case> l = new ArrayList<>();
        for (int n : new int[] {5, 10, 25}) {
            Case wall = flat("arrow_unstuck_wall_" + n, "arrow").at(0.5, 65.5, 0.5).vel(1.5, 0.1, 0.2)
                    .fill(4, 64, -2, 4, 67, 2, "stone").ticks(n + 30).desc("into a wall, its block removed at tick " + n);
            wall.airAt.add(new int[] {n, 4, 65, 0});
            l.add(wall);
            Case floor = flat("arrow_unstuck_floor_" + n, "arrow").at(0.5, 67.5, 0.5).vel(0.6, -1.2, 0.3)
                    .fill(-3, 64, -3, 4, 64, 3, "oak_planks").ticks(n + 30).desc("into a raised floor, its block removed at tick " + n);
            floor.airAt.add(new int[] {n, 1, 64, 1});
            l.add(floor);
            Case ceiling = flat("arrow_unstuck_ceiling_" + n, "arrow").at(0.5, 64.5, 0.5).vel(0.2, 1.4, -0.1)
                    .fill(-3, 68, -3, 3, 68, 3, "stone").ticks(n + 40).desc("up into a ceiling, its block removed at tick " + n);
            ceiling.airAt.add(new int[] {n, 1, 68, 0});
            l.add(ceiling);
            Case lw = flat("arrow_unstuck_lone_wall_" + n, "arrow").at(0.5, 65.5, 0.5).vel(1.5, 0.1, 0.2)
                    .fill(4, 65, 0, 4, 65, 0, "stone").ticks(n + 30).desc("into a lone block, removed at tick " + n);
            lw.airAt.add(new int[] {n, 4, 65, 0});
            l.add(lw);
            Case lf = flat("arrow_unstuck_lone_top_" + n, "arrow").at(0.5, 67.5, 0.5).vel(0.6, -1.2, 0.3)
                    .fill(1, 64, 1, 1, 64, 1, "oak_planks").ticks(n + 30).desc("down into a lone block's top, removed at tick " + n);
            lf.airAt.add(new int[] {n, 1, 64, 1});
            l.add(lf);
            Case lc = flat("arrow_unstuck_lone_bottom_" + n, "arrow").at(0.5, 64.5, 0.5).vel(0.2, 1.4, -0.1)
                    .fill(1, 68, 0, 1, 68, 0, "stone").ticks(n + 40).desc("up into a lone block's bottom, removed at tick " + n);
            lc.airAt.add(new int[] {n, 1, 68, 0});
            l.add(lc);
        }
        List<Case> out = new ArrayList<>();
        long seed = 1001;
        for (Case c : l) {
            c.seed = seed++;
            out.add(c.copy(false));
            out.add(c.copy(true));
        }
        return out;
    }

    static void writeGolden(Path dir) throws IOException {
        Io.write(dir.resolve("projectiles.jsonl.gz"), Projectiles::golden);
        Io.write(dir.resolve("projectile_launch.jsonl.gz"), sink -> launches(1, 200, sink));
        Io.write(dir.resolve("fishing.jsonl.gz"), Projectiles::fishingGolden);
    }

    /** {@code projectiles}, {@code projectiles-fuzz}, {@code projectile-launch}; false for other commands. */
    static boolean command(String cmd, Io.Args a, Path golden) throws IOException {
        switch (cmd) {
            case "projectiles" -> {
                String only = a.str("--only", null);
                Io.write(a.path("--out", golden.resolve("projectiles.jsonl.gz")), sink -> {
                    if (only == null) {
                        golden(sink);
                    } else {
                        for (Case c : hand()) {
                            if (c.name.startsWith(only)) {
                                run(c, sink);
                            }
                        }
                    }
                });
                return true;
            }
            case "projectiles-fuzz" -> {
                long seed = a.lng("--seed", 2);
                int count = (int) a.lng("--count", 1000);
                int ticks = (int) a.lng("--ticks", 100);
                Path out = a.path("--out", Path.of("cache", Main.VERSION, "fuzz-projectiles", "projectiles_s" + seed + ".jsonl.gz"));
                Io.write(out, sink -> {
                    for (int i = 0; i < count; i++) {
                        run(fuzz(seed, i, ticks), sink);
                    }
                });
                return true;
            }
            case "fishing" -> {
                Io.write(a.path("--out", golden.resolve("fishing.jsonl.gz")), Projectiles::fishingGolden);
                return true;
            }
            case "fishing-fuzz" -> {
                long seed = a.lng("--seed", 2);
                int count = (int) a.lng("--count", 1000);
                int ticks = (int) a.lng("--ticks", 100);
                Path out = a.path("--out", Path.of("cache", Main.VERSION, "fuzz-fishing", "fishing_s" + seed + ".jsonl.gz"));
                Io.write(out, sink -> {
                    for (int i = 0; i < count; i++) {
                        run(fishingFuzz(seed, i, ticks), sink);
                    }
                });
                return true;
            }
            case "projectile-launch" -> {
                Io.write(a.path("--out", golden.resolve("projectile_launch.jsonl.gz")), sink -> launches(a.lng("--seed", 1), (int) a.lng("--count", 200), sink));
                return true;
            }
            default -> {
                return false;
            }
        }
    }
}
