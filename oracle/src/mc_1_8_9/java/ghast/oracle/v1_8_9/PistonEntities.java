package ghast.oracle.v1_8_9;

import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import io.netty.buffer.Unpooled;
import net.minecraft.util.PacketByteBuf;

import java.util.ArrayList;
import java.util.List;

import static ghast.oracle.Scenario.ATTACK;
import static ghast.oracle.Scenario.BACK;
import static ghast.oracle.Scenario.FORWARD;
import static ghast.oracle.Scenario.JUMP;
import static ghast.oracle.Scenario.LEFT;
import static ghast.oracle.Scenario.RIGHT;
import static ghast.oracle.Scenario.SNEAK;

/**
 * 1.8.9 pistons moving the other entities on the client (added for ghast 0.4.8): the client's moving
 * blocks push every entity in their area with the real {@code Entity.move} (its step height, the
 * blocks and the solid entities it meets, cobwebs), so a mob, another player or an armor stand is
 * drawn (and picked by the crosshair) where the client moved it until the server's next position
 * packet moves it on from there.
 *
 * <p>The cases are combat cases ({@link Combat}: spawns and moves of the other entities as wire packets
 * through the real handler, the crosshair and the attack key through the real key handling) with a
 * piston part ({@link Pistons}: block actions and updates through the real handler, the real
 * {@code PistonBlockEntity}). The tick records add {@code pistons.others}: every other entity's box,
 * ground and web state and its chunk entity section after the tick. Attack clicks show whether the
 * crosshair hits a moved entity (the attack packet) or misses it.
 *
 * <p>What is faked: nothing beyond the combat and piston harness parts. The server is the case: it
 * sends piston actions and moves the entities without knowing where the client pushed them.
 */
final class PistonEntities {
    private PistonEntities() {}

    static final int GOLDEN_FUZZ = 60;
    static final int DOWN = 0, UP = 1, NORTH = 2, SOUTH = 3, WEST = 4, EAST = 5;

    private static Scenario base(String name) {
        Scenario sc = new Scenario(name).fill(-8, 60, -8, 8, 63, 8, Blocks.STONE, 0);
        Combat.Setup c = new Combat.Setup();
        c.kind = "attack";
        sc.versionSetup = c;
        Pistons.WITH_COMBAT.put(sc, new Pistons.Setup());
        return sc;
    }

    private static Combat.Setup combat(Scenario sc) {
        return (Combat.Setup) sc.versionSetup;
    }

    private static void wire(Scenario sc, int tick, Combat.Wire w) {
        Pistons.addEvent(sc, tick, w);
    }

    /** Attach entity: {@code rider} rides {@code vehicle} (-1: dismount). */
    static Combat.Wire attach(int rider, int vehicle) {
        PacketByteBuf b = new PacketByteBuf(Unpooled.buffer());
        b.writeInt(rider).writeInt(vehicle).writeByte(0);
        byte[] out = new byte[b.readableBytes()];
        b.getBytes(0, out);
        return new Combat.Wire(0x1B, out);
    }

    /** The look (yaw, pitch) from the eyes of a player standing at {@code p} to the point {@code t}. */
    static float[] aim(double[] p, double[] t) {
        double dx = t[0] - p[0], dy = t[1] - (p[1] + 1.62), dz = t[2] - p[2];
        float yaw = (float) (-Math.atan2(dx, dz) * 180.0 / Math.PI);
        float pitch = (float) (-Math.atan2(dy, Math.sqrt(dx * dx + dz * dz)) * 180.0 / Math.PI);
        return new float[] {yaw, pitch};
    }

    /** {@code n} ticks of {@code keys} with the look; {@code clicks}: ticks (from the case's start) with the attack key. */
    private static void run(Scenario sc, int n, int keys, float[] look, int... clicks) {
        int start = sc.ticks.size();
        if (start == 0) {
            // The first crosshair uses the head's yaw: the spawn's.
            sc.yaw = look[0];
            sc.pitch = look[1];
        }
        for (int i = 0; i < n; i++) {
            int k = keys;
            for (int c : clicks) {
                if (c == start + i) {
                    k |= ATTACK;
                }
            }
            sc.ticks.add(new Scenario.Tick(k, look[0], look[1], List.of()));
        }
    }

    static List<Scenario> golden() {
        List<Scenario> l = new ArrayList<>(cases());
        for (int i = 0; i < GOLDEN_FUZZ; i++) {
            l.add(fuzz(1, i, 60));
        }
        // Appended after the fuzz so the older records stay where they were.
        l.addAll(riding());
        return l;
    }

    /**
     * The local player rides a boat, a minecart or a saddled pig (attached at setup) while pistons work
     * around it: the moving blocks tick without the player's own push. Pistons that push only other
     * entities and blocks next to the vehicle; one that pushes a block across the rider's head; one that
     * pushes the vehicle itself, directly and through a moved block (the client view does not follow a
     * vehicle with a rider: flagged).
     */
    static List<Scenario> riding() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        int pi = Blocks.PISTON, sp = Pistons.STICKY_PISTON;
        for (String kind : new String[] {"boat", "minecart", "pig@saddled"}) {
            String k = kind.replace('@', '_');
            // Pistons around the vehicle: a zombie pushed by a moved block (a head's bounds are not
            // followed while riding) and blocks pulled back and forth.
            Scenario near = base("piston_ride_" + k + "_near").block(-2, 64, 3, pi, EAST).block(-1, 64, 3, Blocks.STONE, 0)
                    .block(3, 63, -2, sp, UP).block(3, 64, -2, Blocks.STONE, 0).block(-3, 64, -2, sp, EAST)
                    .block(-2, 64, -2, Blocks.PLANKS, 0)
                    .desc("the player rides a " + kind + "; pistons push a zombie and move blocks next to it")
                    .spawn(0.5, 64, 0.5, 180, 0);
            combat(near).setup.add(Combat.spawn(kind, 100, 0.5, 64, 0.5, 0));
            combat(near).setup.add(Combat.spawn("zombie", 101, 0.5, 64, 3.5, 0));
            combat(near).setup.add(attach(Combat.ME, 100));
            run(near, 40, 0, aim(new double[] {0.5, 64, 0.5}, new double[] {0.5, 64.8, 3.5}), 30);
            Pistons.extend(near, 3, -2, 64, 3, EAST, false);
            Pistons.extend(near, 5, 3, 63, -2, UP, true);
            Pistons.extend(near, 6, -3, 64, -2, EAST, true);
            Pistons.retract(near, 15, -2, 64, 3, EAST, false);
            Pistons.retract(near, 17, 3, 63, -2, UP, true);
            Pistons.retract(near, 19, -3, 64, -2, EAST, true);
            Pistons.extend(near, 25, 3, 63, -2, UP, true);
            l.add(near);
            // A block pushed through the rider's head height (not the vehicle's box).
            Scenario head = base("piston_ride_" + k + "_head").block(-2, 65, 0, pi, EAST).block(-1, 65, 0, Blocks.STONE, 0)
                    .desc("the player rides a " + kind + "; a piston pushes a block at the height of the rider's head")
                    .spawn(0.5, 64, 0.5, 180, 0);
            combat(head).setup.add(Combat.spawn(kind, 100, 0.5, 64, 0.5, 0));
            combat(head).setup.add(attach(Combat.ME, 100));
            run(head, 20, 0, new float[] {180, 0});
            Pistons.extend(head, 3, -2, 65, 0, EAST, false);
            Pistons.retract(head, 10, -2, 65, 0, EAST, false);
            l.add(head);
            // The vehicle itself in a push: by the head and by a moved block.
            Scenario pushed = base("piston_ride_" + k + "_pushed").block(-1, 64, 0, pi, EAST)
                    .desc("the player rides a " + kind + " a piston head pushes (flagged)").spawn(0.5, 64, 0.5, 180, 0);
            combat(pushed).setup.add(Combat.spawn(kind, 100, 0.5, 64, 0.5, 0));
            combat(pushed).setup.add(attach(Combat.ME, 100));
            run(pushed, 14, 0, new float[] {180, 0});
            Pistons.extend(pushed, 4, -1, 64, 0, EAST, false);
            l.add(pushed);
            Scenario moved = base("piston_ride_" + k + "_moved_block").block(-2, 64, 0, pi, EAST).block(-1, 64, 0, Blocks.STONE, 0)
                    .desc("the player rides a " + kind + " a block moved by a piston pushes (flagged)").spawn(0.5, 64, 0.5, 180, 0);
            combat(moved).setup.add(Combat.spawn(kind, 100, 0.5, 64, 0.5, 0));
            combat(moved).setup.add(attach(Combat.ME, 100));
            run(moved, 14, 0, new float[] {180, 0});
            Pistons.extend(moved, 4, -2, 64, 0, EAST, false);
            l.add(moved);
        }
        return l;
    }

    static List<Scenario> cases() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        int pi = Blocks.PISTON, sp = Pistons.STICKY_PISTON;
        // (No babies: a 1.8 baby's box keeps the adult box's minimum corner after its resize.)
        String[] kinds = {"zombie", "pig", "player", "armor_stand", "villager", "sheep"};
        // A head pushes the entity east out of the line the crosshair looks along (from the south).
        for (String kind : kinds) {
            String k = kind.replace('@', '_');
            Scenario sc = base("piston_entity_sideways_" + k).block(-1, 64, 0, pi, EAST)
                    .desc("a piston head pushes a " + kind + " east out of the crosshair's line; the server moves it back later")
                    .spawn(0.5, 64, 3.5, 180, 0);
            combat(sc).setup.add(Combat.spawn(kind, 100, 0.5, 64, 0.5, 0));
            float[] look = aim(new double[] {0.5, 64, 3.5}, new double[] {0.5, 64.8, 0.5});
            run(sc, 40, 0, look, 2, 9, 21, 33);
            Pistons.extend(sc, 4, -1, 64, 0, EAST, false);
            Pistons.retract(sc, 16, -1, 64, 0, EAST, false);
            wire(sc, 24, Combat.teleport(100, 0.5, 64, 0.5, 0, true));
            l.add(sc);
        }
        // A piston under the entity lifts it into the crosshair (aimed above its head).
        for (String kind : new String[] {"zombie", "player", "pig"}) {
            Scenario sc = base("piston_entity_lifted_" + kind).block(0, 63, 0, pi, UP)
                    .desc("a piston under a " + kind + " lifts it into a crosshair aimed above it; it stays up after the retract")
                    .spawn(0.5, 64, 3.5, 180, 0);
            combat(sc).setup.add(Combat.spawn(kind, 100, 0.5, 64, 0.5, 0));
            float[] look = aim(new double[] {0.5, 64, 3.5}, new double[] {0.5, 66.4, 0.5});
            run(sc, 36, 0, look, 2, 13, 25);
            Pistons.extend(sc, 4, 0, 63, 0, UP, false);
            Pistons.retract(sc, 16, 0, 63, 0, UP, false);
            wire(sc, 30, Combat.relMove(100, 0, -32, 0, true));
            l.add(sc);
        }
        // Step heights: a zombie steps onto a slab, another player (step 0) stops at it.
        for (String kind : new String[] {"zombie", "player", "armor_stand"}) {
            Scenario sc = base("piston_entity_step_slab_" + kind).block(-1, 64, 0, pi, EAST).block(1, 64, 0, Blocks.STONE_SLAB, 0)
                    .desc("a " + kind + " pushed east against a bottom slab: step-up by its own step height")
                    .spawn(0.5, 64, 3.5, 180, 0);
            combat(sc).setup.add(Combat.spawn(kind, 100, 0.8, 64, 0.5, 0));
            run(sc, 20, 0, aim(new double[] {0.5, 64, 3.5}, new double[] {1.5, 64.8, 0.5}), 10);
            Pistons.extend(sc, 3, -1, 64, 0, EAST, false);
            l.add(sc);
        }
        // Cobweb: the push into a web leaves the entity in it; the next push is slowed.
        Scenario web = base("piston_entity_web").block(-1, 64, 0, pi, EAST).block(1, 64, 0, Blocks.WEB, 0)
                .block(1, 63, 0, pi, UP).desc("a zombie pushed east into a cobweb, then lifted (the web slows that push)")
                .spawn(0.5, 64, 3.5, 180, 0);
        combat(web).setup.add(Combat.spawn("zombie", 100, 0.5, 64, 0.5, 0));
        run(web, 30, 0, aim(new double[] {0.5, 64, 3.5}, new double[] {1.3, 64.8, 0.5}), 20);
        Pistons.extend(web, 3, -1, 64, 0, EAST, false);
        Pistons.extend(web, 12, 1, 63, 0, UP, false);
        l.add(web);
        // Pushed while the server moves it (interpolation goes on from the pushed position).
        Scenario lerp = base("piston_entity_interpolating").block(-1, 64, 0, pi, EAST).block(0, 63, 1, pi, UP)
                .desc("a zombie walks north (relative moves every tick) across a piston's path and over a lifting piston")
                .spawn(3.5, 64, 3.5, 135, 0);
        combat(lerp).setup.add(Combat.spawn("zombie", 100, 0.5, 64, 2.5, 180));
        run(lerp, 40, 0, aim(new double[] {3.5, 64, 3.5}, new double[] {0.5, 64.8, 0.5}), 6, 18, 30);
        for (int t = 1; t < 30; t++) {
            wire(lerp, t, Combat.relMove(100, 0, 0, -3, true));
        }
        Pistons.extend(lerp, 3, 0, 63, 1, UP, false);
        Pistons.retract(lerp, 9, 0, 63, 1, UP, false);
        Pistons.extend(lerp, 14, -1, 64, 0, EAST, false);
        Pistons.retract(lerp, 22, -1, 64, 0, EAST, false);
        l.add(lerp);
        // A pushed slime block sets the velocity (unused by the client copy): it does not move.
        Scenario slime = base("piston_entity_slime_launch").block(0, 62, 0, pi, UP).block(0, 63, 0, Blocks.SLIME, 0)
                .desc("a piston lifts the slime block a zombie stands on: the client copy only gets a velocity")
                .spawn(0.5, 64, 3.5, 180, 0);
        combat(slime).setup.add(Combat.spawn("zombie", 100, 0.5, 64, 0.5, 0));
        run(slime, 20, 0, aim(new double[] {0.5, 64, 3.5}, new double[] {0.5, 64.5, 0.5}), 10);
        Pistons.extend(slime, 3, 0, 62, 0, UP, false);
        l.add(slime);
        // A solid boat stops the pushed entity (the boat itself is not in the push).
        Scenario boat = base("piston_entity_against_boat").block(-1, 64, 0, pi, EAST)
                .desc("a zombie pushed east against a boat standing next to it")
                .spawn(0.5, 64, 3.5, 180, 0);
        combat(boat).setup.add(Combat.spawn("zombie", 100, 0.5, 64, 0.5, 0));
        combat(boat).setup.add(Combat.spawn("boat", 101, 2.6, 64, 0.5, 0));
        run(boat, 20, 0, aim(new double[] {0.5, 64, 3.5}, new double[] {1.2, 64.8, 0.5}), 10);
        Pistons.extend(boat, 3, -1, 64, 0, EAST, false);
        l.add(boat);
        // Two entities in one push, one of them in a lower section than its box (filed above).
        Scenario two = base("piston_entity_two").block(-1, 64, 0, pi, EAST).block(-1, 64, 1, pi, EAST).block(0, 63, -1, sp, UP)
                .desc("two zombies pushed by two pistons in one tick, a third lifted and pulled down by a sticky piston's block")
                .spawn(3.5, 64, 3.5, 135, 0);
        combat(two).setup.add(Combat.spawn("zombie", 100, 0.5, 64, 0.5, 0));
        combat(two).setup.add(Combat.spawn("pig", 101, 0.5, 64, 1.5, 0));
        combat(two).setup.add(Combat.spawn("villager", 102, 0.5, 64, -0.5, 0));
        run(two, 30, 0, aim(new double[] {3.5, 64, 3.5}, new double[] {0.5, 64.8, 0.5}), 8, 20);
        Pistons.extend(two, 3, -1, 64, 0, EAST, false);
        Pistons.extend(two, 3, -1, 64, 1, EAST, false);
        Pistons.extend(two, 5, 0, 63, -1, UP, true);
        Pistons.retract(two, 14, 0, 63, -1, UP, true);
        l.add(two);
        // Down into the floor, and a retracting sticky piston's finish push.
        Scenario down = base("piston_entity_down_and_pull").block(0, 66, 0, pi, DOWN).block(-2, 64, 1, sp, EAST | 8)
                .block(-1, 64, 1, Blocks.PISTON_HEAD, EAST | 8).block(0, 64, 1, Blocks.STONE, 0)
                .desc("a piston above a zombie pushes down; a sticky piston pulls a block away from a pig standing against it")
                .spawn(3.5, 64, 3.5, 135, 0);
        combat(down).setup.add(Combat.spawn("zombie", 100, 0.5, 64, 0.5, 0));
        combat(down).setup.add(Combat.spawn("pig", 101, 1.4, 64, 1.5, 0));
        run(down, 25, 0, aim(new double[] {3.5, 64, 3.5}, new double[] {0.5, 64.8, 0.5}), 12);
        Pistons.extend(down, 3, 0, 66, 0, DOWN, false);
        Pistons.retract(down, 6, -2, 64, 1, EAST, true);
        l.add(down);
        // Not modelled by the client view (flagged): a boat, a minecart and a rider in a push.
        Scenario fb = base("piston_entity_flagged_boat").block(-1, 64, 0, pi, EAST)
                .desc("a piston pushes a boat (its client copy is not followed: flagged)").spawn(0.5, 64, 3.5, 180, 0);
        combat(fb).setup.add(Combat.spawn("boat", 100, 0.5, 64, 0.5, 0));
        run(fb, 12, 0, aim(new double[] {0.5, 64, 3.5}, new double[] {0.5, 64.3, 0.5}));
        Pistons.extend(fb, 3, -1, 64, 0, EAST, false);
        l.add(fb);
        Scenario fm = base("piston_entity_flagged_minecart").block(-1, 64, 0, pi, EAST)
                .desc("a piston pushes a minecart (flagged)").spawn(0.5, 64, 3.5, 180, 0);
        combat(fm).setup.add(Combat.spawn("minecart", 100, 0.5, 64, 0.5, 0));
        run(fm, 12, 0, aim(new double[] {0.5, 64, 3.5}, new double[] {0.5, 64.3, 0.5}));
        Pistons.extend(fm, 3, -1, 64, 0, EAST, false);
        l.add(fm);
        Scenario fr = base("piston_entity_flagged_rider").block(-1, 64, 0, pi, EAST)
                .desc("a piston pushes a pig a zombie rides (riders are not followed: flagged)").spawn(0.5, 64, 3.5, 180, 0);
        combat(fr).setup.add(Combat.spawn("pig", 100, 0.5, 64, 0.5, 0));
        combat(fr).setup.add(Combat.spawn("zombie", 101, 0.5, 64.6, 0.5, 0));
        combat(fr).setup.add(attach(101, 100));
        run(fr, 12, 0, aim(new double[] {0.5, 64, 3.5}, new double[] {0.5, 64.6, 0.5}));
        // In the first tick: the client view does not seat a 1.8 mob on a mob (its first tick
        // would place it on the pig).
        Pistons.extend(fr, 0, -1, 64, 0, EAST, false);
        l.add(fr);
        // A dropped item at rest on a block: its own move on the client (after the player's, before
        // the moving blocks') queries that block, which leaves the full cube in the block's shared
        // bounds where a ray left a plate or a sub-cube; the moving blocks' boxes are built from
        // those bounds. First piston heads: the crosshair ray passes a static head (one case per
        // facing: its plate stays in the head bounds) while an item lies on another static head off
        // the ray (facing up, out of the player's queries) and moving heads push the player.
        String[] fn = {"down", "up", "north", "south", "west", "east"};
        for (int f = 0; f < 6; f++) {
            int[] o = Pistons.OFFSET[f];
            int hx = 1, hy = 65, hz = 2;
            Scenario hh = base("piston_entity_item_head_bounds_" + fn[f]).block(hx - o[0], hy - o[1], hz - o[2], pi, f | 8)
                    .block(hx, hy, hz, Blocks.PISTON_HEAD, f).block(3, 63, -2, pi, UP | 8).block(3, 64, -2, Blocks.PISTON_HEAD, UP)
                    .block(0, 63, 0, pi, UP).block(-2, 64, 0, pi, EAST)
                    .desc("the player looks at a static " + fn[f] + " piston head while an item lies on another one and moving heads push it")
                    .spawn(0.5, 64, 0.5, -30, 20);
            // On the up head's plate (its top), out of the head's cell (an item inside it is
            // pushed out while those bounds are the full cube).
            combat(hh).setup.add(Combat.spawn("item", 100, 3.5, 65, -1.5, 0));
            combat(hh).setup.add(Combat.itemData(100, Combat.stack(1, 1, 0)));
            run(hh, 33, 0, new float[] {-30, 20});
            Pistons.extend(hh, 3, 0, 63, 0, UP, false);
            Pistons.extend(hh, 12, -2, 64, 0, EAST, false);
            Pistons.retract(hh, 20, 0, 63, 0, UP, false);
            l.add(hh);
        }
        // Then stairs the ray passes (their last pass's sub-cube stays) with an item on them, above
        // a piston that pushes stairs into the player.
        for (int meta = 0; meta < 5; meta++) {
            Scenario st = base("piston_entity_item_stairs_" + meta).block(-2, 64, 0, pi, EAST).block(-1, 64, 0, Blocks.OAK_STAIRS, 0)
                    .block(0, 63, 0, pi, UP).block(-1, 65, 0, Blocks.OAK_STAIRS, meta)
                    .desc("the crosshair ray passes stairs (meta " + meta + ") an item lies on, above a piston that pushes stairs into the player")
                    .spawn(0.5, 64, 0.85, 90, 0);
            // The item lies on the stairs' top step (on their lower half it would be inside the
            // stairs' cell, pushed out while their bounds are the full cube).
            double[] at = {meta == 1 ? -0.75 : -0.25, 66, meta == 3 ? 0.25 : 0.75};
            combat(st).setup.add(Combat.spawn("item", 100, at[0], at[1], at[2], 0));
            combat(st).setup.add(Combat.itemData(100, Combat.stack(1, 1, 0)));
            run(st, 3, 0, new float[] {90, 0});
            run(st, 25, FORWARD, new float[] {90, 0});
            Pistons.extend(st, 3, -2, 64, 0, EAST, false);
            l.add(st);
        }
        // An empty boat or a minecart at rest where an item would reset those bounds: on the 1.8.9
        // client neither moves through Entity.move (an empty boat only steps toward the server's
        // position, a minecart never simulates), so the bounds the ray left stay.
        for (String kind : new String[] {"boat", "minecart"}) {
            double half = kind.equals("boat") ? 0.75 : 0.49;
            for (int meta : new int[] {1, 3}) {
                Scenario st = base("piston_entity_" + kind + "_stairs_" + meta).block(-2, 64, 0, pi, EAST)
                        .block(-1, 64, 0, Blocks.OAK_STAIRS, 0).block(0, 63, 0, pi, UP).block(-1, 65, 0, Blocks.OAK_STAIRS, meta)
                        .desc("the crosshair ray passes stairs (meta " + meta + ") a " + kind + " rests on, above a piston that pushes stairs into the player")
                        .spawn(0.5, 64, 0.85, 90, 0);
                // On the stairs' top, clear of the player's column (z 0.55 and up).
                combat(st).setup.add(Combat.spawn(kind, 100, meta == 1 ? -0.75 : -0.25, 66, 0.5 - half - 0.06, 0));
                run(st, 3, 0, new float[] {90, 0});
                run(st, 25, FORWARD, new float[] {90, 0});
                Pistons.extend(st, 3, -2, 64, 0, EAST, false);
                l.add(st);
            }
            int[] o = Pistons.OFFSET[0];
            int hx = 1, hy = 65, hz = 2;
            Scenario hh = base("piston_entity_" + kind + "_head_bounds_down").block(hx - o[0], hy - o[1], hz - o[2], pi, 8)
                    .block(hx, hy, hz, Blocks.PISTON_HEAD, 0).block(3, 63, -2, pi, UP | 8).block(3, 64, -2, Blocks.PISTON_HEAD, UP)
                    .block(0, 63, 0, pi, UP).block(-2, 64, 0, pi, EAST)
                    .desc("the player looks at a static down piston head while a " + kind + " rests on another one and moving heads push it")
                    .spawn(0.5, 64, 0.5, -30, 20);
            combat(hh).setup.add(Combat.spawn(kind, 100, 3.5, 65, -2.5, 0));
            run(hh, 33, 0, new float[] {-30, 20});
            Pistons.extend(hh, 3, 0, 63, 0, UP, false);
            Pistons.extend(hh, 12, -2, 64, 0, EAST, false);
            Pistons.retract(hh, 20, 0, 63, 0, UP, false);
            l.add(hh);
        }
        return l;
    }

    private static final String[] KINDS = {"zombie", "zombie", "pig", "sheep", "villager", "player", "player", "armor_stand",
            "cow", "wolf"};

    /**
     * Randomized cases: 1-3 entities standing around the player, 1-4 pistons aimed at their cells (and
     * the player's), the fuzz driver's piston actions, the server's moves of the entities (relative
     * moves, teleports back), the player walking a little, looking at an entity and clicking attack.
     * Cases get a {@code _pe} suffix.
     */
    static Scenario fuzz(long seed, int index, int ticks) {
        Harness.init();
        Rng x = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x70656e74L);
        Scenario sc = base("fuzz_s" + seed + "_" + index + "_pe");
        Pistons.Setup ps = Pistons.of(sc);
        ps.driver = new Pistons.Driver(seed, index + 1_000_000);
        // Blocks the fuzz pushes (no instant-break blocks: the attack clicks would break them).
        // Moving slabs, stairs, fences ... take their box from history bounds (flagged, see Pistons).
        int[][] palette = {{Blocks.STONE, 0}, {Blocks.PLANKS, 0}, {Blocks.GLASS, 0}, {Blocks.DIRT, 0}, {49, 0},
                {Blocks.SNOW_LAYER, x.range(0, 7)}, {Blocks.CARPET, 0}, {Blocks.SOUL_SAND, 0}};
        double px = 0.5 + (x.nextDouble() - 0.5) * 0.6, pz = 0.5 + (x.nextDouble() - 0.5) * 0.6;
        int n = x.range(1, 3);
        List<int[]> cells = new ArrayList<>();
        List<double[]> at = new ArrayList<>();
        cells.add(new int[] {0, 0});
        for (int i = 0; i < n; i++) {
            int cx = x.range(-3, 3), cz = x.range(-3, 3);
            if (Math.abs(cx) + Math.abs(cz) < 2 || cells.stream().anyMatch(c -> c[0] == cx && c[1] == cz)) {
                continue;
            }
            cells.add(new int[] {cx, cz});
            double ex = cx + 0.5 + (x.nextDouble() - 0.5) * 0.5, ez = cz + 0.5 + (x.nextDouble() - 0.5) * 0.5;
            String kind = KINDS[x.nextInt(KINDS.length)];
            combat(sc).setup.add(Combat.spawn(kind, 100 + at.size(), ex, 64, ez, (float) (x.nextDouble() * 360.0 - 180.0)));
            at.add(new double[] {ex, 64, ez});
        }
        if (at.isEmpty()) {
            double ex = 2.5, ez = 0.5;
            combat(sc).setup.add(Combat.spawn("zombie", 100, ex, 64, ez, 0));
            cells.add(new int[] {2, 0});
            at.add(new double[] {ex, 64, ez});
        }
        // Webs and walls here and there (pushes into them).
        for (int i = x.range(0, 3); i > 0; i--) {
            int wx = x.range(-3, 3), wz = x.range(-3, 3);
            if (Math.abs(wx) + Math.abs(wz) >= 1 && cells.stream().noneMatch(c -> c[0] == wx && c[1] == wz)) {
                sc.block(wx, 64, wz, x.chance(0.5) ? Blocks.WEB : Blocks.STONE, 0);
            }
        }
        int pistons = x.range(1, 4);
        List<Long> used = new ArrayList<>();
        for (int i = 0; i < pistons; i++) {
            int[] c = cells.get(x.chance(0.25) ? 0 : 1 + x.nextInt(cells.size() - 1));
            int facing = x.nextInt(6);
            int[] o = Pistons.OFFSET[facing];
            int tx = c[0] + (x.chance(0.3) ? x.range(-1, 1) : 0), ty = 64 + x.range(0, 1), tz = c[1] + (x.chance(0.3) ? x.range(-1, 1) : 0);
            int between = x.range(0, 2);
            int bx = tx - o[0] * (between + 1), by = ty - o[1] * (between + 1), bz = tz - o[2] * (between + 1);
            long key = Scenario.posKey(bx, by, bz);
            if (used.contains(key) || by < 59 || by > 70) {
                continue;
            }
            used.add(key);
            boolean sticky = x.chance(0.5);
            sc.block(bx, by, bz, sticky ? Pistons.STICKY_PISTON : Blocks.PISTON, facing);
            for (int k = 1; k <= between; k++) {
                int[] p = palette[x.nextInt(palette.length)];
                sc.block(bx + o[0] * k, by + o[1] * k, bz + o[2] * k, p[0], p[1]);
            }
            for (int k = between + 1; k <= between + 2; k++) {
                int cx = bx + o[0] * k, cy = by + o[1] * k, cz = bz + o[2] * k;
                if (cy >= 64 && !used.contains(Scenario.posKey(cx, cy, cz))) {
                    sc.block(cx, cy, cz, Blocks.AIR, 0);
                }
            }
            ps.driver.pistons.add(new int[] {bx, by, bz, facing, sticky ? 1 : 0});
        }
        // The entities' and the player's cells stay free.
        for (int[] c : cells) {
            sc.fill(c[0], 64, c[1], c[0], 65, c[1], Blocks.AIR, 0);
        }
        int[] keySets = {0, 0, 0, FORWARD, BACK, LEFT, RIGHT, JUMP, SNEAK};
        int t = 0;
        while (t < ticks) {
            int len = Math.min(ticks - t, x.range(2, 10));
            float[] look;
            if (x.chance(0.75)) {
                double[] e = at.get(x.nextInt(at.size()));
                look = aim(new double[] {px, 64, pz}, new double[] {e[0], 64.2 + x.nextDouble() * 1.8, e[2]});
                look[0] += (float) ((x.nextDouble() - 0.5) * 16.0);
                look[1] += (float) ((x.nextDouble() - 0.5) * 8.0);
            } else {
                look = new float[] {(float) (x.nextDouble() * 360.0 - 180.0), (float) (x.nextDouble() * 60.0 - 40.0)};
            }
            int keys = keySets[x.nextInt(keySets.length)];
            for (int i = 0; i < len; i++) {
                // Clicks of one tick (a held button on a block would dig it).
                int k = keys | (i % 2 == 0 && x.chance(0.3) ? ATTACK : 0);
                sc.ticks.add(new Scenario.Tick(k, look[0], look[1], List.of()));
            }
            t += len;
        }
        // The spawn look is the first tick's (the first crosshair uses the head's yaw, which is
        // the spawn's).
        sc.spawn(px, 64, pz, sc.ticks.get(0).yaw(), sc.ticks.get(0).pitch());
        // The server's moves of the entities.
        for (int i = 1; i < ticks; i++) {
            for (int k = 0; k < at.size(); k++) {
                if (x.chance(0.05)) {
                    wire(sc, i, Combat.relMove(100 + k, x.range(-6, 6), x.chance(0.2) ? x.range(-8, 8) : 0, x.range(-6, 6), x.chance(0.8)));
                } else if (x.chance(0.02)) {
                    double[] e = at.get(k);
                    wire(sc, i, Combat.teleport(100 + k, e[0], e[1], e[2], 0, true));
                }
            }
        }
        return sc;
    }
}
