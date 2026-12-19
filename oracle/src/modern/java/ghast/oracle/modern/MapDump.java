package ghast.oracle.modern;

import ghast.oracle.Json;
import ghast.oracle.Rng;
import io.netty.buffer.Unpooled;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.RegistryFriendlyByteBuf;
import net.minecraft.network.chat.Component;
import net.minecraft.network.protocol.game.ClientboundMapItemDataPacket;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.material.MapColor;
import net.minecraft.world.level.saveddata.maps.MapDecoration;
import net.minecraft.world.level.saveddata.maps.MapDecorationType;
import net.minecraft.world.level.saveddata.maps.MapId;
import net.minecraft.world.level.saveddata.maps.MapItemSavedData;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.function.Consumer;

/**
 * {@code map_data.jsonl.gz}: map items as the real modern client keeps and draws them (every 26.x
 * version).
 *
 * <p>{@code {"type":"color"}} lines, one per colour byte 0 – 255: {@code MapColor.getColorFromPackedId}
 * (ARGB), what {@code MapTextureManager.MapInstance.updateTextureIfNeeded} writes per pixel.
 * {@code {"type":"decoration"}} lines: the {@code minecraft:map_decoration_type} registry by id
 * (a built-in registry: the ids are fixed per version, the server does not send them).
 *
 * <p>{@code {"type":"packet"}} lines: scripted {@code ClientboundMapItemDataPacket}s (with and
 * without decorations, with and without a colour patch) encoded by the real
 * {@code STREAM_CODEC} (the body after the packet id, hex), decoded back and handled the way
 * {@code ClientPacketListener.handleMapItemData} does (the level's map data of the id, created by
 * {@code MapItemSavedData.createForClient} with the first packet's scale and lock on first use,
 * then {@code applyToMap}); after each, the state of that map: scale, locked, decorations (type id,
 * x, y as {@code z}, rotation, {@code name.getString()} or {@code null}) and the FNV-1a 64 hash of
 * its 16384 colour bytes.
 *
 * <p>Real: the packet and its codec, {@code MapItemSavedData}, {@code MapDecoration}, the decoration
 * type registry, {@code MapColor}. Faked: the client level's map storage (a map by id) and the
 * texture manager.
 */
final class MapDump {
    private MapDump() {}

    static void lines(Consumer<String> sink) {
        Harness.init();
        for (int b = 0; b < 256; b++) {
            sink.accept(new Json().beginObject().field("type", "color").field("packed", b)
                    .field("argb", MapColor.getColorFromPackedId(b) & 0xFFFFFFFFL).endObject().toString());
        }
        Registry<MapDecorationType> types = BuiltInRegistries.MAP_DECORATION_TYPE;
        for (int i = 0; i < types.size(); i++) {
            sink.accept(new Json().beginObject().field("type", "decoration").field("id", i)
                    .field("name", types.getKey(types.byId(i)).getPath()).endObject().toString());
        }
        Rng rng = new Rng(0x6d61705f646174L);
        Map<Integer, MapItemSavedData> states = new HashMap<>();
        byte[] src = new byte[16384];
        int[][] steps = {
            // id, scale, decorations (-1: none in the packet), x, z, width, height, locked
            {7, 2, 3, 0, 0, 128, 128, 0},
            {7, 2, -1, 10, 100, 30, 28, 0},
            {7, 2, 1, 127, 0, 1, 128, 1},
            {7, 4, 0, 0, 0, 0, 0, 1},
            {7, 1, 2, 0, 0, 128, 1, 0},
            {300, 0, -1, 64, 64, 16, 16, 1},
            {7, 3, 0, 5, 5, 3, 2, 0},
            {-1, 0, 1, 0, 0, 2, 2, 0},
        };
        for (int[] s : steps) {
            // Every byte value, in a pattern that compresses (the golden holds the bodies).
            int base = rng.nextInt(256);
            for (int i = 0; i < src.length; i++) {
                src[i] = (byte) (base + (i % 128) * 3 + (i / 128) * 5);
            }
            List<MapDecoration> decorations = null;
            if (s[2] >= 0) {
                decorations = new ArrayList<>();
                for (int i = 0; i < s[2]; i++) {
                    Optional<Component> name = i % 2 == 0 ? Optional.of(Component.literal("Captcha " + i)) : Optional.empty();
                    decorations.add(new MapDecoration(types.wrapAsHolder(types.byId(rng.nextInt(types.size()))),
                            (byte) rng.nextInt(256), (byte) rng.nextInt(256), (byte) rng.nextInt(16), name));
                }
            }
            MapItemSavedData.MapPatch patch = null;
            if (s[5] > 0) {
                byte[] colors = new byte[s[5] * s[6]];
                for (int x = 0; x < s[5]; x++) {
                    for (int z = 0; z < s[6]; z++) {
                        colors[x + z * s[5]] = src[s[3] + x + (s[4] + z) * 128];
                    }
                }
                patch = new MapItemSavedData.MapPatch(s[3], s[4], s[5], s[6], colors);
            }
            ClientboundMapItemDataPacket sent = new ClientboundMapItemDataPacket(new MapId(s[0]), (byte) s[1], s[7] != 0, decorations, patch);
            RegistryFriendlyByteBuf out = new RegistryFriendlyByteBuf(Unpooled.buffer(), Harness.registries);
            ClientboundMapItemDataPacket.STREAM_CODEC.encode(out, sent);
            byte[] body = new byte[out.readableBytes()];
            out.getBytes(0, body);
            ClientboundMapItemDataPacket p = ClientboundMapItemDataPacket.STREAM_CODEC.decode(
                    new RegistryFriendlyByteBuf(Unpooled.wrappedBuffer(body), Harness.registries));
            MapItemSavedData data = states.get(p.mapId().id());
            if (data == null) {
                data = MapItemSavedData.createForClient(p.scale(), p.locked(), Level.OVERWORLD);
                states.put(p.mapId().id(), data);
            }
            p.applyToMap(data);
            Json j = new Json().beginObject().field("type", "packet").field("body", hex(body))
                    .field("map", p.mapId().id()).field("scale", data.scale).field("locked", data.locked);
            j.key("icons").beginArray();
            for (MapDecoration d : data.getDecorations()) {
                j.beginObject().field("type", types.getId(d.type().value())).field("x", d.x()).field("z", d.y())
                        .field("rotation", d.rot()).field("name", d.name().map(Component::getString).orElse(null)).endObject();
            }
            j.endArray().field("colors_fnv", fnv(data.colors));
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
