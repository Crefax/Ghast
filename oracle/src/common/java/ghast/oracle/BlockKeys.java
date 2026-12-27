package ghast.oracle;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import java.util.function.Consumer;

/**
 * Which blockstates file and variant the numeric-id clients (1.8.9, 1.12.2) draw a block with
 * ({@code block_keys.jsonl.gz}): the key of every {@code id << 4 | meta} with nothing around it, and for the
 * blocks whose key also depends on what is around them every single neighbour that changes it plus random
 * surroundings. Schema: oracle/README.md, "Block keys".
 */
public final class BlockKeys {
    /** Random surroundings per block that depends on them. */
    private static final int SAMPLES = Integer.getInteger("ghast.oracle.keySamples", 40);

    private BlockKeys() {}

    /** The surroundings: 27 raw states around (and including) the block, index {@code x+1 + 3(z+1) + 9(y+1)}. */
    public static final int CENTRE = index(0, 0, 0);

    public static int index(int x, int y, int z) {
        return x + 1 + 3 * (z + 1) + 9 * (y + 1);
    }

    /** What a version's dump answers from the real client. */
    public interface Version {
        /** Highest block id. */
        int lastBlock();

        /** Registry name, or null for an unused id. */
        String name(int block);

        /** Whether chunk data can hold this raw value (another one reads as air). */
        boolean registered(int raw);

        /** Whether the block asks its surroundings before it is drawn. */
        boolean asks(int block);

        /** {@code file#variant} of the block in the middle, or null when the client has no model for it. */
        String key(int[] around);

        /** The faces (bits, {@link RenderFacts#FACES}) the client would draw of a model face culled there. */
        int drawn(int[] around);

        /** Extra lines (blocks whose key comes from a block entity). */
        default void extra(Keys keys, Consumer<String> sink) {}
    }

    /** Keys by number, written as a line the first time they are used. */
    public static final class Keys {
        private final Map<String, Integer> ids = new LinkedHashMap<>();
        private final Consumer<String> sink;

        Keys(Consumer<String> sink) {
            this.sink = sink;
        }

        public int id(String key) {
            if (key == null) {
                return -1;
            }
            Integer id = ids.get(key);
            if (id == null) {
                id = ids.size();
                ids.put(key, id);
                int hash = key.indexOf('#');
                sink.accept(new Json().beginObject().field("type", "key").field("id", id).field("file", key.substring(0, hash))
                        .field("variant", key.substring(hash + 1)).endObject().toString());
            }
            return id;
        }
    }

    public static void write(String version, Version v, Consumer<String> sink) {
        sink.accept(new Json().beginObject().field("type", "block_keys").field("version", version).endObject().toString());
        Keys keys = new Keys(sink);
        List<Integer> registered = new ArrayList<>();
        for (int raw = 0; raw < v.lastBlock() + 1 << 4; raw++) {
            if (v.name(raw >> 4) != null && v.registered(raw)) {
                registered.add(raw);
            }
        }
        List<Integer> asking = new ArrayList<>();
        for (int block = 0; block <= v.lastBlock(); block++) {
            if (v.name(block) == null) {
                continue;
            }
            int[] ids = new int[16];
            for (int meta = 0; meta < 16; meta++) {
                ids[meta] = v.registered(block << 4 | meta) ? keys.id(v.key(alone(block << 4 | meta))) : -1;
            }
            Json j = new Json().beginObject().field("type", "block").field("id", block).field("name", v.name(block));
            j.key("keys").beginArray();
            for (int id : ids) {
                j.value(id);
            }
            sink.accept(j.endArray().field("asks", v.asks(block)).endObject().toString());
            if (v.asks(block)) {
                asking.add(block);
            }
        }
        for (int block : asking) {
            block(v, keys, registered, block, sink);
        }
        v.extra(keys, sink);
    }

    private static int[] alone(int raw) {
        int[] around = new int[27];
        around[CENTRE] = raw;
        return around;
    }

    private static void block(Version v, Keys keys, List<Integer> registered, int block, Consumer<String> sink) {
        // Per position the neighbours that change some state's key.
        Map<Integer, List<Integer>> changers = new TreeMap<>();
        List<Integer> states = new ArrayList<>();
        for (int meta = 0; meta < 16; meta++) {
            int raw = block << 4 | meta;
            if (!v.registered(raw)) {
                continue;
            }
            states.add(raw);
            String own = v.key(alone(raw));
            for (int at = 0; at < 27; at++) {
                if (at == CENTRE) {
                    continue;
                }
                Map<String, List<Integer>> by = new LinkedHashMap<>();
                int[] around = alone(raw);
                for (int n : registered) {
                    around[at] = n;
                    String k = v.key(around);
                    if (!String.valueOf(k).equals(String.valueOf(own))) {
                        by.computeIfAbsent(k, x -> new ArrayList<>()).add(n);
                    }
                }
                for (Map.Entry<String, List<Integer>> e : by.entrySet()) {
                    changers.computeIfAbsent(at, x -> new ArrayList<>()).addAll(e.getValue());
                    int id = keys.id(e.getKey());
                    Json j = new Json().beginObject().field("type", "single").field("state", raw);
                    offset(j.key("at"), at);
                    j.field("key", id);
                    ranges(j.key("neighbours"), e.getValue());
                    sink.accept(j.endObject().toString());
                }
            }
        }
        Rng rng = new Rng(0x6b657973L * 31 + block);
        for (int i = 0; i < SAMPLES && !changers.isEmpty(); i++) {
            int[] around = alone(states.get(rng.nextInt(states.size())));
            for (int at = 0; at < 27; at++) {
                if (at == CENTRE) {
                    continue;
                }
                List<Integer> c = changers.get(at);
                double p = rng.nextDouble();
                if (c != null && p < 0.5) {
                    around[at] = c.get(rng.nextInt(c.size()));
                } else if (p < 0.6) {
                    around[at] = states.get(rng.nextInt(states.size()));
                } else if (p < 0.75) {
                    around[at] = registered.get(rng.nextInt(registered.size()));
                }
            }
            int id = keys.id(v.key(around));
            Json j = new Json().beginObject().field("type", "sample").field("state", around[CENTRE]);
            j.key("around").beginArray();
            for (int raw : around) {
                j.value(raw);
            }
            sink.accept(j.endArray().field("key", id).field("drawn", v.drawn(around)).endObject().toString());
        }
    }

    private static void offset(Json j, int at) {
        j.beginArray().value(at % 3 - 1).value(at / 9 - 1).value(at / 3 % 3 - 1).endArray();
    }

    /** Raw states as [first, last] pairs. */
    private static void ranges(Json j, List<Integer> raws) {
        j.beginArray();
        for (int i = 0; i < raws.size(); ) {
            int k = i;
            while (k + 1 < raws.size() && raws.get(k + 1) == raws.get(k) + 1) {
                k++;
            }
            j.beginArray().value(raws.get(i)).value(raws.get(k)).endArray();
            i = k + 1;
        }
        j.endArray();
    }
}
