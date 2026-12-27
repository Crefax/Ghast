package ghast.oracle.v1_16_5;

import ghast.oracle.Io;
import ghast.oracle.Scenario;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.function.Consumer;

/** Command line entry point of the 1.16.5 oracle. Run {@code help} for usage. */
public final class Main {
    static final String VERSION = "1.16.5";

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
                boolean entities = Boolean.parseBoolean(a.str("--entities", "false"));
                boolean nether = Boolean.parseBoolean(a.str("--nether", "false"));
                boolean riptide = Boolean.parseBoolean(a.str("--riptide", "false"));
                boolean elytra = Boolean.parseBoolean(a.str("--elytra", "false"));
                boolean boats = Boolean.parseBoolean(a.str("--boats", "false"));
                boolean boatSeats = Boolean.parseBoolean(a.str("--boat-seats", "false"));
                boolean minecarts = Boolean.parseBoolean(a.str("--minecarts", "false"));
                boolean mounts = Boolean.parseBoolean(a.str("--mounts", "false"));
                boolean mountBoards = Boolean.parseBoolean(a.str("--mount-boards", "false"));
                boolean pistons = Boolean.parseBoolean(a.str("--pistons", "false"));
                boolean attacks = Boolean.parseBoolean(a.str("--attacks", "false"));
                boolean uses = Boolean.parseBoolean(a.str("--uses", "false"));
                Path out = a.path("--out", Path.of("cache", VERSION, "fuzz", "fuzz-seed" + seed + "-n" + count + ".jsonl.gz"));
                Io.write(out, sink -> {
                    for (int i = 0; i < count; i++) {
                        run(attacks ? Combat.attackFuzz(seed, i, ticks) : uses ? Combat.useFuzz(seed, i, ticks)
                                : pistons ? Pistons.fuzz(seed, i, ticks) : mountBoards ? Mounts.boardFuzz(seed, i, ticks) : mounts ? Mounts.fuzz(seed, i, ticks) : minecarts ? Ext.minecartsFuzz(seed, i, ticks) : boats ? Ext.boatsFuzz(seed, i, ticks) : boatSeats ? Ext.boatSeatsFuzz(seed, i, ticks) : elytra ? Ext.elytraFuzz(seed, i, ticks) : riptide ? Ext.riptideFuzz(seed, i, ticks) : nether ? Ext.netherFuzz(seed, i, ticks) : entities ? EntCases.fuzz(seed, i, ticks) : edges ? Fuzz.edge(seed, i, ticks)
                                : extras ? Fuzz.withExtras(seed, i, ticks, useItem) : Fuzz.one(seed, i, ticks, useItem), sink);
                    }
                });
            }
            case "replay" -> {
                Path in = Path.of(a.str("--in", null));
                Path out = a.path("--out", Path.of("cache", VERSION, "replay.jsonl.gz"));
                Io.write(out, sink -> ScenarioReader.read(in, sc -> run(sc, sink)));
            }
            case "entities" -> Io.write(a.path("--out", golden.resolve("entities.jsonl.gz")), sink -> runAll(EntCases.golden(), sink));
            case "nether" -> Io.write(a.path("--out", golden.resolve("nether.jsonl.gz")), sink -> runAll(Ext.netherGolden(), sink));
            case "riptide" -> Io.write(a.path("--out", golden.resolve("riptide.jsonl.gz")), sink -> runAll(Ext.riptideGolden(), sink));
            case "attacks" -> Io.write(a.path("--out", golden.resolve("attacks.jsonl.gz")), sink -> runAll(Combat.attackGolden(), sink));
            case "item-use" -> Io.write(a.path("--out", golden.resolve("item_use.jsonl.gz")), sink -> runAll(Combat.useGolden(), sink));
            case "cooldowns" -> Io.write(a.path("--out", golden.resolve("cooldowns.jsonl.gz")), sink -> runAll(Combat.cooldownGolden(), sink));
            case "fishing-pull" -> Io.write(a.path("--out", golden.resolve("fishing_pull.jsonl.gz")), sink -> runAll(Combat.pullGolden(), sink));
            case "elytra" -> Io.write(a.path("--out", golden.resolve("elytra.jsonl.gz")), sink -> runAll(Ext.elytraGolden(), sink));
            case "boats" -> Io.write(a.path("--out", golden.resolve("boats.jsonl.gz")), sink -> runAll(Ext.boatsGolden(), sink));
            case "boat-seats" -> Io.write(a.path("--out", golden.resolve("boats_seat.jsonl.gz")), sink -> runAll(Ext.boatSeatsGolden(), sink));
            case "dismounts" -> Io.write(a.path("--out", golden.resolve("dismounts.jsonl.gz")), sink -> runAll(Ext.dismounts(), sink));
            case "sleep" -> Io.write(a.path("--out", golden.resolve("sleep.jsonl.gz")), Sleep::golden);
            case "hud" -> Io.write(a.path("--out", golden.resolve("hud.jsonl.gz")), HudDump::golden);
            case "nonliving-tracking" -> Io.write(a.path("--out", golden.resolve("nonliving_tracking.jsonl.gz")),
                    sink -> NonLivingTrackDump.lines(a.lng("--seed", 1), (int) a.lng("--cases", NonLivingTrackDump.CASES),
                            (int) a.lng("--ticks", NonLivingTrackDump.TICKS), sink));
            case "entity-boxes" -> Io.write(a.path("--out", golden.resolve("entity_boxes.jsonl.gz")),
                    sink -> EntityBoxDump.lines(a.lng("--seed", 1), (int) a.lng("--cases", EntityBoxDump.CASES),
                            (int) a.lng("--ticks", EntityBoxDump.TICKS), sink));
            case "minecarts" -> Io.write(a.path("--out", golden.resolve("minecarts.jsonl.gz")), sink -> runAll(Ext.minecartsGolden(), sink));
            case "mounts" -> Io.write(a.path("--out", golden.resolve("mounts.jsonl.gz")), sink -> runAll(Mounts.golden(), sink));
            case "mount-boards" -> Io.write(a.path("--out", golden.resolve("mounts_board.jsonl.gz")), sink -> runAll(Mounts.boardGolden(), sink));
            case "mount-dismounts" -> Io.write(a.path("--out", golden.resolve("mounts_dismounts.jsonl.gz")), sink -> runAll(Mounts.dismounts(), sink));
            case "pistons" -> Io.write(a.path("--out", golden.resolve("pistons.jsonl.gz")), sink -> runAll(Pistons.golden(), sink));
            case "shulker-boxes" -> Io.write(a.path("--out", golden.resolve("shulker_boxes.jsonl.gz")), sink -> runAll(ShulkerBoxes.golden(), sink));
            case "shulker-mobs" -> Io.write(a.path("--out", golden.resolve("shulker_mobs.jsonl.gz")), sink -> runAll(ShulkerBoxes.mobs(), sink));
            case "piston-facts" -> Io.write(a.path("--out", golden.resolve("piston_facts.jsonl.gz")), Pistons::facts);
            case "piston-shapes" -> Io.write(a.path("--out", golden.resolve("piston_shapes.jsonl.gz")), Pistons::shapes);
            case "moving-shapes" -> Io.write(a.path("--out", golden.resolve("moving_shapes.jsonl.gz")), Pistons::movingShapes);
            case "boxes" -> Io.write(a.path("--out", golden.resolve("collision_shapes.jsonl.gz")), sink -> CollisionDump.lines(sink));
            case "boxes-far" -> Io.write(a.path("--out", golden.resolve("collision_shapes_far.jsonl.gz")), sink -> CollisionDump.farLines(sink));
            case "voxels" -> Io.write(a.path("--out", golden.resolve("voxel_shapes.jsonl.gz")), Main::voxels);
            case "clicks" -> {
                // window click vectors (ClickDump): --seed, --count cases (1..10 clicks each)
                long seed = a.lng("--seed", 1);
                int count = (int) a.lng("--count", 1000);
                boolean craft = Boolean.parseBoolean(a.str("--craft", "false"));
                String menu = a.str("--menu", "");
                if (!menu.isEmpty()) {
                    // special menus (MenuClickDump): --menu brewing|...|all
                    Path mout = a.path("--out", Path.of("cache", VERSION, "clicks", "menu-" + menu + "-seed" + seed + "-n" + count + ".jsonl.gz"));
                    Io.write(mout, sink -> {
                        if (menu.equals("all")) {
                            MenuClickDump.all(seed, count, sink);
                        } else {
                            MenuClickDump.cases(seed, menu, count, sink);
                        }
                    });
                    break;
                }
                Path out = a.path("--out", Path.of("cache", VERSION, "clicks",
                        (craft ? "craft" : "clicks") + "-seed" + seed + "-n" + count + ".jsonl.gz"));
                Io.write(out, sink -> ClickDump.cases(seed, count, craft, sink));
            }
            case "interp" -> Io.write(a.path("--out", golden.resolve("interp.jsonl.gz")), sink -> InterpDump.lines(1, sink));
            case "entity-sizes" -> Io.write(a.path("--out", golden.resolve("entity_sizes.jsonl.gz")), EntitySizeDump::lines);
            case "item-attacks" -> Io.write(a.path("--out", golden.resolve("item_attacks.jsonl.gz")), ItemAttackDump::lines);
            case "map-data" -> Io.write(a.path("--out", golden.resolve("map_data.jsonl.gz")), MapDump::lines);
            case "place" -> {
                long seed = a.lng("--seed", 1);
                int count = (int) a.lng("--count", PlaceDump.CASES);
                Io.write(a.path("--out", golden.resolve("place.jsonl.gz")), sink -> PlaceDump.cases(seed, count, sink));
            }
            case "air-use" -> {
                long seed = a.lng("--seed", 1);
                int count = (int) a.lng("--count", AirUseDump.CASES);
                Io.write(a.path("--out", golden.resolve("air_use.jsonl.gz")), sink -> AirUseDump.cases(seed, count, sink));
            }
            case "creative-clicks" -> {
                long seed = a.lng("--seed", 1);
                int count = (int) a.lng("--count", CreativeDump.CASES);
                Io.write(a.path("--out", golden.resolve("clicks_creative_seed" + seed + ".jsonl.gz")), sink -> CreativeDump.cases(seed, count, sink));
            }
            case "selection" -> Io.write(a.path("--out", golden.resolve("selection_shapes.jsonl.gz")), Main::selection);
            case "render-facts" -> {
                Io.bestCompression = true;
                Io.write(a.path("--out", golden.resolve("render_facts.jsonl.gz")), RenderDump::lines);
            }
            case "dig-facts" -> Io.write(a.path("--out", golden.resolve("dig_facts.jsonl.gz")), DigDump::facts);
            case "dig" -> {
                long seed = a.lng("--seed", 1);
                int count = (int) a.lng("--count", DigDump.CASES);
                Io.write(a.path("--out", golden.resolve("dig.jsonl.gz")), sink -> dig(seed, count, sink));
            }
            case "rays" -> {
                long seed = a.lng("--seed", 1);
                int worlds = (int) a.lng("--worlds", SelectionDump.RAY_WORLDS);
                int rays = (int) a.lng("--rays", SelectionDump.RAY_RAYS);
                Io.write(a.path("--out", golden.resolve("raytrace.jsonl.gz")), sink -> SelectionDump.rays(seed, worlds, rays, sink));
            }
            case "list" -> {
                for (Scenario sc : Scenarios.all()) {
                    System.out.println(sc.name + "\t" + sc.ticks.size() + "\t" + sc.description);
                }
            }
            case "selftest" -> selftest();
            case "compare" -> System.exit(Io.compare(Path.of(args[1]), Path.of(args[2])) ? 0 : 1);
            default -> {
                if (!Projectiles.command(args[0], a, golden)) {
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
                  fuzz [--seed N] [--count N] [--ticks N] [--use-item true] [--palette edges] [--extras true] [--entities true] [--nether true] [--riptide true] [--elytra true] [--boats true] [--boat-seats true] [--minecarts true] [--mounts true] [--mount-boards true] [--out FILE(.gz)]
                  entities [--out FILE]                other entities: pushes, entity collisions (cases + golden fuzz)
                  projectiles [--only NAME] [--out FILE]  non-living entities (thrown, arrows, tridents, fireballs, bobber,
                                                       items, orbs, TNT, falling blocks) on both sides (cases + golden fuzz)
                  projectiles-fuzz [--seed N] [--count N] [--ticks N] [--out FILE]  (cache/<mc>/fuzz-projectiles/)
                  projectile-launch [--seed N] [--count N] [--out FILE]  shooting code and item drops
                  fishing [--out FILE]                 client bobbers: the bite's jerk, the hooked entity (cases + golden fuzz)
                  fishing-fuzz [--seed N] [--count N] [--ticks N] [--out FILE]  (cache/<mc>/fuzz-fishing/)
                  nether [--out FILE]                  the nether dimension type: lava flow push (cases + golden fuzz)
                  riptide [--out FILE]                 riptide tridents in water and rain, the spin (cases + golden fuzz)
                  elytra [--out FILE]                  elytra gliding, firework rockets, the server's flag 7 (cases + golden fuzz)
                  boats [--out FILE]                   riding a boat the client moves (cases + golden fuzz)
                  boat-seats [--out FILE]              two passengers, boats the client does not move (cases + golden fuzz)
                  dismounts [--out FILE]               the server's placement after getting off a vehicle, then free ticks
                  sleep [--out FILE]                   asleep in a bed: entity data, keys held, pushes, wake-up
                  hud [--out FILE]                     titles, action bar, boss bars, tab list header / footer under server packets
                  nonliving-tracking [--seed N] [--cases N] [--ticks N] [--out FILE]  non-living entities' client physics under entity packets
                  entity-boxes [--seed N] [--cases N] [--ticks N] [--out FILE]  boxes of item frames, paintings, leash knots, shulkers
                  minecarts [--out FILE]               sitting in a minecart the server moves (cases + golden fuzz)
                  mounts [--out FILE]                  riding living mounts: horses, llamas, pigs, striders (cases + golden fuzz)
                  mount-boards [--out FILE]            boarding a mount the server moved while the client watched it
                  replay --in FILE [--out FILE]        rerun scenarios read from golden-format JSON lines
                  boxes [--out FILE]                   collision shapes of every block state
                  boxes-far [--out FILE]               the same at far positions, absolute
                  voxels [--out FILE]                  voxel grids of every collision shape + per-state facts
                  entity-sizes [--out FILE]            dimensions / eye heights of every entity type, poses, variants
                  item-attacks [--out FILE]            attack attribute modifiers of every item (held in the main hand)
                  map-data [--out FILE]                map colours, icon types and map packets through the real packet and map state
                  air-use [--seed N] [--count N] [--out FILE]  item uses in the air (buckets, boats, bows, food...) through the real use key
                  place [--seed N] [--count N] [--out FILE]  right clicks on blocks through the real use key
                  creative-clicks [--seed N] [--count N] [--out FILE]  creative inventory screen, pick block, saved toolbars, creative window clicks
                  selection [--out FILE]               outline / raycast shapes of every block state
                  render-facts [--out FILE]            light, ambient occlusion, face culling and render layer of every block state
                  rays [--seed N] [--worlds N] [--rays N] [--out FILE]  crosshair picks in random worlds
                  clicks [--seed N] [--count N] [--craft true] [--out FILE]  window click vectors (cache/<mc>/clicks/);
                                                       --menu M: special menu M (brewing, enchanting, anvil, beacon, merchant, horse, furnace, blast_furnace, smoker,
                                                       smithing, stonecutter, grindstone, loom, cartography,
                                                       beacon_datapack, furnace_datapack, horse_datapack, all)
                  list | selftest | compare DIR_A DIR_B
                """.formatted(VERSION));
    }

    static final long GOLDEN_FUZZ_SEED = 1;
    static final int GOLDEN_FUZZ_COUNT = 100;
    static final int GOLDEN_FUZZ_TICKS = 60;
    static final long GOLDEN_CLICK_SEED = 1;
    static final int GOLDEN_CLICK_CASES = 3000;
    /** Cases per special menu in the golden set. */
    static final int GOLDEN_MENU_CASES = 300;

    static void writeGolden(Path dir) throws IOException {
        Io.bestCompression = true;
        Io.write(dir.resolve("scenarios.jsonl.gz"), sink -> runAll(Scenarios.all(), sink));
        Io.write(dir.resolve("fuzz_seed" + GOLDEN_FUZZ_SEED + ".jsonl.gz"),
                sink -> runAll(Fuzz.cases(GOLDEN_FUZZ_SEED, GOLDEN_FUZZ_COUNT, GOLDEN_FUZZ_TICKS), sink));
        Io.write(dir.resolve("fuzz_edges_seed" + GOLDEN_FUZZ_SEED + ".jsonl.gz"), sink -> {
            for (int i = 0; i < GOLDEN_FUZZ_COUNT; i++) {
                run(Fuzz.edge(GOLDEN_FUZZ_SEED, i, GOLDEN_FUZZ_TICKS), sink);
            }
        });
        Io.write(dir.resolve("entities.jsonl.gz"), sink -> runAll(EntCases.golden(), sink));
        Io.write(dir.resolve("nether.jsonl.gz"), sink -> runAll(Ext.netherGolden(), sink));
        Io.write(dir.resolve("riptide.jsonl.gz"), sink -> runAll(Ext.riptideGolden(), sink));
        Io.write(dir.resolve("elytra.jsonl.gz"), sink -> runAll(Ext.elytraGolden(), sink));
        Io.write(dir.resolve("boats.jsonl.gz"), sink -> runAll(Ext.boatsGolden(), sink));
        Io.write(dir.resolve("boats_seat.jsonl.gz"), sink -> runAll(Ext.boatSeatsGolden(), sink));
        Io.write(dir.resolve("dismounts.jsonl.gz"), sink -> runAll(Ext.dismounts(), sink));
        Io.write(dir.resolve("minecarts.jsonl.gz"), sink -> runAll(Ext.minecartsGolden(), sink));
        Io.write(dir.resolve("mounts.jsonl.gz"), sink -> runAll(Mounts.golden(), sink));
        Io.write(dir.resolve("mounts_board.jsonl.gz"), sink -> runAll(Mounts.boardGolden(), sink));
        Io.write(dir.resolve("mounts_dismounts.jsonl.gz"), sink -> runAll(Mounts.dismounts(), sink));
        Io.write(dir.resolve("pistons.jsonl.gz"), sink -> runAll(Pistons.golden(), sink));
        Io.write(dir.resolve("shulker_boxes.jsonl.gz"), sink -> runAll(ShulkerBoxes.golden(), sink));
        Io.write(dir.resolve("shulker_mobs.jsonl.gz"), sink -> runAll(ShulkerBoxes.mobs(), sink));
        Io.write(dir.resolve("piston_facts.jsonl.gz"), Pistons::facts);
        Io.write(dir.resolve("piston_shapes.jsonl.gz"), Pistons::shapes);
        Io.write(dir.resolve("moving_shapes.jsonl.gz"), Pistons::movingShapes);
        Io.write(dir.resolve("attacks.jsonl.gz"), sink -> runAll(Combat.attackGolden(), sink));
        Io.write(dir.resolve("item_use.jsonl.gz"), sink -> runAll(Combat.useGolden(), sink));
        Io.write(dir.resolve("cooldowns.jsonl.gz"), sink -> runAll(Combat.cooldownGolden(), sink));
        Io.write(dir.resolve("fishing_pull.jsonl.gz"), sink -> runAll(Combat.pullGolden(), sink));
        Io.write(dir.resolve("interp.jsonl.gz"), sink -> InterpDump.lines(1, sink));
        Io.write(dir.resolve("collision_shapes.jsonl.gz"), CollisionDump::lines);
        Io.write(dir.resolve("collision_shapes_far.jsonl.gz"), CollisionDump::farLines);
        Io.write(dir.resolve("voxel_shapes.jsonl.gz"), Main::voxels);
        Io.write(dir.resolve("entity_sizes.jsonl.gz"), EntitySizeDump::lines);
        Io.write(dir.resolve("item_attacks.jsonl.gz"), ItemAttackDump::lines);
        Io.write(dir.resolve("map_data.jsonl.gz"), MapDump::lines);
        Io.write(dir.resolve("place.jsonl.gz"), sink -> PlaceDump.cases(1, PlaceDump.CASES, sink));
        Io.write(dir.resolve("air_use.jsonl.gz"), sink -> AirUseDump.cases(1, AirUseDump.CASES, sink));
        Io.write(dir.resolve("selection_shapes.jsonl.gz"), Main::selection);
        Io.write(dir.resolve("dig_facts.jsonl.gz"), DigDump::facts);
        Io.write(dir.resolve("dig.jsonl.gz"), sink -> dig(1, DigDump.CASES, sink));
        Io.write(dir.resolve("raytrace.jsonl.gz"), sink -> SelectionDump.rays(1, SelectionDump.RAY_WORLDS, SelectionDump.RAY_RAYS, sink));
        Io.write(dir.resolve("clicks_seed" + GOLDEN_CLICK_SEED + ".jsonl.gz"), sink -> ClickDump.cases(GOLDEN_CLICK_SEED, GOLDEN_CLICK_CASES, sink));
        Io.write(dir.resolve("clicks_craft_seed" + GOLDEN_CLICK_SEED + ".jsonl.gz"), sink -> ClickDump.cases(GOLDEN_CLICK_SEED, GOLDEN_CLICK_CASES, true, sink));
        Io.write(dir.resolve("clicks_menus_seed" + GOLDEN_CLICK_SEED + ".jsonl.gz"), sink -> MenuClickDump.all(GOLDEN_CLICK_SEED, GOLDEN_MENU_CASES, sink));
        Io.write(dir.resolve("clicks_creative_seed1.jsonl.gz"), sink -> CreativeDump.cases(1, CreativeDump.CASES, sink));
        Projectiles.writeGolden(dir);
        Io.write(dir.resolve("sleep.jsonl.gz"), Sleep::golden);
        Io.write(dir.resolve("hud.jsonl.gz"), HudDump::golden);
        Io.write(dir.resolve("nonliving_tracking.jsonl.gz"),
                sink -> NonLivingTrackDump.lines(1, NonLivingTrackDump.CASES, NonLivingTrackDump.TICKS, sink));
        Io.write(dir.resolve("entity_boxes.jsonl.gz"),
                sink -> EntityBoxDump.lines(1, EntityBoxDump.CASES, EntityBoxDump.TICKS, sink));
        Io.bestCompression = false;
    }

    static void dig(long seed, int count, Consumer<String> sink) {
        try {
            DigDump.cases(seed, count, sink);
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

    static void voxels(Consumer<String> sink) {
        try {
            VoxelDump.lines(sink);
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
        List<Scenario> all = new ArrayList<>(Scenarios.all());
        all.addAll(Fuzz.cases(GOLDEN_FUZZ_SEED, GOLDEN_FUZZ_COUNT, GOLDEN_FUZZ_TICKS));
        for (int i = 0; i < GOLDEN_FUZZ_COUNT; i++) {
            all.add(Fuzz.edge(GOLDEN_FUZZ_SEED, i, GOLDEN_FUZZ_TICKS));
        }
        all.addAll(EntCases.golden());
        all.addAll(Ext.netherGolden());
        all.addAll(Ext.riptideGolden());
        all.addAll(Ext.elytraGolden());
        all.addAll(Ext.boatsGolden());
        all.addAll(Ext.boatSeatsGolden());
        all.addAll(Ext.dismounts());
        all.addAll(Ext.minecartsGolden());
        all.addAll(Mounts.golden());
        all.addAll(Mounts.boardGolden());
        all.addAll(Mounts.dismounts());
        all.addAll(Pistons.golden());
        all.addAll(Combat.attackGolden());
        all.addAll(Combat.useGolden());
        all.addAll(Combat.cooldownGolden());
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
        int clickMismatches = ClickDump.reverseMismatches(GOLDEN_CLICK_SEED, 500);
        System.out.println((clickMismatches == 0 ? "same " : "DIFF ") + "reverse-order rerun of 500 click cases");
        ok &= clickMismatches == 0;
        for (String f : new String[] {"scenarios.jsonl.gz", "fuzz_seed" + GOLDEN_FUZZ_SEED + ".jsonl.gz",
                "fuzz_edges_seed" + GOLDEN_FUZZ_SEED + ".jsonl.gz", "entities.jsonl.gz", "nether.jsonl.gz", "riptide.jsonl.gz", "elytra.jsonl.gz", "boats.jsonl.gz", "boats_seat.jsonl.gz", "dismounts.jsonl.gz", "minecarts.jsonl.gz", "mounts.jsonl.gz", "mounts_board.jsonl.gz", "mounts_dismounts.jsonl.gz"}) {
            Path replayed = base.resolve("replayed-" + f);
            Io.write(replayed, sink -> ScenarioReader.read(a.resolve(f), sc -> run(sc, sink)));
            boolean same = Io.sha256(replayed).equals(Io.sha256(a.resolve(f)));
            System.out.println((same ? "same " : "DIFF ") + "replay of " + f);
            ok &= same;
        }
        Io.deleteTree(base);
        if (!ok) {
            System.out.println("[oracle] selftest FAILED: output is not deterministic");
            System.exit(1);
        }
        System.out.println("[oracle] selftest passed");
    }
}
