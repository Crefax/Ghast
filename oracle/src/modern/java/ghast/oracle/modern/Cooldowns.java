package ghast.oracle.modern;

import ghast.oracle.Scenario;
import io.netty.buffer.ByteBufUtil;
import net.minecraft.core.component.DataComponents;
import net.minecraft.network.RegistryFriendlyByteBuf;
import net.minecraft.network.protocol.Packet;
import net.minecraft.network.protocol.game.ClientboundCooldownPacket;
import net.minecraft.network.protocol.game.ClientboundEntityEventPacket;
import net.minecraft.network.protocol.game.ClientboundSetHealthPacket;
import net.minecraft.resources.Identifier;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.component.UseCooldown;

import java.util.ArrayList;
import java.util.List;
import java.util.Optional;
import java.util.function.Consumer;

/**
 * Item cooldowns through the real modern client (golden {@code cooldowns.jsonl.gz}, every modern
 * version): the {@link HeldDig} world, key handling and record (per tick the packets the client
 * sent, as wire bytes), with cases where a stack cools down — the client's own cooldowns from the
 * {@code use_cooldown} component (ender pearls, wind charges, chorus fruit finished by the server's
 * entity event 9, a custom component with a cooldown group two items share) and the server's
 * {@code cooldown} packets (set, replaced, removed; a shield, a block item, another group). Server
 * packets are events as in {@code held_dig.jsonl.gz}: stacks (with their components) in our
 * slots, health, entity events for our player, cooldowns.
 */
final class Cooldowns {
    private Cooldowns() {}

    private static final int USE = Scenario.USE;
    private static final int SKY = HeldDig.SKY, A_N = HeldDig.A_N;

    private static ItemStack stack(String item, int count) {
        return new ItemStack(Reg.item(item), count);
    }

    /** {@code item} with a {@code use_cooldown} component (seconds, an optional group). */
    private static ItemStack cooling(String item, int count, float seconds, String group) {
        ItemStack s = stack(item, count);
        s.set(DataComponents.USE_COOLDOWN, new UseCooldown(seconds, Optional.ofNullable(group).map(Identifier::parse)));
        return s;
    }

    private static ClientboundCooldownPacket cooldown(String group, int ticks) {
        return new ClientboundCooldownPacket(Identifier.parse(group), ticks);
    }

    /** {@code ClientboundEntityEventPacket} for our player (decoded from its wire bytes: no entity object needed). */
    private static HeldDig.Wire entityEvent(int status) {
        RegistryFriendlyByteBuf b = Harness.buf();
        b.writeInt(Harness.PLAYER_ENTITY_ID);
        b.writeByte(status);
        byte[] bytes = new byte[b.readableBytes()];
        b.readBytes(bytes);
        RegistryFriendlyByteBuf in = Harness.buf();
        in.writeBytes(bytes);
        Packet<?> p = ClientboundEntityEventPacket.STREAM_CODEC.decode(in);
        return new HeldDig.Wire(p.type().id().getPath(), ByteBufUtil.hexDump(bytes), p);
    }

    /** A case with {@code held} in hotbar slot 0 (and {@code off} in the off hand). */
    private static HeldDig.Case base(String name, ItemStack held, ItemStack off) {
        HeldDig.Case c = new HeldDig.Case(name, "stone", "stone", null);
        if (held != null) {
            c.menuSlot(36, held);
        }
        if (off != null) {
            c.menuSlot(45, off);
        }
        return c;
    }

    static List<Scenario> cases() {
        List<Scenario> out = new ArrayList<>();
        // Ender pearls (use_cooldown 1 s): one throw per 20 ticks with the key held, the use packet every 4.
        out.add(base("cd_pearls_held", stack("ender_pearl", 16), null).idle(1, SKY).run(70, USE, SKY, null).idle(2, SKY).sc);
        // The server's own pearl cooldown the tick after each throw restarts it (a throw every 24 ticks).
        HeldDig.Case echo = base("cd_pearls_server_echo", stack("ender_pearl", 16), null).idle(1, SKY).run(1, USE, SKY, null);
        for (int k = 0; k < 3; k++) {
            echo.wire(cooldown("minecraft:ender_pearl", 20)).run(24, USE, SKY, null);
        }
        out.add(echo.idle(2, SKY).sc);
        // Pearls in the main hand, snowballs in the off hand: while the pearl cools down the off hand throws.
        out.add(base("cd_pearls_snowball_offhand", stack("ender_pearl", 16), stack("snowball", 16)).idle(1, SKY)
                .run(46, USE, SKY, null).idle(2, SKY).sc);
        // On a block: the use on the block (an ender pearl's is PASS), then the use in the air.
        out.add(base("cd_pearls_on_block", stack("ender_pearl", 16), null).idle(1, A_N).run(46, USE, A_N, null)
                .idle(2, A_N).sc);
        // Wind charges: 0.5 s.
        out.add(base("cd_wind_charges_held", stack("wind_charge", 16), null).idle(1, SKY).run(40, USE, SKY, null).idle(2, SKY).sc);
        // The server's cooldowns on snowballs mid-hold: set, replaced, removed; another group changes nothing.
        out.add(base("cd_server_snowball_mid_hold", stack("snowball", 16), null).idle(1, SKY).run(18, USE, SKY, null)
                .wire(cooldown("minecraft:snowball", 25)).run(30, USE, SKY, null).wire(cooldown("minecraft:snowball", 30))
                .run(8, USE, SKY, null).wire(cooldown("minecraft:snowball", 0)).run(20, USE, SKY, null)
                .wire(cooldown("minecraft:egg", 40)).run(12, USE, SKY, null).idle(2, SKY).sc);
        // A custom use_cooldown group two items share (snowball and egg, 1.5 s, "test:throw"), a plain
        // snowball in slot 2 outside the group, the hotbar keys between them, the server's removal of the group.
        HeldDig.Case group = base("cd_group_shared", cooling("snowball", 16, 1.5F, "test:throw"), null)
                .menuSlot(37, cooling("egg", 16, 1.5F, "test:throw")).menuSlot(38, stack("snowball", 16)).idle(1, SKY)
                .run(6, USE, SKY, null).ev(new HeldDig.Hotbar(1)).run(10, USE, SKY, null).ev(new HeldDig.Hotbar(2))
                .run(6, USE, SKY, null).ev(new HeldDig.Hotbar(1)).run(20, USE, SKY, null).ev(new HeldDig.Hotbar(0))
                .run(6, USE, SKY, null).wire(cooldown("test:throw", 0)).run(6, USE, SKY, null).idle(2, SKY);
        out.add(group.sc);
        // A use_cooldown without a group: the item's own name is its group.
        out.add(base("cd_component_no_group", cooling("snowball", 16, 0.75F, null), stack("egg", 16)).idle(1, SKY)
                .run(30, USE, SKY, null).idle(2, SKY).sc);
        // A pearl stack whose use_cooldown is removed (none) next to the default one.
        ItemStack noCd = stack("ender_pearl", 16);
        noCd.remove(DataComponents.USE_COOLDOWN);
        out.add(base("cd_pearls_component_removed", noCd, null).idle(1, SKY).run(20, USE, SKY, null).idle(2, SKY).sc);
        // Chorus fruit (1 s) eaten with the key held: the server's entity event 9 finishes it on the client
        // (its own cooldown), then the stack; once with the server's cooldown after the event too.
        for (boolean server : new boolean[] {false, true}) {
            HeldDig.Case fruit = base(server ? "cd_chorus_fruit_server" : "cd_chorus_fruit", stack("chorus_fruit", 8), null)
                    .wire(new ClientboundSetHealthPacket(20.0F, 10, 0.0F)).idle(1, SKY).run(34, USE, SKY, null)
                    .ev(entityEvent(9));
            if (server) {
                fruit.wire(cooldown("minecraft:chorus_fruit", 20));
            }
            fruit.menuSlot(36, stack("chorus_fruit", 7)).run(50, USE, SKY, null).idle(2, SKY);
            out.add(fruit.sc);
        }
        // A raised shield disabled by the server (an axe hit): its 100-tick cooldown and entity event 30;
        // the key released and held again: refused until the cooldown ends.
        out.add(base("cd_shield_disabled", stack("shield", 1), null).idle(1, SKY).run(10, USE, SKY, null)
                .wire(cooldown("minecraft:shield", 100)).ev(entityEvent(30)).run(8, USE, SKY, null).idle(3, SKY)
                .run(100, USE, SKY, null).idle(2, SKY).sc);
        // Stone on a server cooldown clicked on block A: no placement until it ends (then one).
        out.add(base("cd_block_item_cooldown", stack("stone", 32), null).wire(cooldown("minecraft:stone", 30)).idle(1, A_N)
                .run(33, USE, A_N, null).idle(3, A_N).sc);
        return out;
    }

    /** An int component of a (private) record: its accessor method. */
    private static int component(Object record, String name) {
        try {
            java.lang.reflect.Method m = record.getClass().getDeclaredMethod(name);
            m.setAccessible(true);
            return (Integer) m.invoke(record);
        } catch (ReflectiveOperationException ex) {
            throw new IllegalStateException(ex);
        }
    }

    private static String hand(ItemStack s) {
        return s.isEmpty() ? "null"
                : "[" + net.minecraft.core.registries.BuiltInRegistries.ITEM.getId(s.getItem()) + "," + s.getCount() + "]";
    }

    /**
     * The tick record's extra fields: {@code "cooldowns"} (the player's {@code ItemCooldowns} after the
     * tick, {@code [[group, ticks left, duration]...]} sorted by group: end minus the tick count, end
     * minus start) and {@code "hands"} ({@code [main, off]}, each {@code [item id, count]} or null).
     */
    static String state(Harness.Run run) {
        net.minecraft.world.item.ItemCooldowns cd = run.player.getCooldowns();
        @SuppressWarnings("unchecked")
        java.util.Map<Identifier, Object> map = (java.util.Map<Identifier, Object>) Reflect.get(
                net.minecraft.world.item.ItemCooldowns.class, cd, "cooldowns");
        int now = Reflect.getInt(net.minecraft.world.item.ItemCooldowns.class, cd, "tickCount");
        java.util.TreeMap<String, Object> sorted = new java.util.TreeMap<>();
        for (java.util.Map.Entry<Identifier, Object> e : map.entrySet()) {
            sorted.put(e.getKey().toString(), e.getValue());
        }
        StringBuilder sb = new StringBuilder("\"cooldowns\":[");
        boolean first = true;
        for (java.util.Map.Entry<String, Object> e : sorted.entrySet()) {
            int start = component(e.getValue(), "startTime"), end = component(e.getValue(), "endTime");
            sb.append(first ? "" : ",").append("[\"").append(e.getKey()).append("\",").append(end - now).append(',')
                    .append(end - start).append(']');
            first = false;
        }
        sb.append("],\"hands\":[").append(hand(run.player.getMainHandItem())).append(',')
                .append(hand(run.player.getOffhandItem())).append(']');
        return sb.toString();
    }

    static void lines(Consumer<String> sink) {
        HeldDig.prepare();
        HeldDig.extraRecord = Cooldowns::state;
        try {
            for (Scenario sc : cases()) {
                HeldDig.run(sc, sink);
            }
        } finally {
            HeldDig.extraRecord = null;
        }
    }
}
