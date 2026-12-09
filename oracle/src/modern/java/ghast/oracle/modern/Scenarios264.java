package ghast.oracle.modern;

import ghast.oracle.Scenario;

import java.util.ArrayList;
import java.util.List;

import static ghast.oracle.Scenario.BACK;
import static ghast.oracle.Scenario.FORWARD;
import static ghast.oracle.Scenario.JUMP;
import static ghast.oracle.Scenario.LEFT;
import static ghast.oracle.Scenario.SNEAK;
import static ghast.oracle.Scenario.SPRINT;

/**
 * Scenarios for what 26.4 changed or added around movement (appended to {@link Scenarios#all()} only on
 * versions that have the 26.4 blocks, so older versions' sets stay as they were):
 * <ul>
 * <li>the new ice blocks: brittle ice (slippery like ice; a server cracks it under a living entity and
 * breaks it at age 3, which the client sees as block updates), packed ice bricks / snow bricks /
 * chiseled packed ice (not slippery), icicles and ice crystals (collision shapes);</li>
 * <li>the Freezing effect, which reaches the client only as the server's {@code powder_snow} movement
 * speed modifier (the client has no Freezing code of its own; 26.4's server keeps the modifier while
 * frozen even in the air);</li>
 * <li>the fluid rework: one fluid type per liquid, the currents of all touched liquids summed before the
 * minimum-push rule ({@code EntityFluidInteraction.applyCurrentsTo}), the jump out of a liquid only while
 * jumping / swimming ({@code LivingEntity.jumpOutOfFluid}), fall distance scaled by the touched liquid's
 * multiplier once per tick ({@code Entity.updateFallDistanceAndCheckFallDamage}) and reset by
 * {@code #fall_damage_resetting} blocks whose shape the feet path crosses ({@code Entity.onInsideBlock}).</li>
 * </ul>
 */
final class Scenarios264 {
    private Scenarios264() {}

    private static int s(String spec) {
        return States.id(spec);
    }

    private static Scenario flat(String name) {
        return new Scenario(name).fill(-16, 63, -16, 16, 63, 16, s("stone"), 0);
    }

    private static void addEvent(Scenario sc, int tick, Scenario.Event e) {
        Scenario.Tick tk = sc.ticks.get(tick);
        List<Scenario.Event> events = new ArrayList<>(tk.events());
        events.add(e);
        sc.ticks.set(tick, new Scenario.Tick(tk.keys(), tk.yaw(), tk.pitch(), List.copyOf(events)));
    }

    /** The server's block updates for the inclusive box (each cell one block_update). */
    private static void blocks(Scenario sc, int tick, int x0, int y0, int z0, int x1, int y1, int z1, String spec) {
        for (int x = x0; x <= x1; x++) {
            for (int y = y0; y <= y1; y++) {
                for (int z = z0; z <= z1; z++) {
                    addEvent(sc, tick, new Pistons.BlockChange(x, y, z, s(spec)));
                }
            }
        }
    }

    /** The movement speed attribute as a 26.4 server sends it for {@code ticksFrozen} frozen ticks. */
    private static Scenario.Attribute frozen(int ticksFrozen) {
        List<Scenario.AttributeModifierSpec> mods = new ArrayList<>();
        if (ticksFrozen > 0) {
            // LivingEntity.updateFrozenEffectMovementSpeedPenalty: -0.05 * percent frozen (140 ticks to freeze)
            float percent = Math.min(ticksFrozen, 140) / 140.0F;
            mods.add(new Scenario.AttributeModifierSpec("minecraft:movement_speed", "minecraft:powder_snow", -0.05F * percent, 0));
        }
        return new Scenario.Attribute("minecraft:movement_speed", 0.1, mods);
    }

    static void add(List<Scenario> l) {
        if (!Reg.hasBlock("brittle_ice")) {
            return;
        }

        // ---- brittle ice -----------------------------------------------------------------------------
        l.add(flat("brittle_ice_sprint_stop")
                .fill(-3, 63, 0, 3, 63, 5, s("brittle_ice[age=0]"), 0)
                .fill(-3, 63, 6, 3, 63, 11, s("brittle_ice[age=1]"), 0)
                .fill(-3, 63, 12, 3, 63, 17, s("brittle_ice[age=2]"), 0)
                .fill(-3, 63, 18, 3, 63, 24, s("brittle_ice[age=3]"), 0)
                .desc("sprint over brittle ice of every age (slippery like ice), stop and slide, jump")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(25, FORWARD | SPRINT).run(20, 0).run(10, FORWARD | JUMP).run(15, 0));
        Scenario cracks = new Scenario("brittle_ice_breaks").fill(-6, 60, -6, 6, 60, 6, s("stone"), 0)
                .fill(-2, 64, -2, 2, 64, 2, s("brittle_ice[age=0]"), 0)
                .desc("stand on brittle ice while the server cracks it (age 1..3) and breaks it to air: the player falls 4 blocks")
                .spawn(0.5, 65, 0.5, 0, 0).run(60, 0);
        blocks(cracks, 8, -1, 64, -1, 1, 64, 1, "brittle_ice[age=1]");
        blocks(cracks, 16, -1, 64, -1, 1, 64, 1, "brittle_ice[age=2]");
        blocks(cracks, 24, -1, 64, -1, 1, 64, 1, "brittle_ice[age=3]");
        blocks(cracks, 32, -1, 64, -1, 1, 64, 1, "air");
        l.add(cracks);
        Scenario walkCrack = new Scenario("brittle_ice_breaks_walking").fill(-6, 59, -6, 6, 59, 30, s("stone"), 0)
                .fill(-1, 64, -1, 1, 64, 24, s("brittle_ice[age=2]"), 0)
                .desc("walk over brittle ice that breaks behind and then under the player")
                .spawn(0.5, 65, 0.5, 0, 0).run(2, 0).run(50, FORWARD);
        for (int i = 0; i < 12; i++) {
            blocks(walkCrack, 6 + 3 * i, -1, 64, 2 * i, 1, 64, 2 * i + 1, "air");
        }
        l.add(walkCrack);

        // ---- packed ice bricks, snow bricks, chiseled packed ice: not slippery ------------------------
        l.add(flat("ice_bricks_floors")
                .fill(-2, 63, 0, 2, 63, 4, s("packed_ice"), 0)
                .fill(-2, 63, 5, 2, 63, 9, s("packed_ice_bricks"), 0)
                .fill(-2, 63, 10, 2, 63, 14, s("snow_bricks"), 0)
                .fill(-2, 63, 15, 2, 63, 19, s("chiseled_packed_ice"), 0)
                .desc("sprint from packed ice onto packed ice bricks, snow bricks and chiseled packed ice, stop")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(18, FORWARD | SPRINT).run(12, 0).run(16, FORWARD | SPRINT).run(15, 0));
        l.add(flat("ice_bricks_shapes")
                .fill(-1, 64, 2, 1, 64, 2, s("packed_ice_brick_slab[type=bottom]"), 0)
                .fill(-1, 64, 3, 1, 64, 3, s("snow_brick_stairs[facing=south,half=bottom]"), 0)
                .fill(-1, 65, 4, 1, 65, 4, s("packed_ice_bricks"), 0)
                .fill(-1, 64, 4, 1, 64, 4, s("snow_bricks"), 0)
                .fill(-1, 64, 6, 1, 64, 6, s("snow_brick_wall"), 0)
                .fill(2, 64, 2, 2, 64, 6, s("packed_ice_brick_wall"), 0)
                .desc("walk up packed ice brick slabs and snow brick stairs, jump at the brick walls")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(25, FORWARD).run(15, FORWARD | JUMP).run(10, FORWARD | LEFT | JUMP));

        // ---- icicles and ice crystals (shapes) -------------------------------------------------------
        l.add(flat("icicles_walk")
                .block(0, 64, 2, s("icicle[vertical_direction=up,thickness=tip,attached=false]"), 0)
                .block(1, 64, 3, s("icicle[vertical_direction=up,thickness=frustum,attached=true]"), 0)
                .block(1, 65, 3, s("icicle[vertical_direction=up,thickness=tip,attached=false]"), 0)
                .block(0, 66, 4, s("icicle[vertical_direction=down,thickness=tip,attached=false]"), 0)
                .block(0, 67, 4, s("icicle[vertical_direction=down,thickness=base,attached=true]"), 0)
                .block(-1, 64, 5, s("icicle[vertical_direction=up,thickness=tip_merge,attached=false]"), 0)
                .desc("walk and jump through standing and hanging icicles")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(20, FORWARD).run(15, FORWARD | JUMP | LEFT).run(10, BACK));
        l.add(flat("ice_crystals")
                .block(0, 64, 3, s("ice_crystal[facing=up]"), 0)
                .block(1, 64, 3, s("ice_crystal[facing=north]"), 0)
                .block(-1, 64, 3, s("ice_crystal[facing=east]"), 0)
                .block(0, 66, 5, s("ice_crystal[facing=down]"), 0)
                .block(0, 64, 6, s("ice_crystal[facing=south,waterlogged=true]"), 0)
                .desc("walk into ice crystals of every facing, jump onto the upright one, walk under a hanging one")
                .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(15, FORWARD).run(10, FORWARD | JUMP).run(20, FORWARD).run(10, BACK | SNEAK));

        // ---- the Freezing effect (as the server sends it) ----------------------------------------------
        int freezing = Scenarios.eff("freezing");
        Scenario freeze = flat("freezing_effect").fill(-3, 63, 16, 3, 63, 90, s("stone"), 0)
                .desc("Freezing I: the server's frozen-ticks speed modifier grows while the player walks and jumps "
                        + "(26.4 keeps it in the air), then the effect ends and it thaws")
                .spawn(0.5, 64, 0.5, 0, 0).run(2, 0);
        freeze.event(FORWARD, new Scenario.Effects(List.<int[]>of(new int[] {freezing, 0})));
        freeze.run(70, FORWARD | JUMP).run(30, FORWARD | SPRINT).run(20, FORWARD | SPRINT | JUMP).run(65, FORWARD);
        // frozen ticks grow by 1 per tick while the effect lasts (attributes re-sent every 5 ticks) ...
        for (int t = 5; t <= 120; t += 5) {
            addEvent(freeze, t, frozen(t - 3));
        }
        // ... then the effect ends and they fall by 2 per tick down to 0 (the modifier is removed)
        addEvent(freeze, 121, new Scenario.Effects(List.of()));
        for (int k = 0; k <= 12; k++) {
            addEvent(freeze, 125 + 5 * k, frozen(Math.max(118 - 10 * k, 0)));
        }
        l.add(freeze);
        Scenario freezeIII = flat("freezing_effect_iii_fully_frozen")
                .desc("Freezing III on a fully frozen player (same rate as I: the amplifier does not change the client's speed)")
                .effect(freezing, 2).spawn(0.5, 64, 0.5, 0, 0);
        freezeIII.event(0, frozen(140));
        freezeIII.run(30, FORWARD | SPRINT | JUMP).run(10, BACK);
        l.add(freezeIII);

        // ---- fluids (26.4: one tracker per liquid, summed currents, jump-out gated) --------------------
        Scenario mixed = flat("water_lava_currents")
                .fill(-3, 64, -3, -1, 64, 3, s("water[level=3]"), 0)
                .fill(0, 64, -3, 2, 64, 3, s("lava[level=3]"), 0)
                .fill(-4, 64, -3, -4, 64, 3, s("water"), 0)
                .fill(3, 64, -3, 3, 64, 3, s("lava"), 0)
                .desc("stand across a water / lava edge: both currents summed, then the minimum push applied once");
        l.add(mixed.spawn(0.0, 64, 0.5, 0, 0).run(40, 0).run(20, LEFT).run(20, FORWARD | JUMP));
        Scenario shallow = flat("water_current_shallow")
                .fill(-3, 64, -1, 3, 64, 1, s("water[level=7]"), 0)
                .fill(-4, 64, -1, -4, 64, 1, s("water[level=6]"), 0)
                .desc("idle in the thinnest flowing water (current scaled by the fluid height, minimum push rule)");
        l.add(shallow.spawn(-2.3, 64, 0.5, 0, 0).run(60, 0));
        l.add(new Scenario("water_wall_no_jump").fill(-4, 59, -4, 4, 59, 8, s("stone"), 0)
                .fill(-4, 60, -4, 4, 62, 8, s("water"), 0)
                .fill(-4, 60, 5, 4, 63, 5, s("stone"), 0)
                .desc("swim into a wall at the water surface without jumping (26.4: no jump out), then jumping")
                .spawn(0.5, 61.6, 0.5, 0, 0).run(30, FORWARD).run(25, FORWARD | JUMP).run(15, 0));
        l.add(new Scenario("lava_wall_no_jump").fill(-4, 59, -4, 4, 59, 8, s("stone"), 0)
                .fill(-4, 60, -4, 4, 61, 8, s("lava"), 0)
                .fill(-4, 60, 4, 4, 62, 4, s("stone"), 0)
                .desc("walk into a wall in lava without jumping, then jumping out")
                .spawn(0.5, 60, 0.5, 0, 0).run(25, FORWARD).run(25, FORWARD | JUMP));
        l.add(new Scenario("fall_into_water").fill(-3, 55, -3, 3, 55, 3, s("stone"), 0)
                .fill(-3, 56, -3, 3, 57, 3, s("water"), 0)
                .desc("fall 12 blocks into 2-deep water (fall distance times the water multiplier 0)")
                .spawn(0.5, 70, 0.5, 0, 0).run(50, 0));
        l.add(new Scenario("fall_into_lava").fill(-3, 55, -3, 3, 55, 3, s("stone"), 0)
                .fill(-3, 56, -3, 3, 57, 3, s("lava"), 0)
                .desc("fall 12 blocks into 2-deep lava (fall distance halved each tick inside)")
                .spawn(0.5, 70, 0.5, 0, 0).run(50, 0));
        l.add(new Scenario("fall_through_flowing_water").fill(-3, 55, -3, 3, 55, 3, s("stone"), 0)
                .fill(-1, 56, -1, 1, 64, 1, s("water[level=8]"), 0)
                .desc("fall into a column of falling water (not a source)")
                .spawn(0.5, 75, 0.5, 0, 0).run(50, 0));
        l.add(new Scenario("fall_through_berry_bush").fill(-3, 55, -3, 3, 55, 3, s("stone"), 0)
                .block(0, 58, 0, s("sweet_berry_bush[age=1]"), 0)
                .desc("fall 14 blocks through a berry bush the feet path crosses (26.4: a crossed "
                        + "#fall_damage_resetting shape resets the fall distance, Entity.onInsideBlock)")
                .spawn(0.8, 70, 0.8, 0, 0).run(70, 0));
        l.add(new Scenario("fall_past_berry_bush_edge").fill(-3, 55, -3, 3, 55, 3, s("stone"), 0)
                .block(1, 58, 1, s("sweet_berry_bush[age=1]"), 0)
                .desc("fall 14 blocks past a berry bush the box clips but the feet path misses (stuck, no reset)")
                .spawn(0.8, 70, 0.8, 0, 0).run(70, 0));
    }
}
