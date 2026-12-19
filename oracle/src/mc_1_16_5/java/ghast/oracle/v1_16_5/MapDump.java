package ghast.oracle.v1_16_5;

import ghast.oracle.Json;
import ghast.oracle.Rng;
import io.netty.buffer.Unpooled;
import net.minecraft.block.MapColor;
import net.minecraft.item.map.MapIcon;
import net.minecraft.item.map.MapState;
import net.minecraft.network.PacketByteBuf;
import net.minecraft.network.packet.s2c.play.MapUpdateS2CPacket;
import net.minecraft.text.LiteralText;

import java.io.IOException;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.function.Consumer;

/**
 * {@code map_data.jsonl.gz}: map items as the real 1.16.5 client keeps and draws them (the 1.8.9
 * schema, see that version's {@code MapDump}), with {@code {"type":"decoration"}} lines (the
 * {@code MapIcon.Type} constants by id) and, on the packet lines, the map state's
 * {@code showIcons} ({@code tracking}) and {@code locked} flags and each icon's name
 * ({@code Text.getString()}, {@code null} without one).
 *
 * <p>Colours: {@code MapRenderer.MapTexture.updateTexture} writes 0 for a byte whose base colour
 * is 0, else {@code MapColor.COLORS[b / 4].getRenderColor(b & 3)}, which is in the native image's
 * ABGR order; the lines hold it as ARGB (red and blue swapped back) like the other versions.
 *
 * <p>Real: the packet's constructor, write, read and apply, {@code MapState}, {@code MapIcon},
 * {@code MapColor}. Faked: the client world's state storage (a map by id) and the renderer.
 */
final class MapDump {
    private MapDump() {}

    static void lines(Consumer<String> sink) throws IOException {
        for (int b = 0; b < 256; b++) {
            Json j = new Json().beginObject().field("type", "color").field("packed", b);
            if (b / 4 == 0) {
                j.field("argb", 0);
            } else {
                MapColor c = MapColor.COLORS[b / 4];
                if (c == null) {
                    j.key("argb").raw("null");
                } else {
                    int abgr = c.getRenderColor(b & 3);
                    int argb = (abgr & 0xFF00FF00) | (abgr >> 16 & 0xFF) | (abgr & 0xFF) << 16;
                    j.field("argb", argb & 0xFFFFFFFFL);
                }
            }
            sink.accept(j.endObject().toString());
        }
        MapIcon.Type[] types = MapIcon.Type.values();
        for (MapIcon.Type t : types) {
            sink.accept(new Json().beginObject().field("type", "decoration").field("id", t.getId())
                    .field("name", t.name().toLowerCase(Locale.ROOT)).endObject().toString());
        }
        Rng rng = new Rng(0x6d61705f646174L);
        Map<Integer, MapState> states = new HashMap<>();
        byte[] src = new byte[16384];
        int[][] steps = {
            // id, scale, icons, x, z, width, height, showIcons, locked
            {7, 2, 3, 0, 0, 128, 128, 1, 0},
            {7, 2, 0, 10, 100, 30, 28, 0, 0},
            {7, 2, 1, 127, 0, 1, 128, 1, 1},
            {7, 4, 0, 0, 0, 0, 0, 1, 0},
            {7, 1, 2, 0, 0, 128, 1, 0, 0},
            {300, 0, 0, 64, 64, 16, 16, 1, 1},
            {7, 3, 0, 5, 5, 3, 2, 1, 0},
            {-1, 0, 1, 0, 0, 2, 2, 0, 0},
        };
        for (int[] s : steps) {
            // Every byte value, in a pattern that compresses (the golden holds the bodies).
            int base = rng.nextInt(256);
            for (int i = 0; i < src.length; i++) {
                src[i] = (byte) (base + (i % 128) * 3 + (i / 128) * 5);
            }
            List<MapIcon> icons = new ArrayList<>();
            for (int i = 0; i < s[2]; i++) {
                LiteralText name = i % 2 == 0 ? new LiteralText("Captcha " + i) : null;
                icons.add(new MapIcon(types[rng.nextInt(types.length)], (byte) rng.nextInt(256), (byte) rng.nextInt(256), (byte) rng.nextInt(16), name));
            }
            MapUpdateS2CPacket sent = new MapUpdateS2CPacket(s[0], (byte) s[1], s[7] != 0, s[8] != 0, icons, src, s[3], s[4], s[5], s[6]);
            PacketByteBuf out = new PacketByteBuf(Unpooled.buffer());
            sent.write(out);
            byte[] body = new byte[out.readableBytes()];
            out.getBytes(0, body);
            MapUpdateS2CPacket p = new MapUpdateS2CPacket();
            p.read(new PacketByteBuf(Unpooled.wrappedBuffer(body)));
            MapState state = states.computeIfAbsent(p.getId(), id -> new MapState("map_" + id));
            p.apply(state);
            Json j = new Json().beginObject().field("type", "packet").field("body", hex(body))
                    .field("map", p.getId()).field("scale", state.scale).field("tracking", state.showIcons)
                    .field("locked", state.locked);
            j.key("icons").beginArray();
            for (MapIcon icon : state.icons.values()) {
                j.beginObject().field("type", icon.getTypeId()).field("x", icon.getX()).field("z", icon.getZ())
                        .field("rotation", icon.getRotation())
                        .field("name", icon.getText() == null ? null : icon.getText().getString()).endObject();
            }
            j.endArray().field("colors_fnv", fnv(state.colors));
            sink.accept(j.endObject().toString());
        }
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
