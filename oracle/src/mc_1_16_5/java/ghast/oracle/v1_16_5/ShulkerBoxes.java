package ghast.oracle.v1_16_5;

import ghast.oracle.Json;
import ghast.oracle.Scenario;
import net.minecraft.block.entity.BlockEntity;
import net.minecraft.block.entity.ShulkerBoxBlockEntity;
import net.minecraft.util.math.BlockPos;
import net.minecraft.util.registry.Registry;

import java.util.ArrayList;
import java.util.List;

import static ghast.oracle.Scenario.BACK;
import static ghast.oracle.Scenario.FORWARD;
import static ghast.oracle.Scenario.JUMP;
import static ghast.oracle.Scenario.LEFT;
import static ghast.oracle.Scenario.RIGHT;
import static ghast.oracle.Scenario.SNEAK;

/**
 * Shulker box lids on the 1.16.5 client (added for ghast 0.5.11, golden {@code shulker_boxes.jsonl.gz}).
 * The server's block-event packet (type 1, data = viewer count) goes through the real client handler
 * to {@code ShulkerBoxBlockEntity.onSyncedBlockEvent}: data 1 starts the lid opening, data 0 closing.
 * The real {@code World.tickEntities()} ticks the player first and the block entities after it: the
 * lid's progress moves by 0.1 per tick and, while it moves, {@code pushEntities} moves the entities in
 * the lid's way with the real {@code Entity.move(SHULKER_BOX, ..)}. The block's collision shape is the
 * block entity's box ({@code ShulkerBoxBlock.getOutlineShape}: the cube stretched along the facing by
 * half the progress), so the player's own move collides with the open lid.
 *
 * <p>The cases are piston cases ({@link Pistons.Setup}, same event and record format) whose tick
 * records add {@code lids}: every shulker box block entity of the client world that is not at rest
 * (stage, progress, previous progress), in ticking order.
 */
final class ShulkerBoxes {
    private ShulkerBoxes() {}

    static final int DOWN = 0, UP = 1, NORTH = 2, SOUTH = 3, WEST = 4, EAST = 5;
    private static final String[] FACING = {"down", "up", "north", "south", "west", "east"};
    private static final int[][] OFFSET = Pistons.OFFSET;

    // ---- shulker mobs ----------------------------------------------------------------------------

    /**
     * Entity data of a shulker mob (a server's tracker update): its attached face (a direction id,
     * -1: not sent) and its peek amount (-1: not sent).
     */
    record ShulkerData(int id, int face, int peek) implements Scenario.VersionEvent {}

    @SuppressWarnings("unchecked")
    static boolean apply(Harness.Run run, Scenario.Event e) {
        if (!(e instanceof ShulkerData d)) {
            return false;
        }
        java.util.List<net.minecraft.entity.data.DataTracker.Entry<?>> entries = new ArrayList<>();
        if (d.face() >= 0) {
            var t = (net.minecraft.entity.data.TrackedData<net.minecraft.util.math.Direction>) Reflect.get(
                    net.minecraft.entity.mob.ShulkerEntity.class, null, "ATTACHED_FACE");
            entries.add(new net.minecraft.entity.data.DataTracker.Entry<>(t, net.minecraft.util.math.Direction.byId(d.face())));
        }
        if (d.peek() >= 0) {
            var t = (net.minecraft.entity.data.TrackedData<Byte>) Reflect.get(
                    net.minecraft.entity.mob.ShulkerEntity.class, null, "PEEK_AMOUNT");
            entries.add(new net.minecraft.entity.data.DataTracker.Entry<>(t, (byte) d.peek()));
        }
        net.minecraft.network.PacketByteBuf b = Harness.buf();
        b.writeVarInt(d.id());
        try {
            net.minecraft.entity.data.DataTracker.entriesToPacket(entries, b);
        } catch (java.io.IOException ex) {
            throw new IllegalStateException(ex);
        }
        Harness.net.onEntityTrackerUpdate(Harness.read(new net.minecraft.network.packet.s2c.play.EntityTrackerUpdateS2CPacket(), b));
        return true;
    }

    static boolean event(Json j, Scenario.VersionEvent e) {
        if (!(e instanceof ShulkerData d)) {
            return false;
        }
        j.field("type", "shulker_data").field("id", d.id()).field("face", d.face()).field("peek", d.peek());
        return true;
    }

    static Scenario.Event read(com.google.gson.JsonObject ev) {
        if (!ev.get("type").getAsString().equals("shulker_data")) {
            return null;
        }
        return new ShulkerData(ev.get("id").getAsInt(), ev.get("face").getAsInt(), ev.get("peek").getAsInt());
    }

    /**
     * Shulker mobs that open (peek 30, 100, then 0) attached to each face, with the player in the
     * way of the opening shell, beside it, on it and walking into it (golden {@code shulker_mobs.jsonl.gz}).
     * The client's shulker tick moves its opening 0.05 a tick towards the peek, its box grows from the
     * attached face, and an opening shell moves the entities in its new box by the growth
     * ({@code Entity.move(SHULKER, ..)}); the player's own move collides with the open box.
     */
    static List<Scenario> mobs() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        String[] kn = {"idle", "jump", "walk", "sneak"};
        for (int face = 0; face < 6; face++) {
            int open = face ^ 1;
            int[] o = OFFSET[open];
            for (int k = 0; k < kn.length; k++) {
                int keys = new int[] {0, JUMP, FORWARD, SNEAK | FORWARD}[k];
                // The shulker one block up for a face-up (ceiling) one, so it opens down onto the player.
                double sx = 0.5, sy = open == DOWN ? 66 : 64, sz = 0.5;
                // The player in the opening's way (or on top for a face-down one).
                double px = 0.5 + o[0] * 1.0, pz = 0.5 + o[2] * 1.0, py = open == UP ? 65 : 64;
                float yaw = open >= NORTH ? yawTowards(open ^ 1) : 0;
                Scenario sc = new Scenario("shulker_mob_face_" + FACING[face] + "_" + kn[k]).fill(-8, 63, -8, 8, 63, 8, States.id("stone"), 0);
                Ents.setup(sc).entities.add(new Ents.Spawn(100, "shulker", sx, sy, sz, 0.0F, 0));
                sc.desc("a shulker attached to its " + FACING[face] + " face opens (peek 30, 100, then 0) with the player in the way ("
                        + kn[k] + ")").spawn(px, py, pz, yaw, 0).run(3, 0).run(45, keys, yaw, 0);
                addEvent(sc, 1, new ShulkerData(100, face, -1));
                addEvent(sc, 4, new ShulkerData(100, -1, 30));
                addEvent(sc, 15, new ShulkerData(100, -1, 100));
                addEvent(sc, 32, new ShulkerData(100, -1, 0));
                l.add(sc);
            }
        }
        // Already open: walk / jump into it and sneak along its top; peek values on the edge of a step.
        for (int peek : new int[] {0, 30, 100}) {
            for (int[] v : new int[][] {{FORWARD, 0}, {FORWARD | JUMP, 1}, {FORWARD | SNEAK, 2}}) {
                String[] names = {"walk", "jump", "sneak"};
                Scenario sc = new Scenario("shulker_mob_open_" + peek + "_" + names[v[1]]).fill(-8, 63, -8, 8, 63, 8, States.id("stone"), 0);
                Ents.setup(sc).entities.add(new Ents.Spawn(100, "shulker", 0.5, 64, 2.5, 0.0F, 0));
                Ents.setup(sc).entities.add(new Ents.Spawn(101, "shulker", 2.5, 64, 4.5, 0.0F, 0));
                sc.desc("walk into two open shulkers (peek " + peek + ", one opening north): " + names[v[1]])
                        .spawn(0.5, 64, 0.5, 0, 0).run(30, 0).run(30, v[0], 0, 0).run(20, v[0], -60, 0);
                addEvent(sc, 1, new ShulkerData(101, SOUTH, -1));
                addEvent(sc, 2, new ShulkerData(100, -1, peek));
                addEvent(sc, 2, new ShulkerData(101, -1, peek));
                l.add(sc);
            }
        }
        // Standing on a shulker that opens and closes (the player rides up and falls back).
        Scenario sc = new Scenario("shulker_mob_stand_on").fill(-8, 63, -8, 8, 63, 8, States.id("stone"), 0);
        Ents.setup(sc).entities.add(new Ents.Spawn(100, "shulker", 0.5, 64, 0.5, 0.0F, 0));
        sc.desc("the player stands on a shulker that opens fully, half closes, reopens and closes")
                .spawn(0.5, 65, 0.5, 0, 0).run(70, 0);
        addEvent(sc, 3, new ShulkerData(100, -1, 100));
        addEvent(sc, 30, new ShulkerData(100, -1, 50));
        addEvent(sc, 36, new ShulkerData(100, -1, 100));
        addEvent(sc, 50, new ShulkerData(100, -1, 0));
        l.add(sc);
        return l;
    }

    /** The tick record's {@code lids} (inside the {@code pistons} object). */
    static void record(Json j, Harness.Run run) {
        j.key("lids").beginArray();
        for (BlockEntity be : run.world.tickingBlockEntities) {
            if (be instanceof ShulkerBoxBlockEntity s && !s.isRemoved()) {
                float p = Reflect.getFloat(ShulkerBoxBlockEntity.class, s, "animationProgress");
                float q = Reflect.getFloat(ShulkerBoxBlockEntity.class, s, "prevAnimationProgress");
                int stage = s.getAnimationStage().ordinal();
                if (stage == 0 && p == 0.0F && q == 0.0F) {
                    continue;
                }
                BlockPos pos = s.getPos();
                j.beginObject();
                j.key("pos").beginArray().value(pos.getX()).value(pos.getY()).value(pos.getZ()).endArray();
                j.field("stage", stage);
                j.fieldF32("progress", p).fieldF32("last_progress", q);
                j.endObject();
            }
        }
        j.endArray();
    }

    private static int box(String color, int facing) {
        return States.id((color == null ? "" : color + "_") + "shulker_box[facing=" + FACING[facing] + "]");
    }

    private static int blockId(String color) {
        return Registry.BLOCK.getRawId(States.byId(box(color, UP)).getBlock());
    }

    private static Scenario base(String name) {
        Scenario sc = new Scenario(name).fill(-8, 62, -8, 8, 63, 8, States.id("stone"), 0);
        Pistons.Setup s = new Pistons.Setup();
        s.lids = true;
        sc.versionSetup = s;
        return sc;
    }

    private static void addEvent(Scenario sc, int tick, Scenario.Event e) {
        Scenario.Tick tk = sc.ticks.get(tick);
        List<Scenario.Event> events = new ArrayList<>(tk.events());
        events.add(e);
        sc.ticks.set(tick, new Scenario.Tick(tk.keys(), tk.yaw(), tk.pitch(), List.copyOf(events)));
    }

    /** The block event of a shulker box: the viewer count (1 opens, 0 closes, more: no change). */
    private static void viewers(Scenario sc, int tick, int[] p, String color, int count) {
        addEvent(sc, tick, new Pistons.BlockAction(p[0], p[1], p[2], 1, count, blockId(color)));
    }

    private static void change(Scenario sc, int tick, int[] p, int raw) {
        addEvent(sc, tick, new Pistons.BlockChange(p[0], p[1], p[2], raw));
    }

    /** The yaw that looks along a horizontal direction. */
    private static float yawTowards(int f) {
        return switch (f) {
            case NORTH -> 180;
            case SOUTH -> 0;
            case WEST -> 90;
            default -> -90;
        };
    }

    static List<Scenario> golden() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        String[] kn = {"idle", "jump", "sneak", "walk", "back"};
        // The player in the lid's way, each facing: open, stay open, close, reopen while it closes.
        for (int f = 0; f < 6; f++) {
            int[] o = OFFSET[f];
            int[] at = f == UP ? new int[] {0, 63, 0} : f == DOWN ? new int[] {0, 66, 0} : new int[] {0, 64, 0};
            double px = 0.5 + (f >= NORTH ? o[0] : 0), pz = 0.5 + (f >= NORTH ? o[2] : 0);
            for (int k = 0; k < kn.length; k++) {
                if (f == DOWN && k >= 2) {
                    continue;
                }
                int keys = new int[] {0, JUMP, SNEAK, FORWARD, BACK}[k];
                // Horizontal: walk / back along the facing (into the lid / away); up: walk off.
                float yaw = f >= NORTH ? yawTowards(f ^ 1) : 0;
                Scenario sc = base("shulker_box_" + FACING[f] + "_" + kn[k]).block(at[0], at[1], at[2], box(null, f), 0)
                        .desc("a shulker box facing " + FACING[f] + " opens with the player in its lid's way (" + kn[k]
                                + "), stays open, closes and reopens while closing")
                        .spawn(px, 64, pz, yaw, 0).run(3, 0).run(42, keys, yaw, 0);
                viewers(sc, 4, at, null, 1);
                viewers(sc, 22, at, null, 0);
                viewers(sc, 27, at, null, 1);
                viewers(sc, 36, at, null, 0);
                l.add(sc);
            }
        }
        // The player just at the lid's reach (touching, partly in, beyond), horizontal facings.
        for (int f = NORTH; f <= EAST; f++) {
            int[] o = OFFSET[f];
            int[] at = {0, 64, 0};
            double[] d = {0.7, 0.8, 0.95, 1.29, 1.31};
            for (int k = 0; k < d.length; k++) {
                double px = 0.5 + o[0] * d[k], pz = 0.5 + o[2] * d[k];
                Scenario sc = base("shulker_box_reach_" + FACING[f] + "_" + k).block(at[0], at[1], at[2], box("red", f), 0)
                        .desc("a red shulker box facing " + FACING[f] + " opens with the player " + d[k] + " from its centre")
                        .spawn(px, 64, pz, 30, 0).run(3, 0).run(30, 0);
                viewers(sc, 3, at, "red", 1);
                viewers(sc, 18, at, "red", 0);
                l.add(sc);
            }
        }
        // Walking and jumping into a lid that is already open; sneaking along it.
        for (int f = NORTH; f <= EAST; f++) {
            int[] o = OFFSET[f];
            int[] at = {2 * -o[0], 64, 2 * -o[2]};
            float yaw = yawTowards(f ^ 1);
            for (int[] v : new int[][] {{FORWARD, 0}, {FORWARD | JUMP, 1}, {FORWARD | SNEAK, 2}, {FORWARD | RIGHT, 3}}) {
                String[] names = {"walk", "jump", "sneak", "strafe"};
                Scenario sc = base("shulker_box_open_" + FACING[f] + "_" + names[v[1]]).block(at[0], at[1], at[2], box(null, f), 0)
                        .desc("the player walks into the open lid of a shulker box facing " + FACING[f] + " (" + names[v[1]] + ")")
                        .spawn(0.5, 64, 0.5, yaw, 0).run(14, 0).run(25, v[0], yaw, 0);
                viewers(sc, 2, at, null, 1);
                l.add(sc);
            }
        }
        // Standing on top of a box: sneak out over the open lid (the edge guard uses the lid), then the
        // lid closes under the player.
        for (int f = NORTH; f <= EAST; f++) {
            int[] at = {0, 64, 0};
            float yaw = yawTowards(f);
            for (int[] v : new int[][] {{FORWARD | SNEAK, 0}, {FORWARD, 1}, {SNEAK, 2}}) {
                String[] names = {"sneak", "walk", "still"};
                Scenario sc = base("shulker_box_top_" + FACING[f] + "_" + names[v[1]]).block(at[0], at[1], at[2], box(null, f), 0)
                        .desc("the player on a shulker box facing " + FACING[f] + " moves out over its open lid ("
                                + names[v[1]] + "), then the lid closes")
                        .spawn(0.5, 65, 0.5, yaw, 0).run(14, 0).run(30, v[0], yaw, 0);
                viewers(sc, 2, at, null, 1);
                viewers(sc, 30, at, null, 0);
                l.add(sc);
            }
        }
        // Event details: a second open while open (one more push past the end), counts above one,
        // a close of a closed box, the block replaced (another colour: a new block entity), the
        // block's facing changed (the same block entity), the block removed.
        {
            int[] at = {0, 64, 0};
            Scenario sc = base("shulker_box_reopen_open").block(0, 64, 0, box(null, EAST), 0)
                    .desc("an open box gets a second open event: the lid moves past its end once and pushes")
                    .spawn(1.75, 64, 0.5, 0, 0).run(3, 0).run(40, 0);
            viewers(sc, 3, at, null, 1);
            viewers(sc, 20, at, null, 1);
            viewers(sc, 32, at, null, 2);
            l.add(sc);
            sc = base("shulker_box_counts").block(0, 64, 0, box(null, EAST), 0)
                    .desc("viewer counts: a close of a closed box, counts 2 and 3 (no change), then 1 and 0")
                    .spawn(1.6, 64, 0.5, 0, 0).run(3, 0).run(40, 0);
            viewers(sc, 3, at, null, 0);
            viewers(sc, 8, at, null, 2);
            viewers(sc, 10, at, null, 1);
            viewers(sc, 16, at, null, 3);
            viewers(sc, 25, at, null, 0);
            viewers(sc, 26, at, null, 0);
            l.add(sc);
            sc = base("shulker_box_recoloured").block(0, 64, 0, box(null, EAST), 0)
                    .desc("an opening box is replaced by a box of another colour (a new, closed block entity)")
                    .spawn(1.6, 64, 0.5, 0, 0).run(3, 0).run(30, FORWARD, 90, 0);
            viewers(sc, 3, at, null, 1);
            change(sc, 7, at, box("blue", EAST));
            l.add(sc);
            sc = base("shulker_box_turned").block(0, 64, 0, box(null, EAST), 0)
                    .desc("an open box's block turns to face up (the same block entity keeps its lid)")
                    .spawn(1.6, 64, 0.5, 0, 0).run(3, 0).run(30, JUMP);
            viewers(sc, 3, at, null, 1);
            change(sc, 9, at, box(null, UP));
            change(sc, 20, at, box(null, SOUTH));
            l.add(sc);
            sc = base("shulker_box_removed").block(0, 64, 0, box(null, EAST), 0)
                    .desc("an open box is removed, then placed again (closed)")
                    .spawn(1.6, 64, 0.5, 0, 0).run(3, 0).run(30, FORWARD, 90, 0);
            viewers(sc, 3, at, null, 1);
            change(sc, 15, at, States.id("air"));
            change(sc, 20, at, box(null, EAST));
            l.add(sc);
            sc = base("shulker_box_not_a_box").block(0, 64, 0, States.id("chest[facing=north]"), 0)
                    .desc("a viewer-count event on a chest (not a shulker box): no lid")
                    .spawn(1.6, 64, 0.5, 0, 0).run(3, 0).run(15, FORWARD, 90, 0);
            viewers(sc, 3, at, null, 1);
            l.add(sc);
        }
        // Two boxes facing each other with the player between them; one under the other.
        {
            int[] a = {-1, 64, 0}, b = {1, 64, 0};
            Scenario sc = base("shulker_box_pair").block(-1, 64, 0, box(null, EAST), 0).block(1, 64, 0, box(null, WEST), 0)
                    .desc("two boxes open towards the player standing between them")
                    .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(30, LEFT);
            viewers(sc, 3, a, null, 1);
            viewers(sc, 5, b, null, 1);
            viewers(sc, 20, a, null, 0);
            l.add(sc);
            int[] c = {0, 64, 0}, d = {0, 65, 0};
            sc = base("shulker_box_stack").block(0, 64, 0, box(null, UP), 0).block(0, 65, 0, box(null, UP), 0)
                    .desc("two stacked boxes facing up open with the player on top")
                    .spawn(0.5, 66, 0.5, 0, 0).run(3, 0).run(30, 0);
            viewers(sc, 3, c, null, 1);
            viewers(sc, 4, d, null, 1);
            viewers(sc, 20, c, null, 0);
            l.add(sc);
        }
        // Flying in creative over and through an opening lid; falling onto an opening lid.
        {
            int[] at = {0, 63, 0};
            Scenario sc = base("shulker_box_fall_onto").block(0, 63, 0, box(null, UP), 0)
                    .desc("the player falls onto a box facing up while its lid opens")
                    .spawn(0.5, 66.5, 0.5, 0, 0).run(30, 0);
            viewers(sc, 2, at, null, 1);
            viewers(sc, 14, at, null, 0);
            l.add(sc);
            sc = base("shulker_box_fly").block(0, 63, 0, box(null, UP), 0)
                    .desc("a creative player flies down onto an opening lid")
                    .mode(Scenario.GameMode.CREATIVE).flying(true)
                    .spawn(0.5, 64.3, 0.5, 0, 0).run(3, 0).run(30, SNEAK);
            viewers(sc, 3, at, null, 1);
            l.add(sc);
        }
        // Appended: walls directly below boxes facing down while their lids open and close (the
        // client's neighbour shape updates when a lid starts and stops moving; a wall's post reads
        // the face above it): a straight wall and a lone wall.
        Scenario walls = base("shulker_box_lid_walls")
                .block(0, 66, 0, box(null, DOWN), 0).block(0, 65, 0, States.id("cobblestone_wall[east=tall,west=tall,up=false]"), 0)
                .block(-1, 65, 0, States.id("cobblestone_wall[east=tall]"), 0).block(1, 65, 0, States.id("cobblestone_wall[west=tall]"), 0)
                .block(3, 66, 0, box(null, DOWN), 0).block(3, 65, 0, States.id("cobblestone_wall"), 0)
                .desc("walls below shulker boxes facing down while their lids open and close")
                .spawn(3.5, 64, 4.5, 0, 0).run(3, 0).run(40, 0);
        for (int x : new int[] {0, 3}) {
            viewers(walls, 3, new int[] {x, 66, 0}, null, 1);
            viewers(walls, 22, new int[] {x, 66, 0}, null, 0);
        }
        l.add(walls);
        // Appended: an opening box replaced with stone and put back by the server in one tick (a
        // new, closed block entity), and an open one replaced with air and put back in one tick.
        {
            int[] at = {0, 64, 0};
            Scenario sc = base("shulker_box_replaced_restored").block(0, 64, 0, box(null, EAST), 0)
                    .desc("an opening box is replaced with stone and put back in one tick (a new, closed block entity)")
                    .spawn(1.6, 64, 0.5, 0, 0).run(3, 0).run(30, FORWARD, 90, 0);
            viewers(sc, 3, at, null, 1);
            change(sc, 7, at, States.id("stone"));
            change(sc, 7, at, box(null, EAST));
            l.add(sc);
            sc = base("shulker_box_open_replaced_restored").block(0, 64, 0, box(null, EAST), 0)
                    .desc("an open box is replaced with air and put back in one tick, then opens again")
                    .spawn(1.6, 64, 0.5, 0, 0).run(3, 0).run(35, FORWARD, 90, 0);
            viewers(sc, 3, at, null, 1);
            change(sc, 16, at, States.id("air"));
            change(sc, 16, at, box(null, EAST));
            viewers(sc, 22, at, null, 1);
            l.add(sc);
        }
        return l;
    }
}
