package ghast.oracle.v1_12_2;

import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import io.netty.buffer.Unpooled;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.network.ClientPlayerInteractionManager;
import net.minecraft.client.option.KeyBinding;
import net.minecraft.client.render.GameRenderer;
import net.minecraft.client.render.item.HeldItemRenderer;
import net.minecraft.enchantment.Enchantment;
import net.minecraft.entity.Entity;
import net.minecraft.entity.EntityType;
import net.minecraft.entity.EquipmentSlot;
import net.minecraft.entity.LivingEntity;
import net.minecraft.entity.attribute.AttributeModifier;
import net.minecraft.entity.player.PlayerEntity;
import net.minecraft.item.Item;
import net.minecraft.item.ItemStack;
import net.minecraft.network.NetworkSide;
import net.minecraft.network.NetworkState;
import net.minecraft.network.Packet;
import net.minecraft.network.listener.ClientPlayPacketListener;
import net.minecraft.util.Identifier;
import net.minecraft.util.PacketByteBuf;
import net.minecraft.util.hit.BlockHitResult;
import net.minecraft.util.math.BlockPos;
import net.minecraft.util.math.MathHelper;
import net.minecraft.util.profiler.Profiler;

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
 * 1.12.2 attack and item-use cases (goldens {@code attacks.jsonl.gz}, {@code item_use.jsonl.gz}): the
 * 1.8.9 {@code Combat} cases for 1.12.2. The mouse buttons go through the client's own key handling of
 * {@code MinecraftClient.tick} and its crosshair; other entities, our inventory, attributes and living
 * flags come as server packets.
 *
 * <p>Per tick, after the inbound packets: {@code blockPlaceDelay} counts down, the real
 * {@code GameRenderer.updateTargetedEntity(1.0F)} picks (with this tick's look: the renderer turned
 * the player in the frame before the tick, so the key handling and the movement packet share one look), a
 * hotbar change
 * (at the tick's start, where a client mod's tick handler and ghast's behaviour make it), the
 * interaction manager's {@code syncSelectedSlot}, the mouse buttons change state ({@code
 * KeyBinding.setKeyPressed} / {@code onKeyPressed}, what {@code tickMouse} calls), {@code attackCooldown}
 * counts down, and the real key dispatch {@code method_12140} runs (the end of {@code tickKeyboard}:
 * {@code doAttack}, {@code doUse}, {@code stopUsingItem}, {@code handleBlockBreaking}). Then the movement
 * keys and {@code World.tickEntities}.
 *
 * <p>Every inbound packet is written as wire bytes, read by the packet's own {@code read} and handled by
 * the real {@code ClientPlayNetworkHandler}. Tick records add {@code wire} (every packet the client sent,
 * id and body as written) and {@code combat} (the client's key and use state, the other entities' drawn
 * positions).
 *
 * <p>What is faked: the screen is closed and the window focused; the tutorial hint of the tick is
 * skipped (it draws only); the mouse event loop is replaced by the key binding calls it makes; hit
 * particles go to a silent particle manager and the held item renderer of an allocated {@code
 * GameRenderer} (drawing only). The server is the case: its use finish (status 9, living flags,
 * slot, health), its living flags for our use (1-3 ticks after the use started or stopped), its attack
 * speed attributes after a held item change, its answers to client-side stack changes.
 */
final class Combat {
    private Combat() {}

    static final int ATTACK_FUZZ = 80, USE_FUZZ = 80;
    static final int ME = 1;

    /** Version setup of a combat case. */
    static final class Setup {
        /** "attack" or "use". */
        String kind;
        /** Server packets at setup (after the join and position): spawns, inventory, health. */
        final List<Wire> setup = new ArrayList<>();
        /** Drives the live part (aim, target moves, server answers). */
        Live live;
        /** Each tick records the player's own health, absorption and air too. */
        boolean self;
    }

    /** A server packet: id and body as written on the wire. */
    record Wire(int id, byte[] body) implements Scenario.VersionEvent {}

    /**
     * A hotbar change to {@code slot} this tick: at the tick's start, before the slot sync, or with
     * {@code key} the hotbar key of the keyboard handling (after the sync, before the buttons).
     */
    record Hotbar(int slot, boolean key) implements Scenario.VersionEvent {
        /** A change at the tick's start (a client mod's tick handler, ghast's behaviour). */
        Hotbar(int slot) {
            this(slot, false);
        }
    }

    /**
     * {@code n} clicks of the attack button this tick on top of its held state: the mouse handling's
     * press and release of each ({@code onKeyPressed} queues one {@code wasPressed}), before the key
     * dispatch.
     */
    record Clicks(int n) implements Scenario.VersionEvent {}

    /** A server packet whose body is made when it is applied (it reads the client's state). */
    static final class Lazy implements Scenario.VersionEvent {
        final java.util.function.Function<Harness.Run, Wire> make;
        Wire wire;

        Lazy(java.util.function.Function<Harness.Run, Wire> make) {
            this.make = make;
        }
    }

    /**
     * The server's respawn packet into the player's own dimension ({@code PlayerRespawnS2CPacket}): the
     * real {@code onPlayerRespawn} / {@code MinecraftClient.setDimensionAndSpawn} make the new client
     * player, which the run then ticks. Recorded as its wire packet.
     */
    record Respawn(Wire wire) implements Scenario.VersionEvent {}

    static Setup of(Scenario sc) {
        return sc.versionSetup instanceof Setup s ? s : null;
    }

    private static GameRenderer renderer;

    private static MinecraftClient client() {
        return MinecraftClient.getInstance();
    }

    /** After the player's setup: the setup packets. */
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
        @SuppressWarnings("unchecked")
        net.minecraft.util.collection.IntObjectStorage<Entity> ids = (net.minecraft.util.collection.IntObjectStorage<Entity>)
                Reflect.get(net.minecraft.world.World.class, run.world, "idToEntity");
        ids.remove(run.player.getEntityId());
        run.player.setEntityId(ME);
        ids.set(ME, run.player);
        // A new entity's head yaw is random (LivingEntity's constructor) until its first tick.
        run.player.headYaw = run.player.yaw;
        MinecraftClient c = client();
        if (renderer == null) {
            renderer = Reflect.allocate(GameRenderer.class);
            Reflect.set(GameRenderer.class, renderer, "client", c);
            Reflect.set(GameRenderer.class, renderer, "firstPersonRenderer", Reflect.allocate(HeldItemRenderer.class));
        }
        if (c.profiler == null) {
            Reflect.set(MinecraftClient.class, c, "profiler", new Profiler());
        }
        Reflect.setInt(MinecraftClient.class, c, "attackCooldown", 0);
        Reflect.setInt(MinecraftClient.class, c, "blockPlaceDelay", 0);
        c.result = null;
        for (int i = 0; i < run.player.inventory.field_15082.size(); i++) {
            run.player.inventory.field_15082.set(i, ItemStack.EMPTY);
        }
        run.player.inventory.selectedSlot = 0;
        Reflect.setInt(ClientPlayerInteractionManager.class, c.interactionManager, "lastSelectedSlot", 0);
        KeyBinding.setKeyPressed(c.options.attackKey.getCode(), false);
        KeyBinding.setKeyPressed(c.options.useKey.getCode(), false);
        drain(c.options.attackKey);
        drain(c.options.useKey);
        for (Wire w : s.setup) {
            handle(run, w);
        }
        if (s.live != null) {
            s.live.start(run);
        }
    }

    static boolean apply(Harness.Run run, Scenario.Event e) {
        if (e instanceof Wire w) {
            handle(run, w);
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
            handle(run, l.wire);
            return true;
        }
        if (e instanceof Respawn r) {
            handle(run, r.wire());
            run.player = client().player;
            // As the run's own player at the join: a seeded random, and the head yaw a new entity
            // draws at random set to its yaw (the crosshair reads it).
            Reflect.set(Entity.class, run.player, "random", new java.util.Random(0L));
            run.player.headYaw = run.player.yaw;
            return true;
        }
        return false;
    }

    @SuppressWarnings("unchecked")
    private static void handle(Harness.Run run, Wire w) {
        MinecraftClient c = client();
        if (w.id() == 0x2F) {
            // ClientPlayNetworkHandler.onPlayerPositionLook, whose answers go to the connection
            // itself (cut off here): the same steps, the answers captured. The join's position set
            // positionLookSetup already (a same-dimension respawn keeps it).
            PacketByteBuf b = new PacketByteBuf(Unpooled.wrappedBuffer(w.body()));
            double x = b.readDouble(), y = b.readDouble(), z = b.readDouble();
            float yaw = b.readFloat(), pitch = b.readFloat();
            int f = b.readUnsignedByte();
            int teleport = b.readVarInt();
            PlayerEntity pl = run.player;
            if ((f & 1) != 0) {
                x += pl.x;
            } else {
                pl.velocityX = 0.0;
            }
            if ((f & 2) != 0) {
                y += pl.y;
            } else {
                pl.velocityY = 0.0;
            }
            if ((f & 4) != 0) {
                z += pl.z;
            } else {
                pl.velocityZ = 0.0;
            }
            if ((f & 16) != 0) {
                pitch += pl.pitch;
            }
            if ((f & 8) != 0) {
                yaw += pl.yaw;
            }
            pl.updatePositionAndAngles(x, y, z, yaw, pitch);
            run.net.sent.add(new net.minecraft.network.packet.c2s.play.TeleportConfirmC2SPacket(teleport));
            run.net.sent.add(new net.minecraft.network.packet.c2s.play.PlayerMoveC2SPacket.Both(
                    pl.x, pl.getBoundingBox().minY, pl.z, pl.yaw, pl.pitch, false));
            return;
        }
        Packet<ClientPlayPacketListener> p;
        try {
            p = (Packet<ClientPlayPacketListener>) NetworkState.PLAY.createPacket(NetworkSide.CLIENTBOUND, w.id());
        } catch (ReflectiveOperationException ex) {
            throw new IllegalStateException(ex);
        }
        Object thread = Reflect.get(MinecraftClient.class, c, "currentThread");
        Reflect.set(MinecraftClient.class, c, "currentThread", Thread.currentThread());
        try {
            PacketByteBuf b = new PacketByteBuf(Unpooled.wrappedBuffer(w.body()));
            p.read(b);
            if (b.readableBytes() != 0) {
                throw new IllegalStateException(p.getClass().getSimpleName() + ": " + b.readableBytes() + " bytes left");
            }
            if (p instanceof net.minecraft.network.packet.s2c.play.SetPassengersS2CPacket sp
                    && java.util.Arrays.stream(sp.getPassengerIds()).anyMatch(id -> id == run.player.getEntityId())) {
                // ClientPlayNetworkHandler.onSetPassengers seating the local player, without its
                // overlay text (no language storage here): the passengers leave, then each listed
                // entity starts riding (forced).
                Entity v = run.world.getEntityById(sp.getEntityId());
                if (v != null) {
                    v.removeAllPassengers();
                    for (int id : sp.getPassengerIds()) {
                        Entity e2 = run.world.getEntityById(id);
                        if (e2 != null) {
                            e2.startRiding(v, true);
                        }
                    }
                }
                return;
            }
            p.apply(run.net);
        } catch (java.io.IOException ex) {
            throw new IllegalStateException(ex);
        } finally {
            Reflect.set(MinecraftClient.class, c, "currentThread", thread);
        }
    }

    private static boolean useWas, attackWas;
    private static int pendingClicks;
    private static int pendingSlot = -1;
    private static int keySlot = -1;

    private static void drain(KeyBinding k) {
        while (k.wasPressed()) {
            // consumed
        }
    }

    private static void button(KeyBinding k, boolean down, boolean was) {
        if (down != was) {
            KeyBinding.setKeyPressed(k.getCode(), down);
            if (down) {
                KeyBinding.onKeyPressed(k.getCode());
            }
        }
    }

    private static Object call(Class<?> owner, Object target, String name, Class<?>[] types, Object... args) {
        try {
            java.lang.reflect.Method m = owner.getDeclaredMethod(name, types);
            m.setAccessible(true);
            return m.invoke(target, args);
        } catch (java.lang.reflect.InvocationTargetException ex) {
            throw new IllegalStateException(ex.getCause());
        } catch (ReflectiveOperationException ex) {
            throw new IllegalStateException(ex);
        }
    }

    /** The mouse part of {@code MinecraftClient.tick} (before the world tick). */
    static void keys(Harness.Run run, Scenario.Tick t) {
        MinecraftClient c = client();
        GameRenderer was = c.gameRenderer;
        net.minecraft.client.particle.ParticleManager particles = c.particleManager;
        boolean focused = c.focused;
        c.gameRenderer = renderer;
        c.particleManager = SilentParticleManager.get();
        // The window has the focus (handleBlockBreaking reads it).
        c.focused = true;
        try {
            int delay = Reflect.getInt(MinecraftClient.class, c, "blockPlaceDelay");
            if (delay > 0) {
                Reflect.setInt(MinecraftClient.class, c, "blockPlaceDelay", delay - 1);
            }
            renderer.updateTargetedEntity(1.0F);
            if (pendingSlot >= 0) {
                run.player.inventory.selectedSlot = pendingSlot;
                pendingSlot = -1;
            }
            call(ClientPlayerInteractionManager.class, c.interactionManager, "syncSelectedSlot", new Class<?>[0]);
            // The hotbar keys of the keyboard handling (after the sync: the next sync, a click's
            // or the next tick's, sends the change).
            if (keySlot >= 0) {
                run.player.inventory.selectedSlot = keySlot;
                keySlot = -1;
            }
            boolean attack = (t.keys() & ATTACK) != 0, use = (t.keys() & USE) != 0;
            button(c.options.attackKey, attack, attackWas);
            button(c.options.useKey, use, useWas);
            attackWas = attack;
            useWas = use;
            for (; pendingClicks > 0; pendingClicks--) {
                KeyBinding.onKeyPressed(c.options.attackKey.getCode());
            }
            int cd = Reflect.getInt(MinecraftClient.class, c, "attackCooldown");
            if (cd > 0) {
                Reflect.setInt(MinecraftClient.class, c, "attackCooldown", cd - 1);
            }
            call(MinecraftClient.class, c, "method_12140", new Class<?>[0]);
        } finally {
            c.gameRenderer = was;
            c.particleManager = particles;
            c.focused = focused;
        }
    }

    /** After the world tick: the live part plans the next tick. */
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
            j.field("type", "wire").field("id", r.wire().id()).field("hex", hex(r.wire().body()));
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

    /** The packets the client sent this tick (id and body as written) and its key / use state. */
    static void tickRecord(Json j, Harness.Run run, List<Packet<?>> sent) {
        if (of(run.sc) == null) {
            return;
        }
        j.key("wire").beginArray();
        for (Packet<?> p : sent) {
            PacketByteBuf b = new PacketByteBuf(Unpooled.buffer());
            Integer id;
            try {
                id = NetworkState.PLAY.getRawId(NetworkSide.SERVERBOUND, p);
                p.write(b);
            } catch (Exception ex) {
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
        j.field("place_delay", Reflect.getInt(MinecraftClient.class, c, "blockPlaceDelay"));
        j.field("slot", p.inventory.selectedSlot);
        j.field("using", p.method_13061());
        j.field("use_ticks", Reflect.getInt(LivingEntity.class, p, "field_14547"));
        j.field("swing_ticks", Reflect.getInt(LivingEntity.class, p, "field_14542"));
        j.fieldF32("strength", p.method_13275(0.5F));
        if (of(run.sc).self) {
            j.key("self").beginObject();
            j.fieldF32("health", p.getHealth()).fieldF32("max_health", p.getMaxHealth());
            j.fieldF32("absorption", p.getAbsorption()).field("air", p.getAir());
            j.endObject();
        }
        BlockHitResult r = c.result;
        if (r != null && r.type == BlockHitResult.Type.ENTITY) {
            j.field("crosshair", r.entity.getEntityId());
        } else {
            j.field("crosshair", r == null ? "none" : r.type.name().toLowerCase());
        }
        j.key("entities").beginArray();
        for (Object o : run.world.loadedEntities) {
            Entity e = (Entity) o;
            if (e == p) {
                continue;
            }
            j.beginArray().value(e.getEntityId()).f64(e.x).f64(e.y).f64(e.z).value(e.removed).endArray();
        }
        j.endArray();
        ItemStack held = p.getMainHandStack();
        if (!held.isEmpty()) {
            j.key("held").beginArray().value(Item.getRawId(held.getItem())).value(held.getCount()).value(held.getDamage()).endArray();
        }
        ItemStack off = p.getOffHandStack();
        if (!off.isEmpty()) {
            j.key("off").beginArray().value(Item.getRawId(off.getItem())).value(off.getCount()).value(off.getDamage()).endArray();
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

    private static PacketByteBuf buf() {
        return new PacketByteBuf(Unpooled.buffer());
    }

    private static Wire wire(Packet<?> type, PacketByteBuf b) {
        byte[] out = new byte[b.readableBytes()];
        b.getBytes(b.readerIndex(), out);
        try {
            return new Wire(NetworkState.PLAY.getRawId(NetworkSide.CLIENTBOUND, type), out);
        } catch (Exception ex) {
            throw new IllegalStateException(ex);
        }
    }

    private static int angle(float a) {
        return MathHelper.floor(a * 256.0F / 360.0F);
    }

    static UUID uuid(int id, boolean player) {
        return player ? new UUID(0x706c6179L, id) : new UUID(0x656e74L, id);
    }

    /**
     * The server's spawn packets of a target ("player" also sends its tab-list entry first;
     * "painting" / "painting:Title:facing", "item_frame", "leash_knot" hang on the block at the
     * position, facing south unless given).
     */
    static List<Wire> spawn(String kind, int id, double x, double y, double z, float yaw) {
        List<Wire> out = new ArrayList<>();
        PacketByteBuf b = buf();
        if (kind.startsWith("painting")) {
            String[] k = (kind + ":Kebab:0").split(":");
            b.writeVarInt(id).writeUuid(uuid(id, false));
            b.writeString(k[1]);
            b.writeBlockPos(new BlockPos(MathHelper.floor(x), MathHelper.floor(y), MathHelper.floor(z)));
            b.writeByte(Integer.parseInt(k[2]));
            out.add(wire(new net.minecraft.network.packet.s2c.play.PaintingSpawnS2CPacket(), b));
            return out;
        }
        switch (kind) {
            case "player" -> {
                PacketByteBuf t = buf();
                t.writeVarInt(0).writeVarInt(1).writeUuid(uuid(id, true));
                t.writeString("p" + id).writeVarInt(0).writeVarInt(0).writeVarInt(0).writeBoolean(false);
                out.add(wire(new net.minecraft.network.packet.s2c.play.PlayerListS2CPacket(), t));
                b.writeVarInt(id).writeUuid(uuid(id, true));
                b.writeDouble(x).writeDouble(y).writeDouble(z);
                b.writeByte(angle(yaw)).writeByte(0);
                b.writeByte(0xff);
                out.add(wire(new net.minecraft.network.packet.s2c.play.PlayerSpawnS2CPacket(), b));
            }
            case "zombie", "pig", "sheep", "cow", "wolf", "villager", "chicken"
                    , "sheep@sheared", "sheep@red", "sheep@baby", "cow@baby", "pig@saddled", "pig@baby", "wolf@tamed" -> {
                String state = kind.contains("@") ? kind.substring(kind.indexOf('@') + 1) : "";
                kind = kind.contains("@") ? kind.substring(0, kind.indexOf('@')) : kind;
                b.writeVarInt(id).writeUuid(uuid(id, false));
                b.writeVarInt(EntityType.REGISTRY.getRawId(EntityType.REGISTRY.get(new Identifier(kind))));
                b.writeDouble(x).writeDouble(y).writeDouble(z);
                b.writeByte(angle(yaw)).writeByte(0).writeByte(angle(yaw));
                b.writeShort(0).writeShort(0).writeShort(0);
                // Entries (index, type, value): 12 the baby flag (boolean, type 6), 13 the sheep's
                // colour / sheared byte (type 0), the pig's saddle (boolean), the wolf's tame flags.
                switch (state) {
                    case "sheared" -> meta(b, 13, 0, 0x10);
                    case "red" -> meta(b, 13, 0, 14);
                    case "baby" -> meta(b, 12, 6, 1);
                    case "saddled" -> meta(b, 13, 6, 1);
                    case "tamed" -> meta(b, 13, 0, 0x04);
                    default -> {
                    }
                }
                b.writeByte(0xff);
                out.add(wire(new net.minecraft.network.packet.s2c.play.MobSpawnS2CPacket(), b));
            }
            case "shulker@peek0", "shulker@peek30", "shulker@peek100" -> {
                // On its block, attached below (entity data 12 face, 13 block, 14 peek).
                b.writeVarInt(id).writeUuid(uuid(id, false));
                b.writeVarInt(69);
                b.writeDouble(x).writeDouble(y).writeDouble(z);
                b.writeByte(angle(yaw)).writeByte(0).writeByte(angle(yaw));
                b.writeShort(0).writeShort(0).writeShort(0);
                b.writeByte(12);
                b.writeVarInt(10);
                b.writeVarInt(0);
                b.writeByte(13);
                b.writeVarInt(9);
                b.writeBoolean(true);
                b.writeBlockPos(new BlockPos(MathHelper.floor(x), MathHelper.floor(y), MathHelper.floor(z)));
                meta(b, 14, 0, Integer.parseInt(kind.substring(kind.indexOf("peek") + 4)));
                b.writeByte(0xff);
                out.add(wire(new net.minecraft.network.packet.s2c.play.MobSpawnS2CPacket(), b));
            }
            default -> {
                // "minecart:N": a minecart of kind N (object data); "item_frame:F[:item]": an item
                // frame facing F (horizontal index) holding an item ("map": a filled map, id 3).
                int data = kind.startsWith("minecart:") ? Integer.parseInt(kind.substring(9)) : 0;
                if (data > 0) {
                    kind = "minecart";
                }
                String framed = null;
                if (kind.startsWith("item_frame:")) {
                    String[] f = kind.split(":");
                    data = Integer.parseInt(f[1]);
                    framed = f.length > 2 ? f[2] : null;
                    kind = "item_frame";
                }
                int type = switch (kind) {
                    case "boat" -> 1;
                    case "minecart" -> 10;
                    case "armor_stand" -> 78;
                    case "end_crystal" -> 51;
                    case "item_frame" -> 71;
                    case "leash_knot" -> 77;
                    default -> throw new IllegalArgumentException(kind);
                };
                b.writeVarInt(id).writeUuid(uuid(id, false));
                b.writeByte(type);
                b.writeDouble(x).writeDouble(y).writeDouble(z);
                b.writeByte(0).writeByte(angle(yaw));
                b.writeInt(data);
                b.writeShort(0).writeShort(0).writeShort(0);
                out.add(wire(new net.minecraft.network.packet.s2c.play.EntitySpawnS2CPacket(), b));
                if (framed != null) {
                    // The frame's item: entity data 6 (an item stack, type 5).
                    PacketByteBuf m = buf();
                    m.writeVarInt(id);
                    m.writeByte(6);
                    m.writeVarInt(5);
                    m.writeItemStack(framed.equals("map") ? stack(358, 1, 3) : stack(260, 1, 0));
                    m.writeByte(0xff);
                    out.add(wire(new net.minecraft.network.packet.s2c.play.EntityTrackerUpdateS2CPacket(), m));
                }
            }
        }
        return out;
    }

    static Wire teleport(int id, double x, double y, double z, float yaw, boolean onGround) {
        PacketByteBuf b = buf();
        b.writeVarInt(id);
        b.writeDouble(x).writeDouble(y).writeDouble(z);
        b.writeByte(angle(yaw)).writeByte(0).writeBoolean(onGround);
        return wire(new net.minecraft.network.packet.s2c.play.EntityPositionS2CPacket(), b);
    }

    /** Relative move in 1/4096 blocks. */
    static Wire relMove(int id, int dx, int dy, int dz, boolean onGround) {
        PacketByteBuf b = buf();
        b.writeVarInt(id);
        b.writeShort(dx).writeShort(dy).writeShort(dz).writeBoolean(onGround);
        return wire(new net.minecraft.network.packet.s2c.play.EntityS2CPacket.MoveRelative(), b);
    }

    static Wire destroy(int id) {
        PacketByteBuf b = buf();
        b.writeVarInt(1).writeVarInt(id);
        return wire(new net.minecraft.network.packet.s2c.play.EntitiesDestroyS2CPacket(), b);
    }

    /** A byte entry of our entity data: index 0 the flags, 6 the living (hand) flags. */
    static Wire selfByte(int index, int value) {
        PacketByteBuf b = buf();
        b.writeVarInt(ME);
        b.writeByte(index);
        b.writeVarInt(0);
        b.writeByte(value).writeByte(0xff);
        return wire(new net.minecraft.network.packet.s2c.play.EntityTrackerUpdateS2CPacket(), b);
    }

    /**
     * The server's item cooldown (Yarn's misnamed {@code ChunkLoadDistanceS2CPacket}, the
     * cooldown packet: raw item id, ticks; 0 removes it).
     */
    static Wire cooldown(Item item, int ticks) {
        PacketByteBuf b = buf();
        b.writeVarInt(Item.getRawId(item));
        b.writeVarInt(ticks);
        return wire(new net.minecraft.network.packet.s2c.play.ChunkLoadDistanceS2CPacket(), b);
    }

    static Wire cooldown(int item, int ticks) {
        Harness.init();
        return cooldown(Item.byRawId(item), ticks);
    }

    static Wire velocity(int x, int y, int z) {
        PacketByteBuf b = buf();
        b.writeVarInt(ME);
        b.writeShort(x).writeShort(y).writeShort(z);
        return wire(new net.minecraft.network.packet.s2c.play.EntityVelocityUpdateS2CPacket(), b);
    }

    static Wire status(int id, int status) {
        PacketByteBuf b = buf();
        b.writeInt(id).writeByte(status);
        return wire(new net.minecraft.network.packet.s2c.play.EntityStatusS2CPacket(), b);
    }

    static Wire health(float health, int food, float saturation) {
        PacketByteBuf b = buf();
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
            int id = Item.getRawId(used.getItem());
            if (id == 373) {
                return stack(374, 1, 0);
            }
            if (id == 335) {
                return stack(325, 1, 0);
            }
            if (id == 282 || id == 413 || id == 436) {
                return stack(281, 1, 0);
            }
        }
        return after;
    }

    /** One entity data entry: index, type (0 byte, 6 boolean), a one-byte value. */
    private static void meta(PacketByteBuf b, int index, int type, int value) {
        b.writeByte(index);
        b.writeVarInt(type);
        b.writeByte(value);
    }

    /** The server sets our held slot. */
    static Wire heldSlot(int slot) {
        PacketByteBuf b = buf();
        b.writeByte(slot);
        return wire(new net.minecraft.network.packet.s2c.play.HeldItemChangeS2CPacket(), b);
    }

    /** A slot of our inventory window (36 + n = hotbar n). */
    static Wire slot(int slot, ItemStack stack) {
        PacketByteBuf b = buf();
        b.writeByte(0).writeShort(slot);
        b.writeItemStack(stack);
        return wire(new net.minecraft.network.packet.s2c.play.ScreenHandlerSlotUpdateS2CPacket(), b);
    }

    /**
     * The server's attack speed attribute for a held stack: base 4.0 and the stack's main-hand
     * modifiers ({@code ServerPlayerEntity} applies them when the held item changes; the tracker sends
     * the watched attribute).
     */
    static Wire attackSpeed(ItemStack held) {
        PacketByteBuf b = buf();
        b.writeVarInt(ME).writeInt(1);
        b.writeString("generic.attackSpeed").writeDouble(4.0);
        List<AttributeModifier> mods = new ArrayList<>(held.isEmpty() ? List.of()
                : held.getAttributes(EquipmentSlot.MAINHAND).get("generic.attackSpeed"));
        b.writeVarInt(mods.size());
        for (AttributeModifier m : mods) {
            b.writeUuid(m.getId());
            b.writeDouble(m.getAmount());
            b.writeByte(m.getOperation());
        }
        return wire(new net.minecraft.network.packet.s2c.play.EntityAttributesS2CPacket(), b);
    }

    static ItemStack stack(int item, int count, int damage, int... ench) {
        Harness.init();
        ItemStack s = new ItemStack(Item.byRawId(item), count, damage);
        for (int i = 0; i + 1 < ench.length; i += 2) {
            s.addEnchantment(Enchantment.byIndex(ench[i]), ench[i + 1]);
        }
        return s;
    }

    // ---- the live part ------------------------------------------------------------------------------

    /** As 1.8.9's: aim, target moves, the server's answers; plus the living flags and attributes. */
    static final class Live {
        private final long seed;
        private Rng rng;
        private List<Scenario.Tick> base;
        double aimJitter = 3.0;
        final List<Integer> followers = new ArrayList<>();
        final List<Integer> solid = new ArrayList<>();
        int aimAt = -1;
        double followChance, teleportChance, flagsChance, velocityChance, switchChance, resyncChance;
        /** The server's own living flags out of turn (it starts or stops our use). */
        double serverUseChance;
        int slots = 1;
        int finishMin = -1, finishMax = -1;
        int healthDelay;
        /**
         * A finish as a Paper server sends it (lab trace): status 9 alone, then on the next tick
         * the decremented stack's set_slot followed by the living flags of a use the client
         * restarted meanwhile (the held button), not a flags-0 packet.
         */
        boolean splitFinish;
        /** The server's cooldown of the finished item after its finish (chorus fruit: 20), 0: none. */
        int finishCooldown;
        /**
         * The server's own cooldown of a thrown ender pearl, the tick after the client started one
         * (the server's pearl use sets it again when the use packet arrives).
         */
        boolean echoPearlCooldown;
        private boolean pearlCooling;
        private int finishAt = -1, healthAt = -1, slotAt = -1;
        private ItemStack slotAfter;
        private int slotIndex;
        /** The hand of the use in progress (its finish answers for that hand's slot). */
        private boolean useOff;
        private boolean wasUsing;
        private ItemStack lastHeld;
        private int lastSlot;
        /** The server's view of our living flags, and pending changes (tick, value). */
        private int serverFlags;
        private final List<int[]> flagChanges = new ArrayList<>();
        /** The server's last positions of the entities it moves (1/4096 bookkeeping). */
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
            for (Object o : run.world.loadedEntities) {
                Entity e = (Entity) o;
                serverPos.put(e.getEntityId(), new double[] {e.x, e.y, e.z});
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
                    double x = p.x + fx * ahead - fz * side, z = p.z + fz * ahead + fx * side;
                    events.add(teleport(id, x, sp[1], z, p.yaw + 180.0F, true));
                    sp[0] = x;
                    sp[2] = z;
                } else if (rng.chance(followChance)) {
                    double ahead = 1.4 + rng.nextDouble() * 2.0;
                    double tx = p.x - Math.sin(yr) * ahead, tz = p.z + Math.cos(yr) * ahead;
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
            // The server's answer to a held stack the client changed itself.
            ItemStack held = p.getMainHandStack();
            int sel = p.inventory.selectedSlot;
            if (sel == lastSlot && (held.getItem() != lastHeld.getItem() || held.getDamage() != lastHeld.getDamage()
                    || held.getCount() != lastHeld.getCount())) {
                events.add(slot(36 + sel, held));
            }
            lastHeld = held.copy();
            lastSlot = sel;
            // The server's attack speed after its held item changed.
            if (held.getItem() != serverHeldItem) {
                serverHeldItem = held.getItem();
                ItemStack copy = held.copy();
                events.add(attackSpeed(copy));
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
            // The server's living flags follow the client's use (it starts / stops its own when our
            // packets arrive) 1-3 ticks later; sometimes it starts or stops one by itself.
            boolean using = p.method_13061();
            if (using) {
                useOff = p.method_13062() == net.minecraft.util.Hand.OFF_HAND;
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
            boolean finishing = finishAt >= 0 && next + 1 == finishAt;
            if (slotAt == next) {
                // The split finish's second half: the set_slot, then the restarted use's flags.
                slotAt = -1;
                events.add(slot(slotIndex, slotAfter));
                if (using) {
                    serverFlags = 1;
                    events.add(selfByte(6, 1));
                }
                flagChanges.clear();
            }
            if (finishing) {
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
                    events.add(selfByte(6, 0));
                    events.add(slot(usedSlot, after));
                }
                if (finishCooldown > 0) {
                    events.add(cooldown(used.getItem(), finishCooldown));
                }
                if (used.getItem() instanceof net.minecraft.item.FoodItem) {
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
                            events.add(selfByte(6, serverFlags));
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
            boolean pearl = p.getItemCooldownManager().method_11382(net.minecraft.item.Items.ENDER_PEARL);
            if (echoPearlCooldown && pearl && !pearlCooling) {
                events.add(cooldown(net.minecraft.item.Items.ENDER_PEARL, 20));
            }
            pearlCooling = pearl;
            float yaw = t.yaw(), pitch = t.pitch();
            Entity target = aimAt < 0 ? null : run.world.getEntityById(aimAt);
            if (target != null) {
                double ex = p.x, ey = p.y + p.getEyeHeight(), ez = p.z;
                double tx = target.x, ty = target.y + target.height * (0.2 + rng.nextDouble() * 0.6), tz = target.z;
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

    /** The held stacks at setup: the slots and the server's attack speed for slot 0. */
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
            case 1 -> stack(268, 1, 0);
            case 2 -> stack(276, 1, 0);
            case 3 -> stack(276, 1, 0, 19, 1);
            case 4 -> stack(276, 1, 0, 19, 2);
            case 5 -> stack(280, 1, 0, 19, 1);
            case 6 -> stack(276, 1, 0, 16, 1 + rng.nextInt(5));
            case 7 -> stack(286, 1, 0, 19, 1, 16, 2);
            case 8 -> stack(279, 1, 0);
            default -> stack(4, 16, 0);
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
            s.setup.addAll(spawn(kind, id, 0.5 + fx * ahead - fz * side, 64, 0.5 + fz * ahead + fx * side, yaw + 180.0F));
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
        // Some cases click at a rate the cooldown never fills, some wait for it.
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
            case 0 -> stack(364, 5, 0);   // cooked beef
            case 1 -> stack(322, 3, 0);   // golden apple
            case 2 -> stack(322, 2, 1);   // enchanted golden apple
            case 3 -> stack(373, 1, 0);   // potion (no Potion tag: water bottle)
            case 4 -> stack(335, 1, 0);   // milk bucket
            case 5 -> stack(442, 1, 0);   // shield
            case 6 -> stack(261, 1, 0);   // bow (with arrows)
            case 7 -> stack(332, 16, 0);  // snowball (thrown)
            case 8 -> stack(276, 1, 0);   // a 1.9+ sword: no use
            default -> stack(260, 4, 0);  // apple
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
            s.setup.add(slot(9, stack(262, 16, 0)));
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
            s.setup.addAll(spawn("player", 100, 0.5 - Math.sin(yr) * 2.5, 64, 0.5 + Math.cos(yr) * 2.5, yaw + 180.0F));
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

    // ---- hand cases -----------------------------------------------------------------------------------

    private static Scenario attackCase(String name, String target, ItemStack held, Scenario.GameMode mode, boolean sprintKey,
            int attackTick, int again, String desc) {
        Scenario sc = flat(name, 0.0F).desc(desc);
        sc.mode(mode);
        if (mode == Scenario.GameMode.SPECTATOR) {
            sc.flying(true);
        }
        Setup s = setupOf(sc, "attack");
        s.setup.addAll(spawn(target, 100, 0.5, 64, 3.3, 180.0F));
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
        out.add(attackCase("attack_player_weak", "player", stack(276, 1, 0), sv, true, 3, 3,
                "a sword attack below full strength: no sprint knockback, no slow-down"));
        out.add(attackCase("attack_player_double_tap", "player", null, sv, false, 8, 14,
                "sprint by double tap: the hit ends the sprint (stop_sprinting)"));
        out.add(attackCase("attack_zombie_sprint", "zombie", null, sv, true, 8, 14, "a mob is not hurt on the client"));
        out.add(attackCase("attack_player_knockback_walk", "player", stack(276, 1, 0, 19, 1), sv, false, 1, 20,
                "knockback I while walking, strength low and full"));
        out.add(attackCase("attack_boat_sprint", "boat", null, sv, true, 6, 14, "a boat is hurt on the client"));
        out.add(attackCase("attack_minecart_sprint", "minecart", null, sv, true, 6, 14, "a minecart is hurt on the client"));
        out.add(attackCase("attack_crystal_sprint", "end_crystal", null, sv, true, 6, 14, "an end crystal is hurt on the client"));
        out.add(attackCase("attack_armor_stand_sprint", "armor_stand", null, sv, true, 6, 14, "an armor stand is not"));
        out.add(attackCase("attack_painting_sprint", "painting", null, sv, true, 6, 14,
                "a painting takes the hit in handleAttack: no slow-down"));
        out.add(attackCase("attack_painting_pool_north", "painting:Pool:2", null, sv, true, 6, 14,
                "a 2x1 painting facing the player"));
        out.add(attackCase("attack_painting_pointer", "painting:Pointer:0", null, sv, true, 6, 14, "a 4x4 painting"));
        out.add(attackCase("attack_item_frame_sprint", "item_frame", null, sv, true, 6, 14,
                "an item frame takes the hit in handleAttack"));
        out.add(attackCase("attack_leash_knot_sprint", "leash_knot", null, sv, true, 6, 14, "a leash knot too"));
        out.add(attackCase("attack_player_creative", "player", stack(276, 1, 0), cr, true, 8, 14, "creative"));
        out.add(attackCase("attack_player_axe", "player", stack(279, 1, 0), sv, true, 8, 16, "an axe (attack speed 0.8)"));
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
        s.setup.addAll(spawn("player", 100, 0.5, 64, 3.3, 180.0F));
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
        s.setup.addAll(spawn(target, 100, 0.5, 64, 2.0, 180.0F));
        hold(s, stack(364, 5, 0), null);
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
        s.setup.addAll(spawn(target, 100, 0.5, 64, 2.0, 180.0F));
        hold(s, held, null);
        s.setup.add(health(20.0F, 10, 0.0F));
        for (int i = 0; i < 16; i++) {
            sc.ticks.add(new Scenario.Tick(i >= 5 && i < 8 ? USE : 0, 0.0F, 30.0F, List.of()));
        }
        return sc;
    }

    /**
     * An attack straight ahead (pitch 0) at a chicken 1.5 blocks away, low enough that only eyes
     * at 0.4 see it: the elytra flag the server set keeps the eyes at 0.4 (PlayerEntity.getEyeHeight while isElytraFlying).
     */
    private static Scenario eyeCase(String name, boolean glide, boolean crawl, String desc) {
        Scenario sc = flat(name, 0.0F).desc(desc);
        if (crawl) {
            // A one-block gap: neither the standing nor the crouching box fits (swimming pose).
            sc.fill(-2, 65, -2, 2, 65, 4, 1, 0);
        }
        Setup s = setupOf(sc, "attack");
        s.setup.addAll(spawn("chicken", 100, 0.5, 64, 2.0, 180.0F));
        if (glide) {
            s.setup.add(slot(6, stack(443, 1, 0)));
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
        out.add(mobCase("mob_lead_pig", "pig", stack(420, 5, 0), "a lead on a pig: leashed on the client, one lead less"));
        out.add(mobCase("mob_saddle_pig", "pig", stack(329, 1, 0), "a saddle on a pig"));
        out.add(mobCase("mob_shears_sheep", "sheep", stack(359, 1, 0), "shears on a sheep"));
        out.add(mobCase("mob_dye_sheep", "sheep", stack(351, 5, 1), "red dye on a white sheep"));
        out.add(mobCase("mob_wheat_cow", "cow", stack(296, 5, 0), "wheat on an adult cow: breeding"));
        out.add(mobCase("mob_wheat_sheep", "sheep", stack(296, 5, 0), "wheat on a sheep"));
        out.add(mobCase("mob_bucket_cow", "cow", stack(325, 1, 0), "a bucket on a cow: milk"));
        out.add(mobCase("mob_name_tag_pig", "pig", stack(421, 5, 0), "an unnamed name tag on a pig"));
        out.add(mobCase("mob_beef_villager", "villager", stack(364, 5, 0), "a villager: the trade screen (server), no item use"));
        out.add(mobCase("mob_beef_wolf", "wolf", stack(364, 5, 0), "beef on a wild wolf (not its food while wild)"));
        out.add(mobCase("mob_bone_wolf", "wolf", stack(352, 5, 0), "a bone on a wild wolf (taming is the server's)"));
        out.add(mobCase("mob_shears_pig", "pig", stack(359, 1, 0), "shears on a pig: nothing"));
        // Mobs that are not fresh (their state in the spawn's entity data).
        out.add(mobCase("mob_shears_sheep_sheared", "sheep@sheared", stack(359, 1, 0), "shears on a sheared sheep"));
        out.add(mobCase("mob_dye_sheep_red", "sheep@red", stack(351, 5, 1), "red dye on a red sheep"));
        out.add(mobCase("mob_wheat_cow_baby", "cow@baby", stack(296, 5, 0), "wheat on a baby cow"));
        out.add(mobCase("mob_saddle_pig_saddled", "pig@saddled", stack(329, 1, 0), "a saddle on a saddled pig"));
        out.add(mobCase("mob_saddle_pig_baby", "pig@baby", stack(329, 1, 0), "a saddle on a baby pig"));
        out.add(mobCase("mob_shears_sheep_baby", "sheep@baby", stack(359, 1, 0), "shears on a baby sheep"));
        out.add(mobCase("mob_bone_wolf_tamed", "wolf@tamed", stack(352, 5, 0), "a bone on a tamed wolf (another owner)"));
        out.add(mobCase("mob_lead_pig_baby", "pig@baby", stack(420, 5, 0), "a lead on a baby pig"));

        return out;
    }

    static List<Scenario> interactCases() {
        List<Scenario> out = new ArrayList<>();
        out.add(interactCase("interact_boat", "boat", false, "a boat's interact is handled: no item use"));
        out.add(interactCase("interact_boat_sneaking", "boat", true, "sneaking: the boat passes, the beef is eaten"));
        out.add(interactCase("interact_minecart", "minecart", false, "a rideable minecart: handled"));
        out.add(interactCase("interact_minecart_sneaking", "minecart", true, "sneaking: passes"));
        out.add(interactCase("interact_minecart_chest", "minecart:1", false, "a chest minecart: handled"));
        out.add(interactCase("interact_minecart_tnt", "minecart:3", false, "a TNT minecart: not handled"));
        out.add(interactCase("interact_minecart_command", "minecart:6", false, "a command block minecart: not handled"));
        out.add(interactCase("interact_armor_stand", "armor_stand", false, "an armor stand handles interact-at"));
        out.add(interactCase("interact_item_frame", "item_frame", false, "an item frame: handled"));
        out.add(interactCase("interact_leash_knot", "leash_knot", false, "a leash knot: handled"));
        out.add(interactCase("interact_zombie", "zombie", false, "a zombie: not handled, the beef is eaten"));
        out.add(interactCase("interact_player", "player", false, "another player: not handled"));
        return out;
    }

    static List<Scenario> attackGolden() {
        List<Scenario> out = attackCases();
        out.addAll(interactCases());
        out.addAll(mobCases());
        out.add(eyeCase("eye_gliding_flag_chicken", true, false,
                "the server's fall-flying flag with an elytra worn: the pick from eyes at 0.4"));
        out.add(eyeCase("eye_standing_chicken", false, false, "standing: the eyes at 1.62 miss the chicken"));
        for (int i = 0; i < ATTACK_FUZZ; i++) {
            out.add(attackFuzz(1, i, 60));
        }
        out.addAll(aimCases());
        out.addAll(digStopCases());
        out.addAll(respawnCases());
        out.addAll(horseCases());
        out.addAll(cakeCases());
        out.addAll(horseItemCases());
        out.addAll(respawnStepCases());
        out.addAll(respawnStateCases());
        return out;
    }

    /**
     * What a respawn leaves of the old player's box, health and air (appended cases):
     * {@code MinecraftClient.setDimensionAndSpawn} copies the entity data, then
     * {@code PlayerEntity.afterSpawn} gives it the standing size and heals the new player to its maximum (20: the attributes
     * are not copied). The absorption and the air stay the old ones; the client's own tick then fills
     * the air at once on land and runs it down under water. The cases record health, absorption, air.
     */
    static List<Scenario> respawnStateCases() {
        List<Scenario> out = new ArrayList<>();
        // Carpet under an upper trapdoor: 1.75 blocks, room for the sneaking box (1.65) only.
        Scenario low = respawnStateCase("respawn_sneak_ceiling", FORWARD | SNEAK, 64.0625, -6.35,
                "sneaking under a 1.75 block ceiling through a respawn: the standing box until the first tick's end");
        low.fill(-3, 64, -9, 3, 64, 4, 171, 0);
        low.fill(-3, 65, -9, 3, 65, 4, 96, 8);
        low.spawn(0.5, 64.0625, 0.5, 0.0F, 10.0F);
        out.add(low);
        Scenario sc = respawnStateCase("respawn_low_health", FORWARD, 64.0, -6.5,
                "health 4 and absorption 3 with a maximum of 30: health 20 at the respawn, the absorption stays");
        Setup s = of(sc);
        s.setup.add(attribute("generic.maxHealth", 20.0, 0.5));
        s.setup.add(health(4.0F, 20, 0.0F));
        s.setup.add(selfFloat(11, 3.0F));
        out.add(sc);
        sc = respawnStateCase("respawn_low_air", FORWARD, 64.0, -6.5,
                "air 40 through a respawn on land: full again after the first tick");
        // One more in the respawn's tick, which the player's own tick has not filled yet.
        sc.ticks.set(8, new Scenario.Tick(FORWARD, 0.0F, 10.0F, List.of(selfVarInt(1, 40), sc.ticks.get(8).events().get(0),
                sc.ticks.get(8).events().get(1))));
        out.add(sc);
        sc = respawnStateCase("respawn_low_air_water", 0, 64.0, -6.5,
                "air 40 through a respawn under water: the old air stays and runs down on the client");
        sc.fill(-8, 64, -12, 8, 69, 8, 9, 0);
        of(sc).setup.add(selfVarInt(1, 40));
        out.add(sc);
        return out;
    }

    /** {@code keys} for 8 ticks, the respawn and the position (0.5, y, z) at tick 8, {@code keys} on. */
    private static Scenario respawnStateCase(String name, int keys, double y, double z, String desc) {
        Scenario sc = flat(name, 0.0F).desc(desc);
        setupOf(sc, "attack").self = true;
        for (int i = 0; i < 16; i++) {
            List<Scenario.Event> ev = i == 8 ? List.of(new Respawn(respawn()), new Lazy(run -> position(run, 0.5, y, z, 0.0F, 10.0F))) : List.of();
            sc.ticks.add(new Scenario.Tick(keys, 0.0F, 10.0F, ev));
        }
        return sc;
    }

    /**
     * Items on the horse family (appended cases): {@code MobEntity.interact}'s leash checks, then the
     * kind's {@code interactMob}: horses, donkeys, mules, llamas, zombie and skeleton horses with spawn
     * eggs, foods (a baby, a hurt one, an untamed one with anything but hay; llamas wheat and hay),
     * armour, chests, saddles, leads, name tags with and without a custom name, an empty hand.
     */
    static List<Scenario> horseItemCases() {
        List<Scenario> out = new ArrayList<>();
        ItemStack wheat = stack(296, 1, 0), hay = stack(170, 1, 0), golden = stack(396, 1, 0), sugar = stack(353, 1, 0);
        ItemStack armour = stack(417, 1, 0), saddle = stack(329, 1, 0), chest = stack(54, 1, 0);
        ItemStack lead = stack(420, 1, 0), egg = stack(383, 1, 0), plainTag = stack(421, 1, 0);
        ItemStack namedTag = stack(421, 1, 0).setCustomName("Ghast");
        Object[][] cases = {
            {"horse", "", wheat, "wheat on an untamed horse: fed"},
            {"horse", "", hay, "hay on an untamed full horse: the angry sound"},
            {"horse", "hurt", hay, "hay on a hurt horse: fed"},
            {"horse", "tame", golden, "a golden carrot on a tamed adult (age 1 on the client): on its back"},
            {"horse", "baby", hay, "hay on a baby: fed"},
            {"horse", "tame,baby", armour, "armour on a tamed baby: handled"},
            {"horse", "tame", saddle, "a saddle on a tamed adult: handled"},
            {"horse", "tame,saddled", saddle, "a saddled horse: on its back"},
            {"horse", "", lead, "a lead: leashed, one less"},
            {"horse", "", egg, "a spawn egg: handled"},
            {"horse", "tame", namedTag, "a named name tag: used"},
            {"horse", "tame", plainTag, "a name tag without a name: on its back"},
            {"donkey", "", null, "an untamed donkey: on its back"},
            {"donkey", "", sugar, "sugar on an untamed donkey: fed"},
            {"donkey", "", armour, "armour on an untamed donkey: the angry sound"},
            {"donkey", "tame", chest, "a chest on a tamed donkey: on, one less"},
            {"donkey", "tame,chest", chest, "a donkey with a chest: on its back"},
            {"donkey", "baby", chest, "a chest on an untamed baby donkey: the angry sound"},
            {"mule", "tame", hay, "hay on a tamed full mule: on its back"},
            {"mule", "tame", saddle, "a saddle on a tamed mule: handled"},
            {"llama", "", hay, "hay on an untamed llama: fed"},
            {"llama", "tame", wheat, "wheat on a tamed full llama: on its back"},
            {"llama", "", sugar, "sugar on an untamed llama: the angry sound"},
            {"llama", "baby", null, "a baby llama: not handled"},
            {"llama", "tame", chest, "a chest on a tamed llama: on, one less"},
            {"zombie_horse", "", null, "an untamed zombie horse: not handled"},
            {"zombie_horse", "", namedTag, "a named name tag on an untamed zombie horse: used"},
            {"zombie_horse", "tame", null, "a tamed zombie horse: on its back"},
            {"skeleton_horse", "tame", saddle, "a saddle on a tamed skeleton horse: handled"},
            {"skeleton_horse", "tame", lead, "a lead on a skeleton horse: not leashable, on its back"},
            {"skeleton_horse", "tame,baby", null, "a tamed baby skeleton horse: not handled"},
        };
        int n = 0;
        for (Object[] c : cases) {
            String kind = (String) c[0], state = (String) c[1];
            Scenario sc = flat("mob_horse_" + kind + "_" + (n++), 0.0F).desc((String) c[3]);
            Setup s = setupOf(sc, "attack");
            s.setup.add(horseOf(100, kind, state, 0.5, 64, 2.0, 135.0F, 22.5F));
            hold(s, (ItemStack) c[2], null);
            s.setup.add(health(20.0F, 10, 0.0F));
            for (int i = 0; i < 16; i++) {
                sc.ticks.add(new Scenario.Tick(i >= 5 && i < 8 ? USE : 0, 0.0F, 30.0F, List.of()));
            }
            out.add(sc);
        }
        Scenario leashed = flat("mob_horse_leashed_mine", 0.0F).desc("our own leash: it comes off, handled");
        Setup s = setupOf(leashed, "attack");
        s.setup.add(horseOf(100, "horse", "", 0.5, 64, 2.0, 135.0F, 22.5F));
        PacketByteBuf b = buf();
        b.writeInt(100).writeInt(ME);
        s.setup.add(wire(new net.minecraft.network.packet.s2c.play.EntityAttachS2CPacket(), b));
        hold(s, null, null);
        s.setup.add(health(20.0F, 10, 0.0F));
        for (int i = 0; i < 16; i++) {
            leashed.ticks.add(new Scenario.Tick(i >= 5 && i < 8 ? USE : 0, 0.0F, 30.0F, List.of()));
        }
        out.add(leashed);
        return out;
    }

    /**
     * A cake bite (appended cases): {@code CakeBlock.onUse} eats on the client too when the player can
     * eat ({@code HungerManager.add(2, 0.1)} and the next bite), before the server's health update. Food
     * 5 is too little to sprint; the bite in the click tick makes it 7, so the held sprint key starts
     * the sprint in that same tick. A cake 3 blocks ahead, one click at tick 2.
     */
    static List<Scenario> cakeCases() {
        List<Scenario> out = new ArrayList<>();
        out.add(cakeCase("cake_bite_sprints", null, "an empty hand bites: food 7, the sprint starts in the click tick"));
        out.add(cakeCase("cake_bite_stick_sprints", stack(280, 1, 0), "a stick in the hand bites too"));
        return out;
    }

    private static Scenario cakeCase(String name, ItemStack held, String desc) {
        Scenario sc = flat(name, 0.0F).desc(desc);
        sc.block(0, 64, 3, 92, 0);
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
     * Right clicks on a horse (appended cases): {@code HorseBaseEntity.interactMob} on the client. With
     * an empty hand or an item it does not read, an adult without a passenger takes the player
     * ({@code AbstractHorseEntity}'s seat method sets the player's yaw and pitch to the horse's before
     * the tick's movement packet; the server seats it), an untamed one answers an item with its angry
     * sound, a tamed adult opens its inventory to a sneaking player, a baby refuses. The horse stands
     * 1.5 blocks ahead, turned to 135 degrees with a pitch of 22.5.
     */
    static List<Scenario> horseCases() {
        List<Scenario> out = new ArrayList<>();
        ItemStack stick = stack(280, 1, 0);
        out.add(horseCase("mob_horse_empty", "", null, false, false, "an untamed adult: the player is put on its back"));
        out.add(horseCase("mob_horse_tame_empty", "tame", null, false, false, "a tamed adult: on its back"));
        out.add(horseCase("mob_horse_tame_sneak", "tame", null, true, false, "a tamed adult, sneaking: its inventory, no snap"));
        out.add(horseCase("mob_horse_untamed_sneak", "", null, true, false, "an untamed adult, sneaking: on its back"));
        out.add(horseCase("mob_horse_baby_empty", "baby", null, false, false, "a baby: not handled"));
        out.add(horseCase("mob_horse_stick", "", stick, false, false, "a stick on an untamed horse: the angry sound, no snap"));
        out.add(horseCase("mob_horse_tame_stick", "tame", stick, false, false, "a stick on a tamed horse: on its back"));
        out.add(horseCase("mob_horse_baby_stick", "baby", stick, false, false, "a stick on an untamed baby: the angry sound"));
        out.add(horseCase("mob_horse_ridden", "", null, false, true, "a horse another mob rides: not handled"));
        out.add(horseCase("mob_horse_ridden_stick", "", stick, false, true, "a stick on a ridden horse: not handled"));
        return out;
    }

    private static Scenario horseCase(String name, String state, ItemStack held, boolean sneak, boolean ridden, String desc) {
        Scenario sc = flat(name, 0.0F).desc(desc);
        Setup s = setupOf(sc, "attack");
        s.setup.add(horse(100, state, 0.5, 64, 2.0, 135.0F, 22.5F));
        if (ridden) {
            s.setup.addAll(spawn("zombie", 101, 0.5, 64, 2.0, 0.0F));
            PacketByteBuf b = buf();
            b.writeVarInt(100);
            b.writeVarInt(1);
            b.writeVarInt(101);
            s.setup.add(wire(new net.minecraft.network.packet.s2c.play.SetPassengersS2CPacket(), b));
        }
        hold(s, held, null);
        s.setup.add(health(20.0F, 10, 0.0F));
        for (int i = 0; i < 16; i++) {
            int keys = (i >= 5 && i < 8 ? USE : 0) | (sneak ? SNEAK : 0);
            sc.ticks.add(new Scenario.Tick(keys, 0.0F, 30.0F, List.of()));
        }
        return sc;
    }

    /**
     * A horse the server spawns ({@code minecraft:horse}) with its entity data: 13 the horse flags (2
     * tame), 12 the baby flag. {@code state}: "", "tame", "baby".
     */
    static Wire horse(int id, String state, double x, double y, double z, float yaw, float pitch) {
        return horseOf(id, "horse", state, x, y, z, yaw, pitch);
    }

    /**
     * A horse-family mob of registry name {@code kind} with its entity data: 13 the flags ("tame" 2,
     * "saddled" 4), 12 the baby flag ("baby"), 15 the chest of donkeys, mules and llamas ("chest"), 7 a
     * health of 1 ("hurt").
     */
    static Wire horseOf(int id, String kind, String state, double x, double y, double z, float yaw, float pitch) {
        PacketByteBuf b = buf();
        b.writeVarInt(id).writeUuid(uuid(id, false));
        b.writeVarInt(EntityType.REGISTRY.getRawId(EntityType.REGISTRY.get(new Identifier(kind))));
        b.writeDouble(x).writeDouble(y).writeDouble(z);
        b.writeByte(angle(yaw)).writeByte(angle(pitch)).writeByte(angle(yaw));
        b.writeShort(0).writeShort(0).writeShort(0);
        int flags = (state.contains("tame") ? 2 : 0) | (state.contains("saddled") ? 4 : 0);
        if (flags != 0) {
            meta(b, 13, 0, flags);
        }
        if (state.contains("baby")) {
            meta(b, 12, 6, 1);
        }
        if (state.contains("chest")) {
            meta(b, 15, 6, 1);
        }
        if (state.contains("hurt")) {
            b.writeByte(7);
            b.writeVarInt(2);
            b.writeFloat(1.0F);
        }
        b.writeByte(0xff);
        return wire(new net.minecraft.network.packet.s2c.play.MobSpawnS2CPacket(), b);
    }

    /**
     * A respawn of the living player into its own dimension (appended cases), followed by the server's
     * position in the same tick. {@code setDimensionAndSpawn} gives the new player all of the old
     * player's entity data ({@code writeUpdatedEntries}: the flags byte with the sprint and fall-flying
     * bits) but nothing else: its last sent sneak / sprint states start false, its attributes and food
     * level are the defaults (no sprint modifier, food 20 until the server's health update). Keys:
     * {@code before} for 8 ticks, then {@code after}, a pause of 3 ticks at tick 16, then {@code after}
     * again.
     */
    static List<Scenario> respawnCases() {
        List<Scenario> out = new ArrayList<>();
        int sprint = FORWARD | SPRINT;
        out.add(respawnCase("respawn_sprinting", false, 20, sprint, sprint,
                "sprinting through a respawn: the sprint flag stays without its modifier and is sent again"));
        out.add(respawnCase("respawn_sprint_then_walk", false, 20, sprint, FORWARD,
                "sprinting before a respawn, walking after it: the flag alone keeps the sprint"));
        out.add(respawnCase("respawn_speed_sprinting", true, 20, sprint, sprint,
                "sprinting with a server speed attribute: the new player starts from the default attribute"));
        out.add(respawnCase("respawn_hungry_sprinting", false, 6, sprint, sprint,
                "too hungry to sprint before a respawn: the new player's food is 20 until the server's update"));
        out.add(respawnCase("respawn_sneaking", false, 20, FORWARD | SNEAK, FORWARD | SNEAK,
                "sneaking through a respawn: the sneak state is sent again"));
        out.add(respawnCase("respawn_sneak_released", false, 20, FORWARD | SNEAK, FORWARD,
                "sneaking before a respawn, released in its tick"));
        out.add(respawnGlideCase());
        return out;
    }

    private static Scenario respawnCase(String name, boolean speed, int food, int before, int after, String desc) {
        Scenario sc = flat(name, 0.0F).desc(desc);
        Setup s = setupOf(sc, "attack");
        if (speed) {
            s.setup.add(movementSpeed(0.13, 0.4));
        }
        if (food != 20) {
            s.setup.add(health(20.0F, food, 0.0F));
        }
        for (int i = 0; i < 26; i++) {
            int keys = i < 8 ? before : i >= 16 && i < 19 ? 0 : after;
            List<Scenario.Event> ev = i == 8
                    ? List.of(new Respawn(respawn()), new Lazy(run -> position(run, 0.5, 64.0, -6.5, 0.0F, 0.0F)))
                    // The server's health update a few ticks after the respawn.
                    : i == 12 && food != 20 ? List.of(health(20.0F, food, 0.0F))
                    : List.of();
            sc.ticks.add(new Scenario.Tick(keys, 0.0F, 10.0F, ev));
        }
        return sc;
    }

    /**
     * Gliding through a respawn: the fall-flying bit comes with the entity data, and only the server's
     * next flags byte clears it (the client never does), so the new player glides on, on the ground too.
     */
    private static Scenario respawnGlideCase() {
        Scenario sc = new Scenario("respawn_gliding").spawn(0.5, 80, 0.5, 0.0F, 20.0F)
                .desc("gliding through a respawn: the fall-flying flag stays until the server's flags byte");
        sc.fill(-24, 63, -24, 24, 63, 24, 1, 0);
        Setup s = setupOf(sc, "attack");
        s.setup.add(slot(6, stack(443, 1, 0)));
        s.setup.add(selfByte(0, 0x80));
        for (int i = 0; i < 40; i++) {
            List<Scenario.Event> ev = i == 8
                    ? List.of(new Respawn(respawn()), new Lazy(run -> position(run, 0.5, 70.0, -6.5, 0.0F, 0.0F)))
                    : i == 34 ? List.of(selfByte(0, 0)) : List.of();
            sc.ticks.add(new Scenario.Tick(FORWARD, 0.0F, 20.0F, ev));
        }
        return sc;
    }

    /**
     * The first tick of a new player after a respawn (appended cases): {@code field_14951} starts true
     * on every new client player and copies the (off) auto-jump option only at the end of the first
     * {@code sendMovementPackets}, so the auto-jump test runs after the first tick's move. A step
     * 0.5 to 1.2 high ahead forces a jump into the next tick. The new player starts with no velocity
     * (its first move has no fall, so it is not on the ground after it), its movement speed field is
     * still 0 and it accelerates as in the air: only a server velocity in the respawn tick that moves
     * it down onto the floor and more than about 0.032 sideways passes the test's gates. Walking
     * forward all along; the step is in front of the respawn position. Velocities in 1/8000.
     */
    static List<Scenario> respawnStepCases() {
        List<Scenario> out = new ArrayList<>();
        out.add(respawnStepCase("respawn_step_auto_jump", 1, true, 0, -800, 6400,
                "a 1-block step ahead after a push down and forward: the auto-jump test forces a jump"));
        out.add(respawnStepCase("respawn_step_wall", 2, true, 0, -800, 6400,
                "a 2-block wall ahead after the same push: too high, no jump"));
        out.add(respawnStepCase("respawn_step_slab", -1, true, 0, -800, 6400,
                "a bottom slab ahead after the same push: 0.5 high, no jump"));
        out.add(respawnStepCase("respawn_step_side_push", 1, true, 2400, -800, 6400,
                "a 1-block step ahead after a diagonal push: the test follows the move"));
        out.add(respawnStepCase("respawn_step_short_move", 1, true, 0, -800, 0,
                "a push only down: on the ground, but the first move is too short, no jump"));
        out.add(respawnStepCase("respawn_step_level_push", 1, true, 0, 0, 6400,
                "a push only forward: the first move does not land, no jump"));
        out.add(respawnStepCase("respawn_step_unpushed", 1, false, 0, 0, 0,
                "a 1-block step ahead with no push: no jump"));
        return out;
    }

    /** {@code height} 1 or 2: stone blocks at z -5; -1: a bottom stone slab there. */
    private static Scenario respawnStepCase(String name, int height, boolean push, int vx, int vy, int vz,
            String desc) {
        Scenario sc = flat(name, 0.0F).desc(desc);
        if (height < 0) {
            sc.fill(-2, 64, -5, 2, 64, -5, 44, 0);
        } else {
            sc.fill(-2, 64, -5, 2, 63 + height, -5, 1, 0);
        }
        setupOf(sc, "attack");
        for (int i = 0; i < 20; i++) {
            List<Scenario.Event> ev = i == 8
                    ? push
                            ? List.of(new Respawn(respawn()), new Lazy(run -> position(run, 0.5, 64.0, -6.5, 0.0F, 0.0F)),
                                    velocity(vx, vy, vz))
                            : List.of(new Respawn(respawn()), new Lazy(run -> position(run, 0.5, 64.0, -6.5, 0.0F, 0.0F)))
                    : List.of();
            sc.ticks.add(new Scenario.Tick(FORWARD, 0.0F, 10.0F, ev));
        }
        return sc;
    }

    /** The server's respawn packet into the overworld, survival, as the join set it up. */
    static Wire respawn() {
        PacketByteBuf b = buf();
        b.writeInt(0);
        b.writeByte(2);
        b.writeByte(0);
        b.writeString("flat");
        return wire(new net.minecraft.network.packet.s2c.play.PlayerRespawnS2CPacket(), b);
    }

    /** The server's absolute position for us (no relative flags) with the next teleport id. */
    static Wire position(Harness.Run run, double x, double y, double z, float yaw, float pitch) {
        PacketByteBuf b = buf();
        b.writeDouble(x);
        b.writeDouble(y);
        b.writeDouble(z);
        b.writeFloat(yaw);
        b.writeFloat(pitch);
        b.writeByte(0);
        b.writeVarInt(run.nextTeleportId++);
        return wire(new net.minecraft.network.packet.s2c.play.PlayerPositionLookS2CPacket(), b);
    }

    /** The server's movement speed attribute for us: a base and one multiplying modifier (a potion's). */
    static Wire movementSpeed(double base, double multiply) {
        return attribute("generic.movementSpeed", base, multiply);
    }

    /** An attribute of ours: a base and one multiplying modifier. */
    private static Wire attribute(String key, double base, double multiply) {
        PacketByteBuf b = buf();
        b.writeVarInt(ME);
        b.writeInt(1);
        b.writeString(key);
        b.writeDouble(base);
        b.writeVarInt(1);
        b.writeUuid(UUID.fromString("91aeaa56-376b-4498-935b-2f7f68070635"));
        b.writeDouble(multiply);
        b.writeByte(2);
        return wire(new net.minecraft.network.packet.s2c.play.EntityAttributesS2CPacket(), b);
    }

    /** A float entry of our entity data: index 11 the absorption. */
    static Wire selfFloat(int index, float value) {
        PacketByteBuf b = buf();
        b.writeVarInt(ME);
        b.writeByte(index);
        b.writeVarInt(2);
        b.writeFloat(value).writeByte(0xff);
        return wire(new net.minecraft.network.packet.s2c.play.EntityTrackerUpdateS2CPacket(), b);
    }

    /** An integer entry of our entity data: index 1 the air. */
    static Wire selfVarInt(int index, int value) {
        PacketByteBuf b = buf();
        b.writeVarInt(ME);
        b.writeByte(index);
        b.writeVarInt(1);
        b.writeVarInt(value);
        b.writeByte(0xff);
        return wire(new net.minecraft.network.packet.s2c.play.EntityTrackerUpdateS2CPacket(), b);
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
        s.setup.addAll(spawn("player", 100, 0.5, 64, 3.3, 180.0F));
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
     * (empty, with an apple, with a map; facing the player and side on), paintings (1 x 1, 2 x 1,
     * 4 x 3, 4 x 4), a leash knot and shulkers (closed and open), each aim a random point around
     * the box (edges, near misses); the 4 x 4 painting's corners are out of reach.
     */
    static List<Scenario> aimCases() {
        List<Scenario> out = new ArrayList<>();
        // name, kind, box centre (x, y, z from block (0, 64, 2)'s corner), half extents across and
        // up, the axis the box is thin along
        Object[][] targets = {
            {"frame", "item_frame:2", 0.5, 0.5, 0.96875, 0.375, 0.375, 'z'},
            {"frame_apple", "item_frame:2:apple", 0.5, 0.5, 0.96875, 0.375, 0.375, 'z'},
            {"frame_map", "item_frame:2:map", 0.5, 0.5, 0.96875, 0.375, 0.375, 'z'},
            {"frame_east", "item_frame:3", 0.03125, 0.5, 0.5, 0.375, 0.375, 'x'},
            {"painting_kebab", "painting:Kebab:2", 0.5, 0.5, 0.96875, 0.5, 0.5, 'z'},
            {"painting_pool", "painting:Pool:2", 0.0, 0.5, 0.96875, 1.0, 0.5, 'z'},
            {"painting_skeleton", "painting:Skeleton:2", 0.0, 0.5, 0.96875, 2.0, 1.5, 'z'},
            {"painting_pointer", "painting:Pointer:2", 0.0, 1.0, 0.96875, 2.0, 2.0, 'z'},
            {"knot", "leash_knot", 0.5, 0.625, 0.5, 0.1875, 0.25, 'z'},
            {"shulker", "shulker@peek0", 0.5, 0.5, 0.5, 0.5, 0.5, 'z'},
            {"shulker_open", "shulker@peek100", 0.5, 1.0, 0.5, 0.5, 1.0, 'z'},
        };
        long seed = 0x61696d;
        for (Object[] t : targets) {
            for (boolean attack : new boolean[] {true, false}) {
                out.add(aimCase("aim_" + (attack ? "attack_" : "use_") + t[0], (String) t[1], (double) t[2], (double) t[3],
                        (double) t[4], (double) t[5], (double) t[6], (char) t[7], attack, false, seed++));
            }
        }
        // An empty hand: a frame takes the click whether it holds an item or not.
        out.add(aimCase("aim_use_frame_bare", "item_frame:2", 0.5, 0.5, 0.96875, 0.375, 0.375, 'z', false, true, seed++));
        out.add(aimCase("aim_use_frame_apple_bare", "item_frame:2:apple", 0.5, 0.5, 0.96875, 0.375, 0.375, 'z', false, true,
                seed++));
        return out;
    }

    /**
     * A target on block (0, 64, 2), the player standing still at (0.5, 64, 0.5) with apples (food
     * full: no eating) and pressing the attack (every 12 ticks: a miss's delay is 10) or use key
     * (every 5 ticks) once per aim; the look turns one tick before the press. Each aim looks at a
     * random point of the box's plane through its centre, up to 1.5 half extents away.
     */
    private static Scenario aimCase(String name, String kind, double cx, double cy, double cz, double h, double hy, char thin,
            boolean attack, boolean bare, long seed) {
        Scenario sc = flat(name, 0.0F).desc("clicks at a " + kind + " from random aims around its box");
        Setup s = setupOf(sc, "attack");
        s.setup.addAll(spawn(kind, 100, 0.5, 64, 2.5, 180.0F));
        hold(s, bare ? null : stack(260, 3, 0), null);
        s.setup.add(health(20.0F, 20, 5.0F));
        Rng r = new Rng(seed);
        int start = kind.startsWith("shulker") ? 26 : 3, every = attack ? 12 : 5, aims = attack ? 6 : 9;
        float yaw = 0.0F, pitch = 20.0F;
        for (int i = 0, ticks = start + aims * every + 2; i < ticks; i++) {
            int k = i - start;
            int keys = k >= 0 && k % every == 0 && k / every < aims ? (attack ? ATTACK : USE) : 0;
            int n = k + 1;
            if (n >= 0 && n % every == 0 && n / every < aims) {
                double u = (r.nextDouble() * 2 - 1) * 1.5, v = (r.nextDouble() * 2 - 1) * 1.5;
                if (r.chance(0.3)) {
                    // On an edge, give or take a hair.
                    u = Math.signum(u) * (1.0 + (r.nextDouble() * 2 - 1) * 0.02);
                }
                double px = thin == 'x' ? cx : cx + u * h, py = 64 + cy + v * hy, pz = 2 + (thin == 'x' ? cz + u * h : cz);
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
        hold(s, held, stack(276, 1, 0));
        s.setup.add(slot(9, stack(262, 16, 0)));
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
        out.add(useCase("use_beef_finish", stack(364, 5, 0), 10, 32, "eat while sprinting: the slow-down, the server finishes", 3, 45));
        Scenario split = useCase("use_apple_food_split", stack(260, 4, 0), 16, 32,
                "the server's health update a tick after its finish: the client's own eating filled the bar", 3, 45);
        ((Setup) split.versionSetup).live.healthDelay = 1;
        out.add(split);
        out.add(useCase("use_beef_full", stack(364, 5, 0), 20, 32, "not hungry: no use (the packet only)", 3, 20));
        out.add(useCase("use_apple_full", stack(322, 3, 0), 20, 32, "a golden apple at full food", 3, 45));
        out.add(useCase("use_beef_released", stack(364, 5, 0), 10, -1, "released before the end", 3, 15, 20, 30));
        out.add(useCase("use_potion", stack(373, 1, 0), 20, 32, "a potion", 2, 44));
        out.add(useCase("use_shield", stack(442, 1, 0), 20, -1, "shield raised and lowered", 2, 20, 25, 27));
        out.add(useCase("use_bow", stack(261, 1, 0), 20, -1, "bow drawn and released", 2, 25, 30, 33));
        out.add(useCase("use_snowball", stack(332, 16, 0), 20, -1, "a snowball is thrown (no use)", 2, 14));
        out.add(useCase("use_sword", stack(276, 1, 0), 20, -1, "a 1.9+ sword has no use", 2, 14));
        Scenario sw = useCase("use_beef_switched", stack(364, 5, 0), 10, -1, "the hotbar key ends the use", 3, 30);
        sw.ticks.set(12, new Scenario.Tick(sw.ticks.get(12).keys(), 0.0F, 10.0F, List.of(new Hotbar(1))));
        out.add(sw);
        for (Object[] f : new Object[][] {
                {"use_potion_split_finish", stack(373, 1, 0), 20, "a potion drunk: the client's bottle before the server's set_slot"},
                {"use_milk_split_finish", stack(335, 1, 0), 20, "a milk bucket: the client's empty bucket first"},
                {"use_stew_split_finish", stack(282, 1, 0), 10, "mushroom stew: the client's bowl first"}}) {
            Scenario sf = useCase((String) f[0], (ItemStack) f[1], (Integer) f[2], 32, (String) f[3], 3, 60);
            ((Setup) sf.versionSetup).live.splitFinish = true;
            out.add(sf);
        }
        // Golden apples in the off hand, nothing in the main hand: the off hand's use and finish.
        Scenario off = useCase("use_apple_offhand_split_finish", null, 20, 32,
                "a golden apple eaten from the off hand, the button held through a split finish", 3, 60);
        ((Setup) off.versionSetup).setup.add(slot(45, stack(322, 64, 0)));
        ((Setup) off.versionSetup).live.splitFinish = true;
        out.add(off);
        Scenario held = useCase("use_apple_held_split_finish", stack(322, 64, 0), 20, 32,
                "a golden apple eaten with the button held through the finish; the server's set_slot and"
                        + " the restarted use's flags come a tick after its finish (Paper)", 3, 60);
        ((Setup) held.versionSetup).live.splitFinish = true;
        out.add(held);
        Scenario rs = useCase("use_beef_resync", stack(364, 5, 0), 10, -1, "the server resends the held slot mid-use", 3, 30);
        rs.ticks.set(10, new Scenario.Tick(rs.ticks.get(10).keys(), 0.0F, 10.0F, List.of(slot(36, stack(364, 5, 0)))));
        out.add(rs);
        // The server sets the held slot (a join restoring the last slot): the next sync echoes it.
        // A hotbar key back to the old slot in the same tick: the click's sync sends it.
        Scenario sk = useCase("slot_server_then_key", stack(364, 5, 0), 10, -1, "the server's held slot, then a hotbar key back", 5, 20);
        sk.ticks.set(5, new Scenario.Tick(sk.ticks.get(5).keys(), 0.0F, 10.0F, List.of(heldSlot(1), new Hotbar(0, true))));
        out.add(sk);
        Scenario se = useCase("slot_server_echo", stack(364, 5, 0), 10, -1, "the server's held slot mid-use, echoed", 3, 20);
        se.ticks.set(8, new Scenario.Tick(se.ticks.get(8).keys(), 0.0F, 10.0F, List.of(heldSlot(1))));
        out.add(se);
        Scenario ss = useCase("slot_server_same_key", stack(364, 5, 0), 10, -1, "the server's held slot and a hotbar key to it", 3, 20);
        ss.ticks.set(8, new Scenario.Tick(ss.ticks.get(8).keys(), 0.0F, 10.0F, List.of(heldSlot(1), new Hotbar(1, true))));
        out.add(ss);
        Scenario stop = useCase("use_beef_server_stop", stack(364, 5, 0), 10, -1, "the server's living flags end the use", 3, 40);
        stop.ticks.set(10, new Scenario.Tick(stop.ticks.get(10).keys(), 0.0F, 10.0F, List.of(selfByte(6, 1))));
        stop.ticks.set(14, new Scenario.Tick(stop.ticks.get(14).keys(), 0.0F, 10.0F, List.of(selfByte(6, 0))));
        out.add(stop);
        Scenario start = useCase("use_beef_server_start", stack(364, 5, 0), 10, -1,
                "the server's living flags start a use on the client (no key)");
        start.ticks.set(6, new Scenario.Tick(start.ticks.get(6).keys(), 0.0F, 10.0F, List.of(selfByte(6, 1))));
        start.ticks.set(20, new Scenario.Tick(start.ticks.get(20).keys(), 0.0F, 10.0F, List.of(selfByte(6, 0))));
        out.add(start);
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

    /** The item cooldown cases (the 1.16.5 set): golden {@code cooldowns.jsonl.gz}. */
    /** A fishing bobber (object type 90) of player {@code owner} at the position, no motion. */
    static Wire bobberSpawn(int id, int owner, double x, double y, double z) {
        PacketByteBuf b = buf();
        b.writeVarInt(id).writeUuid(uuid(id, false));
        b.writeByte(90);
        b.writeDouble(x).writeDouble(y).writeDouble(z);
        b.writeByte(0).writeByte(0);
        b.writeInt(owner);
        b.writeShort(0).writeShort(0).writeShort(0);
        return wire(new net.minecraft.network.packet.s2c.play.EntitySpawnS2CPacket(), b);
    }

    /** The bobber's {@code HOOK_ENTITY_ID} (entity data 6, a VarInt: the hooked entity's id + 1). */
    static Wire bobberHooked(int id, int hooked) {
        PacketByteBuf b = buf();
        b.writeVarInt(id);
        b.writeByte(6);
        b.writeVarInt(1);
        b.writeVarInt(hooked + 1);
        b.writeByte(0xff);
        return wire(new net.minecraft.network.packet.s2c.play.EntityTrackerUpdateS2CPacket(), b);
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
        s.setup.addAll(spawn("player", 100, 0.5, 64, 6.5, 180.0F));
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
        out.add(pullCase("pull_walking", "hooked while walking toward the angler", FORWARD, ME, 8));
        out.add(pullCase("pull_sneaking", "hooked while sneaking", SNEAK, ME, 8));
        out.add(pullCase("pull_other_hooked", "the bobber hooked the angler itself: no pull", 0, 100, 8));
        return out;
    }

    static List<Scenario> cooldownGolden() {
        final int pearl = 368, snowball = 332, chorus = 432, shield = 442, stone = 1;
        List<Scenario> out = new ArrayList<>();
        out.add(cooldownCase("cd_pearls_held", stack(pearl, 16, 0), null, 20, 72, 10.0F,
                "ender pearls with the use key held for 68 ticks: one throw per 20 ticks, the use packet every 4",
                new int[] {2, 70}));
        Scenario echo = cooldownCase("cd_pearls_server_echo", stack(pearl, 16, 0), null, 20, 80, 10.0F,
                "held pearls; the server's own 20-tick cooldown arrives the tick after each throw (restarts it)",
                new int[] {2, 78});
        ((Setup) echo.versionSetup).live.echoPearlCooldown = true;
        out.add(echo);
        out.add(cooldownCase("cd_pearls_snowball_offhand", stack(pearl, 16, 0), stack(snowball, 16, 0), 20, 50, 10.0F,
                "pearls in the main hand, snowballs in the off hand: while the pearl cools down the off hand throws",
                new int[] {2, 48}));
        Scenario creative = cooldownCase("cd_pearls_creative", stack(pearl, 16, 0), null, 20, 50, 10.0F,
                "creative: the pearl's cooldown without using one up", new int[] {2, 48});
        creative.mode(Scenario.GameMode.CREATIVE);
        out.add(creative);
        out.add(cooldownCase("cd_pearls_on_block", stack(pearl, 16, 0), null, 20, 50, 70.0F,
                "held pearls on the floor: the block packet, then (cooling) no use on the block, then the use packet",
                new int[] {2, 48}));
        out.add(cooldownCase("cd_server_snowball_mid_hold", stack(snowball, 16, 0), null, 20, 80, 10.0F,
                "snowballs held; the server sets a snowball cooldown mid-hold, sets another, then removes it",
                new int[] {2, 78}, new Object[] {20, cooldown(snowball, 25)}, new Object[] {50, cooldown(snowball, 30)},
                new Object[] {58, cooldown(snowball, 0)}));
        out.add(cooldownCase("cd_server_other_item", stack(snowball, 16, 0), null, 20, 40, 10.0F,
                "a cooldown on another item (an ender pearl) changes nothing for snowballs",
                new int[] {2, 38}, new Object[] {5, cooldown(pearl, 30)}));
        Scenario fruit = cooldownCase("cd_chorus_fruit", stack(chorus, 8, 0), null, 10, 100, 10.0F,
                "chorus fruit eaten with the key held; the server finishes it and sends its 20-tick cooldown",
                new int[] {2, 98});
        ((Setup) fruit.versionSetup).live.finishMin = 32;
        ((Setup) fruit.versionSetup).live.finishMax = 32;
        ((Setup) fruit.versionSetup).live.finishCooldown = 20;
        out.add(fruit);
        out.add(cooldownCase("cd_shield_disabled", stack(shield, 1, 0), null, 20, 130, 10.0F,
                "a raised shield disabled by the server (an axe hit): its 100-tick cooldown, the use ended; the key"
                        + " held on: refused until the cooldown ends",
                new int[] {2, 128},
                new Object[] {12, cooldown(shield, 100), selfByte(6, 0), status(ME, 30)}));
        out.add(cooldownCase("cd_block_item_cooldown", stack(stone, 32, 0), null, 20, 60, 70.0F,
                "stone on a server cooldown clicked on the floor: no placement until it ends (then one)",
                new int[] {4, 36}, new Object[] {2, cooldown(stone, 30)}));
        out.add(cooldownCase("cd_block_item_into_player", stack(stone, 32, 0), null, 20, 24, 70.0F,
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
        out.addAll(hungryFinishCases());
        return out;
    }

    /**
     * A finished food at food 6 (appended cases): the server's status 9 makes the client eat
     * ({@code HungerManager.add}) before its health update, which comes 4 ticks later, so the held
     * sprint key starts the sprint in the finish tick (the button is released in that tick, so the
     * use does not start again). Main hand and off hand.
     */
    static List<Scenario> hungryFinishCases() {
        List<Scenario> out = new ArrayList<>();
        Scenario main = useCase("use_beef_hungry_sprint", stack(364, 5, 0), 6, 32,
                "beef eaten at food 6: the client's food rises at the finish, the sprint starts at once", 3, 36);
        ((Setup) main.versionSetup).live.healthDelay = 4;
        out.add(main);
        Scenario off = useCase("use_beef_hungry_sprint_offhand", null, 6, 32,
                "the same from the off hand", 3, 36);
        ((Setup) off.versionSetup).setup.add(slot(45, stack(364, 5, 0)));
        ((Setup) off.versionSetup).live.healthDelay = 4;
        out.add(off);
        return out;
    }
}
