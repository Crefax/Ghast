package ghast.oracle.modern;

import ghast.oracle.Scenario;

import java.util.ArrayList;
import java.util.List;

import static ghast.oracle.Scenario.FORWARD;
import static ghast.oracle.Scenario.JUMP;
import static ghast.oracle.Scenario.SNEAK;
import static ghast.oracle.Scenario.SPRINT;

/**
 * Boarding from a pose other than standing (added for ghast 0.5.x, appended after the fuzz cases of
 * the {@code boats}, {@code minecarts} and {@code mounts} golden files): {@code startRiding} puts
 * the player back in the standing pose, which rebuilds its box. The player boards while crouching,
 * crawling, swimming under water and gliding (gliding and swimming poses come back in the player's
 * tick: their dimensions have no vehicle attachment, so the player sits 0.6 higher).
 */
final class ExtBoard {
    private ExtBoard() {}

    private static final int V = 100;

    private static int s(String spec) {
        return States.id(spec);
    }

    private static void addEvent(Scenario sc, int tick, Scenario.Event e) {
        Scenario.Tick tk = sc.ticks.get(tick);
        List<Scenario.Event> events = new ArrayList<>(tk.events());
        events.add(e);
        sc.ticks.set(tick, new Scenario.Tick(tk.keys(), tk.yaw(), tk.pitch(), List.copyOf(events)));
    }

    /** Entity {@link #V} of {@code type}, spawned at setup; the player boards it at tick {@code at}. */
    private static Scenario vehicle(Scenario sc, String type, double x, double y, double z, float yaw, int at) {
        Ext.Setup st = Ext.setup(sc);
        if (st.entities == null) {
            st.entities = new ArrayList<>();
        }
        st.entities.add(new Ext.Spawn(V, type, x, y, z, yaw));
        addEvent(sc, at, new Ext.Ride(V, new int[] {Harness.PLAYER_ENTITY_ID}));
        return sc;
    }

    /** Cases appended to {@code mechanic}'s golden file (none for the other mechanics). */
    static List<Scenario> extra(String mechanic) {
        return switch (mechanic) {
            case "boats" -> boats();
            case "minecarts" -> minecarts();
            default -> List.of();
        };
    }

    static List<Scenario> boats() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        Scenario crouch = new Scenario("board_boat_crouching").fill(-24, 63, -24, 24, 63, 24, s("stone"), 0)
                .desc("crouch next to a boat on land; the server puts the player in while it still crouches, then paddle")
                .spawn(0.5, 64, 0.5, 0, 0).run(8, SNEAK).run(1, 0).run(30, FORWARD);
        l.add(vehicle(crouch, "oak_boat", 0.5, 64.0, 1.5, 0.0F, 6));
        Scenario swim = new Scenario("board_boat_swimming").fill(-24, 54, -24, 24, 54, 24, s("stone"), 0)
                .fill(-24, 55, -24, 24, 62, 24, s("water"), 0)
                .desc("swim under water (swimming pose), the server puts the player in a boat on the surface above")
                .spawn(0.5, 58, 0.5, 0, 10).run(25, FORWARD | SPRINT).run(30, FORWARD);
        l.add(vehicle(swim, "oak_boat", 0.5, 62.6, 6.5, 0.0F, 18));
        Scenario glide = new Scenario("board_boat_gliding").fill(-24, 63, -24, 24, 63, 24, s("stone"), 0)
                .desc("glide with an elytra past a raft on a pillar; the server puts the player in it mid-glide")
                .fill(0, 64, 8, 0, 79, 8, s("stone"), 0)
                .spawn(0.5, 85, 0.5, 0, 0).run(3, 0).run(1, JUMP).run(40, 0, 0, 10);
        Ext.setup(glide).chest = "elytra";
        l.add(vehicle(glide, "bamboo_raft", 0.5, 80.0, 8.5, 0.0F, 14));
        Scenario crawl = new Scenario("board_boat_crawling").fill(-24, 63, -24, 24, 63, 24, s("stone"), 0)
                .fill(-3, 65, -3, 3, 65, 3, s("stone"), 0).fill(-3, 64, -3, 3, 64, 3, s("air"), 0)
                .desc("crawl under a one-block ceiling (swimming pose on land); the server puts the player in a boat beside it")
                .spawn(0.5, 64, 0.5, 0, 0).run(30, FORWARD);
        crawl.pose = "swimming";
        l.add(vehicle(crawl, "oak_boat", 0.5, 64.0, 5.5, 0.0F, 5));
        return l;
    }

    /** Mount cases (appended to {@code mounts.jsonl.gz}): a saddled horse boarded at tick {@code at}. */
    private static Scenario horse(Scenario sc, double x, double y, double z, int at) {
        Ext.Setup st = Ext.setup(sc);
        if (st.entities == null) {
            st.entities = new ArrayList<>();
        }
        st.entities.add(new Ext.Spawn(Mounts.MOUNT, "horse", x, y, z, 0.0F));
        addEvent(sc, 0, new Mounts.Equip(Mounts.MOUNT, "saddle", "saddle"));
        addEvent(sc, 0, new Mounts.Attribute(Mounts.MOUNT, "movement_speed", 0.3));
        addEvent(sc, at, new Ext.Ride(Mounts.MOUNT, new int[] {Harness.PLAYER_ENTITY_ID}));
        return sc;
    }

    static List<Scenario> mounts() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        Scenario glide = new Scenario("board_horse_gliding").fill(-32, 63, -32, 32, 63, 32, s("stone"), 0)
                .fill(-1, 64, 7, 1, 79, 9, s("stone"), 0)
                .desc("glide with an elytra past a horse on a pillar; the server puts the player on it mid-glide")
                .spawn(0.5, 85, 0.5, 0, 0).run(3, 0).run(1, JUMP).run(40, 0, 0, 10);
        Ext.setup(glide).chest = "elytra";
        l.add(horse(glide, 0.5, 80.0, 8.5, 14));
        Scenario swim = new Scenario("board_horse_swimming").fill(-32, 54, -32, 32, 54, 32, s("stone"), 0)
                .fill(-32, 55, -32, 32, 62, 32, s("water"), 0)
                .desc("swim under water; the server puts the player on a horse in the water")
                .spawn(0.5, 58, 0.5, 0, 10).run(25, FORWARD | SPRINT).run(30, FORWARD);
        l.add(horse(swim, 0.5, 57.0, 6.5, 18));
        return l;
    }

    static List<Scenario> minecarts() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        Scenario crouch = new Scenario("board_cart_crouching").fill(-24, 63, -24, 24, 63, 24, s("stone"), 0)
                .fill(0, 64, -20, 0, 64, 20, s("rail"), 0)
                .desc("crouch beside a minecart; the server puts the player in while it still crouches")
                .spawn(1.5, 64, 0.5, 0, 0).run(8, SNEAK).run(1, 0).run(20, FORWARD);
        l.add(vehicle(crouch, "minecart", 0.5, 64.0, 0.5, 0.0F, 6));
        Scenario swim = new Scenario("board_cart_swimming").fill(-24, 54, -24, 24, 54, 24, s("stone"), 0)
                .fill(-24, 55, -24, 24, 62, 24, s("water"), 0)
                .desc("swim under water; the server puts the player in a minecart in the water")
                .spawn(0.5, 58, 0.5, 0, 10).run(25, FORWARD | SPRINT).run(20, 0);
        l.add(vehicle(swim, "minecart", 0.5, 57.0, 6.5, 0.0F, 18));
        return l;
    }
}
