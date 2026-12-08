package ghast.oracle.modern;

import com.google.gson.JsonObject;
import ghast.oracle.Json;
import ghast.oracle.Scenario;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.protocol.game.ClientboundSetEntityDataPacket;
import net.minecraft.network.syncher.EntityDataAccessor;
import net.minecraft.network.syncher.SynchedEntityData;
import net.minecraft.world.entity.monster.Shulker;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.block.entity.ShulkerBoxBlockEntity;
import net.minecraft.world.level.block.entity.TickingBlockEntity;

import java.util.ArrayList;
import java.util.List;

import static ghast.oracle.Scenario.BACK;
import static ghast.oracle.Scenario.FORWARD;
import static ghast.oracle.Scenario.JUMP;
import static ghast.oracle.Scenario.LEFT;
import static ghast.oracle.Scenario.RIGHT;
import static ghast.oracle.Scenario.SNEAK;

/**
 * Shulker box lids and opening shulkers on the modern client (added for ghast 0.5.11, goldens
 * {@code shulker_boxes.jsonl.gz} and {@code shulker_mobs.jsonl.gz}; the case sets of the 1.16.5 harness
 * with the same names, plus scaled shulkers).
 *
 * <p>Lids: the server's block-event packet (type 1, data = viewer count) goes through the real client
 * handler to {@code ShulkerBoxBlockEntity.triggerEvent}: data 1 starts the lid opening, data 0 closing.
 * The level's {@code tickBlockEntities()} runs after the entities ({@link Pistons#afterEntities}): the
 * lid's progress moves by 0.1 per tick and, while it opens, {@code moveCollidedEntities} moves the
 * entities in the swept part of the lid with the real {@code Entity.move(SHULKER_BOX, ..)}. The block's
 * shape is the block entity's box ({@code ShulkerBoxBlock.getShape}), so the player's own move collides
 * with the open lid. The cases are piston cases ({@link Pistons.Config} with {@code lids}) whose tick
 * records add {@code lids} (inside {@code pistons}): every shulker box block entity of the client level
 * that is not at rest (stage, progress, previous progress), in ticking order.
 *
 * <p>Mobs: the server's entity data (attach face, peek) and scale attribute go through the real
 * client handlers; the shulker's client tick eases its opening towards the peek and an opening shell
 * moves the entities in its newly covered part with {@code Entity.move(SHULKER, ..)}.
 */
final class ShulkerBoxes {
    private ShulkerBoxes() {}

    static final int DOWN = 0, UP = 1, NORTH = 2, SOUTH = 3, WEST = 4, EAST = 5;
    private static final String[] FACING = Pistons.FACING;
    private static final int[][] OFFSET = Pistons.OFFSET;

    // ---- shulker mobs ----------------------------------------------------------------------------

    /**
     * Entity data of a shulker mob (a server's entity data packet): its attach face (a direction
     * id, -1: not sent) and its peek amount (-1: not sent).
     */
    record ShulkerData(int id, int face, int peek) implements Scenario.VersionEvent {}

    @SuppressWarnings("unchecked")
    static boolean apply(Scenario.VersionEvent e) {
        if (!(e instanceof ShulkerData d)) {
            return false;
        }
        List<SynchedEntityData.DataValue<?>> values = new ArrayList<>();
        if (d.face() >= 0) {
            var t = (EntityDataAccessor<Direction>) Reflect.get(Shulker.class, null, "DATA_ATTACH_FACE_ID");
            values.add(SynchedEntityData.DataValue.create(t, Direction.from3DDataValue(d.face())));
        }
        if (d.peek() >= 0) {
            var t = (EntityDataAccessor<Byte>) Reflect.get(Shulker.class, null, "DATA_PEEK_ID");
            values.add(SynchedEntityData.DataValue.create(t, (byte) d.peek()));
        }
        Harness.listener.handleSetEntityData(Harness.roundTrip(ClientboundSetEntityDataPacket.STREAM_CODEC,
                new ClientboundSetEntityDataPacket(d.id(), values)));
        return true;
    }

    static boolean event(Json j, Scenario.VersionEvent e) {
        if (!(e instanceof ShulkerData d)) {
            return false;
        }
        j.field("type", "shulker_data").field("id", d.id()).field("face", d.face()).field("peek", d.peek());
        return true;
    }

    static Scenario.VersionEvent read(JsonObject ev) {
        if (!ev.get("type").getAsString().equals("shulker_data")) {
            return null;
        }
        return new ShulkerData(ev.get("id").getAsInt(), ev.get("face").getAsInt(), ev.get("peek").getAsInt());
    }

    private static Scenario mobBase(String name) {
        Scenario sc = new Scenario(name).fill(-8, 63, -8, 8, 63, 8, States.id("stone"), 0);
        Ext.setup(sc).entities = new ArrayList<>();
        return sc;
    }

    /**
     * Shulker mobs that open (peek 30, 100, then 0) attached to each face, with the player in the
     * way of the opening shell, beside it, on it and walking into it; scaled shulkers (scale
     * attribute 0.5, 1, 2, 3 and 4, which the shulker caps at 3).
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
                // The shulker one block up for a ceiling one, so it opens down onto the player.
                double sx = 0.5, sy = open == DOWN ? 66 : 64, sz = 0.5;
                // The player in the opening's way (or on top for a floor one).
                double px = 0.5 + o[0] * 1.0, pz = 0.5 + o[2] * 1.0, py = open == UP ? 65 : 64;
                float yaw = open >= NORTH ? yawTowards(open ^ 1) : 0;
                Scenario sc = mobBase("shulker_mob_face_" + FACING[face] + "_" + kn[k]);
                Ext.setup(sc).entities.add(new Ext.Spawn(100, "shulker", sx, sy, sz, 0.0F));
                sc.desc("a shulker attached to its " + FACING[face] + " face opens (peek 30, 100, then 0) with the player in the way ("
                        + kn[k] + ")").spawn(px, py, pz, yaw, 0).run(3, 0).run(45, keys, yaw, 0);
                addEvent(sc, 1, new ShulkerData(100, face, -1));
                addEvent(sc, 4, new ShulkerData(100, -1, 30));
                addEvent(sc, 15, new ShulkerData(100, -1, 100));
                addEvent(sc, 32, new ShulkerData(100, -1, 0));
                l.add(sc);
            }
        }
        // Already open: walk / jump into it and sneak along its top.
        for (int peek : new int[] {0, 30, 100}) {
            for (int[] v : new int[][] {{FORWARD, 0}, {FORWARD | JUMP, 1}, {FORWARD | SNEAK, 2}}) {
                String[] names = {"walk", "jump", "sneak"};
                Scenario sc = mobBase("shulker_mob_open_" + peek + "_" + names[v[1]]);
                Ext.setup(sc).entities.add(new Ext.Spawn(100, "shulker", 0.5, 64, 2.5, 0.0F));
                Ext.setup(sc).entities.add(new Ext.Spawn(101, "shulker", 2.5, 64, 4.5, 0.0F));
                sc.desc("walk into two open shulkers (peek " + peek + ", one opening north): " + names[v[1]])
                        .spawn(0.5, 64, 0.5, 0, 0).run(30, 0).run(30, v[0], 0, 0).run(20, v[0], -60, 0);
                addEvent(sc, 1, new ShulkerData(101, SOUTH, -1));
                addEvent(sc, 2, new ShulkerData(100, -1, peek));
                addEvent(sc, 2, new ShulkerData(101, -1, peek));
                l.add(sc);
            }
        }
        // Standing on a shulker that opens and closes (the player rides up and falls back).
        Scenario sc = mobBase("shulker_mob_stand_on");
        Ext.setup(sc).entities.add(new Ext.Spawn(100, "shulker", 0.5, 64, 0.5, 0.0F));
        sc.desc("the player stands on a shulker that opens fully, half closes, reopens and closes")
                .spawn(0.5, 65, 0.5, 0, 0).run(70, 0);
        addEvent(sc, 3, new ShulkerData(100, -1, 100));
        addEvent(sc, 30, new ShulkerData(100, -1, 50));
        addEvent(sc, 36, new ShulkerData(100, -1, 100));
        addEvent(sc, 50, new ShulkerData(100, -1, 0));
        l.add(sc);
        // Scaled shulkers: the box, the opening and its push scale with the scale attribute (at most 3).
        double[] scales = {0.5, 1.0, 2.0, 3.0, 4.0};
        for (double scale : scales) {
            String sn = scale == Math.floor(scale) ? Integer.toString((int) scale) : Double.toString(scale).replace('.', '_');
            // On top of a floor shulker (opens up).
            Scenario top = mobBase("shulker_mob_scale_" + sn + "_on_top");
            Ext.setup(top).entities.add(new Ext.Spawn(100, "shulker", 0.5, 64, 0.5, 0.0F));
            top.desc("the player stands on a shulker of scale " + scale + " that opens and closes")
                    .spawn(0.5, 64.5 + Math.min(scale, 3.0), 0.5, 0, 0).run(65, 0);
            addEvent(top, 1, new Mounts.Attribute(100, "scale", scale));
            addEvent(top, 12, new ShulkerData(100, -1, 100));
            addEvent(top, 40, new ShulkerData(100, -1, 0));
            l.add(top);
            // Beside a shulker attached to its west face (opens east) and walking into it.
            Scenario side = mobBase("shulker_mob_scale_" + sn + "_side");
            Ext.setup(side).entities.add(new Ext.Spawn(100, "shulker", 0.5, 64, 0.5, 0.0F));
            double px = 0.5 + Math.min(scale, 3.0) * 0.5 + 0.35;
            side.desc("a shulker of scale " + scale + " attached west opens towards the player, who then walks into it")
                    .spawn(px, 64, 0.5, 90, 0).run(3, 0).run(25, 0, 90, 0).run(20, FORWARD, 90, 0);
            addEvent(side, 1, new ShulkerData(100, WEST, -1));
            addEvent(side, 2, new Mounts.Attribute(100, "scale", scale));
            addEvent(side, 5, new ShulkerData(100, -1, 100));
            addEvent(side, 40, new ShulkerData(100, -1, 30));
            l.add(side);
        }
        // The scale changes while the shell is open.
        sc = mobBase("shulker_mob_scale_changes");
        Ext.setup(sc).entities.add(new Ext.Spawn(100, "shulker", 0.5, 64, 0.5, 0.0F));
        sc.desc("the scale of an open shulker the player stands on grows, shrinks and grows again")
                .spawn(0.5, 65, 0.5, 0, 0).run(60, 0);
        addEvent(sc, 2, new ShulkerData(100, -1, 60));
        addEvent(sc, 20, new Mounts.Attribute(100, "scale", 2.0));
        addEvent(sc, 30, new Mounts.Attribute(100, "scale", 0.5));
        addEvent(sc, 40, new Mounts.Attribute(100, "scale", 1.5));
        addEvent(sc, 45, new ShulkerData(100, -1, 100));
        l.add(sc);
        return l;
    }

    // ---- shulker box lids ------------------------------------------------------------------------

    @SuppressWarnings("unchecked")
    private static List<TickingBlockEntity> tickers(Harness.Run run) {
        return (List<TickingBlockEntity>) Reflect.get(Level.class, run.level, "blockEntityTickers");
    }

    /** The block entity a level ticker runs (the rebindable wrapper's bound ticker), or null. */
    private static Object boundEntity(TickingBlockEntity t) {
        try {
            java.lang.reflect.Field f = t.getClass().getDeclaredField("ticker");
            f.setAccessible(true);
            Object bound = f.get(t);
            java.lang.reflect.Field g = bound.getClass().getDeclaredField("blockEntity");
            g.setAccessible(true);
            return g.get(bound);
        } catch (NoSuchFieldException e) {
            return null;
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
    }

    /** The tick record's {@code lids} (inside the {@code pistons} object), in ticking order. */
    static void record(Json j, Harness.Run run) {
        j.key("lids").beginArray();
        for (TickingBlockEntity t : tickers(run)) {
            if (t.isRemoved() || !(boundEntity(t) instanceof ShulkerBoxBlockEntity s) || s.isRemoved()) {
                continue;
            }
            float p = Reflect.getFloat(ShulkerBoxBlockEntity.class, s, "progress");
            float q = Reflect.getFloat(ShulkerBoxBlockEntity.class, s, "progressOld");
            int stage = s.getAnimationStatus().ordinal();
            if (stage == 0 && p == 0.0F && q == 0.0F) {
                continue;
            }
            BlockPos pos = s.getBlockPos();
            j.beginObject();
            j.key("pos").beginArray().value(pos.getX()).value(pos.getY()).value(pos.getZ()).endArray();
            j.field("stage", stage);
            j.fieldF32("progress", p).fieldF32("last_progress", q);
            j.endObject();
        }
        j.endArray();
    }

    private static int box(String color, int facing) {
        return States.id((color == null ? "" : color + "_") + "shulker_box[facing=" + FACING[facing] + "]");
    }

    private static int blockId(String color) {
        return BuiltInRegistries.BLOCK.getId(States.byId(box(color, UP)).getBlock());
    }

    private static Scenario base(String name) {
        Scenario sc = new Scenario(name).fill(-8, 62, -8, 8, 63, 8, States.id("stone"), 0);
        Pistons.Config c = new Pistons.Config();
        c.lids = true;
        Ext.setup(sc).pistons = c;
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
            double[] d = {0.7, 0.8, 0.95, 1.29, 1.31, 1.79, 1.81};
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
        // Standing on top of a box: walk out over the open lid, then the lid closes under the player.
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
        // Event details: a second open while open, counts above one, a close of a closed box, the
        // block replaced (another colour: a new block entity), the block's facing changed (the same
        // block entity), the block removed.
        {
            int[] at = {0, 64, 0};
            Scenario sc = base("shulker_box_reopen_open").block(0, 64, 0, box(null, EAST), 0)
                    .desc("an open box gets a second open event: the lid opens again from its end")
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
            sc = base("shulker_box_placed_later").block(0, 64, 0, States.id("air"), 0)
                    .desc("a box placed by a block update after the player joined opens (its block entity ticks last)")
                    .spawn(1.6, 64, 0.5, 0, 0).run(3, 0).run(25, 0);
            change(sc, 2, at, box(null, EAST));
            viewers(sc, 4, at, null, 1);
            l.add(sc);
        }
        // Two boxes facing each other with the player between them; one on the other.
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
        // Falling onto an opening lid; flying in creative onto it.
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
        return l;
    }
}
