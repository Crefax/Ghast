package ghast.oracle.modern;

import com.google.gson.JsonObject;
import ghast.oracle.Io;
import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.network.protocol.game.ClientboundSetEntityDataPacket;
import net.minecraft.network.protocol.game.ClientboundSetTimePacket;
import net.minecraft.network.syncher.EntityDataAccessor;
import net.minecraft.network.syncher.SynchedEntityData;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.entity.Pose;
import net.minecraft.world.entity.animal.camel.Camel;

import java.io.IOException;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;

import static ghast.oracle.Scenario.BACK;
import static ghast.oracle.Scenario.FORWARD;
import static ghast.oracle.Scenario.JUMP;
import static ghast.oracle.Scenario.LEFT;
import static ghast.oracle.Scenario.RIGHT;
import static ghast.oracle.Scenario.SNEAK;
import static ghast.oracle.Scenario.SPRINT;

/**
 * Camels and camel husks the local player rides (added for ghast 0.5.2). A camel is a horse
 * ({@link Mounts}: saddle, attributes, jump bar) with its own rules: the jump bar is a dash (with a
 * 55-tick cooldown, {@code DASH} entity data), the rider can sprint it, and it sits and stands up
 * ({@code LAST_POSE_CHANGE_TICK} entity data against the level's game time: no move while sitting or
 * changing pose; the rider's forward key makes a sitting camel stand up on the client).
 *
 * <p>The level's game time matters here, so a camel case starts with the server's set-time packet and
 * the level's time then ticks once per client tick after the entities ({@code ClientLevel.tick}'s
 * {@code tickTime}, which {@link Harness} does not run otherwise). Faked beyond {@link Mounts}: the
 * set-time packet goes to {@code ClientLevel.setTimeFromServer} directly (the game time part of
 * {@code handleSetTime}; its telemetry and world clock parts are not set up headless).
 *
 * <p>Golden file: {@code mounts_camel.jsonl.gz}; cached runs: {@code mounts-camel-fuzz} into
 * {@code cache/<version>/fuzz-mounts-camel/}.
 */
final class MountsCamel {
    private MountsCamel() {}

    static final int MOUNT = Mounts.MOUNT;

    /** The server's set-time packet (game time); from then on the level's time ticks. */
    record GameTime(long time) implements Scenario.VersionEvent {}

    /** The server's entity data of a camel's pose ({@code DATA_POSE}: sitting or standing) and {@code LAST_POSE_CHANGE_TICK}. */
    record CamelPose(int id, boolean sitting, long tick) implements Scenario.VersionEvent {}

    /** The server's {@code DASH} entity data of a camel. */
    record Dash(int id, boolean on) implements Scenario.VersionEvent {}

    /** The run whose level time ticks (a case with a {@link GameTime} event). */
    private static Harness.Run timed;

    // ---- events ------------------------------------------------------------------------------------

    @SuppressWarnings("unchecked")
    static boolean apply(Harness.Run run, Scenario.VersionEvent e) {
        if (e instanceof GameTime g) {
            // handleSetTime's game time part (its telemetry and clock parts are not set up headless).
            ClientboundSetTimePacket p = Harness.roundTrip(ClientboundSetTimePacket.STREAM_CODEC,
                    new ClientboundSetTimePacket(g.time(), Map.of()));
            run.level.setTimeFromServer(p.gameTime());
            timed = run;
            return true;
        }
        if (e instanceof CamelPose c) {
            EntityDataAccessor<Pose> pose = (EntityDataAccessor<Pose>) Reflect.get(Entity.class, null, "DATA_POSE");
            Harness.listener.handleSetEntityData(Harness.roundTrip(ClientboundSetEntityDataPacket.STREAM_CODEC,
                    new ClientboundSetEntityDataPacket(c.id(), List.of(
                            SynchedEntityData.DataValue.create(pose, c.sitting() ? Pose.SITTING : Pose.STANDING),
                            SynchedEntityData.DataValue.create(Camel.LAST_POSE_CHANGE_TICK, c.tick())))));
            return true;
        }
        if (e instanceof Dash d) {
            Harness.listener.handleSetEntityData(Harness.roundTrip(ClientboundSetEntityDataPacket.STREAM_CODEC,
                    new ClientboundSetEntityDataPacket(d.id(), List.of(SynchedEntityData.DataValue.create(Camel.DASH, d.on())))));
            return true;
        }
        return false;
    }

    static boolean event(Json j, Scenario.VersionEvent e) {
        if (e instanceof GameTime g) {
            j.field("type", "game_time").field("time", g.time());
        } else if (e instanceof CamelPose c) {
            j.field("type", "camel_pose").field("id", c.id()).field("sitting", c.sitting()).field("tick", c.tick());
        } else if (e instanceof Dash d) {
            j.field("type", "camel_dash").field("id", d.id()).field("on", d.on());
        } else {
            return false;
        }
        return true;
    }

    static Scenario.VersionEvent read(JsonObject ev) {
        return switch (ev.get("type").getAsString()) {
            case "game_time" -> new GameTime(ev.get("time").getAsLong());
            case "camel_pose" -> new CamelPose(ev.get("id").getAsInt(), ev.get("sitting").getAsBoolean(), ev.get("tick").getAsLong());
            case "camel_dash" -> new Dash(ev.get("id").getAsInt(), ev.get("on").getAsBoolean());
            default -> null;
        };
    }

    /** {@code ClientLevel.tick}'s time step (after the entities) for a case that set the time. */
    static void afterEntities(Harness.Run run) {
        if (timed == run) {
            Harness.invoke(ClientLevel.class, run.level, "tickTime");
        }
    }

    // ---- recording ---------------------------------------------------------------------------------

    /** Extra fields of a camel's {@code vehicle} record (inside the object {@link Mounts#record} writes). */
    static void record(Json j, LivingEntity m) {
        if (!(m instanceof Camel c)) {
            return;
        }
        j.field("camel_dash_cooldown", Reflect.getInt(Camel.class, c, "dashCooldown"));
        j.field("camel_dashing", c.isDashing());
        j.field("sitting_pose", c.getPose() == Pose.SITTING);
        j.field("last_pose_tick", c.getEntityData().get(Camel.LAST_POSE_CHANGE_TICK));
        j.field("game_time", c.level().getGameTime());
        j.field("refuse_to_move", c.refuseToMove());
        j.fieldF32("eye_height", c.getEyeHeight());
        // The player's seat among the passengers (MountsSeat).
        Entity me = net.minecraft.client.Minecraft.getInstance().player;
        j.field("seat", c.getPassengers().indexOf(me)).field("passengers", c.getPassengers().size());
    }

    // ---- cases -------------------------------------------------------------------------------------

    private static int s(String spec) {
        return States.id(spec);
    }

    private static void addEvent(Scenario sc, int tick, Scenario.Event e) {
        MountsSteer.addEvent(sc, tick, e);
    }

    /** The game time every case starts at (a camel spawned long ago stands). */
    static final long START = 24000;

    private static Scenario flat(String name) {
        return new Scenario(name).fill(-32, 63, -32, 32, 63, 32, s("stone"), 0);
    }

    /** A saddled camel (of {@code type}) the player boards at the first tick, the time set first. */
    static Scenario camel(Scenario sc, String type, boolean saddled, Object... attrs) {
        addEvent(sc, 0, new GameTime(START));
        return Mounts.mount(sc, type, 0.5, 64, 0.5, 0.0F, saddled, attrs);
    }

    static List<Scenario> cases() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        l.add(camel(flat("camel_walk").desc("ride a camel: forward, strafe, back, idle, turning, sneaking")
                .spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(30, FORWARD).run(15, FORWARD | LEFT, 40, 10).run(10, RIGHT, 80, -20)
                .run(15, BACK).run(10, SNEAK).run(10, 0), "camel", true));
        Scenario dash = flat("camel_dash").desc("dashes of 1, 5, 9, 12 and 30 tick charges, standing and moving; charging during the cooldown");
        dash.spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(1, JUMP).run(10, 0).run(5, JUMP).run(60, 0).run(9, FORWARD | JUMP).run(5, FORWARD)
                .run(12, FORWARD | JUMP).run(60, FORWARD, 30, -20).run(30, FORWARD | JUMP, -45, 30).run(40, 0);
        l.add(camel(dash, "camel", true));
        Scenario sprint = flat("camel_sprint").desc("sprint on a camel (the rider sprints, +0.1 speed), a dash while sprinting, sprint lost by back");
        sprint.spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(20, FORWARD | SPRINT).run(10, FORWARD).run(5, FORWARD | SPRINT | JUMP)
                .run(30, FORWARD | SPRINT).run(10, BACK).run(15, FORWARD).run(10, FORWARD | SPRINT, 90, 0).run(10, 0);
        l.add(camel(sprint, "camel", true));
        Scenario sit = camel(flat("camel_sit").desc("the server sits the camel; forward makes it stand up (52 ticks); it sits again mid-ride")
                .spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(20, 0).run(80, FORWARD).run(10, 0).run(30, FORWARD).run(50, 0).run(20, FORWARD),
                "camel", true);
        addEvent(sit, 3, new CamelPose(MOUNT, true, -(START + 3 - 50)));
        addEvent(sit, 125, new CamelPose(MOUNT, true, -(START + 125)));
        addEvent(sit, 140, new CamelPose(MOUNT, false, START + 140));
        l.add(sit);
        Scenario sitDown = camel(flat("camel_sitting_down").desc("the camel sits down while ridden (40 ticks of transition), the seat sinks")
                .spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(20, FORWARD).run(60, 0).run(10, JUMP).run(10, 0), "camel", true);
        addEvent(sitDown, 10, new CamelPose(MOUNT, true, -(START + 10)));
        l.add(sitDown);
        Scenario pool = flat("camel_water").fill(-6, 61, 3, 6, 63, 14, s("water"), 0).fill(-6, 60, 3, 6, 60, 14, s("stone"), 0);
        Scenario w = camel(pool.desc("a camel walks into deep water (floats), sits in water (stands up at once), dashes out")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(40, FORWARD).run(10, FORWARD | JUMP).run(40, FORWARD), "camel", true);
        addEvent(w, 30, new CamelPose(MOUNT, true, -(START + 30)));
        l.add(w);
        Scenario steps = flat("camel_steps").fill(-3, 64, 4, 3, 64, 6, s("stone"), 0).fill(-3, 64, 9, 3, 65, 11, s("stone"), 0)
                .fill(-3, 64, 14, 3, 64, 14, s("smooth_stone_slab"), 0).fill(-3, 64, 17, 3, 66, 17, s("stone"), 0)
                .fill(-3, 63, 19, 3, 63, 21, s("soul_sand"), 0);
        l.add(camel(steps.desc("a camel husk steps up one block, a slab and one and a half blocks (step height 1.5), into a wall")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(110, FORWARD), "camel_husk", true));
        Scenario ceiling = flat("camel_low_ceiling").fill(-4, 66, 2, 4, 66, 10, s("glass"), 0);
        l.add(camel(ceiling.desc("a camel under a two block ceiling (it is 2.375 tall), a dash into it").spawn(0.5, 64, 0.5, 0, 0)
                .run(3, 0).run(10, FORWARD).run(15, FORWARD | JUMP).run(20, FORWARD), "camel", true, "jump_strength", 0.6));
        l.add(camel(flat("camel_unsaddled").desc("ride a camel without a saddle: the server moves it; no dash")
                .spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(20, FORWARD | SPRINT).run(10, JUMP).run(10, 0), "camel", false));
        Scenario fix = camel(flat("camel_server").desc("server corrections, dash entity data, speed changes, a dismount and boarding again")
                .spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(70, FORWARD), "camel", true);
        addEvent(fix, 12, new Ext.VehicleMove(0.5, 64.0, 2.0, 10.0F, 0.0F));
        addEvent(fix, 18, new Dash(MOUNT, true));
        addEvent(fix, 25, new Dash(MOUNT, false));
        addEvent(fix, 28, new Mounts.Attribute(MOUNT, "movement_speed", 0.2));
        addEvent(fix, 40, new Ext.Ride(MOUNT, new int[0]));
        addEvent(fix, 46, new Ext.Ride(MOUNT, new int[] {Harness.PLAYER_ENTITY_ID}));
        addEvent(fix, 55, new Mounts.HorseFlags(MOUNT, 32));
        l.add(fix);
        return l;
    }

    /**
     * Randomized camel cases: terrain of steps, slabs, walls, water, lava, ice, soul sand, honey and
     * ceilings; random keys (sprint, jump charges), looks, server sit / stand changes, dash data,
     * corrections, speed attributes, dismounts. Cases get a {@code _ca} suffix.
     */
    static Scenario fuzz(long seed, int index, int ticks) {
        Harness.init();
        Rng x = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x63616d656cL);
        Scenario sc = new Scenario("fuzz_s" + seed + "_" + index + "_ca");
        sc.fill(-32, 58, -32, 32, 63, 32, s("stone"), 0);
        String[] grounds = {"sand", "sand", "red_sand", "ice", "blue_ice", "soul_sand", "slime_block", "honey_block", "water", "water",
                "lava", "water[level=3]", "mud", "grass_block"};
        int patches = x.range(3, 12);
        for (int i = 0; i < patches; i++) {
            int cx = x.range(-12, 12), cz = x.range(-12, 12), r = x.range(1, 5);
            String g = x.pick(grounds);
            if (g.startsWith("water") || g.equals("lava")) {
                int depth = x.range(1, 4);
                sc.fill(cx - r, 63 - depth + 1, cz - r, cx + r, 63, cz + r, s(g), 0);
            } else {
                sc.fill(cx - r, 63, cz - r, cx + r, 63, cz + r, s(g), 0);
            }
        }
        int obstacles = x.range(0, 8);
        String[] blocks = {"stone", "stone", "sandstone", "smooth_stone_slab", "oak_stairs[facing=north]", "oak_fence", "cobblestone_wall",
                "cactus", "cobweb", "oak_slab[type=top]", "snow[layers=4]", "white_carpet"};
        for (int i = 0; i < obstacles; i++) {
            int cx = x.range(-10, 10), cz = x.range(-10, 10), len = x.range(1, 6), h = x.range(0, 2);
            String b = x.pick(blocks);
            if (x.chance(0.5)) {
                sc.fill(cx, 64, cz, cx + len, 64 + h, cz, s(b), 0);
            } else {
                sc.fill(cx, 64, cz, cx, 64 + h, cz + len, s(b), 0);
            }
        }
        if (x.chance(0.25)) {
            int cx = x.range(-8, 8), cz = x.range(-8, 8), r = x.range(2, 5), y = x.range(66, 68);
            sc.fill(cx - r, y, cz - r, cx + r, y, cz + r, s("glass"), 0);
        }
        float yaw = (float) (x.nextDouble() * 360 - 180);
        sc.spawn(0.5, 64.5, 0.5, yaw, 0);
        float look = yaw, pitch = 0;
        int[] keySets = {0, FORWARD, FORWARD, FORWARD, FORWARD | LEFT, FORWARD | RIGHT, LEFT, RIGHT, BACK, FORWARD | SPRINT,
                FORWARD | SPRINT, FORWARD | SNEAK, SNEAK};
        int keys = 0, jumpLeft = 0;
        for (int t = 0; t < ticks; t++) {
            if (x.chance(0.12)) {
                keys = keySets[x.nextInt(keySets.length)];
            }
            if (jumpLeft == 0 && x.chance(0.08)) {
                jumpLeft = x.chance(0.3) ? x.range(10, 25) : x.range(1, 10);
            }
            int k = keys;
            if (jumpLeft > 0) {
                k |= JUMP;
                jumpLeft--;
            }
            if (x.chance(0.2)) {
                look += (float) ((x.nextDouble() - 0.5) * 90);
                pitch = (float) Math.max(-90, Math.min(90, pitch + (x.nextDouble() - 0.5) * 40));
            }
            sc.run(1, k, look, pitch);
        }
        String type = x.chance(0.7) ? "camel" : "camel_husk";
        List<Object> attrs = new ArrayList<>();
        if (x.chance(0.5)) {
            attrs.add("movement_speed");
            attrs.add(0.05 + x.nextDouble() * 0.15);
        }
        if (x.chance(0.3)) {
            attrs.add("jump_strength");
            attrs.add(0.3 + x.nextDouble() * 0.5);
        }
        if (x.chance(0.1)) {
            attrs.add("step_height");
            attrs.add(x.pick(new Double[] {0.0, 0.5, 1.0, 2.5}));
        }
        if (x.chance(0.1)) {
            attrs.add("gravity");
            attrs.add(x.pick(new Double[] {0.0, 0.02, 0.12}));
        }
        long start = START + x.range(0, 100);
        addEvent(sc, 0, new GameTime(start));
        if (x.chance(0.3)) {
            // Spawned sitting, maybe still sitting down or standing up.
            boolean sitting = x.chance(0.7);
            long age = x.range(0, 80);
            addEvent(sc, 0, new CamelPose(MOUNT, sitting, sitting ? -(start - age) : start - age));
        }
        Mounts.mount(sc, type, 0.5, 64, 0.5, yaw, !x.chance(0.05), attrs.toArray());
        for (int t = 3; t < ticks; t++) {
            if (x.chance(0.012)) {
                addEvent(sc, t, new Ext.VehicleMove(0.5 + (x.nextDouble() - 0.5) * 6, 64 + x.nextDouble(), 0.5 + (x.nextDouble() - 0.5) * 6,
                        (float) (x.nextDouble() * 360 - 180), 0.0F));
            }
            if (x.chance(0.015)) {
                // The server sits it down or stands it up (time of the change: now, or a bit ago).
                boolean sitting = x.chance(0.5);
                long when = start + t - x.range(0, 60);
                addEvent(sc, t, new CamelPose(MOUNT, sitting, sitting ? -when : when));
            }
            if (x.chance(0.01)) {
                addEvent(sc, t, new Dash(MOUNT, x.chance(0.5)));
            }
            if (x.chance(0.005)) {
                addEvent(sc, t, new Mounts.HorseFlags(MOUNT, x.chance(0.5) ? 32 : 0));
            }
            if (x.chance(0.01)) {
                addEvent(sc, t, new Mounts.Attribute(MOUNT, "movement_speed", 0.05 + x.nextDouble() * 0.15));
            }
        }
        if (x.chance(0.1)) {
            int t = x.range(ticks / 2, ticks - 1);
            addEvent(sc, t, new Ext.Ride(MOUNT, new int[0]));
            if (x.chance(0.5) && t + 3 < ticks) {
                addEvent(sc, t + 3, new Ext.Ride(MOUNT, new int[] {Harness.PLAYER_ENTITY_ID}));
            }
        }
        sc.description = "randomized " + type + " case: steps, fluids, grounds, ceilings; keys, dashes, sprint, sitting, corrections";
        return sc;
    }

    static final long GOLDEN_SEED = 1;
    static final int GOLDEN_COUNT = 4;
    static final int GOLDEN_TICKS = 60;

    static List<Scenario> golden() {
        List<Scenario> l = new ArrayList<>(cases());
        for (int i = 0; i < GOLDEN_COUNT; i++) {
            l.add(fuzz(GOLDEN_SEED, i, GOLDEN_TICKS));
        }
        return l;
    }

    static void writeGolden(Path dir) throws IOException {
        Io.write(dir.resolve("mounts_camel.jsonl.gz"), sink -> Main.runAll(golden(), sink));
    }

    /**
     * Commands: {@code mounts-camel [--out FILE]} (the golden file) and {@code mounts-camel-fuzz [--seed N]
     * [--count N] [--ticks N] [--out FILE]}. Returns false for an unknown command.
     */
    static boolean command(String cmd, Io.Args a, Path golden) throws IOException {
        if (cmd.equals("mounts-camel")) {
            Io.bestCompression = true;
            Io.write(a.path("--out", golden.resolve("mounts_camel.jsonl.gz")), sink -> Main.runAll(golden(), sink));
            return true;
        }
        if (cmd.equals("mounts-camel-fuzz")) {
            long seed = a.lng("--seed", 1);
            int count = (int) a.lng("--count", 100);
            int ticks = (int) a.lng("--ticks", 120);
            Path out = a.path("--out", Path.of("cache", Main.VERSION, "fuzz-mounts-camel", "mounts_camel_s" + seed + ".jsonl.gz"));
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
