package ghast.oracle.v1_12_2;

import com.google.common.base.Optional;
import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import net.minecraft.entity.Entity;
import net.minecraft.entity.ShulkerEntity;
import net.minecraft.entity.data.DataTracker;
import net.minecraft.entity.data.TrackedData;
import net.minecraft.entity.decoration.AbstractDecorationEntity;
import net.minecraft.entity.decoration.ItemFrameEntity;
import net.minecraft.entity.decoration.painting.PaintingEntity;
import net.minecraft.item.ItemStack;
import net.minecraft.item.Items;
import net.minecraft.network.packet.s2c.play.EntitySpawnS2CPacket;
import net.minecraft.network.packet.s2c.play.MobSpawnS2CPacket;
import net.minecraft.network.packet.s2c.play.PaintingSpawnS2CPacket;
import net.minecraft.util.math.BlockPos;
import net.minecraft.util.math.Box;
import net.minecraft.util.math.Direction;

import java.io.IOException;
import java.util.ArrayList;
import java.util.List;
import java.util.UUID;
import java.util.function.Consumer;

/**
 * The 1.12.2 entity types whose client box is not the centred dimensions box, through the real client
 * (golden {@code entity_boxes.jsonl.gz}): item frames (horizontal facings, any item, maps included),
 * paintings (every motive and facing, the even-size offset), leash knots and shulkers (attach face,
 * attached block, the peek the client animates; their spawn packet may carry the entity data). The same
 * machinery as {@link NonLivingTrackDump}: random spawn, move, look, teleport, entity data and destroy
 * packets handled by the real {@code ClientPlayNetworkHandler}, the client ticking between batches. Each
 * tick line lists every entity after the tick's packets, before the tick: position, rotation, the
 * client's bounding box and {@code getTargetingMargin}. Schema: oracle/README.md, "entity_boxes.jsonl.gz".
 */
final class EntityBoxDump {
    static final int CASES = 16;
    static final int TICKS = 60;
    private static final int ID_BASE = 100;
    private static final int ID_COUNT = 12;
    private static final int MAX_ENTITIES = 9;
    /** Object types (item frame 71, leash knot 77) and the shulker's mob type. */
    private static final int ITEM_FRAME = 71, LEASH_KNOT = 77, SHULKER = 69;
    private static final String[] POOL = {"item_frame", "item_frame", "painting", "painting", "leash_knot", "shulker", "shulker"};

    private EntityBoxDump() {}

    private static TrackedData<ItemStack> FRAME_ITEM;
    private static TrackedData<Integer> FRAME_ROTATION;
    private static TrackedData<Direction> ATTACH_FACE;
    private static TrackedData<Optional<BlockPos>> ATTACH_BLOCK;
    private static TrackedData<Byte> PEEK;
    private static TrackedData<Byte> COLOR;
    private static TrackedData<Byte> FLAGS;
    private static TrackedData<Boolean> NO_GRAVITY;

    @SuppressWarnings("unchecked")
    private static void init() {
        Harness.init();
        if (FRAME_ITEM != null) {
            return;
        }
        FRAME_ITEM = (TrackedData<ItemStack>) Reflect.get(ItemFrameEntity.class, null, "ITEM_STACK");
        FRAME_ROTATION = (TrackedData<Integer>) Reflect.get(ItemFrameEntity.class, null, "ROTATION");
        ATTACH_FACE = (TrackedData<Direction>) Reflect.get(ShulkerEntity.class, null, "field_14761");
        ATTACH_BLOCK = (TrackedData<Optional<BlockPos>>) Reflect.get(ShulkerEntity.class, null, "field_14764");
        PEEK = (TrackedData<Byte>) Reflect.get(ShulkerEntity.class, null, "field_14769");
        COLOR = (TrackedData<Byte>) Reflect.get(ShulkerEntity.class, null, "field_15060");
        FLAGS = (TrackedData<Byte>) Reflect.get(Entity.class, null, "FLAGS");
        NO_GRAVITY = (TrackedData<Boolean>) Reflect.get(Entity.class, null, "NO_GRAVITY");
    }

    static void lines(long seed, int cases, int ticks, Consumer<String> sink) {
        init();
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
        int k = 2 + ticks / 12;
        sc.fill(-16 * k, 59, -16 * k, 16 * k + 15, 59, 16 * k + 15, Blocks.STONE, 0);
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
        } else if (w < 40) {
            NonLivingTrackDump.move(c, e);
        } else if (w < 52) {
            NonLivingTrackDump.teleport(c, e);
        } else if (w < 92) {
            List<DataTracker.DataEntry<?>> v = data(c.rng, e, c.rng.chance(0.2) ? 0.9 : 0.45);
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
        UUID uuid = new UUID(r.nextLong(), r.nextLong());
        double x = NonLivingTrackDump.near(r, 0.5, 10), y = 60 + r.nextDouble() * 8, z = NonLivingTrackDump.near(r, 0.5, 10);
        if (r.chance(0.7)) {
            // A server sends block-attached entities at whole coordinates.
            x = Math.floor(x);
            y = Math.floor(y);
            z = Math.floor(z);
        }
        double fx = x, fy = y, fz = z;
        byte pitch = (byte) r.nextInt(256), yaw = (byte) r.nextInt(256);
        boolean shulker = false;
        switch (kind) {
            case "painting" -> {
                PaintingEntity.PaintingMotive[] motives = PaintingEntity.PaintingMotive.values();
                String title = motives[r.nextInt(motives.length)].name;
                BlockPos at = new BlockPos(fx, fy, fz);
                int facing = r.nextInt(4);
                NonLivingTrackDump.send(c, "spawn_entity_painting", PaintingSpawnS2CPacket::new, b -> {
                    b.writeVarInt(id);
                    b.writeUuid(uuid);
                    b.writeString(title);
                    b.writeBlockPos(at);
                    b.writeByte(facing);
                });
            }
            case "shulker" -> {
                shulker = true;
                byte head = (byte) r.nextInt(256);
                // The spawn packet carries the entity data a server has set (sometimes none).
                List<DataTracker.DataEntry<?>> meta = new ArrayList<>();
                if (r.chance(0.6)) {
                    meta.add(new DataTracker.DataEntry<>(ATTACH_FACE, r.pick(Direction.values())));
                    meta.add(new DataTracker.DataEntry<>(ATTACH_BLOCK, Optional.of(new BlockPos(fx, fy, fz))));
                    meta.add(new DataTracker.DataEntry<>(PEEK, (byte) (r.chance(0.5) ? 0 : r.range(0, 100))));
                }
                NonLivingTrackDump.send(c, "spawn_entity_living", MobSpawnS2CPacket::new, b -> {
                    b.writeVarInt(id);
                    b.writeUuid(uuid);
                    b.writeVarInt(SHULKER);
                    b.writeDouble(fx);
                    b.writeDouble(fy);
                    b.writeDouble(fz);
                    b.writeByte(yaw);
                    b.writeByte(pitch);
                    b.writeByte(head);
                    b.writeShort(0);
                    b.writeShort(0);
                    b.writeShort(0);
                    try {
                        DataTracker.method_12749(meta, b);
                    } catch (IOException ex) {
                        throw new IllegalStateException(ex);
                    }
                });
            }
            default -> {
                int type = kind.equals("item_frame") ? ITEM_FRAME : LEASH_KNOT;
                // An item frame's facing (Direction.fromHorizontal takes any int); a knot's data is unused.
                int data = kind.equals("item_frame") ? (r.chance(0.9) ? r.range(0, 3) : r.range(-9, 40)) : (r.chance(0.8) ? 0 : r.range(0, 5));
                NonLivingTrackDump.send(c, "spawn_entity", EntitySpawnS2CPacket::new, b -> {
                    b.writeVarInt(id);
                    b.writeUuid(uuid);
                    b.writeByte(type);
                    b.writeDouble(fx);
                    b.writeDouble(fy);
                    b.writeDouble(fz);
                    b.writeByte(pitch);
                    b.writeByte(yaw);
                    b.writeInt(data);
                    b.writeShort(0);
                    b.writeShort(0);
                    b.writeShort(0);
                });
            }
        }
        Entity e = c.run.world.getEntityById(id);
        if (e == null || e == c.run.player) {
            return;
        }
        NonLivingTrackDump.KINDS.put(id, kind);
        // The entity data a server sends with the spawn (a frame's item, a shulker's face and block).
        if (!shulker && r.chance(0.7)) {
            List<DataTracker.DataEntry<?>> v = data(r, e, 0.7);
            if (!v.isEmpty()) {
                NonLivingTrackDump.metadata(c, id, v);
            }
        }
    }

    private static List<DataTracker.DataEntry<?>> data(Rng r, Entity e, double p) {
        List<DataTracker.DataEntry<?>> v = new ArrayList<>();
        if (r.chance(0.12)) {
            v.add(new DataTracker.DataEntry<>(FLAGS, (byte) (r.nextInt(256) & ~0x40)));
        }
        if (r.chance(0.06)) {
            v.add(new DataTracker.DataEntry<>(NO_GRAVITY, r.chance(0.5)));
        }
        if (e instanceof ItemFrameEntity) {
            if (r.chance(p)) {
                v.add(new DataTracker.DataEntry<>(FRAME_ITEM, frameItem(r)));
            }
            if (r.chance(p * 0.4)) {
                v.add(new DataTracker.DataEntry<>(FRAME_ROTATION, r.range(0, 7)));
            }
        }
        if (e instanceof ShulkerEntity) {
            if (r.chance(p)) {
                v.add(new DataTracker.DataEntry<>(ATTACH_FACE, r.pick(Direction.values())));
            }
            if (r.chance(p * 0.8)) {
                Optional<BlockPos> at = Optional.absent();
                if (r.chance(0.85)) {
                    BlockPos base = new BlockPos(e);
                    at = Optional.of(r.chance(0.4) ? base : base.add(r.range(-2, 2), r.range(-1, 1), r.range(-2, 2)));
                }
                v.add(new DataTracker.DataEntry<>(ATTACH_BLOCK, at));
            }
            if (r.chance(p * 1.2)) {
                byte peek = (byte) switch (r.nextInt(6)) {
                    case 0 -> 0;
                    case 1 -> 100;
                    case 2 -> 30;
                    case 3 -> r.range(-128, 127);
                    default -> r.range(0, 100);
                };
                v.add(new DataTracker.DataEntry<>(PEEK, peek));
            }
            if (r.chance(p * 0.3)) {
                v.add(new DataTracker.DataEntry<>(COLOR, (byte) r.range(0, 16)));
            }
        }
        return v;
    }

    /** A framed item: empty, a plain item, a filled map (its id is the damage value). */
    private static ItemStack frameItem(Rng r) {
        return switch (r.nextInt(4)) {
            case 0 -> ItemStack.EMPTY;
            case 1 -> new ItemStack(Items.APPLE, r.range(1, 3));
            case 2 -> new ItemStack(Items.FILLED_MAP);
            default -> new ItemStack(Items.FILLED_MAP, 1, r.range(0, 9));
        };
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
            j.beginObject().field("id", e.getEntityId()).field("type", NonLivingTrackDump.kind(e));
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
