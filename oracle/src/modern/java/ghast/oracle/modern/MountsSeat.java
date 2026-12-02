package ghast.oracle.modern;

import ghast.oracle.Io;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;

import java.io.IOException;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

import static ghast.oracle.Scenario.BACK;
import static ghast.oracle.Scenario.FORWARD;
import static ghast.oracle.Scenario.JUMP;
import static ghast.oracle.Scenario.LEFT;
import static ghast.oracle.Scenario.RIGHT;
import static ghast.oracle.Scenario.SNEAK;
import static ghast.oracle.Scenario.SPRINT;

/**
 * The local player as one of two passengers (added for ghast 0.5.2), and the state of a mount at
 * the boarding. Three golden files:
 *
 * <ul>
 *   <li>{@code mounts_seat.jsonl.gz}: camels and camel husks with two passengers. The other one is a
 *       real armor stand (a living entity that is not a {@code Player}: from the local player's side
 *       the same as another player in front, as {@code isLocalInstanceAuthoritative} is false for
 *       both); the server moves the camel the player does not steer with real teleport-entity
 *       packets, which the client interpolates; set-passengers packets hand the reins over (the
 *       player becomes the first passenger) and back.</li>
 *   <li>{@code boats_seat.jsonl.gz}: boats and rafts with two passengers, the same way (an armor
 *       stand in front steers a boat: {@code AbstractBoat.getControllingPassenger} is the first
 *       living passenger).</li>
 *   <li>{@code mounts_board.jsonl.gz}: boarding a camel or nautilus whose dash cooldown the server's
 *       {@code DASH} entity data started before (also before the mount's first client tick), a pig
 *       or strider boosted before the boarding, a horse the server moved before.</li>
 * </ul>
 *
 * <p>Every input is a real packet (add-entity, equipment, entity data, set-time, set-passengers,
 * teleport-entity); nothing is faked beyond {@link Mounts} and {@link MountsCamel}. Hand-overs to the
 * player are made only when the mount has stopped interpolating (a mount the player steers while it
 * still interpolates is not modelled by ghast).
 *
 * <p>Commands: {@code mounts-seat}, {@code boats-seat}, {@code mounts-board} (golden files) and
 * {@code mounts-seat-fuzz} / {@code boats-seat-fuzz} {@code [--seed N] [--count N] [--ticks N]} (into
 * {@code cache/<version>/fuzz-mounts-seat/} and {@code fuzz-boats-seat/}; cases suffixed {@code _cs} /
 * {@code _bs}).
 */
final class MountsSeat {
    private MountsSeat() {}

    static final int MOUNT = Mounts.MOUNT;
    /** The other passenger: an armor stand. */
    static final int OTHER = 101;
    static final int ME = Harness.PLAYER_ENTITY_ID;

    private static int s(String spec) {
        return States.id(spec);
    }

    private static void addEvent(Scenario sc, int tick, Scenario.Event e) {
        MountsSteer.addEvent(sc, tick, e);
    }

    private static Scenario flat(String name) {
        return new Scenario(name).fill(-32, 63, -32, 32, 63, 32, s("stone"), 0);
    }

    private static Scenario pond(String name) {
        return new Scenario(name).fill(-32, 58, -32, 32, 58, 32, s("stone"), 0).fill(-32, 59, -32, 32, 62, 32, s("water"), 0);
    }

    private static Ext.Setup entities(Scenario sc) {
        Ext.Setup st = Ext.setup(sc);
        if (st.entities == null) {
            st.entities = new ArrayList<>();
        }
        return st;
    }

    /**
     * A camel (or camel husk) at (0.5, 64, 0.5) with the yaw {@code yaw}, the armor stand {@link #OTHER}
     * spawned next to it, the game time set, saddled ({@code saddled}) and boarded by
     * {@code passengers} in the first tick.
     */
    static Scenario camel(Scenario sc, String type, boolean saddled, float yaw, int... passengers) {
        Ext.Setup st = entities(sc);
        st.entities.add(new Ext.Spawn(MOUNT, type, 0.5, 64, 0.5, yaw));
        st.entities.add(new Ext.Spawn(OTHER, "armor_stand", 3.5, 64, 0.5, yaw));
        addEvent(sc, 0, new MountsCamel.GameTime(MountsCamel.START));
        if (saddled) {
            addEvent(sc, 0, new Mounts.Equip(MOUNT, "saddle", "saddle"));
        }
        addEvent(sc, 0, new Ext.Ride(MOUNT, passengers));
        return sc;
    }

    /**
     * The server moves entity {@code id} from tick {@code from} to {@code to}: a teleport every
     * {@code every} ticks, {@code step} blocks along its yaw, which turns by {@code turn} degrees per
     * move. Returns where it ends: x, z, yaw.
     */
    static double[] walk(Scenario sc, int id, int from, int to, int every, double x, double y, double z, float yaw, double step,
            float turn) {
        for (int t = from; t < to; t += every) {
            yaw += turn;
            double r = Math.toRadians(yaw);
            x += -Math.sin(r) * step;
            z += Math.cos(r) * step;
            addEvent(sc, t, new Ext.Move(id, x, y, z, yaw, true));
        }
        return new double[] {x, z, yaw};
    }

    // ---- camels with two passengers -----------------------------------------------------------------

    static List<Scenario> camelCases() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        Scenario back = camel(flat("camel_back_seat").desc("the player behind an armor stand on a saddled camel the server moves: "
                + "keys, jump, sneak and looks do nothing to the camel").spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(20, FORWARD | SPRINT)
                .run(10, JUMP).run(10, SNEAK, 120, 20).run(10, LEFT, -100, -30).run(25, 0), "camel", true, 0.0F, OTHER, ME);
        walk(back, MOUNT, 5, 50, 3, 0.5, 64, 0.5, 0.0F, 0.3, 4.0F);
        l.add(back);
        Scenario sit = camel(flat("camel_back_seat_sit").desc("the camel sits down and stands up under the player in the back seat "
                + "(the back's anchor height); forward does not stand it up").spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(70, FORWARD)
                .run(60, 0), "camel", true, 30.0F, OTHER, ME);
        addEvent(sit, 8, new MountsCamel.CamelPose(MOUNT, true, -(MountsCamel.START + 8)));
        addEvent(sit, 75, new MountsCamel.CamelPose(MOUNT, false, MountsCamel.START + 75));
        l.add(sit);
        Scenario front = camel(flat("camel_front_of_two").desc("the player steers with an armor stand behind: walk, sprint, dash; "
                + "it sits and the player stands it up").spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(20, FORWARD).run(8, FORWARD | JUMP)
                .run(20, FORWARD | SPRINT, 40, 0).run(10, 0).run(70, FORWARD).run(10, 0), "camel", true, 0.0F, ME, OTHER);
        addEvent(front, 64, new MountsCamel.CamelPose(MOUNT, true, -(MountsCamel.START + 10)));
        l.add(front);
        Scenario hand = camel(flat("camel_hand_over").desc("back seat while the server moves it; the armor stand leaves and the "
                + "player steers; an armor stand is put in front again; then the player in front of it").spawn(0.5, 64, 0.5, 0, 0)
                .run(45, 0).run(10, FORWARD).run(10, FORWARD | JUMP).run(20, FORWARD).run(25, FORWARD, 60, 0).run(20, 0)
                .run(25, FORWARD, 90, 10), "camel", true, 0.0F, OTHER, ME);
        double[] end = walk(hand, MOUNT, 5, 30, 3, 0.5, 64, 0.5, 0.0F, 0.35, -5.0F);
        addEvent(hand, 45, new Ext.Ride(MOUNT, new int[] {ME}));
        addEvent(hand, 85, new Ext.Ride(MOUNT, new int[] {OTHER, ME}));
        addEvent(hand, 125, new Ext.Ride(MOUNT, new int[] {ME, OTHER}));
        // After the hand-back (and its slowdown) the server moves it again, from where the player left it.
        walk(hand, MOUNT, 95, 112, 3, end[0] + 4, 64, end[1] + 6, (float) end[2], 0.3, 3.0F);
        l.add(hand);
        Scenario off = camel(flat("camel_back_dismount").desc("the player leaves the back seat and walks; it boards the back seat again")
                .spawn(0.5, 64, 0.5, 0, 0).run(25, 0).run(15, FORWARD).run(25, 0), "camel", true, 0.0F, OTHER, ME);
        addEvent(off, 25, new Ext.Ride(MOUNT, new int[] {OTHER}));
        addEvent(off, 40, new Ext.Ride(MOUNT, new int[] {OTHER, ME}));
        l.add(off);
        Scenario husk = camel(flat("camel_husk_back_unsaddled").desc("an unsaddled camel husk: the player behind, then alone in front "
                + "(no saddle: it still does not steer); the server moves it").spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(55, FORWARD | JUMP)
                .run(10, 0), "camel_husk", false, -60.0F, OTHER, ME);
        walk(husk, MOUNT, 5, 60, 3, 0.5, 64, 0.5, -60.0F, 0.25, 6.0F);
        addEvent(husk, 30, new Ext.Ride(MOUNT, new int[] {ME}));
        l.add(husk);
        return l;
    }

    /**
     * Randomized two-passenger camel cases: the passenger list changes at random between the player in
     * front, behind the armor stand, alone and off; the server moves the camel while the player rides it
     * without steering it; random keys, looks, jump charges, sitting and dash data. The player takes the
     * reins only when the camel has not been moved for 12 ticks. Cases get a {@code _cs} suffix.
     */
    static Scenario camelFuzz(long seed, int index, int ticks) {
        Harness.init();
        Rng x = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x63616d73656174L);
        Scenario sc = new Scenario("fuzz_s" + seed + "_" + index + "_cs");
        sc.fill(-32, 58, -32, 32, 63, 32, s("stone"), 0);
        String[] grounds = {"sand", "sand", "ice", "soul_sand", "honey_block", "water", "grass_block"};
        int patches = x.range(0, 6);
        for (int i = 0; i < patches; i++) {
            int cx = x.range(-12, 12), cz = x.range(-12, 12), r = x.range(1, 4);
            sc.fill(cx - r, 63, cz - r, cx + r, 63, cz + r, s(x.pick(grounds)), 0);
        }
        float yaw = (float) (x.nextDouble() * 360 - 180);
        sc.spawn(0.5, 64.5, 0.5, yaw, 0);
        float look = yaw, pitch = 0;
        int[] keySets = {0, FORWARD, FORWARD, FORWARD | LEFT, RIGHT, BACK, FORWARD | SPRINT, SNEAK, FORWARD | SNEAK};
        int keys = 0, jumpLeft = 0;
        for (int t = 0; t < ticks; t++) {
            if (x.chance(0.12)) {
                keys = keySets[x.nextInt(keySets.length)];
            }
            if (jumpLeft == 0 && x.chance(0.06)) {
                jumpLeft = x.range(1, 15);
            }
            int k = keys;
            if (jumpLeft > 0) {
                k |= JUMP;
                jumpLeft--;
            }
            if (x.chance(0.2)) {
                look += (float) ((x.nextDouble() - 0.5) * 120);
                pitch = (float) Math.max(-90, Math.min(90, pitch + (x.nextDouble() - 0.5) * 40));
            }
            sc.run(1, k, look, pitch);
        }
        boolean saddled = !x.chance(0.15);
        String type = x.chance(0.7) ? "camel" : "camel_husk";
        int[][] lists = {{OTHER, ME}, {ME, OTHER}, {ME}, {OTHER}};
        int[] list = x.chance(0.6) ? lists[0] : x.chance(0.5) ? lists[1] : lists[2];
        camel(sc, type, saddled, yaw, list);
        double cx = 0.5, cz = 0.5;
        float cy = yaw;
        int lastMove = -100;
        for (int t = 3; t < ticks; t++) {
            boolean steers = saddled && list[0] == ME;
            boolean aboard = Arrays.stream(list).anyMatch(p -> p == ME);
            if (x.chance(0.03)) {
                int[] next = lists[x.chance(0.4) ? 0 : x.chance(0.4) ? 1 : x.chance(0.7) ? 2 : 3];
                boolean nextSteers = saddled && next[0] == ME;
                boolean leaves = next.length == 1 && next[0] == OTHER;
                // Taking the reins or getting off only once the camel stopped interpolating.
                boolean settled = t - lastMove >= 12;
                if (!Arrays.equals(next, list) && (!nextSteers || steers || settled) && (!leaves || settled)) {
                    addEvent(sc, t, new Ext.Ride(MOUNT, next));
                    list = next;
                    continue;
                }
            }
            if (aboard && !steers && t % 3 == 0 && x.chance(0.7)) {
                // The server moves it (only while the player rides it and does not steer).
                cy += (float) ((x.nextDouble() - 0.5) * 20);
                double r = Math.toRadians(cy), step = x.nextDouble() * 0.4;
                cx = Math.max(-20, Math.min(20, cx - Math.sin(r) * step));
                cz = Math.max(-20, Math.min(20, cz + Math.cos(r) * step));
                addEvent(sc, t, new Ext.Move(MOUNT, cx, 64, cz, cy, true));
                lastMove = t;
            }
            if (x.chance(0.01)) {
                boolean sitting = x.chance(0.5);
                long when = MountsCamel.START + t - x.range(0, 60);
                addEvent(sc, t, new MountsCamel.CamelPose(MOUNT, sitting, sitting ? -when : when));
            }
            if (x.chance(0.006)) {
                addEvent(sc, t, new MountsCamel.Dash(MOUNT, x.chance(0.5)));
            }
        }
        sc.description = "randomized two-passenger " + type + " case: seats, hand-overs, server moves, keys, sitting, dashes";
        return sc;
    }

    // ---- boats with two passengers ------------------------------------------------------------------

    /** A boat of {@code type} on the pond at (0.5, 62.6, 0.5), the armor stand next to it, boarded by {@code passengers}. */
    static Scenario boat(Scenario sc, String type, float yaw, int... passengers) {
        Ext.Setup st = entities(sc);
        st.entities.add(new Ext.Spawn(MOUNT, type, 0.5, 62.6, 0.5, yaw));
        st.entities.add(new Ext.Spawn(OTHER, "armor_stand", 3.5, 63, 0.5, yaw));
        addEvent(sc, 0, new Ext.Ride(MOUNT, passengers));
        return sc;
    }

    static List<Scenario> boatCases() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        Scenario back = boat(pond("boat_back_seat").desc("the player behind an armor stand in a boat the server moves and turns; "
                + "it looks around (clamped to 105 degrees of the boat), keys do nothing").spawn(0.5, 63, 0.5, 0, 0).run(5, 0)
                .run(15, FORWARD, 150, 10).run(15, LEFT | JUMP, -160, -20).run(15, 0, 40, 0).run(20, SNEAK, 200, 30), "oak_boat", 0.0F,
                OTHER, ME);
        walk(back, MOUNT, 5, 60, 3, 0.5, 62.6, 0.5, 0.0F, 0.25, 9.0F);
        l.add(back);
        l.add(boat(pond("boat_front_of_two").desc("the player paddles with an armor stand behind (front seat 0.2 forward)")
                .spawn(0.5, 63, 0.5, 0, 0).run(5, 0).run(25, FORWARD).run(15, FORWARD | LEFT).run(15, RIGHT, 120, 0).run(20, 0), "spruce_boat",
                45.0F, ME, OTHER));
        Scenario hand = boat(pond("boat_hand_over").desc("paddle and turn alone; an armor stand is put in front (the boat's turn "
                + "speed stays and keeps turning the player); the server moves it; the player steers again, then with the armor stand "
                + "behind, then behind it").spawn(0.5, 63, 0.5, 0, 0).run(5, 0).run(20, FORWARD | LEFT).run(20, FORWARD, 80, 0)
                .run(20, 0, -60, 0).run(25, FORWARD | RIGHT).run(20, FORWARD).run(20, LEFT), "oak_boat", 0.0F, ME);
        addEvent(hand, 25, new Ext.Ride(MOUNT, new int[] {OTHER, ME}));
        addEvent(hand, 85, new Ext.Ride(MOUNT, new int[] {ME}));
        addEvent(hand, 110, new Ext.Ride(MOUNT, new int[] {ME, OTHER}));
        addEvent(hand, 120, new Ext.Ride(MOUNT, new int[] {OTHER, ME}));
        l.add(hand);
        Scenario raft = boat(pond("raft_back_seat").desc("the player behind an armor stand on a raft the server moves")
                .spawn(0.5, 63, 0.5, 0, 0).run(5, 0).run(40, FORWARD, -30, 10).run(15, 0, 120, 0), "bamboo_raft", 90.0F, OTHER, ME);
        walk(raft, MOUNT, 5, 50, 2, 0.5, 62.6, 0.5, 90.0F, 0.2, -7.0F);
        l.add(raft);
        Scenario land = new Scenario("boat_back_seat_land").fill(-32, 63, -32, 32, 63, 32, s("stone"), 0)
                .desc("the player behind an armor stand in a boat on land the server drags").spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(40, 0);
        Ext.Setup st = entities(land);
        st.entities.add(new Ext.Spawn(MOUNT, "birch_boat", 0.5, 64, 0.5, 0.0F));
        st.entities.add(new Ext.Spawn(OTHER, "armor_stand", 3.5, 64, 0.5, 0.0F));
        addEvent(land, 0, new Ext.Ride(MOUNT, new int[] {OTHER, ME}));
        walk(land, MOUNT, 5, 35, 3, 0.5, 64, 0.5, 0.0F, 0.15, 0.0F);
        l.add(land);
        Scenario off = boat(pond("boat_back_dismount").desc("the player leaves the back seat").spawn(0.5, 63, 0.5, 0, 0).run(20, 0)
                .run(20, FORWARD), "oak_boat", 0.0F, OTHER, ME);
        addEvent(off, 20, new Ext.Ride(MOUNT, new int[] {OTHER}));
        l.add(off);
        return l;
    }

    private static final String[] TWO_SEATS = {"oak_boat", "spruce_boat", "birch_boat", "bamboo_raft", "mangrove_boat", "cherry_boat"};

    /**
     * Randomized two-passenger boat cases (pools, land, walls): the passenger list changes between the
     * player in front, behind, and alone; the server moves the boat while the player rides it without
     * steering; random paddling keys and looks. Cases get a {@code _bs} suffix.
     */
    static Scenario boatFuzz(long seed, int index, int ticks) {
        Harness.init();
        Rng x = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x626f61747365L);
        Scenario sc = new Scenario("fuzz_s" + seed + "_" + index + "_bs");
        sc.fill(-32, 58, -32, 32, 58, 32, s("stone"), 0).fill(-32, 59, -32, 32, 62, 32, s("water"), 0);
        int patches = x.range(0, 6);
        for (int i = 0; i < patches; i++) {
            int cx = x.range(-14, 14), cz = x.range(-14, 14), r = x.range(1, 4);
            String g = x.pick(new String[] {"stone", "ice", "sand", "soul_sand"});
            sc.fill(cx - r, 59, cz - r, cx + r, 62 + x.range(0, 1), cz + r, s(g), 0);
        }
        float yaw = (float) (x.nextDouble() * 360 - 180);
        sc.spawn(0.5, 63, 0.5, yaw, 0);
        float look = yaw, pitch = 0;
        int[] keySets = {0, FORWARD, FORWARD, FORWARD | LEFT, FORWARD | RIGHT, LEFT, RIGHT, BACK, FORWARD | JUMP, SNEAK};
        int keys = 0;
        for (int t = 0; t < ticks; t++) {
            if (x.chance(0.12)) {
                keys = keySets[x.nextInt(keySets.length)];
            }
            if (x.chance(0.2)) {
                look += (float) ((x.nextDouble() - 0.5) * 160);
                pitch = (float) Math.max(-90, Math.min(90, pitch + (x.nextDouble() - 0.5) * 40));
            }
            sc.run(1, keys, look, pitch);
        }
        int[][] lists = {{OTHER, ME}, {ME, OTHER}, {ME}};
        int[] list = lists[x.nextInt(3)];
        boat(sc, x.pick(TWO_SEATS), yaw, list);
        double cx = 0.5, cz = 0.5;
        float cy = yaw;
        int lastMove = -100;
        for (int t = 3; t < ticks; t++) {
            boolean steers = list[0] == ME;
            if (x.chance(0.03)) {
                int[] next = lists[x.nextInt(3)];
                if (!Arrays.equals(next, list) && (next[0] != ME || steers || t - lastMove >= 10)) {
                    addEvent(sc, t, new Ext.Ride(MOUNT, next));
                    list = next;
                    continue;
                }
            }
            if (!steers && t % 3 == 0 && x.chance(0.7)) {
                cy += (float) ((x.nextDouble() - 0.5) * 30);
                double r = Math.toRadians(cy), step = x.nextDouble() * 0.35;
                cx = Math.max(-20, Math.min(20, cx - Math.sin(r) * step));
                cz = Math.max(-20, Math.min(20, cz + Math.cos(r) * step));
                addEvent(sc, t, new Ext.Move(MOUNT, cx, 62.6, cz, cy, false));
                lastMove = t;
            }
        }
        sc.description = "randomized two-passenger boat case: seats, hand-overs, server moves, paddling, looks";
        return sc;
    }

    // ---- the state of a mount at the boarding -------------------------------------------------------

    /** A saddled mount of {@code type} at a position, unridden at first (no set-passengers). */
    private static Scenario unridden(Scenario sc, String type, double x, double y, double z) {
        Ext.Setup st = entities(sc);
        st.entities.add(new Ext.Spawn(MOUNT, type, x, y, z, 0.0F));
        addEvent(sc, 0, new Mounts.Equip(MOUNT, "saddle", "saddle"));
        return sc;
    }

    static List<Scenario> boardCases() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        int[] me = {ME};
        Scenario c1 = unridden(flat("camel_board_after_dash").desc("the server's DASH data starts the cooldown of an unridden camel; "
                + "boarded 17 ticks later: no jump bar and no dash until it runs out").spawn(0.5, 64, 0.5, 0, 0).run(25, 0).run(8, JUMP)
                .run(25, FORWARD).run(10, FORWARD | JUMP).run(15, FORWARD).run(10, JUMP).run(20, 0), "camel", 0.5, 64, 0.5);
        addEvent(c1, 0, new MountsCamel.GameTime(MountsCamel.START));
        addEvent(c1, 3, new MountsCamel.Dash(MOUNT, true));
        addEvent(c1, 8, new MountsCamel.Dash(MOUNT, false));
        addEvent(c1, 20, new Ext.Ride(MOUNT, me));
        l.add(c1);
        Scenario c2 = unridden(flat("camel_board_dash_expired").desc("DASH long before the boarding: the cooldown ran out, the flag "
                + "stayed (the unridden camel is not on the ground); it clears on the ground and starts a new cooldown")
                .spawn(0.5, 64, 0.5, 0, 0).run(72, 0).run(10, JUMP).run(30, FORWARD).run(10, JUMP).run(40, FORWARD | JUMP), "camel", 0.5, 64, 0.5);
        addEvent(c2, 0, new MountsCamel.GameTime(MountsCamel.START));
        addEvent(c2, 3, new MountsCamel.Dash(MOUNT, true));
        addEvent(c2, 70, new Ext.Ride(MOUNT, me));
        l.add(c2);
        Scenario c3 = unridden(flat("camel_board_dash_first_tick").desc("DASH before the camel's first client tick (no cooldown "
                + "then); a grounded unridden camel (a teleport says so) clears its flag").spawn(0.5, 64, 0.5, 0, 0).run(14, 0)
                .run(10, JUMP).run(30, FORWARD).run(10, JUMP).run(10, 0), "camel_husk", 0.5, 64, 0.5);
        addEvent(c3, 0, new MountsCamel.GameTime(MountsCamel.START));
        addEvent(c3, 0, new MountsCamel.Dash(MOUNT, true));
        addEvent(c3, 4, new Ext.Move(MOUNT, 0.5, 64, 0.5, 0.0F, true));
        addEvent(c3, 6, new MountsCamel.Dash(MOUNT, true));
        addEvent(c3, 12, new Ext.Ride(MOUNT, me));
        l.add(c3);
        Scenario n1 = MountsFly.nautilus(flat("nautilus_board_after_dash").fill(-20, 50, -20, 20, 63, 20, s("water"), 0)
                .fill(-20, 49, -20, 20, 49, 20, s("stone"), 0).desc("the server's DASH data starts the cooldown of an unridden nautilus; "
                        + "boarded 12 ticks later").spawn(0.5, 58, 0.5, 0, 0).run(20, 0).run(10, JUMP).run(20, FORWARD).run(15, FORWARD | JUMP)
                .run(15, 0), "nautilus", 0.5, 57, 0.5, 0.0F, true, true);
        removeRide(n1);
        addEvent(n1, 3, new MountsFly.Dash(MOUNT, true));
        addEvent(n1, 15, new Ext.Ride(MOUNT, me));
        l.add(n1);
        Scenario n2 = MountsFly.nautilus(flat("nautilus_board_dash_first_tick").fill(-20, 50, -20, 20, 63, 20, s("water"), 0)
                .fill(-20, 49, -20, 20, 49, 20, s("stone"), 0).desc("DASH before the nautilus' first client tick: the flag clears at "
                        + "once and starts a cooldown").spawn(0.5, 58, 0.5, 0, 0).run(12, 0).run(10, JUMP).run(30, FORWARD).run(15, JUMP)
                .run(10, 0), "zombie_nautilus", 0.5, 57, 0.5, 0.0F, true, true);
        removeRide(n2);
        addEvent(n2, 0, new MountsFly.Dash(MOUNT, true));
        addEvent(n2, 10, new Ext.Ride(MOUNT, me));
        l.add(n2);
        Scenario p1 = unridden(flat("pig_board_boosted").desc("a boost starts on an unridden pig (it does not tick there); "
                + "boarded later, the boost runs from its start").spawn(0.5, 64, 0.5, 0, 0).run(15, 0).run(60, 0), "pig", 0.5, 64, 0.5);
        addEvent(p1, 0, new Mounts.Hand(MountsSteer.CARROT));
        addEvent(p1, 3, new MountsSteer.Boost(MOUNT, 60));
        addEvent(p1, 15, new Ext.Ride(MOUNT, me));
        l.add(p1);
        Scenario s1 = unridden(flat("strider_board_boosted").desc("a boost on an unridden strider, boarded later")
                .spawn(0.5, 64, 0.5, 0, 0).run(12, 0).run(50, 0, 40, 0), "strider", 0.5, 64, 0.5);
        addEvent(s1, 0, new Mounts.Hand(MountsSteer.FUNGUS));
        addEvent(s1, 5, new MountsSteer.Boost(MOUNT, 40));
        addEvent(s1, 12, new Ext.Ride(MOUNT, me));
        l.add(s1);
        Scenario h1 = unridden(flat("horse_board_moved").desc("the server moved and turned an unridden horse; boarded after its "
                + "interpolation: it starts where the client has it").spawn(-3.5, 64, 0.5, 0, 0).run(25, 0).run(30, FORWARD).run(10, 0),
                "horse", 0.5, 64, 0.5);
        addEvent(h1, 2, new Ext.Move(MOUNT, 1.5, 64, 2.0, 0.0F, true));
        addEvent(h1, 6, new Ext.Move(MOUNT, 2.25, 64, 3.5, 0.0F, true));
        addEvent(h1, 20, new Ext.Ride(MOUNT, me));
        l.add(h1);
        return l;
    }

    // ---- lab findings: dismount above the ground, strider shore, boarding yaw ---------------------

    /** The 26.x relative-flag bits of a player teleport: x and z relative, y absolute. */
    private static final int REL_XZ = 1 | 4;

    /**
     * The server takes the player off (set-passengers without it) and teleports it {@code dx} to the
     * side of where it sat, {@code y} absolute (above the ground): it falls next to (or inside) the
     * mount it left, which pushes it when their boxes overlap.
     */
    private static void dismountAbove(Scenario sc, int t, double dx, double y) {
        addEvent(sc, t, new Ext.Ride(MOUNT, new int[0]));
        addEvent(sc, t, new Scenario.Teleport(dx, y, 0.0, 0.0F, 0.0F, REL_XZ | 8 | 16, 0, 0, 0));
    }

    static List<Scenario> labCases() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        // A: dismount by a server teleport above the ground, next to / inside the mount.
        double[][] offsets = {{0.5, 64.4}, {1.3, 65.2}};
        String[] kinds = {"strider", "horse", "pig", "camel"};
        for (int k = 0; k < kinds.length; k++) {
            for (int o = 0; o < offsets.length; o++) {
                String kind = kinds[k];
                Scenario sc = flat(kind + "_dismount_above_" + o).desc("the server takes the player off a " + kind
                        + " and teleports it " + offsets[o][0] + " to the side, at y " + offsets[o][1]
                        + ": it falls next to the mount, which pushes it").spawn(0.5, 64, 0.5, 0, 0).run(3, 0)
                        .run(12, kind.equals("horse") || kind.equals("camel") ? FORWARD : 0, 20.0F * o, 0).run(25, o % 2 == 0 ? 0 : FORWARD)
                        .run(10, LEFT, 90, 0);
                if (kind.equals("strider") || kind.equals("pig")) {
                    MountsSteer.steer(sc, kind, 0.5, 64, 0.5, kind.equals("pig") ? MountsSteer.CARROT : MountsSteer.FUNGUS);
                } else if (kind.equals("camel")) {
                    addEvent(sc, 0, new MountsCamel.GameTime(MountsCamel.START));
                    Mounts.mount(sc, kind, 0.5, 64, 0.5, 0.0F, true);
                } else {
                    Mounts.mount(sc, kind, 0.5, 64, 0.5, 0.0F, true, "movement_speed", 0.3);
                }
                dismountAbove(sc, 15, offsets[o][0], offsets[o][1]);
                l.add(sc);
            }
        }
        // A on lava: the lab's strider scene (a one-deep lava pool on the ground), off above the lava.
        Scenario sl = new Scenario("strider_dismount_above_lava").fill(-32, 62, -32, 32, 62, 32, s("dirt"), 0)
                .fill(-32, 63, -32, 32, 63, 32, s("grass_block"), 0).fill(-14, 63, -13, 0, 63, 0, s("lava"), 0)
                .desc("a strider on a one-deep lava pool: the server takes the player off above the lava next to it")
                .spawn(-3.5, 64, -2.5, 0, 0).run(3, 0).run(10, 0, 180, 0).run(30, 0);
        MountsSteer.steer(sl, "strider", -3.5, 64, -2.5, MountsSteer.FUNGUS);
        dismountAbove(sl, 13, 0.7, 64.3);
        l.add(sl);
        // B: the lab's strider square: a one-deep lava pool on the ground, grass around it (a step
        // of 0.5 from the lava's standing height), a boost per side, turns of 90 degrees.
        for (int v = 0; v < 2; v++) {
            Scenario sq = new Scenario("strider_square_shore_" + v).fill(-32, 62, -32, 32, 62, 32, s("dirt"), 0)
                    .fill(-32, 63, -32, 32, 63, 32, s("grass_block"), 0).fill(-14, 63, -13, 0, 63, 0, s("lava"), 0)
                    .desc("the lab's strider course: a square over a one-deep lava pool and the grass around it, "
                            + "a boost per side (variant " + v + ")").spawn(-4.5, 64, -3.5, 0, 0).run(3, 0);
            float yaw = 180.0F + 25.0F * v;
            int side = 30 + 6 * v;
            for (int i = 0; i < 4; i++) {
                sq.run(side, 0, yaw, 0);
                yaw -= 90.0F;
            }
            sq.run(10, 0, yaw, 0);
            MountsSteer.steer(sq, "strider", -4.5, 64, -3.5, MountsSteer.FUNGUS);
            if (v % 2 == 0) {
                for (int i = 0; i < 4; i++) {
                    addEvent(sq, 3 + i * side + 2, new MountsSteer.Boost(MOUNT, 140 + 61 * ((i + v) % 5)));
                }
            }
            l.add(sq);
        }
        // C: boarding with the rider's yaw more than 180 degrees from the mount's (every kind);
        // the nautilus also after the player walked into its pool.
        String[] all = {"horse", "camel", "pig", "strider", "happy_ghast", "nautilus"};
        float[][] yaws = {{106.875F, -174.0F}, {300.0F, -40.0F}};
        for (String kind : all) {
            for (int y = 0; y < (kind.equals("nautilus") ? 2 : 1); y++) {
                float my = yaws[y][0], py = yaws[y][1];
                boolean water = kind.equals("nautilus");
                Scenario sc = water
                        ? flat(kind + "_board_yaw_" + y).fill(-12, 58, -12, 12, 58, 12, s("stone"), 0).fill(-12, 59, -12, 12, 63, 12, s("water"), 0)
                        : flat(kind + "_board_yaw_" + y);
                sc.desc("board a " + kind + " with yaw " + my + " while looking at " + py + ", then ride on")
                        .spawn(water ? -3.5 : 0.5, water ? 63 : 64, 0.5, py, 0);
                if (water) {
                    // Walk into the pool first.
                    sc.run(12, FORWARD, py, 0).run(4, 0, py, 0);
                } else {
                    sc.run(4, 0, py, 0);
                }
                sc.run(30, kind.equals("pig") || kind.equals("strider") ? 0 : FORWARD, py, 0).run(10, FORWARD, py + 30, 10);
                int board = water ? 16 : 4;
                double mx = water ? 0.5 : 0.5, myy = water ? 60 : 64, mz = 0.5;
                Ext.Setup st = entities(sc);
                st.entities.add(new Ext.Spawn(MOUNT, kind, mx, kind.equals("happy_ghast") ? 64 : myy, mz, my));
                switch (kind) {
                    case "happy_ghast" -> addEvent(sc, 0, new Mounts.Equip(MOUNT, "body", "white_harness"));
                    case "nautilus" -> {
                        addEvent(sc, 0, new MountsFly.TameFlags(MOUNT, MountsFly.TAME));
                        addEvent(sc, 0, new Mounts.Equip(MOUNT, "saddle", "saddle"));
                    }
                    default -> addEvent(sc, 0, new Mounts.Equip(MOUNT, "saddle", "saddle"));
                }
                if (kind.equals("camel")) {
                    addEvent(sc, 0, new MountsCamel.GameTime(MountsCamel.START));
                }
                if (kind.equals("pig") || kind.equals("strider")) {
                    addEvent(sc, 0, new Mounts.Hand(kind.equals("pig") ? MountsSteer.CARROT : MountsSteer.FUNGUS));
                }
                addEvent(sc, board, new Ext.Ride(MOUNT, new int[] {ME}));
                l.add(sc);
            }
        }
        return l;
    }

    /**
     * Steered while interpolating ({@code mounts_board_moving.jsonl.gz}, replayed through the
     * engine only: the interpolation is the entity tracker's): boarding a nautilus, horse or camel
     * the server is still moving, taking the reins of a camel moving under the player in the back
     * seat, a teleport-entity of the mount the player steers.
     */
    static List<Scenario> movingCases() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        for (int v = 0; v < 2; v++) {
            Scenario sc = flat("nautilus_board_moving_" + v).fill(-12, 58, -12, 12, 58, 12, s("stone"), 0)
                    .fill(-12, 59, -12, 12, 63, 12, s("water"), 0).desc("probe: board a nautilus the server moves")
                    .spawn(-3.5, 63, 0.5, -174.0F, 0).run(12, FORWARD, -174.0F, 0).run(4, 0, -174.0F, 0).run(30, FORWARD, -174.0F, 0);
            Ext.Setup st = entities(sc);
            st.entities.add(new Ext.Spawn(MOUNT, "nautilus", 0.5, 60, 0.5, 106.875F));
            addEvent(sc, 0, new MountsFly.TameFlags(MOUNT, MountsFly.TAME));
            addEvent(sc, 0, new Mounts.Equip(MOUNT, "saddle", "saddle"));
            for (int t = 8; t <= 16; t += 2) {
                addEvent(sc, t, new Ext.Move(MOUNT, 0.5 + 0.1 * (t - 8), 60, 0.5, 106.875F + (v == 0 ? 10 : -40) * (t - 6) / 2.0F, false));
            }
            addEvent(sc, 16, new Ext.Ride(MOUNT, new int[] {ME}));
            l.add(sc);
        }
        for (String kind : new String[] {"horse", "camel"}) {
            Scenario sc = flat(kind + "_board_moving").desc("board a " + kind + " the server moves and turns")
                    .spawn(-2.5, 64, 0.5, 150.0F, 0).run(14, 0, 150.0F, 0).run(30, FORWARD, 150.0F, 0);
            Ext.Setup st = entities(sc);
            st.entities.add(new Ext.Spawn(MOUNT, kind, 0.5, 64, 0.5, -60.0F));
            addEvent(sc, 0, new Mounts.Equip(MOUNT, "saddle", "saddle"));
            if (kind.equals("camel")) {
                addEvent(sc, 0, new MountsCamel.GameTime(MountsCamel.START));
            }
            walk(sc, MOUNT, 5, 14, 3, 0.5, 64, 0.5, -60.0F, 0.3, -25.0F);
            addEvent(sc, 13, new Ext.Ride(MOUNT, new int[] {ME}));
            l.add(sc);
        }
        Scenario hand = camel(flat("camel_hand_over_moving").desc("the one in front leaves while the server still moves the camel: "
                + "the player steers it on from the interpolation").spawn(0.5, 64, 0.5, 0, 0).run(20, 0).run(30, FORWARD, 30.0F, 0),
                "camel", true, 0.0F, OTHER, ME);
        walk(hand, MOUNT, 3, 20, 3, 0.5, 64, 0.5, 0.0F, 0.3, 40.0F);
        addEvent(hand, 19, new Ext.Ride(MOUNT, new int[] {ME}));
        l.add(hand);
        Scenario tp = Mounts.mount(flat("horse_teleport_steered").desc("teleport-entity packets of the horse the player steers "
                + "(interpolated while it walks)").spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(40, FORWARD), "horse", 0.5, 64, 0.5, 0.0F, true,
                "movement_speed", 0.25);
        addEvent(tp, 12, new Ext.Move(MOUNT, 0.5, 64, 4.0, 30.0F, true));
        addEvent(tp, 25, new Ext.Move(MOUNT, 2.0, 64, 6.0, -45.0F, true));
        l.add(tp);
        Scenario bm = pond("boat_board_moving").desc("board a boat the server moves and turns; paddle on")
                .spawn(-2.5, 63, 0.5, 150.0F, 0).run(14, 0, 150.0F, 0).run(30, FORWARD | LEFT, 150.0F, 0);
        entities(bm).entities.add(new Ext.Spawn(MOUNT, "oak_boat", 0.5, 62.6, 0.5, -60.0F));
        walk(bm, MOUNT, 5, 14, 3, 0.5, 62.6, 0.5, -60.0F, 0.3, -25.0F);
        addEvent(bm, 13, new Ext.Ride(MOUNT, new int[] {ME}));
        l.add(bm);
        Scenario bh = boat(pond("boat_hand_over_moving").desc("the one in front leaves while the server still moves the boat")
                .spawn(0.5, 63, 0.5, 0, 0).run(20, 0).run(30, FORWARD, 30.0F, 0), "oak_boat", 0.0F, OTHER, ME);
        walk(bh, MOUNT, 3, 20, 3, 0.5, 62.6, 0.5, 0.0F, 0.3, 40.0F);
        addEvent(bh, 19, new Ext.Ride(MOUNT, new int[] {ME}));
        l.add(bh);
        Scenario bt = boat(pond("boat_teleport_steered").desc("teleport-entity packets of the boat the player paddles")
                .spawn(0.5, 63, 0.5, 0, 0).run(5, 0).run(40, FORWARD), "oak_boat", 0.0F, ME);
        addEvent(bt, 12, new Ext.Move(MOUNT, 0.5, 62.6, 4.0, 30.0F, false));
        addEvent(bt, 25, new Ext.Move(MOUNT, 2.0, 62.6, 6.0, -45.0F, false));
        l.add(bt);
        return l;
    }

    /** Takes out the boarding the helper put into tick 0. */
    private static void removeRide(Scenario sc) {
        Scenario.Tick tk = sc.ticks.get(0);
        List<Scenario.Event> events = new ArrayList<>(tk.events());
        events.removeIf(e -> e instanceof Ext.Ride);
        sc.ticks.set(0, new Scenario.Tick(tk.keys(), tk.yaw(), tk.pitch(), List.copyOf(events)));
    }

    // ---- golden files and commands ------------------------------------------------------------------

    static final long GOLDEN_SEED = 1;
    static final int GOLDEN_COUNT = 4;
    static final int GOLDEN_TICKS = 60;

    static List<Scenario> seatGolden() {
        List<Scenario> l = new ArrayList<>(camelCases());
        for (int i = 0; i < GOLDEN_COUNT; i++) {
            l.add(camelFuzz(GOLDEN_SEED, i, GOLDEN_TICKS));
        }
        return l;
    }

    static List<Scenario> boatGolden() {
        List<Scenario> l = new ArrayList<>(boatCases());
        for (int i = 0; i < GOLDEN_COUNT; i++) {
            l.add(boatFuzz(GOLDEN_SEED, i, GOLDEN_TICKS));
        }
        return l;
    }

    static List<Scenario> golden() {
        List<Scenario> l = new ArrayList<>(seatGolden());
        l.addAll(boatGolden());
        l.addAll(boardCases());
        l.addAll(labCases());
        l.addAll(movingCases());
        return l;
    }

    static void writeGolden(Path dir) throws IOException {
        Io.write(dir.resolve("mounts_seat.jsonl.gz"), sink -> Main.runAll(seatGolden(), sink));
        Io.write(dir.resolve("boats_seat.jsonl.gz"), sink -> Main.runAll(boatGolden(), sink));
        Io.write(dir.resolve("mounts_board.jsonl.gz"), sink -> Main.runAll(boardCases(), sink));
        Io.write(dir.resolve("mounts_lab.jsonl.gz"), sink -> Main.runAll(labCases(), sink));
        Io.write(dir.resolve("mounts_board_moving.jsonl.gz"), sink -> Main.runAll(movingCases(), sink));
    }

    static boolean command(String cmd, Io.Args a, Path golden) throws IOException {
        switch (cmd) {
            case "mounts-seat" -> {
                Io.bestCompression = true;
                Io.write(a.path("--out", golden.resolve("mounts_seat.jsonl.gz")), sink -> Main.runAll(seatGolden(), sink));
            }
            case "boats-seat" -> {
                Io.bestCompression = true;
                Io.write(a.path("--out", golden.resolve("boats_seat.jsonl.gz")), sink -> Main.runAll(boatGolden(), sink));
            }
            case "mounts-board" -> {
                Io.bestCompression = true;
                Io.write(a.path("--out", golden.resolve("mounts_board.jsonl.gz")), sink -> Main.runAll(boardCases(), sink));
            }
            case "mounts-lab" -> {
                Io.bestCompression = true;
                Io.write(a.path("--out", golden.resolve("mounts_lab.jsonl.gz")), sink -> Main.runAll(labCases(), sink));
            }
            case "mounts-board-moving" -> {
                Io.bestCompression = true;
                Io.write(a.path("--out", golden.resolve("mounts_board_moving.jsonl.gz")), sink -> Main.runAll(movingCases(), sink));
            }
            case "mounts-seat-fuzz", "boats-seat-fuzz" -> {
                boolean boats = cmd.startsWith("boats");
                long seed = a.lng("--seed", 1);
                int count = (int) a.lng("--count", 100);
                int ticks = (int) a.lng("--ticks", 120);
                String dir = boats ? "fuzz-boats-seat" : "fuzz-mounts-seat";
                Path out = a.path("--out", Path.of("cache", Main.VERSION, dir, (boats ? "boats_seat_s" : "mounts_seat_s") + seed + ".jsonl.gz"));
                Io.write(out, sink -> {
                    for (int i = 0; i < count; i++) {
                        Main.run(boats ? boatFuzz(seed, i, ticks) : camelFuzz(seed, i, ticks), sink);
                    }
                });
            }
            default -> {
                return false;
            }
        }
        return true;
    }
}
