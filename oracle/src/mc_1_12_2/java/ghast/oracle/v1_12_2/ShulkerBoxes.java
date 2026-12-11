package ghast.oracle.v1_12_2;

import ghast.oracle.Json;
import ghast.oracle.Scenario;
import io.netty.buffer.Unpooled;
import net.minecraft.block.entity.BlockEntity;
import net.minecraft.block.entity.ShulkerBoxBlockEntity;
import net.minecraft.network.packet.s2c.play.EntityTrackerUpdateS2CPacket;
import net.minecraft.util.PacketByteBuf;
import net.minecraft.util.math.BlockPos;

import java.util.ArrayList;
import java.util.List;

import static ghast.oracle.Scenario.BACK;
import static ghast.oracle.Scenario.FORWARD;
import static ghast.oracle.Scenario.JUMP;
import static ghast.oracle.Scenario.LEFT;
import static ghast.oracle.Scenario.RIGHT;
import static ghast.oracle.Scenario.SNEAK;

/**
 * Shulker boxes and shulkers on the 1.12.2 client (added for ghast 0.5.11): the 1.16.5 cases
 * ({@code ghast.oracle.v1_16_5.ShulkerBoxes}) in 1.12 terms. The server's block-action packet (type 1,
 * data = viewer count) goes through the real client handler to {@code ShulkerBoxBlockEntity.onBlockAction}:
 * 1 starts the lid opening, 0 closing; the real {@code World.tickEntities()} ticks the player first and
 * the block entities after it (the lid moves 0.1 a tick and, while it moves, moves the entities in its
 * way with {@code Entity.move(SHULKER_BOX, ..)}). The block's collision box is the block entity's
 * ({@code ShulkerBoxBlock.getCollisionBox}: the cube stretched along the facing by half the progress).
 * Golden {@code shulker_boxes.jsonl.gz}: piston cases whose tick records add {@code lids}. Golden
 * {@code shulker_mobs.jsonl.gz}: shulkers with an attached block (entity data, which the plain entity
 * cases do not send) open and close: the box grows from the attached face and the opening shell moves
 * the player ({@code Entity.move(SHULKER, ..)}).
 */
final class ShulkerBoxes {
    private ShulkerBoxes() {}

    static final int DOWN = 0, UP = 1, NORTH = 2, SOUTH = 3, WEST = 4, EAST = 5;
    private static final String[] FACING = {"down", "up", "north", "south", "west", "east"};
    private static final int[][] OFFSET = Pistons.OFFSET;
    static final int WHITE = Blocks.WHITE_SHULKER_BOX, RED = Blocks.WHITE_SHULKER_BOX + 14, BLUE = Blocks.WHITE_SHULKER_BOX + 11;

    /**
     * The block-entity tags of the chunk data packets, as the real client handles them: a server sends
     * the update tag of every block entity of a chunk with the chunk ({@code getUpdatePacketContent}:
     * id and position for a box without a name or items), and the client's chunk data handler looks
     * each one up with {@code World.getBlockEntity(new BlockPos(x, y, z))}, which creates the block
     * entity, and reads the tag into it. The harness writes blocks straight into the chunk sections, so
     * without this the box's block entity would be created by whoever asks first: usually the player's
     * own collision query, with the world's pooled mutable position, which {@code World.setBlockEntity}
     * then keeps as the chunk's map key. The key changes with the pool, later lookups miss and create
     * more closed block entities, and the player's move collides with a closed one while the block
     * action opens another (a client with real chunk packets never gets there). Positions go in the
     * order of the server chunk's own block-entity map (a {@code HashMap} by position), chunks in the
     * order they were loaded.
     */
    static void blockEntityTags(Harness.Run run) {
        java.util.Map<Long, java.util.HashMap<BlockPos, Boolean>> chunks = new java.util.TreeMap<>();
        for (Scenario.Block b : run.sc.blocks().values()) {
            if (Harness.Run.decode(b.id() << 4 | (b.meta() & 15)).getBlock() instanceof net.minecraft.block.BlockEntityProvider) {
                chunks.computeIfAbsent(Harness.chunkKey(b.x() >> 4, b.z() >> 4), k -> new java.util.HashMap<>())
                        .put(new BlockPos(b.x(), b.y(), b.z()), Boolean.TRUE);
            }
        }
        for (java.util.HashMap<BlockPos, Boolean> inChunk : chunks.values()) {
            for (BlockPos pos : inChunk.keySet()) {
                BlockEntity be = run.world.getBlockEntity(new BlockPos(pos.getX(), pos.getY(), pos.getZ()));
                if (be != null) {
                    be.fromNbt(be.getUpdatePacketContent());
                }
            }
        }
    }

    /** The tick record's {@code lids} (inside the {@code pistons} object). */
    static void record(Json j, Harness.Run run) {
        j.key("lids").beginArray();
        for (BlockEntity be : run.world.tickingBlockEntities) {
            if (be instanceof ShulkerBoxBlockEntity s && !s.isRemoved()) {
                float p = Reflect.getFloat(ShulkerBoxBlockEntity.class, s, "field_15163");
                float q = Reflect.getFloat(ShulkerBoxBlockEntity.class, s, "field_15164");
                int stage = s.method_13743().ordinal();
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

    // ---- shulker entity data -------------------------------------------------------------------

    /**
     * Entity data of a shulker (a server's tracker update): attached face (-1: not sent), peek
     * amount (-1: not sent) and attached block ({@code null}: not sent).
     */
    record ShulkerData(int id, int face, int peek, int[] attached) implements Scenario.VersionEvent {}

    static boolean apply(Harness.Run run, Scenario.Event e) {
        if (!(e instanceof ShulkerData d)) {
            return false;
        }
        PacketByteBuf b = new PacketByteBuf(Unpooled.buffer());
        b.writeVarInt(d.id());
        if (d.face() >= 0) {
            b.writeByte(12);
            b.writeVarInt(10);
            b.writeVarInt(d.face());
        }
        if (d.attached() != null) {
            b.writeByte(13);
            b.writeVarInt(9);
            b.writeBoolean(true);
            b.writeBlockPos(new BlockPos(d.attached()[0], d.attached()[1], d.attached()[2]));
        }
        if (d.peek() >= 0) {
            b.writeByte(14);
            b.writeVarInt(0);
            b.writeByte(d.peek());
        }
        b.writeByte(0xff);
        Pistons.handle(run, new EntityTrackerUpdateS2CPacket(), b);
        return true;
    }

    static boolean event(Json j, Scenario.Event e) {
        if (!(e instanceof ShulkerData d)) {
            return false;
        }
        j.field("type", "shulker_data").field("id", d.id()).field("face", d.face()).field("peek", d.peek());
        if (d.attached() != null) {
            j.key("attached").beginArray().value(d.attached()[0]).value(d.attached()[1]).value(d.attached()[2]).endArray();
        }
        return true;
    }

    static Scenario.Event read(com.google.gson.JsonObject ev) {
        if (!ev.get("type").getAsString().equals("shulker_data")) {
            return null;
        }
        int[] at = null;
        if (ev.has("attached")) {
            com.google.gson.JsonArray a = ev.getAsJsonArray("attached");
            at = new int[] {a.get(0).getAsInt(), a.get(1).getAsInt(), a.get(2).getAsInt()};
        }
        return new ShulkerData(ev.get("id").getAsInt(), ev.get("face").getAsInt(), ev.get("peek").getAsInt(), at);
    }

    // ---- cases -----------------------------------------------------------------------------------

    private static Scenario base(String name) {
        Scenario sc = new Scenario(name).fill(-8, 62, -8, 8, 63, 8, Blocks.STONE, 0);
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

    private static void viewers(Scenario sc, int tick, int[] p, int block, int count) {
        addEvent(sc, tick, new Pistons.BlockAction(p[0], p[1], p[2], 1, count, block));
    }

    private static void change(Scenario sc, int tick, int[] p, int id, int meta) {
        addEvent(sc, tick, new Pistons.BlockChange(p[0], p[1], p[2], id << 4 | meta));
    }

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
                Scenario sc = base("shulker_box_" + FACING[f] + "_" + kn[k]).block(at[0], at[1], at[2], WHITE, f)
                        .desc("a shulker box facing " + FACING[f] + " opens with the player in its lid's way (" + kn[k]
                                + "), stays open, closes and reopens while closing")
                        .spawn(px, 64, pz, yaw, 0).run(3, 0).run(42, keys, yaw, 0);
                viewers(sc, 4, at, WHITE, 1);
                viewers(sc, 22, at, WHITE, 0);
                viewers(sc, 27, at, WHITE, 1);
                viewers(sc, 36, at, WHITE, 0);
                l.add(sc);
            }
        }
        for (int f = NORTH; f <= EAST; f++) {
            int[] o = OFFSET[f];
            int[] at = {0, 64, 0};
            double[] d = {0.7, 0.8, 0.95, 1.29, 1.31};
            for (int k = 0; k < d.length; k++) {
                double px = 0.5 + o[0] * d[k], pz = 0.5 + o[2] * d[k];
                Scenario sc = base("shulker_box_reach_" + FACING[f] + "_" + k).block(at[0], at[1], at[2], RED, f)
                        .desc("a red shulker box facing " + FACING[f] + " opens with the player " + d[k] + " from its centre")
                        .spawn(px, 64, pz, 30, 0).run(3, 0).run(30, 0);
                viewers(sc, 3, at, RED, 1);
                viewers(sc, 18, at, RED, 0);
                l.add(sc);
            }
        }
        for (int f = NORTH; f <= EAST; f++) {
            int[] o = OFFSET[f];
            int[] at = {2 * -o[0], 64, 2 * -o[2]};
            float yaw = yawTowards(f ^ 1);
            for (int[] v : new int[][] {{FORWARD, 0}, {FORWARD | JUMP, 1}, {FORWARD | SNEAK, 2}, {FORWARD | RIGHT, 3}}) {
                String[] names = {"walk", "jump", "sneak", "strafe"};
                Scenario sc = base("shulker_box_open_" + FACING[f] + "_" + names[v[1]]).block(at[0], at[1], at[2], WHITE, f)
                        .desc("the player walks into the open lid of a shulker box facing " + FACING[f] + " (" + names[v[1]] + ")")
                        .spawn(0.5, 64, 0.5, yaw, 0).run(14, 0).run(25, v[0], yaw, 0);
                viewers(sc, 2, at, WHITE, 1);
                l.add(sc);
            }
        }
        for (int f = NORTH; f <= EAST; f++) {
            int[] at = {0, 64, 0};
            float yaw = yawTowards(f);
            for (int[] v : new int[][] {{FORWARD | SNEAK, 0}, {FORWARD, 1}, {SNEAK, 2}}) {
                String[] names = {"sneak", "walk", "still"};
                Scenario sc = base("shulker_box_top_" + FACING[f] + "_" + names[v[1]]).block(at[0], at[1], at[2], WHITE, f)
                        .desc("the player on a shulker box facing " + FACING[f] + " moves out over its open lid ("
                                + names[v[1]] + "), then the lid closes")
                        .spawn(0.5, 65, 0.5, yaw, 0).run(14, 0).run(30, v[0], yaw, 0);
                viewers(sc, 2, at, WHITE, 1);
                viewers(sc, 30, at, WHITE, 0);
                l.add(sc);
            }
        }
        {
            int[] at = {0, 64, 0};
            Scenario sc = base("shulker_box_reopen_open").block(0, 64, 0, WHITE, EAST)
                    .desc("an open box gets a second open event: the lid moves past its end once and pushes")
                    .spawn(1.75, 64, 0.5, 0, 0).run(3, 0).run(40, 0);
            viewers(sc, 3, at, WHITE, 1);
            viewers(sc, 20, at, WHITE, 1);
            viewers(sc, 32, at, WHITE, 2);
            l.add(sc);
            sc = base("shulker_box_counts").block(0, 64, 0, WHITE, EAST)
                    .desc("viewer counts: a close of a closed box, counts 2 and 3 (no change), then 1 and 0")
                    .spawn(1.6, 64, 0.5, 0, 0).run(3, 0).run(40, 0);
            viewers(sc, 3, at, WHITE, 0);
            viewers(sc, 8, at, WHITE, 2);
            viewers(sc, 10, at, WHITE, 1);
            viewers(sc, 16, at, WHITE, 3);
            viewers(sc, 25, at, WHITE, 0);
            viewers(sc, 26, at, WHITE, 0);
            l.add(sc);
            sc = base("shulker_box_recoloured").block(0, 64, 0, WHITE, EAST)
                    .desc("an opening box is replaced by a box of another colour (a new, closed block entity)")
                    .spawn(1.6, 64, 0.5, 0, 0).run(3, 0).run(30, FORWARD, 90, 0);
            viewers(sc, 3, at, WHITE, 1);
            change(sc, 7, at, BLUE, EAST);
            l.add(sc);
            sc = base("shulker_box_turned").block(0, 64, 0, WHITE, EAST)
                    .desc("an open box's block turns to face up (the same block entity keeps its lid)")
                    .spawn(1.6, 64, 0.5, 0, 0).run(3, 0).run(30, JUMP);
            viewers(sc, 3, at, WHITE, 1);
            change(sc, 9, at, WHITE, UP);
            change(sc, 20, at, WHITE, SOUTH);
            l.add(sc);
            sc = base("shulker_box_removed").block(0, 64, 0, WHITE, EAST)
                    .desc("an open box is removed, then placed again (closed)")
                    .spawn(1.6, 64, 0.5, 0, 0).run(3, 0).run(30, FORWARD, 90, 0);
            viewers(sc, 3, at, WHITE, 1);
            change(sc, 15, at, Blocks.AIR, 0);
            change(sc, 20, at, WHITE, EAST);
            l.add(sc);
            sc = base("shulker_box_not_a_box").block(0, 64, 0, Blocks.CHEST, 2)
                    .desc("a viewer-count event on a chest (not a shulker box): no lid")
                    .spawn(1.6, 64, 0.5, 0, 0).run(3, 0).run(15, FORWARD, 90, 0);
            viewers(sc, 3, at, Blocks.CHEST, 1);
            l.add(sc);
            sc = base("shulker_box_wedged").block(0, 64, 0, WHITE, EAST).fill(2, 64, -1, 2, 66, 1, Blocks.STONE, 0)
                    .desc("the lid opens towards a player against a wall (the push cannot clear it), who then walks into the box")
                    .spawn(1.35, 64, 0.5, 0, 0).run(3, 0).run(15, 0).run(20, FORWARD, 90, 0);
            viewers(sc, 3, at, WHITE, 1);
            l.add(sc);
        }
        {
            int[] a = {-1, 64, 0}, b = {1, 64, 0};
            Scenario sc = base("shulker_box_pair").block(-1, 64, 0, WHITE, EAST).block(1, 64, 0, WHITE, WEST)
                    .desc("two boxes open towards the player standing between them")
                    .spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(30, LEFT);
            viewers(sc, 3, a, WHITE, 1);
            viewers(sc, 5, b, WHITE, 1);
            viewers(sc, 20, a, WHITE, 0);
            l.add(sc);
            int[] c = {0, 64, 0}, d = {0, 65, 0};
            sc = base("shulker_box_stack").block(0, 64, 0, WHITE, UP).block(0, 65, 0, WHITE, UP)
                    .desc("two stacked boxes facing up open with the player on top")
                    .spawn(0.5, 66, 0.5, 0, 0).run(3, 0).run(30, 0);
            viewers(sc, 3, c, WHITE, 1);
            viewers(sc, 4, d, WHITE, 1);
            viewers(sc, 20, c, WHITE, 0);
            l.add(sc);
        }
        {
            int[] at = {0, 63, 0};
            Scenario sc = base("shulker_box_fall_onto").block(0, 63, 0, WHITE, UP)
                    .desc("the player falls onto a box facing up while its lid opens")
                    .spawn(0.5, 66.5, 0.5, 0, 0).run(30, 0);
            viewers(sc, 2, at, WHITE, 1);
            viewers(sc, 14, at, WHITE, 0);
            l.add(sc);
            sc = base("shulker_box_fly").block(0, 63, 0, WHITE, UP)
                    .desc("a creative player flies down onto an opening lid")
                    .mode(Scenario.GameMode.CREATIVE).flying(true)
                    .spawn(0.5, 64.3, 0.5, 0, 0).run(3, 0).run(30, SNEAK);
            viewers(sc, 3, at, WHITE, 1);
            l.add(sc);
        }
        // Appended: an opening box replaced with stone and put back by the server in one tick (a
        // new, closed block entity), and an open one replaced with air and put back in one tick.
        {
            int[] at = {0, 64, 0};
            Scenario sc = base("shulker_box_replaced_restored").block(0, 64, 0, WHITE, EAST)
                    .desc("an opening box is replaced with stone and put back in one tick (a new, closed block entity)")
                    .spawn(1.6, 64, 0.5, 0, 0).run(3, 0).run(30, FORWARD, 90, 0);
            viewers(sc, 3, at, WHITE, 1);
            change(sc, 7, at, Blocks.STONE, 0);
            change(sc, 7, at, WHITE, EAST);
            l.add(sc);
            sc = base("shulker_box_open_replaced_restored").block(0, 64, 0, WHITE, EAST)
                    .desc("an open box is replaced with air and put back in one tick, then opens again")
                    .spawn(1.6, 64, 0.5, 0, 0).run(3, 0).run(35, FORWARD, 90, 0);
            viewers(sc, 3, at, WHITE, 1);
            change(sc, 16, at, Blocks.AIR, 0);
            change(sc, 16, at, WHITE, EAST);
            viewers(sc, 22, at, WHITE, 1);
            l.add(sc);
        }
        return l;
    }

    /** Shulkers on an attached block that open (peek 30, 100, then 0), attached to each face. */
    static List<Scenario> mobs() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        String[] kn = {"idle", "jump", "walk", "sneak"};
        for (int face = 0; face < 6; face++) {
            int open = face ^ 1;
            int[] o = OFFSET[open];
            for (int k = 0; k < kn.length; k++) {
                int keys = new int[] {0, JUMP, FORWARD, SNEAK | FORWARD}[k];
                int sy = open == DOWN ? 66 : 64;
                double px = 0.5 + o[0] * 1.0, pz = 0.5 + o[2] * 1.0, py = open == UP ? 65 : 64;
                float yaw = open >= NORTH ? yawTowards(open ^ 1) : 0;
                Scenario sc = new Scenario("shulker_mob_face_" + FACING[face] + "_" + kn[k]).fill(-8, 63, -8, 8, 63, 8, Blocks.STONE, 0);
                Ent.setup(sc).events.add(new Ent.Spawn(100, "shulker", 0.5, sy, 0.5, 0.0F));
                sc.desc("a shulker attached to its " + FACING[face] + " face opens (peek 30, 100, then 0) with the player in the way ("
                        + kn[k] + ")").spawn(px, py, pz, yaw, 0).run(3, 0).run(45, keys, yaw, 0);
                addEvent(sc, 1, new ShulkerData(100, face, -1, new int[] {0, sy, 0}));
                addEvent(sc, 4, new ShulkerData(100, -1, 30, null));
                addEvent(sc, 15, new ShulkerData(100, -1, 100, null));
                addEvent(sc, 32, new ShulkerData(100, -1, 0, null));
                l.add(sc);
            }
        }
        for (int peek : new int[] {0, 30, 100}) {
            for (int[] v : new int[][] {{FORWARD, 0}, {FORWARD | JUMP, 1}, {FORWARD | SNEAK, 2}}) {
                String[] names = {"walk", "jump", "sneak"};
                Scenario sc = new Scenario("shulker_mob_open_" + peek + "_" + names[v[1]]).fill(-8, 63, -8, 8, 63, 8, Blocks.STONE, 0);
                Ent.setup(sc).events.add(new Ent.Spawn(100, "shulker", 0.5, 64, 2.5, 0.0F));
                Ent.setup(sc).events.add(new Ent.Spawn(101, "shulker", 2.5, 64, 4.5, 0.0F));
                sc.desc("walk into two open shulkers (peek " + peek + ", one opening north): " + names[v[1]])
                        .spawn(0.5, 64, 0.5, 0, 0).run(30, 0).run(30, v[0], 0, 0).run(20, v[0], -60, 0);
                addEvent(sc, 1, new ShulkerData(100, DOWN, -1, new int[] {0, 64, 2}));
                addEvent(sc, 1, new ShulkerData(101, SOUTH, -1, new int[] {2, 64, 4}));
                addEvent(sc, 2, new ShulkerData(100, -1, peek, null));
                addEvent(sc, 2, new ShulkerData(101, -1, peek, null));
                l.add(sc);
            }
        }
        Scenario sc = new Scenario("shulker_mob_stand_on").fill(-8, 63, -8, 8, 63, 8, Blocks.STONE, 0);
        Ent.setup(sc).events.add(new Ent.Spawn(100, "shulker", 0.5, 64, 0.5, 0.0F));
        sc.desc("the player stands on a shulker that opens fully, half closes, reopens and closes")
                .spawn(0.5, 65, 0.5, 0, 0).run(70, 0);
        addEvent(sc, 1, new ShulkerData(100, DOWN, -1, new int[] {0, 64, 0}));
        addEvent(sc, 3, new ShulkerData(100, -1, 100, null));
        addEvent(sc, 30, new ShulkerData(100, -1, 50, null));
        addEvent(sc, 36, new ShulkerData(100, -1, 100, null));
        addEvent(sc, 50, new ShulkerData(100, -1, 0, null));
        l.add(sc);
        return l;
    }
}
