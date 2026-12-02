package ghast.oracle.modern;

import com.google.gson.JsonObject;
import ghast.oracle.Io;
import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import net.minecraft.network.protocol.game.ClientboundSetEntityDataPacket;
import net.minecraft.network.syncher.EntityDataAccessor;
import net.minecraft.network.syncher.SynchedEntityData;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.ItemBasedSteering;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.entity.animal.pig.Pig;
import net.minecraft.world.entity.monster.Strider;

import java.io.IOException;
import java.nio.file.Path;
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
 * Item-steered mounts the local player rides (added for ghast 0.5.2): pigs and striders
 * ({@code ItemSteerable}). The mount is a real client entity saddled through the real equipment
 * packet (as in {@link Mounts}); the rider steers it while holding a carrot on a stick (pig) or a warped
 * fungus on a stick (strider) in either hand ({@code getControllingPassenger}). A boost is what the
 * server sends after the rider used the stick: the mount's boost-time entity data
 * ({@code DATA_BOOST_TIME}, {@code ItemBasedSteering.onSynced} on the client).
 *
 * <p>Faked, beyond what {@link Mounts} fakes: nothing; the off hand item comes from the real equipment
 * packet ({@code Ext.Equip}).
 *
 * <p>Golden file: {@code mounts_steer.jsonl.gz} (hand cases + a small golden fuzz); cached runs:
 * {@code mounts-steer-fuzz} into {@code cache/<version>/fuzz-mounts-steer/}.
 */
final class MountsSteer {
    private MountsSteer() {}

    static final int MOUNT = Mounts.MOUNT;

    /** The server's boost-time entity data of a pig or strider ({@code DATA_BOOST_TIME}). */
    record Boost(int id, int total) implements Scenario.VersionEvent {}

    // ---- events ------------------------------------------------------------------------------------

    @SuppressWarnings("unchecked")
    static boolean apply(Harness.Run run, Scenario.VersionEvent e) {
        if (e instanceof Boost b) {
            Entity m = run.level.getEntity(b.id());
            Class<?> c = m instanceof Strider ? Strider.class : Pig.class;
            EntityDataAccessor<Integer> acc = (EntityDataAccessor<Integer>) Reflect.get(c, null, "DATA_BOOST_TIME");
            Harness.listener.handleSetEntityData(Harness.roundTrip(ClientboundSetEntityDataPacket.STREAM_CODEC,
                    new ClientboundSetEntityDataPacket(b.id(), List.of(SynchedEntityData.DataValue.create(acc, b.total())))));
            return true;
        }
        return MountsCamel.apply(run, e);
    }

    static boolean event(Json j, Scenario.VersionEvent e) {
        if (e instanceof Boost b) {
            j.field("type", "boost").field("id", b.id()).field("total", b.total());
            return true;
        }
        return MountsCamel.event(j, e);
    }

    static Scenario.VersionEvent read(JsonObject ev) {
        return switch (ev.get("type").getAsString()) {
            case "boost" -> new Boost(ev.get("id").getAsInt(), ev.get("total").getAsInt());
            default -> MountsCamel.read(ev);
        };
    }

    // ---- recording ---------------------------------------------------------------------------------

    /** Extra fields of a pig's or strider's {@code vehicle} record (inside the object {@link Mounts#record} writes). */
    static void record(Json j, LivingEntity m) {
        ItemBasedSteering st;
        if (m instanceof Pig p) {
            st = (ItemBasedSteering) Reflect.get(Pig.class, p, "steering");
        } else if (m instanceof Strider s) {
            st = (ItemBasedSteering) Reflect.get(Strider.class, s, "steering");
            j.field("suffocating", s.isSuffocating());
            j.fieldF32("walk_speed", s.walkAnimation.speed()).fieldF32("walk_pos", s.walkAnimation.position());
        } else {
            MountsCamel.record(j, m);
            return;
        }
        j.field("boosting", Reflect.getBoolean(ItemBasedSteering.class, st, "boosting"));
        j.field("boost_time", Reflect.getInt(ItemBasedSteering.class, st, "boostTime"));
        j.fieldF64("movement_speed", m.getAttributeValue(net.minecraft.world.entity.ai.attributes.Attributes.MOVEMENT_SPEED));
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

    private static Scenario flat(String name) {
        return new Scenario(name).fill(-32, 63, -32, 32, 63, 32, s("stone"), 0);
    }

    /** A saddled steerable mount with the rider holding {@code item} in the main hand from the first tick. */
    static Scenario steer(Scenario sc, String type, double x, double y, double z, String item, Object... attrs) {
        Mounts.mount(sc, type, x, y, z, 0.0F, true, attrs);
        if (item != null) {
            addEvent(sc, 0, new Mounts.Hand(item));
        }
        return sc;
    }

    static final String CARROT = "carrot_on_a_stick";
    static final String FUNGUS = "warped_fungus_on_a_stick";

    /** A lava lake (source blocks) from y 59 to 63 over the area, with stone below. */
    private static Scenario lavaLake(String name, int x0, int z0, int x1, int z1) {
        return flat(name).fill(x0, 58, z0, x1, 58, z1, s("stone"), 0).fill(x0, 59, z0, x1, 63, z1, s("lava"), 0);
    }

    static List<Scenario> cases() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        // Pig.
        Scenario walk = steer(flat("pig_walk").desc("ride a pig with a carrot on a stick: it always walks forward, turns with the look")
                .spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(30, 0).run(20, FORWARD, 60, 20).run(20, LEFT | JUMP, -90, -30).run(20, SNEAK, 180, 0)
                .run(10, 0), "pig", 0.5, 64, 0.5, CARROT);
        addEvent(walk, 45, new Mounts.Hand(null));
        addEvent(walk, 60, new Mounts.Hand(CARROT));
        addEvent(walk, 75, new Mounts.Hand("stick"));
        addEvent(walk, 85, new Mounts.Hand(CARROT));
        l.add(walk);
        Scenario boost = steer(flat("pig_boost").desc("the server's boosts (boost-time entity data): 140, 300, 0 ticks, a boost during a boost")
                .spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(135, 0, 30, 0), "pig", 0.5, 64, 0.5, CARROT);
        addEvent(boost, 10, new Boost(MOUNT, 140));
        addEvent(boost, 40, new Boost(MOUNT, 300));
        addEvent(boost, 70, new Boost(MOUNT, 0));
        addEvent(boost, 80, new Boost(MOUNT, 841));
        addEvent(boost, 100, new Boost(MOUNT, 200));
        l.add(boost);
        Scenario offhand = steer(flat("pig_offhand").desc("the carrot on a stick in the off hand; without a saddle it does not count")
                .spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(55, 0, -45, 0), "pig", 0.5, 64, 0.5, null);
        addEvent(offhand, 0, new Ext.Equip("offhand", CARROT, 0));
        addEvent(offhand, 30, new Mounts.Equip(MOUNT, "saddle", null));
        addEvent(offhand, 45, new Mounts.Equip(MOUNT, "saddle", "saddle"));
        l.add(offhand);
        Scenario steps = flat("pig_steps").fill(-3, 64, 4, 3, 64, 6, s("stone"), 0).fill(-3, 64, 9, 3, 65, 11, s("stone"), 0)
                .fill(-3, 64, 14, 3, 64, 14, s("smooth_stone_slab"), 0).fill(-3, 64, 17, 3, 64, 17, s("oak_fence"), 0);
        l.add(steer(steps.desc("a pig walks up one block, into two blocks, a slab, a fence").spawn(0.5, 64, 0.5, 0, 0).run(3, 0)
                .run(65, 0, 0, 0).run(12, 0, 30, 0), "pig", 0.5, 64, 0.5, CARROT));
        Scenario pool = flat("pig_water").fill(-6, 61, 3, 6, 63, 12, s("water"), 0).fill(-6, 60, 3, 6, 60, 12, s("stone"), 0)
                .fill(-6, 64, 13, 6, 64, 14, s("stone"), 0);
        l.add(steer(pool.desc("a pig walks into deep water (no floating), swims across, climbs out").spawn(0.5, 64, 0.5, 0, 0).run(3, 0)
                .run(87, 0), "pig", 0.5, 64, 0.5, CARROT));
        Scenario ground = flat("pig_grounds").fill(-3, 63, 3, 3, 63, 6, s("ice"), 0).fill(-3, 63, 7, 3, 63, 10, s("soul_sand"), 0)
                .fill(-3, 63, 11, 3, 63, 13, s("honey_block"), 0).fill(-3, 63, 14, 3, 63, 16, s("slime_block"), 0)
                .fill(-3, 64, 18, 3, 64, 18, s("cobweb"), 0).fill(-3, 63, 20, 3, 63, 24, s("blue_ice"), 0);
        Scenario g = steer(ground.desc("a boosted pig over ice, soul sand, honey, slime, a cobweb, blue ice").spawn(0.5, 64, 0.5, 0, 0)
                .run(3, 0).run(87, 0), "pig", 0.5, 64, 0.5, CARROT);
        addEvent(g, 20, new Boost(MOUNT, 400));
        l.add(g);
        Scenario ledge = flat("pig_ledge").fill(-4, 64, -4, 4, 68, 4, s("stone"), 0);
        l.add(steer(ledge.desc("a pig walks off a 5 block ledge").spawn(0.5, 69, 0.5, 0, 0).run(3, 0).run(40, 0), "pig", 0.5, 69, 0.5, CARROT));
        Scenario fix = steer(flat("pig_server_correction").desc("the server corrects the pig (move-vehicle packets), changes its speed")
                .spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(40, 0), "pig", 0.5, 64, 0.5, CARROT);
        addEvent(fix, 12, new Ext.VehicleMove(0.5, 64.0, 2.0, 10.0F, 0.0F));
        addEvent(fix, 20, new Mounts.Attribute(MOUNT, "movement_speed", 0.4));
        addEvent(fix, 25, new Ext.VehicleMove(1.5, 64.0, 3.0, -20.0F, 5.0F));
        l.add(fix);
        Scenario off = steer(flat("pig_dismount").desc("the server takes the player off; it rides again")
                .spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(40, 0), "pig", 0.5, 64, 0.5, CARROT);
        addEvent(off, 15, new Ext.Ride(MOUNT, new int[0]));
        addEvent(off, 25, new Ext.Ride(MOUNT, new int[] {Harness.PLAYER_ENTITY_ID}));
        l.add(off);
        l.add(steer(flat("pig_fungus").desc("a pig with a warped fungus on a stick: not steered").spawn(0.5, 64, 0.5, 0, 0).run(5, 0)
                .run(20, FORWARD), "pig", 0.5, 64, 0.5, FUNGUS));
        // Strider.
        Scenario lake = lavaLake("strider_lava", -8, 2, 8, 12).fill(-8, 64, 14, 8, 64, 16, s("stone"), 0);
        Scenario lk = steer(lake.desc("a strider walks onto a lava lake (stands on it), across, onto land (cold: slower), back")
                .spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(85, 0).run(40, 0, 180, 10).run(10, 0, 90, 0), "strider", 0.5, 64, 0.5, FUNGUS);
        addEvent(lk, 40, new Boost(MOUNT, 160));
        l.add(lk);
        Scenario flow = flat("strider_flowing_lava").fill(-6, 60, 3, 6, 60, 14, s("stone"), 0).fill(-6, 61, 3, 6, 63, 6, s("lava[level=3]"), 0)
                .fill(-6, 61, 7, 6, 63, 10, s("lava[level=8]"), 0).fill(-6, 61, 11, 6, 61, 14, s("lava"), 0)
                .fill(-6, 62, 11, 6, 63, 14, s("lava"), 0).fill(-6, 64, 15, 6, 64, 15, s("stone"), 0);
        l.add(steer(flow.desc("a strider in flowing and falling lava (no standing), a deep source pool (lava above), climbing out")
                .spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(85, 0), "strider", 0.5, 64, 0.5, FUNGUS));
        Scenario wpool = flat("strider_water").fill(-6, 61, 3, 6, 63, 12, s("water"), 0).fill(-6, 60, 3, 6, 60, 12, s("stone"), 0);
        l.add(steer(wpool.desc("a strider walks into water").spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(47, 0), "strider", 0.5, 64, 0.5, FUNGUS));
        Scenario sboost = steer(lavaLake("strider_boost", -20, -20, 20, 20).desc("boosts of a strider on lava, held in the off hand")
                .spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(85, 0, 45, 0), "strider", 0.5, 64, 0.5, null);
        addEvent(sboost, 0, new Ext.Equip("offhand", FUNGUS, 0));
        addEvent(sboost, 10, new Boost(MOUNT, 140));
        addEvent(sboost, 60, new Boost(MOUNT, 980));
        l.add(sboost);
        Scenario uncontrolled = lavaLake("strider_uncontrolled", -8, -8, 8, 8)
                .desc("a strider on lava nobody steers (no stick): the client still floats it and makes it stand");
        l.add(Mounts.mount(uncontrolled.spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(25, FORWARD), "strider", 0.5, 63, 0.5, 0.0F, true));
        Scenario sinking = lavaLake("strider_sinks_in", -8, -8, 8, 8)
                .desc("a strider spawned inside a lava lake floats up to its surface while steered");
        l.add(steer(sinking.spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(40, 0), "strider", 0.5, 60.2, 0.5, FUNGUS));
        Scenario sfix = steer(lavaLake("strider_correction", -8, -8, 8, 8).desc("the server corrects a strider and takes the player off")
                .spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(50, 0), "strider", 0.5, 64, 0.5, FUNGUS);
        addEvent(sfix, 10, new Ext.VehicleMove(0.5, 63.7, 2.0, 30.0F, 0.0F));
        addEvent(sfix, 30, new Ext.Ride(MOUNT, new int[0]));
        addEvent(sfix, 36, new Ext.Ride(MOUNT, new int[] {Harness.PLAYER_ENTITY_ID}));
        l.add(sfix);
        Scenario mixed = lavaLake("strider_shore", -2, 4, 2, 9).fill(-2, 63, 10, 2, 63, 10, s("magma_block"), 0)
                .fill(-2, 64, 12, 2, 64, 12, s("stone"), 0).fill(-2, 63, 14, 2, 63, 16, s("soul_sand"), 0);
        l.add(steer(mixed.desc("a strider steps from lava onto magma, up a block, over soul sand").spawn(0.5, 64, 0.5, 0, 0).run(3, 0)
                .run(77, 0, 0, 0), "strider", 0.5, 64, 0.5, FUNGUS));
        return l;
    }

    /**
     * Randomized pig and strider cases: terrain of lava (sources, flowing, falling, deep), water, steps,
     * slabs, fences, ice, soul sand, honey, magma; random looks, keys, hand items (the right stick, the
     * wrong one, nothing, off hand), boosts, saddle changes, speed attributes, corrections, dismounts.
     * Cases get a {@code _st} suffix.
     */
    static Scenario fuzz(long seed, int index, int ticks) {
        Harness.init();
        Rng x = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x7374656572L);
        boolean strider = x.chance(0.5);
        Scenario sc = new Scenario("fuzz_s" + seed + "_" + index + "_st");
        sc.fill(-32, 58, -32, 32, 63, 32, s("stone"), 0);
        if (strider && x.chance(0.6)) {
            // A lava lake under most of the area.
            int r = x.range(6, 16);
            sc.fill(-r, 59, -r, r, 63, r, s("lava"), 0);
        }
        String[] grounds = strider
                ? new String[] {"lava", "lava", "lava", "lava[level=2]", "lava[level=8]", "lava[level=5]", "netherrack", "soul_sand",
                        "magma_block", "water", "basalt", "blackstone", "soul_soil", "ice"}
                : new String[] {"grass_block", "ice", "packed_ice", "blue_ice", "soul_sand", "slime_block", "honey_block", "sand",
                        "water", "water", "lava", "water[level=3]", "mud", "dirt_path", "farmland"};
        int patches = x.range(3, 12);
        for (int i = 0; i < patches; i++) {
            int cx = x.range(-12, 12), cz = x.range(-12, 12), r = x.range(1, 5);
            String g = x.pick(grounds);
            if (g.startsWith("water") || g.startsWith("lava")) {
                int depth = x.range(1, 4);
                sc.fill(cx - r, 63 - depth + 1, cz - r, cx + r, 63, cz + r, s(g), 0);
            } else {
                sc.fill(cx - r, 63, cz - r, cx + r, 63, cz + r, s(g), 0);
            }
        }
        int obstacles = x.range(0, 8);
        String[] blocks = {"stone", "stone", "oak_planks", "smooth_stone_slab", "oak_stairs[facing=north]", "oak_fence", "cobblestone_wall",
                "glass_pane", "cobweb", "oak_slab[type=top]", "snow[layers=4]", "white_carpet", "lava", "magma_block"};
        for (int i = 0; i < obstacles; i++) {
            int cx = x.range(-10, 10), cz = x.range(-10, 10), len = x.range(1, 6), h = x.range(0, 2);
            String b = x.pick(blocks);
            if (x.chance(0.5)) {
                sc.fill(cx, 64, cz, cx + len, 64 + h, cz, s(b), 0);
            } else {
                sc.fill(cx, 64, cz, cx, 64 + h, cz + len, s(b), 0);
            }
        }
        if (x.chance(0.2)) {
            int cx = x.range(-8, 8), cz = x.range(-8, 8), r = x.range(2, 5), y = x.range(65, 67);
            sc.fill(cx - r, y, cz - r, cx + r, y, cz + r, s("glass"), 0);
        }
        double bx = x.range(-3, 3) + 0.5, bz = x.range(-3, 3) + 0.5;
        double by = x.chance(0.8) ? 64 : 64 + x.range(1, 4) - (x.chance(0.3) ? x.nextDouble() * 4.5 : 0);
        float yaw = (float) (x.nextDouble() * 360 - 180);
        sc.spawn(bx, 64.5, bz, yaw, 0);
        float look = yaw, pitch = 0;
        int[] keySets = {0, 0, FORWARD, FORWARD | LEFT, RIGHT, BACK, FORWARD | SPRINT, SNEAK, JUMP};
        int keys = 0;
        for (int t = 0; t < ticks; t++) {
            if (x.chance(0.08)) {
                keys = keySets[x.nextInt(keySets.length)];
            }
            if (x.chance(0.2)) {
                look += (float) ((x.nextDouble() - 0.5) * 90);
                pitch = (float) Math.max(-90, Math.min(90, pitch + (x.nextDouble() - 0.5) * 40));
            }
            sc.run(1, keys, look, pitch);
        }
        String type = strider ? "strider" : "pig";
        String stick = strider ? FUNGUS : CARROT;
        List<Object> attrs = new ArrayList<>();
        if (x.chance(0.5)) {
            attrs.add("movement_speed");
            attrs.add(strider ? 0.1 + x.nextDouble() * 0.2 : 0.15 + x.nextDouble() * 0.2);
        }
        if (x.chance(0.1)) {
            attrs.add("step_height");
            attrs.add(x.pick(new Double[] {0.0, 0.5, 1.5, 2.0}));
        }
        if (x.chance(0.1)) {
            attrs.add("gravity");
            attrs.add(x.pick(new Double[] {0.0, 0.02, 0.12}));
        }
        if (x.chance(0.1)) {
            attrs.add("water_movement_efficiency");
            attrs.add(x.pick(new Double[] {0.33, 1.0}));
        }
        Mounts.mount(sc, type, bx, by, bz, yaw, !x.chance(0.05), attrs.toArray());
        if (x.chance(0.85)) {
            addEvent(sc, 0, x.chance(0.8) ? new Mounts.Hand(stick) : new Ext.Equip("offhand", stick, 0));
        }
        for (int t = 2; t < ticks; t++) {
            if (x.chance(0.015)) {
                addEvent(sc, t, new Ext.VehicleMove(bx + (x.nextDouble() - 0.5) * 6, 64 + x.nextDouble(), bz + (x.nextDouble() - 0.5) * 6,
                        (float) (x.nextDouble() * 360 - 180), 0.0F));
            }
            if (x.chance(0.02)) {
                addEvent(sc, t, new Boost(MOUNT, x.chance(0.9) ? x.range(140, 980) : x.range(0, 20)));
            }
            if (x.chance(0.01)) {
                String[] items = {stick, stick, stick, null, "stick", strider ? CARROT : FUNGUS};
                addEvent(sc, t, x.chance(0.8) ? new Mounts.Hand(x.pick(items)) : new Ext.Equip("offhand", x.pick(items), 0));
            }
            if (x.chance(0.005)) {
                addEvent(sc, t, new Mounts.Equip(MOUNT, "saddle", x.chance(0.5) ? "saddle" : null));
            }
            if (x.chance(0.01)) {
                addEvent(sc, t, new Mounts.Attribute(MOUNT, "movement_speed", 0.1 + x.nextDouble() * 0.25));
            }
        }
        if (x.chance(0.1)) {
            int t = x.range(ticks / 2, ticks - 1);
            addEvent(sc, t, new Ext.Ride(MOUNT, new int[0]));
            if (x.chance(0.5) && t + 3 < ticks) {
                addEvent(sc, t + 3, new Ext.Ride(MOUNT, new int[] {Harness.PLAYER_ENTITY_ID}));
            }
        }
        sc.description = "randomized " + type + " case: lava, water, grounds, steps; looks, hand items, boosts, corrections";
        return sc;
    }

    static final long GOLDEN_SEED = 1;
    static final int GOLDEN_COUNT = 2;
    static final int GOLDEN_TICKS = 60;

    static List<Scenario> golden() {
        List<Scenario> l = new ArrayList<>(cases());
        for (int i = 0; i < GOLDEN_COUNT; i++) {
            l.add(fuzz(GOLDEN_SEED, i, GOLDEN_TICKS));
        }
        return l;
    }

    static void writeGolden(Path dir) throws IOException {
        Io.write(dir.resolve("mounts_steer.jsonl.gz"), sink -> Main.runAll(golden(), sink));
    }

    /**
     * Commands: {@code mounts-steer [--out FILE]} (the golden file) and {@code mounts-steer-fuzz [--seed N]
     * [--count N] [--ticks N] [--out FILE]}. Returns false for an unknown command.
     */
    static boolean command(String cmd, Io.Args a, Path golden) throws IOException {
        if (cmd.equals("mounts-steer")) {
            Io.bestCompression = true;
            Io.write(a.path("--out", golden.resolve("mounts_steer.jsonl.gz")), sink -> Main.runAll(golden(), sink));
            return true;
        }
        if (cmd.equals("mounts-steer-fuzz")) {
            long seed = a.lng("--seed", 1);
            int count = (int) a.lng("--count", 100);
            int ticks = (int) a.lng("--ticks", 120);
            Path out = a.path("--out", Path.of("cache", Main.VERSION, "fuzz-mounts-steer", "mounts_steer_s" + seed + ".jsonl.gz"));
            Io.write(out, sink -> {
                for (int i = 0; i < count; i++) {
                    Main.run(fuzz(seed, i, ticks), sink);
                }
            });
            return true;
        }
        return false;
    }
}
