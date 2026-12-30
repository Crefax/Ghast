package ghast.oracle.v1_8_9;

import com.mojang.authlib.GameProfile;
import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import io.netty.buffer.Unpooled;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.network.ClientPlayNetworkHandler;
import net.minecraft.client.network.ClientPlayerInteractionManager;
import net.minecraft.client.network.PlayerListEntry;
import net.minecraft.client.option.KeyBinding;
import net.minecraft.client.render.GameRenderer;
import net.minecraft.client.render.item.HeldItemRenderer;
import net.minecraft.enchantment.Enchantment;
import net.minecraft.entity.Entity;
import net.minecraft.entity.player.PlayerEntity;
import net.minecraft.item.Item;
import net.minecraft.item.ItemStack;
import net.minecraft.network.NetworkSide;
import net.minecraft.network.NetworkState;
import net.minecraft.network.Packet;
import net.minecraft.network.listener.ClientPlayPacketListener;
import net.minecraft.network.packet.s2c.play.PlayerListS2CPacket;
import net.minecraft.util.math.MathHelper;
import net.minecraft.util.PacketByteBuf;
import net.minecraft.util.hit.BlockHitResult;
import net.minecraft.util.profiler.Profiler;
import net.minecraft.world.level.LevelInfo;

import java.util.ArrayList;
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
 * 1.8.9 attack and item-use cases (goldens {@code attacks.jsonl.gz}, {@code item_use.jsonl.gz}): the
 * player's mouse buttons go through the client's own key handling of {@code MinecraftClient.tick} and
 * its crosshair, other entities and our inventory come as server packets.
 *
 * <p>Per tick, after the inbound packets: {@code blockPlaceDelay} counts down, the real
 * {@code GameRenderer.updateTargetedEntity(1.0F)} picks with this tick's look (the renderer turned the
 * player in the frame before the tick, so the key handling and the movement packet share one look), a
 * hotbar change (at the tick's
 * start, where a client mod's tick handler and ghast's behaviour make it), the interaction manager sends a
 * changed hotbar slot ({@code syncSelectedSlot}, the part of its {@code tick} before the network), the
 * mouse buttons change state ({@code KeyBinding.setKeyPressed} / {@code onKeyPressed}, what the mouse
 * event loop calls; a {@code clicks} event adds that many {@code onKeyPressed} of the attack button, the
 * clicks between two ticks), {@code attackCooldown} counts down, and the
 * button dispatch of {@code MinecraftClient.tick} runs with the real {@code doAttack}, {@code doUse},
 * {@code stopUsingItem} and {@code handleBlockBreaking}. Then the movement keys and
 * {@code World.tickEntities}.
 *
 * <p>Every inbound packet is written as wire bytes, read by the packet's own {@code read} and handled by
 * the real {@code ClientPlayNetworkHandler}: spawns of players, mobs and objects, relative moves and
 * teleports of them, our health, our flags byte, our velocity, our entity status (9: the server finished
 * our item use) and slot updates of our inventory. Tick records add {@code wire} (every packet the client
 * sent, id and body as written) and {@code combat} (the client's key state).
 *
 * <p>What is faked: the screen is closed and the window focused; the mouse event loop is replaced by the
 * key binding calls it makes; a spawned player gets its tab-list entry put in directly (the player-list
 * handler would load skins); the crosshair and hit particles go to a silent particle manager and the held
 * item renderer of an allocated {@code GameRenderer} (drawing only). The server is the case: when the
 * server finishes a use and what it sends are inputs (status 9 and the slot update a few ticks after the
 * use started), as are the entities' moves.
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
        /** Drives the live part (aim, target moves, server answers); null for fixed hand cases. */
        Live live;
        /** Each tick records the player's own health, absorption and air too. */
        boolean self;
    }

    /** A server packet: id and body as written on the wire. */
    record Wire(int id, byte[] body) implements Scenario.VersionEvent {}

    /** The server's health update after a finished use (its body is made when it is applied). */
    static final class HealthEcho implements Scenario.VersionEvent {
        Wire wire;
    }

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
     * {@code n} clicks of the attack button this tick on top of its held state: the mouse event loop's
     * press and release of each ({@code onKeyPressed} queues one {@code wasPressed}), before the button
     * dispatch.
     */
    record Clicks(int n) implements Scenario.VersionEvent {}

    /**
     * The server's respawn packet into the player's own dimension ({@code PlayerRespawnS2CPacket}): the
     * real {@code onPlayerRespawn} / {@code MinecraftClient.setDimensionAndSpawn} make the new client
     * player, which the run then ticks. Recorded as its wire packet.
     */
    record Respawn(Wire wire) implements Scenario.VersionEvent {}

    static Setup of(Scenario sc) {
        return sc.versionSetup instanceof Setup s ? s : null;
    }

    // ---- the fake client parts ----------------------------------------------------------------------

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
        // The join packet's entity id, also in the world's id map (the player was spawned under the
        // JVM-wide counter's id, which a later spawn packet could reuse).
        @SuppressWarnings("unchecked")
        net.minecraft.util.collection.IntObjectStorage<Entity> ids = (net.minecraft.util.collection.IntObjectStorage<Entity>)
                Reflect.get(net.minecraft.world.World.class, run.world, "idToEntity");
        ids.remove(run.player.getEntityId());
        run.player.setEntityId(ME);
        ids.set(ME, run.player);
        // A new entity's head yaw is random (LivingEntity's constructor) until its first tick sets it
        // to the yaw; the crosshair reads it. The state a tick before setup would have left.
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
        // Our inventory starts empty (the server's window items for a new player).
        for (int i = 0; i < run.player.inventory.main.length; i++) {
            run.player.inventory.main[i] = null;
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
        if (e instanceof Respawn r) {
            handle(run, r.wire());
            run.player = client().player;
            // As the run's own player at the join: a seeded random, and the head yaw a new entity
            // draws at random set to its yaw (the crosshair reads it).
            Reflect.set(Entity.class, run.player, "random", new java.util.Random(0L));
            run.player.headYaw = run.player.yaw;
            return true;
        }
        if (e instanceof Live.Pending p) {
            p.resolve(run);
            handle(run, p.wire);
            return true;
        }
        if (e instanceof HealthEcho h) {
            // The server's health update after it fed the player: the food level its finish
            // reached, which the client's own finish (status 9) reached too.
            if (h.wire == null) {
                h.wire = health(run.player.getHealth(), run.player.getHungerManager().getFoodLevel(),
                        run.player.getHungerManager().getSaturationLevel());
            }
            handle(run, h.wire);
            return true;
        }
        return false;
    }

    @SuppressWarnings("unchecked")
    private static void handle(Harness.Run run, Wire w) {
        MinecraftClient c = client();
        if (w.id() == 0x1B) {
            PacketByteBuf b = new PacketByteBuf(Unpooled.wrappedBuffer(w.body()));
            int rider = b.readInt(), vehicle = b.readInt();
            if (rider == run.player.getEntityId() && b.readByte() == 0) {
                // ClientPlayNetworkHandler.onEntityAttach for the local player, without its overlay
                // text (no language storage here).
                Entity v = run.world.getEntityById(vehicle);
                if (v instanceof net.minecraft.entity.vehicle.BoatEntity boat) {
                    boat.method_3052(false);
                }
                run.player.startRiding(v);
                return;
            }
        }
        if (w.id() == 0x08) {
            // ClientPlayNetworkHandler.onPlayerPositionLook, whose answer goes to the connection
            // itself (cut off here): the same steps, the answer captured. The join's position set
            // positionLookSetup already (a same-dimension respawn keeps it).
            PacketByteBuf b = new PacketByteBuf(Unpooled.wrappedBuffer(w.body()));
            double x = b.readDouble(), y = b.readDouble(), z = b.readDouble();
            float yaw = b.readFloat(), pitch = b.readFloat();
            int f = b.readUnsignedByte();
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
            run.net.sent.add(new net.minecraft.network.packet.c2s.play.PlayerMoveC2SPacket.Both(
                    pl.x, pl.getBoundingBox().minY, pl.z, pl.yaw, pl.pitch, false));
            return;
        }
        Packet<ClientPlayPacketListener> p;
        try {
            p = NetworkState.PLAY.createPacket(NetworkSide.CLIENTBOUND, w.id());
        } catch (ReflectiveOperationException ex) {
            throw new IllegalStateException(ex);
        }
        if (w.id() == 0x0C) {
            // Spawn player: the tab-list entry the server sent before it.
            PacketByteBuf b = new PacketByteBuf(Unpooled.wrappedBuffer(w.body()));
            int id = b.readVarInt();
            UUID uuid = b.readUuid();
            Map<UUID, PlayerListEntry> tab =
                    (Map<UUID, PlayerListEntry>) Reflect.get(ClientPlayNetworkHandler.class, run.net, "playerListEntries");
            PlayerListS2CPacket list = new PlayerListS2CPacket();
            tab.put(uuid, new PlayerListEntry(list.new Entry(new GameProfile(uuid, "P" + id), 0,
                    LevelInfo.GameMode.SURVIVAL, null)));
        }
        Object thread = Reflect.get(MinecraftClient.class, c, "currentThread");
        Reflect.set(MinecraftClient.class, c, "currentThread", Thread.currentThread());
        try {
            PacketByteBuf b = new PacketByteBuf(Unpooled.wrappedBuffer(w.body()));
            p.read(b);
            if (b.readableBytes() != 0) {
                throw new IllegalStateException(p.getClass().getSimpleName() + ": " + b.readableBytes() + " bytes left");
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

    /** The key part of {@code MinecraftClient.tick} for the mouse buttons (before the world tick). */
    static void keys(Harness.Run run, Scenario.Tick t) {
        MinecraftClient c = client();
        GameRenderer was = c.gameRenderer;
        ParticleHolder.swap(c);
        c.gameRenderer = renderer;
        try {
            int delay = Reflect.getInt(MinecraftClient.class, c, "blockPlaceDelay");
            if (delay > 0) {
                Reflect.setInt(MinecraftClient.class, c, "blockPlaceDelay", delay - 1);
            }
            renderer.updateTargetedEntity(1.0F);
            // A hotbar change comes from the tick's start (where a client mod's tick handler, and
            // ghast's behaviour, change the slot), before the interaction manager's slot sync.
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
            int cd =Reflect.getInt(MinecraftClient.class, c, "attackCooldown");
            if (cd > 0) {
                Reflect.setInt(MinecraftClient.class, c, "attackCooldown", cd - 1);
            }
            if (run.player.isUsingItem()) {
                if (!c.options.useKey.isPressed()) {
                    c.interactionManager.stopUsingItem(run.player);
                }
                drain(c.options.attackKey);
                drain(c.options.useKey);
                drain(c.options.pickItemKey);
            } else {
                while (c.options.attackKey.wasPressed()) {
                    call(MinecraftClient.class, c, "doAttack", new Class<?>[0]);
                }
                while (c.options.useKey.wasPressed()) {
                    call(MinecraftClient.class, c, "doUse", new Class<?>[0]);
                }
                drain(c.options.pickItemKey);
            }
            if (c.options.useKey.isPressed() && Reflect.getInt(MinecraftClient.class, c, "blockPlaceDelay") == 0
                    && !run.player.isUsingItem()) {
                call(MinecraftClient.class, c, "doUse", new Class<?>[0]);
            }
            call(MinecraftClient.class, c, "handleBlockBreaking", new Class<?>[] {boolean.class},
                    c.options.attackKey.isPressed());
        } finally {
            c.gameRenderer = was;
            ParticleHolder.restore(c);
        }
    }

    /** The client's particle manager for the key handling only (other dumps keep theirs). */
    private static final class ParticleHolder {
        private static net.minecraft.client.particle.ParticleManager saved;
        private static SilentParticleManager silent;

        static void swap(MinecraftClient c) {
            if (silent == null) {
                silent = SilentParticleManager.create();
            }
            saved = c.particleManager;
            c.particleManager = silent;
        }

        static void restore(MinecraftClient c) {
            c.particleManager = saved;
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
        } else if (e instanceof Live.Pending p) {
            j.field("type", "wire").field("id", p.wire.id()).field("hex", hex(p.wire.body()));
        } else if (e instanceof HealthEcho h) {
            j.field("type", "wire").field("id", h.wire.id()).field("hex", hex(h.wire.body()));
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

    /** The packets the client sent this tick (id and body as written) and its key state. */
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
        j.field("place_delay", Reflect.getInt(MinecraftClient.class, c, "blockPlaceDelay"));
        j.field("slot", p.inventory.selectedSlot);
        j.field("using", p.isUsingItem());
        j.field("use_ticks", p.getItemUseTicks());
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
        // Every other entity after the tick: its drawn position (what the next tick's crosshair
        // picks against) and whether it is removed, in the world's entity list order.
        j.key("entities").beginArray();
        for (Object o : run.world.loadedEntities) {
            Entity e = (Entity) o;
            if (e == p) {
                continue;
            }
            j.beginArray().value(e.getEntityId()).f64(e.x).f64(e.y).f64(e.z).value(e.removed).endArray();
        }
        j.endArray();
        ItemStack held = p.inventory.getMainHandStack();
        if (held != null) {
            j.key("held").beginArray().value(Item.getRawId(held.getItem())).value(held.count).value(held.getData()).endArray();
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

    private static byte[] bytes(PacketByteBuf b) {
        byte[] out = new byte[b.readableBytes()];
        b.getBytes(b.readerIndex(), out);
        return out;
    }

    private static int fixed(double d) {
        return MathHelper.floor(d * 32.0);
    }

    private static int angle(float a) {
        return MathHelper.floor(a * 256.0F / 360.0F);
    }

    /**
     * A target the server spawns: "player", "zombie", "pig", "boat", "minecart", "armor_stand", "item",
     * "end_crystal", "painting" / "painting:Title:facing", "item_frame", "leash_knot" (hanging on the
     * block at the position; facing south unless given).
     */
    static Wire spawn(String kind, int id, double x, double y, double z, float yaw) {
        PacketByteBuf b = buf();
        b.writeVarInt(id);
        if (kind.startsWith("painting")) {
            String[] k = (kind + ":Kebab:0").split(":");
            b.writeString(k[1]);
            b.writeBlockPos(new net.minecraft.util.math.BlockPos(MathHelper.floor(x), MathHelper.floor(y), MathHelper.floor(z)));
            b.writeByte(Integer.parseInt(k[2]));
            return new Wire(0x10, bytes(b));
        }
        if (kind.startsWith("item_frame:")) {
            // "item_frame:F": facing F (horizontal index; object data above 0: the velocity follows).
            int facing = Integer.parseInt(kind.split(":")[1]);
            b.writeByte(71);
            b.writeInt(fixed(x)).writeInt(fixed(y)).writeInt(fixed(z));
            b.writeByte(0).writeByte(0);
            b.writeInt(facing);
            if (facing > 0) {
                b.writeShort(0).writeShort(0).writeShort(0);
            }
            return new Wire(0x0E, bytes(b));
        }
        switch (kind) {
            case "item_frame" -> {
                b.writeByte(71);
                b.writeInt(fixed(x)).writeInt(fixed(y)).writeInt(fixed(z));
                b.writeByte(0).writeByte(0);
                b.writeInt(0);
                return new Wire(0x0E, bytes(b));
            }
            case "player" -> {
                b.writeUUID(new UUID(0x706c6179L, id));
                b.writeInt(fixed(x)).writeInt(fixed(y)).writeInt(fixed(z));
                b.writeByte(angle(yaw)).writeByte(0);
                b.writeShort(0);
                // The flags byte (servers always send entity data with a player spawn).
                b.writeByte(0).writeByte(0).writeByte(0x7f);
                return new Wire(0x0C, bytes(b));
            }
            case "zombie", "pig", "sheep", "cow", "wolf", "villager"
                    , "sheep@sheared", "sheep@red", "sheep@baby", "cow@baby", "pig@saddled", "pig@baby", "wolf@tamed" -> {
                String state = kind.contains("@") ? kind.substring(kind.indexOf('@') + 1) : "";
                kind = kind.contains("@") ? kind.substring(0, kind.indexOf('@')) : kind;
                b.writeByte(switch (kind) {
                    case "zombie" -> 54;
                    case "pig" -> 90;
                    case "sheep" -> 91;
                    case "cow" -> 92;
                    case "wolf" -> 95;
                    default -> 120;
                });
                b.writeInt(fixed(x)).writeInt(fixed(y)).writeInt(fixed(z));
                b.writeByte(angle(yaw)).writeByte(0).writeByte(angle(yaw));
                b.writeShort(0).writeShort(0).writeShort(0);
                b.writeByte(0).writeByte(0);
                // Byte entries (type 0): 12 the age (-1 a baby), 16 the sheep's colour / sheared
                // bit, the pig's saddle, the wolf's tame flags.
                switch (state) {
                    case "sheared" -> b.writeByte(16).writeByte(0x10);
                    case "red" -> b.writeByte(16).writeByte(14);
                    case "baby" -> b.writeByte(12).writeByte(-1);
                    case "saddled" -> b.writeByte(16).writeByte(1);
                    case "tamed" -> b.writeByte(16).writeByte(0x04);
                    default -> {
                    }
                }
                b.writeByte(0x7f);
                return new Wire(0x0F, bytes(b));
            }
            default -> {
                // "minecart:N": a minecart of kind N (object data; with data the velocity follows).
                // "item": a dropped item at rest (object data 1, so the zero velocity replaces the
                // constructor's random one); its stack follows as entity data ({@link #itemData}).
                int data = kind.startsWith("minecart:") ? Integer.parseInt(kind.substring(9)) : kind.equals("item") ? 1 : 0;
                if (kind.startsWith("minecart:")) {
                    kind = "minecart";
                }
                int type = switch (kind) {
                    case "item" -> 2;
                    case "boat" -> 1;
                    case "minecart" -> 10;
                    case "armor_stand" -> 78;
                    case "end_crystal" -> 51;
                    case "leash_knot" -> 77;
                    default -> throw new IllegalArgumentException(kind);
                };
                b.writeByte(type);
                b.writeInt(fixed(x)).writeInt(fixed(y)).writeInt(fixed(z));
                b.writeByte(0).writeByte(angle(yaw));
                b.writeInt(data);
                if (data > 0) {
                    b.writeShort(0).writeShort(0).writeShort(0);
                }
                return new Wire(0x0E, bytes(b));
            }
        }
    }

    /** Entity teleport (fixed point, angle bytes). */
    static Wire teleport(int id, double x, double y, double z, float yaw, boolean onGround) {
        PacketByteBuf b = buf();
        b.writeVarInt(id);
        b.writeInt(fixed(x)).writeInt(fixed(y)).writeInt(fixed(z));
        b.writeByte(angle(yaw)).writeByte(0).writeBoolean(onGround);
        return new Wire(0x18, bytes(b));
    }

    /** Entity relative move (1/32 bytes). */
    static Wire relMove(int id, int dx, int dy, int dz, boolean onGround) {
        PacketByteBuf b = buf();
        b.writeVarInt(id);
        b.writeByte(dx).writeByte(dy).writeByte(dz).writeBoolean(onGround);
        return new Wire(0x15, bytes(b));
    }

    /** Our flags byte (entity data index 0). */
    static Wire selfFlags(int flags) {
        PacketByteBuf b = buf();
        b.writeVarInt(ME);
        b.writeByte(0).writeByte(flags).writeByte(0x7f);
        return new Wire(0x1C, bytes(b));
    }

    /** A dropped item's stack (entity data index 10, an item stack entry), as servers send it with the spawn. */
    static Wire itemData(int id, ItemStack stack) {
        PacketByteBuf b = buf();
        b.writeVarInt(id);
        b.writeByte(5 << 5 | 10);
        b.writeItemStack(stack);
        b.writeByte(0x7f);
        return new Wire(0x1C, bytes(b));
    }

    /** Our velocity (1/8000 blocks per tick). */
    static Wire velocity(int x, int y, int z) {
        PacketByteBuf b = buf();
        b.writeVarInt(ME);
        b.writeShort(x).writeShort(y).writeShort(z);
        return new Wire(0x12, bytes(b));
    }

    /** An entity status (9 for us: the server finished our item use). */
    static Wire status(int id, int status) {
        PacketByteBuf b = buf();
        b.writeInt(id).writeByte(status);
        return new Wire(0x1A, bytes(b));
    }

    /** Health, food and saturation. */
    static Wire health(float health, int food, float saturation) {
        PacketByteBuf b = buf();
        b.writeFloat(health);
        b.writeVarInt(food);
        b.writeFloat(saturation);
        return new Wire(0x06, bytes(b));
    }

    /** The server's stack after a finished use: one less, a potion's bottle, a milk bucket's or a stew's container. */
    static ItemStack finished(ItemStack used) {
        ItemStack after = used.copy();
        after.count = Math.max(0, after.count - 1);
        if (after.count > 0) {
            return after;
        }
        return switch (Item.getRawId(used.getItem())) {
            case 373 -> stack(374, 1, 0);
            case 335 -> stack(325, 1, 0);
            case 282 -> stack(281, 1, 0);
            default -> null;
        };
    }

    /** The server sets our held slot. */
    static Wire heldSlot(int slot) {
        PacketByteBuf b = buf();
        b.writeByte(slot);
        return new Wire(0x09, bytes(b));
    }

    /** A slot of our inventory window (36 + n = hotbar n). */
    static Wire slot(int slot, ItemStack stack) {
        PacketByteBuf b = buf();
        b.writeByte(0).writeShort(slot);
        b.writeItemStack(stack);
        return new Wire(0x2F, bytes(b));
    }

    /** An item stack: raw item id, count, damage, enchantments as (id, level) pairs. */
    static ItemStack stack(int item, int count, int damage, int... ench) {
        Harness.init();
        ItemStack s = new ItemStack(Item.byRawId(item), count, damage);
        for (int i = 0; i + 1 < ench.length; i += 2) {
            s.addEnchantment(Enchantment.byRawId(ench[i]), ench[i + 1]);
        }
        return s;
    }

    // ---- the live part: aim, target moves and the server's answers -------------------------------------

    /**
     * The decisions that depend on where the player is: the next tick's look (at a target, with jitter),
     * target moves to stay in front, our velocity / flags from the server, and the server's finish of an
     * item use (status 9 and the slot update {@code finishIn} ticks after the use started). Decisions
     * are made after each tick from this case's random stream and written into the next tick's input.
     */
    static final class Live {
        private final long seed;
        private Rng rng;
        /** The case's ticks as generated (each run starts from them again). */
        private List<Scenario.Tick> base;
        double aimJitter = 3.0;
        /** Entities the server keeps in front of the player. */
        final List<Integer> followers = new ArrayList<>();
        /** Entities the server removes when the player comes near (solid ones). */
        final List<Integer> solid = new ArrayList<>();
        /** The held stack after the last tick (the server answers a client-side change). */
        private ItemStack lastHeld;
        private int lastSlot;
        int aimAt = -1;
        double followChance, teleportChance, flagsChance, velocityChance, switchChance, resyncChance;
        /** Hotbar slots the case may switch to. */
        int slots = 1;
        /** Ticks from a use start to the server's status 9 (-1 = never finished by the server). */
        int finishMin = -1, finishMax = -1;
        /** Ticks the server's health update comes after its status 9 (0: the same tick). */
        int healthDelay;
        /**
         * A finish as a Paper server sends it (lab trace): status 9 alone, then on the next tick
         * the decremented stack's set_slot.
         */
        boolean splitFinish;
        private int slotAt = -1;
        private ItemStack slotAfter;
        private int healthAt = -1;
        private int useStart = -1, finishAt = -1;
        private boolean wasUsing;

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
            ItemStack h = run.player.inventory.getMainHandStack();
            lastHeld = h == null ? null : h.copy();
            lastSlot = run.player.inventory.selectedSlot;
            useStart = -1;
            finishAt = -1;
            healthAt = -1;
        }

        /** A packet whose body depends on the state when it is applied (position-relative teleports). */
        static final class Pending implements Scenario.VersionEvent {
            final int entity;
            final double ahead, side;
            Wire wire;

            Pending(int entity, double ahead, double side) {
                this.entity = entity;
                this.ahead = ahead;
                this.side = side;
            }

            void resolve(Harness.Run run) {
                if (wire != null) {
                    return;
                }
                PlayerEntity p = run.player;
                double yr = p.yaw * Math.PI / 180.0;
                double fx = -Math.sin(yr), fz = Math.cos(yr);
                double x = p.x + fx * ahead - fz * side, z = p.z + fz * ahead + fx * side;
                Entity e = run.world.getEntityById(entity);
                wire = teleport(entity, x, e == null ? p.y : e.y, z, p.yaw + 180.0F, true);
            }
        }

        void afterTick(Harness.Run run) {
            int next = run.tick; // index of the next tick in sc.ticks
            if (next >= run.sc.ticks.size()) {
                return;
            }
            Scenario.Tick t = base.get(next);
            List<Scenario.Event> events = new ArrayList<>(t.events());
            PlayerEntity p = run.player;
            // Followers: a relative move toward a point ahead, or a teleport there.
            for (int id : followers) {
                Entity e = run.world.getEntityById(id);
                if (e == null) {
                    continue;
                }
                if (rng.chance(teleportChance)) {
                    events.add(new Pending(id, 1.2 + rng.nextDouble() * 2.4, (rng.nextDouble() - 0.5) * 1.6));
                } else if (rng.chance(followChance)) {
                    double yr = p.yaw * Math.PI / 180.0;
                    double ahead = 1.4 + rng.nextDouble() * 2.0;
                    double tx = p.x - Math.sin(yr) * ahead, tz = p.z + Math.cos(yr) * ahead;
                    // The server's last position of the entity (where its moves start).
                    double sx = e.trackedX / 32.0, sz = e.trackedZ / 32.0;
                    int dx = clampByte((int) Math.round((tx - sx) * 32.0 * (0.3 + rng.nextDouble() * 0.5)));
                    int dz = clampByte((int) Math.round((tz - sz) * 32.0 * (0.3 + rng.nextDouble() * 0.5)));
                    events.add(relMove(id, dx, 0, dz, true));
                }
            }
            for (int id : solid) {
                Entity e = run.world.getEntityById(id);
                if (e != null && !e.removed && e.distanceTo(p) < 2.4) {
                    PacketByteBuf b = buf();
                    b.writeVarInt(1);
                    b.writeVarInt(id);
                    events.add(new Wire(0x13, bytes(b)));
                }
            }
            // The server's answer to a held stack the client changed itself (durability lost on a
            // hit or a shot, a thrown snowball): its slot update, as the server's container sync
            // sends it.
            ItemStack held = p.inventory.getMainHandStack();
            int sel = p.inventory.selectedSlot;
            if (sel == lastSlot && lastHeld != null && (held == null || held.getItem() != lastHeld.getItem()
                    || held.getData() != lastHeld.getData() || held.count != lastHeld.count)) {
                events.add(slot(36 + sel, held));
            }
            lastHeld = held == null ? null : held.copy();
            lastSlot = sel;
            if (rng.chance(flagsChance)) {
                events.add(selfFlags(rng.chance(0.5) ? 0x08 : 0));
            }
            if (rng.chance(velocityChance)) {
                events.add(velocity(rng.range(-3000, 3000), rng.range(0, 3200), rng.range(-3000, 3000)));
            }
            if (slots > 1 && rng.chance(switchChance)) {
                events.add(new Hotbar(rng.nextInt(slots)));
            }
            // The server's finish of an item use that started.
            boolean using = p.isUsingItem();
            if (using && !wasUsing) {
                useStart = run.tick;
                finishAt = finishMin < 0 ? -1 : run.tick + finishMin + rng.nextInt(finishMax - finishMin + 1);
            }
            wasUsing = using;
            if (slotAt == next) {
                slotAt = -1;
                events.add(slot(36 + p.inventory.selectedSlot, slotAfter));
            }
            if (finishAt >= 0 && next + 1 == finishAt) {
                finishAt = -1;
                events.add(status(ME, 9));
                if (held != null) {
                    ItemStack after = finished(held);
                    if (splitFinish) {
                        slotAt = next + 1;
                        slotAfter = after;
                    } else {
                        events.add(slot(36 + p.inventory.selectedSlot, after));
                    }
                    if (held.getItem() instanceof net.minecraft.item.FoodItem) {
                        if (healthDelay == 0) {
                            events.add(new HealthEcho());
                        } else {
                            healthAt = next + healthDelay;
                        }
                    }
                }
            } else if (using && rng.chance(resyncChance)) {
                // The server resends the held slot (an inventory resync): same item, a new stack object.
                events.add(slot(36 + p.inventory.selectedSlot, p.inventory.getMainHandStack()));
            }
            if (healthAt == next) {
                healthAt = -1;
                events.add(new HealthEcho());
            }
            // The next look: at the aimed entity's box (drawn position), with jitter.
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
                // Whole hundredths (a mouse would turn by whole counts; any value is a valid input).
                yaw = Math.round(yaw * 100.0F) / 100.0F;
                pitch = Math.round(pitch * 100.0F) / 100.0F;
            }
            run.sc.ticks.set(next, new Scenario.Tick(t.keys(), yaw, pitch, events));
        }

        private static int clampByte(int v) {
            return Math.max(-128, Math.min(127, v));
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

    private static final String[] TARGETS = {"player", "player", "player", "zombie", "pig", "boat", "minecart", "armor_stand",
            "end_crystal"};

    /** Held items of the attack cases: raw id, damage, enchantments. */
    private static ItemStack attackItem(Rng rng) {
        return switch (rng.nextInt(9)) {
            case 0 -> null;
            case 1 -> stack(268, 1, 0);
            case 2 -> stack(276, 1, 0);
            case 3 -> stack(276, 1, 0, 19, 1);
            case 4 -> stack(276, 1, 0, 19, 2);
            case 5 -> stack(280, 1, 0, 19, 1);
            case 6 -> stack(276, 1, 0, 16, 1 + rng.nextInt(5));
            case 7 -> stack(286, 1, 0, 19, 1, 16, 2);
            default -> stack(4, 16, 0);
        };
    }

    /** A random attack case: a crowd in front, sprinting at it, the attack key clicked. */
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
            s.setup.add(spawn(kind, id, 0.5 + fx * ahead - fz * side, 64, 0.5 + fz * ahead + fx * side, yaw + 180.0F));
            if (kind.equals("boat") || kind.equals("minecart")) {
                // Solid for the player (not modelled by ghast's 1.8 player): the server removes
                // them before the player walks into them.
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
        if (held != null) {
            s.setup.add(slot(36, held));
        }
        if (rng.chance(0.4)) {
            live.slots = 2;
            live.switchChance = 0.04;
            ItemStack other = attackItem(rng);
            if (other != null) {
                s.setup.add(slot(37, other));
            }
        }
        boolean sprintKey = rng.chance(0.6);
        int move = FORWARD | (sprintKey ? SPRINT : 0);
        boolean attackHeld = false;
        int holdLeft = 0;
        for (int i = 0; i < ticks; i++) {
            int keys;
            if (!sprintKey && i < 4) {
                // Double-tap forward to sprint.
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
                attackHeld = rng.chance(0.35);
                holdLeft = attackHeld ? rng.nextInt(3) : rng.nextInt(4);
            }
            if (attackHeld) {
                keys |= ATTACK;
            }
            sc.ticks.add(new Scenario.Tick(keys, yaw, 20.0F, List.of()));
        }
        return sc;
    }

    /** Use items: raw id, count, damage, enchantments; the max use time decides the server's finish. */
    private record UseItem(ItemStack stack, boolean consumed) {}

    private static UseItem useItem(Rng rng) {
        return switch (rng.nextInt(9)) {
            case 0 -> new UseItem(stack(364, 5, 0), true);       // cooked beef (hungry)
            case 1 -> new UseItem(stack(322, 3, 0), true);       // golden apple (always)
            case 2 -> new UseItem(stack(322, 2, 1), true);       // enchanted golden apple
            case 3 -> new UseItem(stack(373, 1, 8193), true);    // potion of regeneration
            case 4 -> new UseItem(stack(335, 1, 0), true);       // milk bucket
            case 5 -> new UseItem(stack(276, 1, 0), false);      // diamond sword (block)
            case 6 -> new UseItem(stack(261, 1, 0), false);      // bow (with arrows)
            case 7 -> new UseItem(stack(332, 16, 0), false);     // snowball (thrown, no use)
            default -> new UseItem(stack(260, 4, 0), true);      // apple (hungry)
        };
    }

    /** A random item-use case: uses held, released, switched and interrupted while walking about. */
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
        UseItem main = useItem(rng);
        s.setup.add(slot(36, main.stack()));
        live.slots = 2;
        UseItem other = useItem(rng);
        s.setup.add(slot(37, other.stack()));
        if (rng.chance(0.8)) {
            s.setup.add(slot(9, stack(262, 16, 0)));
        }
        s.setup.add(health(20.0F, rng.chance(0.7) ? 6 + rng.nextInt(13) : 20, 0.0F));
        live.switchChance = 0.02;
        live.resyncChance = 0.02;
        live.flagsChance = 0.02;
        live.velocityChance = 0.02;
        live.finishMin = 30;
        live.finishMax = 36;
        if (rng.chance(0.2)) {
            live.finishMin = -1;
        }
        if (rng.chance(0.3)) {
            // Someone to hit (attack presses while using are dropped).
            double yr = yaw * Math.PI / 180.0;
            s.setup.add(spawn("player", 100, 0.5 - Math.sin(yr) * 2.5, 64, 0.5 + Math.cos(yr) * 2.5, yaw + 180.0F));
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
            int attackTick, String desc) {
        Scenario sc = flat(name, 0.0F).desc(desc);
        sc.mode(mode);
        Setup s = setupOf(sc, "attack");
        s.setup.add(spawn(target, 100, 0.5, 64, 3.3, 180.0F));
        if (held != null) {
            s.setup.add(slot(36, held));
        }
        for (int i = 0; i < 24; i++) {
            int keys;
            if (sprintKey) {
                keys = FORWARD | SPRINT;
            } else {
                keys = i == 1 ? 0 : FORWARD;
            }
            if (i == attackTick || i == attackTick + 12) {
                keys |= ATTACK;
            }
            // Look down at the target's body.
            sc.ticks.add(new Scenario.Tick(keys, 0.0F, 25.0F, List.of()));
        }
        return sc;
    }

    static List<Scenario> attackCases() {
        List<Scenario> out = new ArrayList<>();
        Scenario.GameMode sv = Scenario.GameMode.SURVIVAL, cr = Scenario.GameMode.CREATIVE;
        out.add(attackCase("attack_player_sprint_key", "player", null, sv, true, 5,
                "sprint key held: the hit slows to 0.6 and the sprint restarts in the same tick (no packet)"));
        out.add(attackCase("attack_player_double_tap", "player", null, sv, false, 6,
                "sprint by double tap: the hit ends the sprint (stop_sprinting)"));
        out.add(attackCase("attack_zombie_sprint", "zombie", null, sv, true, 5, "a mob is not hurt on the client: no slow-down"));
        out.add(attackCase("attack_player_knockback_walk", "player", stack(276, 1, 0, 19, 1), sv, false, 1,
                "knockback I while walking (the attack on the double-tap gap)"));
        out.add(attackCase("attack_boat_sprint", "boat", null, sv, true, 4, "a boat is hurt on the client"));
        out.add(attackCase("attack_minecart_sprint", "minecart", null, sv, true, 4, "a minecart is hurt on the client"));
        out.add(attackCase("attack_crystal_sprint", "end_crystal", null, sv, true, 4, "an end crystal is hurt on the client"));
        out.add(attackCase("attack_armor_stand_sprint", "armor_stand", null, sv, true, 4, "an armor stand is not"));
        out.add(attackCase("attack_painting_sprint", "painting", null, sv, true, 4,
                "a painting takes the hit in handleAttack: no slow-down"));
        out.add(attackCase("attack_item_frame_sprint", "item_frame", null, sv, true, 4,
                "an item frame takes the hit in handleAttack: no slow-down"));
        out.add(attackCase("attack_painting_pool_north", "painting:Pool:2", null, sv, true, 4,
                "a 2x1 painting facing the player (its centre half a block sideways)"));
        out.add(attackCase("attack_painting_pointer", "painting:Pointer:0", null, sv, true, 4, "a 4x4 painting"));
        out.add(attackCase("attack_leash_knot_sprint", "leash_knot", null, sv, true, 4, "a leash knot takes the hit too"));
        out.add(attackCase("attack_player_creative", "player", stack(276, 1, 0), cr, true, 5, "creative"));
        out.add(attackCase("attack_player_sharpness", "player", stack(276, 1, 0, 16, 5), sv, true, 5,
                "sharpness: the enchanted-hit particles, same slow-down"));
        Scenario block = attackCase("attack_and_block_same_tick", "player", stack(276, 1, 0), sv, true, 5,
                "attack and right click in one tick: the block packet carries the sword the hit just wore");
        Scenario.Tick bt = block.ticks.get(5);
        block.ticks.set(5, new Scenario.Tick(bt.keys() | USE, bt.yaw(), bt.pitch(), bt.events()));
        out.add(block);
                Scenario spec = attackCase("attack_player_spectator", "player", null, Scenario.GameMode.SPECTATOR, true, 5,
                "spectator: the attack packet only");
        // A spectator always flies (the server's abilities).
        spec.flying(true);
        out.add(spec);
        out.add(clicksCase("attack_player_clicks", Scenario.GameMode.SURVIVAL,
                "queued clicks: several attacks in one tick on one pick, the miss delay inside a tick"));
        out.add(clicksCase("attack_player_clicks_creative", Scenario.GameMode.CREATIVE,
                "queued clicks in creative: a miss has no delay"));
        return out;
    }

    /**
     * Queued clicks ({@link Clicks}) at a player 3.3 blocks ahead: a sprint hit of three clicks, two
     * more with the button held, misses at the sky (one swing, the delay holding back the rest; held,
     * it lasts into the next ticks; released, it ends with the tick), a yaw turn away (the pick reads
     * the head yaw of the tick before).
     */
    private static Scenario clicksCase(String name, Scenario.GameMode mode, String desc) {
        Scenario sc = flat(name, 0.0F).desc(desc);
        sc.mode(mode);
        Setup s = setupOf(sc, "attack");
        s.setup.add(spawn("player", 100, 0.5, 64, 3.3, 180.0F));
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
     * A right click on a target 1.5 blocks ahead, cooked beef in the hand and hungry: what the
     * entity's client-side interact returns decides whether the item use follows (doUse).
     */
    private static Scenario interactCase(String name, String target, List<Wire> extra, String desc) {
        Scenario sc = flat(name, 0.0F).desc(desc);
        Setup s = setupOf(sc, "attack");
        s.setup.add(spawn(target, 100, 0.5, 64, 2.0, 180.0F));
        s.setup.addAll(extra);
        s.setup.add(slot(36, stack(364, 5, 0)));
        s.setup.add(health(20.0F, 10, 0.0F));
        for (int i = 0; i < 16; i++) {
            sc.ticks.add(new Scenario.Tick(i >= 5 && i < 8 ? USE : 0, 0.0F, 30.0F, List.of()));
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
        s.setup.add(spawn(target, 100, 0.5, 64, 2.0, 180.0F));
        s.setup.add(slot(36, held));
        s.setup.add(health(20.0F, 10, 0.0F));
        for (int i = 0; i < 16; i++) {
            sc.ticks.add(new Scenario.Tick(i >= 5 && i < 8 ? USE : 0, 0.0F, 30.0F, List.of()));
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
        out.add(interactCase("interact_boat", "boat", List.of(), "a boat's interact is handled: no item use"));
        out.add(interactCase("interact_minecart", "minecart", List.of(), "a rideable minecart: handled"));
        out.add(interactCase("interact_minecart_chest", "minecart:1", List.of(), "a chest minecart: handled"));
        out.add(interactCase("interact_minecart_tnt", "minecart:3", List.of(), "a TNT minecart: not handled, the beef is eaten"));
        out.add(interactCase("interact_minecart_command", "minecart:6", List.of(), "a command block minecart: not handled"));
        out.add(interactCase("interact_armor_stand", "armor_stand", List.of(), "an armor stand handles interact-at: no interact, no use"));
        out.add(interactCase("interact_item_frame", "item_frame", List.of(), "an item frame: handled"));
        out.add(interactCase("interact_leash_knot", "leash_knot", List.of(), "a leash knot: handled"));
        out.add(interactCase("interact_zombie", "zombie", List.of(), "a zombie: not handled, the beef is eaten"));
        out.add(interactCase("interact_player", "player", List.of(), "another player: not handled"));
        return out;
    }

    static List<Scenario> attackGolden() {
        List<Scenario> out = attackCases();
        out.addAll(interactCases());
        out.addAll(mobCases());
        for (int i = 0; i < ATTACK_FUZZ; i++) {
            out.add(attackFuzz(1, i, 60));
        }
        out.addAll(aimCases());
        out.addAll(ageCases());
        out.addAll(respawnCases());
        out.addAll(horseCases());
        out.addAll(cakeCases());
        out.addAll(horseItemCases());
        out.addAll(respawnStateCases());
        return out;
    }

    /**
     * What a respawn leaves of the old player's health and air (appended cases):
     * {@code MinecraftClient.setDimensionAndSpawn} copies the entity data, then
     * {@code PlayerEntity.afterSpawn} heals the new player to its maximum (20: the attributes
     * are not copied). The absorption and the air stay the old ones; the client's own tick then fills
     * the air at once on land and runs it down under water. The cases record health, absorption, air.
     */
    static List<Scenario> respawnStateCases() {
        List<Scenario> out = new ArrayList<>();
        Scenario sc = respawnStateCase("respawn_low_health", FORWARD, 64.0, -6.5,
                "health 4 and absorption 3 with a maximum of 30: health 20 at the respawn, the absorption stays");
        Setup s = of(sc);
        s.setup.add(attribute("generic.maxHealth", 20.0, 0.5));
        s.setup.add(health(4.0F, 20, 0.0F));
        s.setup.add(selfFloat(17, 3.0F));
        out.add(sc);
        sc = respawnStateCase("respawn_low_air", FORWARD, 64.0, -6.5,
                "air 40 through a respawn on land: full again after the first tick");
        // One more in the respawn's tick, which the player's own tick has not filled yet.
        sc.ticks.set(8, new Scenario.Tick(FORWARD, 0.0F, 10.0F, List.of(selfAir(40), sc.ticks.get(8).events().get(0),
                sc.ticks.get(8).events().get(1))));
        out.add(sc);
        sc = respawnStateCase("respawn_low_air_water", 0, 64.0, -6.5,
                "air 40 through a respawn under water: the old air stays and runs down on the client");
        sc.fill(-8, 64, -12, 8, 69, 8, 9, 0);
        of(sc).setup.add(selfAir(40));
        out.add(sc);
        return out;
    }

    /** {@code keys} for 8 ticks, the respawn and the position (0.5, y, z) at tick 8, {@code keys} on. */
    private static Scenario respawnStateCase(String name, int keys, double y, double z, String desc) {
        Scenario sc = flat(name, 0.0F).desc(desc);
        setupOf(sc, "attack").self = true;
        for (int i = 0; i < 16; i++) {
            List<Scenario.Event> ev = i == 8 ? List.of(new Respawn(respawn()), position(0.5, y, z, 0.0F, 10.0F)) : List.of();
            sc.ticks.add(new Scenario.Tick(keys, 0.0F, 10.0F, ev));
        }
        return sc;
    }

    /**
     * Items on a horse (appended cases): {@code MobEntity.interact}'s leash checks, then {@code
     * HorseBaseEntity.interact}: spawn eggs, foods (a baby, a hurt horse, an untamed one with anything
     * but hay, golden foods on a tamed one at age 0), armour on a horse, chests on a tamed donkey,
     * saddles, leads, name tags with and without a custom name.
     */
    static List<Scenario> horseItemCases() {
        List<Scenario> out = new ArrayList<>();
        ItemStack wheat = stack(296, 1, 0), hay = stack(170, 1, 0), golden = stack(396, 1, 0);
        ItemStack armour = stack(417, 1, 0), saddle = stack(329, 1, 0), chest = stack(54, 1, 0);
        ItemStack lead = stack(420, 1, 0), egg = stack(383, 1, 100), plainTag = stack(421, 1, 0);
        ItemStack namedTag = stack(421, 1, 0).setCustomName("Ghast");
        out.add(horseCase("mob_horse_wheat", "", wheat, false, false, "wheat on an untamed horse: fed, one less"));
        out.add(horseCase("mob_horse_hay", "", hay, false, false, "hay on an untamed full horse: the angry sound"));
        out.add(horseCase("mob_horse_hay_hurt", "hurt", hay, false, false, "hay on a hurt horse: fed"));
        out.add(horseCase("mob_horse_tame_wheat", "tame", wheat, false, false, "wheat on a tamed full adult: on its back"));
        out.add(horseCase("mob_horse_tame_golden", "tame", golden, false, false, "a golden carrot on a tamed adult at age 0: fed"));
        out.add(horseCase("mob_horse_tame_golden_age1", "tame,age1", golden, false, false, "a golden carrot at age 1: on its back"));
        out.add(horseCase("mob_horse_baby_hay", "baby", hay, false, false, "hay on a baby: fed"));
        out.add(horseCase("mob_horse_armour", "", armour, false, false, "horse armour on an untamed horse: handled"));
        out.add(horseCase("mob_horse_donkey_armour", "donkey", armour, false, false, "horse armour on a donkey: the angry sound"));
        out.add(horseCase("mob_horse_tame_donkey_chest", "tame,donkey", chest, false, false, "a chest on a tamed donkey: on, one less"));
        out.add(horseCase("mob_horse_tame_donkey_has_chest", "tame,donkey,chest", chest, false, false, "a donkey with a chest: on its back"));
        out.add(horseCase("mob_horse_tame_saddle", "tame", saddle, false, false, "a saddle on a tamed adult: handled"));
        out.add(horseCase("mob_horse_tame_saddled_saddle", "tame,saddled", saddle, false, false, "a saddled horse: on its back"));
        out.add(horseCase("mob_horse_saddle", "", saddle, false, false, "a saddle on an untamed horse: the angry sound"));
        out.add(horseCase("mob_horse_lead", "", lead, false, false, "a lead: leashed, one less"));
        out.add(horseCase("mob_horse_zombie_lead", "zombie", lead, false, false, "a lead on an untamed zombie horse: refused"));
        out.add(horseCase("mob_horse_spawn_egg", "", egg, false, false, "a spawn egg: handled, nothing on the client"));
        out.add(horseCase("mob_horse_tame_named_tag", "tame", namedTag, false, false, "a named name tag on a tamed adult: used"));
        out.add(horseCase("mob_horse_tame_plain_tag", "tame", plainTag, false, false, "a name tag without a name: on its back"));
        out.add(horseCase("mob_horse_baby_named_tag", "baby", namedTag, false, false, "a named name tag on a baby: used"));
        out.add(horseCase("mob_horse_zombie_named_tag", "zombie", namedTag, false, false, "a named name tag on an untamed zombie horse: used"));
        Scenario leashed = horseCase("mob_horse_leashed_mine", "", null, false, false, "our own leash: it comes off, handled");
        PacketByteBuf b = buf();
        b.writeInt(100).writeInt(ME).writeByte(1);
        ((Setup) leashed.versionSetup).setup.add(new Wire(0x1B, bytes(b)));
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
        s.setup.add(slot(36, held));
        s.setup.add(health(20.0F, 5, 0.0F));
        for (int i = 0; i < 20; i++) {
            int keys = FORWARD | SPRINT | (i == 2 ? USE : 0);
            sc.ticks.add(new Scenario.Tick(keys, 0.0F, 23.0F, List.of()));
        }
        return sc;
    }

    /**
     * Right clicks on a horse (appended cases): {@code HorseBaseEntity.interact} on the client. With
     * an empty hand or an item it does not read, an adult without a rider takes the player
     * ({@code putPlayerOnBack} sets the player's yaw and pitch to the horse's before the tick's
     * movement packet; the server seats it), an untamed one answers an item with its angry sound, a
     * tamed adult opens its inventory to a sneaking player, an untamed undead horse and a baby refuse.
     * The horse stands 1.5 blocks ahead, turned to 135 degrees with a pitch of 22.5.
     */
    static List<Scenario> horseCases() {
        List<Scenario> out = new ArrayList<>();
        ItemStack stick = stack(280, 1, 0);
        out.add(horseCase("mob_horse_empty", "", null, false, false, "an untamed adult: the player is put on its back"));
        out.add(horseCase("mob_horse_tame_empty", "tame", null, false, false, "a tamed adult: on its back"));
        out.add(horseCase("mob_horse_tame_sneak", "tame", null, true, false, "a tamed adult, sneaking: its inventory, no snap"));
        out.add(horseCase("mob_horse_untamed_sneak", "", null, true, false, "an untamed adult, sneaking: on its back"));
        out.add(horseCase("mob_horse_baby_empty", "baby", null, false, false, "a baby: not handled"));
        out.add(horseCase("mob_horse_zombie_empty", "zombie", null, false, false, "an untamed zombie horse: refused"));
        out.add(horseCase("mob_horse_tame_zombie_empty", "tame_zombie", null, false, false, "a tamed zombie horse: on its back"));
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
            s.setup.add(spawn("zombie", 101, 0.5, 64, 2.0, 0.0F));
            PacketByteBuf b = buf();
            b.writeInt(101).writeInt(100).writeByte(0);
            s.setup.add(new Wire(0x1B, bytes(b)));
        }
        s.setup.add(slot(36, held));
        s.setup.add(health(20.0F, 10, 0.0F));
        for (int i = 0; i < 16; i++) {
            int keys = (i >= 5 && i < 8 ? USE : 0) | (sneak ? SNEAK : 0);
            sc.ticks.add(new Scenario.Tick(keys, 0.0F, 30.0F, List.of()));
        }
        return sc;
    }

    /**
     * A horse the server spawns (mob type 100) with its entity data: 16 the horse flags (2 tame), 19
     * the type (3 a zombie horse), 12 the age (-1 a baby). {@code state}: "", "tame", "baby", "zombie",
     * "tame_zombie".
     */
    static Wire horse(int id, String state, double x, double y, double z, float yaw, float pitch) {
        PacketByteBuf b = buf();
        b.writeVarInt(id);
        b.writeByte(100);
        b.writeInt(fixed(x)).writeInt(fixed(y)).writeInt(fixed(z));
        b.writeByte(angle(yaw)).writeByte(angle(pitch)).writeByte(angle(yaw));
        b.writeShort(0).writeShort(0).writeShort(0);
        b.writeByte(0).writeByte(0);
        int flags = (state.contains("tame") ? 2 : 0) | (state.contains("saddled") ? 4 : 0) | (state.contains("chest") ? 8 : 0);
        if (flags != 0) {
            b.writeByte(2 << 5 | 16).writeInt(flags);
        }
        if (state.contains("zombie")) {
            b.writeByte(19).writeByte(3);
        }
        if (state.contains("donkey")) {
            b.writeByte(19).writeByte(1);
        }
        if (state.contains("baby")) {
            b.writeByte(12).writeByte(-1);
        }
        if (state.contains("age1")) {
            b.writeByte(12).writeByte(1);
        }
        if (state.contains("hurt")) {
            b.writeByte(3 << 5 | 6).writeFloat(1.0F);
        }
        b.writeByte(0x7f);
        return new Wire(0x0F, bytes(b));
    }

    /**
     * A respawn of the living player into its own dimension (appended cases), followed by the server's
     * position in the same tick. {@code setDimensionAndSpawn} gives the new player all of the old
     * player's entity data ({@code writeUpdatedEntries}: the flags byte with the sprint bit) but nothing
     * else: its last sent sneak / sprint states start false, its attributes and food level are the
     * defaults (no sprint modifier, food 20 until the server's health update). Keys: {@code before} for
     * 8 ticks, then {@code after}, a pause of 3 ticks at tick 16, then {@code after} again.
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
            List<Scenario.Event> ev = i == 8 ? List.of(new Respawn(respawn()), position(0.5, 64.0, -6.5, 0.0F, 0.0F))
                    // The server's health update a few ticks after the respawn.
                    : i == 12 && food != 20 ? List.of(health(20.0F, food, 0.0F))
                    : List.of();
            sc.ticks.add(new Scenario.Tick(keys, 0.0F, 10.0F, ev));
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
        return new Wire(0x07, bytes(b));
    }

    /** The server's absolute position for us (no relative flags). */
    static Wire position(double x, double y, double z, float yaw, float pitch) {
        PacketByteBuf b = buf();
        b.writeDouble(x);
        b.writeDouble(y);
        b.writeDouble(z);
        b.writeFloat(yaw);
        b.writeFloat(pitch);
        b.writeByte(0);
        return new Wire(0x08, bytes(b));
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
        UUID id = UUID.fromString("91aeaa56-376b-4498-935b-2f7f68070635");
        b.writeLong(id.getMostSignificantBits());
        b.writeLong(id.getLeastSignificantBits());
        b.writeDouble(multiply);
        b.writeByte(2);
        return new Wire(0x20, bytes(b));
    }

    /** A float entry of our entity data: index 17 the absorption. */
    static Wire selfFloat(int index, float value) {
        PacketByteBuf b = buf();
        b.writeVarInt(ME);
        b.writeByte(3 << 5 | index);
        b.writeFloat(value);
        b.writeByte(0x7f);
        return new Wire(0x1c, bytes(b));
    }

    /** Our air in the entity data (index 1, a short). */
    static Wire selfAir(int value) {
        PacketByteBuf b = buf();
        b.writeVarInt(ME);
        b.writeByte(1 << 5 | 1);
        b.writeShort(value);
        b.writeByte(0x7f);
        return new Wire(0x1c, bytes(b));
    }

    /** Entity data of entity {@code id}: one byte entry {@code index} = {@code value}. */
    static Wire entityByte(int id, int index, int value) {
        PacketByteBuf b = buf();
        b.writeVarInt(id);
        b.writeByte(index).writeByte(value).writeByte(0x7f);
        return new Wire(0x1C, bytes(b));
    }

    /**
     * An ageable mob's size follows its age a tick late (appended cases): the client's
     * {@code PassiveEntity.tickMovement} sets the scale from {@code isBaby()} in the world tick, so the
     * crosshair of the tick whose packets change the age byte (12) still sees the old box. A cow (or
     * pig) 1.5 blocks ahead, the crosshair through the upper half of the adult box and above the
     * baby's: clicks in the tick the server makes it a baby and later, then in the tick it grows up
     * and later (a miss holds the button back for 10 ticks).
     */
    static List<Scenario> ageCases() {
        List<Scenario> out = new ArrayList<>();
        for (String kind : new String[] {"cow", "pig"}) {
            Scenario sc = flat("age_resize_" + kind, 0.0F)
                    .desc("a " + kind + " made a baby and grown up again: the box changes in the world tick after the packet");
            Setup s = setupOf(sc, "attack");
            s.setup.add(spawn(kind, 100, 0.5, 64, 2.0, 180.0F));
            for (int i = 0; i < 34; i++) {
                int keys = i == 3 || i == 6 || i == 18 || i == 30 ? ATTACK : 0;
                List<Scenario.Event> ev = i == 3 ? List.of(entityByte(100, 12, -1))
                        : i == 18 ? List.of(entityByte(100, 12, 0)) : List.of();
                // Through the adult's upper half, above the baby (with the 0.1 pick margin).
                sc.ticks.add(new Scenario.Tick(keys, 0.0F, kind.equals("cow") ? 15.0F : 24.0F, ev));
            }
            out.add(sc);
        }
        return out;
    }

    /**
     * Attacks and right clicks on the types with their own box from several aims: item frames
     * (empty, with an apple, with a map; facing the player and side on), paintings (1 x 1, 2 x 1,
     * 4 x 3, 4 x 4) and a leash knot, each aim a random point around the box (edges, the 0.1 pick
     * margin of paintings and knots, near misses); the 4 x 4 painting's corners are out of reach.
     */
    static List<Scenario> aimCases() {
        List<Scenario> out = new ArrayList<>();
        // name, kind, framed item (0 none, 1 apple, 2 map), box centre (x, y, z from block
        // (0, 64, 2)'s corner), half extents across and up, the axis the box is thin along
        Object[][] targets = {
            {"frame", "item_frame:2", 0, 0.5, 0.5, 0.96875, 0.375, 0.375, 'z'},
            {"frame_apple", "item_frame:2", 1, 0.5, 0.5, 0.96875, 0.375, 0.375, 'z'},
            {"frame_map", "item_frame:2", 2, 0.5, 0.5, 0.96875, 0.375, 0.375, 'z'},
            {"frame_east", "item_frame:3", 0, 0.03125, 0.5, 0.5, 0.375, 0.375, 'x'},
            {"painting_kebab", "painting:Kebab:2", 0, 0.5, 0.5, 0.96875, 0.5, 0.5, 'z'},
            {"painting_pool", "painting:Pool:2", 0, 0.0, 0.5, 0.96875, 1.0, 0.5, 'z'},
            {"painting_skeleton", "painting:Skeleton:2", 0, 0.0, 0.5, 0.96875, 2.0, 1.5, 'z'},
            {"painting_pointer", "painting:Pointer:2", 0, 0.0, 1.0, 0.96875, 2.0, 2.0, 'z'},
            {"knot", "leash_knot", 0, 0.5, 0.625, 0.5, 0.1875, 0.25, 'z'},
        };
        long seed = 0x61696d;
        for (Object[] t : targets) {
            for (boolean attack : new boolean[] {true, false}) {
                out.add(aimCase("aim_" + (attack ? "attack_" : "use_") + t[0], (String) t[1], (int) t[2], (double) t[3],
                        (double) t[4], (double) t[5], (double) t[6], (double) t[7], (char) t[8], attack, false, seed++));
            }
        }
        // An empty hand: a frame takes the click whether it holds an item or not.
        out.add(aimCase("aim_use_frame_bare", "item_frame:2", 0, 0.5, 0.5, 0.96875, 0.375, 0.375, 'z', false, true, seed++));
        out.add(aimCase("aim_use_frame_apple_bare", "item_frame:2", 1, 0.5, 0.5, 0.96875, 0.375, 0.375, 'z', false, true,
                seed++));
        return out;
    }

    /**
     * A target on block (0, 64, 2), the player standing still at (0.5, 64, 0.5) with apples (food
     * full: no eating) and pressing the attack (every 12 ticks: a miss's delay is 10) or use key
     * (every 5 ticks) once per aim; the look turns one tick before the press. Each aim looks at a
     * random point of the box's plane through its centre, up to 1.5 half extents away.
     */
    private static Scenario aimCase(String name, String kind, int framed, double cx, double cy, double cz, double h, double hy,
            char thin, boolean attack, boolean bare, long seed) {
        Scenario sc = flat(name, 0.0F).desc("clicks at a " + kind + " from random aims around its box");
        Setup s = setupOf(sc, "attack");
        s.setup.add(spawn(kind, 100, 0.5, 64, 2.5, 180.0F));
        if (framed > 0) {
            // The frame's item: entity data 8 (an item stack, type 5).
            PacketByteBuf m = buf();
            m.writeVarInt(100);
            m.writeByte(5 << 5 | 8);
            m.writeItemStack(framed == 2 ? stack(358, 1, 3) : stack(260, 1, 0));
            m.writeByte(0x7f);
            s.setup.add(new Wire(0x1C, bytes(m)));
        }
        if (!bare) {
            s.setup.add(slot(36, stack(260, 3, 0)));
        }
        s.setup.add(health(20.0F, 20, 5.0F));
        Rng r = new Rng(seed);
        int start = 3, every = attack ? 12 : 5, aims = attack ? 6 : 9;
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
        s.setup.add(slot(36, held));
        s.setup.add(slot(37, stack(276, 1, 0)));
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
        out.add(useCase("use_potion", stack(373, 1, 8193), 20, 32, "a potion", 2, 44));
        out.add(useCase("use_sword_block", stack(276, 1, 0), 20, -1, "sword block (72000 ticks), released", 2, 20, 25, 27));
        out.add(useCase("use_bow", stack(261, 1, 0), 20, -1, "bow drawn and released", 2, 25, 30, 33));
        out.add(useCase("use_snowball", stack(332, 16, 0), 20, -1, "a snowball is thrown (no use)", 2, 14));
        Scenario sw = useCase("use_beef_switched", stack(364, 5, 0), 10, -1, "the hotbar key ends the use", 3, 30);
        sw.ticks.set(12, new Scenario.Tick(sw.ticks.get(12).keys(), 0.0F, 10.0F, List.of(new Hotbar(1))));
        out.add(sw);
        for (Object[] f : new Object[][] {
                {"use_potion_split_finish", stack(373, 1, 8193), 20, "a potion drunk: the client's bottle before the server's set_slot"},
                {"use_milk_split_finish", stack(335, 1, 0), 20, "a milk bucket: the client's empty bucket first"},
                {"use_stew_split_finish", stack(282, 1, 0), 10, "mushroom stew: the client's bowl first"}}) {
            Scenario sf = useCase((String) f[0], (ItemStack) f[1], (Integer) f[2], 32, (String) f[3], 3, 60);
            ((Setup) sf.versionSetup).live.splitFinish = true;
            out.add(sf);
        }
        Scenario held = useCase("use_apple_held_split_finish", stack(322, 64, 0), 20, 32,
                "a golden apple eaten with the button held through the finish; the server's set_slot comes"
                        + " a tick after its finish (Paper)", 3, 60);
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
        // Stone held on the floor while standing: one placed ahead, then its north face clicked
        // (the block would go where the player stands: refused).
        Scenario ip = flat("use_block_into_player", 0.0F).desc("stone held on the floor: one placed ahead, then its"
                + " north face clicked (the block would go where the player stands: refused)");
        ip.pitch = 70.0F;
        Setup is = setupOf(ip, "use");
        is.setup.add(slot(36, stack(1, 32, 0)));
        is.setup.add(health(20.0F, 20, 0.0F));
        for (int i = 0; i < 24; i++) {
            ip.ticks.add(new Scenario.Tick(i >= 2 && i < 22 ? USE : 0, 0.0F, 70.0F, List.of()));
        }
        out.add(ip);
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
