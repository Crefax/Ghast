package ghast.oracle.modern;

import ghast.oracle.Json;
import ghast.oracle.Scenario;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.syncher.EntityDataAccessor;
import net.minecraft.network.syncher.EntityDataSerializer;
import net.minecraft.network.syncher.EntityDataSerializers;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.EntitySpawnReason;
import net.minecraft.world.entity.EntityType;

import java.lang.reflect.Field;
import java.lang.reflect.Modifier;
import java.util.Map;
import java.util.TreeMap;
import java.util.function.Consumer;

/**
 * What each synched data index of an entity type is: the accessor constant that has the index, with its
 * serializer, over the class chain of the type's client instance. Schema: oracle/README.md,
 * "entity_data_names.jsonl.gz".
 */
final class EntityDataNames {
    private EntityDataNames() {}

    static void lines(Consumer<String> sink) {
        // (the run first: it bootstraps the game)
        Harness.Run run = new Harness.Run(new Scenario("entity_data_names").spawn(0.5, 100, 0.5, 0, 0));
        try {
            for (Field f : EntityDataSerializers.class.getDeclaredFields()) {
                if (Modifier.isStatic(f.getModifiers()) && f.getType() == EntityDataSerializer.class) {
                    f.setAccessible(true);
                    int id = EntityDataSerializers.getSerializedId((EntityDataSerializer<?>) f.get(null));
                    sink.accept(new Json().beginObject().field("type", "serializer").field("id", id)
                            .field("name", f.getName()).endObject().toString());
                }
            }
            for (EntityType<?> type : BuiltInRegistries.ENTITY_TYPE) {
                String name = BuiltInRegistries.ENTITY_TYPE.getKey(type).toString();
                Entity e = type == Reg.entity("player") ? run.player : create(type, run);
                Json j = new Json().beginObject().field("type", "entity_data")
                        .field("id", BuiltInRegistries.ENTITY_TYPE.getId(type)).field("name", name);
                if (e == null) {
                    sink.accept(j.field("error", "no client instance").endObject().toString());
                    continue;
                }
                j.key("fields").beginArray();
                for (Map.Entry<Integer, Object[]> f : accessors(e.getClass()).entrySet()) {
                    j.beginArray().value(f.getKey()).value((int) f.getValue()[0]).value((String) f.getValue()[1])
                            .value((String) f.getValue()[2]).endArray();
                }
                sink.accept(j.endArray().endObject().toString());
            }
        } catch (IllegalAccessException ex) {
            throw new IllegalStateException(ex);
        }
    }

    private static Entity create(EntityType<?> type, Harness.Run run) {
        try {
            return type.create(run.level, EntitySpawnReason.LOAD);
        } catch (RuntimeException ex) {
            return null;
        }
    }

    /** Index to {serializer id, declaring class, constant} of every accessor constant of the class chain. */
    private static Map<Integer, Object[]> accessors(Class<?> type) throws IllegalAccessException {
        Map<Integer, Object[]> out = new TreeMap<>();
        for (Class<?> c = type; c != null; c = c.getSuperclass()) {
            for (Field f : c.getDeclaredFields()) {
                if (!Modifier.isStatic(f.getModifiers()) || f.getType() != EntityDataAccessor.class) {
                    continue;
                }
                f.setAccessible(true);
                EntityDataAccessor<?> a = (EntityDataAccessor<?>) f.get(null);
                Object[] old = out.put(a.id(), new Object[] {
                        EntityDataSerializers.getSerializedId(a.serializer()), c.getSimpleName(), f.getName()});
                if (old != null) {
                    throw new IllegalStateException("index " + a.id() + " twice in " + type);
                }
            }
        }
        return out;
    }
}
