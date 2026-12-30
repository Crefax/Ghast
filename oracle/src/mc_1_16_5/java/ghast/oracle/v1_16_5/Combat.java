package ghast.oracle.v1_16_5;

import com.mojang.authlib.GameProfile;
import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import io.netty.buffer.Unpooled;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.Mouse;
import net.minecraft.client.network.ClientPlayerInteractionManager;
import net.minecraft.client.network.OtherClientPlayerEntity;
import net.minecraft.client.option.GameOptions;
import net.minecraft.client.option.KeyBinding;
import net.minecraft.client.render.GameRenderer;
import net.minecraft.client.render.item.HeldItemRenderer;
import net.minecraft.enchantment.Enchantment;
import net.minecraft.entity.Entity;
import net.minecraft.entity.EntityType;
import net.minecraft.entity.EquipmentSlot;
import net.minecraft.entity.LivingEntity;
import net.minecraft.entity.attribute.EntityAttributeModifier;
import net.minecraft.entity.attribute.EntityAttributes;
import net.minecraft.entity.player.PlayerEntity;
import net.minecraft.item.Item;
import net.minecraft.item.ItemStack;
import net.minecraft.network.NetworkSide;
import net.minecraft.network.NetworkState;
import net.minecraft.network.Packet;
import net.minecraft.network.PacketByteBuf;
import net.minecraft.network.listener.ClientPlayPacketListener;
import net.minecraft.network.packet.s2c.play.EntityTrackerUpdateS2CPacket;
import net.minecraft.network.packet.s2c.play.PlayerListS2CPacket;
import net.minecraft.network.packet.s2c.play.PlayerSpawnS2CPacket;
import net.minecraft.util.Identifier;
import net.minecraft.util.hit.EntityHitResult;
import net.minecraft.util.hit.HitResult;
import net.minecraft.util.math.MathHelper;
import net.minecraft.util.registry.Registry;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.UUID;

import static ghast.oracle.Scenario.ATTACK;
import static ghast.oracle.Scenario.BACK;
import static ghast.oracle.Scenario.FORWARD;
import static ghast.oracle.Scenario.JUMP;
import static ghast.oracle.Scenario.LEFT;
import static ghast.oracle.Scenario.RIGHT;
import static ghast.oracle.Scenario.SNEAK;
import static ghast.oracle.Scenario.SPRINT;
import static ghast.oracle.Scenario.USE;

/**
 * 1.16.5 attack and item-use cases (goldens {@code attacks.jsonl.gz}, {@code item_use.jsonl.gz}): the
 * legacy {@code Combat} cases for 1.16.5. The mouse buttons go through the client's own
 * {@code handleInputEvents} and its crosshair; other entities (spawned from server-side entity objects:
 * their own spawn packet and entity data), our inventory, attributes and living flags come as server
 * packets, written as wire bytes and handled by the real {@code ClientPlayNetworkHandler}.
 *
 * <p>Per tick, after the inbound packets: {@code itemUseCooldown} counts down, the real
 * {@code GameRenderer.updateTargetedEntity(1.0F)} picks, a hotbar change (at the tick's start, where a
 * client mod's tick handler and ghast's behaviour make it), the interaction manager's
 * {@code syncSelectedSlot}, the mouse buttons change state (the key bindings' pressed state and press
 * count, what {@code Mouse.onMouseButton} sets), the real {@code handleInputEvents} ({@code doAttack},
 * {@code doItemUse}, {@code stopUsingItem}, {@code handleBlockBreaking}), then {@code attackCooldown}
 * counts down. The look of the tick is set before this key handling (the renderer turns the player
 * in the frame before the tick, so the pick and the movement packet share one look); then the
 * movement keys and {@code World.tickEntities}.
 *
 * <p>What is faked: the cursor is locked and no screen is open; key bindings the headless options do
 * not create are allocated unpressed; hit particles go to a silent particle manager and the held item
 * renderer of an allocated {@code GameRenderer} (drawing only); the tutorial of the tick is skipped. The
 * server is the case: its use finish (status 9, living flags, slot, health), its living flags for our
 * use (1-3 ticks after the use started or stopped), its attack speed attribute after a held item change,
 * its answers to client-side stack changes, the targets' moves.
 */
final class Combat {
    private Combat() {}

    static final int ATTACK_FUZZ = 80, USE_FUZZ = 80;
    static final int ME = Harness.PLAYER_ENTITY_ID;

    static final class Setup {
        String kind;
        /** The targets the server spawns at setup: kind, id, x, y, z, yaw (packets made per run). */
        final List<Object[]> spawns = new ArrayList<>();
        /** Their packets in this run (server-side entity objects need the world). */
        final List<Wire> spawnWires = new ArrayList<>();
        final List<Wire> setup = new ArrayList<>();
        Live live;
        /** Each tick records the player's own health, absorption, air and pose too. */
        boolean self;
    }

    record Wire(int id, byte[] body) implements Scenario.VersionEvent {}

    record Hotbar(int slot, boolean key) implements Scenario.VersionEvent {
        /** A change at the tick's start (a client mod's tick handler, ghast's behaviour). */
        Hotbar(int slot) {
            this(slot, false);
        }
    }

    /**
     * {@code n} clicks of the attack button this tick on top of its held state: the mouse handler's
     * press and release of each ({@code timesPressed} counts one more {@code wasPressed}), before
     * {@code handleInputEvents}.
     */
    record Clicks(int n) implements Scenario.VersionEvent {}

    /**
     * The player boards {@code vehicle} (recorded as its set-passengers packet; applied as
     * {@code onEntityPassengersSet} without its overlay message, which needs the sneak key's
     * name, like {@link Ext.Ride}).
     */
    record Ride(int vehicle) implements Scenario.VersionEvent {
        Wire wire() {
            PacketByteBuf b = Harness.buf();
            b.writeVarInt(vehicle);
            b.writeIntArray(new int[] {Harness.PLAYER_ENTITY_ID});
            return Combat.wire(new net.minecraft.network.packet.s2c.play.EntityPassengersSetS2CPacket(), b);
        }
    }

    static final class Lazy implements Scenario.VersionEvent {
        final java.util.function.Function<Harness.Run, Wire> make;
        Wire wire;

        Lazy(java.util.function.Function<Harness.Run, Wire> make) {
            this.make = make;
        }
    }

    /**
     * The server's respawn packet into the player's own world ({@code PlayerRespawnS2CPacket},
     * survival), with or without {@code keepPlayerAttributes} (what a dimension change sends): the
     * real {@code onPlayerRespawn} makes the new client player, which the run then ticks. Recorded as
     * its wire packet.
     */
    static final class Respawn implements Scenario.VersionEvent {
        final boolean keep;
        Wire wire;

        Respawn(boolean keep) {
            this.keep = keep;
        }
    }

    static Setup of(Scenario sc) {
        return sc.versionSetup instanceof Setup s ? s : null;
    }

    private static GameRenderer renderer;
    private static Mouse mouse;

    private static MinecraftClient client() {
        return MinecraftClient.getInstance();
    }

    /** Key bindings the headless options leave out, allocated unpressed (handleInputEvents reads them). */
    private static void fillKeys(GameOptions o) {
        for (java.lang.reflect.Field f : GameOptions.class.getDeclaredFields()) {
            try {
                f.setAccessible(true);
                if (f.getType() == KeyBinding.class && f.get(o) == null) {
                    f.set(o, Reflect.allocate(KeyBinding.class));
                } else if (f.getType() == KeyBinding[].class && f.get(o) == null) {
                    KeyBinding[] ks = new KeyBinding[9];
                    for (int i = 0; i < ks.length; i++) {
                        ks[i] = Reflect.allocate(KeyBinding.class);
                    }
                    f.set(o, ks);
                }
            } catch (ReflectiveOperationException e) {
                throw new IllegalStateException(e);
            }
        }
    }

    static void setup(Harness.Run run) {
        Setup s = of(run.sc);
        useWas = false;
        attackWas = false;
        pendingSlot = -1;
        keySlot = -1;
        pendingClicks = 0;
        if (s == null) {
            return;
        }
        // A new entity's head yaw is random (LivingEntity's constructor) until its first tick.
        run.player.headYaw = run.player.yaw;
        MinecraftClient c = client();
        fillKeys(c.options);
        if (c.getProfiler() == null) {
            Reflect.set(MinecraftClient.class, c, "profiler", net.minecraft.util.profiler.DummyProfiler.INSTANCE);
        }
        if (renderer == null) {
            renderer = Reflect.allocate(GameRenderer.class);
            Reflect.set(GameRenderer.class, renderer, "client", c);
            Reflect.set(GameRenderer.class, renderer, "camera", Reflect.get(GameRenderer.class, c.gameRenderer, "camera"));
            Reflect.set(GameRenderer.class, renderer, "firstPersonRenderer", Reflect.allocate(HeldItemRenderer.class));
            mouse = Reflect.allocate(Mouse.class);
            Reflect.set(Mouse.class, mouse, "cursorLocked", true);
        }
        Reflect.setInt(MinecraftClient.class, c, "attackCooldown", 0);
        Reflect.setInt(MinecraftClient.class, c, "itemUseCooldown", 0);
        c.crosshairTarget = null;
        for (int i = 0; i < run.player.inventory.main.size(); i++) {
            run.player.inventory.main.set(i, ItemStack.EMPTY);
        }
        run.player.inventory.selectedSlot = 0;
        Reflect.setInt(ClientPlayerInteractionManager.class, c.interactionManager, "lastSelectedSlot", 0);
        // A fresh client's block breaking (the interaction manager is shared by the cases: the
        // last start's position and stack, a finished break's 5-tick cooldown).
        Reflect.set(ClientPlayerInteractionManager.class, c.interactionManager, "currentBreakingPos",
                new net.minecraft.util.math.BlockPos(-1, -1, -1));
        Reflect.set(ClientPlayerInteractionManager.class, c.interactionManager, "selectedStack", ItemStack.EMPTY);
        Reflect.set(ClientPlayerInteractionManager.class, c.interactionManager, "currentBreakingProgress", 0.0F);
        Reflect.set(ClientPlayerInteractionManager.class, c.interactionManager, "blockBreakingSoundCooldown", 0.0F);
        Reflect.setInt(ClientPlayerInteractionManager.class, c.interactionManager, "blockBreakingCooldown", 0);
        Reflect.set(ClientPlayerInteractionManager.class, c.interactionManager, "breakingBlock", false);
        release(c.options.keyAttack);
        release(c.options.keyUse);
        s.spawnWires.clear();
        for (Object[] o : s.spawns) {
            s.spawnWires.addAll(spawn(run, (String) o[0], (Integer) o[1], (Double) o[2], (Double) o[3], (Double) o[4], (Float) o[5]));
        }
        for (Wire w : s.spawnWires) {
            handle(w);
        }
        for (Wire w : s.setup) {
            handle(w);
        }
        if (s.live != null) {
            s.live.start(run);
        }
    }

    private static void release(KeyBinding k) {
        Reflect.set(KeyBinding.class, k, "pressed", false);
        Reflect.setInt(KeyBinding.class, k, "timesPressed", 0);
    }

    static boolean apply(Harness.Run run, Scenario.Event e) {
        if (e instanceof Wire w) {
            handle(w);
            return true;
        }
        if (e instanceof Hotbar h) {
            if (h.key()) {
                keySlot = h.slot();
            } else {
                pendingSlot = h.slot();
            }
            return true;
        }
        if (e instanceof Clicks k) {
            pendingClicks = k.n();
            return true;
        }
        if (e instanceof Lazy l) {
            if (l.wire == null) {
                l.wire = l.make.apply(run);
            }
            handle(l.wire);
            return true;
        }
        if (e instanceof Ride r) {
            Entity v = run.world.getEntityById(r.vehicle());
            v.removeAllPassengers();
            run.player.startRiding(v, true);
            return true;
        }
        if (e instanceof Respawn r) {
            if (r.wire == null) {
                r.wire = wire(new net.minecraft.network.packet.s2c.play.PlayerRespawnS2CPacket(run.world.getDimension(),
                        run.world.getRegistryKey(), 0L, net.minecraft.world.GameMode.SURVIVAL,
                        net.minecraft.world.GameMode.NOT_SET, false, false, r.keep));
            }
            handle(r.wire);
            // The respawn clears positionLookSetup; the next position packet would then only close
            // the terrain screen (no screens here, no sound system): kept set, as at the join.
            Reflect.set(net.minecraft.client.network.ClientPlayNetworkHandler.class, Harness.net, "positionLookSetup", true);
            run.player = client().player;
            // As the run's own player at the join: a seeded random, and the head yaw a new
            // entity draws at random set to its yaw (the pick of a passenger reads it).
            Reflect.set(Entity.class, run.player, "random", new java.util.Random(0L));
            run.player.headYaw = run.player.yaw;
            return true;
        }
        return false;
    }

    @SuppressWarnings("unchecked")
    private static void handle(Wire w) {
        Packet<ClientPlayPacketListener> p =
                (Packet<ClientPlayPacketListener>) NetworkState.PLAY.getPacketHandler(NetworkSide.CLIENTBOUND, w.id());
        PacketByteBuf b = new PacketByteBuf(Unpooled.wrappedBuffer(w.body()));
        Harness.read(p, b);
        p.apply(Harness.net);
    }

    private static boolean useWas, attackWas;
    private static int pendingClicks;
    private static int pendingSlot = -1;
    private static int keySlot = -1;

    private static void button(KeyBinding k, boolean down, boolean was) {
        if (down != was) {
            Reflect.set(KeyBinding.class, k, "pressed", down);
            if (down) {
                Reflect.setInt(KeyBinding.class, k, "timesPressed", Reflect.getInt(KeyBinding.class, k, "timesPressed") + 1);
            }
        }
    }

    private static void call(Class<?> owner, Object target, String name) {
        try {
            java.lang.reflect.Method m = owner.getDeclaredMethod(name);
            m.setAccessible(true);
            m.invoke(target);
        } catch (java.lang.reflect.InvocationTargetException ex) {
            throw new IllegalStateException(ex.getCause());
        } catch (ReflectiveOperationException ex) {
            throw new IllegalStateException(ex);
        }
    }

    /** The key part of {@code MinecraftClient.tick} (before the look and the world tick). */
    /**
     * The real crosshair pick ({@code GameRenderer.updateTargetedEntity(1.0F)}) for a harness
     * without the combat setup: the entity it hits, or {@code null} (a block or nothing).
     */
    static EntityHitResult entityPick(Harness.Run run) {
        MinecraftClient c = client();
        if (c.getProfiler() == null) {
            Reflect.set(MinecraftClient.class, c, "profiler", net.minecraft.util.profiler.DummyProfiler.INSTANCE);
        }
        if (renderer == null) {
            renderer = Reflect.allocate(GameRenderer.class);
            Reflect.set(GameRenderer.class, renderer, "client", c);
            Reflect.set(GameRenderer.class, renderer, "camera", Reflect.get(GameRenderer.class, c.gameRenderer, "camera"));
            Reflect.set(GameRenderer.class, renderer, "firstPersonRenderer", Reflect.allocate(HeldItemRenderer.class));
            mouse = Reflect.allocate(Mouse.class);
            Reflect.set(Mouse.class, mouse, "cursorLocked", true);
        }
        Object was = c.gameRenderer;
        Reflect.set(MinecraftClient.class, c, "gameRenderer", renderer);
        try {
            renderer.updateTargetedEntity(1.0F);
        } finally {
            Reflect.set(MinecraftClient.class, c, "gameRenderer", was);
        }
        return c.crosshairTarget instanceof EntityHitResult e && c.crosshairTarget.getType() == HitResult.Type.ENTITY ? e : null;
    }

    static void keys(Harness.Run run, Scenario.Tick t) {
        MinecraftClient c = client();
        Object was = c.gameRenderer;
        Object particles = c.particleManager;
        Object mouseWas = c.mouse;
        Reflect.set(MinecraftClient.class, c, "gameRenderer", renderer);
        Reflect.set(MinecraftClient.class, c, "particleManager", SilentParticleManager.get());
        Reflect.set(MinecraftClient.class, c, "mouse", mouse);
        try {
            int delay = Reflect.getInt(MinecraftClient.class, c, "itemUseCooldown");
            if (delay > 0) {
                Reflect.setInt(MinecraftClient.class, c, "itemUseCooldown", delay - 1);
            }
            renderer.updateTargetedEntity(1.0F);
            if (pendingSlot >= 0) {
                run.player.inventory.selectedSlot = pendingSlot;
                pendingSlot = -1;
            }
            call(ClientPlayerInteractionManager.class, c.interactionManager, "syncSelectedSlot");
            // The hotbar keys of the keyboard handling (after the sync: the next sync, a click's
            // or the next tick's, sends the change).
            if (keySlot >= 0) {
                run.player.inventory.selectedSlot = keySlot;
                keySlot = -1;
            }
            boolean attack = (t.keys() & ATTACK) != 0, use = (t.keys() & USE) != 0;
            button(c.options.keyAttack, attack, attackWas);
            button(c.options.keyUse, use, useWas);
            attackWas = attack;
            useWas = use;
            for (; pendingClicks > 0; pendingClicks--) {
                KeyBinding k = c.options.keyAttack;
                Reflect.setInt(KeyBinding.class, k, "timesPressed", Reflect.getInt(KeyBinding.class, k, "timesPressed") + 1);
            }
            call(MinecraftClient.class, c, "handleInputEvents");
            int cd = Reflect.getInt(MinecraftClient.class, c, "attackCooldown");
            if (cd > 0) {
                Reflect.setInt(MinecraftClient.class, c, "attackCooldown", cd - 1);
            }
        } finally {
            Reflect.set(MinecraftClient.class, c, "gameRenderer", was);
            Reflect.set(MinecraftClient.class, c, "particleManager", particles);
            Reflect.set(MinecraftClient.class, c, "mouse", mouseWas);
        }
    }

    static void afterTick(Harness.Run run) {
        Setup s = of(run.sc);
        if (s != null && s.live != null) {
            s.live.afterTick(run);
        }
    }

    // ---- recording ----------------------------------------------------------------------------------

    static void header(Json j, Scenario sc) {
        Setup s = of(sc);
        if (s == null) {
            return;
        }
        j.key("ext").beginObject().field("combat", s.kind).field("id", ME);
        j.key("packets").beginArray();
        for (Wire w : s.spawnWires) {
            j.beginArray().value(w.id()).value(hex(w.body())).endArray();
        }
        for (Wire w : s.setup) {
            j.beginArray().value(w.id()).value(hex(w.body())).endArray();
        }
        j.endArray().endObject();
    }

    static boolean event(Json j, Scenario.Event e) {
        if (e instanceof Wire w) {
            j.field("type", "wire").field("id", w.id()).field("hex", hex(w.body()));
        } else if (e instanceof Lazy l) {
            j.field("type", "wire").field("id", l.wire.id()).field("hex", hex(l.wire.body()));
        } else if (e instanceof Respawn r) {
            j.field("type", "wire").field("id", r.wire.id()).field("hex", hex(r.wire.body()));
        } else if (e instanceof Ride r) {
            Wire w = r.wire();
            j.field("type", "wire").field("id", w.id()).field("hex", hex(w.body()));
        } else if (e instanceof Clicks k) {
            j.field("type", "clicks").field("n", k.n());
        } else if (e instanceof Hotbar h) {
            j.field("type", "hotbar").field("slot", h.slot());
            if (h.key()) {
                j.field("key", true);
            }
        } else {
            return false;
        }
        return true;
    }

    static void tickRecord(Json j, Harness.Run run, List<Packet<?>> sent) {
        if (of(run.sc) == null) {
            return;
        }
        j.key("wire").beginArray();
        for (Packet<?> p : sent) {
            PacketByteBuf b = Harness.buf();
            Integer id = NetworkState.PLAY.getPacketId(NetworkSide.SERVERBOUND, p);
            try {
                p.write(b);
            } catch (java.io.IOException ex) {
                throw new IllegalStateException(ex);
            }
            byte[] body = new byte[b.readableBytes()];
            b.getBytes(0, body);
            j.beginArray().value(id).value(hex(body)).endArray();
        }
        j.endArray();
        MinecraftClient c = client();
        PlayerEntity p = run.player;
        j.key("combat").beginObject();
        j.field("attack_cooldown", Reflect.getInt(MinecraftClient.class, c, "attackCooldown"));
        j.field("place_delay", Reflect.getInt(MinecraftClient.class, c, "itemUseCooldown"));
        j.field("slot", p.inventory.selectedSlot);
        j.field("using", p.isUsingItem());
        j.field("use_ticks", Reflect.getInt(LivingEntity.class, p, "itemUseTimeLeft"));
        j.field("swing_ticks", Reflect.getInt(LivingEntity.class, p, "lastAttackedTicks"));
        j.fieldF32("strength", p.getAttackCooldownProgress(0.5F));
        if (of(run.sc).self) {
            j.key("self").beginObject();
            j.fieldF32("health", p.getHealth()).fieldF32("max_health", p.getMaxHealth());
            j.fieldF32("absorption", p.getAbsorptionAmount()).field("air", p.getAir());
            j.endObject();
        }
        HitResult r = c.crosshairTarget;
        if (r instanceof EntityHitResult eh) {
            j.field("crosshair", eh.getEntity().getEntityId());
        } else {
            j.field("crosshair", r == null ? "none" : r.getType().name().toLowerCase());
        }
        j.key("entities").beginArray();
        for (Entity e : run.world.getEntities()) {
            if (e == p) {
                continue;
            }
            j.beginArray().value(e.getEntityId()).f64(e.getX()).f64(e.getY()).f64(e.getZ()).value(e.removed).endArray();
        }
        j.endArray();
        ItemStack held = p.getMainHandStack();
        if (!held.isEmpty()) {
            j.key("held").beginArray().value(Registry.ITEM.getRawId(held.getItem())).value(held.getCount()).value(held.getDamage()).endArray();
        }
        ItemStack off = p.getOffHandStack();
        if (!off.isEmpty()) {
            j.key("off").beginArray().value(Registry.ITEM.getRawId(off.getItem())).value(off.getCount()).value(off.getDamage()).endArray();
        }
        j.endObject();
    }

    static String hex(byte[] a) {
        StringBuilder sb = new StringBuilder(a.length * 2);
        for (byte x : a) {
            sb.append(Character.forDigit((x >> 4) & 15, 16)).append(Character.forDigit(x & 15, 16));
        }
        return sb.toString();
    }

    // ---- packets --------------------------------------------------------------------------------------

    private static Wire wire(Packet<?> p) {
        PacketByteBuf b = Harness.buf();
        try {
            p.write(b);
        } catch (java.io.IOException ex) {
            throw new IllegalStateException(ex);
        }
        return wire(p, b);
    }

    private static Wire wire(Packet<?> type, PacketByteBuf b) {
        byte[] out = new byte[b.readableBytes()];
        b.getBytes(b.readerIndex(), out);
        return new Wire(NetworkState.PLAY.getPacketId(NetworkSide.CLIENTBOUND, type), out);
    }

    private static int angle(float a) {
        return MathHelper.floor(a * 256.0F / 360.0F);
    }

    static UUID uuid(int id, boolean player) {
        return player ? new UUID(0x706c6179L, id) : new UUID(0x656e74L, id);
    }

    /** The server's packets for a target: its own spawn packet and entity data (players: the tab entry first). */
    static List<Wire> spawn(Harness.Run run, String kind, int id, double x, double y, double z, float yaw) {
        List<Wire> out = new ArrayList<>();
        Entity server;
        if (kind.equals("player")) {
            GameProfile profile = new GameProfile(uuid(id, true), "p" + id);
            PacketByteBuf b = Harness.buf();
            b.writeEnumConstant(PlayerListS2CPacket.Action.ADD_PLAYER);
            b.writeVarInt(1);
            b.writeUuid(profile.getId());
            b.writeString(profile.getName());
            b.writeVarInt(0);
            b.writeVarInt(0);
            b.writeVarInt(0);
            b.writeBoolean(false);
            out.add(wire(new PlayerListS2CPacket(), b));
            server = new OtherClientPlayerEntity(run.world, profile);
        } else if (kind.startsWith("painting") || kind.startsWith("item_frame") || kind.equals("leash_knot")) {
            // Hanging on the block at the position: "painting:motive:facing" (horizontal index),
            // "item_frame:facing" (Direction id); south unless given.
            String[] k = (kind + ":kebab:0").split(":");
            net.minecraft.util.math.BlockPos pos = new net.minecraft.util.math.BlockPos(x, y, z);
            if (k[0].equals("painting")) {
                server = new net.minecraft.entity.decoration.painting.PaintingEntity(run.world, pos,
                        net.minecraft.util.math.Direction.fromHorizontal(Integer.parseInt(k[2])),
                        Registry.PAINTING_MOTIVE.get(new Identifier(k[1])));
            } else if (k[0].equals("item_frame")) {
                int facing = kind.contains(":") ? Integer.parseInt(k[1]) : 3;
                server = new net.minecraft.entity.decoration.ItemFrameEntity(run.world, pos, net.minecraft.util.math.Direction.byId(facing));
            } else {
                server = new net.minecraft.entity.decoration.LeashKnotEntity(run.world, pos);
            }
            server.setUuid(uuid(id, false));
            server.setEntityId(id);
            out.add(wire(server.createSpawnPacket()));
            // "item_frame:facing:item": the framed item's entity data ("map": a filled map with an id).
            String[] f = kind.split(":");
            if (server instanceof net.minecraft.entity.decoration.ItemFrameEntity frame && f.length > 2) {
                ItemStack framed = stack(f[2].equals("map") ? "filled_map" : f[2], 1);
                if (f[2].equals("map")) {
                    framed.getOrCreateTag().putInt("map", 3);
                }
                frame.getDataTracker().set(frameItemData(), framed);
                out.add(wire(new EntityTrackerUpdateS2CPacket(id, server.getDataTracker(), true)));
            }
            return out;
        } else {
            String state = kind.contains("@") ? kind.substring(kind.indexOf('@') + 1) : "";
            EntityType<?> type = Registry.ENTITY_TYPE.get(new Identifier(kind.contains("@") ? kind.substring(0, kind.indexOf('@')) : kind));
            server = type.create(run.world);
            server.setUuid(uuid(id, false));
            // A mob that is not fresh: the state its entity data carries.
            switch (state) {
                case "sheared" -> ((net.minecraft.entity.passive.SheepEntity) server).setSheared(true);
                case "red" -> ((net.minecraft.entity.passive.SheepEntity) server).setColor(net.minecraft.util.DyeColor.RED);
                case "baby" -> ((net.minecraft.entity.passive.PassiveEntity) server).setBreedingAge(-24000);
                case "saddled" -> ((net.minecraft.entity.passive.PigEntity) server).saddle(null);
                case "tamed" -> ((net.minecraft.entity.passive.WolfEntity) server).setTamed(true);
                // A shulker on its block, attached below, its lid open by the peek amount.
                case "peek0", "peek30", "peek100" -> shulkerData(server, new net.minecraft.util.math.BlockPos(x, y, z),
                        Integer.parseInt(state.substring(4)));
                default -> {
                }
            }
        }
        server.setEntityId(id);
        server.refreshPositionAndAngles(x, y, z, yaw, 0.0F);
        server.setHeadYaw(yaw);
        out.add(wire(server instanceof OtherClientPlayerEntity p ? new PlayerSpawnS2CPacket(p) : server.createSpawnPacket()));
        out.add(wire(new EntityTrackerUpdateS2CPacket(id, server.getDataTracker(), true)));
        return out;
    }

    @SuppressWarnings("unchecked")
    private static net.minecraft.entity.data.TrackedData<ItemStack> frameItemData() {
        return (net.minecraft.entity.data.TrackedData<ItemStack>) Reflect.get(net.minecraft.entity.decoration.ItemFrameEntity.class,
                null, "ITEM_STACK");
    }

    /** A shulker's attached block, face (down) and peek amount, set in its entity data. */
    @SuppressWarnings("unchecked")
    private static void shulkerData(Entity shulker, net.minecraft.util.math.BlockPos at, int peek) {
        Class<?> c = net.minecraft.entity.mob.ShulkerEntity.class;
        shulker.getDataTracker().set((net.minecraft.entity.data.TrackedData<java.util.Optional<net.minecraft.util.math.BlockPos>>)
                Reflect.get(c, null, "ATTACHED_BLOCK"), java.util.Optional.of(at));
        shulker.getDataTracker().set((net.minecraft.entity.data.TrackedData<Byte>) Reflect.get(c, null, "PEEK_AMOUNT"), (byte) peek);
    }

    static Wire teleport(int id, double x, double y, double z, float yaw, boolean onGround) {
        PacketByteBuf b = Harness.buf();
        b.writeVarInt(id);
        b.writeDouble(x);
        b.writeDouble(y);
        b.writeDouble(z);
        b.writeByte(angle(yaw));
        b.writeByte(0);
        b.writeBoolean(onGround);
        return wire(new net.minecraft.network.packet.s2c.play.EntityPositionS2CPacket(), b);
    }

    static Wire relMove(int id, int dx, int dy, int dz, boolean onGround) {
        PacketByteBuf b = Harness.buf();
        b.writeVarInt(id);
        b.writeShort(dx);
        b.writeShort(dy);
        b.writeShort(dz);
        b.writeBoolean(onGround);
        return wire(new net.minecraft.network.packet.s2c.play.EntityS2CPacket.MoveRelative(), b);
    }

    static Wire destroy(int id) {
        PacketByteBuf b = Harness.buf();
        b.writeVarInt(1);
        b.writeVarInt(id);
        return wire(new net.minecraft.network.packet.s2c.play.EntitiesDestroyS2CPacket(), b);
    }

    /** A byte entry of our entity data: index 0 the flags, 7 the living flags. */
    static Wire selfByte(int index, int value) {
        PacketByteBuf b = Harness.buf();
        b.writeVarInt(ME);
        b.writeByte(index);
        b.writeVarInt(0);
        b.writeByte(value);
        b.writeByte(0xff);
        return wire(new EntityTrackerUpdateS2CPacket(), b);
    }

    /** A float entry of our entity data: index 14 the absorption. */
    static Wire selfFloat(int index, float value) {
        PacketByteBuf b = Harness.buf();
        b.writeVarInt(ME);
        b.writeByte(index);
        b.writeVarInt(2);
        b.writeFloat(value);
        b.writeByte(0xff);
        return wire(new EntityTrackerUpdateS2CPacket(), b);
    }

    /** An integer entry of our entity data: index 1 the air. */
    static Wire selfVarInt(int index, int value) {
        PacketByteBuf b = Harness.buf();
        b.writeVarInt(ME);
        b.writeByte(index);
        b.writeVarInt(1);
        b.writeVarInt(value);
        b.writeByte(0xff);
        return wire(new EntityTrackerUpdateS2CPacket(), b);
    }

    /** The server's item cooldown ({@code CooldownUpdateS2CPacket}: raw item id, ticks; 0 removes it). */
    static Wire cooldown(Item item, int ticks) {
        PacketByteBuf b = Harness.buf();
        b.writeVarInt(Registry.ITEM.getRawId(item));
        b.writeVarInt(ticks);
        return wire(new net.minecraft.network.packet.s2c.play.CooldownUpdateS2CPacket(), b);
    }

    static Wire cooldown(String item, int ticks) {
        return cooldown(Registry.ITEM.get(new Identifier(item)), ticks);
    }

    /** The entity animation packet: action 2 is our wake-up. */
    static Wire animation(int action) {
        PacketByteBuf b = Harness.buf();
        b.writeVarInt(ME);
        b.writeByte(action);
        return wire(new net.minecraft.network.packet.s2c.play.EntityAnimationS2CPacket(), b);
    }

    static Wire velocity(int x, int y, int z) {
        PacketByteBuf b = Harness.buf();
        b.writeVarInt(ME);
        b.writeShort(x);
        b.writeShort(y);
        b.writeShort(z);
        return wire(new net.minecraft.network.packet.s2c.play.EntityVelocityUpdateS2CPacket(), b);
    }

    static Wire status(int id, int status) {
        PacketByteBuf b = Harness.buf();
        b.writeInt(id);
        b.writeByte(status);
        return wire(new net.minecraft.network.packet.s2c.play.EntityStatusS2CPacket(), b);
    }

    static Wire health(float health, int food, float saturation) {
        PacketByteBuf b = Harness.buf();
        b.writeFloat(health);
        b.writeVarInt(food);
        b.writeFloat(saturation);
        return wire(new net.minecraft.network.packet.s2c.play.HealthUpdateS2CPacket(), b);
    }

    /** The server's stack after a finished use: one less, a potion's bottle, a milk bucket's or a stew's container. */
    static ItemStack finished(ItemStack used) {
        ItemStack after = used.copy();
        after.decrement(1);
        if (after.isEmpty()) {
            String id = Registry.ITEM.getId(used.getItem()).getPath();
            switch (id) {
                case "potion" -> {
                    return stack("glass_bottle", 1);
                }
                case "milk_bucket" -> {
                    return stack("bucket", 1);
                }
                case "mushroom_stew", "rabbit_stew", "beetroot_soup", "suspicious_stew" -> {
                    return stack("bowl", 1);
                }
                case "honey_bottle" -> {
                    return stack("glass_bottle", 1);
                }
                default -> {
                }
            }
        }
        return after;
    }

    /** The server sets our held slot. */
    static Wire heldSlot(int slot) {
        PacketByteBuf b = Harness.buf();
        b.writeByte(slot);
        return wire(new net.minecraft.network.packet.s2c.play.UpdateSelectedSlotS2CPacket(), b);
    }

    /** A slot of our inventory window (36 + n = hotbar n). */
    static Wire slot(int slot, ItemStack stack) {
        PacketByteBuf b = Harness.buf();
        b.writeByte(0);
        b.writeShort(slot);
        b.writeItemStack(stack);
        return wire(new net.minecraft.network.packet.s2c.play.ScreenHandlerSlotUpdateS2CPacket(), b);
    }

    /** The server's attack speed attribute for a held stack (base 4.0, its main-hand modifiers). */
    static Wire attackSpeed(ItemStack held) {
        PacketByteBuf b = Harness.buf();
        b.writeVarInt(ME);
        b.writeInt(1);
        b.writeIdentifier(Registry.ATTRIBUTE.getId(EntityAttributes.GENERIC_ATTACK_SPEED));
        b.writeDouble(4.0);
        List<EntityAttributeModifier> mods = new ArrayList<>(held.isEmpty() ? List.of()
                : held.getAttributeModifiers(EquipmentSlot.MAINHAND).get(EntityAttributes.GENERIC_ATTACK_SPEED));
        b.writeVarInt(mods.size());
        for (EntityAttributeModifier m : mods) {
            b.writeUuid(m.getId());
            b.writeDouble(m.getValue());
            b.writeByte(m.getOperation().getId());
        }
        return wire(new net.minecraft.network.packet.s2c.play.EntityAttributesS2CPacket(), b);
    }

    /** The server's movement speed attribute for us: a base and one multiplying modifier (a potion's). */
    static Wire movementSpeed(double base, double multiply) {
        return attribute(EntityAttributes.GENERIC_MOVEMENT_SPEED, base, multiply);
    }

    static Wire maxHealth(double base, double multiply) {
        return attribute(EntityAttributes.GENERIC_MAX_HEALTH, base, multiply);
    }

    private static Wire attribute(net.minecraft.entity.attribute.EntityAttribute a, double base, double multiply) {
        PacketByteBuf b = Harness.buf();
        b.writeVarInt(ME);
        b.writeInt(1);
        b.writeIdentifier(Registry.ATTRIBUTE.getId(a));
        b.writeDouble(base);
        b.writeVarInt(1);
        b.writeUuid(UUID.fromString("91aeaa56-376b-4498-935b-2f7f68070635"));
        b.writeDouble(multiply);
        b.writeByte(EntityAttributeModifier.Operation.MULTIPLY_TOTAL.getId());
        return wire(new net.minecraft.network.packet.s2c.play.EntityAttributesS2CPacket(), b);
    }

    /** The server's absolute position for us ({@code PlayerPositionLookS2CPacket}, no relative flags). */
    static Wire position(Harness.Run run, double x, double y, double z, float yaw, float pitch) {
        PacketByteBuf b = Harness.buf();
        b.writeDouble(x);
        b.writeDouble(y);
        b.writeDouble(z);
        b.writeFloat(yaw);
        b.writeFloat(pitch);
        b.writeByte(0);
        b.writeVarInt(run.teleportId++);
        return wire(new net.minecraft.network.packet.s2c.play.PlayerPositionLookS2CPacket(), b);
    }

    /** A stack by item name, with enchantments as (name, level) pairs. */
    static ItemStack stack(String item, int count, Object... ench) {
        Harness.init();
        ItemStack s = new ItemStack(Registry.ITEM.get(new Identifier(item)), count);
        for (int i = 0; i + 1 < ench.length; i += 2) {
            Enchantment e = Registry.ENCHANTMENT.get(new Identifier((String) ench[i]));
            s.addEnchantment(e, (Integer) ench[i + 1]);
        }
        return s;
    }

    // ---- the live part ------------------------------------------------------------------------------

    static final class Live {
        private final long seed;
        private Rng rng;
        private List<Scenario.Tick> base;
        double aimJitter = 3.0;
        final List<Integer> followers = new ArrayList<>();
        final List<Integer> solid = new ArrayList<>();
        int aimAt = -1;
        double followChance, teleportChance, flagsChance, velocityChance, switchChance, resyncChance, serverUseChance;
        int slots = 1;
        int finishMin = -1, finishMax = -1;
        int healthDelay;
        /**
         * A finish as a Paper server sends it (lab trace): status 9 alone, then on the next tick
         * the decremented stack's set_slot, followed by the living flags of a use the client restarted meanwhile.
         */
        boolean splitFinish;
        /** The server's cooldown of the finished item after its finish (chorus fruit: 20), 0: none. */
        int finishCooldown;
        /**
         * The server's own cooldown of a thrown ender pearl, the tick after the client started one
         * (the server's {@code EnderPearlItem.use} sets it again when the use packet arrives).
         */
        boolean echoPearlCooldown;
        private boolean pearlCooling;
        private int slotAt = -1;
        private ItemStack slotAfter;
        private int slotIndex;
        /** The hand of the use in progress (its finish answers for that hand's slot). */
        private boolean useOff;
        private int finishAt = -1, healthAt = -1;
        private boolean wasUsing;
        private ItemStack lastHeld;
        private int lastSlot;
        private int serverFlags;
        private final List<int[]> flagChanges = new ArrayList<>();
        private final Map<Integer, double[]> serverPos = new HashMap<>();
        private Item serverHeldItem;

        Live(long seed) {
            this.seed = seed;
            this.rng = new Rng(seed);
        }

        void start(Harness.Run run) {
            if (base == null) {
                base = new ArrayList<>(run.sc.ticks);
            }
            for (int i = 0; i < base.size(); i++) {
                run.sc.ticks.set(i, base.get(i));
            }
            rng = new Rng(seed);
            wasUsing = false;
            ItemStack h = run.player.getMainHandStack();
            lastHeld = h.copy();
            lastSlot = run.player.inventory.selectedSlot;
            finishAt = -1;
            healthAt = -1;
            pearlCooling = false;
            serverFlags = 0;
            flagChanges.clear();
            serverPos.clear();
            for (Entity e : run.world.getEntities()) {
                serverPos.put(e.getEntityId(), new double[] {e.getX(), e.getY(), e.getZ()});
            }
            serverHeldItem = h.getItem();
        }

        void afterTick(Harness.Run run) {
            int next = run.tick;
            if (next >= run.sc.ticks.size()) {
                return;
            }
            Scenario.Tick t = base.get(next);
            List<Scenario.Event> events = new ArrayList<>(t.events());
            PlayerEntity p = run.player;
            double yr = p.yaw * Math.PI / 180.0;
            for (int id : followers) {
                double[] sp = serverPos.get(id);
                if (sp == null || run.world.getEntityById(id) == null) {
                    continue;
                }
                if (rng.chance(teleportChance)) {
                    double ahead = 1.2 + rng.nextDouble() * 2.4, side = (rng.nextDouble() - 0.5) * 1.6;
                    double fx = -Math.sin(yr), fz = Math.cos(yr);
                    double x = p.getX() + fx * ahead - fz * side, z = p.getZ() + fz * ahead + fx * side;
                    events.add(teleport(id, x, sp[1], z, p.yaw + 180.0F, true));
                    sp[0] = x;
                    sp[2] = z;
                } else if (rng.chance(followChance)) {
                    double ahead = 1.4 + rng.nextDouble() * 2.0;
                    double tx = p.getX() - Math.sin(yr) * ahead, tz = p.getZ() + Math.cos(yr) * ahead;
                    long ox = (long) (sp[0] * 4096.0), oz = (long) (sp[2] * 4096.0);
                    double nx = sp[0] + (tx - sp[0]) * (0.3 + rng.nextDouble() * 0.5);
                    double nz = sp[2] + (tz - sp[2]) * (0.3 + rng.nextDouble() * 0.5);
                    int dx = clampShort((long) (nx * 4096.0) - ox), dz = clampShort((long) (nz * 4096.0) - oz);
                    events.add(relMove(id, dx, 0, dz, true));
                    sp[0] = (ox + dx) / 4096.0;
                    sp[2] = (oz + dz) / 4096.0;
                }
            }
            for (int id : solid) {
                Entity e = run.world.getEntityById(id);
                if (e != null && !e.removed && e.distanceTo(p) < 2.4) {
                    events.add(destroy(id));
                }
            }
            ItemStack held = p.getMainHandStack();
            int sel = p.inventory.selectedSlot;
            if (sel == lastSlot && !ItemStack.areEqual(held, lastHeld)) {
                events.add(slot(36 + sel, held));
            }
            lastHeld = held.copy();
            lastSlot = sel;
            if (held.getItem() != serverHeldItem) {
                serverHeldItem = held.getItem();
                events.add(attackSpeed(held.copy()));
            }
            if (rng.chance(flagsChance)) {
                events.add(selfByte(0, rng.chance(0.5) ? 0x08 : 0));
            }
            if (rng.chance(velocityChance)) {
                events.add(velocity(rng.range(-3000, 3000), rng.range(0, 3200), rng.range(-3000, 3000)));
            }
            if (slots > 1 && rng.chance(switchChance)) {
                events.add(new Hotbar(rng.nextInt(slots)));
            }
            boolean using = p.isUsingItem();
            if (using) {
                useOff = p.getActiveHand() == net.minecraft.util.Hand.OFF_HAND;
            }
            if (slotAt == next) {
                // The split finish's second half: the set_slot, then the restarted use's flags.
                slotAt = -1;
                events.add(slot(slotIndex, slotAfter));
                if (using) {
                    serverFlags = 1;
                    events.add(selfByte(7, 1));
                }
                flagChanges.clear();
            }
            if (using != wasUsing) {
                flagChanges.add(new int[] {next + rng.nextInt(3), using ? 1 : 0});
            }
            if (rng.chance(serverUseChance)) {
                flagChanges.add(new int[] {next, serverFlags == 0 ? 1 : 0});
            }
            if (using && !wasUsing) {
                finishAt = finishMin < 0 ? -1 : run.tick + finishMin + rng.nextInt(finishMax - finishMin + 1);
            }
            wasUsing = using;
            if (finishAt >= 0 && next + 1 == finishAt) {
                finishAt = -1;
                events.add(status(ME, 9));
                serverFlags = 0;
                flagChanges.clear();
                ItemStack used = useOff ? p.getOffHandStack() : held;
                int usedSlot = useOff ? 45 : 36 + sel;
                ItemStack after = finished(used);
                if (splitFinish) {
                    slotAt = next + 1;
                    slotAfter = after;
                    slotIndex = usedSlot;
                } else {
                    events.add(selfByte(7, 0));
                    events.add(slot(usedSlot, after));
                }
                if (finishCooldown > 0) {
                    events.add(cooldown(used.getItem(), finishCooldown));
                }
                if (used.getItem().isFood()) {
                    if (healthDelay == 0) {
                        events.add(healthEcho());
                    } else {
                        healthAt = next + healthDelay;
                    }
                }
            } else {
                for (int k = 0; k < flagChanges.size(); k++) {
                    int[] f = flagChanges.get(k);
                    if (f[0] <= next) {
                        if (f[1] != serverFlags) {
                            serverFlags = f[1];
                            events.add(selfByte(7, serverFlags));
                        }
                        flagChanges.remove(k--);
                    }
                }
                if (using && rng.chance(resyncChance)) {
                    events.add(slot(36 + sel, held));
                }
            }
            if (healthAt == next) {
                healthAt = -1;
                events.add(healthEcho());
            }
            boolean pearl = p.getItemCooldownManager().isCoolingDown(net.minecraft.item.Items.ENDER_PEARL);
            if (echoPearlCooldown && pearl && !pearlCooling) {
                events.add(cooldown(net.minecraft.item.Items.ENDER_PEARL, 20));
            }
            pearlCooling = pearl;
            float yaw = t.yaw(), pitch = t.pitch();
            Entity target = aimAt < 0 ? null : run.world.getEntityById(aimAt);
            if (target != null) {
                double ex = p.getX(), ey = p.getEyeY(), ez = p.getZ();
                double tx = target.getX(), ty = target.getY() + target.getHeight() * (0.2 + rng.nextDouble() * 0.6), tz = target.getZ();
                double dx = tx - ex, dy = ty - ey, dz = tz - ez;
                double h = Math.sqrt(dx * dx + dz * dz);
                yaw = (float) (Math.atan2(dz, dx) * 180.0 / Math.PI) - 90.0F + (float) ((rng.nextDouble() - 0.5) * 2 * aimJitter);
                pitch = (float) (-(Math.atan2(dy, h) * 180.0 / Math.PI)) + (float) ((rng.nextDouble() - 0.5) * 2 * aimJitter);
                pitch = Math.max(-90.0F, Math.min(90.0F, pitch));
                yaw = Math.round(yaw * 100.0F) / 100.0F;
                pitch = Math.round(pitch * 100.0F) / 100.0F;
            }
            run.sc.ticks.set(next, new Scenario.Tick(t.keys(), yaw, pitch, events));
        }

        private static Lazy healthEcho() {
            return new Lazy(r -> health(r.player.getHealth(), r.player.getHungerManager().getFoodLevel(),
                    r.player.getHungerManager().getSaturationLevel()));
        }

        private static int clampShort(long v) {
            return (int) Math.max(-32768, Math.min(32767, v));
        }
    }

    // ---- cases ---------------------------------------------------------------------------------------

    private static Scenario flat(String name, float yaw) {
        Scenario sc = new Scenario(name).spawn(0.5, 64, 0.5, yaw, 20.0F);
        sc.fill(-24, 63, -24, 24, 63, 24, 1, 0);
        sc.onGround = true;
        return sc;
    }

    private static Setup setupOf(Scenario sc, String kind) {
        Setup s = new Setup();
        s.kind = kind;
        sc.versionSetup = s;
        return s;
    }

    private static void spawnAtSetup(Scenario sc, String kind, int id, double x, double y, double z, float yaw) {
        ((Setup) sc.versionSetup).spawns.add(new Object[] {kind, id, x, y, z, yaw});
    }

    private static void hold(Setup s, ItemStack slot0, ItemStack slot1) {
        if (slot0 != null) {
            s.setup.add(slot(36, slot0));
        }
        if (slot1 != null) {
            s.setup.add(slot(37, slot1));
        }
        s.setup.add(attackSpeed(slot0 == null ? ItemStack.EMPTY : slot0));
    }

    private static final String[] TARGETS = {"player", "player", "player", "zombie", "pig", "boat", "minecart", "armor_stand",
            "end_crystal"};

    private static ItemStack attackItem(Rng rng) {
        return switch (rng.nextInt(10)) {
            case 0 -> null;
            case 1 -> stack("wooden_sword", 1);
            case 2 -> stack("diamond_sword", 1);
            case 3 -> stack("diamond_sword", 1, "knockback", 1);
            case 4 -> stack("diamond_sword", 1, "knockback", 2);
            case 5 -> stack("stick", 1, "knockback", 1);
            case 6 -> stack("diamond_sword", 1, "sharpness", 1 + rng.nextInt(5));
            case 7 -> stack("golden_axe", 1, "knockback", 1, "sharpness", 2);
            case 8 -> stack("diamond_axe", 1);
            default -> stack("cobblestone", 16);
        };
    }

    static Scenario attackFuzz(long seed, int index, int ticks) {
        Rng rng = new Rng(seed * 1_000_003L + index ^ 0x61747461636bL);
        float yaw = (float) (rng.nextInt(16) * 22.5);
        Scenario sc = flat("attack_s" + seed + "_" + index, yaw);
        if (rng.chance(0.25)) {
            sc.mode(Scenario.GameMode.CREATIVE);
        }
        Setup s = setupOf(sc, "attack");
        Live live = new Live(rng.nextLong());
        s.live = live;
        double yr = yaw * Math.PI / 180.0;
        double fx = -Math.sin(yr), fz = Math.cos(yr);
        int n = 1 + rng.nextInt(3);
        for (int k = 0; k < n; k++) {
            int id = 100 + k;
            String kind = TARGETS[rng.nextInt(TARGETS.length)];
            double ahead = 1.6 + rng.nextDouble() * 2.0, side = (rng.nextDouble() - 0.5) * 1.6;
            spawnAtSetup(sc, kind, id, 0.5 + fx * ahead - fz * side, 64.0, 0.5 + fz * ahead + fx * side, yaw + 180.0F);
            if (kind.equals("boat") || kind.equals("minecart")) {
                live.solid.add(id);
            } else if (!kind.equals("end_crystal") && rng.chance(0.7)) {
                live.followers.add(id);
            }
            if (k == 0) {
                live.aimAt = id;
            }
        }
        live.followChance = 0.5;
        live.teleportChance = 0.08;
        live.flagsChance = 0.04;
        live.velocityChance = 0.03;
        live.aimJitter = rng.chance(0.3) ? 12.0 : 3.0;
        ItemStack held = attackItem(rng);
        ItemStack other = null;
        if (rng.chance(0.4)) {
            live.slots = 2;
            live.switchChance = 0.04;
            other = attackItem(rng);
        }
        hold(s, held, other);
        boolean sprintKey = rng.chance(0.6);
        int move = FORWARD | (sprintKey ? SPRINT : 0);
        boolean attackHeld = false;
        int holdLeft = 0;
        double clickRate = rng.chance(0.5) ? 0.35 : 0.12;
        for (int i = 0; i < ticks; i++) {
            int keys;
            if (!sprintKey && i < 4) {
                keys = (i == 1) ? 0 : FORWARD;
            } else if (rng.chance(0.08)) {
                keys = rng.chance(0.5) ? 0 : (BACK | (rng.chance(0.5) ? LEFT : RIGHT));
            } else {
                keys = move;
                if (rng.chance(0.15)) {
                    keys |= rng.chance(0.5) ? LEFT : RIGHT;
                }
                if (rng.chance(0.08)) {
                    keys |= JUMP;
                }
                if (rng.chance(0.03)) {
                    keys |= SNEAK;
                }
            }
            if (holdLeft > 0) {
                holdLeft--;
            } else {
                attackHeld = rng.chance(clickRate);
                holdLeft = attackHeld ? rng.nextInt(3) : rng.nextInt(4);
            }
            if (attackHeld) {
                keys |= ATTACK;
            }
            sc.ticks.add(new Scenario.Tick(keys, yaw, 20.0F, List.of()));
        }
        return sc;
    }

    private static ItemStack useItem(Rng rng) {
        return switch (rng.nextInt(10)) {
            case 0 -> stack("cooked_beef", 5);
            case 1 -> stack("golden_apple", 3);
            case 2 -> stack("enchanted_golden_apple", 2);
            case 3 -> stack("potion", 1);
            case 4 -> stack("milk_bucket", 1);
            case 5 -> stack("shield", 1);
            case 6 -> stack("bow", 1);
            case 7 -> stack("snowball", 16);
            case 8 -> stack("diamond_sword", 1);
            default -> stack("apple", 4);
        };
    }

    static Scenario useFuzz(long seed, int index, int ticks) {
        Rng rng = new Rng(seed * 1_000_003L + index ^ 0x75736520L);
        float yaw = (float) (rng.nextInt(16) * 22.5);
        Scenario sc = flat("use_s" + seed + "_" + index, yaw);
        sc.pitch = 10.0F;
        if (rng.chance(0.15)) {
            sc.mode(Scenario.GameMode.CREATIVE);
        }
        Setup s = setupOf(sc, "use");
        Live live = new Live(rng.nextLong());
        s.live = live;
        live.slots = 2;
        hold(s, useItem(rng), useItem(rng));
        if (rng.chance(0.8)) {
            s.setup.add(slot(9, stack("arrow", 16)));
        }
        s.setup.add(health(20.0F, rng.chance(0.7) ? 6 + rng.nextInt(13) : 20, 0.0F));
        live.switchChance = 0.02;
        live.resyncChance = 0.02;
        live.flagsChance = 0.02;
        live.velocityChance = 0.02;
        live.serverUseChance = rng.chance(0.3) ? 0.03 : 0.0;
        live.finishMin = 30;
        live.finishMax = 36;
        if (rng.chance(0.2)) {
            live.finishMin = -1;
        }
        if (rng.chance(0.3)) {
            double yr = yaw * Math.PI / 180.0;
            spawnAtSetup(sc, "player", 100, 0.5 - Math.sin(yr) * 2.5, 64.0, 0.5 + Math.cos(yr) * 2.5, yaw + 180.0F);
            live.followers.add(100);
            live.followChance = 0.4;
            live.aimAt = 100;
        }
        boolean sprintKey = rng.chance(0.5);
        int useLeft = 0, gap = rng.nextInt(6);
        for (int i = 0; i < ticks; i++) {
            int keys = 0;
            if (rng.chance(0.7)) {
                keys = FORWARD | (sprintKey ? SPRINT : 0);
                if (rng.chance(0.1)) {
                    keys |= JUMP;
                }
                if (rng.chance(0.1)) {
                    keys |= rng.chance(0.5) ? LEFT : RIGHT;
                }
            } else if (rng.chance(0.3)) {
                keys = BACK;
            }
            if (useLeft > 0) {
                useLeft--;
                keys |= USE;
            } else if (gap > 0) {
                gap--;
            } else {
                useLeft = rng.chance(0.5) ? 34 + rng.nextInt(8) : 1 + rng.nextInt(25);
                gap = rng.nextInt(8);
                keys |= USE;
            }
            if (rng.chance(0.05)) {
                keys |= ATTACK;
            }
            sc.ticks.add(new Scenario.Tick(keys, yaw, sc.pitch, List.of()));
        }
        return sc;
    }

    private static Scenario attackCase(String name, String target, ItemStack held, Scenario.GameMode mode, boolean sprintKey,
            int attackTick, int again, String desc) {
        Scenario sc = flat(name, 0.0F).desc(desc);
        sc.mode(mode);
        if (mode == Scenario.GameMode.SPECTATOR) {
            sc.flying(true);
        }
        Setup s = setupOf(sc, "attack");
        spawnAtSetup(sc, target, 100, 0.5, 64.0, 3.3, 180.0F);
        hold(s, held, null);
        for (int i = 0; i < 30; i++) {
            int keys = sprintKey ? FORWARD | SPRINT : (i == 1 ? 0 : FORWARD);
            if (i == attackTick || i == attackTick + again) {
                keys |= ATTACK;
            }
            sc.ticks.add(new Scenario.Tick(keys, 0.0F, 25.0F, List.of()));
        }
        return sc;
    }

    static List<Scenario> attackCases() {
        List<Scenario> out = new ArrayList<>();
        Scenario.GameMode sv = Scenario.GameMode.SURVIVAL, cr = Scenario.GameMode.CREATIVE;
        out.add(attackCase("attack_player_sprint_key", "player", null, sv, true, 8, 14,
                "sprint key held, full strength: the hit slows to 0.6, the sprint restarts in the same tick"));
        out.add(attackCase("attack_player_weak", "player", stack("diamond_sword", 1), sv, true, 3, 3,
                "a sword attack below full strength: no sprint knockback, no slow-down"));
        out.add(attackCase("attack_player_double_tap", "player", null, sv, false, 8, 14,
                "sprint by double tap: the hit ends the sprint (stop_sprinting)"));
        out.add(attackCase("attack_zombie_sprint", "zombie", null, sv, true, 8, 14, "a mob is not hurt on the client"));
        out.add(attackCase("attack_player_knockback_walk", "player", stack("diamond_sword", 1, "knockback", 1), sv, false, 1, 20,
                "knockback I while walking, strength low and full"));
        out.add(attackCase("attack_boat_sprint", "boat", null, sv, true, 6, 14, "a boat is hurt on the client"));
        out.add(attackCase("attack_minecart_sprint", "minecart", null, sv, true, 6, 14, "a minecart is hurt on the client"));
        out.add(attackCase("attack_crystal_sprint", "end_crystal", null, sv, true, 6, 14, "an end crystal is hurt on the client"));
        out.add(attackCase("attack_armor_stand_sprint", "armor_stand", null, sv, true, 6, 14, "an armor stand is not"));
        out.add(attackCase("attack_painting_sprint", "painting", null, sv, true, 6, 14,
                "a painting takes the hit in handleAttack: no slow-down"));
        out.add(attackCase("attack_painting_pool_north", "painting:pool:2", null, sv, true, 6, 14, "a 2x1 painting facing the player"));
        out.add(attackCase("attack_painting_pointer", "painting:pointer:0", null, sv, true, 6, 14, "a 4x4 painting"));
        out.add(attackCase("attack_item_frame_sprint", "item_frame", null, sv, true, 6, 14, "an item frame takes the hit"));
        out.add(attackCase("attack_item_frame_up", "item_frame:1", null, sv, true, 6, 14, "an item frame lying on the floor (facing up)"));
        out.add(attackCase("attack_leash_knot_sprint", "leash_knot", null, sv, true, 6, 14, "a leash knot too"));
        out.add(attackCase("attack_player_creative", "player", stack("diamond_sword", 1), cr, true, 8, 14, "creative"));
        out.add(attackCase("attack_player_axe", "player", stack("diamond_axe", 1), sv, true, 8, 16, "an axe (attack speed 1.0)"));
        out.add(attackCase("attack_player_spectator", "player", null, Scenario.GameMode.SPECTATOR, true, 5, 12,
                "spectator: the attack packet only"));
        out.add(clicksCase("attack_player_clicks", sv,
                "queued clicks: several attacks in one tick on one pick (each resets the cooldown), the miss delay inside a tick"));
        out.add(clicksCase("attack_player_clicks_creative", cr, "queued clicks in creative: a miss has no delay"));
        return out;
    }

    /**
     * Queued clicks ({@link Clicks}) at a player 3.3 blocks ahead: a sprint hit of three clicks, two
     * more with the button held, misses at the sky (one swing, the delay holding back the rest; held,
     * it lasts into the next ticks; released, it ends with the tick), a yaw turn away (1.9+ picks with
     * the turned yaw: a miss).
     */
    private static Scenario clicksCase(String name, Scenario.GameMode mode, String desc) {
        Scenario sc = flat(name, 0.0F).desc(desc);
        sc.mode(mode);
        Setup s = setupOf(sc, "attack");
        spawnAtSetup(sc, "player", 100, 0.5, 64.0, 3.3, 180.0F);
        hold(s, null, null);
        // tick -> {clicks, attack held, yaw, pitch}
        int[][] plan = {
            {3, 3, 0, 0, 25}, {4, 2, 1, 0, 25}, {6, 3, 0, 0, -60}, {7, 2, 1, 0, -60}, {8, 1, 1, 0, -60},
            {9, 2, 0, 0, 25}, {10, 2, 0, 0, 25}, {12, 2, 0, 30, 25}, {13, 1, 0, 30, 25}, {14, 0, 0, 0, 25},
            {15, 4, 0, 0, 25},
        };
        for (int i = 0; i < 20; i++) {
            int keys = i < 6 ? FORWARD | SPRINT : 0;
            float yaw = 0.0F, pitch = 25.0F;
            List<Scenario.Event> events = List.of();
            for (int[] p : plan) {
                if (p[0] == i) {
                    if (p[1] > 0) {
                        events = List.of(new Clicks(p[1]));
                    }
                    if (p[2] != 0) {
                        keys |= ATTACK;
                    }
                    yaw = p[3];
                    pitch = p[4];
                }
            }
            sc.ticks.add(new Scenario.Tick(keys, yaw, pitch, events));
        }
        return sc;
    }

    /**
     * A right click on a target 1.5 blocks ahead, cooked beef in the main hand and hungry: what
     * the entity's client-side interact returns decides whether the item use follows.
     */
    private static Scenario interactCase(String name, String target, boolean sneak, String desc) {
        Scenario sc = flat(name, 0.0F).desc(desc);
        Setup s = setupOf(sc, "attack");
        spawnAtSetup(sc, target, 100, 0.5, 64.0, 2.0, 180.0F);
        hold(s, stack("cooked_beef", 5), null);
        s.setup.add(health(20.0F, 10, 0.0F));
        for (int i = 0; i < 16; i++) {
            int keys = (i >= 5 && i < 8 ? USE : 0) | (sneak ? SNEAK : 0);
            sc.ticks.add(new Scenario.Tick(keys, 0.0F, 30.0F, List.of()));
        }
        return sc;
    }

    /**
     * A right click with {@code held} (5 of it, or 1 when it does not stack) on a fresh mob
     * 1.5 blocks ahead (adult, default entity data): the mob's own interaction or the item's use
     * on it, and whether the item's use in the air follows.
     */
    private static Scenario mobCase(String name, String target, ItemStack held, String desc) {
        Scenario sc = flat(name, 0.0F).desc(desc);
        Setup s = setupOf(sc, "attack");
        spawnAtSetup(sc, target, 100, 0.5, 64.0, 2.0, 180.0F);
        hold(s, held, null);
        s.setup.add(health(20.0F, 10, 0.0F));
        for (int i = 0; i < 16; i++) {
            sc.ticks.add(new Scenario.Tick(i >= 5 && i < 8 ? USE : 0, 0.0F, 30.0F, List.of()));
        }
        return sc;
    }

    /**
     * An attack straight ahead (pitch 0) at a chicken 1.5 blocks away, low enough that only eyes
     * at 0.4 see it: the fall-flying flag or a crawl under a one-block gap (FALL_FLYING / SWIMMING pose).
     */
    private static Scenario eyeCase(String name, boolean glide, boolean crawl, String desc) {
        Scenario sc = flat(name, 0.0F).desc(desc);
        if (crawl) {
            // A one-block gap: neither the standing nor the crouching box fits (swimming pose).
            sc.fill(-2, 65, -2, 2, 65, 4, 1, 0);
        }
        Setup s = setupOf(sc, "attack");
        spawnAtSetup(sc, "chicken", 100, 0.5, 64.0, 2.0, 180.0F);
        if (glide) {
            s.setup.add(slot(6, stack("elytra", 1)));
            // The server's entity flags with the fall-flying bit (it judged a glide start).
            s.setup.add(selfByte(0, 0x80));
        }
        for (int i = 0; i < 12; i++) {
            sc.ticks.add(new Scenario.Tick(i == 5 || i == 9 ? ATTACK : 0, 0.0F, 0.0F, List.of()));
        }
        return sc;
    }

    static List<Scenario> mobCases() {
        List<Scenario> out = new ArrayList<>();
        out.add(mobCase("mob_lead_pig", "pig", stack("lead", 5), "a lead on a pig: leashed on the client, one lead less"));
        out.add(mobCase("mob_saddle_pig", "pig", stack("saddle", 1), "a saddle on a pig"));
        out.add(mobCase("mob_shears_sheep", "sheep", stack("shears", 1), "shears on a sheep"));
        out.add(mobCase("mob_dye_sheep", "sheep", stack("red_dye", 5), "red dye on a white sheep"));
        out.add(mobCase("mob_wheat_cow", "cow", stack("wheat", 5), "wheat on an adult cow: breeding"));
        out.add(mobCase("mob_wheat_sheep", "sheep", stack("wheat", 5), "wheat on a sheep"));
        out.add(mobCase("mob_bucket_cow", "cow", stack("bucket", 1), "a bucket on a cow: milk"));
        out.add(mobCase("mob_name_tag_pig", "pig", stack("name_tag", 5), "an unnamed name tag on a pig"));
        out.add(mobCase("mob_beef_villager", "villager", stack("beef", 5), "a villager: the trade screen (server), no item use"));
        out.add(mobCase("mob_beef_wolf", "wolf", stack("beef", 5), "beef on a wild wolf (not its food while wild)"));
        out.add(mobCase("mob_bone_wolf", "wolf", stack("bone", 5), "a bone on a wild wolf (taming is the server's)"));
        out.add(mobCase("mob_shears_pig", "pig", stack("shears", 1), "shears on a pig: nothing"));
        // Mobs that are not fresh (their state in the spawn's entity data).
        out.add(mobCase("mob_shears_sheep_sheared", "sheep@sheared", stack("shears", 1), "shears on a sheared sheep"));
        out.add(mobCase("mob_dye_sheep_red", "sheep@red", stack("red_dye", 5), "red dye on a red sheep"));
        out.add(mobCase("mob_wheat_cow_baby", "cow@baby", stack("wheat", 5), "wheat on a baby cow"));
        out.add(mobCase("mob_saddle_pig_saddled", "pig@saddled", stack("saddle", 1), "a saddle on a saddled pig"));
        out.add(mobCase("mob_saddle_pig_baby", "pig@baby", stack("saddle", 1), "a saddle on a baby pig"));
        out.add(mobCase("mob_shears_sheep_baby", "sheep@baby", stack("shears", 1), "shears on a baby sheep"));
        out.add(mobCase("mob_bone_wolf_tamed", "wolf@tamed", stack("bone", 5), "a bone on a tamed wolf (another owner)"));
        out.add(mobCase("mob_lead_pig_baby", "pig@baby", stack("lead", 5), "a lead on a baby pig"));

        return out;
    }

    static List<Scenario> interactCases() {
        List<Scenario> out = new ArrayList<>();
        out.add(interactCase("interact_boat", "boat", false, "a boat's interact is handled: no item use"));
        out.add(interactCase("interact_boat_sneaking", "boat", true, "sneaking: the boat passes, the beef is eaten"));
        out.add(interactCase("interact_minecart", "minecart", false, "a rideable minecart: handled"));
        out.add(interactCase("interact_minecart_sneaking", "minecart", true, "sneaking: passes"));
        out.add(interactCase("interact_minecart_chest", "chest_minecart", false, "a chest minecart: handled"));
        out.add(interactCase("interact_minecart_tnt", "tnt_minecart", false, "a TNT minecart: not handled"));
        out.add(interactCase("interact_minecart_command", "command_block_minecart", false, "a command block minecart: not handled"));
        out.add(interactCase("interact_armor_stand", "armor_stand", false, "an armor stand handles interact-at"));
        out.add(interactCase("interact_item_frame", "item_frame", false, "an item frame with beef in the hand: SUCCESS"));
        out.add(interactCase("interact_leash_knot", "leash_knot", false, "a leash knot: SUCCESS"));
        out.add(interactCase("interact_zombie", "zombie", false, "a zombie: not handled, the beef is eaten"));
        out.add(interactCase("interact_player", "player", false, "another player: not handled"));
        return out;
    }

    // ---- a held attack back on a block whose breaking was aborted -------------------------------
    //
    // isCurrentlyBreaking(pos) compares the position and the stack of the last start, not whether
    // the breaking is still on: a held button back on that block goes on without a new start.

    /** A run of ticks with one look and one button state; the events go with its first tick. */
    private record Seg(int n, float yaw, float pitch, boolean attack, List<Scenario.Event> first) {
        Seg(int n, float yaw, float pitch, boolean attack) {
            this(n, yaw, pitch, attack, List.of());
        }
    }

    /** Block A (dirt in the stone floor, ahead). */
    private static final float A_YAW = 0.0F, A_PITCH = 60.0F;
    /** Block B (dirt, to the left), the sky, the armor stand behind, the grass plant to the right. */
    private static final float B_YAW = 90.0F, B_PITCH = 60.0F, SKY_PITCH = -30.0F;
    private static final float STAND_YAW = 180.0F, STAND_PITCH = 10.0F, GRASS_YAW = -90.0F, GRASS_PITCH = 45.0F;

    private static Seg onA(int n, boolean attack, Scenario.Event... first) {
        return new Seg(n, A_YAW, A_PITCH, attack, List.of(first));
    }

    private static Seg sky(int n, boolean attack, Scenario.Event... first) {
        return new Seg(n, A_YAW, SKY_PITCH, attack, List.of(first));
    }

    /** The server sets a block (its block-update packet). */
    static Wire blockUpdate(int x, int y, int z, String state) {
        PacketByteBuf b = Harness.buf();
        b.writeBlockPos(new net.minecraft.util.math.BlockPos(x, y, z));
        b.writeVarInt(States.id(state));
        return wire(new net.minecraft.network.packet.s2c.play.BlockUpdateS2CPacket(), b);
    }

    private static Scenario digBack(String name, String desc, Scenario.GameMode mode, ItemStack slot0, ItemStack slot1,
            Seg... segs) {
        Scenario sc = flat(name, A_YAW).desc(desc);
        sc.mode(mode);
        sc.block(0, 63, 1, States.id("dirt"), 0);
        sc.block(-1, 63, 0, States.id("dirt"), 0);
        sc.block(1, 64, 0, States.id("grass"), 0);
        Setup s = setupOf(sc, "attack");
        spawnAtSetup(sc, "armor_stand", 100, 0.5, 64.0, -1.5, 0.0F);
        hold(s, slot0, slot1);
        sc.ticks.add(new Scenario.Tick(0, A_YAW, A_PITCH, List.of()));
        for (Seg g : segs) {
            for (int i = 0; i < g.n(); i++) {
                sc.ticks.add(new Scenario.Tick(g.attack() ? ATTACK : 0, g.yaw(), g.pitch(), i == 0 ? g.first() : List.of()));
            }
        }
        return sc;
    }

    static List<Scenario> digBackCases() {
        List<Scenario> out = new ArrayList<>();
        Scenario.GameMode sv = Scenario.GameMode.SURVIVAL, cr = Scenario.GameMode.CREATIVE;
        // The sky in between, the button held: the breaking aborts, back on A it goes on silently.
        int[][] km = {{1, 1}, {4, 3}, {9, 2}, {6, 8}};
        for (int[] p : km) {
            out.add(digBack("digback_sky_held_" + p[0] + "_" + p[1], "held through the sky: back on A without a start", sv, null, null,
                    onA(p[0], true), sky(p[1], true), onA(24, true)));
        }
        out.add(digBack("digback_sky_held_pick", "a wooden pickaxe, held through the sky", sv, stack("wooden_pickaxe", 1), null,
                onA(3, true), sky(2, true), onA(12, true)));
        // Released in between: a new press on A starts again (doAttack -> attackBlock).
        out.add(digBack("digback_sky_released_press_on_a", "released over the sky, pressed again on A", sv, null, null,
                onA(4, true), sky(2, true), sky(2, false), onA(20, true)));
        out.add(digBack("digback_sky_repressed_in_sky", "released and pressed again over the sky (the miss delay), held back on A", sv,
                null, null, onA(4, true), sky(2, true), sky(1, false), sky(3, true), onA(24, true)));
        out.add(digBack("digback_released_on_a", "released on A and pressed again", sv, null, null,
                onA(4, true), onA(2, false), onA(20, true)));
        // Another block in between: its start replaces A's, back on A starts again.
        out.add(digBack("digback_block_b", "block B in between: A starts again", sv, null, null,
                onA(4, true), new Seg(3, B_YAW, B_PITCH, true), onA(20, true)));
        out.add(digBack("digback_block_b_then_sky", "B, the sky, then A", sv, null, null,
                onA(4, true), new Seg(3, B_YAW, B_PITCH, true), sky(2, true), onA(20, true)));
        // An entity in between.
        out.add(digBack("digback_entity_held", "the armor stand in between, held", sv, null, null,
                onA(4, true), new Seg(3, STAND_YAW, STAND_PITCH, true), onA(20, true)));
        out.add(digBack("digback_entity_pressed", "pressed again on the armor stand (an attack), held back on A", sv, null, null,
                onA(4, true), new Seg(1, STAND_YAW, STAND_PITCH, false), new Seg(3, STAND_YAW, STAND_PITCH, true), onA(24, true)));
        // An instantly broken block in between (its start breaks it, A's position stays the last start's).
        out.add(digBack("digback_instant_grass", "the grass plant in between breaks at once, then A", sv, null, null,
                onA(4, true), new Seg(2, GRASS_YAW, GRASS_PITCH, true), onA(20, true)));
        out.add(digBack("digback_instant_grass_first", "the grass plant first, then A held", sv, null, null,
                new Seg(2, GRASS_YAW, GRASS_PITCH, true), onA(20, true)));
        // A hotbar change in between: the stack decides (item, tags, damage of a non-damageable item).
        out.add(digBack("digback_hotbar_other_item", "a stick in between: A starts again", sv, null, stack("stick", 1),
                onA(4, true), sky(1, true, new Hotbar(1)), sky(2, true), onA(20, true)));
        out.add(digBack("digback_hotbar_back_same", "to the stick and back to the hand in between: A goes on", sv, null, stack("stick", 1),
                onA(4, true), sky(1, true, new Hotbar(1)), sky(2, true, new Hotbar(0)), onA(20, true)));
        out.add(digBack("digback_hotbar_same_item", "the same item (another count): A goes on", sv, stack("dirt", 16), stack("dirt", 8),
                onA(4, true), sky(1, true, new Hotbar(1)), sky(2, true), onA(20, true)));
        out.add(digBack("digback_hotbar_enchanted", "the same pickaxe enchanted: tags differ, A starts again", sv,
                stack("wooden_pickaxe", 1), stack("wooden_pickaxe", 1, "unbreaking", 1),
                onA(3, true), sky(1, true, new Hotbar(1)), sky(2, true), onA(12, true)));
        ItemStack worn = stack("wooden_pickaxe", 1);
        worn.setDamage(7);
        out.add(digBack("digback_hotbar_damaged", "the same pickaxe damaged: its damage tag differs", sv,
                stack("wooden_pickaxe", 1), worn, onA(3, true), sky(1, true, new Hotbar(1)), sky(2, true), onA(12, true)));
        out.add(digBack("digback_hotbar_on_a", "a stick while on A: abort and start", sv, null, stack("stick", 1),
                onA(4, true), onA(1, true, new Hotbar(1)), onA(20, true)));
        // Creative: every start breaks, 5 ticks apart; a sword keeps the block.
        out.add(digBack("digback_creative_hand", "creative: A breaks at once", cr, null, null,
                onA(2, true), sky(3, true), onA(10, true)));
        out.add(digBack("digback_creative_sword", "creative with a sword: starts 5 ticks apart, the sky in between", cr,
                stack("diamond_sword", 1), null, onA(7, true), sky(3, true), onA(12, true)));
        // A changed by the server in between.
        out.add(digBack("digback_update_stone", "A becomes stone over the sky: goes on with stone's hardness", sv, null, null,
                onA(4, true), sky(1, true, blockUpdate(0, 63, 1, "stone")), sky(1, true), onA(20, true)));
        out.add(digBack("digback_update_air_dirt", "A becomes air and dirt again over the sky", sv, null, null,
                onA(4, true), sky(1, true, blockUpdate(0, 63, 1, "air")), sky(1, true, blockUpdate(0, 63, 1, "dirt")), onA(20, true)));
        out.add(digBack("digback_update_on_a", "A becomes cobblestone while held on it", sv, null, null,
                onA(4, true, blockUpdate(0, 63, 1, "dirt")), onA(1, true, blockUpdate(0, 63, 1, "cobblestone")), onA(12, true)));
        // A broken, the server puts it back: the finished break kept its position (or not).
        out.add(digBack("digback_finished_restored", "A broken, set back by the server while held", sv, null, null,
                onA(18, true), onA(1, true, blockUpdate(0, 63, 1, "dirt")), onA(20, true)));
        out.add(digBack("digback_instant_restored", "the grass plant broken at once, set back, held on it", sv, null, null,
                new Seg(2, GRASS_YAW, GRASS_PITCH, true), new Seg(8, GRASS_YAW, GRASS_PITCH, true, List.of(blockUpdate(1, 64, 0, "grass"))),
                onA(4, true)));
        return out;
    }

    static List<Scenario> attackGolden() {
        List<Scenario> out = attackCases();
        out.addAll(digBackCases());
        out.addAll(interactCases());
        out.addAll(mobCases());
        out.add(eyeCase("eye_gliding_flag_chicken", true, false,
                "the server's fall-flying flag with an elytra worn: FALL_FLYING, eyes at 0.4"));
        out.add(eyeCase("eye_crawl_chicken", false, true, "under a one-block gap: the swimming pose, eyes at 0.4"));
        out.add(eyeCase("eye_standing_chicken", false, false, "standing: the eyes at 1.62 miss the chicken"));
        for (int i = 0; i < ATTACK_FUZZ; i++) {
            out.add(attackFuzz(1, i, 60));
        }
        out.addAll(aimCases());
        out.addAll(digStopCases());
        out.add(rideTurnCase());
        out.addAll(respawnCases());
        out.addAll(cakeCases());
        out.addAll(respawnStateCases());
        return out;
    }

    /**
     * What a respawn leaves of the old player's pose, health and air (appended cases):
     * {@code onPlayerRespawn} copies the entity data, then {@code PlayerEntity.afterSpawn} stands the
     * new player up ({@code setPose(STANDING)}) and heals it to its maximum (the attributes are copied
     * before it with {@code keepPlayerAttributes}). The absorption, the air and the flags (swimming,
     * the riptide spin) stay the old ones. The cases record the player's health, absorption and air.
     */
    static List<Scenario> respawnStateCases() {
        Harness.init();
        List<Scenario> out = new ArrayList<>();
        int stone = States.id("stone"), slab = States.id("stone_slab[type=top]"), water = States.id("water");
        int sneak = FORWARD | SNEAK, sprint = FORWARD | SPRINT;
        Scenario sc = respawnStateCase("respawn_reset_sneak_ceiling", false, sneak, 64.0, -6.35, 10.0F,
                "sneaking under a 1.5 block ceiling through a respawn: standing until the first tick's end");
        sc.fill(-3, 65, -9, 3, 65, 4, slab, 0);
        out.add(sc);
        sc = respawnStateCase("respawn_reset_crawl", false, FORWARD, 64.0, -6.35, 10.0F,
                "crawling in a one-block gap through a respawn: the first tick is not slowed");
        sc.fill(-3, 65, -9, 3, 65, 4, stone, 0);
        out.add(sc);
        sc = respawnStateCase("respawn_reset_swimming", false, sprint, 66.0, -6.5, 30.0F,
                "swimming through a respawn: the swimming flag stays, the pose is standing for a tick");
        sc.fill(-8, 64, -12, 8, 69, 8, water, 0);
        out.add(sc);
        sc = respawnStateCase("respawn_reset_swimming_surface", false, sprint, 64.0, -6.5, 0.0F,
                "swimming in two blocks of water through a respawn");
        sc.fill(-8, 64, -12, 8, 65, 8, water, 0);
        out.add(sc);
        sc = respawnStateCase("respawn_reset_spin", false, FORWARD, 64.0, -6.5, 10.0F,
                "the riptide spin's flag through a respawn");
        of(sc).setup.add(selfByte(7, 4));
        out.add(sc);
        for (boolean keep : new boolean[] {false, true}) {
            sc = respawnStateCase(keep ? "respawn_keep_low_health" : "respawn_reset_low_health", keep, FORWARD, 64.0, -6.5, 10.0F,
                    "health 4 and absorption 3 with a maximum of 30: full health at the respawn, the maximum "
                            + (keep ? "is the old one" : "is 20 again"));
            Setup s = of(sc);
            s.setup.add(maxHealth(20.0, 0.5));
            s.setup.add(health(4.0F, 20, 0.0F));
            s.setup.add(selfFloat(14, 3.0F));
            out.add(sc);
        }
        sc = respawnStateCase("respawn_reset_low_air", false, FORWARD, 64.0, -6.5, 10.0F,
                "air 40 through a respawn on land: the old air stays and grows on the client");
        of(sc).setup.add(selfVarInt(1, 40));
        out.add(sc);
        sc = respawnStateCase("respawn_reset_low_air_water", false, 0, 64.0, -6.5, 10.0F,
                "air 40 through a respawn under water: the old air stays and runs down on the client");
        sc.fill(-8, 64, -12, 8, 69, 8, water, 0);
        of(sc).setup.add(selfVarInt(1, 40));
        out.add(sc);
        return out;
    }

    /** {@code keys} for 8 ticks, the respawn and the position (0.5, y, z) at tick 8, {@code keys} on. */
    private static Scenario respawnStateCase(String name, boolean keep, int keys, double y, double z, float pitch, String desc) {
        Scenario sc = flat(name, 0.0F).desc(desc);
        Setup s = setupOf(sc, "attack");
        s.self = true;
        hold(s, null, null);
        for (int i = 0; i < 16; i++) {
            List<Scenario.Event> ev = i == 8
                    ? List.of(new Respawn(keep), new Lazy(run -> position(run, 0.5, y, z, 0.0F, pitch)))
                    : List.of();
            sc.ticks.add(new Scenario.Tick(keys, 0.0F, pitch, ev));
        }
        return sc;
    }

    /**
     * A cake bite (appended cases): {@code CakeBlock.onUse} eats on the client too when the player can
     * eat ({@code tryEat}: {@code HungerManager.add(2, 0.1)} and the next bite), before the server's
     * health update. Food 5 is too little to sprint; the bite in the click tick makes it 7, so the held
     * sprint key starts the sprint in that same tick. A cake 3 blocks ahead, one click at tick 2.
     */
    static List<Scenario> cakeCases() {
        List<Scenario> out = new ArrayList<>();
        out.add(cakeCase("cake_bite_sprints", null, "an empty hand bites: food 7, the sprint starts in the click tick"));
        out.add(cakeCase("cake_bite_stick_sprints", stack("stick", 1), "a stick in the hand bites too"));
        return out;
    }

    private static Scenario cakeCase(String name, ItemStack held, String desc) {
        Scenario sc = flat(name, 0.0F).desc(desc);
        sc.block(0, 64, 3, States.id("cake"), 0);
        Setup s = setupOf(sc, "attack");
        hold(s, held, null);
        s.setup.add(health(20.0F, 5, 0.0F));
        for (int i = 0; i < 20; i++) {
            int keys = FORWARD | SPRINT | (i == 2 ? USE : 0);
            sc.ticks.add(new Scenario.Tick(keys, 0.0F, 23.0F, List.of()));
        }
        return sc;
    }

    /**
     * A respawn of the living player into its own world (appended cases), with and without
     * {@code keepPlayerAttributes}, followed by the server's position in the same tick.
     * {@code onPlayerRespawn} gives the new player all of the old player's entity data (the flags:
     * sprinting, sneaking; the pose) and the old sneak / sprint states as already sent; with the keep
     * flag {@code AttributeContainer.setFrom} also copies the attributes, modifiers included (the
     * client's own sprint modifier, the server's base and modifiers). Without it the new player
     * starts from the default attributes. Keys: {@code before} for 8 ticks, then {@code after}, a
     * pause of 3 ticks at tick 16, then {@code after} again.
     */
    static List<Scenario> respawnCases() {
        List<Scenario> out = new ArrayList<>();
        int sprint = FORWARD | SPRINT;
        out.add(respawnCase("respawn_keep_sprinting", true, false, sprint, sprint,
                "sprinting through a respawn that keeps the attributes: the sprint modifier comes along"));
        out.add(respawnCase("respawn_reset_sprinting", false, false, sprint, sprint,
                "sprinting through a respawn that drops the attributes: the sprint flag stays, its modifier does not"));
        out.add(respawnCase("respawn_keep_speed_walk", true, true, FORWARD, FORWARD,
                "walking with a server speed base and modifier, kept by the respawn"));
        out.add(respawnCase("respawn_reset_speed_walk", false, true, FORWARD, FORWARD,
                "walking with a server speed base and modifier, dropped by the respawn"));
        out.add(respawnCase("respawn_keep_speed_sprint", true, true, sprint, FORWARD,
                "sprinting with a server speed attribute, then walking after a respawn that keeps it"));
        out.add(respawnCase("respawn_reset_sneaking", false, false, FORWARD | SNEAK, FORWARD | SNEAK,
                "sneaking through a respawn: the crouching pose comes with the entity data"));
        out.add(respawnCase("respawn_reset_sneak_released", false, false, FORWARD | SNEAK, FORWARD,
                "sneaking before a respawn, released in its tick"));
        // The new player's hunger is the default 20 until the server's health update.
        Scenario hungry = respawnCase("respawn_reset_hungry_sprinting", false, false, sprint, sprint,
                "too hungry to sprint before a respawn: the new player's food is 20 until the server's update");
        Setup hs = of(hungry);
        hs.setup.add(health(20.0F, 6, 0.0F));
        hungry.ticks.set(12, new Scenario.Tick(sprint, 0.0F, 10.0F, List.of(health(20.0F, 6, 0.0F))));
        out.add(hungry);
        out.add(respawnGlideCase());
        return out;
    }

    /**
     * Gliding through a respawn: the fall-flying bit comes with the entity data, and only the server's
     * next flags byte clears it (the client never does), so the new player glides on, on the ground too.
     */
    private static Scenario respawnGlideCase() {
        Scenario sc = new Scenario("respawn_reset_gliding").spawn(0.5, 80, 0.5, 0.0F, 20.0F)
                .desc("gliding through a respawn: the fall-flying flag stays until the server's flags byte");
        sc.fill(-24, 63, -24, 24, 63, 24, 1, 0);
        Setup s = setupOf(sc, "attack");
        hold(s, null, null);
        s.setup.add(slot(6, stack("elytra", 1)));
        s.setup.add(selfByte(0, 0x80));
        for (int i = 0; i < 40; i++) {
            List<Scenario.Event> ev = i == 8
                    ? List.of(new Respawn(false), new Lazy(run -> position(run, 0.5, 70.0, -6.5, 0.0F, 0.0F)))
                    : i == 34 ? List.of(selfByte(0, 0)) : List.of();
            sc.ticks.add(new Scenario.Tick(FORWARD, 0.0F, 20.0F, ev));
        }
        return sc;
    }

    private static Scenario respawnCase(String name, boolean keep, boolean speed, int before, int after, String desc) {
        Scenario sc = flat(name, 0.0F).desc(desc);
        Setup s = setupOf(sc, "attack");
        hold(s, null, null);
        if (speed) {
            s.setup.add(movementSpeed(0.13, 0.4));
        }
        for (int i = 0; i < 26; i++) {
            int keys = i < 8 ? before : i >= 16 && i < 19 ? 0 : after;
            List<Scenario.Event> ev = i == 8
                    ? List.of(new Respawn(keep), new Lazy(run -> position(run, 0.5, 64.0, -6.5, 0.0F, 0.0F)))
                    : List.of();
            sc.ticks.add(new Scenario.Tick(keys, 0.0F, 10.0F, ev));
        }
        return sc;
    }

    /**
     * The player rides a minecart and turns and clicks in the same tick (appended case): a
     * passenger's crosshair looks along {@code getYaw(1.0F)}, its head yaw, which its last tick
     * set. Turned away from a player in front of it, the click still hits; turned back, it
     * misses.
     */
    private static Scenario rideTurnCase() {
        Scenario sc = flat("ride_minecart_turn_click", 0.0F)
                .desc("riding a minecart: a turn and a click in the same tick pick with the last tick's head yaw");
        Setup s = setupOf(sc, "attack");
        spawnAtSetup(sc, "minecart", 100, 0.5, 64.0, 0.5, 0.0F);
        spawnAtSetup(sc, "player", 101, 0.5, 64.0, 3.0, 180.0F);
        hold(s, null, null);
        for (int i = 0; i < 24; i++) {
            float yaw = i >= 10 && i < 16 ? 90.0F : 0.0F;
            int keys = i == 10 || i == 16 ? ATTACK : 0;
            List<Scenario.Event> ev = i == 0 ? List.of(new Ride(100)) : List.of();
            sc.ticks.add(new Scenario.Tick(keys, yaw, 10.0F, ev));
        }
        return sc;
    }

    /**
     * A dig the button stops ({@code cancelBlockBreaking}: the abort, and the attack strength
     * ticker back to 0), then a sprint hit on a player a few ticks later: below full strength it has
     * no sprint knockback and no slow-down, so the velocity shows the ticker. Stopped by the
     * released button on the block, or by the held button turned to the sky.
     */
    static List<Scenario> digStopCases() {
        List<Scenario> out = new ArrayList<>();
        out.add(digStopCase("digstop_released_then_hit", false, 3, "released on the floor block, a sprint hit 3 ticks later"));
        out.add(digStopCase("digstop_sky_then_hit", true, 3, "held and turned to the sky, a sprint hit 3 ticks later"));
        out.add(digStopCase("digstop_released_late_hit", false, 7, "released on the floor block, a sprint hit 7 ticks later"));
        return out;
    }

    private static Scenario digStopCase(String name, boolean sky, int hitAfter, String desc) {
        Scenario sc = flat(name, 0.0F).desc(desc);
        Setup s = setupOf(sc, "attack");
        spawnAtSetup(sc, "player", 100, 0.5, 64.0, 3.3, 180.0F);
        hold(s, null, null);
        for (int i = 0; i < 26; i++) {
            int keys = 0;
            float pitch = 90.0F;
            if (i >= 2 && i < 12) {
                keys = ATTACK;
            } else if (i == 12 && sky) {
                keys = ATTACK;
                pitch = -60.0F;
            } else if (i >= 12) {
                keys = FORWARD | SPRINT | (i == 12 + hitAfter ? ATTACK : 0);
                pitch = 25.0F;
            }
            sc.ticks.add(new Scenario.Tick(keys, 0.0F, pitch, List.of()));
        }
        return sc;
    }

    /**
     * Attacks and right clicks on the types with their own box from several aims: item frames
     * (empty, with an item, with a map; on a wall and on the floor), paintings (1 x 1, 2 x 1, 4 x 3,
     * 4 x 4), a leash knot and shulkers (closed and open), each aim a random point around the box
     * (edges, near misses), one at 3.2 blocks where part of the box is out of reach.
     */
    static List<Scenario> aimCases() {
        List<Scenario> out = new ArrayList<>();
        // name, kind, block x / z offset of the target, box centre offset from the block corner,
        // half extents (x or z across, y), facing axis z (frames and paintings facing north)
        Object[][] targets = {
            {"frame", "item_frame:2", 0.5, 0.96875, 0.375, 0.375},
            {"frame_stone", "item_frame:2:stone", 0.5, 0.96875, 0.375, 0.375},
            {"frame_map", "item_frame:2:map", 0.5, 0.96875, 0.375, 0.375},
            {"painting_kebab", "painting:kebab:2", 0.5, 0.96875, 0.5, 0.5},
            {"painting_pool", "painting:pool:2", 0.0, 0.96875, 1.0, 0.5},
            {"painting_skeleton", "painting:skeleton:2", 0.0, 0.96875, 2.0, 1.5},
            {"painting_pointer", "painting:pointer:2", 0.0, 0.96875, 2.0, 2.0},
            {"knot", "leash_knot", 0.5, 0.5, 0.1875, 0.25},
            {"shulker", "shulker@peek0", 0.5, 0.5, 0.5, 0.5},
            {"shulker_open", "shulker@peek100", 0.5, 0.5, 0.5, 1.0},
        };
        long seed = 0x61696d;
        for (Object[] t : targets) {
            String n = (String) t[0], kind = (String) t[1];
            double cy = switch (n) {
                case "knot" -> 64.625;
                case "shulker" -> 64.5;
                case "shulker_open" -> 65.0;
                case "painting_pointer" -> 65.0;
                default -> 64.5;
            };
            for (boolean attack : new boolean[] {true, false}) {
                out.add(aimCase("aim_" + (attack ? "attack_" : "use_") + n, kind, (double) t[2], (double) t[3], cy,
                        (double) t[4], (double) t[5], 2, attack, false, seed++));
            }
        }
        // The 4 x 4 painting's corners are out of reach (3 blocks); a frame on the floor.
        out.add(aimCase("aim_use_frame_floor", "item_frame:1", 0.5, 0.5, 64.03125, 0.375, 0.375, 2, false, false, seed++));
        out.add(aimCase("aim_attack_frame_floor", "item_frame:1", 0.5, 0.5, 64.03125, 0.375, 0.375, 2, true, false, seed++));
        // An empty hand: an empty frame passes the click (the off hand's turn), a frame with an
        // item takes it (SUCCESS: it turns the item).
        out.add(aimCase("aim_use_frame_bare", "item_frame:2", 0.5, 0.96875, 64.5, 0.375, 0.375, 2, false, true, seed++));
        out.add(aimCase("aim_use_frame_stone_bare", "item_frame:2:stone", 0.5, 0.96875, 64.5, 0.375, 0.375, 2, false, true,
                seed++));
        return out;
    }

    /**
     * A target on block (0, 64, {@code bz}) ({@code bz} 2 or 3 blocks ahead), the player standing
     * still at (0.5, 64, 0.5) with an apple (food full: no eating) and pressing the attack (every
     * 12 ticks: a miss's delay is 10) or use key (every 5 ticks) once per aim. Each aim looks at a
     * random point of the plane through the box centre ({@code cx}, {@code cy}, {@code cz}: x and
     * z from the block corner), up to 1.5 half extents away (the 1.8 margin, edges, misses).
     */
    private static Scenario aimCase(String name, String kind, double cx, double cz, double cy, double hx, double hy, int bz,
            boolean attack, boolean bare, long seed) {
        Scenario sc = flat(name, 0.0F).desc("clicks at a " + kind + " from random aims around its box");
        Setup s = setupOf(sc, "attack");
        spawnAtSetup(sc, kind, 100, 0.5, 64.0, bz + 0.5, 180.0F);
        hold(s, bare ? null : stack("apple", 3), null);
        s.setup.add(health(20.0F, 20, 5.0F));
        Rng r = new Rng(seed);
        boolean floor = kind.equals("item_frame:1");
        int start = kind.startsWith("shulker") ? 26 : 3, every = attack ? 12 : 5, aims = attack ? 6 : 9;
        float yaw = 0.0F, pitch = 20.0F;
        int ticks = start + aims * every + 2;
        for (int i = 0; i < ticks; i++) {
            int k = i - start;
            // The look turns one tick before the press and stays.
            int keys = k >= 0 && k % every == 0 && k / every < aims ? (attack ? ATTACK : USE) : 0;
            int n = k + 1;
            if (n >= 0 && n % every == 0 && n / every < aims) {
                double u = (r.nextDouble() * 2 - 1) * 1.5, v = (r.nextDouble() * 2 - 1) * 1.5;
                if (r.chance(0.3)) {
                    // On an edge, give or take a hair.
                    u = Math.signum(u) * (1.0 + (r.nextDouble() * 2 - 1) * 0.02);
                }
                double px = cx + u * hx, py = cy + v * hy, pz = bz + cz;
                if (floor) {
                    px = cx + u * hx;
                    py = cy;
                    pz = bz + cz + v * hy;
                }
                double dx = px - 0.5, dy = py - (64.0 + 1.62), dz = pz - 0.5;
                yaw = (float) Math.toDegrees(Math.atan2(-dx, dz));
                pitch = (float) -Math.toDegrees(Math.atan2(dy, Math.sqrt(dx * dx + dz * dz)));
            }
            sc.ticks.add(new Scenario.Tick(keys, yaw, pitch, List.of()));
        }
        return sc;
    }

    private static Scenario useCase(String name, ItemStack held, int food, int finish, String desc, int... useTicks) {
        Scenario sc = flat(name, 0.0F).desc(desc);
        sc.pitch = 10.0F;
        Setup s = setupOf(sc, "use");
        hold(s, held, stack("diamond_sword", 1));
        s.setup.add(slot(9, stack("arrow", 16)));
        s.setup.add(health(20.0F, food, 0.0F));
        Live live = new Live(name.hashCode());
        live.finishMin = finish;
        live.finishMax = finish;
        s.live = live;
        for (int i = 0; i < 50; i++) {
            int keys = FORWARD | SPRINT;
            for (int k = 0; k + 1 < useTicks.length; k += 2) {
                if (i >= useTicks[k] && i < useTicks[k + 1]) {
                    keys |= USE;
                }
            }
            sc.ticks.add(new Scenario.Tick(keys, 0.0F, 10.0F, List.of()));
        }
        return sc;
    }

    static List<Scenario> useCases() {
        List<Scenario> out = new ArrayList<>();
        out.add(useCase("use_beef_finish", stack("cooked_beef", 5), 10, 32, "eat while sprinting: the slow-down, the server finishes", 3, 45));
        Scenario split = useCase("use_apple_food_split", stack("apple", 4), 16, 32,
                "the server's health update a tick after its finish: the client's own eating filled the bar", 3, 45);
        ((Setup) split.versionSetup).live.healthDelay = 1;
        out.add(split);
        out.add(useCase("use_beef_full", stack("cooked_beef", 5), 20, 32, "not hungry: no use (the packet only)", 3, 20));
        out.add(useCase("use_apple_full", stack("golden_apple", 3), 20, 32, "a golden apple at full food", 3, 45));
        out.add(useCase("use_beef_released", stack("cooked_beef", 5), 10, -1, "released before the end", 3, 15, 20, 30));
        out.add(useCase("use_potion", stack("potion", 1), 20, 32, "a potion", 2, 44));
        out.add(useCase("use_shield", stack("shield", 1), 20, -1, "shield raised and lowered", 2, 20, 25, 27));
        out.add(useCase("use_bow", stack("bow", 1), 20, -1, "bow drawn and released", 2, 25, 30, 33));
        out.add(useCase("use_snowball", stack("snowball", 16), 20, -1, "a snowball is thrown (no use)", 2, 14));
        out.add(useCase("use_sword", stack("diamond_sword", 1), 20, -1, "a sword has no use", 2, 14));
        Scenario sw = useCase("use_beef_switched", stack("cooked_beef", 5), 10, -1, "the hotbar key ends the use", 3, 30);
        sw.ticks.set(12, new Scenario.Tick(sw.ticks.get(12).keys(), 0.0F, 10.0F, List.of(new Hotbar(1))));
        out.add(sw);
        for (Object[] f : new Object[][] {
                {"use_potion_split_finish", stack("potion", 1), 20, "a potion drunk: the client's bottle before the server's set_slot"},
                {"use_milk_split_finish", stack("milk_bucket", 1), 20, "a milk bucket: the client's empty bucket first"},
                {"use_stew_split_finish", stack("mushroom_stew", 1), 10, "mushroom stew: the client's bowl first"}}) {
            Scenario sf = useCase((String) f[0], (ItemStack) f[1], (Integer) f[2], 32, (String) f[3], 3, 60);
            ((Setup) sf.versionSetup).live.splitFinish = true;
            out.add(sf);
        }
        // Golden apples in the off hand, nothing in the main hand: the off hand's use and finish.
        Scenario off = useCase("use_apple_offhand_split_finish", null, 20, 32,
                "a golden apple eaten from the off hand, the button held through a split finish", 3, 60);
        ((Setup) off.versionSetup).setup.add(slot(45, stack("golden_apple", 64)));
        ((Setup) off.versionSetup).live.splitFinish = true;
        out.add(off);
        Scenario held = useCase("use_apple_held_split_finish", stack("golden_apple", 64), 20, 32,
                "a golden apple eaten with the button held through the finish; the server's set_slot and"
                        + " the restarted use's flags come a tick after its finish (Paper)", 3, 60);
        ((Setup) held.versionSetup).live.splitFinish = true;
        out.add(held);
        Scenario rs = useCase("use_beef_resync", stack("cooked_beef", 5), 10, -1, "the server resends the held slot mid-use", 3, 30);
        rs.ticks.set(10, new Scenario.Tick(rs.ticks.get(10).keys(), 0.0F, 10.0F, List.of(slot(36, stack("cooked_beef", 5)))));
        out.add(rs);
        // The server sets the held slot (a join restoring the last slot): the next sync echoes it.
        // A hotbar key back to the old slot in the same tick: the click's sync sends it.
        Scenario sk = useCase("slot_server_then_key", stack("cooked_beef", 5), 10, -1, "the server's held slot, then a hotbar key back", 5, 20);
        sk.ticks.set(5, new Scenario.Tick(sk.ticks.get(5).keys(), 0.0F, 10.0F, List.of(heldSlot(1), new Hotbar(0, true))));
        out.add(sk);
        Scenario se = useCase("slot_server_echo", stack("cooked_beef", 5), 10, -1, "the server's held slot mid-use, echoed", 3, 20);
        se.ticks.set(8, new Scenario.Tick(se.ticks.get(8).keys(), 0.0F, 10.0F, List.of(heldSlot(1))));
        out.add(se);
        Scenario ss = useCase("slot_server_same_key", stack("cooked_beef", 5), 10, -1, "the server's held slot and a hotbar key to it", 3, 20);
        ss.ticks.set(8, new Scenario.Tick(ss.ticks.get(8).keys(), 0.0F, 10.0F, List.of(heldSlot(1), new Hotbar(1, true))));
        out.add(ss);
        Scenario stop = useCase("use_beef_server_stop", stack("cooked_beef", 5), 10, -1, "the server's living flags end the use", 3, 40);
        stop.ticks.set(10, new Scenario.Tick(stop.ticks.get(10).keys(), 0.0F, 10.0F, List.of(selfByte(7, 1))));
        stop.ticks.set(14, new Scenario.Tick(stop.ticks.get(14).keys(), 0.0F, 10.0F, List.of(selfByte(7, 0))));
        out.add(stop);
        Scenario start = useCase("use_beef_server_start", stack("cooked_beef", 5), 10, -1,
                "the server's living flags start a use on the client (no key)");
        start.ticks.set(6, new Scenario.Tick(start.ticks.get(6).keys(), 0.0F, 10.0F, List.of(selfByte(7, 1))));
        start.ticks.set(20, new Scenario.Tick(start.ticks.get(20).keys(), 0.0F, 10.0F, List.of(selfByte(7, 0))));
        out.add(start);
        Scenario same = useCase("use_beef_same_item_slot", stack("cooked_beef", 5), 10, -1,
                "a hotbar change to another stack of the same item keeps the use", 3, 30);
        ((Setup) same.versionSetup).setup.add(slot(38, stack("cooked_beef", 3)));
        same.ticks.set(12, new Scenario.Tick(same.ticks.get(12).keys(), 0.0F, 10.0F, List.of(new Hotbar(2))));
        out.add(same);
        return out;
    }

    /**
     * An item cooldown case ({@code cooldowns.jsonl.gz}): {@code held} in hotbar slot 0 (and
     * {@code off} in the off hand), standing still at {@code pitch} (10: the air ahead; 70: the
     * floor within reach), the use key held over the given tick ranges for {@code ticks} ticks;
     * {@code events} are server packets at a tick ({@code [tick, Wire...]}).
     */
    private static Scenario cooldownCase(String name, ItemStack held, ItemStack off, int food, int ticks, float pitch, String desc,
            int[] useTicks, Object[]... events) {
        Scenario sc = flat(name, 0.0F).desc(desc);
        sc.pitch = pitch;
        Setup s = setupOf(sc, "use");
        hold(s, held, null);
        if (off != null) {
            s.setup.add(slot(45, off));
        }
        s.setup.add(health(20.0F, food, 0.0F));
        Live live = new Live(name.hashCode());
        s.live = live;
        for (int i = 0; i < ticks; i++) {
            int keys = 0;
            for (int k = 0; k + 1 < useTicks.length; k += 2) {
                if (i >= useTicks[k] && i < useTicks[k + 1]) {
                    keys |= USE;
                }
            }
            List<Scenario.Event> ev = new ArrayList<>();
            for (Object[] e : events) {
                if ((Integer) e[0] == i) {
                    for (int k = 1; k < e.length; k++) {
                        ev.add((Scenario.Event) e[k]);
                    }
                }
            }
            sc.ticks.add(new Scenario.Tick(keys, 0.0F, pitch, ev));
        }
        return sc;
    }

    /** The item cooldown cases: golden {@code cooldowns.jsonl.gz}. */
    /** A fishing bobber of player {@code owner} at the position, no motion. */
    static Wire bobberSpawn(int id, int owner, double x, double y, double z) {
        PacketByteBuf b = Harness.buf();
        b.writeVarInt(id);
        b.writeUuid(uuid(id, false));
        b.writeVarInt(Registry.ENTITY_TYPE.getRawId(EntityType.FISHING_BOBBER));
        b.writeDouble(x);
        b.writeDouble(y);
        b.writeDouble(z);
        b.writeByte(0);
        b.writeByte(0);
        b.writeInt(owner);
        b.writeShort(0);
        b.writeShort(0);
        b.writeShort(0);
        return wire(new net.minecraft.network.packet.s2c.play.EntitySpawnS2CPacket(), b);
    }

    /** The bobber's {@code HOOK_ENTITY_ID} (entity data 7, a VarInt: the hooked entity's id + 1). */
    static Wire bobberHooked(int id, int hooked) {
        PacketByteBuf b = Harness.buf();
        b.writeVarInt(id);
        b.writeByte(7);
        b.writeVarInt(1);
        b.writeVarInt(hooked + 1);
        b.writeByte(0xff);
        return wire(new EntityTrackerUpdateS2CPacket(), b);
    }

    /**
     * Entity status 31 of a bobber (the server reeled in what it hooked): player 100 six blocks ahead
     * casts bobber 101 onto {@code hooked} at tick 2; the statuses come at the given ticks; {@code keys}
     * from tick 2.
     */
    private static Scenario pullCase(String name, String desc, int keys, int hooked, int... statusTicks) {
        Scenario sc = flat(name, 0.0F).desc(desc);
        sc.pitch = 10.0F;
        Setup s = setupOf(sc, "attack");
        spawnAtSetup(sc, "player", 100, 0.5, 64.0, 6.5, 180.0F);
        s.setup.add(health(20.0F, 20, 0.0F));
        for (int i = 0; i < 30; i++) {
            List<Scenario.Event> ev = new ArrayList<>();
            if (i == 2) {
                ev.add(bobberSpawn(101, 100, 0.5, 65.2, 1.5));
                ev.add(bobberHooked(101, hooked));
            }
            for (int t : statusTicks) {
                if (t == i) {
                    ev.add(status(101, 31));
                }
            }
            sc.ticks.add(new Scenario.Tick(i >= 2 ? keys : 0, 0.0F, 10.0F, ev));
        }
        return sc;
    }

    /** The bobber pull cases: golden {@code fishing_pull.jsonl.gz}. */
    static List<Scenario> pullGolden() {
        List<Scenario> out = new ArrayList<>();
        out.add(pullCase("pull_standing", "hooked while standing, reeled in twice", 0, ME, 6, 14));
        out.add(pullCase("pull_walking", "hooked while walking toward the angler", Scenario.FORWARD, ME, 8));
        out.add(pullCase("pull_sneaking", "hooked while sneaking (the crouching box: 1.5 high)", Scenario.SNEAK, ME, 8));
        out.add(pullCase("pull_other_hooked", "the bobber hooked the angler itself: no pull", 0, 100, 8));
        return out;
    }

    static List<Scenario> cooldownGolden() {
        List<Scenario> out = new ArrayList<>();
        ItemStack pearls = stack("ender_pearl", 16);
        out.add(cooldownCase("cd_pearls_held", pearls, null, 20, 72, 10.0F,
                "ender pearls with the use key held for 68 ticks: one throw per 20 ticks, the use packet every 4",
                new int[] {2, 70}));
        Scenario echo = cooldownCase("cd_pearls_server_echo", pearls, null, 20, 80, 10.0F,
                "held pearls; the server's own 20-tick cooldown arrives the tick after each throw (restarts it)",
                new int[] {2, 78});
        ((Setup) echo.versionSetup).live.echoPearlCooldown = true;
        out.add(echo);
        out.add(cooldownCase("cd_pearls_snowball_offhand", pearls, stack("snowball", 16), 20, 50, 10.0F,
                "pearls in the main hand, snowballs in the off hand: while the pearl cools down the off hand throws",
                new int[] {2, 48}));
        Scenario creative = cooldownCase("cd_pearls_creative", pearls, null, 20, 50, 10.0F,
                "creative: the pearl's cooldown without using one up", new int[] {2, 48});
        creative.mode(Scenario.GameMode.CREATIVE);
        out.add(creative);
        out.add(cooldownCase("cd_pearls_on_block", pearls, null, 20, 50, 70.0F,
                "held pearls on the floor: the block packet, then (cooling) no use on the block, then the use packet",
                new int[] {2, 48}));
        out.add(cooldownCase("cd_server_snowball_mid_hold", stack("snowball", 16), null, 20, 80, 10.0F,
                "snowballs held; the server sets a snowball cooldown mid-hold, sets another, then removes it",
                new int[] {2, 78}, new Object[] {20, cooldown("snowball", 25)}, new Object[] {50, cooldown("snowball", 30)},
                new Object[] {58, cooldown("snowball", 0)}));
        out.add(cooldownCase("cd_server_other_item", stack("snowball", 16), null, 20, 40, 10.0F,
                "a cooldown on another item (an ender pearl) changes nothing for snowballs",
                new int[] {2, 38}, new Object[] {5, cooldown("ender_pearl", 30)}));
        Scenario chorus = cooldownCase("cd_chorus_fruit", stack("chorus_fruit", 8), null, 10, 100, 10.0F,
                "chorus fruit eaten with the key held; the server finishes it and sends its 20-tick cooldown",
                new int[] {2, 98});
        ((Setup) chorus.versionSetup).live.finishMin = 32;
        ((Setup) chorus.versionSetup).live.finishMax = 32;
        ((Setup) chorus.versionSetup).live.finishCooldown = 20;
        out.add(chorus);
        out.add(cooldownCase("cd_shield_disabled", stack("shield", 1), null, 20, 130, 10.0F,
                "a raised shield disabled by the server (an axe hit): its 100-tick cooldown, the use ended; the key"
                        + " held on: refused until the cooldown ends",
                new int[] {2, 128},
                new Object[] {12, cooldown("shield", 100), selfByte(7, 0), status(ME, 30)}));
        out.add(cooldownCase("cd_block_item_cooldown", stack("stone", 32), null, 20, 60, 70.0F,
                "stone on a server cooldown clicked on the floor: no placement until it ends (then one)",
                new int[] {4, 36}, new Object[] {2, cooldown("stone", 30)}));
        out.add(cooldownCase("cd_block_item_into_player", stack("stone", 32), null, 20, 24, 70.0F,
                "stone held on the floor: one placed ahead, then its north face clicked (the block would go where the"
                        + " player stands: refused)",
                new int[] {2, 22}));
        return out;
    }

    static List<Scenario> useGolden() {
        List<Scenario> out = useCases();
        for (int i = 0; i < USE_FUZZ; i++) {
            out.add(useFuzz(1, i, 80));
        }
        return out;
    }
}
