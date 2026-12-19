package ghast.oracle.v1_12_2;

import ghast.oracle.Json;
import ghast.oracle.Rng;
import io.netty.buffer.Unpooled;
import net.minecraft.block.material.MaterialColor;
import net.minecraft.class_3082;
import net.minecraft.item.map.MapState;
import net.minecraft.network.packet.s2c.play.MapUpdateS2CPacket;
import net.minecraft.util.PacketByteBuf;

import java.io.IOException;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.function.Consumer;

/**
 * {@code map_data.jsonl.gz}: map items as the real 1.12.2 client keeps and draws them (the 1.8.9
 * schema, see that version's {@code MapDump}), plus {@code {"type":"decoration"}} lines: the icon
 * types ({@code class_3082.class_3083}, Legacy Yarn has no name for the map icon class) by id
 * with their enum constant names, and {@code tracking} (the packet's tracking-position flag the
 * map state keeps) on the packet lines. The icon type of the wire's high nibble is clamped into
 * the enum's range by {@code class_3083.method_13826}.
 *
 * <p>Real: the packet's constructor, write, read and apply, {@code MapState}, the map icon class,
 * {@code MaterialColor}. Faked: the client world's state storage (a map by id) and the renderer
 * (its per-pixel branch, {@code MapRenderer}'s texture update, is reproduced for the colour lines).
 */
final class MapDump {
    private MapDump() {}

    static void lines(Consumer<String> sink) throws IOException {
        for (int b = 0; b < 256; b++) {
            Json j = new Json().beginObject().field("type", "color").field("packed", b);
            if (b / 4 == 0) {
                // The texture update: (i + i / 128 & 1) * 8 + 16 << 24 for pixel index i.
                j.field("argb", (long) (16 << 24)).field("argb_odd", (long) (24 << 24));
            } else {
                MaterialColor c = MaterialColor.COLORS[b / 4];
                if (c == null) {
                    j.key("argb").raw("null");
                } else {
                    j.field("argb", c.getRenderColor(b & 3) & 0xFFFFFFFFL);
                }
            }
            sink.accept(j.endObject().toString());
        }
        class_3082.class_3083[] types = class_3082.class_3083.values();
        for (class_3082.class_3083 t : types) {
            sink.accept(new Json().beginObject().field("type", "decoration").field("id", t.method_13825())
                    .field("name", t.name().toLowerCase(Locale.ROOT)).endObject().toString());
        }
        Rng rng = new Rng(0x6d61705f646174L);
        Map<Integer, MapState> states = new HashMap<>();
        byte[] src = new byte[16384];
        int[][] steps = {
            // id, scale, icons, x, z, width, height, tracking
            {7, 2, 3, 0, 0, 128, 128, 1},
            {7, 2, 0, 10, 100, 30, 28, 0},
            {7, 2, 1, 127, 0, 1, 128, 1},
            {7, 4, 0, 0, 0, 0, 0, 1},
            {7, 1, 2, 0, 0, 128, 1, 0},
            {300, 0, 0, 64, 64, 16, 16, 1},
            {7, 3, 0, 5, 5, 3, 2, 1},
            {-1, 0, 1, 0, 0, 2, 2, 0},
        };
        for (int[] s : steps) {
            // Every byte value, in a pattern that compresses (the golden holds the bodies).
            int base = rng.nextInt(256);
            for (int i = 0; i < src.length; i++) {
                src[i] = (byte) (base + (i % 128) * 3 + (i / 128) * 5);
            }
            List<class_3082> icons = new ArrayList<>();
            for (int i = 0; i < s[2]; i++) {
                icons.add(new class_3082(types[rng.nextInt(types.length)], (byte) rng.nextInt(256), (byte) rng.nextInt(256), (byte) rng.nextInt(16)));
            }
            MapUpdateS2CPacket sent = new MapUpdateS2CPacket(s[0], (byte) s[1], s[7] != 0, icons, src, s[3], s[4], s[5], s[6]);
            PacketByteBuf out = new PacketByteBuf(Unpooled.buffer());
            sent.write(out);
            byte[] body = new byte[out.readableBytes()];
            out.getBytes(0, body);
            apply(body, states, sink);
        }
        // A hand-written body: icon type nibble 15, past the enum (the read clamps it to the last type).
        apply(new byte[] {9, 0, 1, 1, (byte) 0xF3, 5, 6, 0}, states, sink);
    }

    /** Reads a body with the real packet, applies it like the network handler, writes the map's state. */
    private static void apply(byte[] body, Map<Integer, MapState> states, Consumer<String> sink) throws IOException {
        MapUpdateS2CPacket p = new MapUpdateS2CPacket();
        p.read(new PacketByteBuf(Unpooled.wrappedBuffer(body)));
        MapState state = states.computeIfAbsent(p.getId(), id -> new MapState("map_" + id));
        p.apply(state);
        Json j = new Json().beginObject().field("type", "packet").field("body", hex(body))
                .field("map", p.getId()).field("scale", state.scale).field("tracking", state.trackingPosition);
        j.key("icons").beginArray();
        for (class_3082 icon : state.icons.values()) {
            j.beginObject().field("type", icon.method_13819()).field("x", icon.method_13821()).field("z", icon.method_13822())
                    .field("rotation", icon.method_13823()).endObject();
        }
        j.endArray().field("colors_fnv", fnv(state.colors));
        sink.accept(j.endObject().toString());
    }

    static String hex(byte[] b) {
        StringBuilder sb = new StringBuilder(b.length * 2);
        for (byte x : b) {
            sb.append(Character.forDigit((x >> 4) & 15, 16)).append(Character.forDigit(x & 15, 16));
        }
        return sb.toString();
    }

    /** FNV-1a 64 of the bytes, lowercase hex without leading zeros. */
    static String fnv(byte[] b) {
        long h = 0xcbf29ce484222325L;
        for (byte x : b) {
            h ^= x & 0xFF;
            h *= 0x100000001b3L;
        }
        return Long.toHexString(h);
    }
}
