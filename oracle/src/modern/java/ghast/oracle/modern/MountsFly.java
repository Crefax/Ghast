package ghast.oracle.modern;

import com.google.gson.JsonObject;
import ghast.oracle.Io;
import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import net.minecraft.core.BlockPos;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.protocol.game.ClientboundSetEntityDataPacket;
import net.minecraft.network.syncher.EntityDataAccessor;
import net.minecraft.network.syncher.SynchedEntityData;
import net.minecraft.tags.FluidTags;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.entity.TamableAnimal;
import net.minecraft.world.entity.animal.happyghast.HappyGhast;
import net.minecraft.world.entity.animal.nautilus.AbstractNautilus;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.Vec3;

import java.io.IOException;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Optional;

import static ghast.oracle.Scenario.BACK;
import static ghast.oracle.Scenario.FORWARD;
import static ghast.oracle.Scenario.JUMP;
import static ghast.oracle.Scenario.LEFT;
import static ghast.oracle.Scenario.RIGHT;
import static ghast.oracle.Scenario.SNEAK;
import static ghast.oracle.Scenario.SPRINT;

/**
 * The flying and swimming mounts the local player rides (added for ghast 0.5.2): the happy ghast,
 * the nautilus and the zombie nautilus. The mount is a real client entity (add-entity packet),
 * harnessed or saddled through the real equipment packet (body / saddle slot), with its attributes
 * from a real update-attributes packet and its flags ({@code STAYS_STILL}, the tame bit,
 * {@code DASH}) from real entity-data packets; the player boards it with a real set-passengers
 * packet (other passengers are real armor stands). The client then ticks the mount in the level's
 * own order ({@code ClientLevel.tickNonPassenger}: the mount, then its passengers) with the real
 * {@code LocalPlayer} input, jump bar and packets.
 *
 * <p>Faked, beyond what {@link Harness} fakes: nothing.
 *
 * <p>Golden files: {@code mounts_ghast.jsonl.gz} and {@code mounts_nautilus.jsonl.gz} (hand cases +
 * a small golden fuzz each); cached runs: {@code mounts-ghast-fuzz} into
 * {@code cache/<version>/fuzz-mounts-ghast/}, {@code mounts-nautilus-fuzz} into
 * {@code cache/<version>/fuzz-mounts-nautilus/}.
 */
final class MountsFly {
    private MountsFly() {}

    /** Entity id of the mount in every case (as in {@link Mounts}). */
    static final int MOUNT = Mounts.MOUNT;
    /** Entity id of an extra passenger (an armor stand). */
    static final int OTHER = 101;

    /** Entity data of a happy ghast: its {@code STAYS_STILL} flag (the server keeps it still). */
    record StaysStill(int id, boolean still) implements Scenario.VersionEvent {}

    /** Entity data of a tamable animal (a nautilus): the {@code TamableAnimal} flags byte (4 tame). */
    record TameFlags(int id, int flags) implements Scenario.VersionEvent {}

    /** Entity data of a nautilus: its {@code DASH} flag (the server echoes a dash). */
    record Dash(int id, boolean dash) implements Scenario.VersionEvent {}

    // ---- events ------------------------------------------------------------------------------------

    static boolean apply(Harness.Run run, Scenario.VersionEvent e) {
        if (e instanceof StaysStill s) {
            @SuppressWarnings("unchecked")
            EntityDataAccessor<Boolean> still = (EntityDataAccessor<Boolean>) Reflect.get(HappyGhast.class, null, "STAYS_STILL");
            Harness.listener.handleSetEntityData(Harness.roundTrip(ClientboundSetEntityDataPacket.STREAM_CODEC,
                    new ClientboundSetEntityDataPacket(s.id(), List.of(SynchedEntityData.DataValue.create(still, s.still())))));
            return true;
        }
        if (e instanceof TameFlags f) {
            @SuppressWarnings("unchecked")
            EntityDataAccessor<Byte> flags = (EntityDataAccessor<Byte>) Reflect.get(TamableAnimal.class, null, "DATA_FLAGS_ID");
            Harness.listener.handleSetEntityData(Harness.roundTrip(ClientboundSetEntityDataPacket.STREAM_CODEC,
                    new ClientboundSetEntityDataPacket(f.id(), List.of(SynchedEntityData.DataValue.create(flags, (byte) f.flags())))));
            return true;
        }
        if (e instanceof Dash d) {
            @SuppressWarnings("unchecked")
            EntityDataAccessor<Boolean> dash = (EntityDataAccessor<Boolean>) Reflect.get(AbstractNautilus.class, null, "DASH");
            Harness.listener.handleSetEntityData(Harness.roundTrip(ClientboundSetEntityDataPacket.STREAM_CODEC,
                    new ClientboundSetEntityDataPacket(d.id(), List.of(SynchedEntityData.DataValue.create(dash, d.dash())))));
            return true;
        }
        return false;
    }

    static boolean event(Json j, Scenario.VersionEvent e) {
        // Each with the entity data index of its accessor in this version (for replays that build
        // the packet themselves).
        if (e instanceof StaysStill s) {
            j.field("type", "stays_still").field("id", s.id()).field("still", s.still()).field("index", index(HappyGhast.class, "STAYS_STILL"));
        } else if (e instanceof TameFlags f) {
            j.field("type", "tame_flags").field("id", f.id()).field("flags", f.flags()).field("index", index(TamableAnimal.class, "DATA_FLAGS_ID"));
        } else if (e instanceof Dash d) {
            j.field("type", "dash").field("id", d.id()).field("dash", d.dash()).field("index", index(AbstractNautilus.class, "DASH"));
        } else {
            return false;
        }
        return true;
    }

    private static int index(Class<?> c, String field) {
        return ((EntityDataAccessor<?>) Reflect.get(c, null, field)).id();
    }

    static Scenario.VersionEvent read(JsonObject ev) {
        return switch (ev.get("type").getAsString()) {
            case "stays_still" -> new StaysStill(ev.get("id").getAsInt(), ev.get("still").getAsBoolean());
            case "tame_flags" -> new TameFlags(ev.get("id").getAsInt(), ev.get("flags").getAsInt());
            case "dash" -> new Dash(ev.get("id").getAsInt(), ev.get("dash").getAsBoolean());
            default -> null;
        };
    }

    // ---- recording ---------------------------------------------------------------------------------

    /**
     * The {@code vehicle} of a tick record when the player rides a happy ghast or a nautilus: the same
     * fields as {@link Mounts#record} (without the horse ones), plus the mount's own. False for other
     * vehicles.
     */
    static boolean record(Json j, Harness.Run run) {
        if (run.player.getVehicle() instanceof AbstractNautilus n) {
            living(j, run, n);
            j.field("saddled", n.isSaddled());
            j.field("tame", n.isTame());
            j.field("dash", n.isDashing());
            j.field("dash_cooldown", n.getJumpCooldown());
            j.fieldF32("jump_pending", Reflect.getFloat(AbstractNautilus.class, n, "playerJumpPendingScale"));
            j.endObject();
            return true;
        }
        if (!(run.player.getVehicle() instanceof HappyGhast m)) {
            return false;
        }
        living(j, run, m);
        j.field("harnessed", m.isWearingBodyArmor());
        j.field("stays_still", m.staysStill());
        j.field("seat", m.getPassengers().indexOf(run.player));
        j.endObject();
        return true;
    }

    /** The generic living-mount fields of {@link Mounts#record}; leaves the object open. */
    static void living(Json j, Harness.Run run, LivingEntity m) {
        j.key("vehicle").beginObject().field("id", m.getId()).field("type", BuiltInRegistries.ENTITY_TYPE.getKey(m.getType()).getPath());
        j.field("living", true);
        j.key("pos").beginArray().f64(m.getX()).f64(m.getY()).f64(m.getZ()).endArray();
        Vec3 v = m.getDeltaMovement();
        j.key("vel").beginArray().f64(v.x).f64(v.y).f64(v.z).endArray();
        j.fieldF32("yaw", m.getYRot()).fieldF32("pitch", m.getXRot());
        AABB b = m.getBoundingBox();
        j.key("bb").beginArray().f64(b.minX).f64(b.minY).f64(b.minZ).f64(b.maxX).f64(b.maxY).f64(b.maxZ).endArray();
        j.field("on_ground", m.onGround()).field("horizontal_collision", m.horizontalCollision).field("vertical_collision", m.verticalCollision);
        j.fieldF64("fall_distance", m.fallDistance);
        Vec3 mm = (Vec3) Reflect.get(Entity.class, m, "stuckSpeedMultiplier");
        j.key("movement_multiplier").beginArray().f64(mm.x).f64(mm.y).f64(mm.z).endArray();
        @SuppressWarnings("unchecked")
        Optional<BlockPos> support = (Optional<BlockPos>) Reflect.get(Entity.class, m, "mainSupportingBlockPos");
        j.key("supporting_block");
        if (support.isPresent()) {
            BlockPos s = support.get();
            j.beginArray().value(s.getX()).value(s.getY()).value(s.getZ()).endArray();
        } else {
            j.raw("null");
        }
        j.field("touching_water", m.isInWater()).field("in_lava", m.isInLava());
        j.fieldF64("water_height", m.getFluidHeight(FluidTags.WATER)).fieldF64("lava_height", m.getFluidHeight(FluidTags.LAVA));
        j.field("jump_cooldown", Reflect.getInt(LivingEntity.class, m, "noJumpDelay"));
        j.field("jumping", Reflect.getBoolean(LivingEntity.class, m, "jumping"));
        j.fieldF32("speed", m.getSpeed());
        j.fieldF32("step_height", m.maxUpStep());
        j.field("controlled", m.getControllingPassenger() == run.player);
        j.field("authoritative", m.isLocalInstanceAuthoritative());
        j.field("interpolating", m.isInterpolating());
        Class<?> lp = net.minecraft.client.player.LocalPlayer.class;
        j.field("jump_riding_ticks", Reflect.getInt(lp, run.player, "jumpRidingTicks"));
        j.fieldF32("jump_riding_scale", Reflect.getFloat(lp, run.player, "jumpRidingScale"));
    }

    // ---- cases -------------------------------------------------------------------------------------

    private static int s(String spec) {
        return States.id(spec);
    }

    static void addEvent(Scenario sc, int tick, Scenario.Event e) {
        Scenario.Tick tk = sc.ticks.get(tick);
        List<Scenario.Event> events = new ArrayList<>(tk.events());
        events.add(e);
        sc.ticks.set(tick, new Scenario.Tick(tk.keys(), tk.yaw(), tk.pitch(), List.copyOf(events)));
    }

    /** Harness items (any colour wears the same). */
    static final String[] HARNESSES = {"white_harness", "black_harness", "light_blue_harness", "red_harness"};

    /**
     * A case with a happy ghast at a position: spawned at setup, then in the first tick harnessed
     * ({@code harness}, null for none), given the attributes {@code attrs} (name, base pairs) and
     * boarded by {@code passengers} (the player is {@link Harness#PLAYER_ENTITY_ID}; {@link #OTHER} is
     * an armor stand spawned for it).
     */
    static Scenario ghast(Scenario sc, double x, double y, double z, float yaw, String harness, int[] passengers, Object... attrs) {
        Ext.Setup st = Ext.setup(sc);
        if (st.entities == null) {
            st.entities = new ArrayList<>();
        }
        st.entities.add(new Ext.Spawn(MOUNT, "happy_ghast", x, y, z, yaw));
        for (int p : passengers) {
            if (p == OTHER) {
                st.entities.add(new Ext.Spawn(OTHER, "armor_stand", x, y + 4, z, yaw));
            }
        }
        if (harness != null) {
            addEvent(sc, 0, new Mounts.Equip(MOUNT, "body", harness));
        }
        for (int i = 0; i < attrs.length; i += 2) {
            addEvent(sc, 0, new Mounts.Attribute(MOUNT, (String) attrs[i], ((Number) attrs[i + 1]).doubleValue()));
        }
        addEvent(sc, 0, new Ext.Ride(MOUNT, passengers));
        return sc;
    }

    static Scenario ghast(Scenario sc, double x, double y, double z, float yaw, Object... attrs) {
        return ghast(sc, x, y, z, yaw, "white_harness", new int[] {Harness.PLAYER_ENTITY_ID}, attrs);
    }

    private static Scenario flat(String name) {
        return new Scenario(name).fill(-32, 63, -32, 32, 63, 32, s("stone"), 0);
    }

    static final int ME = Harness.PLAYER_ENTITY_ID;

    static List<Scenario> ghastCases() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        l.add(ghast(flat("ghast_fly").desc("fly a happy ghast: forward level, up and down by pitch, back, strafe, jump to rise, turning")
                .spawn(0.5, 70, 0.5, 0, 0).run(5, 0).run(20, FORWARD).run(15, FORWARD, 0, -60).run(15, FORWARD, 30, 45)
                .run(10, BACK, 30, 45).run(10, LEFT, 90, 0).run(10, RIGHT | FORWARD, 170, -10).run(15, JUMP, -170, 0)
                .run(10, JUMP | FORWARD, -100, 80).run(8, SNEAK | FORWARD, -100, 0).run(8, SPRINT | FORWARD).run(10, 0),
                0.5, 66, 0.5, 0.0F));
        l.add(ghast(flat("ghast_ground").desc("take off from the ground, land again (pitch down), slide along the ground, step up a block")
                .fill(-4, 64, 10, 4, 64, 12, s("stone"), 0).fill(-4, 64, 16, 4, 65, 16, s("stone"), 0)
                .spawn(0.5, 68, 0.5, 0, 0).run(3, 0).run(10, JUMP).run(15, FORWARD, 0, 70).run(40, FORWARD, 0, 0).run(10, BACK, 0, -30)
                .run(20, 0), 0.5, 64, 0.5, 0.0F));
        Scenario walls = flat("ghast_walls").fill(-6, 64, 6, 6, 72, 6, s("stone"), 0).fill(-6, 74, -6, 6, 74, 6, s("glass"), 0)
                .fill(8, 64, -6, 8, 72, 6, s("oak_planks"), 0);
        l.add(ghast(walls.desc("fly into a wall, slide along it, up into a ceiling, sideways into a second wall")
                .spawn(0.5, 70, 0.5, 0, 0).run(3, 0).run(25, FORWARD).run(15, FORWARD | RIGHT, 30, 0).run(20, JUMP).run(20, FORWARD, -90, -30)
                .run(15, 0), 0.5, 66, 0.5, 0.0F));
        Scenario pool = flat("ghast_water").fill(-10, 58, 4, 10, 66, 20, s("water"), 0).fill(-10, 57, 4, 10, 57, 20, s("stone"), 0)
                .fill(-10, 63, 24, 10, 63, 30, s("lava"), 0);
        l.add(ghast(pool.desc("fly down into deep water, swim through it, rise out, over and into lava")
                .spawn(0.5, 72, 0.5, 0, 0).run(3, 0).run(25, FORWARD, 0, 40).run(20, FORWARD, 0, 0).run(15, JUMP | FORWARD, 0, -40)
                .run(25, FORWARD, 0, 20).run(15, FORWARD, 0, 0), 0.5, 68, 0.5, 0.0F));
        Scenario grounds = flat("ghast_grounds").fill(-4, 63, 3, 4, 63, 6, s("soul_sand"), 0).fill(-4, 63, 7, 4, 63, 10, s("honey_block"), 0)
                .fill(-4, 63, 11, 4, 63, 14, s("slime_block"), 0).fill(-4, 64, 16, 4, 67, 17, s("cobweb"), 0)
                .fill(-4, 63, 19, 4, 63, 22, s("blue_ice"), 0).fill(-4, 64, 24, 4, 64, 25, s("powder_snow"), 0);
        l.add(ghast(grounds.desc("low over soul sand, honey, slime (drop onto it), cobwebs, blue ice, powder snow")
                .spawn(0.5, 68, 0.5, 0, 0).run(3, 0).run(20, FORWARD, 0, 20).run(10, 0, 0, 0).run(60, FORWARD, 0, 0).run(15, 0), 0.5, 64.5, 0.5, 0.0F));
        l.add(ghast(flat("ghast_speed").desc("the server changes the flying speed and the step height while riding")
                .spawn(0.5, 70, 0.5, 0, 0).run(5, 0).run(60, FORWARD, 20, -5), 0.5, 66, 0.5, 0.0F, "flying_speed", 0.1));
        Scenario sp = l.get(l.size() - 1);
        addEvent(sp, 20, new Mounts.Attribute(MOUNT, "flying_speed", 0.02));
        addEvent(sp, 35, new Mounts.Attribute(MOUNT, "flying_speed", 0.3));
        addEvent(sp, 50, new Mounts.Attribute(MOUNT, "step_height", 2.0));
        l.add(ghast(flat("ghast_unharnessed").desc("ride a happy ghast without a harness: the server moves it")
                .spawn(0.5, 70, 0.5, 0, 0).run(5, 0).run(20, FORWARD).run(10, JUMP).run(10, 0), 0.5, 66, 0.5, 0.0F, null, new int[] {ME}));
        Scenario still = ghast(flat("ghast_stays_still").desc("the server keeps the ghast still (STAYS_STILL) while it is ridden, then lets it go")
                .spawn(0.5, 70, 0.5, 0, 0).run(5, 0).run(60, FORWARD), 0.5, 66, 0.5, 0.0F);
        addEvent(still, 0, new StaysStill(MOUNT, true));
        addEvent(still, 15, new StaysStill(MOUNT, false));
        addEvent(still, 35, new StaysStill(MOUNT, true));
        addEvent(still, 45, new StaysStill(MOUNT, false));
        l.add(still);
        Scenario harness = ghast(flat("ghast_harness_off").desc("the harness comes off and on again while flying")
                .spawn(0.5, 70, 0.5, 0, 0).run(5, 0).run(50, FORWARD), 0.5, 66, 0.5, 0.0F);
        addEvent(harness, 15, new Mounts.Equip(MOUNT, "body", null));
        addEvent(harness, 30, new Mounts.Equip(MOUNT, "body", "black_harness"));
        l.add(harness);
        l.add(ghast(flat("ghast_second_seat").desc("an armor stand sits in front: the player is the second passenger and does not steer")
                .spawn(0.5, 70, 0.5, 0, 0).run(5, 0).run(20, FORWARD).run(10, 0, 90, 0), 0.5, 66, 0.5, 30.0F, "white_harness",
                new int[] {OTHER, ME}));
        l.add(ghast(flat("ghast_first_of_two").desc("the player in front with an armor stand behind: the player steers")
                .spawn(0.5, 70, 0.5, 0, 0).run(5, 0).run(20, FORWARD).run(20, FORWARD, 120, -20), 0.5, 66, 0.5, -45.0F, "white_harness",
                new int[] {ME, OTHER}));
        Scenario fix = ghast(flat("ghast_server_correction").desc("the server corrects the ghast (move-vehicle packets)")
                .spawn(0.5, 70, 0.5, 0, 0).run(5, 0).run(40, FORWARD), 0.5, 66, 0.5, 0.0F);
        addEvent(fix, 12, new Ext.VehicleMove(0.5, 67.0, 2.0, 10.0F, 0.0F));
        addEvent(fix, 25, new Ext.VehicleMove(1.5, 66.0, 3.0, -20.0F, 5.0F));
        addEvent(fix, 26, new Ext.VehicleMove(1.5, 66.0, 3.0, -20.0F, 5.0F));
        l.add(fix);
        Scenario top = ghast(flat("ghast_stand_on_top").desc("the player stands on a happy ghast it does not ride, walks off; "
                + "from below it passes through unless the ghast is kept still").spawn(0.5, 68, 0.5, 0, 0).run(5, 0).run(10, FORWARD)
                .run(6, JUMP).run(34, FORWARD, 180, 0).run(10, 0).run(20, JUMP, 180, 0).run(15, FORWARD, 0, 0), 0.5, 64, 0.5, 0.0F,
                "white_harness", new int[0]);
        addEvent(top, 40, new StaysStill(MOUNT, true));
        addEvent(top, 70, new StaysStill(MOUNT, false));
        l.add(top);
        Scenario off = ghast(flat("ghast_dismount").desc("the server takes the player off; the ghast hovers; it rides again")
                .spawn(0.5, 70, 0.5, 0, 0).run(5, 0).run(15, FORWARD).run(5, FORWARD | SNEAK).run(10, 0).run(20, FORWARD), 0.5, 66, 0.5, 0.0F);
        addEvent(off, 22, new Ext.Ride(MOUNT, new int[0]));
        addEvent(off, 32, new Ext.Ride(MOUNT, new int[] {ME}));
        l.add(off);
        return l;
    }

    /**
     * Randomized happy ghast cases: a terrain of pillars, walls, ceilings, water and lava pools,
     * cobwebs, soul sand, honey and slime around a harnessed ghast in the air or on the ground; random
     * keys (jump rises), looks over the whole pitch range, flying speeds, server corrections, the
     * {@code STAYS_STILL} flag, harness changes, dismounts. Cases get a {@code _hg} suffix.
     */
    static Scenario ghastFuzz(long seed, int index, int ticks) {
        Harness.init();
        Rng x = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x6768617374L);
        Scenario sc = new Scenario("fuzz_s" + seed + "_" + index + "_hg");
        sc.fill(-32, 58, -32, 32, 63, 32, s("stone"), 0);
        String[] grounds = {"grass_block", "soul_sand", "slime_block", "honey_block", "blue_ice", "magma_block", "water", "water", "lava",
                "mud", "powder_snow"};
        int patches = x.range(2, 8);
        for (int i = 0; i < patches; i++) {
            int cx = x.range(-14, 14), cz = x.range(-14, 14), r = x.range(2, 6);
            String g = x.pick(grounds);
            if (g.equals("water") || g.equals("lava")) {
                int depth = x.range(1, 5);
                int top = 63 + (x.chance(0.4) ? x.range(1, 6) : 0);
                sc.fill(cx - r, top - depth + 1, cz - r, cx + r, top, cz + r, s(g), 0);
            } else {
                sc.fill(cx - r, 63, cz - r, cx + r, 63, cz + r, s(g), 0);
            }
        }
        String[] blocks = {"stone", "stone", "oak_planks", "glass", "smooth_stone_slab", "oak_fence", "cobweb", "oak_slab[type=top]",
                "hay_block", "slime_block"};
        int obstacles = x.range(2, 10);
        for (int i = 0; i < obstacles; i++) {
            int cx = x.range(-14, 14), cz = x.range(-14, 14);
            String b = x.pick(blocks);
            switch (x.nextInt(3)) {
                case 0 -> { // pillar
                    int h = x.range(1, 12), r = x.range(0, 2);
                    sc.fill(cx - r, 64, cz - r, cx + r, 63 + h, cz + r, s(b), 0);
                }
                case 1 -> { // wall
                    int len = x.range(2, 10), h = x.range(2, 10);
                    if (x.chance(0.5)) {
                        sc.fill(cx, 64, cz, cx + len, 63 + h, cz, s(b), 0);
                    } else {
                        sc.fill(cx, 64, cz, cx, 63 + h, cz + len, s(b), 0);
                    }
                }
                default -> { // floating slab of blocks (a ceiling)
                    int r = x.range(2, 6), y = x.range(66, 78);
                    sc.fill(cx - r, y, cz - r, cx + r, y, cz + r, s(b), 0);
                }
            }
        }
        double bx = x.range(-3, 3) + 0.5, bz = x.range(-3, 3) + 0.5;
        double by = x.chance(0.3) ? 64 : 64 + x.range(1, 8) + (x.chance(0.3) ? x.nextDouble() : 0);
        float yaw = (float) (x.nextDouble() * 360 - 180);
        sc.spawn(bx, by + 4.5, bz, yaw, 0);
        float look = yaw, pitch = (float) ((x.nextDouble() - 0.5) * 60);
        int[] keySets = {0, FORWARD, FORWARD, FORWARD, FORWARD | LEFT, FORWARD | RIGHT, LEFT, RIGHT, BACK, BACK | RIGHT, JUMP, JUMP,
                FORWARD | JUMP, BACK | JUMP, FORWARD | SPRINT, FORWARD | SNEAK, SNEAK, LEFT | JUMP};
        int keys = 0;
        for (int t = 0; t < ticks; t++) {
            if (x.chance(0.1)) {
                keys = keySets[x.nextInt(keySets.length)];
            }
            if (x.chance(0.2)) {
                look += (float) ((x.nextDouble() - 0.5) * 120);
                pitch = (float) Math.max(-90, Math.min(90, pitch + (x.nextDouble() - 0.5) * 70));
            }
            if (x.chance(0.02)) {
                pitch = x.chance(0.5) ? 90 : -90;
            }
            sc.run(1, keys, look, pitch);
        }
        List<Object> attrs = new ArrayList<>();
        if (x.chance(0.5)) {
            attrs.add("flying_speed");
            attrs.add(x.pick(new Double[] {0.02, 0.05, 0.05, 0.08, 0.12, 0.2}) * (0.8 + x.nextDouble() * 0.4));
        }
        if (x.chance(0.15)) {
            attrs.add("step_height");
            attrs.add(x.pick(new Double[] {0.0, 0.6, 1.5, 2.5}));
        }
        if (x.chance(0.1)) {
            attrs.add("gravity");
            attrs.add(x.pick(new Double[] {0.0, 0.02, 0.12}));
        }
        String harness = x.chance(0.94) ? x.pick(HARNESSES) : null;
        ghast(sc, bx, by, bz, yaw, harness, new int[] {ME}, attrs.toArray());
        boolean still = false;
        for (int t = 5; t < ticks; t++) {
            if (x.chance(0.012)) {
                addEvent(sc, t, new Ext.VehicleMove(bx + (x.nextDouble() - 0.5) * 6, by + x.nextDouble() * 4, bz + (x.nextDouble() - 0.5) * 6,
                        (float) (x.nextDouble() * 360 - 180), 0.0F));
            }
            if (x.chance(0.012)) {
                still = !still;
                addEvent(sc, t, new StaysStill(MOUNT, still));
            }
            if (x.chance(0.01)) {
                addEvent(sc, t, new Mounts.Attribute(MOUNT, "flying_speed", 0.01 + x.nextDouble() * 0.2));
            }
            if (x.chance(0.004)) {
                addEvent(sc, t, new Mounts.Equip(MOUNT, "body", x.chance(0.5) ? null : x.pick(HARNESSES)));
            }
        }
        if (x.chance(0.1)) {
            int t = x.range(ticks / 2, ticks - 1);
            addEvent(sc, t, new Ext.Ride(MOUNT, new int[0]));
            if (x.chance(0.5) && t + 3 < ticks) {
                addEvent(sc, t + 3, new Ext.Ride(MOUNT, new int[] {ME}));
            }
        }
        sc.description = "randomized happy ghast case: pillars, walls, ceilings, fluids, grounds; keys, looks, speeds, corrections, still flag";
        return sc;
    }

    // ---- nautilus ----------------------------------------------------------------------------------

    /** The tame bit of the {@code TamableAnimal} flags. */
    static final int TAME = 4;

    /**
     * A case with a nautilus ({@code type}: {@code nautilus} or {@code zombie_nautilus}) at a position:
     * spawned at setup, then in the first tick tamed ({@code tame}), saddled ({@code saddled}), given
     * the attributes {@code attrs} (name, base pairs) and boarded by the player.
     */
    static Scenario nautilus(Scenario sc, String type, double x, double y, double z, float yaw, boolean tame, boolean saddled,
            Object... attrs) {
        Ext.Setup st = Ext.setup(sc);
        if (st.entities == null) {
            st.entities = new ArrayList<>();
        }
        st.entities.add(new Ext.Spawn(MOUNT, type, x, y, z, yaw));
        if (tame) {
            addEvent(sc, 0, new TameFlags(MOUNT, TAME));
        }
        if (saddled) {
            addEvent(sc, 0, new Mounts.Equip(MOUNT, "saddle", "saddle"));
        }
        for (int i = 0; i < attrs.length; i += 2) {
            addEvent(sc, 0, new Mounts.Attribute(MOUNT, (String) attrs[i], ((Number) attrs[i + 1]).doubleValue()));
        }
        addEvent(sc, 0, new Ext.Ride(MOUNT, new int[] {ME}));
        return sc;
    }

    static Scenario nautilus(Scenario sc, double x, double y, double z, Object... attrs) {
        return nautilus(sc, "nautilus", x, y, z, 0.0F, true, true, attrs);
    }

    /** A stone floor at y 63 with a water pool from y 50 to 62 over {@code [x0, x1] x [z0, z1]}. */
    private static Scenario sea(String name, int x0, int z0, int x1, int z1) {
        return flat(name).fill(x0, 49, z0, x1, 49, z1, s("stone"), 0).fill(x0, 50, z0, x1, 63, z1, s("water"), 0);
    }

    static List<Scenario> nautilusCases() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        l.add(nautilus(sea("nautilus_swim", -20, -20, 20, 20).desc("swim a nautilus: forward level, up and down by pitch, back, "
                + "strafe, turning").spawn(0.5, 58, 0.5, 0, 0).run(5, 0).run(20, FORWARD).run(15, FORWARD, 0, -50).run(15, FORWARD, 40, 60)
                .run(10, BACK, 40, 30).run(10, LEFT, 120, 0).run(10, RIGHT | FORWARD, -150, -10).run(10, SNEAK | FORWARD).run(10, 0),
                0.5, 56, 0.5));
        l.add(nautilus(sea("nautilus_dash", -24, -24, 24, 24).desc("dash charges of 1, 6, 10 and 25 ticks under water; "
                + "a second charge during the cooldown").spawn(0.5, 58, 0.5, 0, 0).run(3, 0).run(1, JUMP).run(45, FORWARD).run(6, JUMP)
                .run(10, FORWARD, 30, -20).run(10, JUMP | FORWARD).run(35, 0).run(25, JUMP | FORWARD, -60, 20).run(45, FORWARD)
                .run(10, JUMP).run(5, 0), 0.5, 56, 0.5));
        Scenario echo = nautilus(sea("nautilus_dash_echo", -24, -24, 24, 24).desc("the server echoes the dash flag; a server dash "
                + "while the bar is still charging").spawn(0.5, 58, 0.5, 0, 0).run(3, 0).run(8, JUMP).run(30, FORWARD).run(15, JUMP)
                .run(45, FORWARD), 0.5, 56, 0.5);
        addEvent(echo, 13, new Dash(MOUNT, true));
        addEvent(echo, 50, new Dash(MOUNT, true));
        addEvent(echo, 70, new Dash(MOUNT, false));
        l.add(echo);
        Scenario shore = sea("nautilus_shore", -8, 6, 8, 30).fill(-8, 63, 6, 8, 63, 30, s("water"), 0).fill(-2, 64, -6, 2, 64, -4, s("stone"), 0);
        l.add(nautilus(shore.desc("on land: walk, dash on land, step up, fall into water, swim, climb out against the shore")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(15, FORWARD, 180, 0).run(8, JUMP, 180, 0).run(20, FORWARD, 180, 0)
                .run(30, FORWARD, 0, 0).run(15, FORWARD, 0, 40).run(20, FORWARD, 180, -30).run(20, FORWARD, 180, -60).run(10, 0), 0.5, 64, 0.5));
        l.add(nautilus(sea("zombie_nautilus_swim", -20, -20, 20, 20).desc("a zombie nautilus (its own speed): swim and dash")
                .spawn(0.5, 58, 0.5, 0, 0).run(3, 0).run(20, FORWARD, 30, 20).run(8, JUMP | FORWARD).run(30, FORWARD, -30, -30), "zombie_nautilus",
                0.5, 56, 0.5, 30.0F, true, true));
        Scenario lava = flat("nautilus_lava").fill(-6, 60, 3, 6, 63, 10, s("lava"), 0).fill(-6, 59, 3, 6, 59, 10, s("stone"), 0);
        l.add(nautilus(lava.desc("a nautilus walks into lava").spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(40, FORWARD, 0, 20), 0.5, 64, 0.5));
        Scenario mixed = sea("nautilus_obstacles", -16, -16, 16, 16).fill(-16, 50, 6, 16, 63, 6, s("stone"), 0)
                .fill(-3, 56, 2, 3, 56, 4, s("glass"), 0).fill(-16, 50, -3, 16, 50, -1, s("magma_block"), 0)
                .fill(-16, 51, -3, 16, 62, -1, s("bubble_column[drag=true]"), 0).fill(-16, 50, -9, 16, 50, -7, s("soul_sand"), 0)
                .fill(-16, 51, -9, 16, 62, -7, s("bubble_column[drag=false]"), 0).fill(4, 50, -16, 6, 60, 16, s("kelp_plant"), 0);
        l.add(nautilus(mixed.desc("under water into a wall, under a glass roof, through bubble columns up and down, through kelp")
                .spawn(0.5, 58, 0.5, 0, 0).run(3, 0).run(20, FORWARD).run(10, FORWARD, 0, -60).run(25, FORWARD, 180, 0).run(15, 0)
                .run(20, FORWARD, 180, 0).run(20, RIGHT, 180, 0).run(10, 0), 0.5, 56, 0.5));
        l.add(nautilus(sea("nautilus_untamed", -10, -10, 10, 10).desc("a saddled nautilus that is not tame: the server moves it")
                .spawn(0.5, 58, 0.5, 0, 0).run(3, 0).run(20, FORWARD).run(6, JUMP).run(10, 0), "nautilus", 0.5, 56, 0.5, 0.0F, false, true));
        l.add(nautilus(sea("nautilus_unsaddled", -10, -10, 10, 10).desc("a tame nautilus without a saddle")
                .spawn(0.5, 58, 0.5, 0, 0).run(3, 0).run(20, FORWARD).run(6, JUMP).run(10, 0), "nautilus", 0.5, 56, 0.5, 0.0F, true, false));
        Scenario attrs = nautilus(sea("nautilus_attributes", -24, -24, 24, 24).desc("the server changes speed, then takes the saddle "
                + "off and puts it on again").spawn(0.5, 58, 0.5, 0, 0).run(3, 0).run(50, FORWARD, 10, 5), 0.5, 56, 0.5);
        addEvent(attrs, 10, new Mounts.Attribute(MOUNT, "movement_speed", 0.6));
        addEvent(attrs, 20, new Mounts.Attribute(MOUNT, "movement_speed", 2.5));
        addEvent(attrs, 30, new Mounts.Equip(MOUNT, "saddle", null));
        addEvent(attrs, 40, new Mounts.Equip(MOUNT, "saddle", "saddle"));
        l.add(attrs);
        Scenario fix = nautilus(sea("nautilus_server_correction", -16, -16, 16, 16).desc("the server corrects the nautilus; "
                + "it takes the player off and on").spawn(0.5, 58, 0.5, 0, 0).run(3, 0).run(45, FORWARD), 0.5, 56, 0.5);
        addEvent(fix, 10, new Ext.VehicleMove(0.5, 55.0, 2.0, 10.0F, 0.0F));
        addEvent(fix, 22, new Ext.Ride(MOUNT, new int[0]));
        addEvent(fix, 30, new Ext.Ride(MOUNT, new int[] {ME}));
        l.add(fix);
        return l;
    }

    /**
     * Randomized nautilus cases: a sea of random depth over a floor with walls, pillars, roofs,
     * bubble columns, kelp and islands of land around a tame, saddled nautilus or zombie nautilus;
     * random keys, dash charges, looks, speeds, dash echoes, corrections, dismounts. Cases get a
     * {@code _na} suffix.
     */
    static Scenario nautilusFuzz(long seed, int index, int ticks) {
        Harness.init();
        Rng x = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x6e6175746cL);
        Scenario sc = new Scenario("fuzz_s" + seed + "_" + index + "_na");
        int floor = x.range(44, 56);
        int top = x.chance(0.8) ? 63 : x.range(floor + 3, 62);
        sc.fill(-32, floor - 1, -32, 32, 63, 32, s("stone"), 0);
        sc.fill(-32, floor, -32, 32, top, 32, s("water"), 0);
        if (top < 63) {
            sc.fill(-32, top + 1, -32, 32, 63, 32, s("air"), 0);
        }
        int islands = x.range(0, 3);
        for (int i = 0; i < islands; i++) {
            int cx = x.range(-14, 14), cz = x.range(-14, 14), r = x.range(2, 6);
            sc.fill(cx - r, floor, cz - r, cx + r, top + x.range(0, 1), cz + r, s(x.pick(new String[] {"stone", "sand", "grass_block"})), 0);
        }
        String[] blocks = {"stone", "stone", "glass", "oak_planks", "prismarine", "oak_fence", "kelp_plant", "seagrass", "sea_pickle",
                "smooth_stone_slab", "oak_slab[type=top]"};
        int obstacles = x.range(1, 8);
        for (int i = 0; i < obstacles; i++) {
            int cx = x.range(-14, 14), cz = x.range(-14, 14);
            String b = x.pick(blocks);
            switch (x.nextInt(3)) {
                case 0 -> {
                    int h = x.range(1, top - floor + 1), r = x.range(0, 1);
                    sc.fill(cx - r, floor, cz - r, cx + r, floor + h - 1, cz + r, s(b), 0);
                }
                case 1 -> {
                    int len = x.range(2, 10), h = x.range(1, top - floor + 1);
                    if (x.chance(0.5)) {
                        sc.fill(cx, floor, cz, cx + len, floor + h - 1, cz, s(b), 0);
                    } else {
                        sc.fill(cx, floor, cz, cx, floor + h - 1, cz + len, s(b), 0);
                    }
                }
                default -> {
                    int r = x.range(2, 5), y = x.range(floor + 1, top);
                    sc.fill(cx - r, y, cz - r, cx + r, y, cz + r, s(b), 0);
                }
            }
        }
        if (x.chance(0.3)) {
            int cx = x.range(-10, 10), cz = x.range(-10, 10), r = x.range(0, 2);
            boolean down = x.chance(0.5);
            sc.fill(cx - r, floor - 1, cz - r, cx + r, floor - 1, cz + r, s(down ? "magma_block" : "soul_sand"), 0);
            sc.fill(cx - r, floor, cz - r, cx + r, top, cz + r, s("bubble_column[drag=" + down + "]"), 0);
        }
        double bx = x.range(-3, 3) + 0.5, bz = x.range(-3, 3) + 0.5;
        boolean onLand = x.chance(0.12);
        double by = onLand ? 64 : floor + x.range(0, Math.max(0, top - floor - 1)) + (x.chance(0.3) ? x.nextDouble() * 0.5 : 0);
        if (onLand) {
            sc.fill((int) Math.floor(bx) - 3, 50, (int) Math.floor(bz) - 3, (int) Math.floor(bx) + 3, 63, (int) Math.floor(bz) + 3, s("stone"), 0);
        }
        float yaw = (float) (x.nextDouble() * 360 - 180);
        sc.spawn(bx, by + 0.5, bz, yaw, 0);
        float look = yaw, pitch = (float) ((x.nextDouble() - 0.5) * 60);
        int[] keySets = {0, FORWARD, FORWARD, FORWARD, FORWARD | LEFT, FORWARD | RIGHT, LEFT, RIGHT, BACK, BACK | LEFT, FORWARD | SPRINT,
                FORWARD | SNEAK, SNEAK};
        int keys = 0, jumpLeft = 0;
        for (int t = 0; t < ticks; t++) {
            if (x.chance(0.1)) {
                keys = keySets[x.nextInt(keySets.length)];
            }
            if (jumpLeft == 0 && x.chance(0.06)) {
                jumpLeft = x.chance(0.3) ? x.range(10, 25) : x.range(1, 10);
            }
            int k = keys;
            if (jumpLeft > 0) {
                k |= JUMP;
                jumpLeft--;
            }
            if (x.chance(0.2)) {
                look += (float) ((x.nextDouble() - 0.5) * 120);
                pitch = (float) Math.max(-90, Math.min(90, pitch + (x.nextDouble() - 0.5) * 70));
            }
            sc.run(1, k, look, pitch);
        }
        List<Object> attrs = new ArrayList<>();
        if (x.chance(0.3)) {
            attrs.add("movement_speed");
            attrs.add(0.3 + x.nextDouble() * 2.0);
        }
        if (x.chance(0.1)) {
            attrs.add("step_height");
            attrs.add(x.pick(new Double[] {0.0, 0.6, 1.5}));
        }
        if (x.chance(0.08)) {
            attrs.add("gravity");
            attrs.add(x.pick(new Double[] {0.0, 0.02, 0.12}));
        }
        if (x.chance(0.08)) {
            attrs.add("water_movement_efficiency");
            attrs.add(x.pick(new Double[] {0.33, 1.0}));
        }
        String type = x.chance(0.7) ? "nautilus" : "zombie_nautilus";
        nautilus(sc, type, bx, by, bz, yaw, x.chance(0.95), x.chance(0.95), attrs.toArray());
        for (int t = 5; t < ticks; t++) {
            if (x.chance(0.012)) {
                addEvent(sc, t, new Ext.VehicleMove(bx + (x.nextDouble() - 0.5) * 6, by + x.nextDouble() * 2, bz + (x.nextDouble() - 0.5) * 6,
                        (float) (x.nextDouble() * 360 - 180), 0.0F));
            }
            if (x.chance(0.015)) {
                addEvent(sc, t, new Dash(MOUNT, x.chance(0.7)));
            }
            if (x.chance(0.008)) {
                addEvent(sc, t, new Mounts.Attribute(MOUNT, "movement_speed", 0.3 + x.nextDouble() * 2.0));
            }
            if (x.chance(0.004)) {
                addEvent(sc, t, new Mounts.Equip(MOUNT, "saddle", x.chance(0.5) ? null : "saddle"));
            }
        }
        if (x.chance(0.1)) {
            int t = x.range(ticks / 2, ticks - 1);
            addEvent(sc, t, new Ext.Ride(MOUNT, new int[0]));
            if (x.chance(0.5) && t + 3 < ticks) {
                addEvent(sc, t + 3, new Ext.Ride(MOUNT, new int[] {ME}));
            }
        }
        sc.description = "randomized nautilus case: seas, islands, walls, roofs, bubble columns; keys, dashes, looks, speeds, corrections";
        return sc;
    }

    static List<Scenario> nautilusGolden() {
        List<Scenario> l = new ArrayList<>(nautilusCases());
        for (int i = 0; i < GOLDEN_COUNT; i++) {
            l.add(nautilusFuzz(GOLDEN_SEED, i, GOLDEN_TICKS));
        }
        return l;
    }

    static final long GOLDEN_SEED = 1;
    static final int GOLDEN_COUNT = 5;
    static final int GOLDEN_TICKS = 60;

    static List<Scenario> ghastGolden() {
        List<Scenario> l = new ArrayList<>(ghastCases());
        for (int i = 0; i < GOLDEN_COUNT; i++) {
            l.add(ghastFuzz(GOLDEN_SEED, i, GOLDEN_TICKS));
        }
        return l;
    }

    static List<Scenario> golden() {
        List<Scenario> l = new ArrayList<>(ghastGolden());
        l.addAll(nautilusGolden());
        return l;
    }

    static void writeGolden(Path dir) throws IOException {
        Io.write(dir.resolve("mounts_ghast.jsonl.gz"), sink -> Main.runAll(ghastGolden(), sink));
        Io.write(dir.resolve("mounts_nautilus.jsonl.gz"), sink -> Main.runAll(nautilusGolden(), sink));
    }

    /**
     * Commands: {@code mounts-ghast [--out FILE]} / {@code mounts-nautilus [--out FILE]} (the golden
     * files) and {@code mounts-ghast-fuzz} / {@code mounts-nautilus-fuzz [--seed N] [--count N]
     * [--ticks N] [--out FILE]}. Returns false for an unknown command.
     */
    static boolean command(String cmd, Io.Args a, Path golden) throws IOException {
        if (cmd.equals("mounts-ghast")) {
            Io.bestCompression = true;
            Io.write(a.path("--out", golden.resolve("mounts_ghast.jsonl.gz")), sink -> Main.runAll(ghastGolden(), sink));
            return true;
        }
        if (cmd.equals("mounts-ghast-fuzz")) {
            long seed = a.lng("--seed", 1);
            int count = (int) a.lng("--count", 100);
            int ticks = (int) a.lng("--ticks", 120);
            Path out = a.path("--out", Path.of("cache", Main.VERSION, "fuzz-mounts-ghast", "mounts_ghast_s" + seed + ".jsonl.gz"));
            Io.write(out, sink -> {
                for (int i = 0; i < count; i++) {
                    Main.run(ghastFuzz(seed, i, ticks), sink);
                }
            });
            return true;
        }
        if (cmd.equals("mounts-nautilus")) {
            Io.bestCompression = true;
            Io.write(a.path("--out", golden.resolve("mounts_nautilus.jsonl.gz")), sink -> Main.runAll(nautilusGolden(), sink));
            return true;
        }
        if (cmd.equals("mounts-nautilus-fuzz")) {
            long seed = a.lng("--seed", 1);
            int count = (int) a.lng("--count", 100);
            int ticks = (int) a.lng("--ticks", 120);
            Path out = a.path("--out", Path.of("cache", Main.VERSION, "fuzz-mounts-nautilus", "mounts_nautilus_s" + seed + ".jsonl.gz"));
            Io.write(out, sink -> {
                for (int i = 0; i < count; i++) {
                    Main.run(nautilusFuzz(seed, i, ticks), sink);
                }
            });
            return true;
        }
        return false;
    }
}
