package ghast.oracle.v1_16_5;

import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.gui.ClientChatListener;
import net.minecraft.client.gui.GameInfoChatListener;
import net.minecraft.client.gui.hud.BossBarHud;
import net.minecraft.client.gui.hud.ClientBossBar;
import net.minecraft.client.gui.hud.InGameHud;
import net.minecraft.client.gui.hud.PlayerListHud;
import net.minecraft.item.ItemStack;
import net.minecraft.network.MessageType;
import net.minecraft.network.Packet;
import net.minecraft.network.PacketByteBuf;
import net.minecraft.network.listener.ClientPlayPacketListener;
import net.minecraft.network.packet.s2c.play.BossBarS2CPacket;
import net.minecraft.network.packet.s2c.play.GameMessageS2CPacket;
import net.minecraft.network.packet.s2c.play.PlayerListHeaderS2CPacket;
import net.minecraft.network.packet.s2c.play.TitleS2CPacket;
import net.minecraft.text.Text;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.UUID;
import java.util.function.Consumer;

/**
 * The HUD through the real 1.16.5 client (golden {@code hud.jsonl.gz}): scripted and seeded random
 * sequences of the server's HUD packets — {@code title} (title, subtitle, action bar, times, clear,
 * reset), chat at position 2 (game info: the action bar), {@code boss_bar} (add, remove, progress,
 * name, style, flags) and {@code playerlist_header} — each written as wire bytes, read by the real
 * packet class and applied by the real {@code ClientPlayNetworkHandler} handler, then one real
 * {@code InGameHud.tick()} per client tick (after the tick's packets, as {@code MinecraftClient.tick}
 * runs it). Every tick records the packets' bytes and the HUD state: the title and subtitle the HUD
 * keeps, the title countdown and times, the action bar and its countdown, the tab list's header and
 * footer, the boss bars in their order (progress: the target value {@code healthLatest}; the drawn
 * value eases towards it over 100 ms of wall time).
 *
 * <p>What is faked: the {@code InGameHud} is allocated without its constructor (no renderers, no
 * chat hud) with the fields the handlers and {@code tick()} use — the client, a real
 * {@code PlayerListHud} and {@code BossBarHud}, the chat listener map with only the game-info
 * listener (a real {@code GameInfoChatListener}; no other chat position is sent), the empty held
 * stack, the default title times ({@code setDefaultTitleFade}). Nothing is rendered.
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

    /** One case: the client's HUD, the bars it knows and the packets of the current tick. */
    private static final class Case {
        final InGameHud hud;
        final List<UUID> bars = new ArrayList<>();
        Json packets = new Json().beginArray();

        Case(InGameHud hud) {
            this.hud = hud;
        }
    }

    // ---- packets -----------------------------------------------------------------------------------

    @SuppressWarnings("unchecked")
    private static void send(Case c, String kind, Packet<?> p, PacketByteBuf b) {
        byte[] bytes = new byte[b.readableBytes()];
        b.getBytes(b.readerIndex(), bytes);
        c.packets.beginObject().field("p", kind).field("hex", hex(bytes)).endObject();
        ((Packet<ClientPlayPacketListener>) Harness.read(p, b)).apply(Harness.net);
    }

    /** {@code title}: 0 title, 1 subtitle, 2 action bar (with a text), 3 times, 4 clear, 5 reset. */
    private static void title(Case c, int action, String json, int in, int stay, int out) {
        PacketByteBuf b = Harness.buf();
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

    /** Chat at position 2 (game info), from no player. */
    private static void chatOverlay(Case c, String json) {
        PacketByteBuf b = Harness.buf();
        b.writeString(json);
        b.writeByte(2);
        b.writeUuid(new UUID(0L, 0L));
        send(c, "chat", new GameMessageS2CPacket(), b);
    }

    private static void header(Case c, String header, String footer) {
        PacketByteBuf b = Harness.buf();
        b.writeString(header);
        b.writeString(footer);
        send(c, "playerlist_header", new PlayerListHeaderS2CPacket(), b);
    }

    /** {@code boss_bar}: 0 add, 1 remove, 2 progress, 3 name, 4 style, 5 flags. */
    private static void boss(Case c, UUID id, int action, String name, float progress, int color, int style, int flags) {
        PacketByteBuf b = Harness.buf();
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
        send(c, "boss_bar", new BossBarS2CPacket(), b);
        if (action == 0 && !c.bars.contains(id)) {
            c.bars.add(id);
        } else if (action == 1) {
            c.bars.remove(id);
        }
    }

    // ---- the HUD -----------------------------------------------------------------------------------

    private static InGameHud newHud(MinecraftClient mc) {
        InGameHud hud = Reflect.allocate(InGameHud.class);
        Reflect.set(InGameHud.class, hud, "client", mc);
        Reflect.set(InGameHud.class, hud, "playerListHud", new PlayerListHud(mc, hud));
        Reflect.set(InGameHud.class, hud, "bossBarHud", new BossBarHud(mc));
        Reflect.set(InGameHud.class, hud, "currentStack", ItemStack.EMPTY);
        Map<MessageType, List<ClientChatListener>> listeners = new HashMap<>();
        for (MessageType t : MessageType.values()) {
            listeners.put(t, new ArrayList<>());
        }
        listeners.get(MessageType.GAME_INFO).add(new GameInfoChatListener(mc));
        Reflect.set(InGameHud.class, hud, "listeners", listeners);
        hud.setDefaultTitleFade();
        return hud;
    }

    private static String str(Object t) {
        return t == null ? "" : ((Text) t).getString();
    }

    @SuppressWarnings("unchecked")
    private static String record(Case c, int t) {
        InGameHud h = c.hud;
        Json j = new Json().beginObject();
        j.field("type", "tick").field("t", t);
        j.key("packets").raw(c.packets.endArray().toString());
        j.key("hud").beginObject();
        j.field("title", str(Reflect.get(InGameHud.class, h, "title")));
        j.field("subtitle", str(Reflect.get(InGameHud.class, h, "subtitle")));
        j.field("title_ticks", (int) Reflect.get(InGameHud.class, h, "titleTotalTicks"));
        j.key("times").beginArray()
                .value((int) Reflect.get(InGameHud.class, h, "titleFadeInTicks"))
                .value((int) Reflect.get(InGameHud.class, h, "titleRemainTicks"))
                .value((int) Reflect.get(InGameHud.class, h, "titleFadeOutTicks")).endArray();
        j.field("bar", str(Reflect.get(InGameHud.class, h, "overlayMessage")));
        j.field("bar_ticks", (int) Reflect.get(InGameHud.class, h, "overlayRemaining"));
        PlayerListHud tab = h.getPlayerListHud();
        Text header = (Text) Reflect.get(PlayerListHud.class, tab, "header");
        Text footer = (Text) Reflect.get(PlayerListHud.class, tab, "footer");
        j.key("header").value(header == null ? null : header.getString());
        j.key("footer").value(footer == null ? null : footer.getString());
        j.key("bosses").beginArray();
        Map<UUID, ClientBossBar> bars = (Map<UUID, ClientBossBar>) Reflect.get(BossBarHud.class, h.getBossBarHud(), "bossBars");
        for (Map.Entry<UUID, ClientBossBar> e : bars.entrySet()) {
            ClientBossBar b = e.getValue();
            j.beginObject();
            j.field("id", e.getKey().toString());
            j.field("name", b.getName().getString());
            j.fieldF32("progress", (float) Reflect.get(ClientBossBar.class, b, "healthLatest"));
            j.field("color", b.getColor().ordinal());
            j.field("style", b.getStyle().ordinal());
            j.field("flags", (b.shouldDarkenSky() ? 1 : 0) | (b.hasDragonMusic() ? 2 : 0) | (b.shouldThickenFog() ? 4 : 0));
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
        new Harness.Run(new Scenario(name).fill(-2, 63, -2, 2, 63, 2, States.id("minecraft:stone")).spawn(0.5, 64.0, 0.5, 0.0F, 0.0F));
        MinecraftClient mc = MinecraftClient.getInstance();
        InGameHud old = mc.inGameHud;
        InGameHud hud = newHud(mc);
        Reflect.set(MinecraftClient.class, mc, "inGameHud", hud);
        try {
            sink.accept(new Json().beginObject().field("type", "case").field("name", name).field("desc", desc).endObject().toString());
            Case c = new Case(hud);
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
