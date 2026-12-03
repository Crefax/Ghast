package ghast.oracle.v1_12_2;

import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import io.netty.buffer.Unpooled;
import net.minecraft.class_2957;
import net.minecraft.class_3252;
import net.minecraft.class_3254;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.class_2840;
import net.minecraft.client.gui.hud.BossBarHud;
import net.minecraft.client.gui.hud.InGameHud;
import net.minecraft.client.gui.hud.PlayerListHud;
import net.minecraft.network.Packet;
import net.minecraft.network.listener.ClientPlayPacketListener;
import net.minecraft.network.packet.s2c.play.BossBarS2CPacket;
import net.minecraft.network.packet.s2c.play.ChatMessageS2CPacket;
import net.minecraft.network.packet.s2c.play.PlayerListHeaderS2CPacket;
import net.minecraft.network.packet.s2c.play.TitleS2CPacket;
import net.minecraft.text.Text;
import net.minecraft.util.ChatMessageType;
import net.minecraft.util.PacketByteBuf;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.UUID;
import java.util.function.Consumer;

/**
 * The HUD through the real 1.12.2 client (golden {@code hud.jsonl.gz}): scripted and seeded random
 * sequences of the server's HUD packets — {@code title} (title, subtitle, action bar, times, clear,
 * reset), chat at position 2 (game info: the action bar), {@code boss_bar} (add, remove, progress,
 * name, style, flags) and {@code playerlist_header} — each written as wire bytes, read by the real
 * packet class and applied by the real {@code ClientPlayNetworkHandler} handler, then one real
 * {@code InGameHud.tick()} per client tick (after the tick's packets, as {@code MinecraftClient.tick}
 * runs it). Every tick records the packets' bytes and the HUD state: the title and subtitle the HUD
 * keeps, the title countdown and times, the action bar and its countdown, the tab list's header and
 * footer, the boss bars in their order (progress: the target value; the drawn value eases towards
 * it over 100 ms of wall time).
 *
 * <p>What is faked: the {@code InGameHud} is allocated without its constructor (no renderers, no
 * chat hud) with the fields the handlers and {@code tick()} use — the client, the empty texts the
 * constructor sets, a real {@code PlayerListHud} and {@code BossBarHud}, the chat listener map with
 * only the game-info listener (the real {@code class_3254}; no other chat position is sent), the
 * default title times ({@code setDefaultTitleFade}). Nothing is rendered.
 *
 * <p>Yarn's 1.12.2 names of the two title fields are swapped (as in 1.8.9): the field
 * {@code subtitle} holds the big title, {@code title} the small line under it; the record names
 * them by what they show. The boss bar's three flags are {@code field_14418} (darken the sky),
 * {@code field_14419} (boss music) and {@code field_14420} (fog; the packet fills it from the music
 * bit).
 */
final class HudDump {
    private HudDump() {}

    /** Golden: two scripted cases and this many seeded random ones. */
    static final int CASES = 6;
    static final int TICKS = 300;

    /**
     * Texts the cases send (JSON), with formatting and an empty one. Literal components only: a
     * {@code translate} key would test the client's language file, which ghast does not carry.
     */
    private static final String[] TEXTS = {
        "{\"text\":\"Big\"}", "{\"text\":\"small\"}", "{\"text\":\"\"}", "{\"text\":\"Red\",\"color\":\"red\"}",
        "{\"text\":\"a\",\"extra\":[{\"text\":\"b\",\"bold\":true}]}", "\"plain\"",
        "{\"text\":\"\",\"extra\":[\"x\",{\"text\":\"y\",\"color\":\"gold\"}]}",
    };
    private static final int[] TIMES = {-1, -1, 0, 1, 2, 5, 10, 20, 70, -5};
    private static final UUID[] BARS = {
        new UUID(0x1111L, 0x2222L), new UUID(0x3333L, 0x4444L), new UUID(-1L, 5L),
    };
    private static final float[] PROGRESS = {0.0F, 0.25F, 0.5F, 1.0F, 0.123F, 1.5F, -0.5F};

    /** One case: the client's HUD, the network handler, the bars it knows, this tick's packets. */
    private static final class Case {
        final Harness.Run run;
        final InGameHud hud;
        final List<UUID> bars = new ArrayList<>();
        Json packets = new Json().beginArray();

        Case(Harness.Run run, InGameHud hud) {
            this.run = run;
            this.hud = hud;
        }
    }

    // ---- packets -----------------------------------------------------------------------------------

    @SuppressWarnings("unchecked")
    private static void send(Case c, String kind, Packet<?> p, PacketByteBuf b) {
        byte[] bytes = new byte[b.readableBytes()];
        b.getBytes(b.readerIndex(), bytes);
        c.packets.beginObject().field("p", kind).field("hex", hex(bytes)).endObject();
        Object thread = Reflect.get(MinecraftClient.class, MinecraftClient.getInstance(), "currentThread");
        Reflect.set(MinecraftClient.class, MinecraftClient.getInstance(), "currentThread", Thread.currentThread());
        try {
            p.read(b);
            if (b.readableBytes() != 0) {
                throw new IllegalStateException(kind + ": " + b.readableBytes() + " bytes left");
            }
            ((Packet<ClientPlayPacketListener>) p).apply(c.run.net);
        } catch (java.io.IOException e) {
            throw new IllegalStateException(e);
        } finally {
            Reflect.set(MinecraftClient.class, MinecraftClient.getInstance(), "currentThread", thread);
        }
    }

    private static PacketByteBuf buf() {
        return new PacketByteBuf(Unpooled.buffer());
    }

    /** {@code title}: 0 title, 1 subtitle, 2 action bar (with a text), 3 times, 4 clear, 5 reset. */
    private static void title(Case c, int action, String json, int in, int stay, int out) {
        PacketByteBuf b = buf();
        b.writeVarInt(action);
        if (action <= 2) {
            b.writeString(json);
        } else if (action == 3) {
            b.writeInt(in);
            b.writeInt(stay);
            b.writeInt(out);
        }
        send(c, "title", new TitleS2CPacket(), b);
    }

    /** Chat at position 2 (game info). */
    private static void chatOverlay(Case c, String json) {
        PacketByteBuf b = buf();
        b.writeString(json);
        b.writeByte(2);
        send(c, "chat", new ChatMessageS2CPacket(), b);
    }

    private static void header(Case c, String header, String footer) {
        PacketByteBuf b = buf();
        b.writeString(header);
        b.writeString(footer);
        send(c, "playerlist_header", new PlayerListHeaderS2CPacket(), b);
    }

    /** {@code boss_bar}: 0 add, 1 remove, 2 progress, 3 name, 4 style, 5 flags. */
    private static void boss(Case c, UUID id, int action, String name, float progress, int color, int style, int flags) {
        PacketByteBuf b = buf();
        b.writeUuid(id);
        b.writeVarInt(action);
        switch (action) {
            case 0 -> {
                b.writeString(name);
                b.writeFloat(progress);
                b.writeVarInt(color);
                b.writeVarInt(style);
                b.writeByte(flags);
            }
            case 2 -> b.writeFloat(progress);
            case 3 -> b.writeString(name);
            case 4 -> {
                b.writeVarInt(color);
                b.writeVarInt(style);
            }
            case 5 -> b.writeByte(flags);
            default -> {}
        }
        byte[] bytes = new byte[b.readableBytes()];
        b.getBytes(b.readerIndex(), bytes);
        c.packets.beginObject().field("p", "boss_bar").field("hex", hex(bytes)).endObject();
        BossBarS2CPacket p = new BossBarS2CPacket();
        try {
            p.read(b);
        } catch (java.io.IOException e) {
            throw new IllegalStateException(e);
        }
        if (b.readableBytes() != 0) {
            throw new IllegalStateException("boss_bar: " + b.readableBytes() + " bytes left");
        }
        bossBarHud(c.hud, p);
        if (action == 0 && !c.bars.contains(id)) {
            c.bars.add(id);
        } else if (action == 1) {
            c.bars.remove(id);
        }
    }

    /**
     * {@code ClientPlayNetworkHandler.onBossBar} → {@code BossBarHud.method_12170}, step by step: the
     * client boss bar's constructor and {@code setHealth} stamp the time with LWJGL's native timer
     * ({@code MinecraftClient.getTime}, for the drawn bar's easing), which a headless oracle cannot
     * load. So the add builds the bar as the constructor does (the base constructor's fields, the
     * packet's progress as both the drawn and the target value, the three flag setters) without the
     * stamp, and a progress update sets the target value; the map operations, the order and the
     * name / style / flag updates ({@code class_2840.method_12175}) are the real code.
     */
    @SuppressWarnings("unchecked")
    private static void bossBarHud(InGameHud hud, BossBarS2CPacket p) {
        Map<UUID, class_2840> map = (Map<UUID, class_2840>) Reflect.get(BossBarHud.class, hud.method_12167(), "field_13306");
        switch (p.getAction()) {
            case ADD -> {
                class_2840 bar = Reflect.allocate(class_2840.class);
                Reflect.set(class_2957.class, bar, "uuid", p.getUuid());
                Reflect.set(class_2957.class, bar, "title", p.getTitle());
                Reflect.set(class_2957.class, bar, "color", p.getColor());
                Reflect.set(class_2957.class, bar, "division", p.getDivision());
                Reflect.set(class_2957.class, bar, "health", p.getHealth());
                Reflect.set(class_2840.class, bar, "field_13310", p.getHealth());
                bar.method_12921(p.method_12639());
                bar.method_12922(p.method_12640());
                bar.method_12923(p.method_12641());
                map.put(p.getUuid(), bar);
            }
            case REMOVE -> map.remove(p.getUuid());
            case UPDATE_PCT -> Reflect.set(class_2840.class, map.get(p.getUuid()), "field_13310", p.getHealth());
            default -> map.get(p.getUuid()).method_12175(p);
        }
    }

    // ---- the HUD -----------------------------------------------------------------------------------

    private static InGameHud newHud(MinecraftClient mc) {
        InGameHud hud = Reflect.allocate(InGameHud.class);
        Reflect.set(InGameHud.class, hud, "client", mc);
        Reflect.set(InGameHud.class, hud, "overlayMessage", "");
        Reflect.set(InGameHud.class, hud, "subtitle", "");
        Reflect.set(InGameHud.class, hud, "title", "");
        Reflect.set(InGameHud.class, hud, "playerListHud", new PlayerListHud(mc, hud));
        Reflect.set(InGameHud.class, hud, "bossbar", new BossBarHud(mc));
        Map<ChatMessageType, List<class_3252>> listeners = new HashMap<>();
        for (ChatMessageType t : ChatMessageType.values()) {
            listeners.put(t, new ArrayList<>());
        }
        listeners.get(ChatMessageType.GAME_INFO).add(new class_3254(mc));
        Reflect.set(InGameHud.class, hud, "field_15886", listeners);
        hud.setDefaultTitleFade();
        return hud;
    }

    /** Strips the formatting codes of a legacy formatted string ({@code §} and the code after it). */
    static String plain(String s) {
        StringBuilder b = new StringBuilder();
        for (int i = 0; i < s.length(); i++) {
            if (s.charAt(i) == '§') {
                i++;
            } else {
                b.append(s.charAt(i));
            }
        }
        return b.toString();
    }

    @SuppressWarnings("unchecked")
    private static String record(Case c, int t) {
        InGameHud h = c.hud;
        Json j = new Json().beginObject();
        j.field("type", "tick").field("t", t);
        j.key("packets").raw(c.packets.endArray().toString());
        j.key("hud").beginObject();
        j.field("title", plain((String) Reflect.get(InGameHud.class, h, "subtitle")));
        j.field("subtitle", plain((String) Reflect.get(InGameHud.class, h, "title")));
        j.field("title_ticks", (int) Reflect.get(InGameHud.class, h, "titleTotalTicks"));
        j.key("times").beginArray()
                .value((int) Reflect.get(InGameHud.class, h, "titleFadeInTicks"))
                .value((int) Reflect.get(InGameHud.class, h, "titleRemainTicks"))
                .value((int) Reflect.get(InGameHud.class, h, "titleFadeOutTicks")).endArray();
        j.field("bar", plain((String) Reflect.get(InGameHud.class, h, "overlayMessage")));
        j.field("bar_ticks", (int) Reflect.get(InGameHud.class, h, "overlayRemaining"));
        PlayerListHud tab = h.getPlayerListWidget();
        Text header = (Text) Reflect.get(PlayerListHud.class, tab, "header");
        Text footer = (Text) Reflect.get(PlayerListHud.class, tab, "footer");
        j.key("header").value(header == null ? null : header.asUnformattedString());
        j.key("footer").value(footer == null ? null : footer.asUnformattedString());
        j.key("bosses").beginArray();
        Map<UUID, class_2840> bars = (Map<UUID, class_2840>) Reflect.get(BossBarHud.class, h.method_12167(), "field_13306");
        for (Map.Entry<UUID, class_2840> e : bars.entrySet()) {
            class_2840 b = e.getValue();
            boolean darken = (boolean) Reflect.get(class_2957.class, b, "field_14418");
            boolean music = (boolean) Reflect.get(class_2957.class, b, "field_14419");
            boolean fog = (boolean) Reflect.get(class_2957.class, b, "field_14420");
            j.beginObject();
            j.field("id", e.getKey().toString());
            j.field("name", b.getTitle().asUnformattedString());
            j.fieldF32("progress", (float) Reflect.get(class_2840.class, b, "field_13310"));
            j.field("color", b.getColor().ordinal());
            j.field("style", b.getDivision().ordinal());
            j.field("flags", (darken ? 1 : 0) | (music ? 2 : 0) | (fog ? 4 : 0));
            j.endObject();
        }
        j.endArray();
        j.endObject();
        return j.endObject().toString();
    }

    // ---- cases -------------------------------------------------------------------------------------

    private interface Script {
        void tick(Case c, int t);
    }

    private static void run(String name, String desc, int ticks, Script script, Consumer<String> sink) {
        Harness.Run run = new Harness.Run(new Scenario(name).fill(-2, 63, -2, 2, 63, 2, Blocks.STONE).spawn(0.5, 64.0, 0.5, 0.0F, 0.0F));
        MinecraftClient mc = MinecraftClient.getInstance();
        InGameHud old = mc.inGameHud;
        InGameHud hud = newHud(mc);
        Reflect.set(MinecraftClient.class, mc, "inGameHud", hud);
        try {
            sink.accept(new Json().beginObject().field("type", "case").field("name", name).field("desc", desc).endObject().toString());
            Case c = new Case(run, hud);
            for (int t = 1; t <= ticks; t++) {
                c.packets = new Json().beginArray();
                script.tick(c, t);
                // MinecraftClient.tick: the HUD ticks after the tick's packets
                hud.tick();
                sink.accept(record(c, t));
            }
        } finally {
            Reflect.set(MinecraftClient.class, mc, "inGameHud", old);
        }
    }

    /** Titles: subtitle first, title, new times while showing, clear, reset, empty texts. */
    private static void titles(Case c, int t) {
        switch (t) {
            case 1 -> title(c, 1, TEXTS[1], 0, 0, 0);
            case 2 -> title(c, 0, TEXTS[0], 0, 0, 0);
            case 30 -> title(c, 3, null, 5, 10, 5);
            case 60 -> title(c, 0, TEXTS[3], 0, 0, 0);
            case 65 -> title(c, 4, null, 0, 0, 0);
            case 67 -> title(c, 0, TEXTS[4], 0, 0, 0);
            case 70 -> title(c, 5, null, 0, 0, 0);
            case 71 -> title(c, 0, TEXTS[0], 0, 0, 0);
            case 72 -> title(c, 1, TEXTS[2], 0, 0, 0);
            case 180 -> {
                title(c, 3, null, -1, 3, -1);
                title(c, 0, TEXTS[5], 0, 0, 0);
            }
            case 190 -> title(c, 3, null, -1, -1, -1);
            case 200 -> {
                title(c, 0, TEXTS[6], 0, 0, 0);
                title(c, 5, null, 0, 0, 0);
            }
            default -> {}
        }
    }

    /** Action bars (title action and chat), header / footer and boss bars. */
    private static void bars(Case c, int t) {
        switch (t) {
            case 1 -> chatOverlay(c, TEXTS[0]);
            case 20 -> title(c, 2, TEXTS[4], 0, 0, 0);
            case 40 -> header(c, TEXTS[0], TEXTS[1]);
            case 50 -> header(c, TEXTS[2], TEXTS[3]);
            case 60 -> {
                boss(c, BARS[0], 0, TEXTS[0], 0.5F, 2, 1, 1);
                boss(c, BARS[1], 0, TEXTS[3], 1.0F, 6, 4, 6);
            }
            case 70 -> boss(c, BARS[0], 2, null, 0.25F, 0, 0, 0);
            case 75 -> boss(c, BARS[1], 3, TEXTS[4], 0, 0, 0, 0);
            case 80 -> boss(c, BARS[0], 4, null, 0, 5, 3, 0);
            case 85 -> boss(c, BARS[1], 5, null, 0, 0, 0, 7);
            case 90 -> {
                chatOverlay(c, TEXTS[2]);
                header(c, TEXTS[6], TEXTS[2]);
                boss(c, BARS[0], 1, null, 0, 0, 0, 0);
            }
            case 95 -> boss(c, BARS[0], 0, TEXTS[1], 0.0F, 1, 2, 0);
            case 100 -> boss(c, BARS[1], 0, TEXTS[1], 0.75F, 3, 0, 2);
            default -> {}
        }
    }

    /** Seeded random HUD packets: about one tick in six gets one to three. */
    private static Script random(long seed) {
        Rng r = new Rng(seed);
        return (c, t) -> {
            if (!r.chance(1.0 / 6)) {
                return;
            }
            for (int n = r.range(1, 3); n > 0; n--) {
                int op = r.nextInt(12);
                // updates go to known bars only (the vanilla client throws on an unknown one)
                UUID known = c.bars.isEmpty() ? null : c.bars.get(r.nextInt(c.bars.size()));
                if (op >= 9 && known == null) {
                    op = 8;
                }
                switch (op) {
                    case 0, 1 -> title(c, 0, r.pick(TEXTS), 0, 0, 0);
                    case 2 -> title(c, 1, r.pick(TEXTS), 0, 0, 0);
                    case 3 -> title(c, 3, null, r.pick(TIMES), r.pick(TIMES), r.pick(TIMES));
                    case 4 -> title(c, r.chance(0.5) ? 4 : 5, null, 0, 0, 0);
                    case 5 -> title(c, 2, r.pick(TEXTS), 0, 0, 0);
                    case 6 -> chatOverlay(c, r.pick(TEXTS));
                    case 7 -> header(c, r.pick(TEXTS), r.pick(TEXTS));
                    case 8 -> boss(c, r.pick(BARS), 0, r.pick(TEXTS), PROGRESS[r.nextInt(PROGRESS.length)], r.nextInt(7), r.nextInt(5), r.nextInt(8));
                    case 9 -> boss(c, known, 1, null, 0, 0, 0, 0);
                    default -> {
                        int a = r.range(2, 5);
                        boss(c, known, a, r.pick(TEXTS), PROGRESS[r.nextInt(PROGRESS.length)], r.nextInt(7), r.nextInt(5), r.nextInt(8));
                    }
                }
            }
        };
    }

    static void golden(Consumer<String> sink) {
        run("hud_titles", "subtitle, title, times while showing, clear, reset, empty and formatted texts", 220, HudDump::titles, sink);
        run("hud_bars", "action bars (title action, chat position 2), tab list header / footer, boss bars", 160, HudDump::bars, sink);
        for (int i = 0; i < CASES - 2; i++) {
            run("hud_random_" + i, "seeded random HUD packets (seed " + (1000 + i) + ")", TICKS, random(1000 + i), sink);
        }
    }

    private static String hex(byte[] a) {
        StringBuilder b = new StringBuilder(a.length * 2);
        for (byte x : a) {
            b.append(Character.forDigit((x >> 4) & 15, 16)).append(Character.forDigit(x & 15, 16));
        }
        return b.toString();
    }
}
