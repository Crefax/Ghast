package ghast.oracle.modern;

import com.mojang.authlib.GameProfile;
import com.mojang.datafixers.util.Pair;
import ghast.oracle.Io;
import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import io.netty.buffer.ByteBufUtil;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.MultiPlayerGameMode;
import net.minecraft.client.player.RemotePlayer;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Holder;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.RegistryFriendlyByteBuf;
import net.minecraft.network.chat.Component;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.Packet;
import net.minecraft.network.protocol.game.ClientGamePacketListener;
import net.minecraft.network.protocol.game.ClientboundAddEntityPacket;
import net.minecraft.network.protocol.game.ClientboundContainerSetSlotPacket;
import net.minecraft.network.protocol.game.ClientboundPlayerInfoUpdatePacket;
import net.minecraft.network.protocol.game.ClientboundSetEntityDataPacket;
import net.minecraft.network.protocol.game.ClientboundSetEntityLinkPacket;
import net.minecraft.network.protocol.game.ClientboundSetEquipmentPacket;
import net.minecraft.network.protocol.game.ClientboundSetPassengersPacket;
import net.minecraft.network.protocol.game.ClientboundUpdateMobEffectPacket;
import net.minecraft.network.syncher.EntityDataAccessor;
import net.minecraft.network.syncher.SynchedEntityData;
import net.minecraft.resources.Identifier;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.InteractionResult;
import net.minecraft.world.effect.MobEffect;
import net.minecraft.world.effect.MobEffectInstance;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.EntityReference;
import net.minecraft.world.entity.EntitySpawnReason;
import net.minecraft.world.entity.EntityType;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.entity.Leashable;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.entity.Mob;
import net.minecraft.world.entity.player.Player;
import net.minecraft.world.item.DyeColor;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.EntityHitResult;
import net.minecraft.world.phys.HitResult;
import net.minecraft.world.phys.Vec3;

import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.EnumSet;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.TreeMap;
import java.util.UUID;
import java.util.function.Consumer;

/**
 * Right clicks on entities through the real modern client: what {@code MultiPlayerGameMode.interact}
 * ({@code Player.interactOn}: {@code Entity.interact}, then the held stack's
 * {@code interactLivingEntity}) answers per hand on the client, and the packets
 * {@code Minecraft.startUseItem} sends for it (the interact packet per hand, the swing, the item use
 * that follows a click the entity did not consume). Two golden files (schema: oracle/README.md,
 * "entity_click_table.jsonl.gz / entity_clicks.jsonl.gz (26.x)"):
 *
 * <ul>
 *   <li>{@code entity_click_table.jsonl.gz}: per entity type the client's answer for every item
 *       (default components, count 1, plus a name tag with a custom name) in every combination of the
 *       state dimensions that change it (the "dims": synched entity data, equipment, passengers,
 *       leash, effects, the player's sneak key, the hand). The answer is the
 *       {@code InteractionResult} (pass / fail / success with its swing source) and what the click
 *       did to the clicking hand's stack on the client. Computed on client entities created with
 *       {@code EntityType.create}, the state set directly (the synched data through its accessor, as
 *       the entity data packet does).</li>
 *   <li>{@code entity_clicks.jsonl.gz}: end-to-end cases through real packets: the entity spawned
 *       with {@code add_entity}, its state sent as {@code set_entity_data} / {@code set_equipment} /
 *       {@code set_passengers} / {@code set_entity_link} / {@code update_mob_effect}, the hands as
 *       {@code container_set_slot}; one client tick, then the real crosshair pick and
 *       {@code startUseItem}; the serverbound packets of the click (wire bytes) and both hands'
 *       stacks after it.</li>
 * </ul>
 *
 * <p>Faked: the level (a stone floor), the server (nothing answers), the renderers. Client state that
 * no packet carries keeps its fresh value: a boat's time out of control (0), a furnace minecart's
 * fuel (0), brain memories (none: a piglin admires nothing yet), the player's permission level (0:
 * no command block minecart screen), a mooshroom's stew effects (none), the weather (clear).
 *
 * <p>Commands: {@code entity-clicks} (both golden files), {@code entity-clicks-probe} (synched data
 * entries outside the dims that change an answer from the base state; a check of the dim list).
 */
final class EntityClicks {
    private EntityClicks() {}

    static final int ENTITY_ID = 500;
    static final int DUMMY_ID = 600;
    static final int KNOT_ID = 650;
    static final UUID OTHER_UUID = new UUID(0x6f74686572L, 0x706c61796572L);
    static final int HOLDER_ID = 660;
    static final UUID HOLDER_UUID = new UUID(0x686f6c646572L, 0x706c61796572L);

    static boolean command(String cmd, Io.Args a, Path golden) throws Exception {
        switch (cmd) {
            case "entity-clicks" -> {
                Io.bestCompression = true;
                writeGolden(golden, a);
            }
            case "entity-clicks-probe" -> probe();
            default -> {
                return false;
            }
        }
        return true;
    }

    static void writeGolden(Path dir, Io.Args a) throws Exception {
        init();
        Table t = new Table();
        Io.write(a.path("--table", dir.resolve("entity_click_table.jsonl.gz")), t::lines);
        int perType = (int) a.lng("--per-type", 16);
        Io.write(a.path("--out", dir.resolve("entity_clicks.jsonl.gz")), sink -> Golden.lines(t, perType, sink));
    }

    // ---------------------------------------------------------------------------------------------
    // setup

    private static Harness.Run run;
    private static List<Item> items;
    private static Method pick, startUseItem;
    static Item nameTag, dandelion;

    static void init() throws Exception {
        Harness.init();
        Reflect.set(Minecraft.class, Harness.client, "entityRenderDispatcher", Stubs.NoEntityRenderers.create());
        // The first-person item renderer startUseItem tells about a used item (26.1 / 26.2).
        Compat.beforeHeldDig(Harness.client);
        pick = Minecraft.class.getDeclaredMethod("pick", float.class);
        pick.setAccessible(true);
        startUseItem = Minecraft.class.getDeclaredMethod("startUseItem");
        startUseItem.setAccessible(true);
        items = new ArrayList<>();
        for (Item it : BuiltInRegistries.ITEM) {
            if (it != Reg.item("air")) {
                items.add(it);
            }
        }
        nameTag = Reg.item("name_tag");
        dandelion = BuiltInRegistries.ITEM.getOptional(Identifier.withDefaultNamespace("golden_dandelion")).orElse(null);
        run = new Harness.Run(floor(new Scenario("entity_click_table")));
    }

    static Scenario floor(Scenario sc) {
        sc.spawn(0.5, 64, 0.5, 0, 0);
        sc.fill(-8, 63, -8, 8, 63, 12, States.id("minecraft:stone"), 0);
        return sc;
    }

    /** The stack a table / case item index stands for: items by registry order, then a named name tag. */
    static ItemStack stack(int item, int count) {
        if (item < 0) {
            return ItemStack.EMPTY;
        }
        if (item == items.size()) {
            ItemStack s = new ItemStack(nameTag, count);
            s.set(DataComponents.CUSTOM_NAME, Component.literal("Named"));
            return s;
        }
        return new ItemStack(items.get(item), count);
    }

    static int itemId(int item) {
        return item == items.size() ? BuiltInRegistries.ITEM.getId(nameTag) : BuiltInRegistries.ITEM.getId(items.get(item));
    }

    static String itemName(ItemStack s) {
        return BuiltInRegistries.ITEM.getKey(s.getItem()).getPath();
    }

    // ---------------------------------------------------------------------------------------------
    // state dimensions

    /** What a dim reads and sets; {@code apply} runs on a fresh entity with the player's hands set. */
    abstract static class Dim {
        final String name;
        final int n;

        Dim(String name, int n) {
            this.name = name;
            this.n = n;
        }

        abstract void apply(Ctx c, int v);

        /** The Rust side's reading of the dim (kind + parameters). */
        abstract void spec(Json j);

        /** Packets that carry the state of value {@code v} besides the entity data and equipment. */
        void packets(Ctx c, int v, List<String[]> out) {}
    }

    /** One click's setting: the entity, the clicking hand and its stack. */
    static final class Ctx {
        Entity e;
        InteractionHand hand = InteractionHand.MAIN_HAND;
        ItemStack held = ItemStack.EMPTY;
        /** Set by dims that need the level: entities created next to the clicked one. */
        final List<Entity> extra = new ArrayList<>();
        boolean sneak;
        boolean otherDandelion;
    }

    static EntityDataAccessor<?> accessor(Class<?> owner, String field) {
        try {
            Field f = owner.getDeclaredField(field);
            f.setAccessible(true);
            return (EntityDataAccessor<?>) f.get(null);
        } catch (ReflectiveOperationException ex) {
            return null;
        }
    }

    /** The accessor named {@code field} declared by {@code e}'s class or a superclass (nearest first). */
    static EntityDataAccessor<?> accessorOf(Entity e, String field) {
        for (Class<?> c = e.getClass(); c != null && c != Object.class; c = c.getSuperclass()) {
            EntityDataAccessor<?> a = accessor(c, field);
            if (a != null) {
                return a;
            }
        }
        return null;
    }

    static boolean declares(Entity e, String className, String field) {
        for (Class<?> c = e.getClass(); c != null && c != Object.class; c = c.getSuperclass()) {
            if (c.getSimpleName().equals(className)) {
                return accessor(c, field) != null;
            }
        }
        return false;
    }

    static EntityDataAccessor<?> accessorIn(Entity e, String className, String field) {
        for (Class<?> c = e.getClass(); c != null && c != Object.class; c = c.getSuperclass()) {
            if (c.getSimpleName().equals(className)) {
                return accessor(c, field);
            }
        }
        return null;
    }

    @SuppressWarnings({"unchecked", "rawtypes"})
    static void set(Entity e, EntityDataAccessor a, Object v) {
        e.getEntityData().set(a, v);
    }

    /** A boolean entry, or a bit of a byte entry (mask 0: the boolean). */
    static final class Flag extends Dim {
        final EntityDataAccessor<?> a;
        final int mask;

        /** The fresh entity's reading. */
        int def;

        Flag(String name, EntityDataAccessor<?> a, int mask) {
            super(name, 2);
            this.a = a;
            this.mask = mask;
        }

        Flag of(Entity e) {
            Object v = e.getEntityData().get(a);
            def = mask == 0 ? ((Boolean) v ? 1 : 0) : (((Byte) v) & mask) != 0 ? 1 : 0;
            return this;
        }

        @Override
        void apply(Ctx c, int v) {
            if (mask == 0) {
                set(c.e, a, v != 0);
            } else {
                byte b = (Byte) c.e.getEntityData().get(a);
                set(c.e, a, (byte) (v != 0 ? b | mask : b & ~mask));
            }
        }

        @Override
        void spec(Json j) {
            j.field("kind", "flag").field("idx", a.id()).field("mask", mask).field("def", def);
        }
    }

    /** An int or enum entry, by value / ordinal {@code 0 .. n-1}. */
    static final class IntDim extends Dim {
        final EntityDataAccessor<?> a;
        final Object[] values;

        int def;

        IntDim(String name, EntityDataAccessor<?> a, Object[] values, Entity e) {
            super(name, values.length);
            this.a = a;
            this.values = values;
            def = Arrays.asList(values).indexOf(e.getEntityData().get(a));
        }

        @Override
        void apply(Ctx c, int v) {
            set(c.e, a, values[v]);
        }

        @Override
        void spec(Json j) {
            j.field("kind", "int").field("idx", a.id()).field("def", def);
        }
    }

    /** An optional / stack entry: empty or {@code some}. */
    static final class Present extends Dim {
        final EntityDataAccessor<?> a;
        final Object some;

        Present(String name, EntityDataAccessor<?> a, Object some) {
            super(name, 2);
            this.a = a;
            this.some = some;
        }

        @Override
        void apply(Ctx c, int v) {
            if (v != 0) {
                set(c.e, a, some);
            }
        }

        @Override
        void spec(Json j) {
            j.field("kind", "present").field("idx", a.id());
        }
    }

    /** An int entry that counts as set from 0 on: 0 = the fresh value (-1), 1 = 40 (a sulfur cube's fuse). */
    static final class NonNegative extends Dim {
        final EntityDataAccessor<?> a;

        NonNegative(String name, EntityDataAccessor<?> a) {
            super(name, 2);
            this.a = a;
        }

        @Override
        void apply(Ctx c, int v) {
            if (v != 0) {
                set(c.e, a, 40);
            }
        }

        @Override
        void spec(Json j) {
            j.field("kind", "non_negative").field("idx", a.id());
        }
    }

    /** {@code TamableAnimal.DATA_OWNERUUID_ID}: 1 = the clicking player owns it, 2 = another player. */
    static final class Owner extends Dim {
        final EntityDataAccessor<?> a;

        Owner(EntityDataAccessor<?> a) {
            super("owner", 3);
            this.a = a;
        }

        @Override
        void apply(Ctx c, int v) {
            if (v == 1) {
                set(c.e, a, Optional.of(EntityReference.of(Harness.PLAYER_UUID)));
            } else if (v == 2) {
                set(c.e, a, Optional.of(EntityReference.of(OTHER_UUID)));
            }
        }

        @Override
        void spec(Json j) {
            j.field("kind", "owner").field("idx", a.id());
        }
    }

    /**
     * A colour entry against the clicking stack's {@code DYE} component: 1 = the same colour, 0 =
     * another one (a stack without a dye colour leaves the colour white / the default).
     */
    static final class SameColor extends Dim {
        final EntityDataAccessor<?> a;
        final boolean wool;

        /** The fresh entity's colour. */
        final int def;

        SameColor(EntityDataAccessor<?> a, boolean wool, Entity e) {
            super("same_color", 2);
            this.a = a;
            this.wool = wool;
            Object v = e.getEntityData().get(a);
            def = wool ? ((Byte) v) & 15 : (Integer) v;
        }

        @Override
        void apply(Ctx c, int v) {
            DyeColor d = c.held.get(DataComponents.DYE);
            if (d == null) {
                return;
            }
            int color = v != 0 ? d.getId() : (d.getId() + 1) % 16;
            if (wool) {
                byte b = (Byte) c.e.getEntityData().get(a);
                set(c.e, a, (byte) ((b & 0xF0) | color));
            } else {
                set(c.e, a, color);
            }
        }

        @Override
        void spec(Json j) {
            j.field("kind", wool ? "same_color_byte" : "same_color_int").field("idx", a.id()).field("def", def);
        }
    }

    /** {@code LivingEntity.DATA_HEALTH_ID}: 0 full, 1 hurt (half), 2 dead (0). */
    static final class Health extends Dim {
        final EntityDataAccessor<?> a;

        Health(EntityDataAccessor<?> a) {
            super("health", 3);
            this.a = a;
        }

        @Override
        void apply(Ctx c, int v) {
            LivingEntity l = (LivingEntity) c.e;
            if (v == 1) {
                set(c.e, a, l.getMaxHealth() / 2.0F);
            } else if (v == 2) {
                set(c.e, a, 0.0F);
            }
        }

        @Override
        void spec(Json j) {
            j.field("kind", "health").field("idx", a.id());
        }
    }

    /** An equipment slot, empty or holding {@code item}. */
    static final class Equip extends Dim {
        final EquipmentSlot slot;
        final Item item;

        Equip(EquipmentSlot slot, Item item) {
            super("equip_" + slot.getName(), 2);
            this.slot = slot;
            this.item = item;
        }

        @Override
        void apply(Ctx c, int v) {
            if (v != 0) {
                ((LivingEntity) c.e).setItemSlot(slot, new ItemStack(item));
            }
        }

        @Override
        void spec(Json j) {
            j.field("kind", "equip").field("slot", slot.ordinal()).field("item", itemName(new ItemStack(item)));
        }
    }

    /** Riders (other entities, not the player): 0, 1, 2. */
    static final class Passengers extends Dim {
        Passengers() {
            super("passengers", 3);
        }

        @Override
        void apply(Ctx c, int v) {
            for (int i = 0; i < v; i++) {
                Entity d = dummy(DUMMY_ID + i, c.e.position().add(0, 0, 4 + i));
                c.extra.add(d);
                d.startRiding(c.e, true, false);
            }
        }

        @Override
        void packets(Ctx c, int v, List<String[]> out) {
            if (v == 0) {
                return;
            }
            for (int i = 0; i < v; i++) {
                Vec3 p = c.e.position().add(0, 0, 4 + i);
                out.add(Golden.spawn(DUMMY_ID + i, dummyType(), new UUID(0x64756d6d79L, DUMMY_ID + i), p, 0));
            }
            out.add(Golden.packet("set_passengers", ClientboundSetPassengersPacket.STREAM_CODEC, b -> {
                b.writeVarInt(ENTITY_ID);
                b.writeVarIntArray(v == 1 ? new int[] {DUMMY_ID} : new int[] {DUMMY_ID, DUMMY_ID + 1});
            }));
        }

        @Override
        void spec(Json j) {
            j.field("kind", "passengers");
        }
    }

    static EntityType<?> dummyType() {
        return Reg.entity("marker");
    }

    static Entity dummy(int id, Vec3 p) {
        Entity d = dummyType().create(run.level, EntitySpawnReason.LOAD);
        d.setId(id);
        d.setPos(p.x, p.y, p.z);
        run.level.addEntity(d);
        return d;
    }

    /** The leash holder: 0 none, 1 the player, 2 a leash knot, 3 another player. */
    static final class Leash extends Dim {
        Leash() {
            super("leash", 4);
        }

        @Override
        void apply(Ctx c, int v) {
            if (v == 1) {
                ((Leashable) c.e).setLeashedTo(run.player, false);
            } else if (v == 2) {
                Entity k = knot();
                c.extra.add(k);
                ((Leashable) c.e).setLeashedTo(k, false);
            } else if (v == 3) {
                Entity o = new RemotePlayer(run.level, new GameProfile(HOLDER_UUID, "holder"));
                o.setId(HOLDER_ID);
                o.setPos(-3.5, 64, 5.5);
                run.level.addEntity(o);
                c.extra.add(o);
                ((Leashable) c.e).setLeashedTo(o, false);
            }
        }

        @Override
        void packets(Ctx c, int v, List<String[]> out) {
            if (v == 0) {
                return;
            }
            if (v == 2) {
                out.add(Golden.spawn(KNOT_ID, Reg.entity("leash_knot"), new UUID(0x64756d6d79L, KNOT_ID), new Vec3(4.5, 64, 6.5), 0));
            } else if (v == 3) {
                out.add(Golden.playerInfo(HOLDER_UUID, "holder"));
                out.add(Golden.spawn(HOLDER_ID, Reg.entity("player"), HOLDER_UUID, new Vec3(-3.5, 64, 5.5), 0));
            }
            int holder = v == 1 ? Harness.PLAYER_ENTITY_ID : v == 2 ? KNOT_ID : HOLDER_ID;
            out.add(Golden.packet("set_entity_link", ClientboundSetEntityLinkPacket.STREAM_CODEC, b -> {
                b.writeInt(ENTITY_ID);
                b.writeInt(holder);
            }));
        }

        @Override
        void spec(Json j) {
            j.field("kind", "leash");
        }
    }

    static Entity knot() {
        Entity k = Reg.entity("leash_knot").create(run.level, EntitySpawnReason.LOAD);
        k.setId(KNOT_ID);
        k.setPos(4.5, 64, 6.5);
        run.level.addEntity(k);
        return k;
    }

    /** An active effect (weakness on a zombie villager). */
    static final class Effect extends Dim {
        final Holder<MobEffect> effect;

        Effect(Holder<MobEffect> effect) {
            super("effect_" + effect.unwrapKey().get().identifier().getPath(), 2);
            this.effect = effect;
        }

        @Override
        void apply(Ctx c, int v) {
            if (v != 0) {
                ((LivingEntity) c.e).forceAddEffect(new MobEffectInstance(effect, 600), null);
            }
        }

        @Override
        void packets(Ctx c, int v, List<String[]> out) {
            if (v != 0) {
                ClientboundUpdateMobEffectPacket p = new ClientboundUpdateMobEffectPacket(ENTITY_ID, new MobEffectInstance(effect, 600), false);
                out.add(Golden.packet("update_mob_effect", ClientboundUpdateMobEffectPacket.STREAM_CODEC, b -> ClientboundUpdateMobEffectPacket.STREAM_CODEC.encode(b, p)));
            }
        }

        @Override
        void spec(Json j) {
            j.field("kind", "effect").field("id", BuiltInRegistries.MOB_EFFECT.getId(effect.value()));
        }
    }

    /** The player's sneak key (isSecondaryUseActive). */
    static final class Sneak extends Dim {
        Sneak() {
            super("sneak", 2);
        }

        @Override
        void apply(Ctx c, int v) {
            c.sneak = v != 0;
        }

        @Override
        void spec(Json j) {
            j.field("kind", "sneak");
        }
    }

    /** The clicking hand: 0 main, 1 off. */
    static final class Hand extends Dim {
        Hand() {
            super("hand", 2);
        }

        @Override
        void apply(Ctx c, int v) {
            c.hand = v == 0 ? InteractionHand.MAIN_HAND : InteractionHand.OFF_HAND;
        }

        @Override
        void spec(Json j) {
            j.field("kind", "hand");
        }
    }

    /** The other hand holds a golden dandelion ({@code Player.isHolding}). */
    static final class Dandelion extends Dim {
        Dandelion() {
            super("dandelion", 2);
        }

        @Override
        void apply(Ctx c, int v) {
            c.otherDandelion = v != 0;
        }

        @Override
        void spec(Json j) {
            j.field("kind", "other_hand").field("item", "golden_dandelion");
        }
    }

    /** Set by dims of the player; applied first (the hand decides where the stack goes). */
    static boolean playerDim(Dim d) {
        return d instanceof Sneak || d instanceof Hand || d instanceof Dandelion;
    }

    /** Every dim that applies to the type (instance {@code e}, a fresh client copy). */
    static List<Dim> dims(Entity e) {
        List<Dim> out = new ArrayList<>();
        out.add(new Hand());
        out.add(new Sneak());
        if (dandelion != null) {
            out.add(new Dandelion());
        }
        EntityDataAccessor<?> a;
        if ((a = accessorOf(e, "DATA_BABY_ID")) != null) {
            out.add(new Flag("baby", a, 0).of(e));
        }
        if ((a = accessorOf(e, "AGE_LOCKED")) != null) {
            out.add(new Flag("age_locked", a, 0).of(e));
        }
        if ((a = accessorIn(e, "TamableAnimal", "DATA_FLAGS_ID")) != null) {
            out.add(new Flag("tame", a, 4).of(e));
            out.add(new Flag("sitting", a, 1).of(e));
        }
        if ((a = accessorIn(e, "TamableAnimal", "DATA_OWNERUUID_ID")) != null) {
            out.add(new Owner(a));
        }
        if ((a = accessorIn(e, "AbstractHorse", "DATA_ID_FLAGS")) != null) {
            out.add(new Flag("tame", a, 2).of(e));
        }
        if ((a = accessorOf(e, "DATA_ID_CHEST")) != null) {
            out.add(new Flag("chest", a, 0).of(e));
        }
        if ((a = accessorIn(e, "Sheep", "DATA_WOOL_ID")) != null) {
            out.add(new Flag("sheared", a, 0x10).of(e));
            out.add(new SameColor(a, true, e));
        }
        if ((a = accessorOf(e, "DATA_COLLAR_COLOR")) != null) {
            out.add(new SameColor(a, false, e));
        }
        if (e instanceof LivingEntity && (a = accessorIn(e, "LivingEntity", "DATA_HEALTH_ID")) != null) {
            out.add(new Health(a));
        }
        if (e instanceof LivingEntity && (a = accessorIn(e, "LivingEntity", "SLEEPING_POS_ID")) != null) {
            out.add(new Present("sleeping", a, Optional.of(new BlockPos(0, 64, 3))));
        }
        if ((a = accessorIn(e, "ItemFrame", "DATA_ITEM")) != null) {
            out.add(new Present("frame_item", a, new ItemStack(Reg.item("stone"))));
        }
        if ((a = accessorIn(e, "ArmorStand", "DATA_CLIENT_FLAGS")) != null) {
            out.add(new Flag("marker", a, 0x10).of(e));
        }
        if ((a = accessorIn(e, "Interaction", "DATA_RESPONSE_ID")) != null) {
            out.add(new Flag("response", a, 0).of(e));
        }
        for (String[] f : new String[][] {
            {"Allay", "DATA_DANCING", "dancing"}, {"Allay", "DATA_CAN_DUPLICATE", "can_duplicate"},
            {"Ocelot", "DATA_TRUSTING", "trusting"}, {"Bogged", "DATA_SHEARED", "sheared"},
            {"Piglin", "DATA_IS_DANCING", "dancing"}, {"Piglin", "DATA_IS_CHARGING_CROSSBOW", "charging"},
        }) {
            if ((a = accessorIn(e, f[0], f[1])) != null) {
                out.add(new Flag(f[2], a, 0).of(e));
            }
        }
        if ((a = accessorIn(e, "Panda", "DATA_ID_FLAGS")) != null) {
            out.add(new Flag("on_back", a, 16).of(e));
            out.add(new Flag("sitting", a, 8).of(e));
        }
        if ((a = accessorIn(e, "SulfurCube", "MAX_FUSE")) != null) {
            out.add(new NonNegative("primed", a));
        }
        if ((a = accessorIn(e, "SnowGolem", "DATA_PUMPKIN_ID")) != null) {
            out.add(new Flag("pumpkin", a, 0x10).of(e));
        }
        if ((a = accessorIn(e, "MushroomCow", "DATA_TYPE")) != null) {
            out.add(new IntDim("variant", a, new Object[] {0, 1}, e));
        }
        if ((a = accessorIn(e, "Armadillo", "ARMADILLO_STATE")) != null) {
            Object v = e.getEntityData().get(a);
            out.add(new IntDim("state", a, ((Enum<?>) v).getDeclaringClass().getEnumConstants(), e));
        }
        if (e instanceof Mob m) {
            for (EquipmentSlot s : new EquipmentSlot[] {EquipmentSlot.SADDLE, EquipmentSlot.BODY, EquipmentSlot.MAINHAND, EquipmentSlot.OFFHAND}) {
                Item it = equipItem(m, s);
                if (it != null) {
                    out.add(new Equip(s, it));
                }
            }
        }
        if (canRide(e)) {
            out.add(new Passengers());
        }
        if (e instanceof Leashable) {
            out.add(new Leash());
        }
        if (BuiltInRegistries.ENTITY_TYPE.getKey(e.getType()).getPath().equals("zombie_villager")) {
            out.add(new Effect(BuiltInRegistries.MOB_EFFECT.get(Identifier.withDefaultNamespace("weakness")).get()));
        }
        return out;
    }

    /** The item a dim puts into equipment slot {@code s}: one the type takes there, else a fallback. */
    static Item equipItem(Mob m, EquipmentSlot s) {
        if (s == EquipmentSlot.MAINHAND) {
            return Reg.item("stone");
        }
        if (s == EquipmentSlot.OFFHAND) {
            return Reg.item("gold_ingot");
        }
        if (s == EquipmentSlot.SADDLE && m.isEquippableInSlot(new ItemStack(Reg.item("saddle")), s)) {
            return Reg.item("saddle");
        }
        for (Item it : items) {
            ItemStack st = new ItemStack(it);
            var eq = st.get(DataComponents.EQUIPPABLE);
            if (eq != null && eq.slot() == s && m.isEquippableInSlot(st, s)) {
                return it;
            }
        }
        String type = BuiltInRegistries.ENTITY_TYPE.getKey(m.getType()).getPath();
        if (s == EquipmentSlot.SADDLE && type.equals("copper_golem")) {
            return Reg.item("poppy");
        }
        if (s == EquipmentSlot.BODY && (type.equals("sulfur_cube") || type.equals("copper_golem"))) {
            return Reg.item("stone");
        }
        return null;
    }

    static boolean canRide(Entity e) {
        Entity d = dummyType().create(run.level, EntitySpawnReason.LOAD);
        boolean ok = d.startRiding(e, true, false);
        if (ok) {
            d.stopRiding();
        }
        return ok;
    }

    // ---------------------------------------------------------------------------------------------
    // one click on the client (the table)

    /** A fresh client copy of {@code type} 2 blocks in front of the player. */
    static Entity spawnDirect(EntityType<?> type) {
        Entity e;
        if (type == Reg.entity("player")) {
            e = new RemotePlayer(run.level, new GameProfile(OTHER_UUID, "other"));
        } else {
            e = type.create(run.level, EntitySpawnReason.LOAD);
        }
        if (e == null) {
            return null;
        }
        e.setId(ENTITY_ID);
        e.setPos(0.5, 64, 2.5);
        run.level.addEntity(e);
        return e;
    }

    static void despawn(Ctx c) {
        run.level.removeEntity(ENTITY_ID, Entity.RemovalReason.DISCARDED);
        for (Entity x : c.extra) {
            run.level.removeEntity(x.getId(), Entity.RemovalReason.DISCARDED);
        }
        c.extra.clear();
    }

    /** The client's answer and stack change, as one outcome string. */
    static String click(EntityType<?> type, List<Dim> dims, int[] state, int item) {
        Ctx c = new Ctx();
        c.e = spawnDirect(type);
        for (int i = 0; i < dims.size(); i++) {
            if (playerDim(dims.get(i))) {
                dims.get(i).apply(c, state[i]);
            }
        }
        c.held = stack(item, 1);
        for (int i = 0; i < dims.size(); i++) {
            if (!playerDim(dims.get(i))) {
                dims.get(i).apply(c, state[i]);
            }
        }
        String out = interact(c);
        despawn(c);
        return out;
    }

    static String interact(Ctx c) {
        var inv = run.player.getInventory();
        int slot = inv.getSelectedSlot();
        ItemStack other = c.otherDandelion ? new ItemStack(dandelion) : ItemStack.EMPTY;
        ItemStack held = c.held.copy();
        inv.setItem(slot, c.hand == InteractionHand.MAIN_HAND ? held : other);
        inv.setItem(40, c.hand == InteractionHand.OFF_HAND ? held : other);
        run.player.input.keyPresses = new net.minecraft.world.entity.player.Input(false, false, false, false, false, c.sneak, false);
        Reflect.setInt(MultiPlayerGameMode.class, Harness.client.gameMode, "carriedIndex", slot);
        AABB box = c.e.getBoundingBox();
        Vec3 at = box.getCenter();
        InteractionResult r = Harness.client.gameMode.interact(run.player, c.e, new EntityHitResult(c.e, at), c.hand);
        Harness.connection.sent.clear();
        ItemStack after = run.player.getItemInHand(c.hand);
        run.player.input.keyPresses = net.minecraft.world.entity.player.Input.EMPTY;
        return (result(r) + "|" + fx(c.held, after)).intern();
    }

    static String result(InteractionResult r) {
        if (r instanceof InteractionResult.Success s) {
            String src = s.swingSource().name();
            boolean swing = src.equals("CLIENT") || src.equals("PREDICTED");
            return swing ? "swing" : "consume";
        }
        return r instanceof InteractionResult.Fail ? "fail" : "pass";
    }

    /** What the click did to the stack (count 1 before): none, take, damage:N, into:ITEM, other. */
    static String fx(ItemStack before, ItemStack after) {
        if (ItemStack.matches(before, after)) {
            return "none";
        }
        if (after.isEmpty()) {
            return "take";
        }
        if (after.getItem() != before.getItem()) {
            return "into:" + itemName(after);
        }
        if (after.getDamageValue() != before.getDamageValue() && after.getCount() == before.getCount()) {
            return "damage:" + (after.getDamageValue() - before.getDamageValue());
        }
        return "other";
    }

    // ---------------------------------------------------------------------------------------------
    // the table

    static final class TypeTable {
        EntityType<?> type;
        List<Dim> dims;
        /** Indices into dims of the dims that change an answer. */
        int[] rel;
        /** Per relevant state (mixed radix over rel, first dim fastest): per item the outcome. */
        String[][] answers;
        /** Items that are not "pass|none" in some state (the case generator favours them). */
        List<Integer> interesting = new ArrayList<>();

        String answer(int[] s, int item) {
            int st = 0, mul = 1;
            for (int d : rel) {
                st += s[d] * mul;
                mul *= dims.get(d).n;
            }
            String[] row = answers[st];
            return item < 0 ? row[row.length - 1] : row[item];
        }
    }

    static final class Table {
        final List<TypeTable> types = new ArrayList<>();
        final Map<String, Integer> outcomes = new LinkedHashMap<>();
        final List<String> skipped = new ArrayList<>();

        Table() throws Exception {
            outcomes.put("pass|none", 0);
            long t0 = System.nanoTime();
            for (EntityType<?> type : BuiltInRegistries.ENTITY_TYPE) {
                String name = BuiltInRegistries.ENTITY_TYPE.getKey(type).getPath();
                if (name.equals("ender_dragon")) {
                    skipped.add(name + ": its parts are picked (ids the server assigns), not modelled");
                    continue;
                }
                Entity e;
                try {
                    e = spawnDirect(type);
                } catch (RuntimeException ex) {
                    skipped.add(name + ": not created (" + ex.getClass().getSimpleName() + ")");
                    continue;
                }
                if (e == null) {
                    skipped.add(name + ": not created");
                    continue;
                }
                boolean pickable = e.isPickable();
                List<Dim> dims = dims(e);
                run.level.removeEntity(ENTITY_ID, Entity.RemovalReason.DISCARDED);
                if (!pickable) {
                    skipped.add(name + ": not pickable");
                    continue;
                }
                TypeTable tt = build(type, dims);
                types.add(tt);
                System.err.printf("%s: %d dims, %d relevant, %d states, %.1fs%n", name, dims.size(), tt.rel.length,
                        tt.answers.length, (System.nanoTime() - t0) / 1e9);
            }
        }

        /**
         * The type's table: item groups (equal answers over sampled states), the dims that change a
         * group's answer, every combination of those; then random states and items checked against
         * it. A failing check's state joins the samples and the table is built again.
         */
        TypeTable build(EntityType<?> type, List<Dim> dims) {
            List<int[]> extra = new ArrayList<>();
            for (int round = 0; ; round++) {
                List<int[]> failed = new ArrayList<>();
                TypeTable tt = buildOnce(type, dims, extra, failed);
                if (failed.isEmpty()) {
                    return tt;
                }
                if (round == 12) {
                    throw new IllegalStateException(BuiltInRegistries.ENTITY_TYPE.getKey(type).getPath() + ": " + failed.size()
                            + " table check failures after " + round + " rounds");
                }
                extra.addAll(failed);
            }
        }

        TypeTable buildOnce(EntityType<?> type, List<Dim> dims, List<int[]> extra, List<int[]> failed) {
            int nItems = items.size() + 1;
            Rng rng = new Rng(BuiltInRegistries.ENTITY_TYPE.getId(type) * 7919L + 3 + extra.size());
            // Item groups: equal answers over sampled states.
            List<int[]> samples = new ArrayList<>();
            samples.add(new int[dims.size()]);
            for (int i = 0; i < 11; i++) {
                samples.add(randomState(rng, dims));
            }
            samples.addAll(extra);
            Map<String, List<Integer>> groups = new LinkedHashMap<>();
            for (int it = 0; it < nItems; it++) {
                StringBuilder sig = new StringBuilder();
                for (int[] s : samples) {
                    sig.append(click(type, dims, s, it)).append(';');
                }
                groups.computeIfAbsent(sig.toString(), k -> new ArrayList<>()).add(it);
            }
            // The empty hand as its own group.
            List<Integer> reps = new ArrayList<>();
            reps.add(-1);
            for (List<Integer> g : groups.values()) {
                reps.add(g.get(0));
            }
            // Relevance: a dim matters when changing it alone changes a representative's answer,
            // from random states and then (closure) from every combination of the dims found.
            boolean[] relevant = new boolean[dims.size()];
            List<int[]> bases = new ArrayList<>();
            bases.add(new int[dims.size()]);
            for (int i = 0; i < 120; i++) {
                bases.add(randomState(rng, dims));
            }
            bases.addAll(extra);
            for (int[] b : bases) {
                flips(type, dims, b, reps, relevant);
            }
            // Every item (not only the representatives) from the base state and a few random ones:
            // a dim that one item alone reads (a baby panda and bamboo).
            List<Integer> everything = new ArrayList<>();
            for (int it = -1; it < nItems; it++) {
                everything.add(it);
            }
            for (int i = 0; i < 5; i++) {
                flips(type, dims, i == 0 ? new int[dims.size()] : randomState(rng, dims), everything, relevant);
            }
            TypeTable tt = new TypeTable();
            tt.type = type;
            tt.dims = dims;
            while (true) {
                boolean grew;
                do {
                    grew = false;
                    int[] rel = relevantDims(relevant);
                    for (int[] s : product(dims, rel)) {
                        boolean[] before = relevant.clone();
                        flips(type, dims, s, reps, relevant);
                        if (!Arrays.equals(before, relevant)) {
                            grew = true;
                            break;
                        }
                    }
                } while (grew);
                // Every combination of the relevant dims, every item.
                tt.rel = relevantDims(relevant);
                List<int[]> all = product(dims, tt.rel);
                tt.answers = new String[all.size()][];
                for (int st = 0; st < all.size(); st++) {
                    String[] row = new String[nItems + 1];
                    for (int it = 0; it < nItems; it++) {
                        row[it] = click(type, dims, all.get(st), it);
                    }
                    row[nItems] = click(type, dims, all.get(st), -1);
                    tt.answers[st] = row;
                }
                // Items that answer differently anywhere in the table become representatives too;
                // the closure runs again with them.
                Map<String, Integer> cols = new LinkedHashMap<>();
                for (int it = 0; it < nItems; it++) {
                    StringBuilder sig = new StringBuilder();
                    for (String[] row : tt.answers) {
                        sig.append(row[it]).append(';');
                    }
                    cols.putIfAbsent(sig.toString(), it);
                }
                List<Integer> more = new ArrayList<>(reps);
                for (int it : cols.values()) {
                    if (!more.contains(it)) {
                        more.add(it);
                    }
                }
                if (more.size() == reps.size()) {
                    break;
                }
                reps = more;
                boolean[] before = relevant.clone();
                for (int[] s : product(dims, relevantDims(relevant))) {
                    flips(type, dims, s, reps, relevant);
                }
                if (Arrays.equals(before, relevant)) {
                    break;
                }
            }
            for (int it = 0; it < nItems; it++) {
                for (String[] row : tt.answers) {
                    if (!row[it].equals("pass|none")) {
                        tt.interesting.add(it);
                        break;
                    }
                }
            }
            // Check: random full states and items (not only the representatives) against the table.
            int bad = 0;
            for (int k = 0; k < 3000; k++) {
                int[] s = randomState(rng, dims);
                int it = rng.chance(0.1) ? -1 : rng.chance(0.4) && !tt.interesting.isEmpty()
                        ? tt.interesting.get(rng.nextInt(tt.interesting.size())) : rng.nextInt(nItems);
                String want = click(type, dims, s, it);
                String got = tt.answer(s, it);
                if (!want.equals(got)) {
                    failed.add(s);
                    if (++bad <= 3) {
                        System.err.printf("  table check %s state %s item %d: table %s, client %s%n",
                                BuiltInRegistries.ENTITY_TYPE.getKey(type).getPath(), Arrays.toString(s), it, got, want);
                    }
                }
            }
            return tt;
        }

        void lines(Consumer<String> sink) {
            // Outcome ids first (stable order: by first appearance).
            for (TypeTable tt : types) {
                for (String[] row : tt.answers) {
                    for (String o : row) {
                        outcomes.putIfAbsent(o, outcomes.size());
                    }
                }
            }
            Json h = new Json().beginObject().field("type", "header").field("version", Main.VERSION)
                    .field("items", items.size()).field("named_name_tag", items.size())
                    .field("name_tag", BuiltInRegistries.ITEM.getId(nameTag));
            h.key("outcomes").beginArray();
            for (String o : outcomes.keySet()) {
                h.value(o);
            }
            h.endArray();
            // Item registry ids by table item index (items without the air item).
            h.key("item_ids").beginArray();
            for (Item it : items) {
                h.value(BuiltInRegistries.ITEM.getId(it));
            }
            h.endArray();
            h.key("item_names").beginArray();
            for (Item it : items) {
                h.value(BuiltInRegistries.ITEM.getKey(it).getPath());
            }
            h.endArray();
            h.key("dyes").beginArray();
            for (Item it : items) {
                DyeColor d = new ItemStack(it).get(DataComponents.DYE);
                if (d != null) {
                    h.beginArray().value(BuiltInRegistries.ITEM.getId(it)).value(d.getId()).endArray();
                }
            }
            h.endArray();
            h.key("skipped").beginArray();
            for (String s : skipped) {
                h.value(s);
            }
            h.endArray();
            sink.accept(h.endObject().toString());
            int nItems = items.size() + 1;
            for (TypeTable tt : types) {
                Json j = new Json().beginObject().field("type", "entity")
                        .field("name", BuiltInRegistries.ENTITY_TYPE.getKey(tt.type).getPath())
                        .field("id", BuiltInRegistries.ENTITY_TYPE.getId(tt.type));
                Entity e = spawnDirect(tt.type);
                if (e instanceof LivingEntity l) {
                    j.fieldF32("max_health", l.getMaxHealth());
                }
                run.level.removeEntity(ENTITY_ID, Entity.RemovalReason.DISCARDED);
                j.key("dims").beginArray();
                for (int d : tt.rel) {
                    Dim dim = tt.dims.get(d);
                    j.beginObject().field("name", dim.name).field("n", dim.n);
                    dim.spec(j);
                    j.endObject();
                }
                j.endArray();
                // Distinct rows, then the state -> row map.
                Map<String, Integer> rowIds = new LinkedHashMap<>();
                int[] stateRow = new int[tt.answers.length];
                List<String[]> rows = new ArrayList<>();
                for (int st = 0; st < tt.answers.length; st++) {
                    String key = String.join(",", tt.answers[st]);
                    Integer id = rowIds.get(key);
                    if (id == null) {
                        id = rows.size();
                        rowIds.put(key, id);
                        rows.add(tt.answers[st]);
                    }
                    stateRow[st] = id;
                }
                j.key("states").beginArray();
                for (int r : stateRow) {
                    j.value(r);
                }
                j.endArray();
                j.key("rows").beginArray();
                for (String[] row : rows) {
                    // The most common outcome over the items, then the exceptions (item index, outcome).
                    Map<String, Integer> count = new HashMap<>();
                    for (int it = 0; it < nItems - 1 + 1; it++) {
                        if (it < nItems) {
                            count.merge(row[it], 1, Integer::sum);
                        }
                    }
                    String def = count.entrySet().stream().max(Map.Entry.comparingByValue()).get().getKey();
                    j.beginObject().field("default", outcomes.get(def)).field("empty", outcomes.get(row[nItems]));
                    j.key("except").beginArray();
                    for (int it = 0; it < nItems; it++) {
                        if (!row[it].equals(def)) {
                            j.beginArray().value(it).value(outcomes.get(row[it])).endArray();
                        }
                    }
                    j.endArray().endObject();
                }
                j.endArray();
                sink.accept(j.endObject().toString());
            }
        }
    }

    /** Marks the dims whose single change from state {@code b} changes a representative's answer. */
    static void flips(EntityType<?> type, List<Dim> dims, int[] b, List<Integer> reps, boolean[] relevant) {
        String[] at = new String[reps.size()];
        for (int r = 0; r < reps.size(); r++) {
            at[r] = click(type, dims, b, reps.get(r));
        }
        for (int d = 0; d < dims.size(); d++) {
            if (relevant[d]) {
                continue;
            }
            for (int v = 0; v < dims.get(d).n && !relevant[d]; v++) {
                if (v == b[d]) {
                    continue;
                }
                int[] s = b.clone();
                s[d] = v;
                for (int r = 0; r < reps.size(); r++) {
                    if (!click(type, dims, s, reps.get(r)).equals(at[r])) {
                        relevant[d] = true;
                        break;
                    }
                }
            }
        }
    }

    static int[] relevantDims(boolean[] relevant) {
        return java.util.stream.IntStream.range(0, relevant.length).filter(d -> relevant[d]).toArray();
    }

    /** Every combination of the dims {@code rel} (first fastest), the others 0. */
    static List<int[]> product(List<Dim> dims, int[] rel) {
        int states = 1;
        for (int d : rel) {
            states *= dims.get(d).n;
        }
        List<int[]> out = new ArrayList<>(states);
        for (int st = 0; st < states; st++) {
            int[] s = new int[dims.size()];
            int rest = st;
            for (int d : rel) {
                s[d] = rest % dims.get(d).n;
                rest /= dims.get(d).n;
            }
            out.add(s);
        }
        return out;
    }

    static int[] randomState(Rng rng, List<Dim> dims) {
        int[] s = new int[dims.size()];
        for (int d = 0; d < dims.size(); d++) {
            s[d] = rng.chance(0.4) ? 0 : rng.nextInt(dims.get(d).n);
        }
        return s;
    }

    // ---------------------------------------------------------------------------------------------
    // the probe

    /** Synched data entries outside the dims that change an answer from the base state. */
    static void probe() throws Exception {
        init();
        int nItems = items.size() + 1;
        for (EntityType<?> type : BuiltInRegistries.ENTITY_TYPE) {
            String name = BuiltInRegistries.ENTITY_TYPE.getKey(type).getPath();
            if (name.equals("ender_dragon")) {
                continue;
            }
            Entity e;
            try {
                e = spawnDirect(type);
            } catch (RuntimeException ex) {
                continue;
            }
            if (e == null || !e.isPickable()) {
                if (e != null) {
                    run.level.removeEntity(ENTITY_ID, Entity.RemovalReason.DISCARDED);
                }
                continue;
            }
            List<Dim> dims = dims(e);
            java.util.Set<Integer> covered = new java.util.HashSet<>();
            for (Dim d : dims) {
                for (String f : new String[] {"a"}) {
                    try {
                        Field af = d.getClass().getDeclaredField(f);
                        Object acc = af.get(d);
                        if (acc instanceof EntityDataAccessor<?> x) {
                            covered.add(x.id());
                        }
                    } catch (NoSuchFieldException ignored) {
                        // a dim without an accessor
                    }
                }
            }
            SynchedEntityData.DataItem<?>[] all = (SynchedEntityData.DataItem<?>[]) Reflect.get(SynchedEntityData.class, e.getEntityData(), "itemsById");
            run.level.removeEntity(ENTITY_ID, Entity.RemovalReason.DISCARDED);
            String[] want = new String[nItems];
            for (int it = 0; it < nItems; it++) {
                Ctx c = new Ctx();
                c.e = spawnDirect(type);
                c.held = stack(it, 1);
                want[it] = interact(c);
                despawn(c);
            }
            for (SynchedEntityData.DataItem<?> di : all) {
                int id = di.getAccessor().id();
                if (covered.contains(id) || id == 0) {
                    continue;
                }
                for (Object v : alternatives(di.getValue())) {
                    int diffs = 0;
                    String first = null;
                    for (int it = 0; it < nItems; it++) {
                        Ctx c = new Ctx();
                        c.e = spawnDirect(type);
                        c.held = stack(it, 1);
                        try {
                            set(c.e, di.getAccessor(), v);
                        } catch (RuntimeException ex) {
                            despawn(c);
                            break; // a value the entity refuses (a hanging entity's direction)
                        }
                        String o = interact(c);
                        despawn(c);
                        if (!o.equals(want[it])) {
                            diffs++;
                            if (first == null) {
                                first = (it < items.size() ? itemName(stack(it, 1)) : "named tag") + " " + want[it] + " -> " + o;
                            }
                        }
                    }
                    if (diffs > 0) {
                        System.out.printf("%s data %d = %s: %d items change (%s)%n", name, id, v, diffs, first);
                    }
                }
            }
        }
    }

    static List<Object> alternatives(Object v) {
        List<Object> out = new ArrayList<>();
        if (v instanceof Boolean b) {
            out.add(!b);
        } else if (v instanceof Byte b) {
            for (int bit = 0; bit < 8; bit++) {
                out.add((byte) (b ^ (1 << bit)));
            }
        } else if (v instanceof Integer i) {
            for (int k = 0; k < 4; k++) {
                if (k != i) {
                    out.add(k);
                }
            }
        } else if (v instanceof Enum<?> en) {
            for (Object c : en.getDeclaringClass().getEnumConstants()) {
                if (c != v) {
                    out.add(c);
                }
            }
        } else if (v instanceof Optional<?> o && o.isEmpty()) {
            // An optional uuid / block pos / component: leave (the dims cover the read ones).
        } else if (v instanceof ItemStack s && s.isEmpty()) {
            out.add(new ItemStack(Reg.item("stone")));
        }
        return out;
    }

    // ---------------------------------------------------------------------------------------------
    // end-to-end cases

    static final class Golden {
        static String[] packet(String name, StreamCodec<? super RegistryFriendlyByteBuf, ? extends Packet<? super ClientGamePacketListener>> codec,
                Consumer<RegistryFriendlyByteBuf> body) {
            RegistryFriendlyByteBuf b = Harness.buf();
            body.accept(b);
            byte[] bytes = new byte[b.readableBytes()];
            b.getBytes(b.readerIndex(), bytes);
            Packet<? super ClientGamePacketListener> p = codec.decode(b);
            if (b.readableBytes() != 0) {
                throw new IllegalStateException("unread bytes in " + name);
            }
            pending.add(p);
            return new String[] {name, ByteBufUtil.hexDump(bytes)};
        }

        /** Decoded packets in send order (handled after the list is complete). */
        static final List<Packet<? super ClientGamePacketListener>> pending = new ArrayList<>();

        static String[] spawn(int id, EntityType<?> type, UUID uuid, Vec3 p, int data) {
            return packet("add_entity", ClientboundAddEntityPacket.STREAM_CODEC, b -> {
                b.writeVarInt(id);
                b.writeUUID(uuid);
                b.writeVarInt(BuiltInRegistries.ENTITY_TYPE.getId(type));
                b.writeDouble(p.x);
                b.writeDouble(p.y);
                b.writeDouble(p.z);
                Vec3.LP_STREAM_CODEC.encode(b, Vec3.ZERO);
                b.writeByte(0);
                b.writeByte(0);
                b.writeByte(0);
                b.writeVarInt(data);
            });
        }

        static void lines(Table t, int perType, Consumer<String> sink) {
            Rng rng = new Rng(0x656e746974795f63L);
            int k = 0;
            int missed = 0;
            for (TypeTable tt : t.types) {
                int n = tt.interesting.isEmpty() ? Math.max(4, perType / 2) : perType;
                for (int i = 0; i < n; i++) {
                    String line = one(tt, rng, k);
                    if (line == null) {
                        missed++;
                        continue;
                    }
                    sink.accept(line);
                    k++;
                }
            }
            System.err.printf("entity clicks: %d cases, %d not picked%n", k, missed);
        }

        static int randomItem(TypeTable tt, Rng rng) {
            double r = rng.nextDouble();
            if (r < 0.2) {
                return -1;
            }
            if (r < 0.7 && !tt.interesting.isEmpty()) {
                return tt.interesting.get(rng.nextInt(tt.interesting.size()));
            }
            return rng.nextInt(items.size() + 1);
        }

        static String one(TypeTable tt, Rng rng, int k) {
            String name = BuiltInRegistries.ENTITY_TYPE.getKey(tt.type).getPath();
            int[] s = randomState(rng, tt.dims);
            int main = randomItem(tt, rng);
            int off = rng.chance(0.6) ? -1 : randomItem(tt, rng);
            boolean sneak = false;
            for (int d = 0; d < tt.dims.size(); d++) {
                if (tt.dims.get(d) instanceof Sneak) {
                    sneak = s[d] != 0;
                }
                if (tt.dims.get(d) instanceof Dandelion && s[d] != 0 && dandelion != null) {
                    off = items.indexOf(dandelion);
                }
            }
            double rm = rng.nextDouble();
            Scenario.GameMode mode = rm < 0.84 ? Scenario.GameMode.SURVIVAL : rm < 0.92 ? Scenario.GameMode.CREATIVE
                    : rm < 0.96 ? Scenario.GameMode.ADVENTURE : Scenario.GameMode.SPECTATOR;
            Scenario sc = floor(new Scenario("entity_click_" + k)).mode(mode);
            Harness.Run r = new Harness.Run(sc);
            run = r;
            pending.clear();
            List<String[]> packets = new ArrayList<>();
            // The entity's state on a template copy: entity data and equipment as the server sends them.
            Ctx c = new Ctx();
            c.e = tt.type == Reg.entity("player") ? new RemotePlayer(r.level, new GameProfile(OTHER_UUID, "other"))
                    : tt.type.create(r.level, EntitySpawnReason.LOAD);
            c.e.setId(ENTITY_ID);
            for (int d = 0; d < tt.dims.size(); d++) {
                if (playerDim(tt.dims.get(d))) {
                    tt.dims.get(d).apply(c, s[d]);
                }
            }
            int mainCount = count(main, rng);
            int offCount = count(off, rng);
            ItemStack mainStack = damaged(stack(main, mainCount), rng);
            ItemStack offStack = damaged(stack(off, offCount), rng);
            c.held = c.hand == InteractionHand.MAIN_HAND ? mainStack : offStack;
            Map<Integer, Integer> applied = new TreeMap<>();
            for (int d = 0; d < tt.dims.size(); d++) {
                Dim dim = tt.dims.get(d);
                if (!playerDim(dim) && !(dim instanceof Passengers) && !(dim instanceof Leash) && !(dim instanceof Effect)) {
                    dim.apply(c, s[d]);
                }
                applied.put(d, s[d]);
            }
            double dist = Math.max(1.6, c.e.getBbWidth() / 2 + 1.1);
            Vec3 at = new Vec3(0.5, 64, 0.5 + dist);
            // The player's own tab list entry (its uuid: the owner entry of tamed animals).
            packets.add(playerInfo(Harness.PLAYER_UUID, Harness.PLAYER_NAME, Harness.gameMode(mode).getId()));
            if (tt.type == Reg.entity("player")) {
                packets.add(playerInfo(OTHER_UUID, "other"));
            }
            int data = name.endsWith("item_frame") || name.equals("painting") ? 2 : 0;
            if (name.endsWith("item_frame")) {
                at = new Vec3(0.5, 64.5, 2.97);
            }
            packets.add(spawn(ENTITY_ID, tt.type, tt.type == Reg.entity("player") ? OTHER_UUID : new UUID(rng.nextLong(), rng.nextLong()), at, data));
            List<SynchedEntityData.DataValue<?>> values = c.e.getEntityData().getNonDefaultValues();
            if (values != null && !values.isEmpty()) {
                ClientboundSetEntityDataPacket p = new ClientboundSetEntityDataPacket(ENTITY_ID, values);
                packets.add(packet("set_entity_data", ClientboundSetEntityDataPacket.STREAM_CODEC, b -> ClientboundSetEntityDataPacket.STREAM_CODEC.encode(b, p)));
            }
            if (c.e instanceof LivingEntity l) {
                List<Pair<EquipmentSlot, ItemStack>> eq = new ArrayList<>();
                for (EquipmentSlot slot : EquipmentSlot.values()) {
                    ItemStack st = l.getItemBySlot(slot);
                    if (!st.isEmpty()) {
                        eq.add(Pair.of(slot, st.copy()));
                    }
                }
                if (!eq.isEmpty()) {
                    ClientboundSetEquipmentPacket p = new ClientboundSetEquipmentPacket(ENTITY_ID, eq);
                    packets.add(packet("set_equipment", ClientboundSetEquipmentPacket.STREAM_CODEC, b -> ClientboundSetEquipmentPacket.STREAM_CODEC.encode(b, p)));
                }
            }
            Ctx pc = new Ctx();
            pc.e = c.e;
            pc.e.setPos(at.x, at.y, at.z);
            for (int d = 0; d < tt.dims.size(); d++) {
                tt.dims.get(d).packets(pc, s[d], packets);
            }
            int slot = 36 + r.player.getInventory().getSelectedSlot();
            packets.add(setSlot(slot, mainStack));
            packets.add(setSlot(45, offStack));
            for (Packet<? super ClientGamePacketListener> p : pending) {
                p.handle(Harness.listener);
            }
            Reflect.setInt(MultiPlayerGameMode.class, Harness.client.gameMode, "carriedIndex", r.player.getInventory().getSelectedSlot());
            Entity target = r.level.getEntity(ENTITY_ID);
            if (target == null) {
                return null;
            }
            // One tick with the keys held (sneak), looking at the entity, then the click.
            float[] look = aim(r, target, sneak, rng);
            r.step(new Scenario.Tick(sneak ? Scenario.SNEAK : 0, look[0], look[1], List.of()));
            // The tick's look stays the head yaw the pick of an attack-range item reads.
            float[] tickLook = look;
            look = aim(r, target, sneak, rng);
            r.player.setYRot(look[0]);
            r.player.setXRot(look[1]);
            Harness.connection.sent.clear();
            ItemStack mainBefore = r.player.getMainHandItem().copy();
            ItemStack offBefore = r.player.getOffhandItem().copy();
            call(pick, 1.0F);
            HitResult hit = Harness.client.hitResult;
            if (!(hit instanceof EntityHitResult eh) || eh.getEntity() != target) {
                return null;
            }
            try {
                call(startUseItem);
            } catch (IllegalStateException ex) {
                // An item whose use opens a screen the harness does not have (a book): not a case.
                Harness.connection.sent.clear();
                Harness.releaseKeys();
                return null;
            }
            Json j = new Json().beginObject().field("type", "click").field("k", k).field("entity", name)
                    .field("mode", mode.name().toLowerCase()).field("sneak", sneak);
            j.key("look").beginArray().f32(look[0]).f32(look[1]).endArray();
            j.key("tick_look").beginArray().f32(tickLook[0]).f32(tickLook[1]).endArray();
            j.key("dims").beginObject();
            for (var en : applied.entrySet()) {
                j.field(tt.dims.get(en.getKey()).name, en.getValue());
            }
            j.endObject();
            j.key("held").beginArray().raw(stackJson(mainBefore)).raw(stackJson(offBefore)).endArray();
            j.key("packets").beginArray();
            for (String[] p : packets) {
                j.beginArray().value(p[0]).value(p[1]).endArray();
            }
            j.endArray();
            j.key("sent").raw(HeldDigWire.wire(Harness.connection.sent));
            j.key("after").beginArray().raw(stackJson(r.player.getMainHandItem())).raw(stackJson(r.player.getOffhandItem())).endArray();
            Harness.connection.sent.clear();
            Harness.releaseKeys();
            return j.endObject().toString();
        }

        static float[] aim(Harness.Run r, Entity target, boolean sneak, Rng rng) {
            AABB b = target.getBoundingBox();
            Vec3 eye = r.player.getEyePosition();
            double tx = b.minX + (b.maxX - b.minX) * (0.3 + 0.4 * rng.nextDouble());
            double ty = b.minY + (b.maxY - b.minY) * (0.3 + 0.4 * rng.nextDouble());
            double tz = b.minZ + (b.maxZ - b.minZ) * (0.3 + 0.4 * rng.nextDouble());
            double dx = tx - eye.x, dy = ty - eye.y, dz = tz - eye.z;
            float yaw = (float) (Math.toDegrees(Math.atan2(-dx, dz)));
            float pitch = (float) (-Math.toDegrees(Math.atan2(dy, Math.sqrt(dx * dx + dz * dz))));
            return new float[] {yaw, pitch};
        }

        static int count(int item, Rng rng) {
            if (item < 0) {
                return 0;
            }
            int max = stack(item, 1).getMaxStackSize();
            return max == 1 || rng.chance(0.3) ? 1 : rng.range(1, max);
        }

        static ItemStack damaged(ItemStack s, Rng rng) {
            if (s.isDamageableItem() && rng.chance(0.4)) {
                s.setDamageValue(rng.range(1, s.getMaxDamage() - 1));
            }
            return s;
        }

        static String stackJson(ItemStack s) {
            if (s.isEmpty()) {
                return "null";
            }
            return new Json().beginArray().value(itemName(s)).value(s.getCount()).value(s.getDamageValue())
                    .value(s.has(DataComponents.CUSTOM_NAME)).endArray().toString();
        }

        static String[] setSlot(int slot, ItemStack s) {
            ClientboundContainerSetSlotPacket p = new ClientboundContainerSetSlotPacket(0, 0, slot, s.copy());
            return packet("container_set_slot", ClientboundContainerSetSlotPacket.STREAM_CODEC, b -> ClientboundContainerSetSlotPacket.STREAM_CODEC.encode(b, p));
        }

        static String[] playerInfo(UUID uuid, String name) {
            return playerInfo(uuid, name, 0);
        }

        static String[] playerInfo(UUID uuid, String name, int gameMode) {
            EnumSet<ClientboundPlayerInfoUpdatePacket.Action> actions = EnumSet.of(ClientboundPlayerInfoUpdatePacket.Action.ADD_PLAYER,
                    ClientboundPlayerInfoUpdatePacket.Action.UPDATE_GAME_MODE, ClientboundPlayerInfoUpdatePacket.Action.UPDATE_LISTED);
            return packet("player_info_update", ClientboundPlayerInfoUpdatePacket.STREAM_CODEC, b -> {
                b.writeEnumSet(actions, ClientboundPlayerInfoUpdatePacket.Action.class);
                b.writeVarInt(1);
                b.writeUUID(uuid);
                b.writeUtf(name, 16);
                b.writeVarInt(0);
                b.writeVarInt(gameMode);
                b.writeBoolean(true);
            });
        }
    }

    static Object call(Method m, Object... args) {
        try {
            return m.invoke(Harness.client, args);
        } catch (ReflectiveOperationException ex) {
            throw new IllegalStateException(m.getName(), ex.getCause() != null ? ex.getCause() : ex);
        }
    }

    /** {@link HeldDig}'s wire form of serverbound packets: [name, body hex]. */
    static final class HeldDigWire {
        static String wire(List<Packet<?>> sent) {
            Json j = new Json().beginArray();
            for (Packet<?> p : sent) {
                RegistryFriendlyByteBuf b = Harness.buf();
                HeldDig.codec(p).encode(b, p);
                byte[] bytes = new byte[b.readableBytes()];
                b.readBytes(bytes);
                j.beginArray().value(p.type().id().getPath()).value(ByteBufUtil.hexDump(bytes)).endArray();
            }
            return j.endArray().toString();
        }
    }
}
