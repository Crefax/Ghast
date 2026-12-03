package ghast.oracle.modern;

import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import net.minecraft.ChatFormatting;
import net.minecraft.client.GameNarrator;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.components.BossHealthOverlay;
import net.minecraft.client.gui.components.ChatComponent;
import net.minecraft.client.gui.components.LerpingBossEvent;
import net.minecraft.client.gui.components.PlayerTabOverlay;
import net.minecraft.client.multiplayer.chat.ChatListener;
import net.minecraft.network.RegistryFriendlyByteBuf;
import net.minecraft.network.chat.Component;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.Packet;
import net.minecraft.network.protocol.game.ClientGamePacketListener;
import net.minecraft.network.protocol.game.ClientboundBossEventPacket;
import net.minecraft.network.protocol.game.ClientboundClearTitlesPacket;
import net.minecraft.network.protocol.game.ClientboundSetActionBarTextPacket;
import net.minecraft.network.protocol.game.ClientboundSetSubtitleTextPacket;
import net.minecraft.network.protocol.game.ClientboundSetTitleTextPacket;
import net.minecraft.network.protocol.game.ClientboundSetTitlesAnimationPacket;
import net.minecraft.network.protocol.game.ClientboundSystemChatPacket;
import net.minecraft.network.protocol.game.ClientboundTabListPacket;
import net.minecraft.world.BossEvent;
import net.minecraft.world.item.ItemStack;

import java.lang.reflect.Constructor;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.UUID;
import java.util.function.Consumer;

/**
 * The HUD through the real modern client (golden {@code hud.jsonl.gz}, every modern version):
 * scripted and seeded random sequences of the server's HUD packets — {@code set_title_text},
 * {@code set_title_subtitle}, {@code set_title_time}, {@code clear_titles} (with and without reset),
 * {@code set_action_bar_text}, overlay {@code system_chat}, {@code boss_event} (add, remove,
 * progress, name, style, flags) and {@code tab_list} — each encoded by the packet's stream codec
 * (the bytes are recorded), decoded again and handled by the real {@code ClientPacketListener}, then
 * one real HUD tick per client tick ({@code tick(false)} of 26.1's {@code Gui} / 26.2+'s {@code Hud},
 * after the tick's packets, as {@code Minecraft.tick} runs it). Every tick records the packets' bytes
 * and the HUD state: the title and subtitle the HUD keeps, the title countdown and times, the action
 * bar and its countdown, the tab list's header and footer, the boss bars in their order (progress:
 * the target value {@code targetPercent}; the drawn value eases towards it over 100 ms of wall time).
 *
 * <p>What is faked: the object that holds the HUD (26.1's {@code Gui}, 26.2+'s {@code Hud}) is a
 * fresh allocation per case, swapped in for the harness's and put back afterwards, with the fields
 * the handlers and the tick use: the client, a chat component allocated with an empty deletion queue
 * (no chat line is sent: overlay messages only), a real {@code PlayerTabOverlay} and
 * {@code BossHealthOverlay}, the empty tool highlight, the default title times
 * ({@code resetTitleTimes}). The overlay message path needs the client's {@code ChatListener} (a
 * real one) and narrator (allocated: the options' narrator is off, so it says nothing). Nothing is
 * rendered.
 */
final class HudDump {
    private HudDump() {}

    /** Golden: two scripted cases and this many seeded random ones. */
    static final int CASES = 6;
    static final int TICKS = 300;

    private static final UUID[] BARS = {
        new UUID(0x1111L, 0x2222L), new UUID(0x3333L, 0x4444L), new UUID(-1L, 5L),
    };
    private static final float[] PROGRESS = {0.0F, 0.25F, 0.5F, 1.0F, 0.123F, 1.5F, -0.5F};
    private static final int[] TIMES = {-1, -1, 0, 1, 2, 5, 10, 20, 70, -5};

    /** The texts the cases send, with formatting and an empty one (literal components only). */
    private static Component text(int i) {
        return switch (i) {
            case 0 -> Component.literal("Big");
            case 1 -> Component.literal("small");
            case 2 -> Component.empty();
            case 3 -> Component.literal("Red").withStyle(ChatFormatting.RED);
            case 4 -> Component.literal("a").append(Component.literal("b").withStyle(ChatFormatting.BOLD));
            case 5 -> Component.literal("plain");
            default -> Component.empty().append("x").append(Component.literal("y").withStyle(ChatFormatting.GOLD));
        };
    }

    private static final int TEXTS = 7;

    /** One case: the HUD's holder, the bars the server added, the packets of the current tick. */
    private static final class Case {
        final Object hud;
        final Map<UUID, BossEvent> bars = new java.util.LinkedHashMap<>();
        Json packets = new Json().beginArray();

        Case(Object hud) {
            this.hud = hud;
        }
    }

    // ---- packets -----------------------------------------------------------------------------------

    @SuppressWarnings("unchecked")
    private static void send(Case c, String kind, Packet<ClientGamePacketListener> p) {
        StreamCodec<RegistryFriendlyByteBuf, Packet<ClientGamePacketListener>> codec =
                (StreamCodec<RegistryFriendlyByteBuf, Packet<ClientGamePacketListener>>) Reflect.get(p.getClass(), null, "STREAM_CODEC");
        RegistryFriendlyByteBuf b = Harness.buf();
        codec.encode(b, p);
        byte[] bytes = new byte[b.readableBytes()];
        b.getBytes(b.readerIndex(), bytes);
        c.packets.beginObject().field("p", kind).field("hex", hex(bytes)).endObject();
        Packet<ClientGamePacketListener> back = codec.decode(b);
        if (b.readableBytes() != 0) {
            throw new IllegalStateException(kind + ": " + b.readableBytes() + " bytes left");
        }
        back.handle(Harness.listener);
    }

    /** A server-side boss event to build the packets from. */
    private static final class Bar extends BossEvent {
        Bar(UUID id, Component name, int color, int style) {
            super(id, name, BossEvent.BossBarColor.values()[color], BossEvent.BossBarOverlay.values()[style]);
        }
    }

    private static void flags(BossEvent e, int flags) {
        e.setDarkenScreen((flags & 1) != 0);
        e.setPlayBossMusic((flags & 2) != 0);
        e.setCreateWorldFog((flags & 4) != 0);
    }

    /** {@code boss_event}: 0 add, 1 remove, 2 progress, 3 name, 4 style, 5 flags. */
    private static void boss(Case c, UUID id, int action, int name, float progress, int color, int style, int flags) {
        BossEvent e = c.bars.get(id);
        switch (action) {
            case 0 -> {
                e = new Bar(id, text(name), color, style);
                e.setProgress(progress);
                flags(e, flags);
                c.bars.put(id, e);
                send(c, "boss_bar", ClientboundBossEventPacket.createAddPacket(e));
            }
            case 1 -> {
                c.bars.remove(id);
                send(c, "boss_bar", ClientboundBossEventPacket.createRemovePacket(id));
            }
            case 2 -> {
                e.setProgress(progress);
                send(c, "boss_bar", ClientboundBossEventPacket.createUpdateProgressPacket(e));
            }
            case 3 -> {
                e.setName(text(name));
                send(c, "boss_bar", ClientboundBossEventPacket.createUpdateNamePacket(e));
            }
            case 4 -> {
                e.setColor(BossEvent.BossBarColor.values()[color]);
                e.setOverlay(BossEvent.BossBarOverlay.values()[style]);
                send(c, "boss_bar", ClientboundBossEventPacket.createUpdateStylePacket(e));
            }
            default -> {
                flags(e, flags);
                send(c, "boss_bar", ClientboundBossEventPacket.createUpdatePropertiesPacket(e));
            }
        }
    }

    private static void title(Case c, int i) {
        send(c, "set_title_text", new ClientboundSetTitleTextPacket(text(i)));
    }

    private static void subtitle(Case c, int i) {
        send(c, "set_title_subtitle", new ClientboundSetSubtitleTextPacket(text(i)));
    }

    private static void times(Case c, int in, int stay, int out) {
        send(c, "set_title_time", new ClientboundSetTitlesAnimationPacket(in, stay, out));
    }

    private static void clear(Case c, boolean reset) {
        send(c, "clear_titles", new ClientboundClearTitlesPacket(reset));
    }

    private static void actionBar(Case c, int i) {
        send(c, "action_bar", new ClientboundSetActionBarTextPacket(text(i)));
    }

    private static void overlay(Case c, int i) {
        send(c, "system_chat", new ClientboundSystemChatPacket(text(i), true));
    }

    private static void header(Case c, int h, int f) {
        send(c, "playerlist_header", new ClientboundTabListPacket(text(h), text(f)));
    }

    // ---- the HUD -----------------------------------------------------------------------------------

    /** 26.2+: the {@code Hud} inside the {@code Gui}; 26.1: none (the {@code Gui} holds the HUD). */
    private static java.lang.reflect.Field hudField() {
        try {
            java.lang.reflect.Field f = net.minecraft.client.gui.Gui.class.getDeclaredField("hud");
            f.setAccessible(true);
            return f;
        } catch (NoSuchFieldException e) {
            return null;
        }
    }

    /** A fresh HUD holder of the version's class (see the class comment for its fields). */
    private static Object newHud(Minecraft mc, Class<?> type, Object old) {
        Object h = Reflect.allocate(type);
        Reflect.set(type, h, "minecraft", mc);
        ChatComponent chat = Reflect.allocate(ChatComponent.class);
        Reflect.set(ChatComponent.class, chat, "minecraft", mc);
        Reflect.set(ChatComponent.class, chat, "messageDeletionQueue", new ArrayList<>());
        Reflect.set(type, h, "chat", chat);
        Reflect.set(type, h, "bossOverlay", new BossHealthOverlay(mc));
        Reflect.set(type, h, "lastToolHighlight", ItemStack.EMPTY);
        Reflect.set(type, h, "debugOverlay", Reflect.get(type, old, "debugOverlay"));
        try {
            Constructor<PlayerTabOverlay> k = PlayerTabOverlay.class.getConstructor(Minecraft.class, type);
            Reflect.set(type, h, "tabList", k.newInstance(mc, h));
            type.getMethod("resetTitleTimes").invoke(h);
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
        return h;
    }

    /** The overlay message path: a chat listener (26.1: the client's, 26.2+: the {@code Gui}'s) and a narrator. */
    private static void chatListener(Minecraft mc) {
        Object owner = hudField() == null ? mc : mc.gui;
        Class<?> type = hudField() == null ? Minecraft.class : net.minecraft.client.gui.Gui.class;
        if (Reflect.get(type, owner, "chatListener") == null) {
            Reflect.set(type, owner, "chatListener", new ChatListener(mc));
        }
        if (Reflect.get(Minecraft.class, mc, "narrator") == null) {
            GameNarrator n = Reflect.allocate(GameNarrator.class);
            Reflect.set(GameNarrator.class, n, "minecraft", mc);
            Reflect.set(Minecraft.class, mc, "narrator", n);
        }
    }

    private static String str(Object t) {
        return t == null ? "" : ((Component) t).getString();
    }

    private static int i(Class<?> type, Object h, String f) {
        return (int) Reflect.get(type, h, f);
    }

    @SuppressWarnings("unchecked")
    private static String record(Case c, int t) {
        Object h = c.hud;
        Class<?> type = h.getClass();
        Json j = new Json().beginObject();
        j.field("type", "tick").field("t", t);
        j.key("packets").raw(c.packets.endArray().toString());
        j.key("hud").beginObject();
        j.field("title", str(Reflect.get(type, h, "title")));
        j.field("subtitle", str(Reflect.get(type, h, "subtitle")));
        j.field("title_ticks", i(type, h, "titleTime"));
        j.key("times").beginArray()
                .value(i(type, h, "titleFadeInTime"))
                .value(i(type, h, "titleStayTime"))
                .value(i(type, h, "titleFadeOutTime")).endArray();
        j.field("bar", str(Reflect.get(type, h, "overlayMessageString")));
        j.field("bar_ticks", i(type, h, "overlayMessageTime"));
        PlayerTabOverlay tab = (PlayerTabOverlay) Reflect.get(type, h, "tabList");
        Component header = (Component) Reflect.get(PlayerTabOverlay.class, tab, "header");
        Component footer = (Component) Reflect.get(PlayerTabOverlay.class, tab, "footer");
        j.key("header").value(header == null ? null : header.getString());
        j.key("footer").value(footer == null ? null : footer.getString());
        j.key("bosses").beginArray();
        BossHealthOverlay overlay = (BossHealthOverlay) Reflect.get(type, h, "bossOverlay");
        Map<UUID, LerpingBossEvent> bars = (Map<UUID, LerpingBossEvent>) Reflect.get(BossHealthOverlay.class, overlay, "events");
        for (Map.Entry<UUID, LerpingBossEvent> e : bars.entrySet()) {
            LerpingBossEvent b = e.getValue();
            j.beginObject();
            j.field("id", e.getKey().toString());
            j.field("name", b.getName().getString());
            j.fieldF32("progress", (float) Reflect.get(LerpingBossEvent.class, b, "targetPercent"));
            j.field("color", b.getColor().ordinal());
            j.field("style", b.getOverlay().ordinal());
            j.field("flags", (b.shouldDarkenScreen() ? 1 : 0) | (b.shouldPlayBossMusic() ? 2 : 0) | (b.shouldCreateWorldFog() ? 4 : 0));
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
        Harness.init();
        new Harness.Run(new Scenario(name).fill(-2, 63, -2, 2, 63, 2, States.id("minecraft:stone")).spawn(0.5, 64.0, 0.5, 0.0F, 0.0F));
        Minecraft mc = Harness.client;
        chatListener(mc);
        java.lang.reflect.Field hf = hudField();
        Object old;
        Object hud;
        try {
            if (hf != null) {
                old = hf.get(mc.gui);
                hud = newHud(mc, old.getClass(), old);
                hf.set(mc.gui, hud);
            } else {
                old = mc.gui;
                hud = newHud(mc, old.getClass(), old);
                Reflect.set(Minecraft.class, mc, "gui", hud);
            }
        } catch (IllegalAccessException e) {
            throw new IllegalStateException(e);
        }
        try {
            sink.accept(new Json().beginObject().field("type", "case").field("name", name).field("desc", desc).endObject().toString());
            Case c = new Case(hud);
            java.lang.reflect.Method tick = hud.getClass().getMethod("tick", boolean.class);
            for (int t = 1; t <= ticks; t++) {
                c.packets = new Json().beginArray();
                script.tick(c, t);
                // Minecraft.tick: the HUD ticks after the tick's packets (not paused)
                tick.invoke(hud, false);
                sink.accept(record(c, t));
            }
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        } finally {
            try {
                if (hf != null) {
                    hf.set(mc.gui, old);
                } else {
                    Reflect.set(Minecraft.class, mc, "gui", old);
                }
            } catch (IllegalAccessException e) {
                throw new IllegalStateException(e);
            }
        }
    }

    /** Titles: subtitle first, title, new times while showing, clear, reset, empty texts. */
    private static void titles(Case c, int t) {
        switch (t) {
            case 1 -> subtitle(c, 1);
            case 2 -> title(c, 0);
            case 30 -> times(c, 5, 10, 5);
            case 60 -> title(c, 3);
            case 65 -> clear(c, false);
            case 67 -> title(c, 4);
            case 70 -> clear(c, true);
            case 71 -> title(c, 0);
            case 72 -> subtitle(c, 2);
            case 180 -> {
                times(c, -1, 3, -1);
                title(c, 5);
            }
            case 190 -> times(c, -1, -1, -1);
            case 200 -> {
                title(c, 6);
                clear(c, true);
            }
            default -> {}
        }
    }

    /** Action bars (packet and overlay chat), header / footer and boss bars. */
    private static void bars(Case c, int t) {
        switch (t) {
            case 1 -> overlay(c, 0);
            case 20 -> actionBar(c, 4);
            case 40 -> header(c, 0, 1);
            case 50 -> header(c, 2, 3);
            case 60 -> {
                boss(c, BARS[0], 0, 0, 0.5F, 2, 1, 1);
                boss(c, BARS[1], 0, 3, 1.0F, 6, 4, 6);
            }
            case 70 -> boss(c, BARS[0], 2, 0, 0.25F, 0, 0, 0);
            case 75 -> boss(c, BARS[1], 3, 4, 0, 0, 0, 0);
            case 80 -> boss(c, BARS[0], 4, 0, 0, 5, 3, 0);
            case 85 -> boss(c, BARS[1], 5, 0, 0, 0, 0, 7);
            case 90 -> {
                overlay(c, 2);
                header(c, 6, 2);
                boss(c, BARS[0], 1, 0, 0, 0, 0, 0);
            }
            case 95 -> boss(c, BARS[0], 0, 1, 0.0F, 1, 2, 0);
            case 100 -> boss(c, BARS[1], 0, 1, 0.75F, 3, 0, 2);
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
                List<UUID> ids = new ArrayList<>(c.bars.keySet());
                UUID known = ids.isEmpty() ? null : ids.get(r.nextInt(ids.size()));
                if (op >= 9 && known == null) {
                    op = 8;
                }
                switch (op) {
                    case 0, 1 -> title(c, r.nextInt(TEXTS));
                    case 2 -> subtitle(c, r.nextInt(TEXTS));
                    case 3 -> times(c, r.pick(TIMES), r.pick(TIMES), r.pick(TIMES));
                    case 4 -> clear(c, r.chance(0.5));
                    case 5 -> actionBar(c, r.nextInt(TEXTS));
                    case 6 -> overlay(c, r.nextInt(TEXTS));
                    case 7 -> header(c, r.nextInt(TEXTS), r.nextInt(TEXTS));
                    case 8 -> boss(c, BARS[r.nextInt(BARS.length)], 0, r.nextInt(TEXTS), PROGRESS[r.nextInt(PROGRESS.length)],
                            r.nextInt(7), r.nextInt(5), r.nextInt(8));
                    case 9 -> boss(c, known, 1, 0, 0, 0, 0, 0);
                    default -> boss(c, known, r.range(2, 5), r.nextInt(TEXTS), PROGRESS[r.nextInt(PROGRESS.length)],
                            r.nextInt(7), r.nextInt(5), r.nextInt(8));
                }
            }
        };
    }

    static void golden(Consumer<String> sink) {
        run("hud_titles", "subtitle, title, times while showing, clear, reset, empty and formatted texts", 220, HudDump::titles, sink);
        run("hud_bars", "action bars (packet, overlay chat), tab list header / footer, boss bars", 160, HudDump::bars, sink);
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
