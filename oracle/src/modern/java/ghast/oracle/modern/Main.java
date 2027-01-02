package ghast.oracle.modern;

import ghast.oracle.Io;
import ghast.oracle.Scenario;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.function.Consumer;

/** Command line entry point of the modern (26.x) oracle. Run {@code help} for usage. */
public final class Main {
    static final String VERSION = System.getProperty("ghast.oracle.label", "26.1");

    private Main() {}

    public static void main(String[] args) throws Exception {
        if (args.length == 0) {
            usage();
            return;
        }
        Path repo = Path.of(System.getProperty("ghast.oracle.repoRoot", ".."));
        Path golden = repo.resolve("tests/golden/" + VERSION);
        Io.Args a = new Io.Args(args);
        switch (args[0]) {
            case "golden" -> writeGolden(a.path("--out", golden));
            case "scenarios" -> {
                Path out = a.path("--out", golden.resolve("scenarios.jsonl.gz"));
                String only = a.str("--only", null);
                Io.write(out, sink -> runAll(Scenarios.all().stream().filter(sc -> only == null || only.equals(sc.name)).toList(), sink));
            }
            case "fuzz" -> {
                long seed = a.lng("--seed", 1);
                int count = (int) a.lng("--count", 100);
                int ticks = (int) a.lng("--ticks", 60);
                boolean useItem = Boolean.parseBoolean(a.str("--use-item", "false"));
                boolean edges = Boolean.parseBoolean(a.str("--edges", "false")) || "edges".equals(a.str("--palette", ""));
                boolean extras = Boolean.parseBoolean(a.str("--extras", "false"));
                boolean teleports = Boolean.parseBoolean(a.str("--teleports", "false"));
                boolean restitution = Boolean.parseBoolean(a.str("--restitution", "false"));
                Path out = a.path("--out", Path.of("cache", VERSION, "fuzz", "fuzz-seed" + seed + "-n" + count + ".jsonl.gz"));
                Io.write(out, sink -> {
                    for (int i = 0; i < count; i++) {
                        run(edges ? Fuzz.edge(seed, i, ticks)
                                : restitution ? Fuzz.withRestitution(seed, i, ticks, useItem)
                                : teleports ? Fuzz.withTeleports(seed, i, ticks)
                                : extras ? Fuzz.withExtras(seed, i, ticks, useItem) : Fuzz.one(seed, i, ticks, useItem), sink);
                    }
                });
            }
            case "replay" -> {
                Path in = Path.of(a.str("--in", null));
                Path out = a.path("--out", Path.of("cache", VERSION, "replay.jsonl.gz"));
                Io.write(out, sink -> ScenarioReader.read(in, sc -> run(sc, sink)));
            }
            case "boxes" -> Io.write(a.path("--out", golden.resolve("collision_shapes.jsonl.gz")), sink -> CollisionDump.lines(sink));
            case "boxes-far" -> Io.write(a.path("--out", golden.resolve("collision_shapes_far.jsonl.gz")), sink -> CollisionDump.farLines(sink));
            case "voxels" -> Io.write(a.path("--out", golden.resolve("voxel_shapes.jsonl.gz")), Main::voxels);
            case "entity-sizes" -> Io.write(a.path("--out", golden.resolve("entity_sizes.jsonl.gz")), EntitySizeDump::lines);
            case "entity-data-names" -> Io.write(a.path("--out", golden.resolve("entity_data_names.jsonl.gz")), EntityDataNames::lines);
            case "entity-tracking" -> {
                long seed = a.lng("--seed", 1);
                int cases = (int) a.lng("--cases", EntityTrackDump.CASES);
                int ticks = (int) a.lng("--ticks", EntityTrackDump.TICKS);
                Io.write(a.path("--out", golden.resolve("entity_tracking.jsonl.gz")), sink -> EntityTrackDump.lines(seed, cases, ticks, sink));
            }
            case "entity-boxes" -> {
                long seed = a.lng("--seed", 1);
                int cases = (int) a.lng("--cases", EntityBoxDump.CASES);
                int ticks = (int) a.lng("--ticks", EntityBoxDump.TICKS);
                Io.bestCompression = true;
                Io.write(a.path("--out", golden.resolve("entity_boxes.jsonl.gz")), sink -> EntityBoxDump.lines(seed, cases, ticks, sink));
            }
            case "selection" -> Io.write(a.path("--out", golden.resolve("selection_shapes.jsonl.gz")), Main::selection);
            case "render-facts" -> {
                Io.bestCompression = true;
                Io.write(a.path("--out", golden.resolve("render_facts.jsonl.gz")), RenderDump::lines);
            }
            case "items" -> Io.write(a.path("--out", golden.resolve("items.jsonl.gz")), ItemDump::lines);
            case "item-attacks" -> Io.write(a.path("--out", golden.resolve("item_attacks.jsonl.gz")), ItemAttackDump::lines);
            case "map-data" -> Io.write(a.path("--out", golden.resolve("map_data.jsonl.gz")), MapDump::lines);
            case "hashed-stacks" -> Io.write(a.path("--out", golden.resolve("hashed_stacks.jsonl.gz")), HashDump::lines);
            case "net-crypto" -> Io.write(a.path("--out", golden.resolve("net_crypto.jsonl.gz")), NetCryptoDump::lines);
            case "chat-signing" -> Io.write(a.path("--out", golden.resolve("chat_signing.jsonl.gz")), ChatSigningDump::lines);
            case "biome-climate" -> Io.write(a.path("--out", golden.resolve("biome_climate.jsonl.gz")), BiomeClimateDump::lines);
            case "creative-clicks" -> {
                long seed = a.lng("--seed", 1);
                int count = (int) a.lng("--count", ClickDump.CREATIVE_CASES);
                Path out = a.path("--out", Path.of("cache", VERSION, "clicks", "creative-seed" + seed + "-n" + count + ".jsonl.gz"));
                Io.bestCompression = Boolean.parseBoolean(a.str("--best", "false"));
                Io.write(out, sink -> ClickDump.creativeLines(seed, count, sink));
            }
            case "clicks" -> {
                long seed = a.lng("--seed", 1);
                int count = (int) a.lng("--count", ClickDump.CASES);
                Path out = a.path("--out", Path.of("cache", VERSION, "clicks", "clicks-seed" + seed + "-n" + count + ".jsonl.gz"));
                Io.bestCompression = Boolean.parseBoolean(a.str("--best", "false"));
                Io.write(out, sink -> ClickDump.lines(seed, count, sink));
            }
            case "dig" -> {
                long seed = a.lng("--seed", 1);
                int count = (int) a.lng("--count", DigDump.CASES);
                Io.write(a.path("--out", golden.resolve("dig.jsonl.gz")), sink -> dig(seed, count, sink));
            }
            case "place" -> {
                long seed = a.lng("--seed", 1);
                int count = (int) a.lng("--count", PlaceDump.CASES);
                Io.write(a.path("--out", golden.resolve("place.jsonl.gz")), sink -> place(seed, count, sink));
            }
            case "block-use" -> Io.write(a.path("--out", golden.resolve("block_use.jsonl.gz")), BlockUseDump::lines);
            case "item-use" -> Io.write(a.path("--out", golden.resolve("item_use.jsonl.gz")), ItemUseDump::lines);
            case "rays" -> {
                long seed = a.lng("--seed", 1);
                int worlds = (int) a.lng("--worlds", SelectionDump.RAY_WORLDS);
                int rays = (int) a.lng("--rays", SelectionDump.RAY_RAYS);
                Io.write(a.path("--out", golden.resolve("raytrace.jsonl.gz")), sink -> SelectionDump.rays(seed, worlds, rays, sink));
            }
            case "held-dig" -> Io.write(a.path("--out", golden.resolve("held_dig.jsonl.gz")), HeldDig::lines);
            case "cooldowns" -> Io.write(a.path("--out", golden.resolve("cooldowns.jsonl.gz")), Cooldowns::lines);
            case "attacks" -> Io.write(a.path("--out", golden.resolve("attacks.jsonl.gz")), Attacks::lines);
            case "fishing-pull" -> Io.write(a.path("--out", golden.resolve("fishing_pull.jsonl.gz")), FishingPull::lines);
            case "sleep" -> Io.write(a.path("--out", golden.resolve("sleep.jsonl.gz")), Sleep::golden);
            case "hud" -> Io.write(a.path("--out", golden.resolve("hud.jsonl.gz")), HudDump::golden);
            case "joins" -> Io.write(a.path("--out", golden.resolve("joins.jsonl.gz")), sink -> runAll(Scenarios26.joins(), sink));
            case "teleports" -> Io.write(a.path("--out", golden.resolve("teleports.jsonl.gz")), sink -> {
                runAll(Scenarios26.teleports(), sink);
                for (int i = 0; i < GOLDEN_FUZZ_COUNT; i++) {
                    run(Fuzz.withTeleports(GOLDEN_FUZZ_SEED, i, GOLDEN_FUZZ_TICKS), sink);
                }
            });
            case "projectiles", "projectiles-fuzz", "projectile-launch", "fishing", "fishing-fuzz" -> Projectiles.command(args[0], a, golden);
            case "nonliving-tracking" -> Io.write(a.path("--out", golden.resolve("nonliving_tracking.jsonl.gz")),
                    sink -> NonLivingTrackDump.lines(a.lng("--seed", 1), (int) a.lng("--cases", NonLivingTrackDump.CASES),
                            (int) a.lng("--ticks", NonLivingTrackDump.TICKS), sink));
            case "pistons" -> Io.write(a.path("--out", golden.resolve("pistons.jsonl.gz")), sink -> runAll(Pistons.golden(), sink));
            case "shulker-boxes" -> Io.write(a.path("--out", golden.resolve("shulker_boxes.jsonl.gz")), sink -> runAll(ShulkerBoxes.golden(), sink));
            case "shulker-mobs" -> Io.write(a.path("--out", golden.resolve("shulker_mobs.jsonl.gz")), sink -> runAll(ShulkerBoxes.mobs(), sink));
            case "piston-facts" -> Io.write(a.path("--out", golden.resolve("piston_facts.jsonl.gz")), Pistons::facts);
            case "piston-entities" -> Io.write(a.path("--out", golden.resolve("piston_entities.jsonl.gz")), Pistons::entityFacts);
            case "piston-shapes" -> Io.write(a.path("--out", golden.resolve("piston_shapes.jsonl.gz")), Pistons::shapes);
            case "moving-shapes" -> Io.write(a.path("--out", golden.resolve("moving_shapes.jsonl.gz")), Pistons::movingShapes);
            case "pistons-fuzz" -> {
                long seed = a.lng("--seed", 1);
                int count = (int) a.lng("--count", 100);
                int ticks = (int) a.lng("--ticks", 100);
                Path out = a.path("--out", Path.of("cache", VERSION, "fuzz-pistons", "pistons_s" + seed + ".jsonl.gz"));
                Io.write(out, sink -> {
                    for (int i = 0; i < count; i++) {
                        run(Pistons.fuzz(seed, i, ticks), sink);
                    }
                });
            }
            case "list" -> {
                for (Scenario sc : Scenarios.all()) {
                    System.out.println(sc.name + "\t" + sc.ticks.size() + "\t" + sc.description);
                }
            }
            case "selftest" -> selftest();
            case "selftest-rerun" -> selftestRerun(a.path("--golden", golden));
            case "compare" -> System.exit(Io.compare(Path.of(args[1]), Path.of(args[2])) ? 0 : 1);
            default -> {
                if (!ExtCases.command(args[0], a, golden) && !Mounts.command(args[0], a, golden)
                        && !MountsSteer.command(args[0], a, golden) && !MountsCamel.command(args[0], a, golden) && !MountsFly.command(args[0], a, golden)
                        && !MountsSeat.command(args[0], a, golden) && !EntityClicks.command(args[0], a, golden)
                        && !MountsWander.command(args[0], a, golden)) {
                    usage();
                }
            }
        }
    }

    private static void usage() {
        System.out.println("""
                ghast oracle (Minecraft %s)
                  golden   [--out DIR]                 write the committed golden set
                  scenarios [--out FILE] [--only NAME] run the hand-written scenarios
                  fuzz [--seed N] [--count N] [--ticks N] [--use-item true] [--palette edges] [--extras true] [--teleports true] [--out FILE(.gz)]
                  replay --in FILE [--out FILE]        rerun scenarios read from golden-format JSON lines
                  boxes [--out FILE]                   collision shapes of every block state
                  boxes-far [--out FILE]               the same at far positions, absolute
                  voxels [--out FILE]                  voxel grids of every collision shape + per-state facts
                  entity-sizes [--out FILE]            dimensions / eye heights of every entity type, poses, variants
                  entity-data-names [--out FILE]       what each synched data index of every entity type is
                  entity-tracking [--seed N] [--cases N] [--ticks N] [--out FILE]  entity packets through the real client
                  entity-boxes [--seed N] [--cases N] [--ticks N] [--out FILE]  the same for the types with their own box
                  selection [--out FILE]               outline / interaction shapes of every block state
                  render-facts [--out FILE]            light, ambient occlusion and face culling facts of every block state
                  items [--out FILE]                   item facts (stack, damage, food, block, tool) + dig facts per block
                  dig [--seed N] [--count N] [--out FILE]  block breaking through the real client
                  place [--seed N] [--count N] [--out FILE]  right clicks on blocks (placement prediction, acks)
                  block-use [--out FILE]               what each block answers to a right click of its own
                  joins [--out FILE]                   joins through the level-load gate (delayed load)
                  hashed-stacks [--out FILE]           item stack wire bytes + the client's HashedStack
                  map-data [--out FILE]                map colours, decoration types and map packets through the real codec and map data
                  net-crypto [--out FILE]              login encryption: session hash, AES/CFB8, hello / key packets
                  chat-signing [--out FILE]            signed chat: session update, chat / command signatures, acks
                  biome-climate [--out FILE]           biome climate settings, precipitation and temperature at positions
                  clicks [--seed N] [--count N] [--out FILE]  window clicks through the real client (every menu type)
                  creative-clicks [--seed N] [--count N] [--out FILE]  the creative inventory screen (set_creative_mode_slot)
                  rays [--seed N] [--worlds N] [--rays N] [--out FILE]  crosshair picks in random worlds
                  elytra [--out FILE]                  movement mechanics beyond the plain player (cases + golden fuzz)
                  ext-fuzz --mechanic M [--seed N] [--count N] [--ticks N] [--out FILE]  randomized cases of one mechanic
                  pistons [--out FILE]                 pistons around the player (hand cases + golden fuzz)
                  shulker-boxes | shulker-mobs [--out FILE]  shulker box lids / opening shulker mobs around the player
                  projectiles [--only NAME] [--out FILE]  projectiles, items, orbs, TNT, falling blocks (hand cases + golden fuzz)
                  projectiles-fuzz [--seed N] [--count N] [--ticks N] [--out FILE]  randomized projectile / item cases
                  nonliving-tracking [--seed N] [--cases N] [--ticks N] [--out FILE]  non-living entities' client physics under entity packets
                  projectile-launch [--seed N] [--count N] [--out FILE]  shootFromRotation and item drop velocities
                  fishing [--out FILE]                 client bobbers: the bite's jerk, the hooked entity (hand cases + golden fuzz)
                  fishing-fuzz [--seed N] [--count N] [--ticks N] [--out FILE]  randomized client bobber cases
                  mounts [--out FILE]                  living mounts the player rides (hand cases + golden fuzz)
                  mounts-fuzz [--seed N] [--count N] [--ticks N] [--out FILE]  randomized horse cases
                  pistons-fuzz [--seed N] [--count N] [--ticks N] [--out FILE]  randomized driven piston cases
                  piston-facts | piston-entities | piston-shapes | moving-shapes [--out FILE]  what the client's pistons read of blocks / entities; moving shapes
                  entity-clicks [--per-type N] [--table FILE] [--out FILE]  right clicks on entities: the client's answer table + packet cases
                  entity-clicks-probe                  synched data outside the click table's dims that changes an answer
                  list | selftest | compare DIR_A DIR_B
                  selftest-rerun --golden DIR          selftest's reverse-order reruns and replays of a golden set DIR
                """.formatted(VERSION));
    }

    static final long GOLDEN_FUZZ_SEED = 1;
    static final int GOLDEN_FUZZ_COUNT = 100;
    static final int GOLDEN_FUZZ_TICKS = 60;

    static void writeGolden(Path dir) throws IOException {
        Pistons.resetProbe();
        Io.bestCompression = true;
        Io.write(dir.resolve("scenarios.jsonl.gz"), sink -> runAll(Scenarios.all(), sink));
        Io.write(dir.resolve("fuzz_seed" + GOLDEN_FUZZ_SEED + ".jsonl.gz"),
                sink -> runAll(Fuzz.cases(GOLDEN_FUZZ_SEED, GOLDEN_FUZZ_COUNT, GOLDEN_FUZZ_TICKS), sink));
        Io.write(dir.resolve("fuzz_edges_seed" + GOLDEN_FUZZ_SEED + ".jsonl.gz"), sink -> {
            for (int i = 0; i < GOLDEN_FUZZ_COUNT; i++) {
                run(Fuzz.edge(GOLDEN_FUZZ_SEED, i, GOLDEN_FUZZ_TICKS), sink);
            }
        });
        Io.write(dir.resolve("fuzz_extras_seed" + GOLDEN_FUZZ_SEED + ".jsonl.gz"), sink -> {
            for (int i = 0; i < GOLDEN_FUZZ_COUNT; i++) {
                run(Fuzz.withExtras(GOLDEN_FUZZ_SEED, i, GOLDEN_FUZZ_TICKS, i % 2 == 0), sink);
            }
        });
        if (Reg.hasRestitution()) {
            Io.write(dir.resolve("fuzz_restitution_seed" + GOLDEN_FUZZ_SEED + ".jsonl.gz"), sink -> {
                for (int i = 0; i < GOLDEN_FUZZ_COUNT; i++) {
                    run(Fuzz.withRestitution(GOLDEN_FUZZ_SEED, i, GOLDEN_FUZZ_TICKS, i % 2 == 0), sink);
                }
            });
        }
        Io.write(dir.resolve("teleports.jsonl.gz"), sink -> {
            runAll(Scenarios26.teleports(), sink);
            for (int i = 0; i < GOLDEN_FUZZ_COUNT; i++) {
                run(Fuzz.withTeleports(GOLDEN_FUZZ_SEED, i, GOLDEN_FUZZ_TICKS), sink);
            }
        });
        Io.write(dir.resolve("joins.jsonl.gz"), sink -> runAll(Scenarios26.joins(), sink));
        ExtCases.writeGolden(dir);
        Io.write(dir.resolve("pistons.jsonl.gz"), sink -> runAll(Pistons.golden(), sink));
        Io.write(dir.resolve("shulker_boxes.jsonl.gz"), sink -> runAll(ShulkerBoxes.golden(), sink));
        Io.write(dir.resolve("shulker_mobs.jsonl.gz"), sink -> runAll(ShulkerBoxes.mobs(), sink));
        Mounts.writeGolden(dir);
        MountsSteer.writeGolden(dir);
        MountsCamel.writeGolden(dir);
        MountsFly.writeGolden(dir);
        MountsSeat.writeGolden(dir);
        MountsWander.writeGolden(dir);
        Io.write(dir.resolve("piston_facts.jsonl.gz"), Pistons::facts);
        Io.write(dir.resolve("piston_entities.jsonl.gz"), Pistons::entityFacts);
        Io.write(dir.resolve("piston_shapes.jsonl.gz"), Pistons::shapes);
        Io.write(dir.resolve("moving_shapes.jsonl.gz"), Pistons::movingShapes);
        Io.write(dir.resolve("collision_shapes.jsonl.gz"), CollisionDump::lines);
        Io.write(dir.resolve("collision_shapes_far.jsonl.gz"), CollisionDump::farLines);
        Io.write(dir.resolve("voxel_shapes.jsonl.gz"), Main::voxels);
        Io.write(dir.resolve("entity_sizes.jsonl.gz"), EntitySizeDump::lines);
        Io.write(dir.resolve("entity_data_names.jsonl.gz"), EntityDataNames::lines);
        Io.write(dir.resolve("entity_tracking.jsonl.gz"), sink -> EntityTrackDump.lines(1, EntityTrackDump.CASES, EntityTrackDump.TICKS, sink));
        Io.write(dir.resolve("selection_shapes.jsonl.gz"), Main::selection);
        Io.write(dir.resolve("items.jsonl.gz"), ItemDump::lines);
        Io.write(dir.resolve("item_attacks.jsonl.gz"), ItemAttackDump::lines);
        Io.write(dir.resolve("map_data.jsonl.gz"), MapDump::lines);
        Io.write(dir.resolve("hashed_stacks.jsonl.gz"), HashDump::lines);
        // The login and chat dumps live per version range (26.4 replaced the key exchange and the command tree).
        if (Compat.ported("net-crypto")) {
            Io.write(dir.resolve("net_crypto.jsonl.gz"), NetCryptoDump::lines);
        }
        if (Compat.ported("chat-signing")) {
            Io.write(dir.resolve("chat_signing.jsonl.gz"), ChatSigningDump::lines);
        }
        Io.write(dir.resolve("biome_climate.jsonl.gz"), BiomeClimateDump::lines);
        // Tools a version's shim has not ported yet are left out of its set (Compat.ported).
        if (Compat.ported("clicks")) {
            Io.write(dir.resolve("clicks_seed1.jsonl.gz"), sink -> ClickDump.lines(1, ClickDump.CASES, sink));
        }
        if (Compat.ported("creative-clicks")) {
            Io.write(dir.resolve("clicks_creative_seed1.jsonl.gz"), sink -> ClickDump.creativeLines(1, ClickDump.CREATIVE_CASES, sink));
        }
        Io.write(dir.resolve("dig.jsonl.gz"), sink -> dig(1, DigDump.CASES, sink));
        Io.write(dir.resolve("place.jsonl.gz"), sink -> place(1, PlaceDump.CASES, sink));
        Io.write(dir.resolve("raytrace.jsonl.gz"), sink -> SelectionDump.rays(1, SelectionDump.RAY_WORLDS, SelectionDump.RAY_RAYS, sink));
        try {
            EntityClicks.writeGolden(dir, new Io.Args(new String[0]));
        } catch (Exception e) {
            throw new IOException(e);
        }
        // Last: it leaves the client's attack state and renderer stubs as its cases set them.
        Io.write(dir.resolve("held_dig.jsonl.gz"), HeldDig::lines);
        Io.write(dir.resolve("cooldowns.jsonl.gz"), Cooldowns::lines);
        Io.write(dir.resolve("attacks.jsonl.gz"), Attacks::lines);
        // After the last player dump: entities other than the player, each in its own run.
        Projectiles.writeGolden(dir);
        Io.write(dir.resolve("nonliving_tracking.jsonl.gz"),
                sink -> NonLivingTrackDump.lines(1, NonLivingTrackDump.CASES, NonLivingTrackDump.TICKS, sink));
        Io.write(dir.resolve("sleep.jsonl.gz"), Sleep::golden);
        Io.write(dir.resolve("hud.jsonl.gz"), HudDump::golden);
        Io.write(dir.resolve("entity_boxes.jsonl.gz"), sink -> EntityBoxDump.lines(1, EntityBoxDump.CASES, EntityBoxDump.TICKS, sink));
        // Last: the held-dig world again, with a remote player and its hook.
        Io.write(dir.resolve("fishing_pull.jsonl.gz"), FishingPull::lines);
        // (a run of its own behind everything else: it leaves nothing to another dump)
        Io.write(dir.resolve("block_use.jsonl.gz"), BlockUseDump::lines);
        Io.write(dir.resolve("item_use.jsonl.gz"), ItemUseDump::lines);
        Io.bestCompression = false;
    }

    static void voxels(Consumer<String> sink) {
        try {
            VoxelDump.lines(sink);
        } catch (Exception e) {
            throw new IllegalStateException(e);
        }
    }

    static void dig(long seed, int count, Consumer<String> sink) {
        try {
            DigDump.cases(seed, count, sink);
        } catch (Exception e) {
            throw new IllegalStateException(e);
        }
    }

    static void place(long seed, int count, Consumer<String> sink) {
        try {
            PlaceDump.cases(seed, count, sink);
        } catch (Exception e) {
            throw new IllegalStateException(e);
        }
    }

    static void selection(Consumer<String> sink) {
        try {
            SelectionDump.selection(sink);
        } catch (Exception e) {
            throw new IllegalStateException(e);
        }
    }

    static void runAll(List<Scenario> scenarios, Consumer<String> sink) {
        for (Scenario sc : scenarios) {
            run(sc, sink);
        }
    }

    static void run(Scenario sc, Consumer<String> sink) {
        Harness.Run run = new Harness.Run(sc);
        sink.accept(Recorder.header(sc, run, VERSION));
        sink.accept(Recorder.tick(run, null));
        for (int i = 0; i < sc.ticks.size(); i++) {
            Scenario.Tick t = Pistons.drive(run, i, sc.ticks.get(i));
            run.step(t);
            sink.accept(Recorder.tick(run, t));
        }
        Harness.releaseKeys();
    }

    static List<String> run(Scenario sc) {
        List<String> lines = new ArrayList<>(sc.ticks.size() + 2);
        run(sc, lines::add);
        return lines;
    }

    static void selftest() throws Exception {
        Path base = Files.createTempDirectory("ghast-oracle-selftest");
        Path a = base.resolve("a"), b = base.resolve("b");
        writeGolden(a);
        writeGolden(b);
        boolean ok = Io.compare(a, b);
        ok &= rerun(a, base);
        Io.deleteTree(base);
        if (!ok) {
            System.out.println("[oracle] selftest FAILED: output is not deterministic");
            System.exit(1);
        }
        System.out.println("[oracle] selftest passed");
    }

    /**
     * The second half of {@code selftest} on its own ({@code selftest-rerun --golden DIR}, DIR written by
     * {@code golden --out DIR}): the reverse-order reruns and the replays, for versions whose full selftest
     * runs too long for one command (the first half is then two separate {@code golden} runs compared).
     */
    static void selftestRerun(Path golden) throws Exception {
        Path base = Files.createTempDirectory("ghast-oracle-selftest");
        boolean ok = rerun(golden, base);
        Io.deleteTree(base);
        if (!ok) {
            System.out.println("[oracle] selftest-rerun FAILED: output is not deterministic");
            System.exit(1);
        }
        System.out.println("[oracle] selftest-rerun passed");
    }

    /** Reverse-order reruns of the golden cases and replays of golden set {@code a} (replays written under {@code base}). */
    private static boolean rerun(Path a, Path base) throws Exception {
        boolean ok = true;
        List<Scenario> all = new ArrayList<>(Scenarios.all());
        all.addAll(Fuzz.cases(GOLDEN_FUZZ_SEED, GOLDEN_FUZZ_COUNT, GOLDEN_FUZZ_TICKS));
        for (int i = 0; i < GOLDEN_FUZZ_COUNT; i++) {
            all.add(Fuzz.edge(GOLDEN_FUZZ_SEED, i, GOLDEN_FUZZ_TICKS));
            all.add(Fuzz.withExtras(GOLDEN_FUZZ_SEED, i, GOLDEN_FUZZ_TICKS, i % 2 == 0));
            all.add(Fuzz.withTeleports(GOLDEN_FUZZ_SEED, i, GOLDEN_FUZZ_TICKS));
        }
        all.addAll(Scenarios26.teleports());
        all.addAll(Scenarios26.joins());
        for (String m : ExtCases.MECHANICS) {
            all.addAll(ExtCases.golden(m));
        }
        all.addAll(Pistons.golden());
        all.addAll(Mounts.golden());
        all.addAll(MountsSteer.golden());
        all.addAll(MountsCamel.golden());
        all.addAll(MountsFly.golden());
        all.addAll(MountsSeat.golden());
        all.addAll(MountsWander.cases());
        all.addAll(MountsWander.yawCases());
        List<List<String>> forward = new ArrayList<>();
        for (Scenario sc : all) {
            forward.add(run(sc));
        }
        int mismatches = 0;
        for (int i = all.size() - 1; i >= 0; i--) {
            if (!run(all.get(i)).equals(forward.get(i))) {
                System.out.println("DIFF reverse-order run of " + all.get(i).name);
                mismatches++;
            }
        }
        System.out.println((mismatches == 0 ? "same " : "DIFF ") + "reverse-order rerun of " + all.size() + " scenarios");
        ok &= mismatches == 0;
        if (Compat.ported("clicks")) {
            int clickMismatches = ClickDump.reverseMismatches(1, 500);
            System.out.println((clickMismatches == 0 ? "same " : "DIFF ") + "reverse-order rerun of 500 click cases");
            ok &= clickMismatches == 0;
        }
        if (Compat.ported("creative-clicks")) {
            int creativeMismatches = ClickDump.creativeReverseMismatches(1, 300);
            System.out.println((creativeMismatches == 0 ? "same " : "DIFF ") + "reverse-order rerun of 300 creative click cases");
            ok &= creativeMismatches == 0;
        }
        List<String> replayFiles = new ArrayList<>(List.of("scenarios.jsonl.gz", "fuzz_seed" + GOLDEN_FUZZ_SEED + ".jsonl.gz",
                "fuzz_edges_seed" + GOLDEN_FUZZ_SEED + ".jsonl.gz", "fuzz_extras_seed" + GOLDEN_FUZZ_SEED + ".jsonl.gz",
                "teleports.jsonl.gz", "joins.jsonl.gz"));
        for (String m : ExtCases.MECHANICS) {
            replayFiles.add(m + ".jsonl.gz");
        }
        replayFiles.add("pistons.jsonl.gz");
        replayFiles.add("shulker_boxes.jsonl.gz");
        replayFiles.add("shulker_mobs.jsonl.gz");
        replayFiles.add("mounts.jsonl.gz");
        for (String f : replayFiles) {
            Path replayed = base.resolve("replayed-" + f);
            Io.write(replayed, sink -> ScenarioReader.read(a.resolve(f), sc -> run(sc, sink)));
            boolean same = Io.sha256(replayed).equals(Io.sha256(a.resolve(f)));
            System.out.println((same ? "same " : "DIFF ") + "replay of " + f);
            ok &= same;
        }
        return ok;
    }
}
