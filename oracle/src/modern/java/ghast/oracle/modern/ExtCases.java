package ghast.oracle.modern;

import ghast.oracle.Io;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;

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
import static ghast.oracle.Scenario.USE;

/** Hand-written and randomized cases for the mechanics of {@link Ext} (one group per mechanic). */
final class ExtCases {
    private ExtCases() {}

    private static int s(String spec) {
        return States.id(spec);
    }

    private static Scenario flat(String name) {
        return new Scenario(name).fill(-48, 63, -48, 48, 63, 48, s("stone"), 0);
    }

    private static Scenario elytra(Scenario sc) {
        Ext.setup(sc).chest = "elytra";
        return sc;
    }

    private static void addEvent(Scenario sc, int tick, Scenario.Event e) {
        Scenario.Tick tk = sc.ticks.get(tick);
        List<Scenario.Event> events = new ArrayList<>(tk.events());
        events.add(e);
        sc.ticks.set(tick, new Scenario.Tick(tk.keys(), tk.yaw(), tk.pitch(), List.copyOf(events)));
    }

    private static final int FF = 0x80;

    /** Mechanics with a golden file {@code <name>.jsonl.gz}: hand-written cases + the golden fuzz cases. */
    static final String[] MECHANICS = {"elytra", "riptide", "entities", "nether", "border", "boats", "minecarts"};

    static List<Scenario> scenarios(String mechanic) {
        return switch (mechanic) {
            case "elytra" -> elytra();
            case "riptide" -> riptide();
            case "entities" -> entities();
            case "nether" -> nether();
            case "border" -> border();
            case "boats" -> boats();
            case "minecarts" -> minecarts();
            default -> throw new IllegalArgumentException("mechanic " + mechanic);
        };
    }

    static Scenario fuzz(String mechanic, long seed, int index, int ticks) {
        return switch (mechanic) {
            case "elytra" -> elytraFuzz(seed, index, ticks);
            case "riptide" -> riptideFuzz(seed, index, ticks);
            case "entities" -> entitiesFuzz(seed, index, ticks);
            // Cache runs only (no golden file): the entities fuzz with the player scaled up to the
            // attribute's maximum, entities spread over its box.
            case "entities-large" -> entitiesLargeFuzz(seed, index, ticks);
            case "nether" -> netherFuzz(seed, index, ticks);
            case "border" -> borderFuzz(seed, index, ticks);
            case "boats" -> boatsFuzz(seed, index, ticks);
            // Cache runs only (no golden file): glide starts in and over lava, boats over bubble columns.
            case "elytra-lava" -> elytraLavaFuzz(seed, index, ticks);
            case "boats-bubble" -> boatsBubbleFuzz(seed, index, ticks);
            case "minecarts" -> minecartsFuzz(seed, index, ticks);
            default -> throw new IllegalArgumentException("mechanic " + mechanic);
        };
    }

    static List<Scenario> golden(String mechanic) {
        List<Scenario> l = new ArrayList<>(scenarios(mechanic));
        for (int i = 0; i < Main.GOLDEN_FUZZ_COUNT; i++) {
            l.add(fuzz(mechanic, Main.GOLDEN_FUZZ_SEED, i, Main.GOLDEN_FUZZ_TICKS));
        }
        l.addAll(ExtBoard.extra(mechanic));
        if (mechanic.equals("riptide")) {
            l.addAll(riptideTouch());
            for (int i = 0; i < RIPTIDE_TOUCH_FUZZ; i++) {
                l.add(riptideTouchFuzz(Main.GOLDEN_FUZZ_SEED, i, Main.GOLDEN_FUZZ_TICKS));
            }
            l.addAll(riptideLaunchUnder());
        }
        return l;
    }

    /**
     * The ground launch's move 1.2 blocks up ({@code TridentItem.releaseUsing}: {@code move(SELF, (0, 1.2,
     * 0))}) under a collidable entity: the move collides with it like any other ({@code
     * Entity.collide} with the level's entity collisions), so the player rises only to the entity's
     * box. Appended at the end of the riptide golden file.
     */
    static List<Scenario> riptideLaunchUnder() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        String[][] over = {{"oak_boat", "66.3"}, {"shulker", "66.0"}, {"oak_boat", "67.5"}};
        for (String[] o : over) {
            String name = "riptide_rain_under_" + o[0] + "_" + o[1].replace('.', '_');
            Scenario sc = with(trident(flat(name), 2), sp(100, o[0], 0.5, Double.parseDouble(o[1]), 0.5))
                    .desc("in the rain on open ground under a " + o[0] + " at y " + o[1] + ": the 1.2 move up stops at its box")
                    .spawn(0.5, 64, 0.5, 45, -20);
            Ext.setup(sc).raining = true;
            l.add(sc.run(3, 0).run(12, USE).run(20, 0));
        }
        return l;
    }

    static void writeGolden(Path dir) throws IOException {
        for (String m : MECHANICS) {
            Io.write(dir.resolve(m + ".jsonl.gz"), sink -> Main.runAll(golden(m), sink));
        }
    }

    /**
     * Commands: {@code <mechanic> [--out FILE]} (its golden file) and {@code ext-fuzz --mechanic M [--seed N]
     * [--count N] [--ticks N] [--out FILE]}. Returns false for an unknown command.
     */
    static boolean command(String cmd, Io.Args a, Path golden) throws IOException {
        if (List.of(MECHANICS).contains(cmd)) {
            Io.bestCompression = true;
            Io.write(a.path("--out", golden.resolve(cmd + ".jsonl.gz")), sink -> Main.runAll(golden(cmd), sink));
            return true;
        }
        if (cmd.equals("jdk-cos")) {
            jdkCos(Path.of(a.str("--out", null)));
            return true;
        }
        if (cmd.equals("jdk-drop-trig")) {
            jdkDropTrig(Path.of(a.str("--out", null)));
            return true;
        }
        if (cmd.equals("ext-fuzz")) {
            String m = a.str("--mechanic", "elytra");
            long seed = a.lng("--seed", 1);
            int count = (int) a.lng("--count", 100);
            int ticks = (int) a.lng("--ticks", 100);
            Path out = a.path("--out", Path.of("cache", Main.VERSION, "fuzz-" + m, m + "_s" + seed + ".jsonl.gz"));
            Io.write(out, sink -> {
                for (int i = 0; i < count; i++) {
                    Main.run(fuzz(m, seed, i, ticks), sink);
                }
            });
            return true;
        }
        return false;
    }

    // ---- elytra ------------------------------------------------------------------------------------

    static List<Scenario> elytra() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        l.add(elytra(flat("elytra_start_glide")).desc("fall, press jump in the air: START_FALL_FLYING, glide level, dive, climb")
                .spawn(0.5, 110, 0.5, 0, 0).run(4, 0).run(1, JUMP).run(30, 0).turn(10, 0, 0, 4).run(15, 0, 0, 40)
                .turn(20, 0, 0, -5).run(30, 0, 3, -50));
        l.add(elytra(flat("elytra_jump_from_ground")).desc("jump on the ground (no glide), keep holding (no retrigger), press again in the air")
                .spawn(0.5, 64, 0.5, 90, 10).run(2, 0).run(8, JUMP | FORWARD).run(1, FORWARD).run(1, JUMP | FORWARD).run(40, FORWARD));
        Scenario broken = elytra(flat("elytra_broken")).desc("elytra at max damage - 1: jump in the air does not glide")
                .spawn(0.5, 90, 0.5, 0, 0);
        Ext.setup(broken).chestDamage = 431;
        l.add(broken.run(3, 0).run(1, JUMP).run(20, 0).run(1, JUMP).run(10, 0));
        l.add(new Scenario("elytra_no_chest").fill(-8, 63, -8, 8, 63, 8, s("stone"), 0)
                .desc("no elytra: jump in the air does nothing").spawn(0.5, 80, 0.5, 0, 0).run(3, 0).run(1, JUMP).run(20, 0));
        l.add(elytra(flat("elytra_water").fill(-6, 64, -6, 6, 70, 6, s("water"), 0))
                .desc("in water: no glide; fall into water while gliding (fluid travel first)")
                .spawn(0.5, 68, 0.5, 0, 0).run(3, 0).run(1, JUMP).run(10, 0));
        l.add(elytra(flat("elytra_into_water").fill(-6, 60, 10, 6, 66, 30, s("water"), 0))
                .desc("glide down into a pool: fluid travel while the flag stays set; sprint-swim attempts")
                .spawn(0.5, 80, 0.5, 0, 0).run(3, 0).run(1, JUMP).run(40, 0, 0, 30).run(20, FORWARD | SPRINT, 0, 30));
        Scenario land = elytra(flat("elytra_landing")).desc("glide to the ground: the client keeps gliding until the server clears flag 7")
                .spawn(0.5, 72, 0.5, 0, 0).run(3, 0).run(1, JUMP).run(40, 0, 0, 15).run(20, FORWARD);
        addEvent(land, 52, new Ext.SharedFlags(0, FF));
        l.add(land);
        l.add(elytra(flat("elytra_ladder").fill(-1, 64, 12, 1, 90, 12, s("stone"), 0).fill(-1, 64, 11, 1, 90, 11, s("ladder[facing=north]"), 0))
                .desc("glide into a ladder: onClimbable stops gliding on the client (stopFallFlying)")
                .spawn(0.5, 85, 0.5, 0, 0).run(3, 0).run(1, JUMP).run(40, FORWARD, 0, 5));
        l.add(elytra(flat("elytra_vines").fill(-3, 64, 10, 3, 90, 13, s("vine[south=true]"), 0))
                .desc("glide through vines (#can_glide_through): not climbable while gliding")
                .spawn(0.5, 85, 0.5, 0, 0).run(3, 0).run(1, JUMP).run(30, 0, 0, 5).run(1, JUMP).run(10, 0));
        l.add(elytra(flat("elytra_wall").fill(-5, 64, 8, 5, 100, 8, s("stone"), 0))
                .desc("glide into a wall (horizontal collision)").spawn(0.5, 90, 0.5, 0, 0).run(3, 0).run(1, JUMP).run(25, 0, 0, 10));
        Scenario creative = elytra(flat("elytra_creative")).desc("creative: a double tap toggles flight (no glide); flying: cannot glide")
                .spawn(0.5, 80, 0.5, 0, 0).mode(Scenario.GameMode.CREATIVE);
        l.add(creative.run(3, 0).run(1, JUMP).run(2, 0).run(1, JUMP).run(10, 0).run(1, JUMP).run(5, 0).run(1, JUMP).run(2, 0)
                .run(1, JUMP).run(30, 0));
        Scenario lev = elytra(flat("elytra_levitation")).desc("levitation: cannot glide").spawn(0.5, 80, 0.5, 0, 0)
                .effect(Scenarios.eff("levitation"), 0);
        l.add(lev.run(3, 0).run(1, JUMP).run(20, 0));
        Scenario slow = elytra(flat("elytra_slow_falling")).desc("slow falling while gliding (gravity 0.01 when falling)")
                .spawn(0.5, 100, 0.5, 0, 0).effect(Scenarios.eff("slow_falling"), 0);
        l.add(slow.run(3, 0).run(1, JUMP).run(40, 0, 0, 20).run(20, 0, 0, -30));
        l.add(elytra(flat("elytra_ceiling").fill(-4, 66, 2, 4, 66, 30, s("stone"), 0))
                .desc("glide under a low ceiling (pose 0.6 high), then the flag is cleared under it")
                .spawn(0.5, 65.2, 0.5, 0, 0).velocity(0, 0, 1.2).run(1, JUMP).run(12, 0).run(10, FORWARD));
        Scenario ceil = l.get(l.size() - 1);
        addEvent(ceil, 8, new Ext.SharedFlags(0, FF));
        Scenario fw = elytra(flat("elytra_fireworks")).desc("two rockets attached: boost along the look vector, removed by the server")
                .spawn(0.5, 120, 0.5, 30, 0).run(3, 0).run(1, JUMP).run(10, 0).run(40, 0, 30, -20).run(30, 0, 60, 10);
        addEvent(fw, 8, new Ext.Firework(1001));
        addEvent(fw, 20, new Ext.Firework(1002));
        addEvent(fw, 26, new Ext.Remove(1001));
        addEvent(fw, 40, new Ext.Remove(1002));
        addEvent(fw, 50, new Ext.Firework(1003));
        addEvent(fw, 75, new Ext.Remove(1003));
        l.add(fw);
        Scenario fwGround = elytra(flat("elytra_firework_not_gliding")).desc("a rocket attached to a player who is not gliding: no boost")
                .spawn(0.5, 64, 0.5, 0, -30).run(5, FORWARD);
        addEvent(fwGround, 1, new Ext.Firework(1001));
        l.add(fwGround.run(20, FORWARD).run(1, JUMP).run(10, 0));
        Scenario use = elytra(flat("elytra_firework_use")).desc("use a rocket while gliding: use_item + swing, the server spawns it 2 ticks later")
                .spawn(0.5, 110, 0.5, 0, 0);
        Ext.setup(use).hand = "firework_rocket";
        use.run(3, 0).run(1, USE).run(2, 0).run(1, JUMP).run(5, 0).run(1, USE).run(30, 0);
        addEvent(use, 14, new Ext.Firework(1001));
        addEvent(use, 33, new Ext.Remove(1001));
        l.add(use);
        Scenario flags = elytra(flat("elytra_server_flags")).desc("server entity data: sprint / swim bits, flag 7 set and cleared from the server")
                .spawn(0.5, 100, 0.5, 0, 0).run(3, FORWARD);
        flags.run(10, FORWARD).run(30, FORWARD | SPRINT).run(20, 0);
        addEvent(flags, 2, new Ext.SharedFlags(FF, 0));
        addEvent(flags, 12, new Ext.SharedFlags(0x08, 0));
        addEvent(flags, 20, new Ext.SharedFlags(0x10, 0x08));
        addEvent(flags, 30, new Ext.SharedFlags(0, 0x90));
        addEvent(flags, 40, new Ext.SharedFlags(0x88, 0));
        l.add(flags);
        Scenario started = elytra(flat("elytra_setup_gliding")).desc("join gliding (flag 7 in the setup entity data), sneak and strafe")
                .spawn(0.5, 100, 0.5, 45, 10).velocity(1.0, -0.2, 1.0);
        Ext.setup(started).fallFlying = true;
        l.add(started.run(10, 0).run(10, SNEAK).run(10, LEFT | FORWARD).run(10, BACK).run(10, JUMP));
        Scenario unequip = elytra(flat("elytra_unequip")).desc("elytra taken off while gliding: the client keeps gliding; no restart")
                .spawn(0.5, 110, 0.5, 0, 0).run(3, 0).run(1, JUMP).run(15, 0).run(1, JUMP).run(10, 0);
        addEvent(unequip, 10, new Ext.Equip("chest", null, 0));
        addEvent(unequip, 15, new Ext.SharedFlags(0, FF));
        addEvent(unequip, 22, new Ext.Equip("chest", "elytra", 0));
        l.add(unequip.run(1, JUMP).run(15, 0));
        Scenario edge = elytra(new Scenario("elytra_rocket_chunk_edge").outside(Scenario.Outside.UNLOADED)
                .fill(-16, 63, -96, -1, 63, 15, s("stone"), 0))
                .desc("glide along a loaded / unloaded chunk border: the rocket at the right hand moves into the unloaded chunk and stops ticking; left-handed next")
                .spawn(-0.3, 110, 8.5, 180, 0).run(3, 0).run(1, JUMP).run(30, 0);
        addEvent(edge, 6, new Ext.Firework(1001));
        addEvent(edge, 16, new Ext.Remove(1001));
        l.add(edge);
        Scenario edgeLeft = elytra(new Scenario("elytra_rocket_chunk_edge_left").outside(Scenario.Outside.UNLOADED)
                .fill(-16, 63, -96, -1, 63, 15, s("stone"), 0))
                .desc("left-handed: the rocket stays on the loaded side and keeps boosting").spawn(-0.3, 110, 8.5, 180, 0);
        Ext.setup(edgeLeft).leftHanded = true;
        edgeLeft.run(3, 0).run(1, JUMP).run(30, 0);
        addEvent(edgeLeft, 6, new Ext.Firework(1001));
        addEvent(edgeLeft, 16, new Ext.Remove(1001));
        l.add(edgeLeft);
        Scenario steep = elytra(flat("elytra_steep")).desc("look straight down and straight up while gliding (lift, conversion terms)")
                .spawn(0.5, 200, 0.5, 0, 0).run(3, 0).run(1, JUMP).run(20, 0, 0, 90).run(20, 0, 0, -90).run(20, 0, 0, -45);
        l.add(steep);
        return l;
    }

    /**
     * Randomized elytra cases: the {@code withExtras} case (terrain, attributes, effects, inbound packets)
     * with an elytra (sometimes broken or missing), often raised or started gliding, frequent jump presses,
     * wide pitch changes, and server packets: flag 7 cleared or set, sprint / swim bits, attached rockets
     * (added and removed), the chest item swapped; big dripleaf is removed from the terrain (see the
     * oracle README). Cases get an {@code _el} suffix.
     */
    static Scenario elytraFuzz(long seed, int index, int ticks) {
        Scenario base = Fuzz.withExtras(seed, index, ticks, false);
        Scenario sc = new Scenario(base.name + "_el");
        copy(base, sc);
        // No big dripleaf: an attached rocket's ray that hits one tilts it on the client (the block's
        // projectile hook runs client-side too), a world change the physics does not model.
        sc.fills.removeIf(f -> States.name(States.byId(f.id())).startsWith("minecraft:big_dripleaf["));
        Rng x = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x656c79747261L);
        Ext.Setup st = Ext.setup(sc);
        if (x.chance(0.92)) {
            st.chest = "elytra";
            if (x.chance(0.05)) {
                st.chestDamage = 431;
            } else if (x.chance(0.2)) {
                st.chestDamage = x.range(1, 430);
            }
        }
        if (x.chance(0.6)) {
            sc.y += x.range(2, 60) + x.nextDouble();
        }
        if (x.chance(0.3)) {
            st.fallFlying = true;
        }
        if (x.chance(0.3)) {
            st.leftHanded = true;
        }
        if (x.chance(0.3)) {
            sc.velocity((x.nextDouble() - 0.5) * 3, (x.nextDouble() - 0.7) * 2, (x.nextDouble() - 0.5) * 3);
        }
        // Jump presses and look changes over the base input.
        float pitch = sc.pitch;
        for (int i = 0; i < sc.ticks.size(); i++) {
            Scenario.Tick tk = sc.ticks.get(i);
            int keys = tk.keys();
            if (x.chance(0.12)) {
                keys ^= JUMP;
            }
            float p = tk.pitch();
            if (x.chance(0.7)) {
                if (x.chance(0.1)) {
                    pitch = (float) (x.nextDouble() * 180 - 90);
                } else {
                    pitch = Math.max(-90f, Math.min(90f, pitch + (float) ((x.nextDouble() - 0.5) * 12)));
                }
                p = pitch;
            }
            sc.ticks.set(i, new Scenario.Tick(keys, tk.yaw(), p, tk.events()));
        }
        int nextId = 2000;
        List<int[]> live = new ArrayList<>();
        for (int i = 0; i < sc.ticks.size(); i++) {
            if (x.chance(0.035)) {
                addEvent(sc, i, new Ext.SharedFlags(0, FF));
            }
            if (x.chance(0.015)) {
                addEvent(sc, i, new Ext.SharedFlags(FF, 0));
            }
            if (x.chance(0.01)) {
                int bits = x.pick(new int[] {0x08, 0x10, 0x18});
                addEvent(sc, i, x.chance(0.5) ? new Ext.SharedFlags(bits, 0) : new Ext.SharedFlags(0, bits));
            }
            if (x.chance(0.04) && live.size() < 3) {
                int id = nextId++;
                addEvent(sc, i, new Ext.Firework(id));
                live.add(new int[] {id, i + x.range(1, 25)});
            }
            for (int k = live.size() - 1; k >= 0; k--) {
                if (live.get(k)[1] == i) {
                    addEvent(sc, i, new Ext.Remove(live.get(k)[0]));
                    live.remove(k);
                }
            }
            if (x.chance(0.01)) {
                boolean on = x.chance(0.6);
                addEvent(sc, i, new Ext.Equip("chest", on ? "elytra" : null, on && x.chance(0.2) ? 431 : 0));
            }
        }
        sc.description += ", elytra";
        return sc;
    }

    /**
     * The elytra fuzz in and over lava (cases {@code …_ell}): an elytra on the chest, a lava pool
     * (sources or flowing) around and under the spawn, jump presses while airborne in it. 26.3's
     * {@code tryToStartFallFlying} refuses a start in any liquid, earlier versions only in water.
     */
    static Scenario elytraLavaFuzz(long seed, int index, int ticks) {
        Scenario base = elytraFuzz(seed, index, ticks);
        Scenario sc = new Scenario(base.name + "l");
        copy(base, sc);
        sc.versionSetup = base.versionSetup;
        Rng x = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x6c617661L);
        Ext.Setup st = Ext.setup(sc);
        st.chest = "elytra";
        st.chestDamage = 0;
        int bx = (int) Math.floor(sc.x), by = (int) Math.floor(sc.y), bz = (int) Math.floor(sc.z);
        int r = x.range(1, 4), below = x.range(1, 6), above = x.range(0, 2);
        String lava = x.chance(0.75) ? "lava" : "lava[level=" + x.range(1, 7) + "]";
        sc.fill(bx - r, by - below, bz - r, bx + r, by + above, bz + r, s(lava), 0);
        if (x.chance(0.5)) {
            sc.fill(bx - r, by - below - 1, bz - r, bx + r, by - below - 1, bz + r, s("stone"), 0);
        }
        sc.description += ", in lava";
        return sc;
    }

    /**
     * {@code Math.cos} of every float argument from bits 0 to {@code (float) (PI / 2)} + 64 ulps, each as 8
     * bytes little-endian, for the table of {@code ghast_physics::modern::jdk_math} (gliding reads
     * {@code Math.cos} of the pitch; this JVM's intrinsic is not the correctly rounded cosine).
     */
    static void jdkCos(Path out) throws IOException {
        int hi = Float.floatToIntBits((float) (Math.PI / 2)) + 64;
        try (java.io.OutputStream o = new java.io.BufferedOutputStream(java.nio.file.Files.newOutputStream(out), 1 << 20)) {
            byte[] buf = new byte[8 * 4096];
            int k = 0;
            for (int b = 0; b <= hi; b++) {
                long c = Double.doubleToRawLongBits(Math.cos((double) Float.intBitsToFloat(b)));
                for (int s = 0; s < 8; s++) {
                    buf[k++] = (byte) (c >>> (8 * s));
                }
                if (k == buf.length) {
                    o.write(buf);
                    k = 0;
                }
            }
            o.write(buf, 0, k);
        }
    }

    /**
     * {@code Math.cos} then {@code Math.sin} of every item drop angle {@code nextFloat() * (float) (2 pi)}
     * ({@code k / 2^24} for each 24-bit {@code k}), each as 8 bytes little-endian, for the table of
     * {@code ghast_physics::jdk_trig} (a hand drop's random spread reads this JVM's intrinsics).
     */
    static void jdkDropTrig(Path out) throws IOException {
        float tau = (float) (Math.PI * 2);
        try (java.io.OutputStream o = new java.io.BufferedOutputStream(java.nio.file.Files.newOutputStream(out), 1 << 20)) {
            byte[] buf = new byte[16 * 4096];
            int n = 0;
            for (int k = 0; k < 1 << 24; k++) {
                float a = k / (float) (1 << 24) * tau;
                long c = Double.doubleToRawLongBits(Math.cos(a));
                long s = Double.doubleToRawLongBits(Math.sin(a));
                for (int i = 0; i < 8; i++) {
                    buf[n + i] = (byte) (c >>> (8 * i));
                    buf[n + 8 + i] = (byte) (s >>> (8 * i));
                }
                n += 16;
                if (n == buf.length) {
                    o.write(buf);
                    n = 0;
                }
            }
            o.write(buf, 0, n);
        }
    }

    // ---- riptide -----------------------------------------------------------------------------------

    private static Scenario trident(Scenario sc, int level) {
        Ext.Setup st = Ext.setup(sc);
        st.hand = "trident";
        st.riptide = level;
        return sc;
    }

    private static Scenario pool(String name) {
        return flat(name).fill(-8, 60, -8, 8, 62, 8, s("stone"), 0).fill(-7, 61, -7, 7, 63, 7, s("water"), 0);
    }

    static List<Scenario> riptide() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        Scenario w = trident(pool("riptide_water"), 3).desc("riptide III in water: hold 12 ticks, release looking up; the server's spin flag a tick later")
                .spawn(0.5, 62, 0.5, 0, -40).run(3, 0).run(12, USE).run(30, 0);
        addEvent(w, 16, new Ext.LivingFlags(4, 0));
        addEvent(w, 36, new Ext.LivingFlags(0, 4));
        l.add(w);
        l.add(trident(pool("riptide_short_hold"), 3).desc("released after 6 ticks: nothing").spawn(0.5, 62, 0.5, 0, -40)
                .run(3, 0).run(6, USE).run(10, 0).run(9, USE).run(10, 0).run(10, USE).run(15, 0));
        l.add(trident(flat("riptide_dry"), 3).desc("on land without rain: the trident cannot be used").spawn(0.5, 64, 0.5, 0, -30)
                .run(3, 0).run(15, USE).run(10, 0));
        Scenario rain = trident(flat("riptide_rain"), 2).desc("in the rain on open ground: move up 1.2 first, then the push").spawn(0.5, 64, 0.5, 45, -20);
        Ext.setup(rain).raining = true;
        l.add(rain.run(3, 0).run(12, USE).run(40, 0));
        Scenario roof = trident(flat("riptide_rain_roof").fill(-3, 67, -3, 3, 67, 3, s("stone"), 0), 2)
                .desc("rain under a roof: no riptide").spawn(0.5, 64, 0.5, 45, -20);
        Ext.setup(roof).raining = true;
        l.add(roof.run(3, 0).run(12, USE).run(10, 0));
        Scenario wall = trident(pool("riptide_wall").fill(-7, 61, 5, 7, 75, 5, s("stone"), 0), 3)
                .desc("launch into a wall: a horizontal collision ends the spin counter").spawn(0.5, 62, 0.5, 0, -10);
        wall.run(3, 0).run(11, USE).run(25, 0);
        addEvent(wall, 15, new Ext.LivingFlags(4, 0));
        addEvent(wall, 30, new Ext.LivingFlags(0, 4));
        l.add(wall);
        for (int lvl = 1; lvl <= 3; lvl++) {
            Scenario c = trident(pool("riptide_level" + lvl), lvl).desc("riptide " + lvl + " straight up, then down into the pool")
                    .spawn(0.5, 62, 0.5, 0, -90).run(2, 0).run(10, USE).run(40, 0, 0, 30);
            addEvent(c, 13, new Ext.LivingFlags(4, 0));
            addEvent(c, 33, new Ext.LivingFlags(0, 4));
            l.add(c);
        }
        Scenario low = trident(pool("riptide_spin_pose").fill(-7, 65, -7, 7, 65, 7, s("stone"), 0), 3)
                .desc("spin pose (0.6 high) under a ceiling until the flag clears").spawn(0.5, 62, 0.5, 90, 0);
        low.run(2, 0).run(10, USE).run(30, FORWARD);
        addEvent(low, 13, new Ext.LivingFlags(4, 0));
        addEvent(low, 25, new Ext.LivingFlags(0, 4));
        l.add(low);
        Scenario glide = trident(pool("riptide_then_glide"), 3).desc("riptide out of the water, then glide (elytra)")
                .spawn(0.5, 62, 0.5, 0, -60);
        Ext.setup(glide).chest = "elytra";
        glide.run(2, 0).run(10, USE).run(8, 0).run(1, JUMP).run(30, 0, 0, 10);
        addEvent(glide, 13, new Ext.LivingFlags(4, 0));
        addEvent(glide, 33, new Ext.LivingFlags(0, 4));
        l.add(glide);
        // A passenger: TridentItem.use starts (rain), releaseUsing does nothing (26.x checks
        // isPassenger; 1.16.5 has no such check).
        Scenario cart = with(trident(flat("riptide_rain_minecart"), 2), sp(100, "minecart", 0.5, 64, 0.5))
                .desc("in the rain riding a minecart: the use starts, the release launches nothing").spawn(0.5, 64, 0.5, 45, -20);
        Ext.setup(cart).raining = true;
        cart.run(3, 0).run(12, USE).run(15, 0);
        addEvent(cart, 0, new Ext.Ride(100, new int[] {Harness.PLAYER_ENTITY_ID}));
        l.add(cart);
        return l;
    }

    /**
     * Randomized riptide cases: the {@code withExtras} case, often with a pool at the spawn and rain, a
     * trident with riptide I-III in the hand, use-key spans of 3-25 ticks, wide pitch changes, the
     * server's spin flag set and cleared, sometimes an elytra. Cases get an {@code _rt} suffix.
     */
    static Scenario riptideFuzz(long seed, int index, int ticks) {
        Scenario base = Fuzz.withExtras(seed, index, ticks, false);
        Scenario sc = new Scenario(base.name + "_rt");
        copy(base, sc);
        Rng x = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x7269707469L);
        trident(sc, x.range(1, 3));
        Ext.Setup st = Ext.setup(sc);
        if (x.chance(0.7)) {
            int bx = (int) Math.floor(sc.x), by = (int) Math.floor(sc.y), bz = (int) Math.floor(sc.z);
            int r = x.range(2, 6), d = x.range(1, 4);
            sc.fill(bx - r, by - d, bz - r, bx + r, by + x.range(0, 2), bz + r, s("water"), 0);
        }
        if (x.chance(0.3)) {
            st.raining = true;
        }
        if (x.chance(0.2)) {
            st.chest = "elytra";
        }
        boolean held = false;
        int span = 0;
        float pitch = sc.pitch;
        for (int i = 0; i < sc.ticks.size(); i++) {
            Scenario.Tick tk = sc.ticks.get(i);
            if (span-- <= 0) {
                held = !held;
                span = held ? x.range(3, 25) : x.range(1, 12);
            }
            int keys = (tk.keys() & ~USE) | (held ? USE : 0);
            if (x.chance(0.08)) {
                keys ^= JUMP;
            }
            if (x.chance(0.5)) {
                pitch = x.chance(0.15) ? (float) (x.nextDouble() * 180 - 90)
                        : Math.max(-90f, Math.min(90f, pitch + (float) ((x.nextDouble() - 0.5) * 20)));
            }
            sc.ticks.set(i, new Scenario.Tick(keys, tk.yaw(), pitch, tk.events()));
        }
        for (int i = 0; i < sc.ticks.size(); i++) {
            if (x.chance(0.04)) {
                addEvent(sc, i, new Ext.LivingFlags(4, 0));
            }
            if (x.chance(0.04)) {
                addEvent(sc, i, new Ext.LivingFlags(0, 4));
            }
            if (st.chest != null && x.chance(0.02)) {
                addEvent(sc, i, new Ext.SharedFlags(0, FF));
            }
        }
        sc.description += ", riptide";
        return sc;
    }

    /** Randomized riptide cases with other entities at the end of the riptide golden file. */
    static final int RIPTIDE_TOUCH_FUZZ = 10;

    /** A riptide III launch towards +z from the pool, with {@code spawns} around; the spin flag set and cleared. */
    private static Scenario spinInto(String name, String desc, float pitch, Ext.Spawn... spawns) {
        Scenario sc = with(trident(pool(name), 3), spawns).desc(desc).spawn(0.5, 62, 0.5, 0, pitch);
        sc.run(3, 0).run(11, USE).run(25, 0);
        addEvent(sc, 15, new Ext.LivingFlags(4, 0));
        addEvent(sc, 30, new Ext.LivingFlags(0, 4));
        return sc;
    }

    /**
     * The spin touching other entities ({@code LivingEntity.checkAutoSpinAttack} over the box swept by
     * the travel): a living one is attacked (the counter ends, the motion is scaled by -0.2); other
     * entities there end nothing and keep a horizontal collision from ending the counter. Appended after
     * the fuzz cases of the riptide golden file (older lines stay where they are).
     */
    static List<Scenario> riptideTouch() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        l.add(spinInto("riptide_hit_zombie", "the spin runs into a zombie: counter ends, motion x -0.2", -5,
                sp(100, "zombie", 0.5, 62, 5.0)));
        l.add(spinInto("riptide_hit_armor_stand", "an armor stand is living: the spin hits it", -5,
                sp(100, "armor_stand", 0.6, 62, 4.0)));
        l.add(spinInto("riptide_hit_cow_late", "a cow on the shore a few ticks away, launched upwards", -15,
                sp(100, "cow", 0.5, 64, 12.0)));
        l.add(spinInto("riptide_pass_minecart", "a minecart is not living: the spin goes on through it", -5,
                sp(100, "minecart", 0.5, 62, 4.0)));
        Scenario wall = with(trident(pool("riptide_minecart_wall").fill(-7, 61, 6, 7, 75, 6, s("stone"), 0), 3),
                sp(100, "minecart", 0.5, 62, 5.0))
                .desc("a minecart in front of a wall: the collision does not end the spin while it is touched")
                .spawn(0.5, 62, 0.5, 0, -10);
        wall.run(3, 0).run(11, USE).run(25, 0);
        addEvent(wall, 15, new Ext.LivingFlags(4, 0));
        addEvent(wall, 30, new Ext.LivingFlags(0, 4));
        l.add(wall);
        l.add(spinInto("riptide_boat_then_zombie", "a boat (collides, not living) and a zombie behind it", -5,
                sp(100, "oak_boat", 0.5, 62.5, 3.0), sp(101, "zombie", 1.5, 62, 6.0)));
        l.add(spinInto("riptide_miss_zombie", "a zombie just beside the path", -5,
                sp(100, "zombie", 1.62, 62, 5.0)));
        // Launched at an angle into the wall, the player slides along it into a zombie: hit only
        // while the counter runs.
        for (boolean cart : new boolean[] {false, true}) {
            String name = cart ? "riptide_minecart_wall_zombie" : "riptide_wall_zombie";
            Scenario sc = trident(pool(name).fill(-7, 61, 6, 7, 75, 6, s("stone"), 0), 3)
                    .desc(cart ? "a minecart where the spin meets the wall keeps the counter; sliding along it into a zombie hits it"
                            : "the wall ends the counter; sliding along it into a zombie hits nothing")
                    .spawn(0.5, 62, 0.5, -20, -10);
            if (cart) {
                with(sc, sp(100, "minecart", 2.6, 62, 5.2), sp(101, "zombie", 3.9, 62, 5.5));
            } else {
                with(sc, sp(101, "zombie", 3.9, 62, 5.5));
            }
            sc.run(3, 0).run(11, USE).run(25, 0);
            addEvent(sc, 15, new Ext.LivingFlags(4, 0));
            addEvent(sc, 30, new Ext.LivingFlags(0, 4));
            l.add(sc);
        }
        return l;
    }

    private static final String[] SPIN_POOL = {"zombie", "armor_stand", "cow", "villager", "oak_boat", "minecart", "item_frame",
            "bat", "shulker", "slime", "chicken", "bamboo_raft"};

    /**
     * The riptide fuzz with 1-8 entities of a mixed pool (living or not) within about six blocks of the
     * spawn, some moved by teleport packets. Cases get an {@code _rte} suffix.
     */
    static Scenario riptideTouchFuzz(long seed, int index, int ticks) {
        Scenario base = riptideFuzz(seed, 1000 + index, ticks);
        Scenario sc = new Scenario(base.name + "e");
        copy(base, sc);
        Rng x = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x7370696e74L);
        with(sc);
        int n = x.range(1, 8);
        List<double[]> live = new ArrayList<>();
        for (int i = 0; i < n; i++) {
            double ex = sc.x + (x.nextDouble() - 0.5) * 12, ey = sc.y + (x.nextDouble() - 0.3) * 5, ez = sc.z + (x.nextDouble() - 0.5) * 12;
            Ext.setup(sc).entities.add(new Ext.Spawn(300 + i, x.pick(SPIN_POOL), ex, ey, ez, (float) (x.nextDouble() * 360)));
            live.add(new double[] {300 + i, ex, ey, ez});
        }
        for (int t = 0; t < sc.ticks.size(); t++) {
            for (double[] e : live) {
                if (x.chance(0.05)) {
                    e[1] += (x.nextDouble() - 0.5) * 2;
                    e[2] += (x.nextDouble() - 0.5) * 2;
                    e[3] += (x.nextDouble() - 0.5) * 2;
                    addEvent(sc, t, new Ext.Move((int) e[0], e[1], e[2], e[3], (float) (x.nextDouble() * 360), x.chance(0.5)));
                }
            }
        }
        sc.description += ", entities";
        return sc;
    }

    // ---- other entities: collision and pushing ------------------------------------------------------

    private static Scenario with(Scenario sc, Ext.Spawn... spawns) {
        Ext.Setup st = Ext.setup(sc);
        if (st.entities == null) {
            st.entities = new ArrayList<>();
        }
        st.entities.addAll(List.of(spawns));
        return sc;
    }

    private static Ext.Spawn sp(int id, String type, double x, double y, double z) {
        return new Ext.Spawn(id, type, x, y, z, 0.0F);
    }

    static List<Scenario> entities() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        l.add(with(flat("push_zombie"), sp(100, "zombie", 0.8, 64, 0.7)).desc("a zombie overlapping the player pushes it away each tick")
                .spawn(0.5, 64, 0.5, 0, 0).run(30, 0).run(20, FORWARD));
        l.add(with(flat("push_crowd"), sp(100, "villager", 0.2, 64, 0.5), sp(101, "cow", 0.9, 64, 0.2), sp(102, "pig", 0.5, 64, 1.0),
                sp(103, "sheep", 0.45, 64, 0.55)).desc("four mobs around the player: pushes add up in tick order")
                .spawn(0.5, 64, 0.5, 0, 0).run(40, 0));
        l.add(with(flat("push_walk_into_mobs"), sp(100, "cow", 0.5, 64, 3.0), sp(101, "cow", 0.9, 64, 4.2), sp(102, "iron_golem", 0.4, 64, 6))
                .desc("walk and sprint into cows and an iron golem").spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(40, FORWARD | SPRINT));
        l.add(with(flat("no_push_armor_stand_bat_parrot"), sp(100, "armor_stand", 0.6, 64, 0.6), sp(101, "bat", 0.4, 64.5, 0.4),
                sp(102, "parrot", 0.5, 64.2, 0.7)).desc("armor stands, bats and parrots do not push players").spawn(0.5, 64, 0.5, 0, 0).run(30, 0));
        l.add(with(flat("boat_collide"), sp(100, "oak_boat", 0.5, 64, 3.0)).desc("walk into a boat, jump on it, stand, walk off; sneak at its edge")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(12, FORWARD).run(1, FORWARD | JUMP).run(10, FORWARD).run(10, 0)
                .run(20, FORWARD | SNEAK).run(10, FORWARD));
        l.add(with(flat("boat_push"), sp(100, "oak_boat", 0.5, 64, 1.55), sp(101, "bamboo_raft", 1.8, 64, 0.5), sp(102, "birch_chest_boat", -0.9, 63.8, 0.5))
                .desc("boats next to the player push it (their box grown by 0.2)").spawn(0.5, 64, 0.5, 0, 0).run(40, 0));
        l.add(with(flat("shulker_block").fill(-3, 63, 2, 3, 63, 6, s("stone"), 0), sp(100, "shulker", 0.5, 64, 3.5), sp(101, "shulker", 0.5, 65, 4.5))
                .desc("shulkers collide like blocks: walk into one, jump up two").spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(10, FORWARD)
                .run(1, FORWARD | JUMP).run(12, FORWARD).run(1, FORWARD | JUMP).run(15, FORWARD));
        l.add(with(flat("minecart_near"), sp(100, "minecart", 0.7, 64, 0.6), sp(101, "furnace_minecart", 0.5, 64, 1.3))
                .desc("minecarts overlapping the player").spawn(0.5, 64, 0.5, 0, 0).run(30, 0));
        Scenario moving = with(flat("push_moving_zombie"), sp(100, "zombie", 3.0, 64, 0.5)).desc("a zombie walks through the standing player (teleport packets, interpolated)")
                .spawn(0.5, 64, 0.5, 0, 0).run(40, 0);
        for (int i = 0; i < 20; i++) {
            addEvent(moving, 2 + i, new Ext.Move(100, 3.0 - i * 0.25, 64, 0.5 + (i % 3) * 0.05, 90.0F, true));
        }
        l.add(moving);
        l.add(with(flat("push_ladder").fill(0, 64, 1, 0, 70, 1, s("stone"), 0).fill(0, 64, 0, 0, 70, 0, s("ladder[facing=north]"), 0),
                sp(100, "zombie", 0.8, 64.5, 0.5)).desc("on a ladder the player is not pushable").spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(20, FORWARD | JUMP).run(10, 0));
        Scenario spec = with(flat("push_spectator"), sp(100, "zombie", 0.8, 64, 0.7)).desc("spectators are not pushed").spawn(0.5, 64, 0.5, 0, 0);
        l.add(spec.mode(Scenario.GameMode.SPECTATOR).run(20, 0));
        Scenario boatStack = with(flat("boat_stand_on"), sp(100, "oak_boat", 0.5, 64, 0.5)).desc("stand on a boat (spawned in it, pushed up by the step), the boat moves away")
                .spawn(0.5, 64.5625, 0.5, 0, 0).run(15, 0);
        for (int i = 0; i < 10; i++) {
            addEvent(boatStack, 15 - 10 + i, new Ext.Move(100, 0.5 + i * 0.12, 64, 0.5, 0.0F, true));
        }
        l.add(boatStack.run(15, 0));
        Scenario spawnLate = flat("push_spawned_in").desc("mobs spawned and removed mid-case").spawn(0.5, 64, 0.5, 0, 0).run(40, 0);
        with(spawnLate);
        addEvent(spawnLate, 5, new Ext.Spawn(200, "zombie", 0.6, 64, 0.6, 45.0F));
        addEvent(spawnLate, 12, new Ext.Spawn(201, "slime", 0.3, 64, 0.3, 0.0F));
        addEvent(spawnLate, 20, new Ext.Remove(200));
        addEvent(spawnLate, 30, new Ext.Remove(201));
        l.add(spawnLate);
        // A boat's push query (Level.getEntities) visits only the entity sections of its box grown by
        // 2 blocks horizontally and 4 downwards: a boat overlapping a scaled-up player far from the
        // player's section does not find it. Mobs test the local player's box directly
        // (ClientLevel.getPushableEntities). Player at x 15.5 (section 0), scale 16 (9.6 x 28.8).
        Scenario large = with(flat("push_large_scale_section_reach"),
                sp(100, "cow", 19.7, 64, 0.5), // overlaps, far from the player's section: pushes
                sp(101, "zombie", 15.0, 84.5, 1.2), // overlaps high up: pushes
                sp(102, "oak_boat", 19.4, 64, -1.5), // query from section 1 only: no push
                sp(103, "birch_boat", 16.9, 64, 3.0), // query reaches section 0: pushes
                sp(104, "sheep", 12.2, 64, -2.0))
                .desc("a scale-16 player at a section edge: mobs push it, boats only when their query reaches its section");
        large.attributeBases.put("minecraft:scale", 16.0);
        l.add(large.spawn(15.5, 64, 0.5, 0, 0).run(30, 0).run(15, LEFT));
        teams(l);
        l.add(with(flat("no_push_vex_ender_dragon"), sp(100, "vex", 0.3, 64, 0.6), sp(101, "ender_dragon", 0.9, 64, 0.4))
                .desc("vexes (no physics while they tick) and the ender dragon do not push players").spawn(0.5, 64, 0.5, 0, 0).run(30, 0));
        return l;
    }

    private static Ext.Team team(String name, int mode, String rule, String... members) {
        return new Ext.Team(name, mode, rule, List.of(members));
    }

    /**
     * Team collision rules ({@code EntitySelector.pushableBy}: the pusher's team rule and the local
     * player's, same team or not): never, pushOwnTeam, pushOtherTeams and always, as the server's
     * set-player-team packets create, update, fill and remove the teams during the case. Mobs are members
     * by their UUID string, the player by its name.
     */
    private static void teams(List<Scenario> l) {
        String me = Harness.PLAYER_NAME;
        // The player stands in a 1 x 1 cell (walls at x -1 and 1, z -1 and, unless open, 1): the mobs
        // overlapping it keep overlapping it however hard they push, so every rule change shows.
        java.util.function.BiFunction<String, Boolean, Scenario> cell = (name, open) -> {
            Scenario sc = flat(name).fill(-1, 64, -1, -1, 65, 1, s("stone"), 0).fill(1, 64, -1, 1, 65, 1, s("stone"), 0)
                    .fill(0, 64, -1, 0, 65, -1, s("stone"), 0);
            return open ? sc : sc.fill(0, 64, 1, 0, 65, 1, s("stone"), 0);
        };
        Scenario never = with(cell.apply("team_never", false), sp(100, "zombie", 0.8, 64, 0.7), sp(101, "cow", 0.2, 64, 0.3))
                .desc("a team with collision rule never: its members do not push; then the player joins it, then it is removed")
                .spawn(0.5, 64, 0.5, 0, 0).run(36, 0);
        addEvent(never, 0, team("nopush", 0, "never", Ext.scoreName(100)));
        addEvent(never, 12, team("nopush", 3, null, me));
        addEvent(never, 24, team("nopush", 1, null));
        l.add(never);
        Scenario own = with(cell.apply("team_push_own_team", false), sp(100, "zombie", 0.8, 64, 0.7), sp(101, "pig", 0.2, 64, 0.3),
                sp(102, "sheep", 0.5, 64, 0.95))
                .desc("pushOwnTeam: the same team does not push; the rule changes to pushOtherTeams and always")
                .spawn(0.5, 64, 0.5, 0, 0).run(45, 0);
        addEvent(own, 0, team("red", 0, "pushOwnTeam", me, Ext.scoreName(100)));
        addEvent(own, 0, team("blue", 0, "always", Ext.scoreName(101)));
        addEvent(own, 15, team("red", 2, "pushOtherTeams"));
        addEvent(own, 25, team("red", 4, null, Ext.scoreName(100)));
        addEvent(own, 35, team("red", 2, "always"));
        l.add(own);
        Scenario others = with(cell.apply("team_push_other_teams", false), sp(100, "zombie", 0.8, 64, 0.7), sp(101, "sheep", 0.2, 64, 0.3))
                .desc("pushOtherTeams on the player's team: only members of the same team push").spawn(0.5, 64, 0.5, 0, 0).run(40, 0);
        addEvent(others, 0, team("me", 0, "pushOtherTeams", me, Ext.scoreName(100)));
        addEvent(others, 20, team("other", 0, "never", Ext.scoreName(100)));
        addEvent(others, 30, team("me", 4, null, me));
        l.add(others);
        Scenario pusher = with(cell.apply("team_pusher_rules", true), sp(100, "zombie", 0.8, 64, 0.7), sp(101, "cow", 0.2, 64, 0.3),
                sp(102, "oak_boat", 0.5, 64, 1.55))
                .desc("the player has no team; the pushers' teams cycle through the four rules (a boat among them)")
                .spawn(0.5, 64, 0.5, 0, 0).run(50, 0);
        addEvent(pusher, 0, team("mobs", 0, "pushOwnTeam", Ext.scoreName(100), Ext.scoreName(102)));
        addEvent(pusher, 10, team("mobs", 2, "pushOtherTeams"));
        addEvent(pusher, 20, team("mobs", 2, "never"));
        addEvent(pusher, 30, team("mobs", 2, "always"));
        addEvent(pusher, 40, team("mobs", 2, "never"));
        l.add(pusher);
        Scenario boat = with(flat("team_never_player_boat"), sp(100, "zombie", 0.8, 64, 0.7), sp(101, "oak_boat", 0.5, 64, 3.0))
                .desc("the player on a team with rule never is pushed by nothing; a boat still collides")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(25, FORWARD).run(10, 0);
        addEvent(boat, 0, team("solo", 0, "never", me));
        l.add(boat);
    }

    private static final String[] ENTITY_POOL = {"zombie", "villager", "cow", "pig", "sheep", "chicken", "armor_stand", "bat", "parrot",
            "oak_boat", "spruce_boat", "birch_chest_boat", "bamboo_raft", "shulker", "iron_golem", "horse", "slime", "spider", "wolf",
            "minecart", "item_frame", "skeleton", "creeper", "llama", "camel"};

    /**
     * Randomized entity cases: the {@code withExtras} case with 1-6 entities of a mixed pool (mobs, armor
     * stands, bats, parrots, boats, rafts, shulkers, minecarts, ...) within two blocks of the spawn, moved
     * by teleport packets, spawned and removed during the case. Cases get an {@code _en} suffix.
     */
    static Scenario entitiesFuzz(long seed, int index, int ticks) {
        Scenario base = Fuzz.withExtras(seed, index, ticks, false);
        Scenario sc = new Scenario(base.name + "_en");
        copy(base, sc);
        Rng x = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x656e74697479L);
        with(sc);
        int n = x.range(1, 6);
        int nextId = 300;
        List<double[]> live = new ArrayList<>();
        for (int i = 0; i < n; i++) {
            double ex = sc.x + (x.nextDouble() - 0.5) * 4, ey = sc.y + (x.chance(0.6) ? 0 : (x.nextDouble() - 0.5) * 2), ez = sc.z + (x.nextDouble() - 0.5) * 4;
            Ext.Setup st = Ext.setup(sc);
            st.entities.add(new Ext.Spawn(nextId, x.pick(ENTITY_POOL), ex, ey, ez, (float) (x.nextDouble() * 360)));
            live.add(new double[] {nextId++, ex, ey, ez});
        }
        for (int t = 0; t < sc.ticks.size(); t++) {
            for (double[] e : live) {
                if (x.chance(0.15)) {
                    double step = x.chance(0.2) ? 1.0 : 0.25;
                    e[1] += (x.nextDouble() - 0.5) * step;
                    e[2] += x.chance(0.8) ? 0 : (x.nextDouble() - 0.5) * step;
                    e[3] += (x.nextDouble() - 0.5) * step;
                    if (x.chance(0.3)) {
                        // towards the player's spawn column
                        e[1] += (sc.x - e[1]) * 0.3;
                        e[3] += (sc.z - e[3]) * 0.3;
                    }
                    addEvent(sc, t, new Ext.Move((int) e[0], e[1], e[2], e[3], (float) (x.nextDouble() * 360), x.chance(0.7)));
                }
            }
            if (x.chance(0.02) && !live.isEmpty()) {
                double[] e = live.remove(x.nextInt(live.size()));
                addEvent(sc, t, new Ext.Remove((int) e[0]));
            }
            if (x.chance(0.03) && live.size() < 8) {
                double ex = sc.x + (x.nextDouble() - 0.5) * 3, ez = sc.z + (x.nextDouble() - 0.5) * 3;
                addEvent(sc, t, new Ext.Spawn(nextId, x.pick(ENTITY_POOL), ex, sc.y, ez, (float) (x.nextDouble() * 360)));
                live.add(new double[] {nextId++, ex, sc.y, ez});
            }
        }
        sc.description += ", entities";
        return sc;
    }

    /**
     * The entities fuzz with a large player: scale base 2-16 (the attribute's maximum; the extras'
     * scale modifiers stay), 1-8 entities of the pool spread over the player's box (so many overlap
     * it far from its position and across entity sections), moved, spawned and removed as in
     * {@link #entitiesFuzz}. Cases {@code …_x_enl}.
     */
    static Scenario entitiesLargeFuzz(long seed, int index, int ticks) {
        Scenario base = Fuzz.withExtras(seed, index, ticks, false);
        Scenario sc = new Scenario(base.name + "_enl");
        copy(base, sc);
        Rng x = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x656e746c7267L);
        with(sc);
        double scale = x.chance(0.3) ? 16.0 : 2.0 + 14.0 * x.nextDouble();
        sc.attributeBases.put("minecraft:scale", scale);
        double half = 0.3 * scale + 1.0, height = 1.8 * scale;
        int n = x.range(1, 8);
        int nextId = 300;
        List<double[]> live = new ArrayList<>();
        for (int i = 0; i < n; i++) {
            double ex = sc.x + (x.nextDouble() - 0.5) * 2 * half, ey = sc.y + (x.chance(0.6) ? 0 : x.nextDouble() * height),
                    ez = sc.z + (x.nextDouble() - 0.5) * 2 * half;
            Ext.setup(sc).entities.add(new Ext.Spawn(nextId, x.pick(ENTITY_POOL), ex, ey, ez, (float) (x.nextDouble() * 360)));
            live.add(new double[] {nextId++, ex, ey, ez});
        }
        for (int t = 0; t < sc.ticks.size(); t++) {
            for (double[] e : live) {
                if (x.chance(0.15)) {
                    double step = x.chance(0.3) ? 2.0 : 0.5;
                    e[1] += (x.nextDouble() - 0.5) * step;
                    e[2] += x.chance(0.7) ? 0 : (x.nextDouble() - 0.5) * step;
                    e[3] += (x.nextDouble() - 0.5) * step;
                    addEvent(sc, t, new Ext.Move((int) e[0], e[1], e[2], e[3], (float) (x.nextDouble() * 360), x.chance(0.7)));
                }
            }
            if (x.chance(0.02) && !live.isEmpty()) {
                double[] e = live.remove(x.nextInt(live.size()));
                addEvent(sc, t, new Ext.Remove((int) e[0]));
            }
            if (x.chance(0.04) && live.size() < 10) {
                double ex = sc.x + (x.nextDouble() - 0.5) * 2 * half, ez = sc.z + (x.nextDouble() - 0.5) * 2 * half;
                addEvent(sc, t, new Ext.Spawn(nextId, x.pick(ENTITY_POOL), ex, sc.y, ez, (float) (x.nextDouble() * 360)));
                live.add(new double[] {nextId++, ex, sc.y, ez});
            }
        }
        sc.description += ", entities around a large player";
        return sc;
    }

    // ---- the nether: fast lava (the dimension's fast_lava attribute), build height 0-255 ----------

    private static Scenario nether(Scenario sc) {
        Ext.setup(sc).dimension = "the_nether";
        return sc;
    }

    static List<Scenario> nether() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        int lava = s("lava"), flowing = s("lava[level=3]"), netherrack = s("netherrack");
        Scenario base = new Scenario("nether_lava_flow").fill(-8, 30, -8, 8, 30, 8, netherrack, 0);
        l.add(nether(base.fill(-3, 31, -3, 3, 31, 3, lava, 0).fill(4, 31, -3, 6, 31, 3, flowing, 0))
                .desc("walk through still and flowing lava in the nether: the stronger flow push").spawn(0.5, 31, 0.5, 90, 0)
                .run(3, 0).run(30, FORWARD).run(20, FORWARD | JUMP));
        Scenario fall = new Scenario("nether_lava_fall").fill(-8, 30, -8, 8, 30, 8, netherrack, 0);
        l.add(nether(fall.fill(-3, 31, -3, 3, 32, 3, flowing, 0)).desc("fall into flowing lava from 6 blocks, swim up")
                .spawn(0.5, 38, 0.5, 0, 0).run(30, 0).run(20, JUMP));
        Scenario roof = new Scenario("nether_low_world").fill(-8, 0, -8, 8, 0, 8, s("bedrock"), 0);
        l.add(nether(roof.fill(-8, 4, -8, 8, 4, 8, s("bedrock"), 0)).desc("walk and jump at the bottom of the nether (build height 0-255)")
                .spawn(0.5, 1, 0.5, 0, 0).run(3, 0).run(20, FORWARD | JUMP));
        Scenario top = new Scenario("nether_top").fill(-8, 254, -8, 8, 254, 8, s("bedrock"), 0);
        l.add(nether(top).desc("jump on the highest layer (y 254-255)").spawn(0.5, 255, 0.5, 0, 0).run(3, 0).run(20, FORWARD | JUMP));
        return l;
    }

    /**
     * Randomized nether cases: the {@code withExtras} case in the nether dimension type (fast lava, build
     * height 0-255), with lava pools (still and flowing) at and around the spawn. Cases get an
     * {@code _ne} suffix.
     */
    static Scenario netherFuzz(long seed, int index, int ticks) {
        Scenario base = Fuzz.withExtras(seed, index, ticks, false);
        Scenario sc = new Scenario(base.name + "_ne");
        copy(base, sc);
        nether(sc);
        Rng x = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x6e6574686572L);
        int bx = (int) Math.floor(sc.x), by = (int) Math.floor(sc.y), bz = (int) Math.floor(sc.z);
        int pools = x.range(1, 4);
        for (int i = 0; i < pools; i++) {
            int r = x.range(1, 4);
            int cx = bx + x.range(-4, 4), cz = bz + x.range(-4, 4), y = by + x.range(-2, 0);
            int level = x.chance(0.4) ? 0 : x.range(1, 7);
            sc.fill(cx - r, y, cz - r, cx + r, y + x.range(0, 2), cz + r, s(level == 0 ? "lava" : "lava[level=" + level + "]"), 0);
        }
        sc.description += ", nether";
        return sc;
    }

    // ---- the world border: set, moved and lerping (ticked after the entities) -----------------------

    private static Scenario border(Scenario sc, Scenario.Event... setup) {
        Ext.setup(sc).border = true;
        for (Scenario.Event e : setup) {
            addEvent(sc, 0, e);
        }
        return sc;
    }

    static List<Scenario> border() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        l.add(border(flat("border_shrinking").spawn(0.5, 64, 0.5, 90, 0).run(80, FORWARD), new Ext.BorderCenter(0.5, 0.5),
                new Ext.BorderLerp(20, 2, 60)).desc("walk against a border that shrinks from 20 to 2 over 60 ticks around the player"));
        l.add(border(flat("border_growing").spawn(0.5, 64, 0.5, 0, 0).run(60, FORWARD | SPRINT), new Ext.BorderCenter(0.5, 3.5),
                new Ext.BorderLerp(3, 30, 40)).desc("sprint against a growing border"));
        Scenario set = border(flat("border_static_changes").spawn(0.5, 64, 0.5, -90, 0).run(60, FORWARD | JUMP), new Ext.BorderCenter(5, 0),
                new Ext.BorderSize(6));
        addEvent(set, 20, new Ext.BorderSize(12));
        addEvent(set, 35, new Ext.BorderCenter(-2, 0));
        addEvent(set, 45, new Ext.BorderLerp(12, 12, 10));
        l.add(set.desc("static border sizes and centres sent during the case"));
        Scenario outside = border(flat("border_outside").spawn(0.5, 64, 0.5, 90, 0).run(40, FORWARD), new Ext.BorderCenter(10, 0),
                new Ext.BorderLerp(4, 30, 30));
        l.add(outside.desc("a player outside the border while it grows over it"));
        return l;
    }

    /**
     * Randomized border cases: the {@code withExtras} case with a small border around the spawn (centre
     * within a few blocks, size 2-40), lerps (shrinking, growing, 0-120 ticks), static size and centre
     * changes during the case. Cases get an {@code _wb} suffix.
     */
    static Scenario borderFuzz(long seed, int index, int ticks) {
        Scenario base = Fuzz.withExtras(seed, index, ticks, false);
        Scenario sc = new Scenario(base.name + "_wb");
        copy(base, sc);
        Rng x = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x626f72646572L);
        Ext.setup(sc).border = true;
        double cx = sc.x + (x.nextDouble() - 0.5) * 8, cz = sc.z + (x.nextDouble() - 0.5) * 8;
        double size = 2 + x.nextDouble() * 38;
        addEvent(sc, 0, new Ext.BorderCenter(cx, cz));
        addEvent(sc, 0, x.chance(0.5) ? new Ext.BorderSize(size) : new Ext.BorderLerp(size, 2 + x.nextDouble() * 38, x.range(0, 120)));
        for (int t = 1; t < sc.ticks.size(); t++) {
            double r = x.nextDouble();
            if (r < 0.02) {
                addEvent(sc, t, new Ext.BorderLerp(2 + x.nextDouble() * 38, 2 + x.nextDouble() * 38, x.range(0, 120)));
            } else if (r < 0.03) {
                addEvent(sc, t, new Ext.BorderSize(2 + x.nextDouble() * 38));
            } else if (r < 0.04) {
                addEvent(sc, t, new Ext.BorderCenter(sc.x + (x.nextDouble() - 0.5) * 8, sc.z + (x.nextDouble() - 0.5) * 8));
            }
        }
        sc.description += ", world border";
        return sc;
    }

    /** Every field a fuzz case sets. */
    // ---- boats: the local player controls a boat (client-authoritative vehicle) ------------------------

    private static final int BOAT = 100;
    private static final String[] BOAT_TYPES = {"oak_boat", "spruce_boat", "birch_chest_boat", "bamboo_raft", "bamboo_chest_raft",
            "mangrove_boat", "pale_oak_chest_boat"};

    /** A case with a boat {@code type} at a position; the player boards it in the first tick (set-passengers packet). */
    private static Scenario boat(Scenario sc, String type, double x, double y, double z, float yaw) {
        with(sc, new Ext.Spawn(BOAT, type, x, y, z, yaw));
        addEvent(sc, 0, new Ext.Ride(BOAT, new int[] {Harness.PLAYER_ENTITY_ID}));
        return sc;
    }

    private static Scenario pond(String name) {
        return new Scenario(name).fill(-24, 58, -24, 24, 58, 24, s("stone"), 0).fill(-24, 59, -24, 24, 62, 24, s("water"), 0);
    }

    static List<Scenario> boats() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        l.add(boat(pond("boat_water_paddle").desc("paddle a boat on still water: forward, turns, back, idle drift")
                .spawn(0.5, 63, 0.5, 0, 0).run(5, 0).run(40, FORWARD).run(15, FORWARD | LEFT).run(15, RIGHT).run(10, LEFT)
                .run(15, BACK).run(10, LEFT | RIGHT).run(10, FORWARD | BACK).run(30, 0), "oak_boat", 0.5, 62.6, 0.5, 0.0F));
        l.add(boat(pond("boat_raft_turn_look").desc("a raft: turn in place while looking around (rotation clamp to 105 degrees)")
                .spawn(0.5, 63, 0.5, 0, 0).run(5, 0).run(20, LEFT, 150, 10).run(20, RIGHT, -40, -20).run(20, FORWARD, 200, 30), "bamboo_raft", 0.5, 62.6, 0.5, 30.0F));
        l.add(boat(flat("boat_land").desc("a chest boat on stone: paddling on land (land friction, halved each tick)")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(30, FORWARD).run(20, FORWARD | RIGHT).run(10, 0), "birch_chest_boat", 0.5, 64, 0.5, 0.0F));
        Scenario ice = new Scenario("boat_ice").fill(-24, 63, -24, 24, 63, 24, s("packed_ice"), 0).fill(-24, 63, 6, 24, 63, 24, s("blue_ice"), 0)
                .fill(-24, 64, 30, 24, 66, 30, s("stone"), 0);
        l.add(boat(ice.desc("a boat on packed and blue ice: speed up, turn, hit nothing").spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(60, FORWARD)
                .run(20, FORWARD | LEFT).run(20, 0), "oak_boat", 0.5, 64, 0.5, 0.0F));
        l.add(boat(pond("boat_drop_into_water").desc("a boat falls from the air into water (IN_AIR to IN_WATER snaps to the surface)")
                .spawn(0.5, 70, 0.5, 0, 0).run(60, FORWARD), "spruce_boat", 0.5, 69, 0.5, 0.0F));
        Scenario wall = pond("boat_wall").fill(-3, 59, 5, 3, 65, 5, s("stone"), 0).fill(4, 59, -3, 4, 65, 3, s("oak_planks"), 0);
        l.add(boat(wall.desc("paddle into walls head-on and at an angle").spawn(0.5, 63, 0.5, 0, 0).run(3, 0).run(40, FORWARD)
                .run(20, FORWARD | RIGHT).run(20, FORWARD), "oak_boat", 0.5, 62.6, 0.5, 0.0F));
        Scenario flow = pond("boat_flowing").fill(-24, 62, -24, 24, 62, 24, s("air"), 0).fill(-24, 61, -2, 24, 61, 2, s("water[level=1]"), 0)
                .fill(-24, 61, 3, 24, 61, 8, s("water[level=3]"), 0);
        l.add(boat(flow.desc("flowing water pushes the boat; paddle against and along it").spawn(0.5, 62, 0.5, 90, 0).run(3, 0).run(30, 0)
                .run(30, FORWARD).run(30, BACK), "oak_boat", 0.5, 61.6, 0.5, 90.0F));
        Scenario under = pond("boat_under_water").fill(-24, 63, -24, 24, 64, 24, s("water"), 0).fill(-24, 65, -24, 24, 65, 24, s("glass"), 0);
        l.add(boat(under.desc("a boat held under a water roof (UNDER_WATER, the out-of-control counter)").spawn(0.5, 62, 0.5, 0, 0).run(80, FORWARD),
                "oak_boat", 0.5, 61.5, 0.5, 0.0F));
        Scenario step = flat("boat_slab_soul_sand").fill(-3, 64, 4, 3, 64, 4, s("smooth_stone_slab"), 0).fill(-3, 64, 7, 3, 64, 9, s("soul_sand"), 0);
        l.add(boat(step.desc("a boat on land meets a slab (no step-up) and soul sand").spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(60, FORWARD),
                "oak_boat", 0.5, 64, 0.5, 0.0F));
        Scenario two = pond("boat_hits_boat").desc("paddle into another boat (entity collision)").spawn(0.5, 63, 0.5, 0, 0).run(3, 0).run(50, FORWARD);
        with(two, new Ext.Spawn(BOAT + 1, "oak_boat", 0.6, 62.6, 4.5, 90.0F));
        l.add(boat(two, "oak_boat", 0.5, 62.6, 0.5, 0.0F));
        Scenario fix = boat(pond("boat_server_correction").desc("the server corrects the boat (move-vehicle packets)")
                .spawn(0.5, 63, 0.5, 0, 0).run(5, 0).run(40, FORWARD), "oak_boat", 0.5, 62.6, 0.5, 0.0F);
        addEvent(fix, 15, new Ext.VehicleMove(0.5, 62.6, 2.0, 10.0F, 0.0F));
        addEvent(fix, 25, new Ext.VehicleMove(0.5, 62.6, 3.0, 0.0F, 0.0F));
        addEvent(fix, 26, new Ext.VehicleMove(0.5, 62.6, 3.0, 0.0F, 0.0F));
        l.add(fix);
        Scenario off = boat(pond("boat_dismount").desc("sneak while paddling, then the server takes the player off (set-passengers)")
                .spawn(0.5, 63, 0.5, 0, 0).run(5, 0).run(20, FORWARD).run(5, FORWARD | SNEAK).run(30, 0), "oak_boat", 0.5, 62.6, 0.5, 0.0F);
        addEvent(off, 27, new Ext.Ride(BOAT, new int[0]));
        l.add(off);
        return l;
    }

    /**
     * Randomized boat cases: a terrain of water pools, land, ice and walls around a boat of a random type
     * the player boards in the first tick; random paddling keys, looks, server corrections, other boats
     * and dismounts. Cases get a {@code _bo} suffix.
     */
    static Scenario boatsFuzz(long seed, int index, int ticks) {
        Harness.init();
        Rng x = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x626f617473L);
        Scenario sc = new Scenario("fuzz_s" + seed + "_" + index + "_bo");
        sc.fill(-32, 58, -32, 32, 58, 32, s("stone"), 0);
        String[] grounds = {"water", "water", "water", "stone", "grass_block", "ice", "packed_ice", "blue_ice", "soul_sand", "slime_block",
                "honey_block", "sand", "water[level=2]", "water[level=5]", "magma_block", "lily_pad"};
        int patches = x.range(3, 12);
        for (int i = 0; i < patches; i++) {
            int cx = x.range(-12, 12), cz = x.range(-12, 12), r = x.range(1, 6);
            String g = x.pick(grounds);
            int top = x.chance(0.7) ? 62 : x.range(60, 63);
            if (g.equals("lily_pad")) {
                sc.fill(cx - r, 59, cz - r, cx + r, 62, cz + r, s("water"), 0).fill(cx - r, 63, cz - r, cx + r, 63, cz + r, s("lily_pad"), 0);
            } else if (g.startsWith("water")) {
                sc.fill(cx - r, 59, cz - r, cx + r, top, cz + r, s("water"), 0);
                if (!g.equals("water")) {
                    sc.fill(cx - r, top, cz - r, cx + r, top, cz + r, s(g), 0);
                }
            } else {
                sc.fill(cx - r, 59, cz - r, cx + r, top, cz + r, s(g), 0);
            }
        }
        int walls = x.range(0, 5);
        for (int i = 0; i < walls; i++) {
            int cx = x.range(-10, 10), cz = x.range(-10, 10), len = x.range(1, 6);
            String w = x.pick(new String[] {"stone", "oak_planks", "oak_fence", "cobblestone_wall", "oak_slab", "glass_pane"});
            if (x.chance(0.5)) {
                sc.fill(cx, 63, cz, cx + len, 63 + x.range(0, 2), cz, s(w), 0);
            } else {
                sc.fill(cx, 63, cz, cx, 63 + x.range(0, 2), cz + len, s(w), 0);
            }
        }
        if (x.chance(0.2)) {
            // a water roof somewhere (boats under water)
            int cx = x.range(-8, 8), cz = x.range(-8, 8);
            sc.fill(cx - 3, 59, cz - 3, cx + 3, 64, cz + 3, s("water"), 0).fill(cx - 3, 65, cz - 3, cx + 3, 65, cz + 3, s("glass"), 0);
        }
        double bx = x.range(-3, 3) + 0.5, bz = x.range(-3, 3) + 0.5;
        double by = x.chance(0.8) ? 63.2 : 63 + x.range(1, 6);
        float yaw = (float) (x.nextDouble() * 360 - 180);
        sc.spawn(bx, by + 0.5, bz, yaw, 0);
        float look = yaw, pitch = 0;
        int[] keySets = {0, FORWARD, FORWARD, FORWARD | LEFT, FORWARD | RIGHT, LEFT, RIGHT, BACK, BACK | LEFT, LEFT | RIGHT, FORWARD | BACK,
                FORWARD | JUMP, FORWARD | SPRINT};
        int keys = 0;
        for (int t = 0; t < ticks; t++) {
            if (x.chance(0.12)) {
                keys = keySets[x.nextInt(keySets.length)];
            }
            if (x.chance(0.2)) {
                look += (float) ((x.nextDouble() - 0.5) * 90);
                pitch = (float) Math.max(-90, Math.min(90, pitch + (x.nextDouble() - 0.5) * 40));
            }
            sc.run(1, keys, look, pitch);
        }
        boat(sc, x.pick(BOAT_TYPES), bx, by, bz, yaw);
        if (x.chance(0.4)) {
            int n = x.range(1, 3);
            for (int i = 0; i < n; i++) {
                with(sc, new Ext.Spawn(BOAT + 1 + i, x.pick(BOAT_TYPES), bx + (x.nextDouble() - 0.5) * 8, 63.2, bz + (x.nextDouble() - 0.5) * 8,
                        (float) (x.nextDouble() * 360)));
            }
        }
        for (int t = 5; t < ticks; t++) {
            if (x.chance(0.02)) {
                addEvent(sc, t, new Ext.VehicleMove(bx + (x.nextDouble() - 0.5) * 6, 63 + x.nextDouble(), bz + (x.nextDouble() - 0.5) * 6,
                        (float) (x.nextDouble() * 360 - 180), 0.0F));
            }
        }
        if (x.chance(0.15)) {
            addEvent(sc, x.range(ticks / 2, ticks - 1), new Ext.Ride(BOAT, new int[0]));
        }
        sc.description = "randomized boat case: pools, land, ice, walls; paddling keys, looks, corrections";
        return sc;
    }

    /**
     * The boats fuzz with bubble columns (soul sand: up, magma: down) under the water around the
     * boat and, where the client simulates it ({@link Compat#boatBubbleEvents()}), the server's
     * bubble column entity events 71 / 72 for the boat at random ticks (cases {@code …_bob}).
     */
    static Scenario boatsBubbleFuzz(long seed, int index, int ticks) {
        Scenario base = boatsFuzz(seed, index, ticks);
        Scenario sc = new Scenario(base.name + "b");
        copy(base, sc);
        sc.versionSetup = base.versionSetup;
        Rng x = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x627562626c65L);
        int bx = (int) Math.floor(sc.x), bz = (int) Math.floor(sc.z);
        int r = x.range(1, 4);
        sc.fill(bx - r, 59, bz - r, bx + r, 62, bz + r, s("water"), 0);
        int columns = x.range(1, 4);
        for (int i = 0; i < columns; i++) {
            int cx = bx + x.range(-r, r), cz = bz + x.range(-r, r), w = x.range(0, 1);
            boolean down = x.chance(0.5);
            int top = x.chance(0.8) ? 62 : x.range(59, 61);
            sc.fill(cx, 58, cz, cx + w, 58, cz + w, s(down ? "magma_block" : "soul_sand"), 0)
                    .fill(cx, 59, cz, cx + w, top, cz + w, s("bubble_column[drag=" + down + "]"), 0);
        }
        if (Compat.boatBubbleEvents()) {
            for (int t = 2; t < ticks; t++) {
                if (x.chance(0.04)) {
                    addEvent(sc, t, new Ext.EntityEvent(BOAT, x.chance(0.5) ? 71 : 72));
                }
            }
        }
        sc.description = base.description + "; bubble columns, bubble column entity events";
        return sc;
    }

    // ---- minecarts: the player rides a vehicle the server moves --------------------------------------

    private static final String[] CART_TYPES = {"minecart", "chest_minecart", "furnace_minecart", "hopper_minecart", "tnt_minecart"};

    /** A rail line along +z at y 64 on stone, with a minecart of {@code type} on it. */
    private static Scenario cart(Scenario sc, String type, double z, float yaw) {
        sc.fill(-24, 63, -24, 24, 63, 24, s("stone"), 0).fill(0, 64, -20, 0, 64, 20, s("rail"), 0);
        with(sc, new Ext.Spawn(BOAT, type, 0.5, 64.0, z, yaw));
        return sc;
    }

    /** The player boards entity {@link #BOAT} in the first tick (set-passengers packet). */
    private static Scenario board(Scenario sc) {
        addEvent(sc, 0, new Ext.Ride(BOAT, new int[] {Harness.PLAYER_ENTITY_ID}));
        return sc;
    }

    static List<Scenario> minecarts() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        l.add(cart(new Scenario("cart_idle_keys").desc("sit in a minecart: walk keys, jump, sneak, sprint, looking around")
                .spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(10, FORWARD).run(10, FORWARD | SPRINT, 90, 20).run(5, JUMP).run(5, LEFT | BACK, -120, -40)
                .run(5, SNEAK).run(10, 0), "minecart", 0.5, 0.0F));
        board(l.get(l.size() - 1));
        Scenario ride = cart(new Scenario("cart_moved_by_server").desc("the server moves the minecart along the rails (teleport packets)")
                .spawn(0.5, 64, 0.5, 0, 0).run(60, FORWARD, 30, 10), "minecart", 0.5, 0.0F);
        board(ride);
        for (int i = 0; i < 40; i++) {
            addEvent(ride, 3 + i, new Ext.Move(BOAT, 0.5, 64.0, 0.5 + i * 0.35, 0.0F, true));
        }
        l.add(ride);
        Scenario wall = cart(new Scenario("cart_into_wall").fill(-2, 64, 6, 2, 67, 6, s("stone"), 0)
                .desc("a minecart moved against a wall: the passenger's own move collides"), "chest_minecart", 0.5, 90.0F)
                .spawn(0.5, 64, 0.5, 0, 0).run(40, FORWARD);
        board(wall);
        for (int i = 0; i < 20; i++) {
            addEvent(wall, 2 + i, new Ext.Move(BOAT, 0.5, 64.0, 0.5 + i * 0.25, 90.0F, true));
        }
        l.add(wall);
        Scenario wet = cart(new Scenario("cart_through_water").desc("a minecart moved through water: the passenger is not shielded")
                .fill(-3, 64, 4, 3, 66, 8, s("water"), 0), "furnace_minecart", 0.5, 0.0F).spawn(0.5, 64, 0.5, 0, 0).run(50, 0);
        board(wet);
        for (int i = 0; i < 30; i++) {
            addEvent(wet, 2 + i, new Ext.Move(BOAT, 0.5, 64.0, 0.5 + i * 0.3, 0.0F, true));
        }
        l.add(wet);
        Scenario off = cart(new Scenario("cart_dismount").desc("sneak, then the server takes the player off"), "minecart", 0.5, 0.0F)
                .spawn(0.5, 64, 0.5, 0, 0).run(10, 0).run(5, SNEAK).run(20, 0);
        board(off);
        addEvent(off, 13, new Ext.Ride(BOAT, new int[0]));
        l.add(off);
        return l;
    }

    /**
     * Randomized minecart cases: a rail line with obstacles (walls, water, ceilings) next to it; the
     * server moves the minecart along and off it; random keys and looks; dismounts. Cases get a
     * {@code _mc} suffix.
     */
    static Scenario minecartsFuzz(long seed, int index, int ticks) {
        Harness.init();
        Rng x = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x63617274L);
        Scenario sc = new Scenario("fuzz_s" + seed + "_" + index + "_mc");
        String type = x.pick(CART_TYPES);
        float yaw = (float) (x.nextDouble() * 360 - 180);
        cart(sc, type, 0.5, yaw);
        int obstacles = x.range(0, 6);
        for (int i = 0; i < obstacles; i++) {
            int cz = x.range(-15, 15), side = x.chance(0.5) ? 1 : -1, h = x.range(0, 3);
            String b = x.pick(new String[] {"stone", "water", "oak_planks", "glass", "cobweb", "oak_slab", "soul_sand", "ladder[facing=north]"});
            if (x.chance(0.3)) {
                sc.fill(-1, 66 + h, cz, 1, 66 + h, cz + x.range(0, 3), s(b), 0);
            } else {
                sc.fill(side, 64, cz, side * x.range(1, 3), 64 + h, cz + x.range(0, 3), s(b), 0);
            }
        }
        sc.spawn(0.5, 64.5, 0.5, yaw, 0);
        float look = yaw, pitch = 0;
        int[] keySets = {0, FORWARD, BACK, LEFT, RIGHT, JUMP, SNEAK, FORWARD | SPRINT, FORWARD | JUMP, LEFT | BACK};
        int keys = 0;
        for (int t = 0; t < ticks; t++) {
            if (x.chance(0.12)) {
                keys = keySets[x.nextInt(keySets.length)];
            }
            if (x.chance(0.2)) {
                look += (float) ((x.nextDouble() - 0.5) * 120);
                pitch = (float) Math.max(-90, Math.min(90, pitch + (x.nextDouble() - 0.5) * 50));
            }
            sc.run(1, keys, look, pitch);
        }
        board(sc);
        double cx = 0.5, cy = 64.0, cz = 0.5, v = (x.nextDouble() - 0.5) * 0.8;
        float cyaw = yaw;
        for (int t = 1; t < ticks; t++) {
            if (x.chance(0.1)) {
                v = (x.nextDouble() - 0.5) * 0.8;
            }
            if (x.chance(0.7)) {
                cz += v;
                if (x.chance(0.05)) {
                    cx += (x.nextDouble() - 0.5) * 2;
                    cy += (x.nextDouble() - 0.5) * 1.5;
                }
                if (x.chance(0.1)) {
                    cyaw = (float) (x.nextDouble() * 360 - 180);
                }
                addEvent(sc, t, new Ext.Move(BOAT, cx, cy, cz, cyaw, x.chance(0.8)));
            }
        }
        if (x.chance(0.2)) {
            addEvent(sc, x.range(ticks / 2, ticks - 1), new Ext.Ride(BOAT, new int[0]));
        }
        sc.description = "randomized minecart case: rails, obstacles; the server moves the cart; random keys and looks";
        return sc;
    }

    static void copy(Scenario src, Scenario sc) {
        sc.description = src.description;
        sc.outside = src.outside;
        sc.extraChunks.addAll(src.extraChunks);
        sc.fills.addAll(src.fills);
        sc.gameMode = src.gameMode;
        sc.x = src.x;
        sc.y = src.y;
        sc.z = src.z;
        sc.yaw = src.yaw;
        sc.pitch = src.pitch;
        sc.vx = src.vx;
        sc.vy = src.vy;
        sc.vz = src.vz;
        sc.onGround = src.onGround;
        sc.fallDistance = src.fallDistance;
        sc.sprinting = src.sprinting;
        sc.flying = src.flying;
        sc.allowFlying = src.allowFlying;
        sc.flySpeed = src.flySpeed;
        sc.walkSpeed = src.walkSpeed;
        sc.movementSpeedBase = src.movementSpeedBase;
        sc.foodLevel = src.foodLevel;
        sc.health = src.health;
        sc.effects.putAll(src.effects);
        sc.speedModifiers.addAll(src.speedModifiers);
        sc.attributeBases.putAll(src.attributeBases);
        sc.attributeModifiers.addAll(src.attributeModifiers);
        sc.depthStrider = src.depthStrider;
        sc.soulSpeed = src.soulSpeed;
        sc.autoJump = src.autoJump;
        sc.bb = src.bb;
        sc.pose = src.pose;
        sc.leatherBoots = src.leatherBoots;
        sc.delayedLoad = src.delayedLoad;
        sc.useSpeed = src.useSpeed;
        sc.useCanSprint = src.useCanSprint;
        sc.sprintWindow = src.sprintWindow;
        sc.ticks.addAll(src.ticks);
    }
}
