package ghast.oracle.modern;

import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import io.netty.buffer.ByteBufUtil;
import net.minecraft.client.Minecraft;
import net.minecraft.core.Holder;
import net.minecraft.network.RegistryFriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.Packet;
import net.minecraft.network.protocol.game.ClientboundAddEntityPacket;
import net.minecraft.network.protocol.game.ClientboundPlayerInfoUpdatePacket;
import net.minecraft.network.protocol.game.ClientboundUpdateAttributesPacket;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.entity.ai.attributes.Attribute;
import net.minecraft.world.entity.ai.attributes.AttributeInstance;
import net.minecraft.world.entity.ai.attributes.AttributeModifier;
import net.minecraft.world.entity.ai.attributes.Attributes;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.level.GameType;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.EntityHitResult;
import net.minecraft.world.phys.HitResult;
import net.minecraft.world.phys.Vec3;

import java.util.ArrayList;
import java.util.EnumSet;
import java.util.List;
import java.util.UUID;
import java.util.function.Consumer;

/**
 * Left clicks on entities through the real modern client (golden {@code attacks.jsonl.gz}, every
 * modern version): the {@link HeldDig} world, key handling and record (per tick every packet the
 * client sent, as wire bytes), with targets spawned in front of the player — another player, a
 * zombie, a boat, a minecart, an end crystal, an armor stand — and the held items that change an
 * attack: the bare hand, swords, axes, a stick, spears (the {@code piercing_weapon},
 * {@code attack_range} and {@code minimum_attack_charge} components), with the server's
 * {@code update_attributes} for the held item's attack speed. The cases move the player with the
 * forward and sprint keys, so the sprint stop and the 0.6 motion scale of a landed knockback hit
 * ({@code Player.attack} / {@code causeExtraKnockback}) show in the movement packets.
 *
 * <p>Each tick record carries, besides the {@code held_dig} fields, {@code "atk"}: the player's
 * {@code attackStrengthTicker} and the client's {@code missTime} after the tick, and {@code "hit"}:
 * the crosshair of the tick's key handling ({@code "e<id>"} an entity, {@code "block"},
 * {@code "miss"}). Schema: oracle/README.md, "attacks.jsonl.gz (26.x)".
 *
 * <p>What is faked is {@link HeldDig}'s (the level, the server: nothing answers; the attack speed
 * attribute comes as the case's server packet).
 */
final class Attacks {
    private Attacks() {}

    static final int ATTACK = HeldDig.ATTACK;
    static final int FWD = Scenario.FORWARD, SPRINT = Scenario.SPRINT, USE = Scenario.USE, SNEAK = Scenario.SNEAK;
    static final int VICTIM = 100;
    static final UUID VICTIM_UUID = new UUID(0x76696374L, VICTIM);
    static final int FUZZ_CASES = 160, FUZZ_TICKS = 40;

    private interface Body {
        void write(RegistryFriendlyByteBuf b);
    }

    /** A clientbound packet from its body, decoded by its own stream codec. */
    private static <T extends Packet<?>> HeldDig.Wire packet(StreamCodec<? super RegistryFriendlyByteBuf, T> codec, Body body) {
        RegistryFriendlyByteBuf b = Harness.buf();
        body.write(b);
        byte[] bytes = new byte[b.readableBytes()];
        b.readBytes(bytes);
        RegistryFriendlyByteBuf in = Harness.buf();
        in.writeBytes(bytes);
        T p = codec.decode(in);
        return new HeldDig.Wire(p.type().id().getPath(), ByteBufUtil.hexDump(bytes), p);
    }

    private static HeldDig.Wire victimInfo(int gameMode) {
        EnumSet<ClientboundPlayerInfoUpdatePacket.Action> actions = EnumSet.of(ClientboundPlayerInfoUpdatePacket.Action.ADD_PLAYER,
                ClientboundPlayerInfoUpdatePacket.Action.UPDATE_GAME_MODE, ClientboundPlayerInfoUpdatePacket.Action.UPDATE_LISTED);
        return packet(ClientboundPlayerInfoUpdatePacket.STREAM_CODEC, b -> {
            b.writeEnumSet(actions, ClientboundPlayerInfoUpdatePacket.Action.class);
            b.writeVarInt(1);
            b.writeUUID(VICTIM_UUID);
            b.writeUtf("victim", 16);
            b.writeVarInt(0);
            b.writeVarInt(gameMode);
            b.writeBoolean(true);
        });
    }

    private static HeldDig.Wire spawn(int id, UUID uuid, String type, double x, double y, double z, float yaw) {
        ClientboundAddEntityPacket p = new ClientboundAddEntityPacket(id, uuid, x, y, z, 0.0F, yaw, Reg.entity(type), 0, Vec3.ZERO, yaw);
        return packet(ClientboundAddEntityPacket.STREAM_CODEC, b -> ClientboundAddEntityPacket.STREAM_CODEC.encode(b, p));
    }

    /** The server's attributes of our player: attack speed with the held item's main-hand modifier. */
    private static HeldDig.Wire attackSpeed(double modifier) {
        AttributeInstance inst = new AttributeInstance(Attributes.ATTACK_SPEED, i -> {});
        inst.setBaseValue(4.0);
        if (modifier != 0.0) {
            inst.addPermanentModifier(new AttributeModifier(Identifier.withDefaultNamespace("base_attack_speed"), modifier,
                    AttributeModifier.Operation.ADD_VALUE));
        }
        ClientboundUpdateAttributesPacket p = new ClientboundUpdateAttributesPacket(Harness.PLAYER_ENTITY_ID, List.of(inst));
        return packet(ClientboundUpdateAttributesPacket.STREAM_CODEC, b -> ClientboundUpdateAttributesPacket.STREAM_CODEC.encode(b, p));
    }

    /** The main-hand attack speed modifier of {@code item}'s default stack (0 without one). */
    private static double speedModifier(String item) {
        if (item == null) {
            return 0.0;
        }
        double[] sum = {0.0};
        ItemStack st = new ItemStack(Reg.item(item));
        st.forEachModifier(net.minecraft.world.entity.EquipmentSlot.MAINHAND, (Holder<Attribute> a, AttributeModifier m) -> {
            if (a.equals(Attributes.ATTACK_SPEED) && m.operation() == AttributeModifier.Operation.ADD_VALUE) {
                sum[0] += m.amount();
            }
        });
        return sum[0];
    }

    // --- looks ---

    /** A look: yaw, pitch. */
    private record Look(float yaw, float pitch) {}

    /** Straight ahead (+z) at a target's body. */
    static final Look AHEAD = new Look(0.0F, 18.0F);
    /** At the sky. */
    static final Look SKY = new Look(10.0F, -70.0F);
    /** Down at the floor a block ahead. */
    static final Look FLOOR = new Look(0.0F, 60.0F);
    /** Slightly left of the target (its side for wide boxes, the floor beyond for thin ones). */
    static final Look SIDE = new Look(-20.0F, 12.0F);

    // --- the case builder ---

    static final class C {
        final HeldDig.Case c;
        final List<Look> pending = new ArrayList<>();

        C(String name, String a, String b, String cBlock) {
            c = new HeldDig.Case(name, a, b, cBlock);
        }

        /** {@code item} in hotbar slot {@code slot}, and the server's attack speed when it is the held slot 0. */
        C hold(int slot, String item) {
            c.menuSlot(36 + slot, item == null ? ItemStack.EMPTY : new ItemStack(Reg.item(item)));
            if (slot == 0) {
                c.ev(attackSpeed(speedModifier(item)));
            }
            return this;
        }

        C offhand(String item) {
            c.menuSlot(45, item == null ? ItemStack.EMPTY : new ItemStack(Reg.item(item)));
            return this;
        }

        /** The hotbar key to {@code slot}, then (as a server does after the held item changed) its attack speed. */
        C select(int slot, String item) {
            c.ev(new HeldDig.Hotbar(slot));
            c.ev(attackSpeed(speedModifier(item)));
            return this;
        }

        /** A game mode change as a server sends it: the game event and abilities, and our tab list entry's mode. */
        C mode(GameType gm) {
            c.mode(gm);
            c.ev(packet(ClientboundPlayerInfoUpdatePacket.STREAM_CODEC, b -> {
                b.writeEnumSet(EnumSet.of(ClientboundPlayerInfoUpdatePacket.Action.UPDATE_GAME_MODE),
                        ClientboundPlayerInfoUpdatePacket.Action.class);
                b.writeVarInt(1);
                b.writeUUID(Harness.PLAYER_UUID);
                b.writeVarInt(gm.getId());
            }));
            return this;
        }

        C target(String type, double x, double z) {
            if (type.equals("player")) {
                c.ev(victimInfo(0)).ev(spawn(VICTIM, VICTIM_UUID, "player", x, 64.0, z, 180.0F));
            } else {
                c.ev(spawn(VICTIM, new UUID(0x656e74L, VICTIM), type, x, 64.0, z, 180.0F));
            }
            return this;
        }

        C ev(Scenario.Event e) {
            c.ev(e);
            return this;
        }

        C clicks(int n) {
            c.ev(new HeldDig.Clicks(n));
            return this;
        }

        /** {@code n} ticks with these keys and look. */
        C run(int n, int keys, Look l) {
            for (int i = 0; i < n; i++) {
                c.sc.ticks.add(new Scenario.Tick(keys, l.yaw(), l.pitch(), List.copyOf(c.next)));
                c.next.clear();
            }
            return this;
        }

        /** {@code n} ticks with these keys and a look given as yaw / pitch. */
        C run(int n, int keys, float yaw, float pitch) {
            return run(n, keys, new Look(yaw, pitch));
        }

        Scenario sc() {
            return c.sc;
        }
    }

    // --- the cases ---

    /**
     * A sprint attack every {@code every} ticks on {@code target} {@code dist} blocks ahead (its
     * front), the player walking or sprinting toward it.
     */
    private static Scenario rush(String name, String target, String item, GameType gm, int keys, int every, int ticks, double dist) {
        C k = new C(name, null, null, null);
        if (gm != GameType.SURVIVAL) {
            k.mode(gm);
        }
        k.hold(0, item).target(target, 0.5, 0.5 + dist).run(2, 0, AHEAD);
        for (int t = 0; t < ticks; t++) {
            if (t % every == every - 1) {
                k.clicks(1);
            }
            k.run(1, keys, AHEAD);
        }
        return k.sc();
    }

    static List<Scenario> cases() {
        List<Scenario> out = new ArrayList<>();
        int sprint = FWD | SPRINT;
        // The bare hand: full strength at the hit (a sprint knockback: the slow-down and sprint stop
        // where the client counts the hit as landed), the strength ticker's reset.
        out.add(rush("player_sprint_hand", "player", null, GameType.SURVIVAL, sprint, 6, 16, 3.6));
        out.add(rush("zombie_sprint_hand", "zombie", null, GameType.SURVIVAL, sprint, 6, 16, 3.6));
        out.add(rush("boat_sprint_hand", "oak_boat", null, GameType.SURVIVAL, sprint, 6, 16, 3.6));
        out.add(rush("minecart_sprint_hand", "minecart", null, GameType.SURVIVAL, sprint, 6, 16, 3.6));
        out.add(rush("crystal_sprint_hand", "end_crystal", null, GameType.SURVIVAL, sprint, 6, 16, 3.6));
        out.add(rush("armor_stand_sprint_hand", "armor_stand", null, GameType.SURVIVAL, sprint, 6, 16, 3.6));
        // Weak hits (below 0.9 strength: no sprint knockback, no slow-down) and full ones with slow items.
        out.add(rush("player_sprint_sword_weak", "player", "diamond_sword", GameType.SURVIVAL, sprint, 3, 18, 3.6));
        out.add(rush("player_sprint_sword", "player", "diamond_sword", GameType.SURVIVAL, sprint, 13, 26, 4.6));
        out.add(rush("player_sprint_axe", "player", "iron_axe", GameType.SURVIVAL, sprint, 21, 30, 5.6));
        out.add(rush("player_walk_stick", "player", "stick", GameType.SURVIVAL, FWD, 5, 16, 3.0));
        out.add(rush("player_sprint_creative", "player", "diamond_sword", GameType.CREATIVE, sprint, 7, 16, 4.0));
        // (Flying on into and through the target: `player_spectator_through` in lateCases.)
        out.add(rush("player_spectator", "player", null, GameType.SPECTATOR, sprint, 5, 8, 3.0));
        out.add(new C("spectator_miss", null, null, null).mode(GameType.SPECTATOR).run(2, 0, SKY).clicks(1).run(1, 0, SKY)
                .run(2, ATTACK, SKY).sc());
        // Held attack key on an entity (no dig, no repeat), then onto a block and the sky.
        out.add(new C("held_on_entity", "dirt", "stone", null).target("zombie", 0.5, 2.0).run(1, 0, AHEAD)
                .run(6, ATTACK, AHEAD).run(5, ATTACK, 25.0F, 15.0F).run(4, ATTACK, SKY).run(2, 0, SKY).run(4, ATTACK, AHEAD).sc());
        // Misses: the miss delay (10 ticks outside creative), the strength ticker's reset, clicks held back.
        out.add(new C("miss_sky", null, null, null).hold(0, "diamond_sword").run(15, 0, SKY).clicks(1).run(1, 0, SKY).clicks(1)
                .run(1, 0, SKY).run(3, ATTACK, SKY).run(9, ATTACK, SKY).run(1, 0, SKY).clicks(3).run(1, 0, SKY).run(20, 0, SKY).sc());
        out.add(new C("miss_sky_creative", null, null, null).mode(GameType.CREATIVE).hold(0, "diamond_sword").run(15, 0, SKY)
                .clicks(2).run(1, 0, SKY).clicks(1).run(1, 0, SKY).run(4, ATTACK, SKY).sc());
        // Held item changes: another item resets the strength ticker, the same item (another count) does not.
        out.add(new C("slot_change_resets", null, null, null).hold(0, "diamond_sword").hold(1, "diamond_sword").hold(2, "iron_axe")
                .target("zombie", 0.5, 2.5).run(12, 0, AHEAD).select(1, "diamond_sword").run(4, 0, AHEAD).clicks(1).run(3, 0, AHEAD)
                .select(2, "iron_axe").run(5, 0, AHEAD).clicks(1).run(2, 0, AHEAD).select(0, "diamond_sword").run(14, 0, AHEAD)
                .clicks(1).run(3, 0, AHEAD).sc());
        C counts = new C("count_change_keeps", null, null, null).hold(0, "stick").target("zombie", 0.5, 2.5).run(6, 0, AHEAD);
        counts.c.menuSlot(36, new ItemStack(Reg.item("stick"), 5));
        out.add(counts.run(3, 0, AHEAD).clicks(1).run(2, 0, AHEAD).sc());
        // Attacks while using an item: the clicks are dropped (and the held key does nothing).
        C eat = new C("attack_while_eating", null, null, null).hold(0, "cooked_beef").target("zombie", 0.5, 2.5).run(1, 0, AHEAD);
        eat.c.wire(new net.minecraft.network.protocol.game.ClientboundSetHealthPacket(20.0F, 10, 0.0F));
        out.add(eat.run(4, USE, AHEAD).clicks(1).run(2, USE, AHEAD).run(3, USE | ATTACK, AHEAD).run(2, 0, AHEAD).clicks(1)
                .run(2, 0, AHEAD).sc());
        // Entity and block on one ray: the entity in front of a block, a block in front of the entity.
        out.add(new C("entity_before_block", "stone", "stone", null).target("zombie", 1.3, 2.0).run(1, 0, AHEAD).clicks(1)
                .run(1, 0, 22.0F, 15.0F).run(10, 0, 22.0F, 15.0F).clicks(1).run(1, 0, 33.0F, 12.0F).run(2, ATTACK, 33.0F, 12.0F).sc());
        out.add(new C("block_before_entity", "stone", null, null).target("zombie", 1.5, 3.2).run(1, 0, AHEAD).clicks(1)
                .run(1, 0, 25.0F, 12.0F).run(12, 0, 25.0F, 12.0F).clicks(1).run(1, 0, 18.0F, 8.0F).run(3, ATTACK, 18.0F, 8.0F).sc());
        // Spears: the attack charge (no attack, no swing before it is full), the stab, the held key
        // (no dig, no repeat), the crosshair with the attack range (2 to 4.5 blocks, hitbox margin,
        // the mob factor, creative reach, the player's motion along the look).
        for (String spear : new String[] {"wooden_spear", "iron_spear", "netherite_spear"}) {
            out.add(new C("spear_charge_" + spear, "dirt", null, null).hold(0, spear).target("zombie", 0.5, 4.0).run(1, 0, AHEAD)
                    .clicks(1).run(1, 0, AHEAD).run(5, 0, AHEAD).clicks(2).run(1, 0, AHEAD).run(17, 0, AHEAD).clicks(2).run(1, 0, AHEAD)
                    .run(25, 0, AHEAD).clicks(1).run(1, 0, SKY).run(25, 0, SKY).run(3, ATTACK, 30.0F, 20.0F).run(25, ATTACK, 30.0F, 20.0F)
                    .sc());
        }
        out.add(new C("spear_player_range", null, null, null).hold(0, "iron_spear").target("player", 0.5, 4.8).run(25, 0, AHEAD)
                .clicks(1).run(1, 0, AHEAD).run(25, 0, 0.0F, 8.0F).clicks(1).run(1, FWD, 0.0F, 8.0F).run(30, sprint, 0.0F, 8.0F).sc());
        out.add(new C("spear_too_close", null, null, null).hold(0, "stone_spear").target("zombie", 0.5, 1.6).run(25, 0, 0.0F, 30.0F)
                .clicks(1).run(1, 0, 0.0F, 30.0F).run(20, 0, 0.0F, 30.0F).clicks(1).run(1, 0, 0.0F, 50.0F).sc());
        out.add(new C("spear_creative", null, null, null).mode(GameType.CREATIVE).hold(0, "iron_spear").target("player", 0.5, 6.0)
                .run(25, 0, 0.0F, 5.0F).clicks(1).run(1, 0, 0.0F, 5.0F).run(20, 0, 0.0F, 5.0F).clicks(1).run(1, 0, SKY).sc());
        out.add(new C("spear_sprint_hits", null, null, null).hold(0, "golden_spear").target("player", 0.5, 7.0).run(25, 0, AHEAD)
                .run(4, sprint, 0.0F, 6.0F).clicks(1).run(1, sprint, 0.0F, 6.0F).run(19, sprint, 0.0F, 6.0F).clicks(1)
                .run(1, sprint, 0.0F, 6.0F).sc());
        out.add(new C("spear_use_held", null, null, null).hold(0, "iron_spear").target("zombie", 0.5, 4.0).run(25, 0, AHEAD)
                .run(12, USE, AHEAD).clicks(1).run(1, USE, AHEAD).run(2, 0, AHEAD).sc());
        out.add(new C("spear_to_sword", "dirt", null, null).hold(0, "iron_spear").hold(1, "iron_sword").target("zombie", 0.5, 2.5)
                .run(25, 0, AHEAD).run(3, ATTACK, 20.0F, 30.0F).select(1, "iron_sword").run(6, ATTACK, 20.0F, 30.0F)
                .select(0, "iron_spear").run(4, ATTACK, 20.0F, 30.0F).sc());
        return out;
    }

    private static final String[] TARGETS = {"player", "player", "zombie", "pig", "oak_boat", "minecart", "end_crystal", "armor_stand"};
    private static final String[] ITEMS = {null, null, "diamond_sword", "wooden_sword", "iron_axe", "stick", "dirt", "iron_spear",
        "wooden_spear", "trident", "mace"};

    /** Random cases: the target at a random distance, items in three slots, keys, clicks, looks wandering. */
    static Scenario fuzz(long seed, int k, int ticks) {
        Rng rng = new Rng(seed * 0x9E3779B97F4A7C15L + k + 77);
        C c = new C("fuzz_" + k, rng.chance(0.5) ? "dirt" : null, rng.chance(0.5) ? "stone" : null, null);
        if (rng.chance(0.12)) {
            c.mode(GameType.CREATIVE);
        }
        String[] slots = new String[3];
        for (int s = 0; s < 3; s++) {
            slots[s] = rng.pick(ITEMS);
            c.hold(s, slots[s]);
        }
        double dist = 1.6 + rng.nextDouble() * 4.5;
        c.target(rng.pick(TARGETS), 0.5 + (rng.nextDouble() - 0.5) * 1.2, 0.5 + dist);
        int keys = rng.chance(0.5) ? 0 : rng.chance(0.6) ? FWD | SPRINT : FWD;
        boolean held = false;
        float yaw = (float) ((rng.nextDouble() - 0.5) * 20), pitch = (float) (5 + rng.nextDouble() * 20);
        int selected = 0;
        for (int t = 0; t < ticks; t++) {
            if (rng.chance(0.15)) {
                if (rng.chance(0.1)) {
                    yaw = SKY.yaw();
                    pitch = SKY.pitch();
                } else {
                    yaw = (float) ((rng.nextDouble() - 0.5) * 50);
                    pitch = (float) (rng.nextDouble() * 40 - 5);
                }
            }
            if (rng.chance(0.1)) {
                keys = rng.chance(0.4) ? 0 : rng.chance(0.6) ? FWD | SPRINT : FWD;
            }
            if (rng.chance(0.06)) {
                held = !held;
            }
            if (rng.chance(0.2)) {
                c.clicks(1 + (rng.chance(0.2) ? 1 : 0));
            }
            if (rng.chance(0.04)) {
                selected = rng.nextInt(3);
                c.select(selected, slots[selected]);
            }
            c.run(1, keys | (held ? ATTACK : 0) | (rng.chance(0.03) ? SNEAK : 0), yaw, pitch);
        }
        return c.sc();
    }

    // --- output ---

    /** The extra tick record fields: the attack strength ticker, the miss delay, the crosshair. */
    static String state(Harness.Run run) {
        Minecraft mc = Harness.client;
        int ticker = Reflect.getInt(LivingEntity.class, run.player, "attackStrengthTicker");
        int miss = Reflect.getInt(Minecraft.class, mc, "missTime");
        HitResult h = mc.hitResult;
        String hit;
        if (h instanceof EntityHitResult e) {
            hit = "e" + e.getEntity().getId();
        } else if (h instanceof BlockHitResult b && b.getType() == HitResult.Type.BLOCK) {
            hit = "block";
        } else {
            hit = "miss";
        }
        return "\"atk\":[" + ticker + "," + miss + "],\"hit\":\"" + hit + "\"";
    }

    /** Cases added after the fuzz (so the earlier records stay as they were). */
    static List<Scenario> lateCases() {
        List<Scenario> out = new ArrayList<>();
        // A spectator sprint-flying on into and through the target player.
        out.add(rush("player_spectator_through", "player", null, GameType.SPECTATOR, FWD | SPRINT, 5, 24, 3.0));
        return out;
    }

    static void lines(Consumer<String> sink) {
        HeldDig.prepare();
        HeldDig.extraRecord = Attacks::state;
        // A new LocalPlayer's head yaw is a random angle (LivingEntity's constructor, Math.random)
        // until its first aiStep, and the teleport keeps it; an attack-range crosshair reads it in
        // the first tick. The cases start with it at the spawn yaw.
        HeldDig.onStart = run -> run.player.setYHeadRot(run.player.getYRot());
        try {
            List<Scenario> all = new ArrayList<>(cases());
            for (int k = 0; k < FUZZ_CASES; k++) {
                all.add(fuzz(1, k, FUZZ_TICKS));
            }
            all.addAll(lateCases());
            for (Scenario sc : all) {
                HeldDig.run(sc, sink);
            }
        } finally {
            HeldDig.extraRecord = null;
            HeldDig.onStart = null;
        }
    }
}
