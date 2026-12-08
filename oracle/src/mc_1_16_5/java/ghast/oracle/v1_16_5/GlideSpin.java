package ghast.oracle.v1_16_5;

import ghast.oracle.Scenario;

import java.util.ArrayList;
import java.util.List;

import static ghast.oracle.Scenario.FORWARD;
import static ghast.oracle.Scenario.JUMP;
import static ghast.oracle.Scenario.USE;

/**
 * Riptide and elytra gliding together (added for ghast 0.5.x, appended to {@code elytra.jsonl.gz}):
 * an elytra in the chest slot and a riptide trident in the hand, in the rain or over water. Both
 * gliding and the spin attack are 0.6 x 0.6 poses; a change between the two (gliding ends while the
 * server's spin flag is still set, or the player starts gliding during a spin) is a pose change that
 * rebuilds the box from its minimum corner.
 */
final class GlideSpin {
    private GlideSpin() {}

    private static int s(String spec) {
        return States.id(spec);
    }

    private static void addEvent(Scenario sc, int tick, Scenario.Event e) {
        Scenario.Tick tk = sc.ticks.get(tick);
        List<Scenario.Event> events = new ArrayList<>(tk.events());
        events.add(e);
        sc.ticks.set(tick, new Scenario.Tick(tk.keys(), tk.yaw(), tk.pitch(), List.copyOf(events)));
    }

    /** Elytra on, a riptide trident of {@code level} in the hand, rain if {@code rain}. */
    private static Scenario both(String name, int level, boolean rain) {
        Scenario sc = new Scenario(name).fill(-24, 63, -24, 24, 63, 24, s("stone"), 0);
        Ext.Setup st = Ext.setup(sc);
        st.glide = true;
        st.withEntities = true;
        st.chest = "elytra";
        st.hand = "trident";
        st.riptide = level;
        st.raining = rain;
        return sc;
    }

    static List<Scenario> cases() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();

        Scenario mid = both("glide_riptide_mid_glide", 3, true)
                .desc("rain: glide, charge the trident mid-glide and release; the server's spin flag; gliding ends under the spin")
                .spawn(0.5, 110, 0.5, 0, 0).run(3, 0).run(1, JUMP).run(8, 0, 0, 10).run(12, USE, 0, 10).run(40, 0, 0, 15);
        addEvent(mid, 25, new Ext.LivingFlags(4, 0));
        addEvent(mid, 31, new Ext.SharedFlags(0, Ext.FF));
        addEvent(mid, 44, new Ext.LivingFlags(0, 4));
        l.add(mid);

        Scenario then = both("glide_after_riptide_launch", 2, true)
                .desc("rain: a riptide launch from the ground, the spin flag, then jump in the air: gliding starts during the spin")
                .spawn(0.5, 64, 0.5, 0, -60).run(3, 0).run(12, USE).run(3, 0).run(1, JUMP).run(40, FORWARD, 0, 5);
        addEvent(then, 16, new Ext.LivingFlags(4, 0));
        addEvent(then, 32, new Ext.LivingFlags(0, 4));
        addEvent(then, 50, new Ext.SharedFlags(0, Ext.FF));
        l.add(then);

        Scenario both = both("glide_spin_flags_together", 1, true)
                .desc("rain: the server's spin flag set while gliding (no launch), cleared, set again; the glide flag cleared in between")
                .spawn(0.5, 100, 0.5, 30, 0).run(3, 0).run(1, JUMP).run(50, 0, 30, 20);
        addEvent(both, 8, new Ext.LivingFlags(4, 0));
        addEvent(both, 14, new Ext.LivingFlags(0, 4));
        addEvent(both, 20, new Ext.LivingFlags(4, 0));
        addEvent(both, 26, new Ext.SharedFlags(0, Ext.FF));
        addEvent(both, 30, new Ext.SharedFlags(Ext.FF, 0));
        addEvent(both, 40, new Ext.LivingFlags(0, 4));
        l.add(both);

        Scenario water = both("glide_riptide_over_water", 3, false)
                .fill(-24, 56, 6, 24, 62, 40, s("air"), 0).fill(-24, 56, 6, 24, 56, 40, s("stone"), 0)
                .fill(-24, 57, 6, 24, 63, 40, s("water"), 0)
                .desc("no rain: glide down into a pool, charge in the water, launch out while the glide flag is still set")
                .spawn(0.5, 75, 0.5, 0, 0).run(3, 0).run(1, JUMP).run(25, 0, 0, 35).run(12, USE, 0, -50).run(30, 0, 0, -10);
        addEvent(water, 42, new Ext.LivingFlags(4, 0));
        addEvent(water, 50, new Ext.SharedFlags(0, Ext.FF));
        addEvent(water, 60, new Ext.LivingFlags(0, 4));
        l.add(water);
        return l;
    }
}
