package ghast.oracle.v1_8_9;

import ghast.oracle.Json;
import ghast.oracle.Rng;
import io.netty.buffer.Unpooled;
import net.minecraft.block.material.MaterialColor;
import net.minecraft.item.map.MapIcon;
import net.minecraft.item.map.MapState;
import net.minecraft.network.packet.s2c.play.MapUpdateS2CPacket;
import net.minecraft.util.PacketByteBuf;

import java.io.IOException;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.function.Consumer;

/**
 * {@code map_data.jsonl.gz}: map items as the real 1.8.9 client keeps and draws them.
 *
 * <p>{@code {"type":"color"}} lines, one per colour byte 0 – 255: the ARGB value the client's map
 * texture gets for a pixel of that byte ({@code MapRenderer.MapTexture.updateTexture}): for a byte
 * whose base colour is 0 the renderer's checker pattern ({@code argb} at an even pixel index,
 * {@code argb_odd} at an odd one), otherwise {@code MaterialColor.COLORS[b / 4].getRenderColor(b & 3)};
 * {@code argb: null} where the base colour is not registered (the real renderer fails there).
 *
 * <p>{@code {"type":"packet"}} lines: scripted map packets built by the real packet constructor,
 * written by its {@code write} (the body after the packet id, hex), read back by its {@code read}
 * and applied the way {@code ClientPlayNetworkHandler.onMapUpdate} does (the map state of the id,
 * created empty on first use, then {@code MapUpdateS2CPacket.apply}); after each, the state of that
 * map: scale, icons (type, x, z, rotation), and the FNV-1a 64 hash of its 16384 colour bytes.
 *
 * <p>Real: the packet's constructor, write, read and apply, {@code MapState}, {@code MapIcon},
 * {@code MaterialColor}. Faked: the client world's state storage (a map by id) and the renderer
 * (its per-pixel branch is reproduced for the colour lines).
 */
final class MapDump {
    private MapDump() {}

    static void lines(Consumer<String> sink) throws IOException {
        for (int b = 0; b < 256; b++) {
            Json j = new Json().beginObject().field("type", "color").field("packed", b);
            if (b / 4 == 0) {
                // MapTexture.updateTexture: (i + i / 128 & 1) * 8 + 16 << 24 for pixel index i.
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
        Rng rng = new Rng(0x6d61705f646174L);
        Map<Integer, MapState> states = new HashMap<>();
        byte[] src = new byte[16384];
        int[][] steps = {
            // id, scale, icons (-1: none), x, z, width, height
            {7, 2, 3, 0, 0, 128, 128},
            {7, 2, 0, 10, 100, 30, 28},
            {7, 2, 1, 127, 0, 1, 128},
            {7, 4, 0, 0, 0, 0, 0},
            {7, 1, 2, 0, 0, 128, 1},
            {300, 0, 0, 64, 64, 16, 16},
            {7, 3, 0, 5, 5, 3, 2},
            {-1, 0, 1, 0, 0, 2, 2},
        };
        for (int[] s : steps) {
            // Every byte value, in a pattern that compresses (the golden holds the bodies).
            int base = rng.nextInt(256);
            for (int i = 0; i < src.length; i++) {
                src[i] = (byte) (base + (i % 128) * 3 + (i / 128) * 5);
            }
            List<MapIcon> icons = new ArrayList<>();
            for (int i = 0; i < s[2]; i++) {
                icons.add(new MapIcon((byte) rng.nextInt(16), (byte) rng.nextInt(256), (byte) rng.nextInt(256), (byte) rng.nextInt(16)));
            }
            MapUpdateS2CPacket sent = new MapUpdateS2CPacket(s[0], (byte) s[1], icons, src, s[3], s[4], s[5], s[6]);
            PacketByteBuf out = new PacketByteBuf(Unpooled.buffer());
            sent.write(out);
            byte[] body = new byte[out.readableBytes()];
            out.getBytes(0, body);
            MapUpdateS2CPacket p = new MapUpdateS2CPacket();
            p.read(new PacketByteBuf(Unpooled.wrappedBuffer(body)));
            MapState state = states.computeIfAbsent(p.getId(), id -> new MapState("map_" + id));
            p.apply(state);
            Json j = new Json().beginObject().field("type", "packet").field("body", hex(body))
                    .field("map", p.getId()).field("scale", state.scale);
            j.key("icons").beginArray();
            for (MapIcon icon : state.icons.values()) {
                j.beginObject().field("type", icon.getTypeId()).field("x", icon.getX()).field("z", icon.getY())
                        .field("rotation", icon.getRotation()).endObject();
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
