package ghast.oracle.v1_12_2;

import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import net.minecraft.block.BlockState;
import net.minecraft.client.network.ClientPlayNetworkHandler;
import net.minecraft.client.world.ClientWorld;
import net.minecraft.entity.Entity;
import net.minecraft.entity.ExperienceOrbEntity;
import net.minecraft.entity.FallingBlockEntity;
import net.minecraft.entity.ItemEntity;
import net.minecraft.entity.TntEntity;
import net.minecraft.entity.effect.StatusEffectInstance;
import net.minecraft.entity.effect.StatusEffects;
import net.minecraft.entity.projectile.AbstractArrowEntity;
import net.minecraft.entity.projectile.ArrowEntity;
import net.minecraft.entity.projectile.DragonFireballEntity;
import net.minecraft.entity.projectile.ExplosiveProjectileEntity;
import net.minecraft.entity.projectile.FireballEntity;
import net.minecraft.entity.projectile.FishingBobberEntity;
import net.minecraft.entity.projectile.SmallFireballEntity;
import net.minecraft.entity.projectile.SpectralArrowEntity;
import net.minecraft.entity.projectile.WitherSkullEntity;
import net.minecraft.entity.thrown.EggEntity;
import net.minecraft.entity.thrown.EnderPearlEntity;
import net.minecraft.entity.thrown.ExperienceBottleEntity;
import net.minecraft.entity.thrown.PotionEntity;
import net.minecraft.entity.thrown.SnowballEntity;
import net.minecraft.entity.thrown.ThrowableEntity;
import net.minecraft.item.ItemStack;
import net.minecraft.item.Items;
import net.minecraft.potion.PotionUtil;
import net.minecraft.potion.Potions;
import net.minecraft.util.hit.BlockHitResult;
import net.minecraft.util.math.Box;
import net.minecraft.util.math.Vec3d;
import net.minecraft.util.profiler.Profiler;
import net.minecraft.world.Difficulty;
import net.minecraft.world.World;
import net.minecraft.world.level.LevelInfo;

import java.io.IOException;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Random;
import java.util.function.Consumer;

import static ghast.oracle.v1_12_2.Blocks.*;

/**
 * Projectiles and other non-living moving entities of the 1.12.2 client and server (the legacy
 * counterpart of the modern {@code Projectiles}; same structure as the 1.8.9 one): thrown items,
 * arrows (plain, tipped, spectral), fireballs, dragon fireballs and wither skulls, the fishing bobber,
 * item entities, experience orbs, primed TNT and falling blocks. Each case builds a world with the real
 * harness ({@link Harness.Run}), creates the REAL entity with the constructor the client's spawn packet
 * handler uses, spawns it and ticks it with the world's own per-entity tick
 * ({@code World.checkChunk(entity, true)}). The player of the run is a spectator far above (or a
 * bobber's owner nearby) and is never ticked.
 *
 * <p>Sides. {@code "side":"client"} is the real client; {@code "side":"server"} runs the same code with
 * the final field {@code World.isClient} set to {@code false}. The one {@code ServerWorld} cast these
 * entities reach is the bobber's bite logic in water: a server bobber's case ends before that tick.
 *
 * <p>Schema: oracle/README.md, "Legacy projectiles". Every case's entity random is a
 * {@code java.util.Random} seeded with the case's {@code random_seed}.
 */
final class Projectiles {
    private Projectiles() {}

    static final int ENTITY_ID = 100;
    static final int FLOOR_Y = 63;
    /** Idle scenario ticks: they only size the loaded area. */
    static final int LOAD_TICKS = 60;

    /** A client world whose ray traces report their result ({@link Harness#recordClips}). */
    static final class RecordingWorld extends ClientWorld {
        RecordingWorld(ClientPlayNetworkHandler net, LevelInfo info) {
            super(net, info, 0, Difficulty.NORMAL, new Profiler());
        }

        @Override
        public BlockHitResult rayTrace(Vec3d start, Vec3d end, boolean liquids, boolean ignoreNoBox, boolean returnLast) {
            BlockHitResult r = super.rayTrace(start, end, liquids, ignoreNoBox, returnLast);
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
        int blockId = SAND, blockMeta;
        boolean blockAtStart;
        boolean onGround;
        float fallDistance;
        boolean noGravity;
        /** Blocks set to air during the case: {tick, x, y, z} (before that tick's entity tick). */
        final List<int[]> airAt = new ArrayList<>();
        /** Fishing cases ({@code fishing.jsonl.gz}, added for ghast 0.5.4; 1.12.2 has no bite flag): the
         *  tick before which the bobber is hooked to an armor stand (-1: not a fishing case), the tick
         *  before which the stand is removed (-1: never), the stand's random walk. */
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

        Case fill(int x0, int y0, int z0, int x1, int y1, int z1, int id, int meta) {
            world.fill(x0, y0, z0, x1, y1, z1, id, meta);
            return this;
        }

        Case fill(int x0, int y0, int z0, int x1, int y1, int z1, int id) {
            return fill(x0, y0, z0, x1, y1, z1, id, 0);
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
            c.blockId = blockId;
            c.blockMeta = blockMeta;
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
    static final String[] ARROWS = {"arrow", "tipped_arrow", "spectral_arrow"};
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

    // ------------------------------------------------------------------------------------------
    // Running one case

    static void run(Case c, Consumer<String> sink) {
        Harness.init();
        Scenario sc = c.world;
        sc.outside = Scenario.Outside.AIR;
        int ox = (int) Math.floor(c.x), oz = (int) Math.floor(c.z);
        boolean owner = c.kind.equals("fishing_bobber");
        if (owner) {
            // A 1.12 bobber always has its owner (the client drops a bobber whose owner it does not know).
            sc.gameMode = Scenario.GameMode.CREATIVE;
            sc.spawn(ox + 0.5, FLOOR_Y + 12, oz + 20.5, 0, 0);
        } else {
            sc.gameMode = Scenario.GameMode.SPECTATOR;
            sc.spawn(ox + 0.5, 300, oz + 0.5, 0, 0);
        }
        sc.flying = true;
        sc.ticks.clear();
        // The loaded area grows with the scenario's tick count (Harness: margin 2 + ticks / 12 chunks
        // around the fills): 60 idle ticks give 7 chunks.
        for (int i = 0; i < LOAD_TICKS; i++) {
            sc.ticks.add(new Scenario.Tick(0, 0, 0, List.of()));
        }
        if (c.kind.equals("falling_block") && c.blockAtStart) {
            int bx = (int) Math.floor(c.x), by = (int) Math.floor(c.y), bz = (int) Math.floor(c.z);
            sc.fill(bx, by, bz, bx, by, bz, c.blockId, c.blockMeta);
        }
        Harness.recordClips = true;
        Harness.Run run;
        try {
            run = new Harness.Run(sc);
        } finally {
            Harness.recordClips = false;
        }
        World world = run.world;
        if (owner) {
            run.player.inventory.field_15082.set(run.player.inventory.selectedSlot, new ItemStack(Items.FISHING_ROD));
        }
        Entity e = create(c, run);
        if (c.server) {
            Reflect.set(World.class, world, "isClient", false);
        }
        try {
            Fishing f = c.hookAt >= 0 ? new Fishing(c, run.world, e) : null;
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
                    world.checkChunk(e, true);
                } catch (ClassCastException ex) {
                    // A server bobber bobbing in water casts its world to ServerWorld (bite timers): not covered.
                    if (c.server && e instanceof FishingBobberEntity) {
                        break;
                    }
                    throw ex;
                }
                if (f == null && e instanceof FishingBobberEntity b && b.caughtEntity != null) {
                    break;
                }
                BlockHitResult hit = lastClip != null && lastClip.type == BlockHitResult.Type.BLOCK ? lastClip : null;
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

    private static boolean loaded(Harness.Run run, Entity e) {
        int cx = (int) Math.floor(e.x) >> 4, cz = (int) Math.floor(e.z) >> 4;
        for (int[] r : run.loadedRects) {
            if (cx >= r[0] && cx <= r[2] && cz >= r[1] && cz <= r[3]) {
                return true;
            }
        }
        return false;
    }

    private static boolean nearPlayer(Harness.Run run, Entity e) {
        Box p = run.player.getBoundingBox().expand(3.0);
        Box b = e.getBoundingBox();
        return b.maxX > p.minX && b.minX < p.maxX && b.maxY > p.minY && b.minY < p.maxY && b.maxZ > p.minZ && b.minZ < p.maxZ;
    }

    private static ItemStack potion(net.minecraft.item.Item item) {
        return PotionUtil.setPotion(new ItemStack(item), Potions.POISON);
    }

    /** The entity as the client's spawn handlers build it, then the case's state. */
    private static Entity create(Case c, Harness.Run run) {
        World w = run.world;
        Entity e = switch (c.kind) {
            case "snowball" -> new SnowballEntity(w, c.x, c.y, c.z);
            case "egg" -> new EggEntity(w, c.x, c.y, c.z);
            case "ender_pearl" -> new EnderPearlEntity(w, c.x, c.y, c.z);
            case "experience_bottle" -> new ExperienceBottleEntity(w, c.x, c.y, c.z);
            case "splash_potion" -> new PotionEntity(w, c.x, c.y, c.z, potion(Items.SPLASH_POTION));
            case "lingering_potion" -> new PotionEntity(w, c.x, c.y, c.z, potion(Items.LINGERING_POTION));
            case "arrow" -> new ArrowEntity(w, c.x, c.y, c.z);
            case "tipped_arrow" -> {
                ArrowEntity a = new ArrowEntity(w, c.x, c.y, c.z);
                a.addEffect(new StatusEffectInstance(StatusEffects.POISON, 100));
                yield a;
            }
            case "spectral_arrow" -> new SpectralArrowEntity(w, c.x, c.y, c.z);
            case "small_fireball" -> new SmallFireballEntity(w);
            case "fireball" -> new FireballEntity(w);
            case "dragon_fireball" -> new DragonFireballEntity(w);
            case "wither_skull" -> new WitherSkullEntity(w);
            case "fishing_bobber" -> new FishingBobberEntity(w, run.player, c.x, c.y, c.z);
            case "item" -> new ItemEntity(w, c.x, c.y, c.z, stack(c.item));
            case "experience_orb" -> new ExperienceOrbEntity(w, c.x, c.y, c.z, 1);
            case "tnt" -> new TntEntity(w, c.x, c.y, c.z, null);
            case "falling_block" -> new FallingBlockEntity(w, c.x, c.y, c.z, state(c));
            default -> throw new IllegalArgumentException(c.kind);
        };
        e.setEntityId(c.id);
        Reflect.set(Entity.class, e, "random", new Random(c.seed));
        e.refreshPositionAndAngles(c.x, c.y, c.z, c.yaw, c.pitch);
        e.velocityX = c.vx;
        e.velocityY = c.vy;
        e.velocityZ = c.vz;
        e.onGround = c.onGround;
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
        w.spawnEntity(e);
        return e;
    }

    static double[] power(Case c) {
        if (c.power != null) {
            return c.power;
        }
        double l = Math.sqrt(c.vx * c.vx + c.vy * c.vy + c.vz * c.vz);
        return l == 0.0 ? new double[] {0, 0, 0} : new double[] {c.vx / l * 0.1, c.vy / l * 0.1, c.vz / l * 0.1};
    }

    private static BlockState state(Case c) {
        return net.minecraft.block.Block.getById(c.blockId).stateFromData(c.blockMeta);
    }

    private static ItemStack stack(String item) {
        return switch (item == null ? "stone" : item) {
            case "stone" -> new ItemStack(net.minecraft.block.Blocks.STONE);
            case "tnt" -> new ItemStack(net.minecraft.block.Blocks.TNT);
            case "diamond" -> new ItemStack(Items.DIAMOND);
            case "boat" -> new ItemStack(Items.BOAT);
            default -> throw new IllegalArgumentException(item);
        };
    }

    private static String header(Case c, Harness.Run run, Entity e) {
        String h = Recorder.header(c.world, run, Main.VERSION);
        Json j = new Json().beginObject();
        j.field("kind", c.kind);
        j.field("side", c.server ? "server" : "client");
        j.field("desc", c.desc);
        j.field("id", c.id);
        j.field("random_seed", c.seed);
        j.key("size").beginArray().f32(e.width).f32(e.height).endArray();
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
        if (e instanceof ItemEntity) {
            j.field("item", c.item != null ? c.item : "stone");
            j.field("fire_immune", false);
        }
        if (e instanceof TntEntity) {
            j.field("fuse", c.fuse);
        }
        if (e instanceof FallingBlockEntity) {
            j.key("block").beginArray().value(c.blockId).value(c.blockMeta).endArray();
            j.field("block_at_start", c.blockAtStart);
        }
        if (e instanceof FishingBobberEntity) {
            j.field("owner", true);
            j.key("owner_pos").beginArray().f64(run.player.x).f64(run.player.y).f64(run.player.z).endArray();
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
        hex3(j, "pos", e.x, e.y, e.z);
        hex3(j, "vel", e.velocityX, e.velocityY, e.velocityZ);
        j.key("rot").beginArray().value(hexF(e.yaw)).value(hexF(e.pitch)).endArray();
        j.field("ground", e.onGround);
        j.field("water", e.isTouchingWater());
        j.field("removed", e.removed);
        if (hit != null) {
            j.key("clip").beginObject();
            j.key("pos").beginArray().value(hit.getBlockPos().getX()).value(hit.getBlockPos().getY()).value(hit.getBlockPos().getZ()).endArray();
            j.field("face", hit.direction.name().toLowerCase());
            hex3(j, "loc", hit.pos.x, hit.pos.y, hit.pos.z);
            j.endObject();
        }
        if (e instanceof AbstractArrowEntity a) {
            j.field("in_ground", Reflect.getBoolean(AbstractArrowEntity.class, a, "inGround"));
            j.field("in_ground_time", Reflect.getInt(AbstractArrowEntity.class, a, "inGroundTime"));
            j.field("life", Reflect.getInt(AbstractArrowEntity.class, a, "life"));
        }
        if (e instanceof ItemEntity it) {
            j.field("age", Reflect.getInt(ItemEntity.class, it, "age"));
            j.field("no_physics", it.noClip);
        }
        if (e instanceof ExperienceOrbEntity o) {
            j.field("age", o.orbAge);
        }
        if (e instanceof FishingBobberEntity b) {
            j.field("state", ((Enum<?>) Reflect.get(FishingBobberEntity.class, b, "state")).ordinal());
            j.field("in_ground", Reflect.getBoolean(FishingBobberEntity.class, b, "inGround"));
            j.field("life", Reflect.getInt(FishingBobberEntity.class, b, "removalTimer"));
        }
        if (e instanceof TntEntity t) {
            // The countdown (fuseTimer), not getFuse() (the synced start value).
            j.field("fuse", t.getRemainingFuse());
        }
        if (e instanceof FallingBlockEntity fb) {
            j.field("time", fb.timeFalling);
        }
        if (!(e instanceof ThrowableEntity || e instanceof ExplosiveProjectileEntity || e instanceof AbstractArrowEntity)) {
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
        l.add(flat("egg_wall", "egg").at(0.5, 65.2, 0.5).vel(0.9, 0.1, 0.05).fill(6, 64, -3, 6, 68, 3, STONE).desc("into a stone wall"));
        l.add(pool("ender_pearl_water", "ender_pearl", WATER).at(0.5, 67, 0.5).vel(0.3, -0.2, 0.1).ticks(50).desc("into a water pool"));
        l.add(flat("experience_bottle_slab", "experience_bottle").at(0.5, 66, 0.5).vel(0.25, 0.2, 0.0)
                .fill(1, 64, -2, 4, 64, 2, STONE_SLAB, 0).desc("onto bottom slabs"));
        l.add(flat("splash_potion_fence", "splash_potion").at(0.5, 65.5, 0.5).vel(0.5, 0.05, 0.31)
                .fill(4, 64, -3, 4, 65, 4, FENCE).desc("against a fence line"));
        l.add(flat("lingering_potion_floor", "lingering_potion").at(0.5, 66.5, 0.5).vel(0.2, 0.3, -0.1).desc("a lingering potion onto the floor"));
        l.add(flat("snowball_cobweb", "snowball").at(0.5, 65.2, 0.5).vel(0.4, 0.0, 0.0).fill(3, 64, -1, 4, 66, 1, WEB)
                .desc("through cobwebs (no collision box: no hit)"));
        l.add(flat("ender_pearl_ceiling", "ender_pearl").at(0.5, 64.5, 0.5).vel(0.1, 0.9, 0.0).fill(-3, 68, -3, 3, 68, 3, STONE)
                .desc("up into a ceiling (the client's copy flies on through)"));
        l.add(flat("snowball_hopper", "snowball").at(0.5, 66.5, 0.5).vel(0.0, -0.4, 0.0).fill(0, 64, 0, 0, 64, 0, HOPPER)
                .desc("down into a hopper (ray box)"));
        l.add(flat("snowball_zero_rot", "snowball").at(0.5, 66, 0.5).vel(0.2, 0.3, -0.4).rot(0, 0).ticks(20)
                .desc("starts with no rotation"));
        Case floating = flat("snowball_no_gravity", "snowball").at(0.5, 66, 0.5).vel(0.3, 0.0, 0.2).ticks(20).desc("the no-gravity flag");
        floating.noGravity = true;
        l.add(floating);
        // --- arrows ---
        l.add(flat("arrow_floor", "arrow").at(0.5, 66.5, 0.5).vel(1.8, -0.5, 0.7).ticks(50).desc("shot into the floor, then stuck"));
        l.add(flat("arrow_wall", "arrow").at(0.5, 65.5, 0.5).vel(2.5, 0.2, 0.0).fill(8, 64, -3, 8, 70, 3, STONE).ticks(40)
                .desc("into a wall"));
        l.add(flat("arrow_high_arc", "arrow").at(0.5, 65.0, 0.5).vel(1.0, 1.2, -0.6).ticks(80).desc("a high arc"));
        l.add(pool("arrow_water", "arrow", WATER).at(0.5, 67, 0.5).vel(1.5, -0.6, 0.0).ticks(40).desc("into water (inertia 0.6)"));
        l.add(flat("spectral_arrow_slab", "spectral_arrow").at(0.5, 66.5, 0.5).vel(0.9, -0.6, 0.2).fill(1, 64, -2, 4, 64, 2, STONE_SLAB, 0)
                .desc("into a bottom slab"));
        l.add(flat("tipped_arrow_floor", "tipped_arrow").at(0.5, 66.5, 0.5).vel(1.2, -0.3, 0.4).ticks(40)
                .desc("a tipped arrow (the client's particles draw from the entity random)"));
        l.add(flat("arrow_ceiling", "arrow").at(0.5, 64.5, 0.5).vel(0.3, 1.5, 0.1).fill(-3, 69, -3, 3, 69, 3, STONE).ticks(30)
                .desc("up into a ceiling (hangs there)"));
        l.add(flat("arrow_fence_post", "arrow").at(0.5, 65.3, 0.47).vel(1.2, 0.0, 0.0).fill(4, 64, 0, 4, 66, 0, FENCE)
                .desc("into a fence post"));
        l.add(flat("arrow_block_edge", "arrow").at(0.5, 65.7, 0.5).vel(1.0, -0.2, 0.0).fill(3, 64, -2, 3, 64, 2, STONE).ticks(40)
                .desc("grazes the top edge of a block"));
        l.add(flat("arrow_inside_block", "arrow").at(2.5, 64.5, 0.5).vel(0.4, 0.1, 0.0).fill(2, 64, 0, 2, 64, 0, STONE).ticks(10)
                .desc("starts inside a block (stuck at once)"));
        l.add(flat("arrow_soul_sand", "arrow").at(0.5, 64.93, 0.5).vel(0.8, 0.0, 0.0).fill(-3, 64, -3, 8, 64, 3, SOUL_SAND).ticks(20)
                .desc("skims soul sand (block contact slows it)"));
        l.add(flat("arrow_zero_rot", "arrow").at(0.5, 66, 0.5).vel(1.0, 0.4, 0.6).rot(0, 0).ticks(20)
                .desc("no rotation: the first tick takes it from the motion"));
        Case arrowFloat = flat("arrow_no_gravity", "arrow").at(0.5, 66, 0.5).vel(1.0, 0.0, 0.3).ticks(20).desc("the no-gravity flag");
        arrowFloat.noGravity = true;
        l.add(arrowFloat);
        // --- hurting projectiles ---
        l.add(flat("small_fireball_line", "small_fireball").at(0.5, 65.5, 0.5).vel(0.1, 0.0, 0.05).ticks(40)
                .fill(14, 64, -6, 14, 70, 6, STONE).desc("accelerating towards a wall"));
        l.add(flat("fireball_down", "fireball").at(0.5, 70, 0.5).vel(0.05, -0.08, 0.0).ticks(40).desc("a large fireball down to the floor"));
        l.add(pool("fireball_water", "fireball", WATER).at(0.5, 66, 0.5).vel(0.05, -0.1, 0.02).ticks(40)
                .desc("through water (inertia 0.8)"));
        l.add(flat("dragon_fireball", "dragon_fireball").at(0.5, 66, 0.5).vel(0.3, 0.0, 0.3).ticks(30).desc("a dragon fireball"));
        l.add(pool("dragon_fireball_water", "dragon_fireball", WATER).at(0.5, 66, 0.5).vel(0.05, -0.1, 0.02).ticks(30)
                .desc("a dragon fireball through water"));
        l.add(flat("wither_skull", "wither_skull").at(0.5, 66, 0.5).vel(0.2, -0.02, -0.1).ticks(30).desc("a wither skull"));
        Case dangerous = flat("wither_skull_dangerous", "wither_skull").at(0.5, 66, 0.5).vel(0.2, -0.02, -0.1).ticks(30)
                .desc("a dangerous (blue) wither skull: inertia 0.73");
        dangerous.dangerous = true;
        l.add(dangerous);
        l.add(flat("fireball_no_motion", "small_fireball").at(0.5, 66, 0.5).vel(0, 0, 0).ticks(10).desc("no motion, no power"));
        Case cross = flat("fireball_cross_power", "fireball").at(0.5, 66, 0.5).vel(0.4, 0.0, 0.0).ticks(30)
                .desc("power across the motion");
        cross.power = new double[] {0.0, 0.03, 0.08};
        l.add(cross);
        l.add(flat("fireball_build_limit", "fireball").at(0.5, 250, 0.5).vel(0.0, 0.8, 0.0).ticks(20)
                .desc("up through the build limit (a server removes it outside y 0..255)"));
        // --- fishing bobber ---
        l.add(pool("bobber_water", "fishing_bobber", WATER).at(0.5, 67, 0.5).vel(0.2, 0.1, 0.1).ticks(60)
                .desc("cast into water: flying, then bobbing (a server case ends at the bite logic)"));
        l.add(flat("bobber_ground", "fishing_bobber").at(0.5, 66, 0.5).vel(0.3, 0.2, 0.1).ticks(40).desc("cast onto the ground"));
        l.add(flat("bobber_wall", "fishing_bobber").at(0.5, 65.5, 0.5).vel(0.6, 0.1, 0.0).ticks(30)
                .fill(4, 64, -2, 4, 68, 2, STONE).desc("cast into a wall"));
        // --- item entities ---
        l.add(item(flat("item_drop", "item").at(0.5, 66, 0.5).vel(0.1, 0.2, 0.05).ticks(40).desc("dropped, bounces and slides to rest"), "stone"));
        l.add(item(flat("item_ice", "item").at(0.5, 65.2, 0.5).vel(0.3, 0.0, 0.1).ticks(60).fill(-6, 63, -6, 12, 63, 6, ICE)
                .desc("slides on ice"), "stone"));
        l.add(item(flat("item_slime", "item").at(0.5, 70, 0.5).vel(0.02, 0.0, 0.0).ticks(60).fill(-3, 63, -3, 3, 63, 3, SLIME)
                .desc("falls onto slime"), "stone"));
        l.add(item(flat("item_bed", "item").at(0.5, 70, 0.5).vel(0.0, 0.0, 0.0).ticks(50).fill(0, 64, 0, 0, 64, 0, BED, 0)
                .desc("falls onto a bed (bounces)"), "stone"));
        l.add(item(pool("item_water", "item", WATER).at(0.5, 67, 0.5).vel(0.05, 0.0, 0.0).ticks(80).desc("falls into water and floats up"), "stone"));
        l.add(item(flowing("item_flowing", "item").at(0.5, 65.1, 0.5).vel(0.0, 0.0, 0.0).ticks(60).desc("carried by flowing water"), "stone"));
        l.add(item(pool("item_lava", "item", LAVA).at(0.5, 67, 0.5).vel(0.05, 0.0, 0.0).ticks(60).desc("into lava (burns up)"), "stone"));
        l.add(item(flat("item_in_block", "item").at(2.5, 64.2, 0.5).vel(0.0, 0.0, 0.0).ticks(30).fill(1, 64, -1, 3, 65, 1, STONE)
                .fill(2, 65, 0, 2, 65, 0, AIR).desc("spawned inside stone: pushed out"), "stone"));
        l.add(item(flat("item_soul_sand", "item").at(0.5, 65.0, 0.5).vel(0.25, 0.0, 0.0).ticks(40).fill(-3, 63, -3, 6, 63, 3, SOUL_SAND)
                .desc("on soul sand"), "stone"));
        l.add(item(flat("item_cobweb", "item").at(0.5, 67.0, 0.5).vel(0.1, 0.0, 0.0).ticks(40).fill(0, 64, 0, 1, 66, 0, WEB)
                .desc("falls through cobwebs"), "stone"));
        l.add(item(flat("item_slab_edge", "item").at(0.5, 64.7, 0.5).vel(0.12, 0.0, 0.0).ticks(40).fill(-1, 64, -1, 1, 64, 1, STONE_SLAB, 0)
                .desc("slides off a slab edge"), "stone"));
        l.add(item(flat("item_wall_bounce", "item").at(0.5, 65.0, 0.5).vel(0.4, 0.1, 0.13).ticks(40).fill(3, 64, -3, 3, 66, 3, STONE)
                .desc("into a wall"), "boat"));
        l.add(item(flat("item_cactus", "item").at(0.5, 67.0, 0.5).vel(0.0, 0.0, 0.0).ticks(30).fill(0, 64, 0, 0, 65, 0, CACTUS)
                .desc("onto a cactus"), "stone"));
        Case itemFloat = item(flat("item_no_gravity", "item").at(0.5, 66, 0.5).vel(0.1, 0.05, 0.0).ticks(30).desc("the no-gravity flag"), "stone");
        itemFloat.noGravity = true;
        l.add(itemFloat);
        // --- experience orbs ---
        l.add(flat("orb_drop", "experience_orb").at(0.5, 66, 0.5).vel(0.1, 0.2, 0.05).ticks(40).desc("an orb falls and slides"));
        l.add(pool("orb_water", "experience_orb", WATER).at(0.5, 66, 0.5).vel(0.0, 0.0, 0.0).ticks(60).desc("an orb under water rises"));
        Case orbLava = pool("orb_lava", "experience_orb", LAVA).at(0.5, 66, 0.5).vel(0.0, 0.0, 0.0).ticks(30)
                .desc("an orb in lava jumps randomly");
        orbLava.seed = 7;
        l.add(orbLava);
        l.add(flat("orb_in_block", "experience_orb").at(2.5, 64.0, 0.5).vel(0.0, 0.0, 0.0).ticks(30).fill(1, 64, -1, 3, 65, 1, STONE)
                .desc("an orb inside stone"));
        l.add(flat("orb_slime", "experience_orb").at(0.5, 69, 0.5).vel(0.0, 0.0, 0.0).ticks(50).fill(-2, 63, -2, 2, 63, 2, SLIME)
                .desc("an orb onto slime"));
        // --- primed TNT and falling blocks ---
        l.add(flat("tnt_drop", "tnt").at(0.5, 66, 0.5).vel(0.02, 0.2, -0.02).ticks(60).desc("primed TNT hops and settles"));
        l.add(pool("tnt_water", "tnt", WATER).at(0.5, 66, 0.5).vel(0.0, 0.0, 0.0).ticks(40).desc("primed TNT in water"));
        Case fuse = flat("tnt_fuse", "tnt").at(0.5, 64, 0.5).vel(0.0, 0.0, 0.0).ticks(20).desc("a short fuse runs out");
        fuse.fuse = 5;
        l.add(fuse);
        Case sand = flat("falling_sand", "falling_block").at(0.5, 70, 0.5).vel(0.0, 0.0, 0.0).ticks(30)
                .desc("falling sand (its block at the start: the server keeps it, both sides clear the block)");
        sand.blockAtStart = true;
        l.add(sand);
        l.add(flat("falling_sand_no_block", "falling_block").at(0.5, 70, 0.5).vel(0.05, 0.0, 0.0).ticks(30)
                .desc("falling sand where its block is not (a server removes it at once)"));
        Case gravel = pool("falling_gravel_water", "falling_block", WATER).at(0.5, 70, 0.5).vel(0.0, 0.0, 0.0).ticks(40)
                .desc("falling gravel into water");
        gravel.blockId = GRAVEL;
        gravel.blockAtStart = true;
        l.add(gravel);
        Case concrete = pool("falling_concrete_powder_water", "falling_block", WATER).at(0.5, 70, 0.5).vel(0.0, 0.0, 0.0).ticks(40)
                .desc("falling concrete powder into water");
        concrete.blockId = CONCRETE_POWDER;
        concrete.blockMeta = 3;
        concrete.blockAtStart = true;
        l.add(concrete);
        Case anvil = flat("falling_anvil_slab", "falling_block").at(0.5, 69, 0.5).vel(0.0, 0.0, 0.0).ticks(30)
                .fill(0, 64, 0, 0, 64, 0, STONE_SLAB, 0).desc("a falling anvil onto a slab");
        anvil.blockId = ANVIL;
        anvil.blockMeta = 1;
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
        c.fill(-16, FLOOR_Y, -16, 16, FLOOR_Y, 16, STONE);
        return c;
    }

    private static Case pool(String name, String kind, int fluid) {
        Case c = flat(name, kind);
        c.fill(-4, FLOOR_Y - 4, -4, 4, FLOOR_Y - 4, 4, STONE);
        c.fill(-4, FLOOR_Y - 3, -4, 4, FLOOR_Y, 4, fluid);
        return c;
    }

    private static Case flowing(String name, String kind) {
        Case c = flat(name, kind);
        c.fill(-4, FLOOR_Y + 1, -1, -3, FLOOR_Y + 1, 1, STONE);
        c.fill(-3, FLOOR_Y + 2, 0, -3, FLOOR_Y + 2, 0, WATER);
        c.fill(-2, FLOOR_Y + 1, 0, -2, FLOOR_Y + 1, 0, FLOWING_WATER, 1);
        for (int x = -1; x <= 5; x++) {
            c.fill(x, FLOOR_Y + 1, 0, x, FLOOR_Y + 1, 0, FLOWING_WATER, Math.min(7, x + 3));
        }
        return c;
    }

    // ------------------------------------------------------------------------------------------
    // Seeded random cases

    private record Entry(int id, int[] metas, int weight) {}

    private static int[] range(int lo, int hi) {
        int[] r = new int[hi - lo + 1];
        for (int i = 0; i < r.length; i++) {
            r[i] = lo + i;
        }
        return r;
    }

    private static final int[] M0 = {0};

    /** Floor materials (projectile-inert blocks only). */
    private static final Entry[] FLOOR = {
            new Entry(STONE, M0, 30), new Entry(GRASS, M0, 4), new Entry(ICE, M0, 5), new Entry(PACKED_ICE, M0, 3),
            new Entry(SLIME, M0, 5), new Entry(SOUL_SAND, M0, 5), new Entry(DOUBLE_STONE_SLAB, M0, 2), new Entry(GLASS, M0, 2),
            new Entry(WATER, M0, 6), new Entry(LAVA, M0, 2), new Entry(AIR, M0, 3), new Entry(STONE_SLAB, range(0, 7), 4),
            new Entry(LEAVES, range(4, 7), 1), new Entry(SNOW, M0, 1), new Entry(GLOWSTONE, M0, 1), new Entry(SAND, range(0, 1), 1),
            new Entry(GRASS_PATH, M0, 2), new Entry(CONCRETE, range(0, 15), 1), new Entry(MAGMA, M0, 1), new Entry(FROSTED_ICE, range(0, 3), 1),
    };

    /** Obstacles (random meta each). */
    private static final Entry[] FEATURE = {
            new Entry(STONE, M0, 12), new Entry(STONE_SLAB, range(0, 15), 8), new Entry(WOODEN_SLAB, range(0, 13), 3),
            new Entry(OAK_STAIRS, range(0, 7), 6), new Entry(STONE_BRICK_STAIRS, range(0, 7), 2), new Entry(FENCE, M0, 5),
            new Entry(NETHER_BRICK_FENCE, M0, 2), new Entry(FENCE_GATE, range(0, 7), 2), new Entry(COBBLESTONE_WALL, range(0, 1), 3),
            new Entry(GLASS_PANE, M0, 4), new Entry(STAINED_GLASS_PANE, range(0, 15), 1), new Entry(IRON_BARS, M0, 2),
            new Entry(SNOW_LAYER, range(0, 7), 4), new Entry(CARPET, range(0, 15), 2), new Entry(WEB, M0, 3),
            new Entry(LADDER, range(2, 5), 3), new Entry(VINE, range(0, 15), 2), new Entry(SOUL_SAND, M0, 2), new Entry(SLIME, M0, 2),
            new Entry(ICE, M0, 1), new Entry(CACTUS, range(0, 15), 1), new Entry(CAKE, range(0, 6), 1), new Entry(ENCHANTING_TABLE, M0, 1),
            new Entry(DAYLIGHT_DETECTOR, range(0, 15), 1), new Entry(TRAPDOOR, range(0, 15), 3), new Entry(IRON_TRAPDOOR, range(0, 15), 1),
            new Entry(HOPPER, range(0, 5), 2), new Entry(END_PORTAL_FRAME, range(0, 7), 1), new Entry(BREWING_STAND, range(0, 7), 1),
            new Entry(FLOWER_POT, M0, 1), new Entry(BED, range(0, 15), 2), new Entry(LILY_PAD, M0, 1), new Entry(WATER, range(0, 7), 4),
            new Entry(FLOWING_WATER, range(0, 7), 1), new Entry(GLOWSTONE, M0, 1), new Entry(END_ROD, range(0, 5), 1),
            new Entry(PURPUR_SLAB, range(0, 8), 1), new Entry(GRASS_PATH, M0, 1), new Entry(CHORUS_PLANT, M0, 1), new Entry(AIR, M0, 3),
    };

    private static final String[] KINDS = {
            "snowball", "egg", "ender_pearl", "experience_bottle", "splash_potion", "lingering_potion", "arrow", "arrow",
            "tipped_arrow", "spectral_arrow", "small_fireball", "fireball", "dragon_fireball", "wither_skull", "fishing_bobber",
            "fishing_bobber", "item", "item", "item", "experience_orb", "experience_orb", "tnt", "falling_block",
    };

    private static Entry pick(Rng r, Entry[] table) {
        int total = 0;
        for (Entry e : table) {
            total += e.weight;
        }
        int x = r.nextInt(total);
        for (Entry e : table) {
            x -= e.weight;
            if (x < 0) {
                return e;
            }
        }
        throw new AssertionError();
    }

    private static void fill(Case c, Rng r, Entry e, int x0, int y0, int z0, int x1, int y1, int z1) {
        c.fill(x0, y0, z0, x1, y1, z1, e.id, e.metas[r.nextInt(e.metas.length)]);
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
        c.fill(ox - size, floorY, oz - size, ox + size, floorY, oz + size, STONE);
        for (int i = r.range(0, 8); i > 0; i--) {
            Entry b = pick(r, FLOOR);
            int x0 = ox + r.range(-size, size), z0 = oz + r.range(-size, size);
            fill(c, r, b, x0, floorY, z0, x0 + r.range(0, 5), floorY, z0 + r.range(0, 5));
        }
        for (int i = r.range(0, 10); i > 0; i--) {
            Entry b = pick(r, FEATURE);
            int x = ox + r.range(-size + 1, size - 1), z = oz + r.range(-size + 1, size - 1), y = floorY + 1 + r.range(0, 3);
            switch (r.nextInt(4)) {
                case 0 -> fill(c, r, b, x, y, z, x + r.range(0, 4), y, z);
                case 1 -> fill(c, r, b, x, y, z, x, y, z + r.range(0, 4));
                case 2 -> fill(c, r, b, x, floorY + 1, z, x, floorY + r.range(1, 5), z);
                default -> fill(c, r, b, x, y, z, x, y, z);
            }
        }
        if (r.chance(0.35)) {
            boolean lava = r.chance(0.25);
            int px = ox + r.range(-4, 4), pz = oz + r.range(-4, 4), w = r.range(1, 3), d = r.range(1, 4);
            c.fill(px - w - 1, floorY - d - 1, pz - w - 1, px + w + 1, floorY, pz + w + 1, STONE);
            c.fill(px - w, floorY - d, pz - w, px + w, floorY + r.range(-1, 1), pz + w, lava ? LAVA : WATER);
        }
        if (r.chance(0.2)) {
            int fx = ox + r.range(-5, 5), fz = oz + r.range(-5, 5);
            c.fill(fx, floorY + 1, fz, fx, floorY + 1, fz, STONE);
            c.fill(fx, floorY + 2, fz, fx, floorY + 2, fz, WATER);
            for (int i = 1; i <= r.range(2, 6); i++) {
                int dz = (i & 1) == 0 ? 0 : 1;
                c.fill(fx + i, floorY + 1, fz + dz, fx + i, floorY + 1, fz + dz, FLOWING_WATER, Math.min(7, i));
            }
        }
        if (r.chance(0.3)) {
            Entry wall = r.pick(new Entry[] {new Entry(STONE, M0, 1), new Entry(GLASS, M0, 1), new Entry(PLANKS, range(0, 5), 1),
                    new Entry(STONE_SLAB, range(0, 15), 1), new Entry(FENCE, M0, 1), new Entry(WEB, M0, 1), new Entry(SLIME, M0, 1)});
            int wx = ox + (r.chance(0.5) ? size : -size), h = r.range(1, 6);
            fill(c, r, wall, wx, floorY + 1, oz - size, wx, floorY + h, oz + size);
        }
        if (r.chance(0.15)) {
            int cy = floorY + r.range(4, 9);
            Entry ceil = r.pick(new Entry[] {new Entry(STONE, M0, 1), new Entry(SLIME, M0, 1), new Entry(GLASS, M0, 1)});
            fill(c, r, ceil, ox - size, cy, oz - size, ox + size, cy, oz + size);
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
            Entry b = r.pick(new Entry[] {new Entry(SAND, range(0, 1), 1), new Entry(GRAVEL, M0, 1), new Entry(ANVIL, range(0, 11), 1),
                    new Entry(CONCRETE_POWDER, range(0, 15), 1)});
            c.blockId = b.id;
            c.blockMeta = b.metas[r.nextInt(b.metas.length)];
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
            c.item = r.pick(new String[] {"stone", "diamond", "boat", "tnt"});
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
    // Launch velocities: the items' shooting calls (ThrowableEntity.setProperties /
    // AbstractArrowEntity.method_13278 from the shooter's rotation, the shooter's own motion added),
    // the bobber's constructor, the aimed fireball constructor and PlayerEntity.dropStack.

    private static long launchSeed;

    private static void reseed(Entity e) {
        Reflect.set(Entity.class, e, "random", new Random(launchSeed));
    }

    private static Entity projectile(String kind, World w, net.minecraft.entity.player.PlayerEntity p) {
        return switch (kind) {
            case "snowball" -> new SnowballEntity(w, p);
            case "egg" -> new EggEntity(w, p);
            case "ender_pearl" -> new EnderPearlEntity(w, p);
            case "experience_bottle" -> new ExperienceBottleEntity(w, p);
            case "splash_potion" -> new PotionEntity(w, p, potion(Items.SPLASH_POTION));
            case "lingering_potion" -> new PotionEntity(w, p, potion(Items.LINGERING_POTION));
            case "arrow" -> new ArrowEntity(w, p);
            case "spectral_arrow" -> new SpectralArrowEntity(w, p);
            default -> throw new IllegalArgumentException(kind);
        };
    }

    private static void shoot(Entity e, net.minecraft.entity.player.PlayerEntity p, float pitch, float yaw, float offset, float power,
            float uncertainty, long seed) {
        Reflect.set(Entity.class, e, "random", new Random(seed));
        if (e instanceof ThrowableEntity t) {
            t.setProperties(p, pitch, yaw, offset, power, uncertainty);
        } else {
            ((AbstractArrowEntity) e).method_13278(p, pitch, yaw, offset, power, uncertainty);
        }
    }

    /**
     * Per line: a projectile shot by the run's player through the real shooting call (the player's
     * rotation, motion and on-ground flag), with no spread ({@code vel}) and with spread from a seeded
     * entity random ({@code vel_spread}); bobbers through their real constructor (seeded random);
     * fireball directions through the real aimed constructor; item drops through the real
     * {@code dropStack} with a seeded player random.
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
        String[] kinds = {"snowball", "egg", "ender_pearl", "experience_bottle", "splash_potion", "lingering_potion", "arrow", "spectral_arrow"};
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
            player.velocityX = mx;
            player.velocityY = my;
            player.velocityZ = mz;
            player.onGround = onGround;
            Entity exact = projectile(kind, run.world, player);
            shoot(exact, player, pitch, yaw, offset, power, 0.0f, rseed);
            Entity spread = projectile(kind, run.world, player);
            shoot(spread, player, pitch, yaw, offset, power, uncertainty, rseed);
            Json j = new Json().beginObject();
            j.field("type", "launch").field("kind", kind);
            j.fieldF32("yaw", yaw).fieldF32("pitch", pitch).fieldF32("offset", offset).fieldF32("power", power)
                    .fieldF32("uncertainty", uncertainty);
            j.key("shooter_pos").beginArray().f64(px).f64(py).f64(pz).endArray();
            j.fieldF32("eye_height", player.getEyeHeight());
            j.key("shooter_motion").beginArray().f64(mx).f64(my).f64(mz).endArray();
            j.field("on_ground", onGround).field("random_seed", rseed);
            j.key("pos").beginArray().f64(exact.x).f64(exact.y).f64(exact.z).endArray();
            j.key("vel").beginArray().f64(exact.velocityX).f64(exact.velocityY).f64(exact.velocityZ).endArray();
            j.fieldF32("rot_yaw", exact.yaw).fieldF32("rot_pitch", exact.pitch);
            j.key("vel_spread").beginArray().f64(spread.velocityX).f64(spread.velocityY).f64(spread.velocityZ).endArray();
            sink.accept(j.endObject().toString());
        }
        player.velocityX = 0;
        player.velocityY = 0;
        player.velocityZ = 0;
        player.onGround = false;
        for (int i = 0; i < count / 4; i++) {
            float yaw = (float) between(r, -720, 720), pitch = (float) between(r, -90, 90);
            float prevYaw = yaw + (float) between(r, -30, 30), prevPitch = pitch + (float) between(r, -10, 10);
            if (i % 2 == 0) {
                prevYaw = yaw;
                prevPitch = pitch;
            }
            double px = between(r, -3, 3), py = 64 + between(r, 0, 3), pz = between(r, -3, 3);
            long rseed = r.nextLong();
            player.refreshPositionAndAngles(px, py, pz, yaw, pitch);
            player.prevYaw = prevYaw;
            player.prevPitch = prevPitch;
            launchSeed = rseed;
            FishingBobberEntity b = new FishingBobberEntity(run.world, player) {
                @Override
                public void initDataTracker() {
                    super.initDataTracker();
                    reseed(this);
                }
            };
            Json j = new Json().beginObject();
            j.field("type", "bobber");
            j.fieldF32("yaw", yaw).fieldF32("pitch", pitch).fieldF32("prev_yaw", prevYaw).fieldF32("prev_pitch", prevPitch);
            j.key("shooter_pos").beginArray().f64(px).f64(py).f64(pz).endArray();
            j.fieldF32("eye_height", player.getEyeHeight());
            j.field("random_seed", rseed);
            j.key("pos").beginArray().f64(b.x).f64(b.y).f64(b.z).endArray();
            j.key("vel").beginArray().f64(b.velocityX).f64(b.velocityY).f64(b.velocityZ).endArray();
            j.fieldF32("rot_yaw", b.yaw).fieldF32("rot_pitch", b.pitch);
            sink.accept(j.endObject().toString());
        }
        for (int i = 0; i < count / 4; i++) {
            float yaw = (float) between(r, -720, 720), pitch = (float) between(r, -90, 90);
            double px = between(r, -3, 3), py = 64 + between(r, 0, 3), pz = between(r, -3, 3);
            double dx = between(r, -20, 20), dy = between(r, -10, 10), dz = between(r, -20, 20);
            String kind = r.pick(new String[] {"small_fireball", "fireball", "dragon_fireball", "wither_skull"});
            long rseed = r.nextLong();
            player.refreshPositionAndAngles(px, py, pz, yaw, pitch);
            launchSeed = rseed;
            ExplosiveProjectileEntity h = switch (kind) {
                case "small_fireball" -> new SmallFireballEntity(run.world, player, dx, dy, dz) {
                    @Override
                    public void initDataTracker() {
                        super.initDataTracker();
                        reseed(this);
                    }
                };
                case "fireball" -> new FireballEntity(run.world, player, dx, dy, dz) {
                    @Override
                    public void initDataTracker() {
                        super.initDataTracker();
                        reseed(this);
                    }
                };
                case "dragon_fireball" -> new DragonFireballEntity(run.world, player, dx, dy, dz) {
                    @Override
                    public void initDataTracker() {
                        super.initDataTracker();
                        reseed(this);
                    }
                };
                default -> new WitherSkullEntity(run.world, player, dx, dy, dz) {
                    @Override
                    public void initDataTracker() {
                        super.initDataTracker();
                        reseed(this);
                    }
                };
            };
            Json j = new Json().beginObject();
            j.field("type", "aimed").field("kind", kind);
            j.fieldF32("yaw", yaw).fieldF32("pitch", pitch);
            j.key("shooter_pos").beginArray().f64(px).f64(py).f64(pz).endArray();
            j.key("dir").beginArray().f64(dx).f64(dy).f64(dz).endArray();
            j.field("random_seed", rseed);
            j.key("pos").beginArray().f64(h.x).f64(h.y).f64(h.z).endArray();
            j.key("vel").beginArray().f64(h.velocityX).f64(h.velocityY).f64(h.velocityZ).endArray();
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
            ItemEntity it = player.dropStack(new ItemStack(net.minecraft.block.Blocks.STONE), randomly, false);
            Json j = new Json().beginObject();
            j.field("type", "drop").fieldF32("yaw", yaw).fieldF32("pitch", pitch).field("randomly", randomly).field("random_seed", rseed);
            j.key("pos").beginArray().f64(it.x).f64(it.y).f64(it.z).endArray();
            j.key("vel").beginArray().f64(it.velocityX).f64(it.velocityY).f64(it.velocityZ).endArray();
            j.key("player_pos").beginArray().f64(player.x).f64(player.y).f64(player.z).endArray();
            j.fieldF32("eye_height", player.getEyeHeight());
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
     * spectral arrow the same way.
     */
    static List<Case> burning() {
        List<Case> l = new ArrayList<>();
        String[][] shots = {{"arrow", "0.05", "-1.2"}, {"arrow", "0.0", "-0.1"}, {"spectral_arrow", "0.1", "-0.9"}};
        int k = 0;
        for (String[] s : shots) {
            Case c = pool("burning_" + s[0] + "_into_water_" + k++, s[0], WATER).at(0.5, 71.5, 0.5)
                    .vel(Double.parseDouble(s[1]), Double.parseDouble(s[2]), 0.03)
                    .fill(-4, 68, -4, 4, 68, 4, LAVA).ticks(60).desc("through a lava layer into a water pool");
            l.add(c);
        }
        // Items moved by Entity.move: a burning one that gets wet is put out at the end of its move.
        // The lava lies right on the water.
        String[] speeds = {"-0.2", "-0.6", "-1.1", "-1.7", "-2.6"};
        for (String v : speeds) {
            Case c = item(pool("burning_item_stone_" + v.substring(1).replace('.', '_'), "item", WATER).at(0.5, 69.5, 0.5)
                    .vel(0.02, Double.parseDouble(v), 0.01).fill(-4, 64, -4, 4, 64, 4, LAVA).ticks(40)
                    .desc("an item of stone falls through lava lying on water"), "stone");
            l.add(c);
        }
        // Items burn up in lava here; falling gravel takes no damage, so it reaches the water burning.
        for (String v : new String[] {"-0.4", "-1.3"}) {
            Case c = pool("burning_falling_gravel_" + v.substring(1).replace('.', '_'), "falling_block", WATER).at(0.5, 69.5, 0.5)
                    .vel(0.0, Double.parseDouble(v), 0.0).fill(-4, 64, -4, 4, 64, 4, LAVA).ticks(40)
                    .desc("falling gravel through lava lying on water");
            c.blockId = GRAVEL;
            c.blockAtStart = true;
            l.add(c);
        }
        // Items through a layer of fire blocks right on the water: a fire block costs one health a
        // tick (lava burns an item up), and an item's own water check does not put it out, so the
        // server's item reaches the water burning and its move puts it out.
        String[] fireSpeeds = {"-0.3", "-0.5", "-0.8", "-1.1", "-1.7"};
        for (String v : fireSpeeds) {
            Case c = item(pool("burning_item_fire_" + v.substring(1).replace('.', '_'), "item", WATER).at(0.5, 66.5, 0.5)
                    .vel(0.02, Double.parseDouble(v), 0.01).fill(-4, 64, -4, 4, 64, 4, FIRE).ticks(30)
                    .desc("an item of stone falls through fire lying on water"), "stone");
            l.add(c);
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
                    .fill(4, 64, -2, 4, 67, 2, STONE).ticks(n + 30).desc("into a wall, its block removed at tick " + n);
            wall.airAt.add(new int[] {n, 4, 65, 0});
            l.add(wall);
            Case floor = flat("arrow_unstuck_floor_" + n, "arrow").at(0.5, 67.5, 0.5).vel(0.6, -1.2, 0.3)
                    .fill(-3, 64, -3, 4, 64, 3, PLANKS).ticks(n + 30).desc("into a raised floor, its block removed at tick " + n);
            floor.airAt.add(new int[] {n, 1, 64, 1});
            l.add(floor);
            Case ceiling = flat("arrow_unstuck_ceiling_" + n, "arrow").at(0.5, 64.5, 0.5).vel(0.2, 1.4, -0.1)
                    .fill(-3, 68, -3, 3, 68, 3, STONE).ticks(n + 40).desc("up into a ceiling, its block removed at tick " + n);
            ceiling.airAt.add(new int[] {n, 1, 68, 0});
            l.add(ceiling);
            // Lone blocks: no other block within the arrow's grown box once its own is gone.
            Case lw = flat("arrow_unstuck_lone_wall_" + n, "arrow").at(0.5, 65.5, 0.5).vel(1.5, 0.1, 0.2)
                    .fill(4, 65, 0, 4, 65, 0, STONE).ticks(n + 30).desc("into a lone block, removed at tick " + n);
            lw.airAt.add(new int[] {n, 4, 65, 0});
            l.add(lw);
            Case lf = flat("arrow_unstuck_lone_top_" + n, "arrow").at(0.5, 67.5, 0.5).vel(0.6, -1.2, 0.3)
                    .fill(1, 64, 1, 1, 64, 1, PLANKS).ticks(n + 30).desc("down into a lone block's top, removed at tick " + n);
            lf.airAt.add(new int[] {n, 1, 64, 1});
            l.add(lf);
            Case lc = flat("arrow_unstuck_lone_bottom_" + n, "arrow").at(0.5, 64.5, 0.5).vel(0.2, 1.4, -0.1)
                    .fill(1, 68, 0, 1, 68, 0, STONE).ticks(n + 40).desc("up into a lone block's bottom, removed at tick " + n);
            lc.airAt.add(new int[] {n, 1, 68, 0});
            l.add(lc);
        }
        int[][] drops = {{100, 0}, {110, 5}, {130, 14}};
        for (int[] d : drops) {
            Case c = pool("falling_concrete_powder_high_" + d[0], "falling_block", WATER).at(0.5, d[0], 0.5)
                    .vel(0.0, 0.0, 0.0).ticks(80).desc("concrete powder dropped from y " + d[0] + " into a water pool");
            c.blockId = CONCRETE_POWDER;
            c.blockMeta = d[1];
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
    // Fishing (added for ghast 0.5.4): the hooked entity on the client

    /**
     * The hooked entity of a fishing case, applied before each tick the way the client's packet
     * handlers apply it: the tracked {@code HOOK_ENTITY_ID} through {@code DataTracker.set} (so
     * {@code onTrackedDataSet} runs: {@code caughtEntity}), and an armor stand the bobber is hooked to,
     * moved by a random walk each tick and removed from the world at {@code unhookAt}. The tick record
     * gets a {@code "pre"} object with {@code hook} (the stand's position with the bottom of its box as
     * y, and its height, or {@code removed}) while hooked.
     */
    private static final class Fishing {
        static final int STAND_ID = 200;
        final Case c;
        final net.minecraft.client.world.ClientWorld world;
        final Entity bobber;
        final Rng walk;
        Entity stand;

        Fishing(Case c, net.minecraft.client.world.ClientWorld world, Entity bobber) {
            this.c = c;
            this.world = world;
            this.bobber = bobber;
            this.walk = new Rng(c.hookSeed);
        }

        @SuppressWarnings("unchecked")
        String before(int t) {
            Json j = new Json().beginObject();
            if (t == c.hookAt) {
                stand = new net.minecraft.entity.decoration.ArmorStandEntity(world, bobber.x + 0.3, bobber.y - 0.5, bobber.z + 0.2);
                stand.setEntityId(STAND_ID);
                world.addEntity(STAND_ID, stand);
                net.minecraft.entity.data.TrackedData<Integer> d =
                        (net.minecraft.entity.data.TrackedData<Integer>) Reflect.get(FishingBobberEntity.class, null, "HOOK_ENTITY_ID");
                bobber.getDataTracker().set(d, STAND_ID + 1);
            }
            if (stand != null) {
                if (t == c.unhookAt) {
                    world.removeEntity(STAND_ID);
                    stand = null;
                    j.key("hook").beginObject().field("removed", true).endObject();
                } else {
                    if (t > c.hookAt) {
                        stand.updatePosition(stand.x + walk.nextDouble() * 0.6 - 0.3, stand.y + walk.nextDouble() * 0.2 - 0.1,
                                stand.z + walk.nextDouble() * 0.6 - 0.3);
                    }
                    j.key("hook").beginObject();
                    hex3(j, "pos", stand.x, stand.getBoundingBox().minY, stand.z);
                    j.key("height").value(hexF(stand.height));
                    j.field("removed", false);
                    j.endObject();
                }
            }
            return j.endObject().toString();
        }
    }

    static List<Case> fishingHand() {
        Harness.init();
        List<Case> l = new ArrayList<>();
        Case hook = flat("fish_hooked", "fishing_bobber").at(0.5, 66, 0.5).vel(0.3, 0.2, 0.1).ticks(45)
                .desc("hooked to an armor stand while flying; the stand walks, then is removed");
        hook.seed = 3;
        hook.hookAt = 4;
        hook.unhookAt = 25;
        hook.hookSeed = 5;
        l.add(hook);
        Case hookBob = pool("fish_hooked_bobbing", "fishing_bobber", WATER).at(0.5, 64.6, 0.5).vel(0.0, -0.05, 0.0).ticks(50)
                .desc("hooked while bobbing (the state stays BOBBING), the stand is removed");
        hookBob.seed = 9;
        hookBob.hookAt = 15;
        hookBob.unhookAt = 35;
        hookBob.hookSeed = 6;
        l.add(hookBob);
        return l;
    }

    /** Seeded random fishing cases: a pool or open ground, a random hook schedule. */
    static Case fishingFuzz(long seed, int index, int ticks) {
        Harness.init();
        Rng r = new Rng(seed * 0x9E3779B97F4A7C15L + index + 77);
        r.nextLong();
        boolean water = r.chance(0.7);
        String name = "fish_s" + seed + "_" + index;
        Case c = water ? pool(name, "fishing_bobber", WATER) : flat(name, "fishing_bobber");
        c.at(r.nextDouble() * 4 - 2, FLOOR_Y + 0.6 + r.nextDouble() * 3, r.nextDouble() * 4 - 2)
                .vel(r.nextDouble() * 0.6 - 0.3, r.nextDouble() * 0.5 - 0.2, r.nextDouble() * 0.6 - 0.3).ticks(ticks);
        c.seed = r.nextLong();
        c.hookAt = 1 + r.nextInt(ticks);
        c.unhookAt = r.chance(0.6) ? c.hookAt + 1 + r.nextInt(ticks) : -1;
        c.hookSeed = r.nextLong();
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
        Main.write(dir.resolve("projectiles.jsonl.gz"), Projectiles::golden);
        Main.write(dir.resolve("projectile_launch.jsonl.gz"), sink -> launches(1, 200, sink));
        Main.write(dir.resolve("fishing.jsonl.gz"), Projectiles::fishingGolden);
    }

    /** {@code projectiles}, {@code projectiles-fuzz}, {@code projectile-launch}; false for other commands. */
    static boolean command(String cmd, ghast.oracle.Io.Args a, Path golden) throws IOException {
        switch (cmd) {
            case "projectiles" -> {
                String only = a.str("--only", null);
                Main.write(a.path("--out", golden.resolve("projectiles.jsonl.gz")), sink -> {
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
                Main.write(out, sink -> {
                    for (int i = 0; i < count; i++) {
                        run(fuzz(seed, i, ticks), sink);
                    }
                });
                return true;
            }
            case "projectile-launch" -> {
                Main.write(a.path("--out", golden.resolve("projectile_launch.jsonl.gz")),
                        sink -> launches(a.lng("--seed", 1), (int) a.lng("--count", 200), sink));
                return true;
            }
            case "fishing" -> {
                Main.write(a.path("--out", golden.resolve("fishing.jsonl.gz")), Projectiles::fishingGolden);
                return true;
            }
            case "fishing-fuzz" -> {
                long seed = a.lng("--seed", 2);
                int count = (int) a.lng("--count", 1000);
                int ticks = (int) a.lng("--ticks", 100);
                Path out = a.path("--out", Path.of("cache", Main.VERSION, "fuzz-fishing", "fishing_s" + seed + ".jsonl.gz"));
                Main.write(out, sink -> {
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
