package ghast.oracle.v1_16_5;

import ghast.oracle.Io;
import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import net.minecraft.block.Block;
import net.minecraft.client.network.ClientPlayNetworkHandler;
import net.minecraft.client.render.WorldRenderer;
import net.minecraft.client.world.ClientWorld;
import net.minecraft.entity.Entity;
import net.minecraft.entity.EntityType;
import net.minecraft.entity.ExperienceOrbEntity;
import net.minecraft.entity.FallingBlockEntity;
import net.minecraft.entity.ItemEntity;
import net.minecraft.entity.TntEntity;
import net.minecraft.entity.effect.StatusEffectInstance;
import net.minecraft.entity.effect.StatusEffects;
import net.minecraft.entity.player.PlayerEntity;
import net.minecraft.entity.projectile.ArrowEntity;
import net.minecraft.entity.projectile.ExplosiveProjectileEntity;
import net.minecraft.entity.projectile.FishingBobberEntity;
import net.minecraft.entity.projectile.PersistentProjectileEntity;
import net.minecraft.entity.projectile.ProjectileEntity;
import net.minecraft.entity.projectile.SpectralArrowEntity;
import net.minecraft.entity.projectile.TridentEntity;
import net.minecraft.entity.projectile.WitherSkullEntity;
import net.minecraft.entity.projectile.thrown.EggEntity;
import net.minecraft.entity.projectile.thrown.EnderPearlEntity;
import net.minecraft.entity.projectile.thrown.ExperienceBottleEntity;
import net.minecraft.entity.projectile.thrown.PotionEntity;
import net.minecraft.entity.projectile.thrown.SnowballEntity;
import net.minecraft.item.Item;
import net.minecraft.item.ItemStack;
import net.minecraft.item.Items;
import net.minecraft.potion.PotionUtil;
import net.minecraft.potion.Potions;
import net.minecraft.util.Identifier;
import net.minecraft.util.hit.BlockHitResult;
import net.minecraft.util.hit.HitResult;
import net.minecraft.util.math.Box;
import net.minecraft.util.math.Vec3d;
import net.minecraft.util.profiler.DummyProfiler;
import net.minecraft.util.registry.Registry;
import net.minecraft.util.registry.RegistryKey;
import net.minecraft.world.RaycastContext;
import net.minecraft.world.World;
import net.minecraft.world.dimension.DimensionType;

import java.io.IOException;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Random;
import java.util.function.Consumer;

/**
 * Projectiles and other non-living moving entities of the 1.16.5 client and server (the legacy
 * counterpart of the modern {@code Projectiles}; same structure as the 1.8.9 / 1.12.2 ones): thrown
 * items, arrows (plain, tipped, spectral), tridents, fireballs, dragon fireballs and wither skulls, the
 * fishing bobber, item entities, experience orbs, primed TNT and falling blocks. Each case builds a
 * world with the real harness ({@link Harness.Run}: real chunk data, real {@code ClientWorld}), creates
 * the REAL entity with the constructor the client's spawn packet handler uses, adds it under its id and
 * ticks it with the world's own {@code ClientWorld.tickEntity} (previous position / rotation,
 * {@code age++}, {@code tick()}, chunk bookkeeping). The player of the run is a spectator far above (or
 * a bobber's owner nearby) and is never ticked.
 *
 * <p>Sides. {@code "side":"client"} is the real client; {@code "side":"server"} runs the same code with
 * the final field {@code World.isClient} set to {@code false}. The {@code ServerWorld} cast these
 * entities reach is the bobber's bite logic in water: a server bobber's case ends before that tick.
 *
 * <p>Schema: oracle/README.md, "Legacy projectiles". Every case's entity random is a
 * {@code java.util.Random} seeded with the case's {@code random_seed}.
 */
final class Projectiles {
    private Projectiles() {}

    static final int ENTITY_ID = 100;
    static final int FLOOR_Y = 63;
    /** Idle scenario ticks: they only size the loaded area (Harness: radius 2 + ticks / 12 chunks). */
    static final int LOAD_TICKS = 60;

    /** A client world whose ray casts report their result ({@link Harness#recordClips}). */
    static final class RecordingWorld extends ClientWorld {
        RecordingWorld(ClientPlayNetworkHandler net, ClientWorld.Properties props, RegistryKey<World> key, DimensionType type, int loadDistance,
                WorldRenderer renderer) {
            super(net, props, key, type, loadDistance, () -> DummyProfiler.INSTANCE, renderer, false, 0L);
        }

        @Override
        public BlockHitResult raycast(RaycastContext context) {
            BlockHitResult r = super.raycast(context);
            lastClip = r;
            return r;
        }
    }

    private static BlockHitResult lastClip;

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
        /** Fireballs: the acceleration vector ({@code powerX/Y/Z}); null: 0.1 along the motion. */
        double[] power;
        boolean dangerous;
        String item;
        int fuse = 80;
        String block = "sand";
        boolean blockAtStart;
        boolean onGround;
        float fallDistance;
        boolean noGravity;
        /** Blocks set to air during the case: {tick, x, y, z} (before that tick's entity tick). */
        final List<int[]> airAt = new ArrayList<>();
        /** Fishing cases ({@code fishing.jsonl.gz}, added for ghast 0.5.4): the bobber's UUID (least
         *  significant bits; null: not a fishing case) and the world's time at tick 0. */
        Long uuidLsb;
        long gameTime0;
        /** Fishing cases: the ticks before which the synced {@code CAUGHT_FISH} changes, and its value. */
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
            c.power = power;
            c.dangerous = dangerous;
            c.item = item;
            c.fuse = fuse;
            c.block = block;
            c.blockAtStart = blockAtStart;
            c.onGround = onGround;
            c.fallDistance = fallDistance;
            c.noGravity = noGravity;
            c.airAt.addAll(airAt);
            return c;
        }
    }

    // ------------------------------------------------------------------------------------------
    // Kinds

    static final String[] THROWN = {"snowball", "egg", "ender_pearl", "experience_bottle", "splash_potion", "lingering_potion"};
    static final String[] ARROWS = {"arrow", "tipped_arrow", "spectral_arrow", "trident"};
    static final String[] HURTING = {"small_fireball", "fireball", "dragon_fireball", "wither_skull"};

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

    // ------------------------------------------------------------------------------------------
    // Running one case

    static void run(Case c, Consumer<String> sink) {
        Harness.init();
        Scenario sc = c.world;
        sc.outside = Scenario.Outside.AIR;
        int ox = (int) Math.floor(c.x), oz = (int) Math.floor(c.z);
        boolean owner = c.kind.equals("fishing_bobber");
        if (owner) {
            // A bobber always has its owner (it removes itself without one).
            sc.gameMode = Scenario.GameMode.CREATIVE;
            sc.spawn(ox + 0.5, FLOOR_Y + 12, oz + 20.5, 0, 0);
        } else {
            sc.gameMode = Scenario.GameMode.SPECTATOR;
            sc.spawn(ox + 0.5, 300, oz + 0.5, 0, 0);
        }
        sc.flying = true;
        sc.ticks.clear();
        for (int i = 0; i < LOAD_TICKS; i++) {
            sc.ticks.add(new Scenario.Tick(0, 0, 0, List.of()));
        }
        if (c.kind.equals("falling_block") && c.blockAtStart) {
            int bx = (int) Math.floor(c.x), by = (int) Math.floor(c.y), bz = (int) Math.floor(c.z);
            sc.fill(bx, by, bz, bx, by, bz, States.id(c.block), 0);
        }
        Harness.recordClips = true;
        Harness.Run run;
        try {
            run = new Harness.Run(sc);
        } finally {
            Harness.recordClips = false;
        }
        ClientWorld world = run.world;
        if (owner) {
            run.player.inventory.main.set(run.player.inventory.selectedSlot, new ItemStack(Items.FISHING_ROD));
        }
        Entity e = create(c, run);
        if (c.server) {
            Reflect.set(World.class, world, "isClient", false);
        }
        try {
            Fishing f = c.uuidLsb != null ? new Fishing(c, world, e) : null;
            sink.accept(header(c, run, e));
            sink.accept(record(0, e, null));
            for (int t = 1; t <= c.ticks; t++) {
                if (!loaded(run, e) || nearPlayer(run, e)) {
                    break;
                }
                String pre = f != null ? f.before(t) : null;
                lastClip = null;
                StringBuilder set = new StringBuilder();
                for (int[] a : c.airAt) {
                    if (a[0] == t) {
                        // The block is removed (broken, or the server's block update): the world's
                        // own setBlockState with neighbour updates.
                        world.setBlockState(new net.minecraft.util.math.BlockPos(a[1], a[2], a[3]),
                                net.minecraft.block.Blocks.AIR.getDefaultState(), 3);
                        set.append(set.length() == 0 ? "" : ",").append('[').append(a[1]).append(',').append(a[2]).append(',')
                                .append(a[3]).append(',').append(a[1]).append(',').append(a[2]).append(',').append(a[3])
                                .append(",0,0]");
                    }
                }
                try {
                    world.tickEntity(e);
                } catch (ClassCastException | net.minecraft.util.crash.CrashException ex) {
                    // A server tick that reaches a ServerWorld-only branch casts the world: a bobber's bite
                    // timers in water, the particles of a bubble column's surface. That tick is not covered
                    // (the case ends before it); everything such a branch does is particles or bite logic.
                    if (c.server && serverCast(ex)) {
                        break;
                    }
                    throw ex;
                }
                if (f == null && e instanceof FishingBobberEntity b && b.getHookedEntity() != null) {
                    break;
                }
                BlockHitResult hit = lastClip != null && lastClip.getType() == HitResult.Type.BLOCK ? lastClip : null;
                String rec = record(t, e, hit);
                if (pre != null) {
                    // Splice: {...tick record...} + "pre": {...what happened before the tick...}
                    rec = rec.substring(0, rec.length() - 1) + ",\"pre\":" + pre + "}";
                }
                if (set.length() > 0) {
                    // The fills (header format) applied before this tick.
                    rec = rec.substring(0, rec.length() - 1) + ",\"set_blocks\":[" + set + "]}";
                }
                sink.accept(rec);
                if (e.removed) {
                    break;
                }
            }
        } finally {
            Reflect.set(World.class, world, "isClient", true);
            Harness.releaseKeys();
        }
    }

    /** The exception (or its cause) is a cast to {@code ServerWorld}. */
    private static boolean serverCast(Throwable t) {
        for (; t != null; t = t.getCause()) {
            if (t instanceof ClassCastException && t.getMessage() != null && t.getMessage().contains("ServerWorld")) {
                return true;
            }
        }
        return false;
    }

    private static boolean loaded(Harness.Run run, Entity e) {
        int cx = (int) Math.floor(e.getX()) >> 4, cz = (int) Math.floor(e.getZ()) >> 4;
        for (int[] r : run.loadedRects) {
            if (cx >= r[0] && cx <= r[2] && cz >= r[1] && cz <= r[3]) {
                return true;
            }
        }
        return false;
    }

    private static boolean nearPlayer(Harness.Run run, Entity e) {
        Box p = run.player.getBoundingBox().expand(3.0);
        return p.intersects(e.getBoundingBox());
    }

    private static ItemStack potion(Item item) {
        return PotionUtil.setPotion(new ItemStack(item), Potions.POISON);
    }

    /** The entity as the client's spawn handler builds it, then the case's state. */
    private static Entity create(Case c, Harness.Run run) {
        ClientWorld w = run.world;
        Entity e = switch (c.kind) {
            case "snowball" -> new SnowballEntity(w, c.x, c.y, c.z);
            case "egg" -> new EggEntity(w, c.x, c.y, c.z);
            case "ender_pearl" -> new EnderPearlEntity(w, c.x, c.y, c.z);
            case "experience_bottle" -> new ExperienceBottleEntity(w, c.x, c.y, c.z);
            case "splash_potion", "lingering_potion" -> {
                PotionEntity p = new PotionEntity(w, c.x, c.y, c.z);
                p.setItem(potion(c.kind.equals("splash_potion") ? Items.SPLASH_POTION : Items.LINGERING_POTION));
                yield p;
            }
            case "arrow" -> new ArrowEntity(w, c.x, c.y, c.z);
            case "tipped_arrow" -> {
                ArrowEntity a = new ArrowEntity(w, c.x, c.y, c.z);
                a.addEffect(new StatusEffectInstance(StatusEffects.POISON, 100));
                yield a;
            }
            case "spectral_arrow" -> new SpectralArrowEntity(w, c.x, c.y, c.z);
            case "trident" -> new TridentEntity(w, c.x, c.y, c.z);
            case "small_fireball" -> EntityType.SMALL_FIREBALL.create(w);
            case "fireball" -> EntityType.FIREBALL.create(w);
            case "dragon_fireball" -> EntityType.DRAGON_FIREBALL.create(w);
            case "wither_skull" -> EntityType.WITHER_SKULL.create(w);
            case "fishing_bobber" -> new FishingBobberEntity(w, run.player, c.x, c.y, c.z);
            case "item" -> new ItemEntity(w, c.x, c.y, c.z, new ItemStack(item(c.item)));
            case "experience_orb" -> new ExperienceOrbEntity(w, c.x, c.y, c.z, 1);
            case "tnt" -> new TntEntity(w, c.x, c.y, c.z, null);
            case "falling_block" -> new FallingBlockEntity(w, c.x, c.y, c.z, States.byId(States.id(c.block)));
            default -> throw new IllegalArgumentException(c.kind);
        };
        e.setEntityId(c.id);
        if (c.uuidLsb != null) {
            e.setUuid(new java.util.UUID(0x6A1A5700F15E4000L, c.uuidLsb));
        }
        Reflect.set(Entity.class, e, "random", new Random(c.seed));
        e.refreshPositionAndAngles(c.x, c.y, c.z, c.yaw, c.pitch);
        e.setVelocity(c.vx, c.vy, c.vz);
        e.setOnGround(c.onGround);
        e.fallDistance = c.fallDistance;
        if (c.noGravity) {
            e.setNoGravity(true);
        }
        if (e instanceof ExplosiveProjectileEntity h) {
            double[] p = power(c);
            h.powerX = p[0];
            h.powerY = p[1];
            h.powerZ = p[2];
        }
        if (e instanceof WitherSkullEntity s) {
            s.setCharged(c.dangerous);
        }
        if (e instanceof TntEntity t) {
            t.setFuse(c.fuse);
        }
        w.addEntity(c.id, e);
        return e;
    }

    static double[] power(Case c) {
        if (c.power != null) {
            return c.power;
        }
        double l = Math.sqrt(c.vx * c.vx + c.vy * c.vy + c.vz * c.vz);
        return l == 0.0 ? new double[] {0, 0, 0} : new double[] {c.vx / l * 0.1, c.vy / l * 0.1, c.vz / l * 0.1};
    }

    private static Item item(String name) {
        return Registry.ITEM.get(new Identifier(name == null ? "stone" : name));
    }

    private static String header(Case c, Harness.Run run, Entity e) {
        String h = Recorder.header(c.world, run, Main.VERSION);
        Json j = new Json().beginObject();
        j.field("kind", c.kind);
        j.field("side", c.server ? "server" : "client");
        j.field("desc", c.desc);
        j.field("id", c.id);
        j.field("random_seed", c.seed);
        j.key("size").beginArray().f32(e.getWidth()).f32(e.getHeight()).endArray();
        j.key("pos").beginArray().f64(c.x).f64(c.y).f64(c.z).endArray();
        j.key("vel").beginArray().f64(c.vx).f64(c.vy).f64(c.vz).endArray();
        j.fieldF32("yaw", c.yaw).fieldF32("pitch", c.pitch);
        j.field("on_ground", c.onGround);
        j.fieldF64("fall_distance", c.fallDistance);
        j.field("no_gravity", c.noGravity);
        if (e instanceof ExplosiveProjectileEntity hp) {
            j.key("power").beginArray().f64(hp.powerX).f64(hp.powerY).f64(hp.powerZ).endArray();
        }
        if (e instanceof WitherSkullEntity) {
            j.field("dangerous", c.dangerous);
        }
        if (e instanceof ItemEntity it) {
            j.field("item", c.item != null ? c.item : "stone");
            j.field("fire_immune", it.isFireImmune());
        }
        if (e instanceof TntEntity) {
            j.field("fuse", c.fuse);
        }
        if (e instanceof FallingBlockEntity) {
            j.field("block", States.id(c.block));
            j.field("block_at_start", c.blockAtStart);
        }
        if (c.uuidLsb != null) {
            j.field("uuid_lsb", c.uuidLsb);
            j.field("game_time", c.gameTime0);
        }
        if (e instanceof FishingBobberEntity) {
            j.field("owner", true);
            j.key("owner_pos").beginArray().f64(run.player.getX()).f64(run.player.getY()).f64(run.player.getZ()).endArray();
        }
        j.endObject();
        return h.substring(0, h.length() - 1) + ",\"entity\":" + j + "}";
    }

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

    private static String hexF(float f) {
        return String.format("%08x", Float.floatToRawIntBits(f) & 0xffffffffL);
    }

    private static String record(int tick, Entity e, BlockHitResult hit) {
        Json j = new Json().beginObject();
        j.field("tick", tick);
        hex3(j, "pos", e.getX(), e.getY(), e.getZ());
        Vec3d v = e.getVelocity();
        hex3(j, "vel", v.x, v.y, v.z);
        j.key("rot").beginArray().value(hexF(e.yaw)).value(hexF(e.pitch)).endArray();
        j.field("ground", e.isOnGround());
        j.field("water", e.isTouchingWater());
        j.field("removed", e.removed);
        if (hit != null) {
            j.key("clip").beginObject();
            j.key("pos").beginArray().value(hit.getBlockPos().getX()).value(hit.getBlockPos().getY()).value(hit.getBlockPos().getZ()).endArray();
            j.field("face", hit.getSide().getName());
            hex3(j, "loc", hit.getPos().x, hit.getPos().y, hit.getPos().z);
            j.field("inside", hit.isInsideBlock());
            j.endObject();
        }
        if (e instanceof PersistentProjectileEntity a) {
            j.field("in_ground", Reflect.getBoolean(PersistentProjectileEntity.class, a, "inGround"));
            j.field("in_ground_time", Reflect.getInt(PersistentProjectileEntity.class, a, "inGroundTime"));
            j.field("life", Reflect.getInt(PersistentProjectileEntity.class, a, "life"));
        }
        if (e instanceof ItemEntity it) {
            j.field("age", Reflect.getInt(ItemEntity.class, it, "itemAge"));
            j.field("no_physics", it.noClip);
        }
        if (e instanceof ExperienceOrbEntity o) {
            j.field("age", o.orbAge);
        }
        if (e instanceof FishingBobberEntity b) {
            j.field("state", ((Enum<?>) Reflect.get(FishingBobberEntity.class, b, "state")).ordinal());
            j.field("life", Reflect.getInt(FishingBobberEntity.class, b, "removalTimer"));
        }
        if (e instanceof TntEntity t) {
            j.field("fuse", t.getFuseTimer());
        }
        if (e instanceof FallingBlockEntity fb) {
            j.field("time", fb.timeFalling);
        }
        if (!(e instanceof ProjectileEntity) || e instanceof FishingBobberEntity) {
            j.field("fall", hexF(e.fallDistance));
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
        l.add(column("ender_pearl_bubble_up", "ender_pearl", false).at(0.5, 61.2, 0.5).vel(0.0, 0.05, 0.0).ticks(40)
                .desc("an ender pearl up a bubble column"));
        l.add(flat("snowball_cobweb", "snowball").at(0.5, 65.2, 0.5).vel(0.4, 0.0, 0.0).fill(3, 64, -1, 4, 66, 1, "cobweb")
                .desc("through cobwebs"));
        l.add(flat("snowball_honey_side", "snowball").at(1.69, 70, 0.5).vel(0.0, -0.6, 0.0).fill(2, 64, 0, 2, 68, 0, "honey_block")
                .desc("falling along the side of a honey pillar"));
        l.add(flat("ender_pearl_ceiling", "ender_pearl").at(0.5, 64.5, 0.5).vel(0.1, 0.9, 0.0).fill(-3, 68, -3, 3, 68, 3, "stone")
                .desc("up into a ceiling"));
        l.add(flat("snowball_hopper", "snowball").at(0.5, 66.5, 0.5).vel(0.0, -0.4, 0.0).fill(0, 64, 0, 0, 64, 0, "hopper")
                .desc("down into a hopper"));
        l.add(flat("snowball_zero_rot", "snowball").at(0.5, 66, 0.5).vel(0.2, 0.3, -0.4).rot(0, 0).ticks(20)
                .desc("starts with no rotation"));
        Case floating = flat("snowball_no_gravity", "snowball").at(0.5, 66, 0.5).vel(0.3, 0.0, 0.2).ticks(20).desc("the no-gravity flag");
        floating.noGravity = true;
        l.add(floating);
        // --- arrows and tridents ---
        l.add(flat("arrow_floor", "arrow").at(0.5, 66.5, 0.5).vel(1.8, -0.5, 0.7).ticks(50).desc("shot into the floor, then stuck"));
        l.add(flat("arrow_wall", "arrow").at(0.5, 65.5, 0.5).vel(2.5, 0.2, 0.0).fill(8, 64, -3, 8, 70, 3, "stone").ticks(40)
                .desc("into a wall"));
        l.add(flat("arrow_high_arc", "arrow").at(0.5, 65.0, 0.5).vel(1.0, 1.2, -0.6).ticks(80).desc("a high arc"));
        l.add(pool("arrow_water", "arrow", "water").at(0.5, 67, 0.5).vel(1.5, -0.6, 0.0).ticks(40).desc("into water (inertia 0.6)"));
        l.add(pool("trident_water", "trident", "water").at(0.5, 67, 0.5).vel(1.5, -0.6, 0.0).ticks(40).desc("a trident into water (0.99)"));
        l.add(flat("spectral_arrow_slab", "spectral_arrow").at(0.5, 66.5, 0.5).vel(0.9, -0.6, 0.2)
                .fill(1, 64, -2, 4, 64, 2, "smooth_stone_slab[type=bottom]").desc("into a bottom slab"));
        l.add(flat("tipped_arrow_floor", "tipped_arrow").at(0.5, 66.5, 0.5).vel(1.2, -0.3, 0.4).ticks(40)
                .desc("a tipped arrow (the client's particles draw from the entity random)"));
        l.add(flat("arrow_ceiling", "arrow").at(0.5, 64.5, 0.5).vel(0.3, 1.5, 0.1).fill(-3, 69, -3, 3, 69, 3, "stone").ticks(30)
                .desc("up into a ceiling"));
        l.add(flat("arrow_fence_post", "arrow").at(0.5, 65.3, 0.47).vel(1.2, 0.0, 0.0).fill(4, 64, 0, 4, 66, 0, "oak_fence")
                .desc("into a fence post"));
        l.add(flat("arrow_block_edge", "arrow").at(0.5, 65.7, 0.5).vel(1.0, -0.2, 0.0).fill(3, 64, -2, 3, 64, 2, "stone").ticks(40)
                .desc("grazes the top edge of a block"));
        l.add(column("arrow_bubble_up", "arrow", false).at(0.5, 61.5, 0.5).vel(0.0, 0.2, 0.0).ticks(40).desc("up a bubble column"));
        l.add(flat("arrow_inside_block", "arrow").at(2.5, 64.5, 0.5).vel(0.4, 0.1, 0.0).fill(2, 64, 0, 2, 64, 0, "stone").ticks(10)
                .desc("starts inside a block (stuck at once)"));
        l.add(flat("arrow_soul_sand", "arrow").at(0.5, 64.93, 0.5).vel(0.8, 0.0, 0.0).fill(-3, 64, -3, 8, 64, 3, "soul_sand").ticks(20)
                .desc("skims soul sand"));
        l.add(flat("arrow_zero_rot", "arrow").at(0.5, 66, 0.5).vel(1.0, 0.4, 0.6).rot(0, 0).ticks(20)
                .desc("no rotation: the first tick takes it from the motion"));
        l.add(flat("trident_floor", "trident").at(0.5, 67.0, 0.5).vel(1.4, -0.3, 1.1).ticks(40).desc("a trident into the floor"));
        Case arrowFloat = flat("arrow_no_gravity", "arrow").at(0.5, 66, 0.5).vel(1.0, 0.0, 0.3).ticks(20).desc("the no-gravity flag");
        arrowFloat.noGravity = true;
        l.add(arrowFloat);
        // --- hurting projectiles ---
        l.add(flat("small_fireball_line", "small_fireball").at(0.5, 65.5, 0.5).vel(0.1, 0.0, 0.05).ticks(40)
                .fill(14, 64, -6, 14, 70, 6, "stone").desc("accelerating towards a wall"));
        l.add(flat("fireball_down", "fireball").at(0.5, 70, 0.5).vel(0.05, -0.08, 0.0).ticks(40).desc("a large fireball down to the floor"));
        l.add(pool("fireball_water", "fireball", "water").at(0.5, 66, 0.5).vel(0.05, -0.1, 0.02).ticks(40)
                .desc("through water (inertia 0.8)"));
        l.add(flat("dragon_fireball", "dragon_fireball").at(0.5, 66, 0.5).vel(0.3, 0.0, 0.3).ticks(30).desc("a dragon fireball"));
        l.add(flat("wither_skull", "wither_skull").at(0.5, 66, 0.5).vel(0.2, -0.02, -0.1).ticks(30).desc("a wither skull"));
        Case dangerous = flat("wither_skull_dangerous", "wither_skull").at(0.5, 66, 0.5).vel(0.2, -0.02, -0.1).ticks(30)
                .desc("a dangerous (blue) wither skull: inertia 0.73");
        dangerous.dangerous = true;
        l.add(dangerous);
        l.add(flat("fireball_no_motion", "small_fireball").at(0.5, 66, 0.5).vel(0, 0, 0).ticks(10).desc("no motion, no power"));
        Case cross = flat("fireball_cross_power", "fireball").at(0.5, 66, 0.5).vel(0.4, 0.0, 0.0).ticks(30).desc("power across the motion");
        cross.power = new double[] {0.0, 0.03, 0.08};
        l.add(cross);
        l.add(flat("fireball_build_limit", "fireball").at(0.5, 250, 0.5).vel(0.0, 0.8, 0.0).ticks(20).desc("up through the build limit"));
        // --- fishing bobber ---
        l.add(pool("bobber_water", "fishing_bobber", "water").at(0.5, 67, 0.5).vel(0.2, 0.1, 0.1).ticks(60)
                .desc("cast into water: flying, then bobbing (a server case ends at the bite logic)"));
        l.add(flat("bobber_ground", "fishing_bobber").at(0.5, 66, 0.5).vel(0.3, 0.2, 0.1).ticks(40).desc("cast onto the ground"));
        l.add(flat("bobber_wall", "fishing_bobber").at(0.5, 65.5, 0.5).vel(0.6, 0.1, 0.0).ticks(30)
                .fill(4, 64, -2, 4, 68, 2, "stone").desc("cast into a wall"));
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
        l.add(item(pool("item_lava_burns", "item", "lava").at(0.5, 67, 0.5).vel(0.05, 0.0, 0.0).ticks(40).desc("an item in lava (burns up)"),
                "stone"));
        l.add(item(flat("item_in_block", "item").at(2.5, 64.2, 0.5).vel(0.0, 0.0, 0.0).ticks(30).fill(1, 64, -1, 3, 65, 1, "stone")
                .fill(2, 65, 0, 2, 65, 0, "air").desc("spawned inside stone: pushed out"), "stone"));
        l.add(item(flat("item_soul_sand", "item").at(0.5, 65.0, 0.5).vel(0.25, 0.0, 0.0).ticks(40).fill(-3, 63, -3, 6, 63, 3, "soul_sand")
                .desc("on soul sand"), "stone"));
        l.add(item(flat("item_honey", "item").at(0.5, 65.0, 0.5).vel(0.25, 0.0, 0.0).ticks(40).fill(-3, 63, -3, 6, 63, 3, "honey_block")
                .desc("on honey"), "stone"));
        l.add(item(flat("item_cobweb", "item").at(0.5, 67.0, 0.5).vel(0.1, 0.0, 0.0).ticks(40).fill(0, 64, 0, 1, 66, 0, "cobweb")
                .desc("falls through cobwebs"), "stone"));
        l.add(item(column("item_bubble_up", "item", false).at(0.5, 61.5, 0.5).vel(0.0, 0.0, 0.0).ticks(50).desc("up a bubble column"), "stone"));
        l.add(item(column("item_bubble_down", "item", true).at(0.5, 67, 0.5).vel(0.0, 0.0, 0.0).ticks(50).desc("into a dragging bubble column"), "stone"));
        l.add(item(flat("item_scaffolding", "item").at(0.5, 67, 0.5).vel(0.0, 0.0, 0.0).ticks(30).fill(0, 64, 0, 0, 65, 0, "scaffolding[distance=0]")
                .desc("lands on scaffolding"), "stone"));
        l.add(item(flat("item_slab_edge", "item").at(0.5, 64.7, 0.5).vel(0.12, 0.0, 0.0).ticks(40).fill(-1, 64, -1, 1, 64, 1, "smooth_stone_slab[type=bottom]")
                .desc("slides off a slab edge"), "stone"));
        l.add(item(flat("item_wall_bounce", "item").at(0.5, 65.0, 0.5).vel(0.4, 0.1, 0.13).ticks(40).fill(3, 64, -3, 3, 66, 3, "stone")
                .desc("into a wall"), "oak_boat"));
        l.add(item(flat("item_cactus", "item").at(0.5, 67.0, 0.5).vel(0.0, 0.0, 0.0).ticks(30).fill(0, 64, 0, 0, 65, 0, "cactus")
                .desc("onto a cactus"), "stone"));
        Case itemFloat = item(flat("item_no_gravity", "item").at(0.5, 66, 0.5).vel(0.1, 0.05, 0.0).ticks(30).desc("the no-gravity flag"), "stone");
        itemFloat.noGravity = true;
        l.add(itemFloat);
        // --- experience orbs ---
        l.add(flat("orb_drop", "experience_orb").at(0.5, 66, 0.5).vel(0.1, 0.2, 0.05).ticks(40).desc("an orb falls and slides"));
        l.add(pool("orb_water", "experience_orb", "water").at(0.5, 66, 0.5).vel(0.0, 0.0, 0.0).ticks(60).desc("an orb under water rises"));
        Case orbLava = pool("orb_lava", "experience_orb", "lava").at(0.5, 66, 0.5).vel(0.0, 0.0, 0.0).ticks(30)
                .desc("an orb in lava jumps randomly");
        orbLava.seed = 7;
        l.add(orbLava);
        l.add(flat("orb_in_block", "experience_orb").at(2.5, 64.0, 0.5).vel(0.0, 0.0, 0.0).ticks(30).fill(1, 64, -1, 3, 65, 1, "stone")
                .desc("an orb inside stone"));
        l.add(flat("orb_slime", "experience_orb").at(0.5, 69, 0.5).vel(0.0, 0.0, 0.0).ticks(50).fill(-2, 63, -2, 2, 63, 2, "slime_block")
                .desc("an orb onto slime"));
        // --- primed TNT and falling blocks ---
        l.add(flat("tnt_drop", "tnt").at(0.5, 66, 0.5).vel(0.02, 0.2, -0.02).ticks(60).desc("primed TNT hops and settles"));
        l.add(pool("tnt_water", "tnt", "water").at(0.5, 66, 0.5).vel(0.0, 0.0, 0.0).ticks(40).desc("primed TNT in water"));
        Case fuse = flat("tnt_fuse", "tnt").at(0.5, 64, 0.5).vel(0.0, 0.0, 0.0).ticks(20).desc("a short fuse runs out");
        fuse.fuse = 5;
        l.add(fuse);
        Case sand = flat("falling_sand", "falling_block").at(0.5, 70, 0.5).vel(0.0, 0.0, 0.0).ticks(30)
                .desc("falling sand (its block at the start: the server keeps it, both sides clear the block)");
        sand.blockAtStart = true;
        l.add(sand);
        l.add(flat("falling_sand_no_block", "falling_block").at(0.5, 70, 0.5).vel(0.05, 0.0, 0.0).ticks(30)
                .desc("falling sand where its block is not (a server removes it at once)"));
        Case gravel = pool("falling_gravel_water", "falling_block", "water").at(0.5, 70, 0.5).vel(0.0, 0.0, 0.0).ticks(40)
                .desc("falling gravel into water");
        gravel.block = "gravel";
        gravel.blockAtStart = true;
        l.add(gravel);
        Case anvil = flat("falling_anvil_slab", "falling_block").at(0.5, 69, 0.5).vel(0.0, 0.0, 0.0).ticks(30)
                .fill(0, 64, 0, 0, 64, 0, "smooth_stone_slab[type=bottom]").desc("a falling anvil onto a slab");
        anvil.block = "anvil";
        anvil.blockAtStart = true;
        l.add(anvil);
        List<Case> out = new ArrayList<>();
        long seed = 1;
        for (Case c : l) {
            if (c.seed == 0) {
                c.seed = seed++;
            }
            out.add(c.copy(false));
            out.add(c.copy(true));
        }
        return out;
    }

    private static Case item(Case c, String item) {
        c.item = item;
        return c;
    }

    private static Case flat(String name, String kind) {
        Case c = new Case(name, kind);
        c.fill(-16, FLOOR_Y, -16, 16, FLOOR_Y, 16, "stone");
        return c;
    }

    private static Case pool(String name, String kind, String fluid) {
        Case c = flat(name, kind);
        c.fill(-4, FLOOR_Y - 4, -4, 4, FLOOR_Y - 4, 4, "stone");
        c.fill(-4, FLOOR_Y - 3, -4, 4, FLOOR_Y, 4, fluid);
        return c;
    }

    private static Case column(String name, String kind, boolean drag) {
        Case c = pool(name, kind, "water");
        c.fill(0, FLOOR_Y - 3, 0, 0, FLOOR_Y, 0, "bubble_column[drag=" + drag + "]");
        return c;
    }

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
            new Entry("soul_soil", 2), new Entry("grass_path", 2), new Entry("glass", 2), new Entry("water", 6),
            new Entry("lava", 2), new Entry("air", 3), new Entry("smooth_stone_slab", 4), new Entry("oak_leaves", 1),
            new Entry("snow_block", 1), new Entry("magma_block", 1),
    };

    /** Obstacles (random state each). */
    private static final Entry[] FEATURE = {
            new Entry("stone", 12), new Entry("smooth_stone_slab", 8), new Entry("oak_slab", 3), new Entry("oak_stairs", 6),
            new Entry("oak_fence", 5), new Entry("cobblestone_wall", 3), new Entry("glass_pane", 4), new Entry("iron_bars", 2),
            new Entry("snow", 4), new Entry("white_carpet", 2), new Entry("cobweb", 3), new Entry("ladder", 3),
            new Entry("scaffolding", 3), new Entry("honey_block", 2), new Entry("soul_sand", 2), new Entry("slime_block", 2),
            new Entry("cactus", 1), new Entry("cake", 1), new Entry("enchanting_table", 1), new Entry("oak_trapdoor", 3),
            new Entry("hopper", 2), new Entry("anvil", 1), new Entry("chest", 1), new Entry("end_portal_frame", 1),
            new Entry("composter", 2), new Entry("red_bed", 1), new Entry("lily_pad", 1), new Entry("water", 4),
            new Entry("chain", 1), new Entry("lantern", 1), new Entry("grindstone", 1), new Entry("stonecutter", 1),
            new Entry("bamboo", 1), new Entry("air", 3),
    };

    private static final String[] KINDS = {
            "snowball", "egg", "ender_pearl", "experience_bottle", "splash_potion", "lingering_potion",
            "arrow", "arrow", "tipped_arrow", "spectral_arrow", "trident", "small_fireball", "fireball", "dragon_fireball",
            "wither_skull", "fishing_bobber", "fishing_bobber", "item", "item", "item", "experience_orb", "experience_orb", "tnt",
            "falling_block",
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
        Block b = Registry.BLOCK.get(new Identifier(block));
        var states = b.getStateManager().getStates();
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
        c.server = server;
        c.seed = r.nextLong();
        c.ticks = ticks;
        int[] o = ORIGINS[r.nextInt(ORIGINS.length)];
        int ox = o[0] + r.range(-20, 20), oz = o[1] + r.range(-20, 20);
        int floorY = FLOOR_Y;
        int size = r.range(6, 12);
        c.world.fill(ox - size, floorY, oz - size, ox + size, floorY, oz + size, States.id("stone"), 0);
        for (int i = r.range(0, 8); i > 0; i--) {
            String b = pick(r, FLOOR);
            int x0 = ox + r.range(-size, size), z0 = oz + r.range(-size, size);
            c.world.fill(x0, floorY, z0, x0 + r.range(0, 5), floorY, z0 + r.range(0, 5), randomState(r, b), 0);
        }
        for (int i = r.range(0, 10); i > 0; i--) {
            String b = pick(r, FEATURE);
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
            boolean lava = r.chance(0.25);
            int px = ox + r.range(-4, 4), pz = oz + r.range(-4, 4), w = r.range(1, 3), d = r.range(1, 4);
            c.world.fill(px - w - 1, floorY - d - 1, pz - w - 1, px + w + 1, floorY, pz + w + 1, States.id("stone"), 0);
            c.world.fill(px - w, floorY - d, pz - w, px + w, floorY + r.range(-1, 1), pz + w, States.id(lava ? "lava" : "water"), 0);
            if (!lava && r.chance(0.4)) {
                c.world.fill(px, floorY - d, pz, px, floorY, pz, States.id("bubble_column[drag=" + r.chance(0.5) + "]"), 0);
            }
        }
        if (r.chance(0.2)) {
            int fx = ox + r.range(-5, 5), fz = oz + r.range(-5, 5);
            c.world.fill(fx, floorY + 1, fz, fx, floorY + 1, fz, States.id("stone"), 0);
            c.world.fill(fx, floorY + 2, fz, fx, floorY + 2, fz, States.id("water"), 0);
            for (int i = 1; i <= r.range(2, 6); i++) {
                int dz = (i & 1) == 0 ? 0 : 1;
                c.world.fill(fx + i, floorY + 1, fz + dz, fx + i, floorY + 1, fz + dz, States.id("water[level=" + Math.min(7, i) + "]"), 0);
            }
        }
        if (r.chance(0.3)) {
            String wall = r.pick(new String[] {"stone", "glass", "oak_planks", "smooth_stone_slab", "oak_fence", "cobweb", "slime_block"});
            int wx = ox + (r.chance(0.5) ? size : -size), h = r.range(1, 6);
            c.world.fill(wx, floorY + 1, oz - size, wx, floorY + h, oz + size, randomState(r, wall), 0);
        }
        if (r.chance(0.15)) {
            int cy = floorY + r.range(4, 9);
            c.world.fill(ox - size, cy, oz - size, ox + size, cy, oz + size, randomState(r, r.pick(new String[] {"stone", "slime_block", "glass"})), 0);
        }
        c.x = ox + 0.5 + between(r, -3, 3);
        c.z = oz + 0.5 + between(r, -3, 3);
        c.y = floorY + 1 + between(r, 0, 6);
        if (r.chance(0.1)) {
            c.y = floorY + 1 + r.range(0, 3);
            c.x = ox + r.range(-3, 3) + (r.chance(0.5) ? 0.5 : 0.0);
        }
        c.yaw = (float) between(r, -180, 180);
        c.pitch = (float) between(r, -90, 90);
        if (r.chance(0.05)) {
            c.yaw = 0;
            c.pitch = 0;
        }
        double speed;
        if (thrown(kind)) {
            speed = between(r, 0.0, 1.6);
        } else if (arrow(kind)) {
            speed = between(r, 0.0, 3.2);
        } else if (hurting(kind)) {
            speed = between(r, 0.0, 1.5);
            c.dangerous = kind.equals("wither_skull") && r.chance(0.4);
        } else if (kind.equals("fishing_bobber")) {
            speed = between(r, 0.0, 1.0);
        } else if (kind.equals("falling_block")) {
            speed = between(r, 0.0, 0.3);
            c.block = r.pick(new String[] {"sand", "gravel", "red_sand", "anvil", "white_concrete_powder"});
            c.blockAtStart = server || r.chance(0.5);
        } else {
            speed = between(r, 0.0, 0.6);
            c.fuse = r.range(10, 120);
        }
        double yaw = between(r, 0, 2 * Math.PI), pitch = between(r, -1.2, 1.2);
        c.vx = Math.cos(yaw) * Math.cos(pitch) * speed;
        c.vz = Math.sin(yaw) * Math.cos(pitch) * speed;
        c.vy = Math.sin(pitch) * speed;
        if (hurting(kind)) {
            switch (r.nextInt(4)) {
                case 0 -> c.power = new double[] {0, 0, 0};
                case 1 -> {
                    double py = between(r, 0, 2 * Math.PI), pp = between(r, -1.5, 1.5), pw = r.pick(new Double[] {0.05, 0.1, 0.2});
                    c.power = new double[] {Math.cos(py) * Math.cos(pp) * pw, Math.sin(pp) * pw, Math.sin(py) * Math.cos(pp) * pw};
                }
                default -> c.power = null;
            }
        }
        if (kind.equals("item")) {
            c.item = r.chance(0.5) ? "netherite_ingot" : r.pick(new String[] {"stone", "diamond", "oak_boat", "tnt"});
        }
        if (r.chance(0.15)) {
            c.onGround = true;
        }
        if (r.chance(0.15)) {
            c.fallDistance = (float) between(r, 0, 8);
        }
        if (r.chance(0.05)) {
            c.noGravity = true;
        }
        c.id = ENTITY_ID + r.range(0, 3);
        c.desc = "random " + kind + " at " + ox + "," + oz;
        return c;
    }

    // ------------------------------------------------------------------------------------------
    // Launch velocities: ProjectileEntity.setProperties from the shooter's rotation (its own motion
    // added), the bobber's constructor, the aimed fireball constructor and PlayerEntity.dropItem.

    private static long launchSeed;

    private static void reseed(Entity e) {
        Reflect.set(Entity.class, e, "random", new Random(launchSeed));
    }

    private static ProjectileEntity projectile(String kind, World w, PlayerEntity p) {
        return switch (kind) {
            case "snowball" -> new SnowballEntity(w, p);
            case "egg" -> new EggEntity(w, p);
            case "ender_pearl" -> new EnderPearlEntity(w, p);
            case "experience_bottle" -> new ExperienceBottleEntity(w, p);
            case "splash_potion", "lingering_potion" -> {
                PotionEntity e = new PotionEntity(w, p);
                e.setItem(potion(kind.equals("splash_potion") ? Items.SPLASH_POTION : Items.LINGERING_POTION));
                yield e;
            }
            case "arrow" -> new ArrowEntity(w, p);
            case "spectral_arrow" -> new SpectralArrowEntity(w, p);
            case "trident" -> new TridentEntity(w, p, new ItemStack(Items.TRIDENT));
            default -> throw new IllegalArgumentException(kind);
        };
    }

    /**
     * Per line: a projectile shot by the run's player through the real {@code setProperties} (the
     * player's rotation, motion and on-ground flag), with no spread ({@code vel}) and with spread from a
     * seeded entity random ({@code vel_spread}); bobbers through their real constructor (seeded random);
     * fireball directions through the real aimed constructor; item drops through the real
     * {@code dropItem} with a seeded player random.
     */
    static void launches(long seed, int count, Consumer<String> sink) {
        Harness.init();
        Case base = flat("launch", "snowball").at(0.5, 70, 0.5);
        Scenario sc = base.world;
        sc.outside = Scenario.Outside.AIR;
        sc.gameMode = Scenario.GameMode.CREATIVE;
        sc.spawn(0.5, 64, 0.5, 0, 0);
        Harness.Run run = new Harness.Run(sc);
        var player = run.player;
        Rng r = new Rng(seed);
        String[] kinds = {"snowball", "egg", "ender_pearl", "experience_bottle", "splash_potion", "lingering_potion", "arrow", "spectral_arrow",
                "trident"};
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
            double px = between(r, -3, 3), py = 64 + between(r, 0, 3), pz = between(r, -3, 3);
            player.refreshPositionAndAngles(px, py, pz, yaw, pitch);
            player.setVelocity(mx, my, mz);
            player.setOnGround(onGround);
            ProjectileEntity exact = projectile(kind, run.world, player);
            Reflect.set(Entity.class, exact, "random", new Random(rseed));
            exact.setProperties(player, pitch, yaw, offset, power, 0.0f);
            ProjectileEntity spread = projectile(kind, run.world, player);
            Reflect.set(Entity.class, spread, "random", new Random(rseed));
            spread.setProperties(player, pitch, yaw, offset, power, uncertainty);
            Json j = new Json().beginObject();
            j.field("type", "launch").field("kind", kind);
            j.fieldF32("yaw", yaw).fieldF32("pitch", pitch).fieldF32("offset", offset).fieldF32("power", power)
                    .fieldF32("uncertainty", uncertainty);
            j.key("shooter_pos").beginArray().f64(px).f64(py).f64(pz).endArray();
            j.fieldF32("eye_height", player.getStandingEyeHeight());
            j.key("shooter_motion").beginArray().f64(mx).f64(my).f64(mz).endArray();
            j.field("on_ground", onGround).field("random_seed", rseed);
            j.key("pos").beginArray().f64(exact.getX()).f64(exact.getY()).f64(exact.getZ()).endArray();
            Vec3d v = exact.getVelocity();
            j.key("vel").beginArray().f64(v.x).f64(v.y).f64(v.z).endArray();
            j.fieldF32("rot_yaw", exact.yaw).fieldF32("rot_pitch", exact.pitch);
            Vec3d s = spread.getVelocity();
            j.key("vel_spread").beginArray().f64(s.x).f64(s.y).f64(s.z).endArray();
            sink.accept(j.endObject().toString());
        }
        player.setVelocity(0, 0, 0);
        player.setOnGround(false);
        for (int i = 0; i < count / 4; i++) {
            float yaw = (float) between(r, -720, 720), pitch = (float) between(r, -90, 90);
            double px = between(r, -3, 3), py = 64 + between(r, 0, 3), pz = between(r, -3, 3);
            long rseed = r.nextLong();
            player.refreshPositionAndAngles(px, py, pz, yaw, pitch);
            launchSeed = rseed;
            FishingBobberEntity b = new FishingBobberEntity(player, run.world, 0, 0) {
                @Override
                protected void initDataTracker() {
                    super.initDataTracker();
                    reseed(this);
                }
            };
            Json j = new Json().beginObject();
            j.field("type", "bobber");
            j.fieldF32("yaw", yaw).fieldF32("pitch", pitch);
            j.key("shooter_pos").beginArray().f64(px).f64(py).f64(pz).endArray();
            j.fieldF32("eye_height", player.getStandingEyeHeight());
            j.field("random_seed", rseed);
            j.key("pos").beginArray().f64(b.getX()).f64(b.getY()).f64(b.getZ()).endArray();
            Vec3d v = b.getVelocity();
            j.key("vel").beginArray().f64(v.x).f64(v.y).f64(v.z).endArray();
            j.fieldF32("rot_yaw", b.yaw).fieldF32("rot_pitch", b.pitch);
            sink.accept(j.endObject().toString());
        }
        for (int i = 0; i < count / 4; i++) {
            float yaw = (float) between(r, -720, 720), pitch = (float) between(r, -90, 90);
            double px = between(r, -3, 3), py = 64 + between(r, 0, 3), pz = between(r, -3, 3);
            double dx = between(r, -20, 20), dy = between(r, -10, 10), dz = between(r, -20, 20);
            String kind = r.pick(new String[] {"small_fireball", "fireball", "dragon_fireball", "wither_skull"});
            player.refreshPositionAndAngles(px, py, pz, yaw, pitch);
            ExplosiveProjectileEntity h = switch (kind) {
                case "small_fireball" -> new net.minecraft.entity.projectile.SmallFireballEntity(run.world, player, dx, dy, dz);
                case "fireball" -> new net.minecraft.entity.projectile.FireballEntity(run.world, player, dx, dy, dz);
                case "dragon_fireball" -> new net.minecraft.entity.projectile.DragonFireballEntity(run.world, player, dx, dy, dz);
                default -> new WitherSkullEntity(run.world, player, dx, dy, dz);
            };
            Json j = new Json().beginObject();
            j.field("type", "aimed").field("kind", kind);
            j.fieldF32("yaw", yaw).fieldF32("pitch", pitch);
            j.key("shooter_pos").beginArray().f64(px).f64(py).f64(pz).endArray();
            j.key("dir").beginArray().f64(dx).f64(dy).f64(dz).endArray();
            j.key("pos").beginArray().f64(h.getX()).f64(h.getY()).f64(h.getZ()).endArray();
            Vec3d v = h.getVelocity();
            j.key("vel").beginArray().f64(v.x).f64(v.y).f64(v.z).endArray();
            j.key("power").beginArray().f64(h.powerX).f64(h.powerY).f64(h.powerZ).endArray();
            j.fieldF32("rot_yaw", h.yaw).fieldF32("rot_pitch", h.pitch);
            sink.accept(j.endObject().toString());
        }
        for (int i = 0; i < count; i++) {
            float yaw = (float) between(r, -720, 720), pitch = (float) between(r, -90, 90);
            long rseed = r.nextLong();
            boolean randomly = i % 4 == 3;
            player.refreshPositionAndAngles(0.5, 64, 0.5, yaw, pitch);
            Reflect.set(Entity.class, player, "random", new Random(rseed));
            ItemEntity it = player.dropItem(new ItemStack(Items.STONE), randomly, false);
            Json j = new Json().beginObject();
            j.field("type", "drop").fieldF32("yaw", yaw).fieldF32("pitch", pitch).field("randomly", randomly).field("random_seed", rseed);
            j.key("pos").beginArray().f64(it.getX()).f64(it.getY()).f64(it.getZ()).endArray();
            Vec3d v = it.getVelocity();
            j.key("vel").beginArray().f64(v.x).f64(v.y).f64(v.z).endArray();
            j.key("player_pos").beginArray().f64(player.getX()).f64(player.getY()).f64(player.getZ()).endArray();
            j.fieldF32("eye_height", player.getStandingEyeHeight());
            sink.accept(j.endObject().toString());
        }
        Reflect.set(Entity.class, player, "random", new Random(0L));
        Harness.releaseKeys();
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
        for (Case c : appended()) {
            run(c, sink);
        }
        for (Case c : burning()) {
            run(c, sink);
        }
    }

    /**
     * Arrows that catch fire in a lava layer and fall on into a water pool (both sides; the server's
     * arrow burns, and water puts it out): shot down through the lava, dropped through it, and a
     * spectral arrow and a trident the same way.
     */
    static List<Case> burning() {
        List<Case> l = new ArrayList<>();
        String[][] shots = {{"arrow", "0.05", "-1.2"}, {"arrow", "0.0", "-0.1"}, {"spectral_arrow", "0.1", "-0.9"}, {"trident", "0.0", "-0.6"}};
        int k = 0;
        for (String[] s : shots) {
            Case c = pool("burning_" + s[0] + "_into_water_" + k++, s[0], "water").at(0.5, 71.5, 0.5)
                    .vel(Double.parseDouble(s[1]), Double.parseDouble(s[2]), 0.03)
                    .fill(-4, 68, -4, 4, 68, 4, "lava").ticks(60).desc("through a lava layer into a water pool");
            l.add(c);
        }
        // Items moved by Entity.move: a burning one that gets wet is put out at the end of its move.
        // The lava lies right on the water; a fire-resistant item does not catch fire.
        String[] speeds = {"-0.2", "-0.6", "-1.1", "-1.7", "-2.6"};
        for (String v : speeds) {
            for (String it : new String[] {"stone", "netherite_ingot"}) {
                Case c = item(pool("burning_item_" + it + "_" + v.substring(1).replace('.', '_'), "item", "water").at(0.5, 69.5, 0.5)
                        .vel(0.02, Double.parseDouble(v), 0.01).fill(-4, 64, -4, 4, 64, 4, "lava").ticks(40)
                        .desc("an item of " + it + " falls through lava lying on water"), it);
                l.add(c);
            }
        }
        List<Case> out = new ArrayList<>();
        long seed = 1101;
        for (Case c : l) {
            c.seed = seed++;
            out.add(c.copy(false));
            out.add(c.copy(true));
        }
        return out;
    }

    /**
     * Arrows stuck in a block that is then removed (vanilla: not the block it hit any more, so it
     * leaves the ground with its motion scaled by three random factors and flies on): into a wall,
     * the floor and a ceiling, the block set to air after a few ticks or long after it stuck. And
     * concrete powder dropped from high enough to reach more than a block per tick before it meets a
     * water pool (the server looks along its whole step for water).
     */
    static List<Case> appended() {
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
            // Lone blocks: no other block within the arrow's grown box once its own is gone.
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
        String[][] drops = {{"100", "white_concrete_powder"}, {"110", "lime_concrete_powder"}, {"130", "black_concrete_powder"}};
        for (String[] d : drops) {
            int y = Integer.parseInt(d[0]);
            Case c = pool("falling_concrete_powder_high_" + y, "falling_block", "water").at(0.5, y, 0.5)
                    .vel(0.0, 0.0, 0.0).ticks(80).desc("concrete powder dropped from y " + y + " into a water pool");
            c.block = d[1];
            c.blockAtStart = true;
            l.add(c);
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

    // ------------------------------------------------------------------------------------------
    // Fishing (added for ghast 0.5.4): the bite and the hooked entity on the client

    /**
     * The fishing extras of a case, applied before each tick the way the client's packet handlers
     * apply them: the world's time (the bobber seeds {@code velocityRandom} from its UUID and the world
     * time at the start of its tick), the tracked {@code CAUGHT_FISH} and {@code HOOK_ENTITY_ID}
     * through {@code DataTracker.writeUpdatedEntries} (so {@code onTrackedDataSet} runs: the bite's
     * jerk, {@code hookedEntity}), and an armor stand the bobber is hooked to, moved by a random walk
     * each tick and removed from the world at {@code unhookAt}. The tick record gets a {@code "pre"}
     * object: {@code game_time}, {@code biting} when it changed, {@code hook} (the stand's position and
     * box height, or {@code removed}) while hooked.
     */
    private static final class Fishing {
        static final int STAND_ID = 200;
        final Case c;
        final ClientWorld world;
        final Entity bobber;
        final Rng walk;
        Entity stand;

        Fishing(Case c, ClientWorld world, Entity bobber) {
            this.c = c;
            this.world = world;
            this.bobber = bobber;
            this.walk = new Rng(c.hookSeed);
            world.method_29089(c.gameTime0);
        }

        @SuppressWarnings("unchecked")
        private void assign(String field, Object value) {
            net.minecraft.entity.data.TrackedData<Object> d =
                    (net.minecraft.entity.data.TrackedData<Object>) Reflect.get(FishingBobberEntity.class, null, field);
            bobber.getDataTracker().writeUpdatedEntries(List.of(new net.minecraft.entity.data.DataTracker.Entry<>(d, value)));
        }

        String before(int t) {
            long gt = c.gameTime0 + t;
            world.method_29089(gt);
            Json j = new Json().beginObject();
            j.field("game_time", gt);
            Boolean b = c.bites.get(t);
            if (b != null) {
                assign("CAUGHT_FISH", b);
                j.field("biting", b);
            }
            if (t == c.hookAt) {
                stand = EntityType.ARMOR_STAND.create(world);
                stand.setEntityId(STAND_ID);
                stand.refreshPositionAndAngles(bobber.getX() + 0.3, bobber.getY() - 0.5, bobber.getZ() + 0.2, 0, 0);
                world.addEntity(STAND_ID, stand);
                assign("HOOK_ENTITY_ID", STAND_ID + 1);
            }
            if (stand != null) {
                if (t == c.unhookAt) {
                    world.removeEntity(STAND_ID);
                    stand = null;
                    j.key("hook").beginObject().field("removed", true).endObject();
                } else {
                    if (t > c.hookAt) {
                        stand.setPosition(stand.getX() + walk.nextDouble() * 0.6 - 0.3, stand.getY() + walk.nextDouble() * 0.2 - 0.1,
                                stand.getZ() + walk.nextDouble() * 0.6 - 0.3);
                    }
                    j.key("hook").beginObject();
                    hex3(j, "pos", stand.getX(), stand.getY(), stand.getZ());
                    j.key("height").value(hexF(stand.getHeight()));
                    j.field("removed", false);
                    j.endObject();
                }
            }
            return j.endObject().toString();
        }
    }

    /** A client bobber case with a UUID and a world time. */
    private static Case bobber(Case c, long seed, long uuidLsb, long gameTime) {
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
            // Not before tick 2: velocityRandom is seeded at the start of the bobber's first tick,
            // a bite flag before it draws from an unseeded random (not reproducible).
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
            case "projectile-launch" -> {
                Io.write(a.path("--out", golden.resolve("projectile_launch.jsonl.gz")),
                        sink -> launches(a.lng("--seed", 1), (int) a.lng("--count", 200), sink));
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
            default -> {
                return false;
            }
        }
    }
}
