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
        out.addAll(instrumentCases());
        out.addAll(releaseCases());
        out.addAll(placeCases());
        out.addAll(quickChargeCases());
        out.addAll(entityCases());
        return out;
    }

    /** A name tag with a custom name (its {@code interactLivingEntity} on a zombie: SUCCESS on the client). */
    private static ItemStack namedTag() {
        ItemStack s = stack("name_tag", 4);
        s.set(DataComponents.CUSTOM_NAME, net.minecraft.network.chat.Component.literal("Bob"));
        return s;
    }

    /**
     * Right clicks on a zombie with a stack on cooldown (appended last, so the earlier cases of every
     * version are unchanged). 26.4 added a gate to {@code MultiPlayerGameMode.interact}: after the
     * interact packet, a hand whose stack {@code ItemCooldowns.isOnCooldown} answers PASS without
     * {@code Player.interactOn} (the item use in the air follows); up to 26.3 the cooldown is not
     * looked at there. A named name tag answers SUCCESS on a zombie, so the gate shows in the packets.
     */
    private static List<Scenario> entityCases() {
        List<Scenario> out = new ArrayList<>();
        // The server's name tag cooldown, held on the zombie through its end.
        out.add(base("cd_entity_name_tag", namedTag(), null).zombie().wire(cooldown("minecraft:name_tag", 20))
                .idle(1, HeldDig.MOB).run(30, USE, HeldDig.MOB, null).idle(2, HeldDig.MOB).sc);
        // Stone in the main hand (PASS on the zombie), the name tag in the off hand on cooldown; then the
        // server removes the cooldown mid-hold.
        out.add(base("cd_entity_offhand_tag", stack("stone", 8), namedTag()).zombie()
                .wire(cooldown("minecraft:name_tag", 100)).idle(1, HeldDig.MOB).run(10, USE, HeldDig.MOB, null)
                .wire(cooldown("minecraft:name_tag", 0)).run(10, USE, HeldDig.MOB, null).idle(2, HeldDig.MOB).sc);
        // A name tag whose use_cooldown names a group: the item's own group changes nothing, the named one gates.
        ItemStack grouped = namedTag();
        grouped.set(DataComponents.USE_COOLDOWN, new UseCooldown(1.0F, Optional.of(Identifier.parse("test:tag"))));
        out.add(base("cd_entity_tag_group", grouped, null).zombie().wire(cooldown("minecraft:name_tag", 40))
                .idle(1, HeldDig.MOB).run(9, USE, HeldDig.MOB, null).wire(cooldown("test:tag", 12))
                .run(20, USE, HeldDig.MOB, null).idle(2, HeldDig.MOB).sc);
        return out;
    }

    /**
     * Block items whose block would overlap an entity ({@code BlockItem.canPlace}:
     * {@code Level.isUnobstructed} fails, nothing is placed): the floor under the player's own feet,
     * then a cell the zombie stands in, each followed by a free cell (placed).
     */
    private static List<Scenario> placeCases() {
        List<Scenario> out = new ArrayList<>();
        out.add(base("cd_block_item_into_player", stack("stone", 32), null).idle(1, HeldDig.FLOOR)
                .run(6, USE, HeldDig.FLOOR, null).idle(2, HeldDig.FLOOR).run(6, USE, A_N, null).idle(2, A_N).sc);
        out.add(base("cd_block_item_into_mob", stack("stone", 32), null).zombie().idle(1, HeldDig.B_E)
                .run(6, USE, HeldDig.B_E, null).idle(2, HeldDig.B_E).run(6, USE, A_N, null).idle(2, A_N).sc);
        return out;
    }

    /** A goat horn with a registry instrument (vanilla: 7 s). */
    private static ItemStack horn(net.minecraft.resources.ResourceKey<net.minecraft.world.item.Instrument> key) {
        ItemStack s = stack("goat_horn", 1);
        s.set(DataComponents.INSTRUMENT, new net.minecraft.world.item.component.InstrumentComponent(
                Harness.registries.lookupOrThrow(net.minecraft.core.registries.Registries.INSTRUMENT).getOrThrow(key)));
        return s;
    }

    /**
     * A goat horn with an inline instrument of {@code seconds} (the record's canonical constructor by
     * reflection: 26.3 adds a durability damage).
     */
    private static ItemStack inlineHorn(float seconds) {
        try {
            java.lang.reflect.RecordComponent[] rc = net.minecraft.world.item.Instrument.class.getRecordComponents();
            Class<?>[] types = new Class<?>[rc.length];
            Object[] args = new Object[rc.length];
            int floats = 0;
            for (int i = 0; i < rc.length; i++) {
                types[i] = rc[i].getType();
                if (types[i] == float.class) {
                    args[i] = floats++ == 0 ? seconds : 32.0F;
                } else if (types[i] == int.class) {
                    args[i] = 0;
                } else if (types[i] == net.minecraft.core.Holder.class) {
                    args[i] = net.minecraft.core.registries.BuiltInRegistries.SOUND_EVENT
                            .wrapAsHolder(net.minecraft.sounds.SoundEvents.NOTE_BLOCK_BELL.value());
                } else {
                    args[i] = net.minecraft.network.chat.Component.literal("horn");
                }
            }
            Object inst = net.minecraft.world.item.Instrument.class.getDeclaredConstructor(types).newInstance(args);
            ItemStack s = stack("goat_horn", 1);
            s.set(DataComponents.INSTRUMENT, new net.minecraft.world.item.component.InstrumentComponent(
                    net.minecraft.core.Holder.direct((net.minecraft.world.item.Instrument) inst)));
            return s;
        } catch (ReflectiveOperationException ex) {
            throw new IllegalStateException(ex);
        }
    }

    /** Whether this version's instrument has a durability damage (26.3: a 0 s instrument has no cooldown). */
    private static boolean instrumentDamage() {
        return net.minecraft.world.item.Instrument.class.getRecordComponents().length > 4;
    }

    /**
     * Goat horns ({@code InstrumentItem.use}): the client's own cooldown of the instrument's
     * {@code use_duration} when the use starts (a registry instrument, an inline one, a horn whose
     * {@code use_cooldown} names a group: the group cools down, the item's default instrument), none
     * without an instrument (the use fails and the off hand gets its turn).
     */
    private static List<Scenario> instrumentCases() {
        List<Scenario> out = new ArrayList<>();
        out.add(base("cd_goat_horn", horn(net.minecraft.world.item.Instruments.SING_GOAT_HORN), null).idle(1, SKY)
                .run(10, USE, SKY, null).idle(3, SKY).run(10, USE, SKY, null).idle(130, SKY).run(6, USE, SKY, null)
                .idle(2, SKY).sc);
        // The item's default instrument (the registry's ponder_goat_horn), then a horn without one.
        out.add(base("cd_goat_horn_default", stack("goat_horn", 1), stack("snowball", 16)).idle(1, SKY)
                .run(8, USE, SKY, null).idle(2, SKY).sc);
        ItemStack bare = stack("goat_horn", 1);
        bare.remove(DataComponents.INSTRUMENT);
        out.add(base("cd_goat_horn_no_instrument", bare, stack("snowball", 16)).idle(1, SKY).run(8, USE, SKY, null)
                .idle(2, SKY).sc);
        out.add(base("cd_goat_horn_inline", inlineHorn(2.5F), stack("snowball", 16)).idle(1, SKY).run(5, USE, SKY, null)
                .idle(2, SKY).run(50, USE, SKY, null).idle(2, SKY).sc);
        ItemStack grouped = horn(net.minecraft.world.item.Instruments.CALL_GOAT_HORN);
        grouped.set(DataComponents.USE_COOLDOWN, new UseCooldown(0.5F, Optional.of(Identifier.parse("test:horn"))));
        out.add(base("cd_goat_horn_group", grouped, null).idle(1, SKY).run(4, USE, SKY, null).idle(2, SKY)
                .run(6, USE, SKY, null).idle(2, SKY).sc);
        if (instrumentDamage()) {
            out.add(base("cd_goat_horn_zero", inlineHorn(0.0F), null).idle(1, SKY).run(4, USE, SKY, null).idle(2, SKY)
                    .run(4, USE, SKY, null).idle(2, SKY).sc);
        }
        return out;
    }

    /**
     * Releases ({@code ItemStack.releaseUsing}): the stack's {@code use_cooldown} starts when the item's
     * {@code releaseUsing} answers true on the client: a bow with an arrow (or in creative) drawn long
     * enough, a charged crossbow drawn for the whole charge, a spyglass always; a trident without
     * riptide never (its throw is the server's).
     */
    private static List<Scenario> releaseCases() {
        List<Scenario> out = new ArrayList<>();
        // A bow released after 1, 2, 3 and 4 ticks of drawing, arrows in hotbar slot 1.
        HeldDig.Case bow = base("cd_bow_release", cooling("bow", 1, 1.0F, null), null).menuSlot(37, stack("arrow", 16))
                .idle(1, SKY);
        for (int n = 1; n <= 4; n++) {
            bow.run(n, USE, SKY, null).idle(2, SKY);
        }
        out.add(bow.run(25, USE, SKY, null).idle(2, SKY).sc);
        // No arrow: the use never starts; in creative it does and the release cools down.
        out.add(base("cd_bow_release_creative", cooling("bow", 1, 1.0F, null), null).idle(1, SKY).run(6, USE, SKY, null)
                .idle(2, SKY).mode(net.minecraft.world.level.GameType.CREATIVE).idle(1, SKY).run(6, USE, SKY, null)
                .idle(2, SKY).run(6, USE, SKY, null).idle(2, SKY).sc);
        // A spyglass: every release.
        out.add(base("cd_spyglass_release", cooling("spyglass", 1, 0.5F, "test:glass"), null).idle(1, SKY)
                .run(1, USE, SKY, null).idle(2, SKY).run(5, USE, SKY, null).idle(12, SKY).run(3, USE, SKY, null)
                .idle(2, SKY).sc);
        // A crossbow: released uncharged (no cooldown), then charged by the server mid-draw and released
        // before and after the whole charge (25 ticks).
        ItemStack charged = cooling("crossbow", 1, 1.0F, null);
        charged.set(DataComponents.CHARGED_PROJECTILES,
                net.minecraft.world.item.component.ChargedProjectiles.ofNonEmpty(List.of(stack("arrow", 1))));
        out.add(base("cd_crossbow_release", cooling("crossbow", 1, 1.0F, null), null).menuSlot(37, stack("arrow", 16))
                .idle(1, SKY).run(30, USE, SKY, null).idle(2, SKY).sc);
        // (a charged crossbow's press shoots: charged mid-draw instead)
        out.add(base("cd_crossbow_release_charged", cooling("crossbow", 1, 1.0F, null), null)
                .menuSlot(37, stack("arrow", 16)).idle(1, SKY).run(10, USE, SKY, null).menuSlot(36, charged.copy())
                .run(5, USE, SKY, null).idle(2, SKY).menuSlot(36, cooling("crossbow", 1, 1.0F, null)).idle(1, SKY)
                .run(20, USE, SKY, null).menuSlot(36, charged.copy()).run(8, USE, SKY, null).idle(2, SKY).sc);
        // A trident without riptide: the client's release answers false.
        out.add(base("cd_trident_release", cooling("trident", 1, 1.0F, null), null).idle(1, SKY).run(12, USE, SKY, null)
                .idle(2, SKY).run(12, USE, SKY, null).idle(2, SKY).sc);
        return out;
    }

    /**
     * Quick Charge I-III ({@code CrossbowItem.getChargeDuration}: 1.25 s less 0.25 s a level, 20, 15
     * and 10 ticks): a crossbow charged by the server mid-draw, released after one tick less than the
     * charge, as many and one more (the release-started {@code use_cooldown}).
     */
    private static List<Scenario> quickChargeCases() {
        List<Scenario> out = new ArrayList<>();
        for (int lvl = 1; lvl <= 3; lvl++) {
            int dur = 25 - 5 * lvl;
            ItemStack qc = cooling("crossbow", 1, 1.0F, null);
            qc.enchant(Harness.registries.lookupOrThrow(net.minecraft.core.registries.Registries.ENCHANTMENT)
                    .getOrThrow(net.minecraft.world.item.enchantment.Enchantments.QUICK_CHARGE), lvl);
            ItemStack qcCharged = qc.copy();
            qcCharged.set(DataComponents.CHARGED_PROJECTILES,
                    net.minecraft.world.item.component.ChargedProjectiles.ofNonEmpty(List.of(stack("arrow", 1))));
            HeldDig.Case q = base("cd_crossbow_quick_charge_" + lvl, qc, null).menuSlot(37, stack("arrow", 16)).idle(1, SKY);
            for (int held = dur - 1; held <= dur + 1; held++) {
                q.run(2, USE, SKY, null).menuSlot(36, qcCharged.copy()).run(held - 2, USE, SKY, null).idle(2, SKY)
                        .menuSlot(36, qc.copy()).idle(21, SKY);
            }
            out.add(q.sc);
        }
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
