package ghast.oracle.v1_16_5;

import ghast.oracle.Scenario;

import java.util.ArrayList;
import java.util.List;

import static ghast.oracle.Scenario.BACK;
import static ghast.oracle.Scenario.FORWARD;
import static ghast.oracle.Scenario.JUMP;
import static ghast.oracle.Scenario.LEFT;

/**
 * Vehicles in the blocks that act on an entity inside them (added for ghast 0.5.x, appended to the
 * mount and boat golden files): cobwebs and sweet berry bushes (the movement multiplier of the next
 * move), bubble columns pushing a mount or a boat below the column's top, a horse in ladder, vine and
 * twisting vine columns (climbing), and vehicles landing on a bed.
 */
final class RideBlocks {
    private RideBlocks() {}

    private static int s(String spec) {
        return States.id(spec);
    }

    private static Scenario flat(String name) {
        return new Scenario(name).fill(-24, 63, -24, 24, 63, 24, s("stone"), 0);
    }

    private static Scenario pond(String name) {
        return new Scenario(name).fill(-24, 58, -24, 24, 58, 24, s("stone"), 0).fill(-24, 59, -24, 24, 62, 24, s("water"), 0);
    }

    private static Mounts.Setup horse(Scenario sc, double y) {
        Mounts.Setup m = Mounts.mount(sc, "horse", 0.5, y, 0.5, 0.0F);
        m.speed = 0.3;
        m.jump = 0.8;
        return m;
    }

    /** Mount cases (appended to {@code mounts.jsonl.gz}). */
    static List<Scenario> mounts() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        l.add(scene(flat("horse_cobweb").desc("ride a horse into cobwebs, jump in them, ride out")
                .fill(-3, 64, 5, 3, 65, 7, s("cobweb"), 0)
                .spawn(0.5, 65, 0.5, 0, 0).run(3, 0).run(40, FORWARD).run(10, FORWARD | JUMP).run(30, FORWARD).run(10, 0), 64));
        l.add(scene(flat("horse_berry_bush").desc("ride a horse through ripe sweet berry bushes (slowed while inside)")
                .fill(-3, 64, 5, 3, 64, 9, s("sweet_berry_bush[age=3]"), 0)
                .spawn(0.5, 65, 0.5, 0, 0).run(3, 0).run(40, FORWARD).run(10, FORWARD | JUMP).run(30, FORWARD), 64));
        l.add(scene(flat("horse_vine_wall").desc("ride a horse into a wall with vines: it climbs; stop, sink slowly; back off")
                .fill(-4, 64, 8, 4, 74, 8, s("stone"), 0).fill(-4, 64, 7, 4, 74, 7, s("vine[south=true]"), 0)
                .spawn(0.5, 65, 0.5, 0, 0).run(3, 0).run(60, FORWARD).run(25, 0).run(10, BACK).run(20, 0), 64));
        l.add(scene(flat("horse_ladder_wall").desc("ride a horse into a wall of ladders: it climbs; then sideways and off the top")
                .fill(-4, 64, 8, 4, 69, 8, s("stone"), 0).fill(-4, 64, 7, 4, 69, 7, s("ladder[facing=north]"), 0)
                .spawn(0.5, 65, 0.5, 0, 0).run(3, 0).run(50, FORWARD).run(20, FORWARD | LEFT).run(20, 0), 64));
        l.add(scene(flat("horse_twisting_vines_fall").desc("a horse falls into a column of twisting vines (the fall is capped) and walks in it")
                .fill(-3, 64, -3, 3, 69, 3, s("twisting_vines_plant"), 0)
                .spawn(0.5, 73, 0.5, 0, 0).run(40, 0).run(20, FORWARD).run(20, 0), 72));
        Scenario up = new Scenario("horse_bubble_up").fill(-24, 63, -24, 24, 63, 24, s("stone"), 0)
                .fill(-6, 59, 3, 6, 59, 18, s("stone"), 0).fill(-6, 60, 3, 6, 63, 18, s("water"), 0)
                .fill(-2, 60, 7, 2, 63, 10, s("bubble_column[drag=false]"), 0)
                .desc("ride into a pool with an upward bubble column (pushed up below the top, launched at the top)");
        l.add(scene(up.spawn(0.5, 65, 0.5, 0, 0).run(3, 0).run(60, FORWARD).run(30, 0).run(20, FORWARD), 64));
        Scenario down = new Scenario("horse_bubble_down").fill(-24, 63, -24, 24, 63, 24, s("stone"), 0)
                .fill(-6, 57, 3, 6, 57, 18, s("stone"), 0).fill(-6, 58, 3, 6, 63, 18, s("water"), 0)
                .fill(-2, 58, 7, 2, 63, 10, s("bubble_column[drag=true]"), 0)
                .desc("ride into a pool with a downward bubble column (pulled down), jump out of it");
        l.add(scene(down.spawn(0.5, 65, 0.5, 0, 0).run(3, 0).run(45, FORWARD).run(30, 0).run(30, FORWARD | JUMP), 64));
        Scenario bed = flat("horse_bed_drop").desc("a horse falls onto beds (it bounces) and rides over them")
                .fill(-2, 64, -2, 2, 64, 2, s("red_bed[part=foot,facing=south]"), 0);
        l.add(scene(bed.spawn(0.5, 71, 0.5, 0, 0).run(40, 0).run(20, FORWARD), 70));
        Scenario pig = flat("pig_berry_cobweb").desc("a steered pig walks through sweet berry bushes and cobwebs")
                .fill(-3, 64, 5, 3, 64, 7, s("sweet_berry_bush[age=2]"), 0).fill(-3, 64, 11, 3, 64, 12, s("cobweb"), 0)
                .spawn(0.5, 65, 0.5, 0, 0).run(3, 0).run(110, 0);
        Mounts.Setup m = Mounts.mount(pig, "pig", 0.5, 64, 0.5, 0.0F);
        m.hand = "carrot_on_a_stick";
        l.add(pig);
        // Horses never climb (HorseBaseEntity.isClimbing); a steered pig does.
        Scenario vines = flat("pig_vine_wall").desc("a steered pig walks into a wall of vines: it climbs; a ladder column beside it")
                .fill(-4, 64, 8, 4, 72, 8, s("stone"), 0).fill(-4, 64, 7, 0, 72, 7, s("vine[south=true]"), 0)
                .fill(1, 64, 7, 4, 72, 7, s("ladder[facing=north]"), 0)
                .spawn(0.5, 65, 0.5, 0, 0).run(3, 0).run(60, 0).run(20, 0, 60, 0).run(20, 0, -30, 0);
        m = Mounts.mount(vines, "pig", 0.5, 64, 0.5, 0.0F);
        m.hand = "carrot_on_a_stick";
        l.add(vines);
        Scenario deep = new Scenario("horse_bubble_down_deep").fill(-24, 63, -24, 24, 63, 24, s("stone"), 0)
                .fill(-6, 53, -6, 6, 53, 6, s("stone"), 0).fill(-6, 54, -6, 6, 63, 6, s("water"), 0)
                .fill(-2, 54, -2, 2, 63, 2, s("bubble_column[drag=true]"), 0)
                .desc("a horse in the middle of a deep downward bubble column: pulled down below the top, then ridden out");
        l.add(scene(deep.spawn(0.5, 60, 0.5, 0, 0).run(30, 0).run(40, FORWARD | JUMP), 58));
        return l;
    }

    private static Scenario scene(Scenario sc, double y) {
        horse(sc, y);
        return sc;
    }

    /** Boat cases (appended to {@code boats.jsonl.gz}). */
    static List<Scenario> boats() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        l.add(Ext.boat(flat("boat_cobweb_land").desc("paddle a boat on land into cobwebs and through them")
                .fill(-3, 64, 4, 3, 64, 6, s("cobweb"), 0)
                .spawn(0.5, 64.5, 0.5, 0, 0).run(3, 0).run(60, FORWARD).run(10, 0), 0.5, 64, 0.5, 0.0F));
        l.add(Ext.boat(pond("boat_cobweb_water").desc("paddle a boat on water into cobwebs above the surface")
                .fill(-3, 63, 4, 3, 63, 6, s("cobweb"), 0)
                .spawn(0.5, 63, 0.5, 0, 0).run(3, 0).run(60, FORWARD).run(20, BACK), 0.5, 62.6, 0.5, 0.0F));
        l.add(Ext.boat(flat("boat_cobweb_fall").desc("a boat falls into a stack of cobwebs")
                .fill(-2, 64, -2, 2, 66, 2, s("cobweb"), 0)
                .spawn(0.5, 71, 0.5, 0, 0).run(60, 0), 0.5, 70, 0.5, 0.0F));
        l.add(Ext.boat(flat("boat_berry_bush").desc("paddle a boat on land through sweet berry bushes (not living: no slowdown)")
                .fill(-3, 64, 4, 3, 64, 7, s("sweet_berry_bush[age=3]"), 0)
                .spawn(0.5, 64.5, 0.5, 0, 0).run(3, 0).run(50, FORWARD), 0.5, 64, 0.5, 0.0F));
        l.add(Ext.boat(flat("boat_bed_drop").desc("a boat falls onto beds (it bounces), then paddles over them")
                .fill(-2, 64, -2, 2, 64, 2, s("red_bed[part=head,facing=north]"), 0)
                .spawn(0.5, 71, 0.5, 0, 0).run(40, 0).run(20, FORWARD), 0.5, 70, 0.5, 0.0F));
        Scenario under = pond("boat_bubble_under_roof").fill(-24, 63, -24, 24, 64, 24, s("water"), 0)
                .fill(-24, 65, -24, 24, 65, 24, s("glass"), 0)
                .fill(-1, 59, 3, 1, 64, 5, s("bubble_column[drag=false]"), 0)
                .fill(-1, 59, 9, 1, 64, 11, s("bubble_column[drag=true]"), 0)
                .desc("a boat under a water roof paddles through an upward and a downward bubble column");
        l.add(Ext.boat(under.spawn(0.5, 62, 0.5, 0, 0).run(100, FORWARD), 0.5, 61.5, 0.5, 0.0F));
        Scenario top = pond("boat_bubble_surface").fill(-1, 59, 3, 1, 62, 5, s("bubble_column[drag=false]"), 0)
                .fill(-1, 59, 9, 1, 62, 11, s("bubble_column[drag=true]"), 0)
                .desc("a boat on the surface paddles over the tops of an upward and a downward bubble column");
        l.add(Ext.boat(top.spawn(0.5, 63, 0.5, 0, 0).run(3, 0).run(60, FORWARD).run(20, 0), 0.5, 62.6, 0.5, 0.0F));
        Scenario drop = new Scenario("boat_bubble_drop").fill(-24, 54, -24, 24, 54, 24, s("stone"), 0)
                .fill(-24, 55, -24, 24, 62, 24, s("water"), 0).fill(-1, 55, -1, 1, 62, 1, s("bubble_column[drag=true]"), 0)
                .desc("a boat dropped from above into a downward bubble column (pulled under while sinking in)");
        l.add(Ext.boat(drop.spawn(0.5, 68, 0.5, 0, 0).run(60, 0), 0.5, 66, 0.5, 0.0F));
        return l;
    }
}
