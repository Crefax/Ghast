package ghast.oracle.modern;

import ghast.oracle.Rng;
import it.unimi.dsi.fastutil.ints.IntArrayList;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.Holder;
import net.minecraft.core.Registry;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.network.protocol.game.ClientboundAddEntityPacket;
import net.minecraft.network.protocol.game.ClientboundRemoveEntitiesPacket;
import net.minecraft.network.protocol.game.ClientboundSetEntityDataPacket;
import net.minecraft.network.syncher.EntityDataAccessor;
import net.minecraft.network.syncher.EntityDataSerializers;
import net.minecraft.network.syncher.SynchedEntityData;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.EntityType;
import net.minecraft.world.entity.Interaction;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.entity.Pose;
import net.minecraft.world.entity.decoration.HangingEntity;
import net.minecraft.world.entity.decoration.ItemFrame;
import net.minecraft.world.entity.decoration.painting.Painting;
import net.minecraft.world.entity.decoration.painting.PaintingVariant;
import net.minecraft.world.entity.monster.Shulker;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.level.saveddata.maps.MapId;
import net.minecraft.world.phys.Vec3;
import java.util.ArrayList;
import java.util.List;
import java.util.Optional;
import java.util.UUID;
import java.util.function.Consumer;

/**
 * The entity types whose client box is not the centred dimensions box, through the real client
 * (golden {@code entity_boxes.jsonl.gz}, every modern version): item frames and glow item frames
 * (box from the block they hang on, the facing and a framed map), paintings (variant size, facing,
 * the even-size offset), leash knots, shulkers (attach face, the peek amount the client animates,
 * scale), interaction entities (width / height entity data) and wind charges (a lowered box).
 *
 * <p>Same machinery and schema as {@link EntityTrackDump} (cases of random entity packets handled
 * by the real {@code ClientPacketListener}, every entity recorded at pick time), with its own type
 * pool and actions, plus each entity's {@code getPickRadius} ({@code "pick_radius"}). Spawns put
 * hanging entities on whole block coordinates most of the time (as a server sends them) and the
 * entity data entries that move the box are sent often. What is left out, and why:
 * <ul>
 *   <li>Wind charges are removed at the start of the tick after their spawn: their client-side
 *       flight is projectile physics ({@code nonliving_tracking}), not box work.</li>
 *   <li>No passengers: a passenger's position comes from its vehicle (not modelled by the tracker).</li>
 *   <li>Paintings only get horizontal facings: a vertical one throws in {@code HangingEntity.setDirection}
 *       (a server never sends it).</li>
 * </ul>
 */
final class EntityBoxDump {
    private EntityBoxDump() {}

    static final int CASES = 24;
    static final int TICKS = 60;

    private static EntityType<?>[] POOL;
    private static EntityDataAccessor<Direction> DIRECTION;
    private static EntityDataAccessor<ItemStack> FRAME_ITEM;
    private static EntityDataAccessor<Integer> FRAME_ROTATION;
    private static EntityDataAccessor<Holder<PaintingVariant>> VARIANT;
    private static EntityDataAccessor<Direction> ATTACH_FACE;
    private static EntityDataAccessor<Byte> PEEK;
    private static EntityDataAccessor<Byte> COLOR;
    private static EntityDataAccessor<Float> WIDTH;
    private static EntityDataAccessor<Float> HEIGHT;
    private static EntityDataAccessor<Boolean> RESPONSE;
    private static EntityDataAccessor<Pose> POSE;
    private static EntityDataAccessor<Byte> FLAGS;
    private static EntityDataAccessor<Optional<BlockPos>> SLEEPING_POS;

    @SuppressWarnings("unchecked")
    static void init() {
        EntityTrackDump.init();
        if (POOL != null) {
            return;
        }
        POOL = new EntityType<?>[] {
            Reg.entity("item_frame"), Reg.entity("glow_item_frame"), Reg.entity("painting"), Reg.entity("painting"),
            Reg.entity("leash_knot"), Reg.entity("shulker"), Reg.entity("shulker"), Reg.entity("interaction"),
            Reg.entity("wind_charge"), Reg.entity("breeze_wind_charge"),
        };
        DIRECTION = (EntityDataAccessor<Direction>) Reflect.get(HangingEntity.class, null, "DATA_DIRECTION");
        FRAME_ITEM = (EntityDataAccessor<ItemStack>) Reflect.get(ItemFrame.class, null, "DATA_ITEM");
        FRAME_ROTATION = (EntityDataAccessor<Integer>) Reflect.get(ItemFrame.class, null, "DATA_ROTATION");
        VARIANT = (EntityDataAccessor<Holder<PaintingVariant>>) Reflect.get(Painting.class, null, "DATA_PAINTING_VARIANT_ID");
        ATTACH_FACE = (EntityDataAccessor<Direction>) Reflect.get(Shulker.class, null, "DATA_ATTACH_FACE_ID");
        PEEK = (EntityDataAccessor<Byte>) Reflect.get(Shulker.class, null, "DATA_PEEK_ID");
        COLOR = (EntityDataAccessor<Byte>) Reflect.get(Shulker.class, null, "DATA_COLOR_ID");
        WIDTH = (EntityDataAccessor<Float>) Reflect.get(Interaction.class, null, "DATA_WIDTH_ID");
        HEIGHT = (EntityDataAccessor<Float>) Reflect.get(Interaction.class, null, "DATA_HEIGHT_ID");
        RESPONSE = (EntityDataAccessor<Boolean>) Reflect.get(Interaction.class, null, "DATA_RESPONSE_ID");
        POSE = (EntityDataAccessor<Pose>) Reflect.get(Entity.class, null, "DATA_POSE");
        FLAGS = (EntityDataAccessor<Byte>) Reflect.get(Entity.class, null, "DATA_SHARED_FLAGS_ID");
        SLEEPING_POS = (EntityDataAccessor<Optional<BlockPos>>) Reflect.get(LivingEntity.class, null, "SLEEPING_POS_ID");
    }

    static void lines(long seed, int cases, int ticks, Consumer<String> sink) {
        init();
        for (int c = 0; c < cases; c++) {
            EntityTrackDump.one(seed ^ 0x626f786573L, c, ticks, sink, false, true);
        }
    }

    /** One tick's packets of a box case: wind charges of the last tick leave, then 1 - 4 actions. */
    static void tick(EntityTrackDump.Case c, int t) {
        IntArrayList charges = new IntArrayList();
        for (Entity e : EntityTrackDump.entities(c)) {
            String n = name(e.getType());
            if (n.endsWith("wind_charge")) {
                charges.add(e.getId());
            }
        }
        if (!charges.isEmpty()) {
            EntityTrackDump.sendPacket(c, "remove_entities", ClientboundRemoveEntitiesPacket.STREAM_CODEC,
                    new ClientboundRemoveEntitiesPacket(charges));
        }
        int actions = t == 0 ? 5 : c.rng.range(1, 4);
        for (int a = 0; a < actions; a++) {
            action(c, t == 0);
        }
    }

    static String name(EntityType<?> type) {
        return BuiltInRegistries.ENTITY_TYPE.getKey(type).getPath();
    }

    static void action(EntityTrackDump.Case c, boolean spawnOnly) {
        Rng r = c.rng;
        int n = EntityTrackDump.entities(c).size();
        double w = r.nextDouble() * 100;
        if (spawnOnly || n < 3 || w < (n < 10 ? 14 : 5)) {
            spawn(c);
        } else if (w < 34) {
            EntityTrackDump.move(c);
        } else if (w < 44) {
            EntityTrackDump.sync(c);
        } else if (w < 50) {
            EntityTrackDump.teleport(c);
        } else if (w < 86) {
            metadata(c);
        } else if (w < 92) {
            EntityTrackDump.attributes(c);
        } else if (w < 97) {
            EntityTrackDump.remove(c);
        } else {
            EntityTrackDump.chunk(c);
        }
    }

    private static void spawn(EntityTrackDump.Case c) {
        Rng r = c.rng;
        int id = EntityTrackDump.ID_BASE + r.nextInt(EntityTrackDump.ID_COUNT);
        EntityType<?> type = r.pick(POOL);
        String n = name(type);
        boolean hanging = n.endsWith("item_frame") || n.equals("painting") || n.equals("leash_knot");
        double x = EntityTrackDump.near(r, 0.5, 12), y = 61 + r.nextDouble() * 5, z = EntityTrackDump.near(r, 0.5, 12);
        if (hanging ? r.chance(0.8) : r.chance(0.2)) {
            // A server sends block-attached entities at their block's corner.
            x = Math.floor(x);
            y = Math.floor(y);
            z = Math.floor(z);
        }
        int data = 0;
        if (n.endsWith("item_frame")) {
            data = r.chance(0.9) ? r.range(0, 5) : r.range(6, 40);
        } else if (n.equals("painting")) {
            data = r.range(2, 5);
        } else if (r.chance(0.1)) {
            data = r.range(0, 5);
        }
        Vec3 movement = hanging || r.chance(0.5) ? Vec3.ZERO : EntityTrackDump.randomVelocity(r);
        byte xRot = (byte) r.nextInt(256), yRot = (byte) r.nextInt(256), head = (byte) r.nextInt(256);
        UUID uuid = new UUID(r.nextLong(), r.nextLong());
        double fx = x, fy = y, fz = z;
        int fd = data;
        EntityTrackDump.send(c, "add_entity", ClientboundAddEntityPacket.STREAM_CODEC, b -> {
            b.writeVarInt(id);
            b.writeUUID(uuid);
            b.writeVarInt(BuiltInRegistries.ENTITY_TYPE.getId(type));
            b.writeDouble(fx);
            b.writeDouble(fy);
            b.writeDouble(fz);
            Vec3.LP_STREAM_CODEC.encode(b, movement);
            b.writeByte(xRot);
            b.writeByte(yRot);
            b.writeByte(head);
            b.writeVarInt(fd);
        });
        c.rode.remove(id);
        Entity e = c.run.level.getEntity(id);
        // The entity data a server sends with the spawn (a painting's variant, a frame's item, ...).
        if (e != null && e.getType() == type && r.chance(0.7)) {
            metadataOf(c, e, 0.6);
        }
    }

    private static void metadata(EntityTrackDump.Case c) {
        Entity e = EntityTrackDump.anyEntity(c);
        if (e != null) {
            metadataOf(c, e, c.rng.chance(0.2) ? 0.9 : 0.45);
        }
    }

    private static void metadataOf(EntityTrackDump.Case c, Entity e, double p) {
        Rng r = c.rng;
        List<SynchedEntityData.DataValue<?>> values = new ArrayList<>();
        if (r.chance(0.15)) {
            values.add(SynchedEntityData.DataValue.create(FLAGS, (byte) (r.nextInt(256) & ~0x40)));
        }
        if (r.chance(0.08)) {
            values.add(SynchedEntityData.DataValue.create(POSE, r.pick(Pose.values())));
        }
        if (e instanceof HangingEntity && r.chance(p * 0.6)) {
            Direction d = e instanceof ItemFrame ? r.pick(Direction.values()) : Direction.from2DDataValue(r.nextInt(4));
            values.add(SynchedEntityData.DataValue.create(DIRECTION, d));
        }
        if (e instanceof ItemFrame) {
            if (r.chance(p)) {
                values.add(SynchedEntityData.DataValue.create(FRAME_ITEM, frameItem(r)));
            }
            if (r.chance(p * 0.4)) {
                values.add(SynchedEntityData.DataValue.create(FRAME_ROTATION, r.range(0, 7)));
            }
        }
        if (e instanceof Painting && r.chance(p * 1.3)) {
            values.add(SynchedEntityData.DataValue.create(VARIANT, variant(r)));
        }
        if (e instanceof Shulker) {
            if (r.chance(p)) {
                values.add(SynchedEntityData.DataValue.create(ATTACH_FACE, r.pick(Direction.values())));
            }
            if (r.chance(p * 1.2)) {
                byte peek = (byte) switch (r.nextInt(6)) {
                    case 0 -> 0;
                    case 1 -> 100;
                    case 2 -> 30;
                    case 3 -> r.range(-128, 127);
                    default -> r.range(0, 100);
                };
                values.add(SynchedEntityData.DataValue.create(PEEK, peek));
            }
            if (r.chance(p * 0.3)) {
                values.add(SynchedEntityData.DataValue.create(COLOR, (byte) r.range(0, 16)));
            }
            if (r.chance(p * 0.15)) {
                // setPosToBed is a setPos: the shulker snaps onto the block.
                BlockPos at = e.blockPosition().offset(r.range(-2, 2), r.range(-1, 1), r.range(-2, 2));
                values.add(SynchedEntityData.DataValue.create(SLEEPING_POS, r.chance(0.8) ? Optional.of(at) : Optional.empty()));
            }
        }
        if (e instanceof Interaction) {
            if (r.chance(p)) {
                values.add(SynchedEntityData.DataValue.create(WIDTH, size(r)));
            }
            if (r.chance(p)) {
                values.add(SynchedEntityData.DataValue.create(HEIGHT, size(r)));
            }
            if (r.chance(p * 0.3)) {
                values.add(SynchedEntityData.DataValue.create(RESPONSE, r.chance(0.5)));
            }
        }
        if (values.isEmpty()) {
            return;
        }
        EntityTrackDump.sendPacket(c, "set_entity_data", ClientboundSetEntityDataPacket.STREAM_CODEC,
                new ClientboundSetEntityDataPacket(e.getId(), values));
    }

    /** A framed item: empty, a plain item, a map with an id (the 1 x 1 map box), a map without one. */
    private static ItemStack frameItem(Rng r) {
        return switch (r.nextInt(5)) {
            case 0 -> ItemStack.EMPTY;
            case 1 -> new ItemStack(Reg.item("stone"), r.range(1, 3));
            case 2 -> new ItemStack(Reg.item("filled_map"));
            default -> {
                ItemStack s = new ItemStack(r.chance(0.8) ? Reg.item("filled_map") : Reg.item("compass"));
                s.set(DataComponents.MAP_ID, new MapId(r.range(0, 9)));
                yield s;
            }
        };
    }

    /** A registered painting variant by network id, sometimes an inline (direct) one. */
    private static Holder<PaintingVariant> variant(Rng r) {
        Registry<PaintingVariant> reg = Harness.listener.registryAccess().lookupOrThrow(Registries.PAINTING_VARIANT);
        if (r.chance(0.12)) {
            return Holder.direct(new PaintingVariant(r.range(1, 16), r.range(1, 16),
                    Identifier.withDefaultNamespace("oracle_" + r.nextInt(4)), Optional.empty(), Optional.empty()));
        }
        return reg.get(r.nextInt(reg.size())).orElseThrow();
    }

    /** An interaction width or height: the default 1, zero, small, large, rarely negative. */
    private static float size(Rng r) {
        return switch (r.nextInt(7)) {
            case 0 -> 1.0F;
            case 1 -> 0.0F;
            case 2 -> (float) (r.nextDouble() * 0.2);
            case 3 -> (float) (2 + r.nextDouble() * 6);
            case 4 -> (float) -(r.nextDouble() * 2);
            default -> (float) (r.nextDouble() * 3);
        };
    }
}
