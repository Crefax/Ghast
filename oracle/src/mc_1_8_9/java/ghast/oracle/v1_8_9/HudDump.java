package ghast.oracle.v1_8_9;

import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import io.netty.buffer.Unpooled;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.gui.hud.InGameHud;
import net.minecraft.client.gui.hud.PlayerListHud;
import net.minecraft.client.gui.hud.StreamIndicatorHud;
import net.minecraft.client.util.NullTwitchStream;
import net.minecraft.network.Packet;
import net.minecraft.network.listener.ClientPlayPacketListener;
import net.minecraft.network.packet.s2c.play.ChatMessageS2CPacket;
import net.minecraft.network.packet.s2c.play.PlayerListHeaderS2CPacket;
import net.minecraft.network.packet.s2c.play.TitleS2CPacket;
import net.minecraft.text.Text;
import net.minecraft.util.PacketByteBuf;

import java.util.function.Consumer;

/**
 * The HUD through the real 1.8.9 client (golden {@code hud.jsonl.gz}): scripted and seeded random
 * sequences of the server's HUD packets — {@code title} (title, subtitle, times, clear, reset), chat at
 * position 2 (the action bar) and {@code playerlist_header} — each written as wire bytes, read by the
 * real packet class and applied by the real {@code ClientPlayNetworkHandler} handler, then one real
 * {@code InGameHud.tick()} per client tick (after the tick's packets, as {@code MinecraftClient.tick}
 * runs it). Every tick records the packets' bytes and the HUD state: the title and subtitle the HUD
 * keeps, the title countdown ({@code titleTotalTicks}) and times, the action bar and its countdown, the
 * tab list's header and footer. 1.8.9 has no boss bars.
 *
 * <p>What is faked: the {@code InGameHud} is allocated without its constructor (no renderers, no chat
 * hud: no chat line other than position 2 is sent) with the fields the handlers and {@code tick()}
 * use — the client, the empty texts the constructor sets, a real {@code PlayerListHud} and
 * {@code StreamIndicatorHud}, the default title times ({@code setDefaultTitleFade}) — and the client's
 * twitch stream is the no-op {@code NullTwitchStream} while the dump runs. Nothing is rendered.
 *
 * <p>Yarn's 1.8.9 names of the two title fields are swapped: the field {@code subtitle} holds the
 * big title ({@code setTitles}' first argument, drawn at scale 4) and {@code title} the small line
 * under it; the record names them by what they show.
 */
final class HudDump {
    private HudDump() {}

    /** Golden: two scripted cases and this many seeded random ones. */
    static final int CASES = 6;
    static final int TICKS = 300;

    /**
     * Texts the cases send (JSON), with formatting and an empty one. Literal components only: a
     * {@code translate} key would test the client's language file, which ghast does not carry (it
     * renders the key and its arguments, documented in {@code ghast_protocol::chat}).
     */
    private static final String[] TEXTS = {
        "{\"text\":\"Big\"}", "{\"text\":\"small\"}", "{\"text\":\"\"}", "{\"text\":\"Red\",\"color\":\"red\"}",
        "{\"text\":\"a\",\"extra\":[{\"text\":\"b\",\"bold\":true}]}", "\"plain\"",
        "{\"text\":\"\",\"extra\":[\"x\",{\"text\":\"y\",\"color\":\"gold\"}]}",
    };
    private static final int[] TIMES = {-1, -1, 0, 1, 2, 5, 10, 20, 70, -5};

    /** One case's state: the client's HUD and the packets of the current tick. */
    private static final class Case {
        final Harness.Run run;
        final InGameHud hud;
        final Json packets = new Json().beginArray();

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

    /** {@code title}: 0 title, 1 subtitle (with a text), 2 times, 3 clear, 4 reset. */
    private static void title(Case c, int action, String json, int in, int stay, int out) {
        PacketByteBuf b = buf();
        b.writeVarInt(action);
        if (action <= 1) {
            b.writeString(json);
        } else if (action == 2) {
            b.writeInt(in);
            b.writeInt(stay);
            b.writeInt(out);
        }
        send(c, "title", new TitleS2CPacket(), b);
    }

    /** Chat at position 2: the action bar. */
    private static void actionBar(Case c, String json) {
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

    // ---- the HUD -----------------------------------------------------------------------------------

    private static InGameHud newHud(MinecraftClient mc) {
        InGameHud hud = Reflect.allocate(InGameHud.class);
        Reflect.set(InGameHud.class, hud, "client", mc);
        Reflect.set(InGameHud.class, hud, "overlayMessage", "");
        Reflect.set(InGameHud.class, hud, "subtitle", "");
        Reflect.set(InGameHud.class, hud, "title", "");
        Reflect.set(InGameHud.class, hud, "playerListHud", new PlayerListHud(mc, hud));
        Reflect.set(InGameHud.class, hud, "streamIndicatorHud", new StreamIndicatorHud(mc));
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
        Object stream = Reflect.get(MinecraftClient.class, mc, "twitchStreamProvider");
        InGameHud hud = newHud(mc);
        mc.inGameHud = hud;
        Reflect.set(MinecraftClient.class, mc, "twitchStreamProvider", new NullTwitchStream(null));
        try {
            sink.accept(new Json().beginObject().field("type", "case").field("name", name).field("desc", desc).endObject().toString());
            for (int t = 1; t <= ticks; t++) {
                Case c = new Case(run, hud);
                script.tick(c, t);
                // MinecraftClient.tick: the HUD ticks after the tick's packets
                hud.tick();
                sink.accept(record(c, t));
            }
        } finally {
            mc.inGameHud = old;
            Reflect.set(MinecraftClient.class, mc, "twitchStreamProvider", stream);
        }
    }

    /** Titles: subtitle first, title, new times while showing, clear, reset, empty texts. */
    private static void titles(Case c, int t) {
        switch (t) {
            case 1 -> title(c, 1, TEXTS[1], 0, 0, 0);
            case 2 -> title(c, 0, TEXTS[0], 0, 0, 0);
            case 30 -> title(c, 2, null, 5, 10, 5);
            case 60 -> title(c, 0, TEXTS[3], 0, 0, 0);
            case 65 -> title(c, 3, null, 0, 0, 0);
            case 67 -> title(c, 0, TEXTS[4], 0, 0, 0);
            case 70 -> title(c, 4, null, 0, 0, 0);
            case 71 -> title(c, 0, TEXTS[0], 0, 0, 0);
            case 72 -> title(c, 1, TEXTS[2], 0, 0, 0);
            case 180 -> {
                title(c, 2, null, -1, 3, -1);
                title(c, 0, TEXTS[5], 0, 0, 0);
            }
            case 190 -> title(c, 2, null, -1, -1, -1);
            case 200 -> {
                title(c, 0, TEXTS[6], 0, 0, 0);
                title(c, 4, null, 0, 0, 0);
            }
            default -> {}
        }
    }

    /** The action bar and the tab list's header and footer. */
    private static void bars(Case c, int t) {
        switch (t) {
            case 1 -> actionBar(c, TEXTS[0]);
            case 20 -> actionBar(c, TEXTS[4]);
            case 40 -> header(c, TEXTS[0], TEXTS[1]);
            case 50 -> header(c, TEXTS[2], TEXTS[3]);
            case 90 -> {
                actionBar(c, TEXTS[2]);
                header(c, TEXTS[6], TEXTS[2]);
            }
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
                switch (r.nextInt(8)) {
                    case 0, 1 -> title(c, 0, r.pick(TEXTS), 0, 0, 0);
                    case 2 -> title(c, 1, r.pick(TEXTS), 0, 0, 0);
                    case 3 -> title(c, 2, null, r.pick(TIMES), r.pick(TIMES), r.pick(TIMES));
                    case 4 -> title(c, r.chance(0.5) ? 3 : 4, null, 0, 0, 0);
                    case 5, 6 -> actionBar(c, r.pick(TEXTS));
                    default -> header(c, r.pick(TEXTS), r.pick(TEXTS));
                }
            }
        };
    }

    static void golden(Consumer<String> sink) {
        run("hud_titles", "subtitle, title, times while showing, clear, reset, empty and formatted texts", 220, HudDump::titles, sink);
        run("hud_bars", "action bar (chat position 2) and tab list header / footer", 160, HudDump::bars, sink);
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
