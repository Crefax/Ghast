package ghast.oracle.v1_8_9;

import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import net.minecraft.entity.Entity;
import net.minecraft.entity.data.DataTracker;
import net.minecraft.entity.decoration.AbstractDecorationEntity;
import net.minecraft.entity.decoration.ItemFrameEntity;
import net.minecraft.entity.decoration.painting.PaintingEntity;
import net.minecraft.item.ItemStack;
import net.minecraft.item.Items;
import net.minecraft.network.packet.s2c.play.EntitySpawnS2CPacket;
import net.minecraft.network.packet.s2c.play.PaintingSpawnS2CPacket;
import net.minecraft.util.math.BlockPos;
import net.minecraft.util.math.Box;

import java.util.ArrayList;
import java.util.List;
import java.util.function.Consumer;

/**
 * The 1.8.9 entity types whose client box is not the centred dimensions box, through the real client
 * (golden {@code entity_boxes.jsonl.gz}): item frames (horizontal facings, any item, maps included),
 * paintings (every motive and facing, the even-size offset) and leash knots (1.8 has no shulkers). The
 * same machinery as {@link NonLivingTrackDump}: random spawn, move, look, teleport, entity data and
 * destroy packets handled by the real {@code ClientPlayNetworkHandler}, the client ticking between
 * batches, in a world without blocks. Each tick line lists every entity after the tick's packets, before the tick: position,
 * rotation, the client's bounding box and {@code getTargetingMargin}. Schema: oracle/README.md,
 * "entity_boxes.jsonl.gz".
 */
final class EntityBoxDump {
    static final int CASES = 16;
    static final int TICKS = 60;
    private static final int ID_BASE = 100;
    private static final int ID_COUNT = 12;
    private static final int MAX_ENTITIES = 9;
    /** Object types: item frame 71, leash knot 77. */
    private static final int ITEM_FRAME = 71, LEASH_KNOT = 77;
    private static final String[] POOL = {"item_frame", "item_frame", "painting", "painting", "painting", "leash_knot"};

    private EntityBoxDump() {}

    static void lines(long seed, int cases, int ticks, Consumer<String> sink) {
        Harness.init();
        for (int c = 0; c < cases; c++) {
            one(seed, c, ticks, sink);
        }
    }

    private static void one(long seed, int index, int ticks, Consumer<String> sink) {
        Rng rng = new Rng(seed * 0x9E3779B97F4A7C15L + index * 7907L + 0x626f78L);
        Scenario sc = new Scenario("entity_boxes_" + index);
        sc.outside = Scenario.Outside.AIR;
        sc.gameMode = Scenario.GameMode.SPECTATOR;
        sc.flying = true;
        sc.spawn(0.5, 300, 0.5, 0, 0);
        for (int t = 0; t < ticks; t++) {
            sc.ticks.add(new Scenario.Tick(0, 0, 0, List.of()));
        }
        // No blocks: a 1.8 position packet also pushes an entity up out of the blocks its box
        // (grown 1/32 on x and z) meets (Entity.updateTrackedPositionAndAngles), which the
        // tracker does not model (it has no world; a 1.8 server sends hanging entities hardly
        // any position packets: their tracker entry's update interval is Integer.MAX_VALUE).
        Harness.restoreBlockBounds();
        Harness.Run run = new Harness.Run(sc);
        run.player.setEntityId(NonLivingTrackDump.PLAYER_ID);
        NonLivingTrackDump.Case c = new NonLivingTrackDump.Case(rng, run, POOL);
        String h = Recorder.header(sc, run, Main.VERSION);
        Json extra = new Json().beginObject().field("case", index).field("seed", seed)
                .field("player_id", NonLivingTrackDump.PLAYER_ID).field("boxes", true).endObject();
        sink.accept(h.substring(0, h.length() - 1) + ",\"tracking\":" + extra + "}");
        try {
            for (int t = 0; t < ticks; t++) {
                c.packets.clear();
                int actions = t == 0 ? 5 : c.rng.chance(0.3) ? 0 : c.rng.range(1, 3);
                for (int a = 0; a < actions; a++) {
                    action(c);
                }
                sink.accept(record(c, t));
                run.step(sc.ticks.get(t));
            }
        } finally {
            Harness.releaseKeys();
        }
    }

    private static void action(NonLivingTrackDump.Case c) {
        Rng r = c.rng;
        int n = NonLivingTrackDump.entities(c).size();
        double w = r.nextDouble() * 100;
        Entity e = NonLivingTrackDump.anyEntity(c);
        if (e == null || (n < MAX_ENTITIES && w < (n < 4 ? 40 : 14))) {
            spawn(c);
        } else if (w < 46) {
            NonLivingTrackDump.move(c, e);
        } else if (w < 62) {
            NonLivingTrackDump.teleport(c, e);
        } else if (w < 92) {
            List<DataTracker.DataEntry> v = data(r, e, r.chance(0.2) ? 0.9 : 0.45);
            if (!v.isEmpty()) {
                NonLivingTrackDump.metadata(c, e.getEntityId(), v);
            }
        } else {
            NonLivingTrackDump.destroy(c, e.getEntityId());
        }
    }

    private static void spawn(NonLivingTrackDump.Case c) {
        Rng r = c.rng;
        int id = ID_BASE + r.nextInt(ID_COUNT);
        String kind = r.pick(POOL);
        // Fixed-point 1/32 positions, 70 % on a block corner (as a server sends hanging entities).
        int x = (int) Math.floor(NonLivingTrackDump.near(r, 0.5, 10) * 32), y = (int) Math.floor((60 + r.nextDouble() * 8) * 32),
                z = (int) Math.floor(NonLivingTrackDump.near(r, 0.5, 10) * 32);
        if (r.chance(0.7)) {
            x &= ~31;
            y &= ~31;
            z &= ~31;
        }
        int fx = x, fy = y, fz = z;
        byte pitch = (byte) r.nextInt(256), yaw = (byte) r.nextInt(256);
        if (kind.equals("painting")) {
            PaintingEntity.PaintingMotive[] motives = PaintingEntity.PaintingMotive.values();
            String title = motives[r.nextInt(motives.length)].name;
            BlockPos at = new BlockPos(Math.floorDiv(fx, 32), Math.floorDiv(fy, 32), Math.floorDiv(fz, 32));
            int facing = r.nextInt(4);
            NonLivingTrackDump.send(c, "spawn_entity_painting", PaintingSpawnS2CPacket::new, b -> {
                b.writeVarInt(id);
                b.writeString(title);
                b.writeBlockPos(at);
                b.writeByte(facing);
            });
        } else {
            int type = kind.equals("item_frame") ? ITEM_FRAME : LEASH_KNOT;
            // An item frame's facing (Direction.fromHorizontal takes any int; above 0 the velocity
            // follows); a knot's data is unused.
            int data = kind.equals("item_frame") ? (r.chance(0.9) ? r.range(0, 3) : r.range(-9, 40)) : (r.chance(0.8) ? 0 : r.range(0, 5));
            NonLivingTrackDump.send(c, "spawn_entity", EntitySpawnS2CPacket::new, b -> {
                b.writeVarInt(id);
                b.writeByte(type);
                b.writeInt(fx);
                b.writeInt(fy);
                b.writeInt(fz);
                b.writeByte(pitch);
                b.writeByte(yaw);
                b.writeInt(data);
                if (data > 0) {
                    b.writeShort(0);
                    b.writeShort(0);
                    b.writeShort(0);
                }
            });
        }
        Entity e = c.run.world.getEntityById(id);
        if (e == null || e == c.run.player) {
            return;
        }
        c.kinds.put(id, kind);
        // The entity data a server sends with the spawn (a frame's item).
        if (r.chance(0.7)) {
            List<DataTracker.DataEntry> v = data(r, e, 0.7);
            if (!v.isEmpty()) {
                NonLivingTrackDump.metadata(c, id, v);
            }
        }
    }

    /** Entity data: the shared flags (byte 0), a frame's item (slot 8) and rotation (byte 9). */
    private static List<DataTracker.DataEntry> data(Rng r, Entity e, double p) {
        List<DataTracker.DataEntry> v = new ArrayList<>();
        if (r.chance(0.12)) {
            v.add(new DataTracker.DataEntry(0, 0, (byte) r.nextInt(256)));
        }
        if (e instanceof ItemFrameEntity) {
            if (r.chance(p)) {
                ItemStack s = switch (r.nextInt(3)) {
                    case 0 -> new ItemStack(Items.APPLE, r.range(1, 3));
                    case 1 -> new ItemStack(Items.FILLED_MAP);
                    default -> new ItemStack(Items.FILLED_MAP, 1, r.range(0, 9));
                };
                v.add(new DataTracker.DataEntry(5, 8, s));
            }
            if (r.chance(p * 0.4)) {
                v.add(new DataTracker.DataEntry(0, 9, (byte) r.range(0, 7)));
            }
        }
        return v;
    }

    private static String record(NonLivingTrackDump.Case c, int tick) {
        Json j = new Json().beginObject().field("type", "tick").field("tick", tick);
        j.key("packets").beginArray();
        for (String[] p : c.packets) {
            j.beginArray().value(p[0]).value(p[1]).endArray();
        }
        j.endArray();
        j.key("entities").beginArray();
        for (Entity e : NonLivingTrackDump.entities(c)) {
            j.beginObject().field("id", e.getEntityId()).field("type", NonLivingTrackDump.kind(c, e));
            j.key("pos").beginArray().value(NonLivingTrackDump.hex64(e.x)).value(NonLivingTrackDump.hex64(e.y))
                    .value(NonLivingTrackDump.hex64(e.z)).endArray();
            j.key("rot").beginArray().value(NonLivingTrackDump.hex32(e.yaw)).value(NonLivingTrackDump.hex32(e.pitch)).endArray();
            Box b = e.getBoundingBox();
            j.key("box").beginArray();
            for (double d : new double[] {b.minX, b.minY, b.minZ, b.maxX, b.maxY, b.maxZ}) {
                j.value(NonLivingTrackDump.hex64(d));
            }
            j.endArray();
            j.field("margin", NonLivingTrackDump.hex32(e.getTargetingMargin()));
            if (e instanceof AbstractDecorationEntity d && d.direction != null) {
                j.field("facing", d.direction.getId());
            }
            j.endObject();
        }
        j.endArray();
        return j.endObject().toString();
    }
}
