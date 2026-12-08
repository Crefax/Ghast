package ghast.oracle.modern;

import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import io.netty.buffer.ByteBufUtil;
import io.netty.buffer.Unpooled;
import net.minecraft.client.KeyMapping;
import net.minecraft.client.Minecraft;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.network.RegistryFriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.Packet;
import net.minecraft.network.protocol.game.ClientGamePacketListener;
import net.minecraft.network.protocol.game.ClientboundBlockUpdatePacket;
import net.minecraft.network.protocol.game.ClientboundContainerSetSlotPacket;
import net.minecraft.network.protocol.game.ClientboundGameEventPacket;
import net.minecraft.network.protocol.game.ClientboundPlayerAbilitiesPacket;
import net.minecraft.network.protocol.game.ClientboundPlayerPositionPacket;
import net.minecraft.network.protocol.game.ClientboundSetHeldSlotPacket;
import net.minecraft.network.protocol.game.ServerboundPlayerActionPacket;
import net.minecraft.world.entity.PositionMoveRotation;
import net.minecraft.world.entity.Relative;
import net.minecraft.world.entity.player.Abilities;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.level.GameType;
import net.minecraft.world.phys.Vec3;

import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.List;
import java.util.function.Consumer;

/**
 * Held-button digging through the real client (golden {@code held_dig.jsonl.gz}, every modern
 * version): per tick a scripted look and mouse / key state, and the part of {@code Minecraft.tick}
 * that turns them into packets — the crosshair pick ({@code Minecraft.pick}), then the tail of
 * {@code Minecraft.handleKeybinds}: a hotbar key (then the game mode's slot sync, as a client mod
 * that selects a slot does: ghast's {@code select_slot} sends the slot at once, where vanilla alone
 * waits for the next sync), the swap and drop keys, the attack clicks
 * ({@code Minecraft.startAttack}), the use clicks and the held use ({@code Minecraft.startUseItem}),
 * and the held attack ({@code Minecraft.continueAttack}); then the miss delay counts down. The three
 * {@code Minecraft} methods are the real ones (called reflectively); only the key loop around them is
 * written here (the real one also reads keys and screens the headless client has not got).
 *
 * <p>Server packets are events: wire bytes (name + body hex, as the server would send them) that the
 * real {@code ClientPacketListener} handles before the tick — block updates, slot updates of our
 * inventory, held-slot changes, teleports, game mode changes. Each tick record carries every packet
 * the client sent in that tick as name + body hex ({@code wire}), in order, besides the usual tick
 * record. Schema: oracle/README.md, "held_dig.jsonl.gz (26.x)".
 *
 * <p>The world: a stone floor at y 63 and three target blocks around the player at (0.5, 64, 0.5):
 * A (1, 65, 2) with its north and west faces in view, B (-1, 65, 2) (north face), C (0, 67, 1)
 * (down face); the entity cases add a zombie at (0.5, 64, 2). Looks are aimed at points on those
 * faces (with jitter), at the zombie, or at the sky (a miss).
 */
final class HeldDig {
    static final int ATTACK = 256;
    static final int FUZZ_CASES = 240;
    static final int FUZZ_TICKS = 60;

    /** On while a held-dig case runs: {@code Harness.Run.step} calls {@link #keys} instead of its use key. */
    static boolean active;

    private HeldDig() {}

    // --- events ---

    /** A server packet (wire bytes: name and body hex). */
    record Wire(String name, String hex, Packet<?> packet) implements Scenario.VersionEvent {}

    /** A hotbar key (applied in the key handling). */
    record Hotbar(int slot) implements Scenario.VersionEvent {}

    /** A press of the drop ("drop") or swap-hands ("swap") key. */
    record Press(String key) implements Scenario.VersionEvent {}

    /**
     * {@code n} clicks of the attack button this tick on top of its held state (the clicks between two
     * ticks: each one {@code KeyMapping.click}, which {@code consumeClick} hands out).
     */
    record Clicks(int n) implements Scenario.VersionEvent {}

    private static int pendingHotbar = -1;
    private static int pendingClicks;
    private static boolean pendingDrop, pendingSwap;

    static boolean apply(Harness.Run run, Scenario.VersionEvent e) {
        if (e instanceof Wire w) {
            RegistryFriendlyByteBuf b = new RegistryFriendlyByteBuf(Unpooled.wrappedBuffer(ByteBufUtil.decodeHexDump(w.hex())),
                    Harness.listener.registryAccess());
            @SuppressWarnings("unchecked")
            Packet<ClientGamePacketListener> p = (Packet<ClientGamePacketListener>) codec(w.packet()).decode(b);
            p.handle(Harness.listener);
            return true;
        }
        if (e instanceof Hotbar h) {
            pendingHotbar = h.slot();
            return true;
        }
        if (e instanceof Clicks k) {
            pendingClicks = k.n();
            return true;
        }
        if (e instanceof Press p) {
            if (p.key().equals("drop")) {
                pendingDrop = true;
            } else {
                pendingSwap = true;
            }
            return true;
        }
        return false;
    }

    static boolean event(Json j, Scenario.VersionEvent e) {
        if (e instanceof Wire w) {
            j.field("type", "wire").field("name", w.name()).field("hex", w.hex());
        } else if (e instanceof Hotbar h) {
            j.field("type", "hotbar").field("slot", h.slot());
        } else if (e instanceof Clicks k) {
            j.field("type", "clicks").field("n", k.n());
        } else if (e instanceof Press p) {
            j.field("type", p.key());
        } else {
            return false;
        }
        return true;
    }

    // --- the key handling ---

    private static Method pick, startAttack, continueAttack, startUseItem;
    private static final Method ENSURE_CARRIED;

    static {
        try {
            ENSURE_CARRIED = net.minecraft.client.multiplayer.MultiPlayerGameMode.class.getDeclaredMethod("ensureHasSentCarriedItem");
            ENSURE_CARRIED.setAccessible(true);
        } catch (NoSuchMethodException ex) {
            throw new IllegalStateException(ex);
        }
    }

    private static Method method(String name, Class<?>... types) throws NoSuchMethodException {
        Method m = Minecraft.class.getDeclaredMethod(name, types);
        m.setAccessible(true);
        return m;
    }

    private static Object call(Method m, Object... args) {
        try {
            return m.invoke(Harness.client, args);
        } catch (ReflectiveOperationException ex) {
            throw new IllegalStateException(m.getName(), ex.getCause() != null ? ex.getCause() : ex);
        }
    }

    /** The pick and the attack / use part of {@code Minecraft.handleKeybinds} for one tick. */
    static void keys(Harness.Run run, Scenario.Tick t) {
        Minecraft mc = Harness.client;
        int rcd = Reflect.getInt(Minecraft.class, mc, "rightClickDelay");
        if (rcd > 0) {
            Reflect.setInt(Minecraft.class, mc, "rightClickDelay", rcd - 1);
        }
        call(pick, 1.0F);
        KeyMapping atk = Harness.options.keyAttack;
        boolean down = (t.keys() & ATTACK) != 0;
        if (down && !atk.isDown()) {
            Reflect.setInt(KeyMapping.class, atk, "clickCount", Reflect.getInt(KeyMapping.class, atk, "clickCount") + 1);
        }
        atk.setDown(down);
        if (pendingClicks > 0) {
            Reflect.setInt(KeyMapping.class, atk, "clickCount", Reflect.getInt(KeyMapping.class, atk, "clickCount") + pendingClicks);
            pendingClicks = 0;
        }
        if (pendingHotbar >= 0) {
            // A hotbar key, then the slot sync a client mod does when it selects a slot (ghast's
            // select_slot sends the slot at once; vanilla alone would send it at the next sync).
            run.player.getInventory().setSelectedSlot(pendingHotbar);
            pendingHotbar = -1;
            try {
                ENSURE_CARRIED.invoke(mc.gameMode);
            } catch (ReflectiveOperationException ex) {
                throw new IllegalStateException(ex);
            }
        }
        if (pendingSwap) {
            pendingSwap = false;
            if (!run.player.isSpectator()) {
                Harness.listener.send(new ServerboundPlayerActionPacket(ServerboundPlayerActionPacket.Action.SWAP_ITEM_WITH_OFFHAND,
                        BlockPos.ZERO, Direction.DOWN));
            }
        }
        if (pendingDrop) {
            pendingDrop = false;
            if (!run.player.isSpectator()) {
                Compat.dropKey(mc, run.player);
            }
        }
        KeyMapping use = Harness.options.keyUse;
        boolean instant = false;
        if (run.player.isUsingItem()) {
            if (!use.isDown()) {
                mc.gameMode.releaseUsingItem(run.player);
            }
            while (atk.consumeClick()) {
                // dropped, as in vanilla
            }
            while (use.consumeClick()) {
                // dropped
            }
        } else {
            while (atk.consumeClick()) {
                instant |= (Boolean) call(startAttack);
            }
            while (use.consumeClick()) {
                call(startUseItem);
            }
        }
        if (use.isDown() && Reflect.getInt(Minecraft.class, mc, "rightClickDelay") == 0 && !run.player.isUsingItem()) {
            call(startUseItem);
        }
        call(continueAttack, !instant && atk.isDown());
        int miss = Reflect.getInt(Minecraft.class, mc, "missTime");
        if (miss > 0) {
            Reflect.setInt(Minecraft.class, mc, "missTime", miss - 1);
        }
    }

    // --- the cases ---

    /** Points on the target faces (before jitter). */
    private static final double[][] POINTS = {
        {1.5, 65.5, 2.0}, // A north
        {1.0, 65.5, 2.5}, // A west
        {-0.5, 65.5, 2.0}, // B north
        {0.5, 67.0, 1.5}, // C down
        null, // the sky
        {0.5, 65.2, 1.75}, // the zombie's front (spawned by the entity cases)
        {0.5, 64.0, 0.5}, // the floor's top under the player (straight down)
        {0.0, 65.5, 2.05}, // B east, past the zombie's side (a block there would overlap the zombie)
    };
    static final int A_N = 0, A_W = 1, B_N = 2, C_D = 3, SKY = 4, MOB = 5, FLOOR = 6, B_E = 7;
    private static final int[] A = {1, 65, 2}, B = {-1, 65, 2}, C = {0, 67, 1};
    private static final double EYE = 64.0 + 1.62;

    private static float[] look(int target, Rng rng) {
        if (target == SKY) {
            return new float[] {rng == null ? 10.0F : (float) (rng.nextDouble() * 40 - 20), -70.0F};
        }
        double[] p = POINTS[target];
        double jx = 0, jy = rng == null ? 0 : (rng.nextDouble() - 0.5) * 0.6, jz = 0;
        if (target == A_N || target == B_N) {
            jx = rng == null ? 0 : (rng.nextDouble() - 0.5) * 0.6;
        } else if (target == MOB) {
            jx = rng == null ? 0 : (rng.nextDouble() - 0.5) * 0.3;
        } else if (target == A_W) {
            jz = rng == null ? 0 : (rng.nextDouble() - 0.5) * 0.6;
        } else {
            jx = rng == null ? 0 : (rng.nextDouble() - 0.5) * 0.6;
            jz = rng == null ? 0 : (rng.nextDouble() - 0.5) * 0.6;
            jy = 0;
        }
        double dx = p[0] + jx - 0.5, dy = p[1] + jy - EYE, dz = p[2] + jz - 0.5;
        float yaw = (float) Math.toDegrees(-Math.atan2(dx, dz));
        float pitch = (float) Math.toDegrees(-Math.atan2(dy, Math.sqrt(dx * dx + dz * dz)));
        return new float[] {yaw, pitch};
    }

    /** A case under construction (also the item cooldown cases', {@link Cooldowns}). */
    static final class Case {
        final Scenario sc;
        final List<Scenario.Event> next = new ArrayList<>();
        int teleportId = 100;
        int stateId = 1;

        Case(String name, String a, String b, String c) {
            sc = new Scenario(name).spawn(0.5, 64, 0.5, 0, 0);
            sc.fill(-6, 63, -6, 6, 63, 6, States.id("minecraft:stone"), 0);
            block(A, a);
            block(B, b);
            block(C, c);
        }

        private void block(int[] p, String name) {
            if (name != null) {
                sc.fill(p[0], p[1], p[2], p[0], p[1], p[2], States.id("minecraft:" + name), 0);
            }
        }

        Case ev(Scenario.Event e) {
            next.add(e);
            return this;
        }

        Case wire(Packet<?> p) {
            RegistryFriendlyByteBuf b = Harness.buf();
            codec(p).encode(b, p);
            byte[] bytes = new byte[b.readableBytes()];
            b.readBytes(bytes);
            return ev(new Wire(p.type().id().getPath(), ByteBufUtil.hexDump(bytes), p));
        }

        Case slot(int hotbar, String item, int damage) {
            ItemStack st = item == null ? ItemStack.EMPTY : new ItemStack(Reg.item(item));
            if (damage > 0) {
                st.setDamageValue(damage);
            }
            return wire(new ClientboundContainerSetSlotPacket(0, stateId++, 36 + hotbar, st));
        }

        /** A stack in an inventory menu slot (36 + n: hotbar n, 45: the off hand). */
        Case menuSlot(int slot, ItemStack st) {
            return wire(new ClientboundContainerSetSlotPacket(0, stateId++, slot, st));
        }

        Case setBlock(int[] p, String name) {
            return wire(new ClientboundBlockUpdatePacket(new BlockPos(p[0], p[1], p[2]), States.byId(States.id("minecraft:" + name))));
        }

        Case mode(GameType gm) {
            wire(new ClientboundGameEventPacket(ClientboundGameEventPacket.CHANGE_GAME_MODE, gm.getId()));
            Abilities ab = new Abilities();
            gm.updatePlayerAbilities(ab);
            return wire(new ClientboundPlayerAbilitiesPacket(ab));
        }

        Case teleport(double dx, double dy, double dz) {
            // Relative position and rotation (flags x | y | z | yaw | pitch): a nudge in place.
            return wire(new ClientboundPlayerPositionPacket(teleportId++, new PositionMoveRotation(new Vec3(dx, dy, dz), Vec3.ZERO, 0, 0),
                    Relative.unpack(0x1f)));
        }

        /** A zombie in front of the player (entity id 50), facing it. */
        Case zombie() {
            return wire(new net.minecraft.network.protocol.game.ClientboundAddEntityPacket(50, new java.util.UUID(0x656e74L, 50), 0.5, 64.0,
                    2.0, 0.0F, 180.0F, Reg.entity("zombie"), 0, Vec3.ZERO, 180.0));
        }

        Case serverHotbar(int slot) {
            return wire(new ClientboundSetHeldSlotPacket(slot));
        }

        /** {@code n} ticks with the given keys and look target. */
        Case run(int n, int keys, int target, Rng rng) {
            for (int i = 0; i < n; i++) {
                float[] l = look(target, rng);
                sc.ticks.add(new Scenario.Tick(keys, l[0], l[1], List.copyOf(next)));
                next.clear();
            }
            return this;
        }

        Case hold(int n, int target) {
            return run(n, ATTACK, target, null);
        }

        Case idle(int n, int target) {
            return run(n, 0, target, null);
        }
    }

    /** The hand-written cases. */
    static List<Scenario> cases() {
        List<Scenario> out = new ArrayList<>();
        // Hand: dirt held on one face until it breaks, then the empty spot.
        out.add(new Case("hold_dirt_hand", "dirt", "stone", null).hold(25, A_N).sc);
        // Face changes on a slow block: north, west and back, by hand and with tools.
        out.add(new Case("faces_dirt_hand", "dirt", "stone", null).hold(4, A_N).hold(3, A_W).hold(2, A_N).hold(1, A_W)
                .hold(1, A_N).hold(12, A_W).sc);
        out.add(new Case("faces_stone_pick", "stone", "dirt", null).slot(0, "wooden_pickaxe", 0).idle(1, A_N).hold(3, A_N)
                .hold(3, A_W).hold(3, A_N).hold(3, A_W).hold(20, A_N).sc);
        out.add(new Case("faces_planks_hand", "oak_planks", "dirt", null).hold(5, A_W).hold(5, A_N).hold(5, A_W).hold(5, A_N).sc);
        // Instant break, the block put back by the server between holds; face changes during the delay.
        Case inst = new Case("faces_instant_tnt", "tnt", "stone", null).hold(2, A_N).hold(2, A_W).hold(2, A_N);
        for (int i = 0; i < 4; i++) {
            inst.setBlock(A, "tnt").hold(3, i % 2 == 0 ? A_W : A_N).hold(3, A_N);
        }
        out.add(inst.sc);
        // Tool switch mid-dig (hotbar key), faces changing around it.
        out.add(new Case("tool_switch_dirt", "dirt", "stone", null).slot(0, "wooden_pickaxe", 0).slot(1, "wooden_shovel", 0).idle(1, A_N)
                .hold(3, A_N).ev(new Hotbar(1)).hold(2, A_N).hold(2, A_W).ev(new Hotbar(0)).hold(2, A_W).hold(10, A_N).sc);
        // The server damages the tool mid-dig (its slot update: same item, another damage).
        out.add(new Case("tool_damaged_stone", "stone", "dirt", null).slot(0, "wooden_pickaxe", 0).idle(1, A_N).hold(4, A_N)
                .slot(0, "wooden_pickaxe", 1).hold(3, A_N).hold(2, A_W).slot(0, "wooden_pickaxe", 2).hold(20, A_W).sc);
        out.add(new Case("stack_count_dirt", "dirt", "stone", null).slot(0, "dirt", 0).idle(1, A_N).hold(3, A_N)
                .wire(new ClientboundContainerSetSlotPacket(0, 77, 36, new ItemStack(Reg.item("dirt"), 5))).hold(3, A_N).hold(15, A_W).sc);
        // Target changes: A, B, back on A (the held button goes on silently on the last start's block).
        out.add(new Case("targets_dirt", "dirt", "dirt", "dirt").hold(4, A_N).hold(3, B_N).hold(3, A_N).hold(3, C_D).hold(3, A_W)
                .hold(15, A_N).sc);
        // Aborted by a look at the sky, then back.
        out.add(new Case("abort_sky_back", "dirt", "stone", null).hold(5, A_N).hold(3, SKY).hold(4, A_N).hold(2, A_W).hold(15, A_N).sc);
        // Released and pressed again on the same block.
        out.add(new Case("release_press", "dirt", "stone", null).hold(5, A_N).idle(2, A_N).hold(3, A_W).idle(1, A_W).hold(15, A_N).sc);
        // Creative: instant breaks every 5 ticks, faces changing, blocks put back.
        Case cr = new Case("creative_hold", "dirt", "stone", "dirt").mode(GameType.CREATIVE).idle(1, A_N).hold(3, A_N).hold(3, A_W);
        for (int i = 0; i < 4; i++) {
            cr.setBlock(A, "dirt").hold(4, i % 2 == 0 ? A_N : A_W);
        }
        cr.hold(4, C_D).hold(4, B_N);
        out.add(cr.sc);
        out.add(new Case("creative_sword", "dirt", "stone", null).mode(GameType.CREATIVE).slot(0, "iron_sword", 0).idle(1, A_N)
                .hold(8, A_N).hold(4, A_W).idle(2, A_N).hold(4, SKY).sc);
        out.add(new Case("creative_to_survival", "dirt", "stone", null).mode(GameType.CREATIVE).idle(1, A_N).hold(3, B_N)
                .mode(GameType.SURVIVAL).hold(4, A_N).hold(3, A_W).mode(GameType.CREATIVE).hold(6, A_W).sc);
        // A teleport (a nudge in place) while a dig is in progress, while holding on, and while idle.
        out.add(new Case("teleport_mid_dig", "dirt", "stone", null).hold(5, A_N).teleport(0, 0, 0).hold(3, A_N).hold(2, A_W)
                .teleport(0, 0, 0).idle(1, A_W).hold(15, A_W).sc);
        out.add(new Case("teleport_mid_dig_stone", "stone", "dirt", null).slot(0, "wooden_pickaxe", 0).idle(1, A_N).hold(6, A_N)
                .teleport(0.01, 0, 0).hold(4, A_N).teleport(0, 0, 0).hold(25, A_N).sc);
        out.add(new Case("teleport_idle", "dirt", "stone", null).hold(4, A_N).idle(1, A_N).teleport(0, 0, 0).idle(2, A_N).hold(12, A_N).sc);
        // Which actions punch / swing: attack the sky, start and continue a dig, use on a block and in the air, drop, swap.
        out.add(new Case("swings_sky", "dirt", "stone", null).hold(1, SKY).idle(1, SKY).hold(1, SKY).idle(12, SKY).hold(3, SKY).sc);
        out.add(new Case("swings_use_block", "dirt", "stone", null).slot(0, "dirt", 0).idle(1, A_N).run(1, Scenario.USE, B_N, null)
                .idle(5, A_N).run(1, Scenario.USE, A_W, null).idle(1, A_N).sc);
        out.add(new Case("swings_use_air", null, null, null).slot(0, "snowball", 0).idle(1, SKY).run(1, Scenario.USE, SKY, null)
                .idle(5, SKY).sc);
        out.add(new Case("swings_drop_swap", "dirt", "stone", null).slot(0, "dirt", 0).slot(1, "wooden_pickaxe", 0).idle(1, A_N)
                .ev(new Press("drop")).idle(1, A_N).ev(new Press("swap")).idle(1, A_N).ev(new Press("drop")).hold(3, A_N)
                .ev(new Press("swap")).hold(3, A_N).sc);
        // Drop after a held-slot change: a hotbar key, and the server's held slot, in the same tick.
        out.add(new Case("drop_after_hotbar", "dirt", "stone", null).slot(0, "dirt", 0).slot(1, "cobblestone", 0).idle(1, A_N)
                .ev(new Hotbar(1)).ev(new Press("drop")).idle(1, A_N).idle(1, A_N).sc);
        out.add(new Case("drop_after_server_slot", "dirt", "stone", null).slot(0, "dirt", 0).slot(2, "cobblestone", 0).idle(1, A_N)
                .serverHotbar(2).ev(new Press("drop")).idle(1, A_N).serverHotbar(0).idle(1, A_N).serverHotbar(2).ev(new Press("swap"))
                .idle(1, A_N).serverHotbar(1).hold(4, A_N).sc);
        // Attacks on an entity: the attack and its punch / swing, the held button on the entity (no
        // dig) and then onto a block; creative: the attack's 5-tick dig delay (26.3).
        out.add(new Case("attack_mob", "dirt", "stone", null).zombie().idle(1, MOB).hold(3, MOB).hold(4, A_N).idle(1, A_N)
                .hold(1, MOB).idle(1, MOB).hold(2, MOB).sc);
        out.add(new Case("attack_mob_creative", "dirt", "stone", null).mode(GameType.CREATIVE).zombie().idle(1, MOB).hold(1, MOB)
                .hold(8, A_N).idle(1, MOB).hold(1, MOB).idle(1, A_N).hold(8, B_N).sc);
        out.add(new Case("attack_mob_then_dig", "dirt", "stone", null).zombie().slot(0, "wooden_shovel", 0).idle(1, MOB).hold(1, MOB)
                .idle(1, A_N).hold(6, A_N).hold(2, MOB).hold(6, A_N).sc);
        // Queued clicks: several attacks in one tick (each resets the cooldown), with the held
        // button's press, misses at the sky whose delay holds back the rest of the tick (held: the
        // next ticks too), clicks on a block (a dig start, then the miss of a broken block).
        for (GameType gm : new GameType[] {GameType.SURVIVAL, GameType.CREATIVE}) {
            Case k = new Case(gm == GameType.SURVIVAL ? "attack_mob_clicks" : "attack_mob_clicks_creative", "dirt", "stone", null);
            if (gm == GameType.CREATIVE) {
                k.mode(gm);
            }
            out.add(k.zombie().idle(1, MOB).ev(new Clicks(3)).idle(1, MOB).ev(new Clicks(2)).hold(1, MOB).ev(new Clicks(3)).idle(1, SKY)
                    .ev(new Clicks(2)).hold(1, SKY).ev(new Clicks(1)).hold(1, SKY).ev(new Clicks(2)).idle(1, MOB).ev(new Clicks(2))
                    .idle(1, MOB).ev(new Clicks(2)).idle(1, A_N).idle(2, A_N).ev(new Clicks(4)).idle(1, MOB).idle(2, MOB).sc);
        }
        return out;
    }

    private static final String[] BLOCKS = {"dirt", "stone", "oak_planks", "tnt", "glass", "oak_log", "netherrack", "gravel", "obsidian"};
    private static final String[] TOOLS = {"wooden_pickaxe", "stone_shovel", "iron_axe", "golden_pickaxe", "shears", "iron_sword", "dirt"};

    /** Random cases: looks wander over the targets with the button held or not, server and key events mixed in. */
    static Scenario fuzz(long seed, int k, int ticks) {
        Rng rng = new Rng(seed * 0x9E3779B97F4A7C15L + k);
        Case c = new Case("fuzz_" + k, rng.pick(BLOCKS), rng.pick(BLOCKS), rng.chance(0.5) ? rng.pick(BLOCKS) : null);
        for (int s = 0; s < 3; s++) {
            if (rng.chance(0.7)) {
                c.slot(s, rng.pick(TOOLS), 0);
            }
        }
        if (rng.chance(0.15)) {
            c.mode(GameType.CREATIVE);
        }
        int target = rng.nextInt(5);
        boolean down = true;
        for (int t = 0; t < ticks; t++) {
            if (rng.chance(0.25)) {
                target = rng.chance(0.1) ? SKY : rng.nextInt(4);
            }
            if (rng.chance(0.08)) {
                down = !down;
            }
            if (rng.chance(0.05)) {
                c.ev(new Hotbar(rng.nextInt(3)));
            }
            if (rng.chance(0.06)) {
                int[][] all = {A, B, C};
                c.setBlock(all[rng.nextInt(3)], rng.pick(BLOCKS));
            }
            if (rng.chance(0.03)) {
                int s = rng.nextInt(3);
                String tool = rng.pick(TOOLS);
                c.slot(s, tool, tool.equals("dirt") ? 0 : rng.nextInt(3));
            }
            if (rng.chance(0.025)) {
                c.teleport(0, 0, 0);
            }
            if (rng.chance(0.02)) {
                c.serverHotbar(rng.nextInt(3));
            }
            if (rng.chance(0.015)) {
                c.mode(rng.chance(0.5) ? GameType.CREATIVE : GameType.SURVIVAL);
            }
            if (rng.chance(0.02)) {
                c.ev(new Press(rng.chance(0.6) ? "drop" : "swap"));
            }
            c.run(1, down ? ATTACK : 0, target, rng);
        }
        return c.sc;
    }

    // --- output ---

    /** More tick record fields ({@code "name":value} pairs without braces) after {@code wire}, or none. */
    static java.util.function.Function<Harness.Run, String> extraRecord;

    /** Called with each new run before its first tick, or none. */
    static Consumer<Harness.Run> onStart;

    /** The harness and the {@code Minecraft} methods the key handling calls. */
    static void prepare() {
        Harness.init();
        try {
            pick = method("pick", float.class);
            startAttack = method("startAttack");
            continueAttack = method("continueAttack", boolean.class);
            startUseItem = method("startUseItem");
        } catch (NoSuchMethodException ex) {
            throw new IllegalStateException(ex);
        }
    }

    static void lines(Consumer<String> sink) {
        prepare();
        List<Scenario> all = new ArrayList<>(cases());
        for (int k = 0; k < FUZZ_CASES; k++) {
            all.add(fuzz(1, k, FUZZ_TICKS));
        }
        for (Scenario sc : all) {
            run(sc, sink);
        }
    }

    static void run(Scenario sc, Consumer<String> sink) {
        active = true;
        pendingHotbar = -1;
        pendingClicks = 0;
        pendingDrop = false;
        pendingSwap = false;
        try {
            Harness.Run run = new Harness.Run(sc);
            if (onStart != null) {
                onStart.accept(run);
            }
            Minecraft mc = Harness.client;
            Reflect.set(Minecraft.class, mc, "hitResult", null);
            Reflect.setInt(Minecraft.class, mc, "missTime", 0);
            Reflect.setInt(Minecraft.class, mc, "rightClickDelay", 0);
            Compat.beforeHeldDig(mc);
            KeyMapping atk = Harness.options.keyAttack;
            atk.setDown(false);
            Reflect.setInt(KeyMapping.class, atk, "clickCount", 0);
            sink.accept(Recorder.header(sc, run, Main.VERSION));
            sink.accept(Recorder.tick(run, null));
            for (Scenario.Tick t : sc.ticks) {
                run.step(t);
                String wire = wire(Harness.connection.sent);
                String rec = Recorder.tick(run, t);
                String more = extraRecord == null ? "" : "," + extraRecord.apply(run);
                sink.accept(rec.substring(0, rec.length() - 1) + ",\"wire\":" + wire + more + "}");
            }
            // The dig state does not outlive the case (a fresh game mode per run anyway).
            Harness.options.keyAttack.setDown(false);
        } finally {
            active = false;
            Harness.releaseKeys();
        }
    }

    private static String wire(List<Packet<?>> sent) {
        Json j = new Json().beginArray();
        for (Packet<?> p : sent) {
            RegistryFriendlyByteBuf b = Harness.buf();
            codec(p).encode(b, p);
            byte[] bytes = new byte[b.readableBytes()];
            b.readBytes(bytes);
            j.beginArray().value(p.type().id().getPath()).value(ByteBufUtil.hexDump(bytes)).endArray();
        }
        return j.endArray().toString();
    }

    /** A packet's own stream codec (its class's, or an enclosing class's, {@code STREAM_CODEC}). */
    @SuppressWarnings("unchecked")
    static StreamCodec<RegistryFriendlyByteBuf, Packet<?>> codec(Packet<?> p) {
        for (Class<?> c = p.getClass(); c != null; c = c.getSuperclass()) {
            try {
                Field f = c.getDeclaredField("STREAM_CODEC");
                f.setAccessible(true);
                return (StreamCodec<RegistryFriendlyByteBuf, Packet<?>>) f.get(null);
            } catch (NoSuchFieldException ignored) {
                // try the superclass
            } catch (IllegalAccessException ex) {
                throw new IllegalStateException(ex);
            }
        }
        throw new IllegalStateException("no STREAM_CODEC for " + p.getClass());
    }
}
