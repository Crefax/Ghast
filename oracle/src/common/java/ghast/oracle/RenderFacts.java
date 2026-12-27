package ghast.oracle;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.function.Consumer;

/**
 * The version-independent half of the render fact dumps ({@code render_facts.jsonl.gz}): what a renderer
 * needs to know of a block state besides its model. A version's {@code RenderDump} reads the facts from
 * the real client; this class numbers the side shapes, finds the groups of blocks that hide the faces
 * between them, writes the lines, and checks that one rule over the numbers gives the client's own
 * answer to "is this face drawn" (the dump fails when it does not). Schema: oracle/README.md, "Render facts".
 */
public final class RenderFacts {
    /** Faces in the order of vanilla's direction ordinals; {@code face ^ 1} is the opposite one. */
    public static final String[] FACES = {"down", "up", "north", "south", "west", "east"};

    /** Side shape 0: the state has none (it never covers, or is never covered by a partial side). */
    public static final int NONE = 0;
    /** Side shape 1: covers any face, also one of a state that has no side shape itself. */
    public static final int WHOLE = 1;
    /** Side shape 2, own sides only: the face is never drawn, whatever is behind it. */
    public static final int NEVER = 2;

    /** Random (state, neighbour, face) triples checked on top of the exhaustive pairs. */
    private static final int RANDOM_CHECKS = 3_000_000;

    private RenderFacts() {}

    /** One state's facts. */
    public static final class Facts {
        /** Block light given off, and light lost on entering (15 = none gets in). */
        public int emission, dampening;
        /** The brightness the state gives to ambient occlusion corners. */
        public float shade;
        /** Drawn from a block model (not invisible, a fluid, or drawn by a block entity renderer only). */
        public boolean model;
        /** An opaque full cube: hides what is behind it and closes a section's visibility graph. */
        public boolean solid;
        /** The collision shape is a full cube (moves the ambient occlusion samples of inner faces outwards). */
        public boolean fullCollision;
        /** Vanilla's "sky light passes down" answer. */
        public boolean propagatesSky;
        /** Light is stopped by the state's side shapes, not by its dampening alone. */
        public boolean shapeLight;
        /** Ambient occlusion looks past the state at a corner. */
        public boolean permeable;
        /** Drawn at full brightness. */
        public boolean emissive;
        /** Lit by the brightest neighbour (before 1.13). */
        public boolean neighbourLight;
        /** Render layer name, or null where the client takes it from the texture. */
        public String layer;
        /** Side shapes: what must be covered for the own face to be hidden, and what the state covers. */
        public final int[] own = new int[6], cover = new int[6];
        /**
         * Filled by {@link #write}, per face: 0, or the group whose members hide the faces between them (the
         * neighbour's opposite face is in the same group). The numbers of different axes are unrelated.
         */
        final int[] group = new int[6];

        String key() {
            return emission + "," + dampening + "," + shade + "," + model + solid + fullCollision + propagatesSky + shapeLight
                    + permeable + emissive + neighbourLight + layer + Arrays.toString(own) + Arrays.toString(cover) + Arrays.toString(group);
        }
    }

    /** What a version's dump answers from the real client. */
    public interface Version {
        /** Number of blocks, and per block its name (null: an unused id), first state id and number of state ids. */
        int blocks();

        String name(int block);

        int first(int block);

        int size(int block);

        /** The state's facts, or null when the version has no such state (unused metadata). */
        Facts read(int state);

        /** Whether the state's block hides faces against some neighbours by a rule of its own. */
        boolean hasRule(int state);

        /** That rule: the face towards {@code neighbour} is hidden although nothing covers it. */
        boolean skips(int state, int neighbour, int face);

        /** The client's whole decision for a model face that is culled on {@code face}. */
        boolean drawn(int state, int neighbour, int face);

        /** False where the state's models have no face culled on that side then, so that the client never asks. */
        default boolean asked(int state, int neighbour, int face) {
            return true;
        }
    }

    /** Side shapes as 16 x 16 masks, numbered by first use. */
    public static final class Sides {
        private final Map<String, Integer> ids = new LinkedHashMap<>();
        private final List<int[]> rows = new ArrayList<>(List.of(new int[16], full(), full()));

        private static int[] full() {
            int[] r = new int[16];
            Arrays.fill(r, 0xffff);
            return r;
        }

        /**
         * The number of the side that {@code boxes} (min x, y, z, max x, y, z) leave on {@code face}'s
         * plane: rows are z on the down and up faces and y on the others, columns are x, or z on the west
         * and east faces. The boxes must lie on the 1/16 grid.
         */
        public int mask(int face, List<double[]> boxes) {
            return number(face, boxes, false);
        }

        /** The same for boxes off the grid: every cell they touch counts. */
        public int touched(int face, List<double[]> boxes) {
            return number(face, boxes, true);
        }

        public boolean isFull(int id) {
            return Arrays.equals(rows.get(id), rows.get(WHOLE));
        }

        private int number(int face, List<double[]> boxes, boolean touched) {
            int u = face >= 4 ? 2 : 0, v = face < 2 ? 2 : 1;
            int[] r = new int[16];
            for (double[] b : boxes) {
                if (touched) {
                    b = b.clone();
                    for (int i = 0; i < 6; i++) {
                        double c = b[i] * 16;
                        c = i < 3 ? Math.floor(c + 1e-5) : Math.ceil(c - 1e-5);
                        b[i] = Math.max(0, Math.min(16, c)) / 16;
                    }
                }
                int u0 = grid(b[u]), u1 = grid(b[u + 3]), v0 = grid(b[v]), v1 = grid(b[v + 3]);
                for (int y = v0; y < v1; y++) {
                    r[y] |= (1 << u1) - (1 << u0);
                }
            }
            String k = hex(r);
            Integer id = ids.get(k);
            if (id == null) {
                id = rows.size();
                ids.put(k, id);
                rows.add(r);
            }
            return id;
        }

        private static int grid(double c) {
            double s = c * 16;
            long g = Math.round(s);
            if (Math.abs(s - g) > 1e-5 || g < 0 || g > 16) {
                throw new IllegalStateException("side coordinate " + c + " is not on the 1/16 grid");
            }
            return (int) g;
        }

        private static String hex(int[] r) {
            StringBuilder s = new StringBuilder(64);
            for (int x : r) {
                s.append(String.format("%04x", x));
            }
            return s.toString();
        }

        /** Whether every cell of side {@code a} is in side {@code b}. */
        boolean within(int a, int b) {
            for (int i = 0; i < 16; i++) {
                if ((rows.get(a)[i] & ~rows.get(b)[i]) != 0) {
                    return false;
                }
            }
            return true;
        }
    }

    /** The one rule every version's tables follow (also implemented by {@code ghast_data::render}). */
    static boolean hidden(Sides sides, Facts a, Facts b, int face) {
        if (a.group[face] != 0 && a.group[face] == b.group[face ^ 1]) {
            return true;
        }
        int cover = b.cover[face ^ 1], own = a.own[face];
        return own == NEVER || cover == WHOLE || cover != NONE && own != NONE && sides.within(own, cover);
    }

    /** Reads every state, checks the rule and writes the dump. */
    public static void write(String version, Version v, Sides sides, Consumer<String> sink) {
        int n = 0;
        for (int b = 0; b < v.blocks(); b++) {
            n = Math.max(n, v.first(b) + v.size(b));
        }
        Facts[] facts = new Facts[n];
        int states = 0;
        for (int i = 0; i < n; i++) {
            facts[i] = v.read(i);
            states += facts[i] == null ? 0 : 1;
        }
        groups(v, facts);

        Map<String, Integer> distinct = new LinkedHashMap<>();
        List<Integer> representatives = new ArrayList<>();
        int[] fact = new int[n];
        for (int i = 0; i < n; i++) {
            if (facts[i] == null) {
                fact[i] = -1;
                continue;
            }
            Integer id = distinct.get(facts[i].key());
            if (id == null) {
                id = distinct.size();
                distinct.put(facts[i].key(), id);
                representatives.add(i);
            }
            fact[i] = id;
        }

        Json head = new Json().beginObject().field("type", "render_facts").field("version", version);
        head.field("blocks", java.util.stream.IntStream.range(0, v.blocks()).filter(b -> v.name(b) != null).count()).field("states", states).field("facts", distinct.size());
        head.key("faces").beginArray();
        for (String f : FACES) {
            head.value(f);
        }
        sink.accept(head.endArray().endObject().toString());
        for (int i = NEVER + 1; i < sides.rows.size(); i++) {
            sink.accept(new Json().beginObject().field("type", "side").field("id", i).field("rows", Sides.hex(sides.rows.get(i)))
                    .endObject().toString());
        }
        for (int i = 0; i < representatives.size(); i++) {
            sink.accept(line(i, facts[representatives.get(i)]));
        }
        for (int b = 0; b < v.blocks(); b++) {
            if (v.name(b) == null) {
                continue;
            }
            Json j = new Json().beginObject().field("type", "block").field("name", v.name(b)).field("first", v.first(b));
            j.key("facts").beginArray();
            for (int i = v.first(b); i < v.first(b) + v.size(b); i++) {
                j.value(fact[i]);
            }
            sink.accept(j.endArray().endObject().toString());
        }
        sink.accept(check(v, sides, facts, representatives));
    }

    private static String line(int id, Facts f) {
        Json j = new Json().beginObject().field("type", "facts").field("id", id);
        j.field("emission", f.emission).field("dampening", f.dampening).fieldF32("shade", f.shade);
        j.key("flags").beginArray();
        boolean[] on = {f.model, f.solid, f.fullCollision, f.propagatesSky, f.shapeLight, f.permeable, f.emissive, f.neighbourLight};
        String[] names = {"model", "solid", "full_collision", "propagates_sky", "shape_light", "permeable", "emissive", "neighbour_light"};
        for (int i = 0; i < on.length; i++) {
            if (on[i]) {
                j.value(names[i]);
            }
        }
        j.endArray();
        if (f.layer != null) {
            j.field("layer", f.layer);
        }
        ints(j, "own", f.own);
        ints(j, "cover", f.cover);
        if (Arrays.stream(f.group).anyMatch(g -> g != 0)) {
            ints(j, "groups", f.group);
        }
        return j.endObject().toString();
    }

    private static void ints(Json j, String key, int[] values) {
        j.key(key).beginArray();
        for (int x : values) {
            j.value(x);
        }
        j.endArray();
    }

    /**
     * Joins the faces that hide each other by the blocks' own rules: a node is (state, face), and a rule that
     * hides {@code face} of a against b joins (a, face) with (b, opposite face). A group is numbered by the
     * first state in it, so that a block whose six faces behave alike has one number.
     */
    private static void groups(Version v, Facts[] facts) {
        List<Integer> with = new ArrayList<>();
        for (int i = 0; i < facts.length; i++) {
            if (facts[i] != null && facts[i].model && v.hasRule(i)) {
                with.add(i);
            }
        }
        int[] parent = new int[with.size() * 6];
        Arrays.setAll(parent, i -> i);
        boolean[] hides = new boolean[parent.length];
        for (int a = 0; a < with.size(); a++) {
            for (int b = 0; b < with.size(); b++) {
                for (int face = 0; face < 6; face++) {
                    if (v.skips(with.get(a), with.get(b), face)) {
                        hides[a * 6 + face] = true;
                        int ra = root(parent, a * 6 + face), rb = root(parent, b * 6 + (face ^ 1));
                        parent[Math.max(ra, rb)] = Math.min(ra, rb);
                    }
                }
            }
        }
        Map<Integer, Integer> numbers = new LinkedHashMap<>();
        for (int i = 0; i < parent.length; i++) {
            if (hides[i]) {
                int first = root(parent, i) / 6;
                numbers.putIfAbsent(first, numbers.size() + 1);
                facts[with.get(i / 6)].group[i % 6] = numbers.get(first);
            }
        }
    }

    private static int root(int[] parent, int i) {
        while (parent[i] != i) {
            i = parent[i];
        }
        return i;
    }

    /**
     * Compares {@link #hidden} with the client for every pair of representatives (one state per distinct
     * facts), for every state with a rule of its own against every state, and for random pairs. The line
     * carries the representatives and the FNV-1a hash of the client's answers, one byte per pair (bit
     * {@code face} = drawn), so that the generated tables can be checked against it without Java.
     */
    private static String check(Version v, Sides sides, Facts[] facts, List<Integer> representatives) {
        List<String> wrong = new ArrayList<>();
        long hash = 0xcbf29ce484222325L;
        long drawn = 0, pairs = 0;
        List<Integer> models = representatives.stream().filter(i -> facts[i].model).toList();
        for (int a : models) {
            for (int b : representatives) {
                int bits = 0;
                for (int face = 0; face < 6; face++) {
                    boolean d = compare(v, sides, facts, a, b, face, wrong);
                    bits |= d ? 1 << face : 0;
                    drawn += d ? 1 : 0;
                }
                hash = (hash ^ bits) * 0x100000001b3L;
                pairs++;
            }
        }
        List<Integer> all = new ArrayList<>();
        for (int i = 0; i < facts.length; i++) {
            if (facts[i] != null) {
                all.add(i);
            }
        }
        for (int a : all) {
            if (facts[a].model && v.hasRule(a)) {
                for (int b : all) {
                    for (int face = 0; face < 6; face++) {
                        compare(v, sides, facts, a, b, face, wrong);
                    }
                }
            }
        }
        List<Integer> anyModel = new ArrayList<>(all);
        anyModel.removeIf(i -> !facts[i].model);
        Rng rng = new Rng(1);
        for (int i = 0; i < RANDOM_CHECKS; i++) {
            compare(v, sides, facts, anyModel.get(rng.nextInt(anyModel.size())), all.get(rng.nextInt(all.size())), rng.nextInt(6), wrong);
        }
        if (!wrong.isEmpty()) {
            Collections.sort(wrong);
            throw new IllegalStateException(wrong.size() + "+ faces differ from the client:\n" + String.join("\n", wrong));
        }
        Json j = new Json().beginObject().field("type", "faces_check").field("pairs", pairs).field("drawn", drawn);
        j.field("fnv1a", String.format("%016x", hash));
        j.key("states").beginArray();
        for (int i : representatives) {
            j.value(i);
        }
        return j.endArray().endObject().toString();
    }

    private static boolean compare(Version v, Sides sides, Facts[] facts, int a, int b, int face, List<String> wrong) {
        if (!v.asked(a, b, face)) {
            return !hidden(sides, facts[a], facts[b], face);
        }
        boolean d = v.drawn(a, b, face);
        if (d == hidden(sides, facts[a], facts[b], face) && wrong.size() < 200) {
            wrong.add(describe(v, a) + " " + FACES[face] + " against " + describe(v, b) + ": the client " + (d ? "draws" : "hides") + " it");
        }
        return d;
    }

    private static String describe(Version v, int state) {
        for (int b = 0; b < v.blocks(); b++) {
            if (state >= v.first(b) && state < v.first(b) + v.size(b)) {
                return v.name(b) + "#" + (state - v.first(b));
            }
        }
        return "#" + state;
    }
}
