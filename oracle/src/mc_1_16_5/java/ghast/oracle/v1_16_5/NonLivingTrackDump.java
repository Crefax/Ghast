package ghast.oracle.v1_16_5;

import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import net.minecraft.block.Block;
import net.minecraft.block.Blocks;
import net.minecraft.entity.Entity;
import net.minecraft.entity.EntityType;
import net.minecraft.entity.ItemEntity;
import net.minecraft.entity.TntEntity;
import net.minecraft.entity.data.DataTracker;
import net.minecraft.entity.data.TrackedData;
import net.minecraft.entity.projectile.ArrowEntity;
import net.minecraft.entity.projectile.WitherSkullEntity;
import net.minecraft.item.ItemStack;
import net.minecraft.item.Items;
import net.minecraft.network.NetworkSide;
import net.minecraft.network.NetworkState;
import net.minecraft.network.Packet;
import net.minecraft.network.PacketByteBuf;
import net.minecraft.network.listener.ClientPlayPacketListener;
import net.minecraft.network.packet.s2c.play.EntitiesDestroyS2CPacket;
import net.minecraft.network.packet.s2c.play.EntityPositionS2CPacket;
import net.minecraft.network.packet.s2c.play.EntityS2CPacket;
import net.minecraft.network.packet.s2c.play.EntitySpawnS2CPacket;
import net.minecraft.network.packet.s2c.play.EntityTrackerUpdateS2CPacket;
import net.minecraft.network.packet.s2c.play.EntityVelocityUpdateS2CPacket;
import net.minecraft.network.packet.s2c.play.ExperienceOrbSpawnS2CPacket;
import net.minecraft.util.math.Vec3d;
import net.minecraft.util.registry.Registry;

import java.io.IOException;
import java.util.ArrayList;
import java.util.List;
import java.util.Random;
import java.util.UUID;
import java.util.function.Consumer;
import java.util.function.Supplier;

/**
 * 1.16.5 client-side physics of non-living entities through the real client: projectiles, item entities,
 * experience orbs, primed TNT and falling blocks are spawned with {@code spawn_entity} /
 * {@code spawn_entity_experience_orb} (each followed by the velocity packet a server sends after a spawn)
 * and then moved, looked, teleported, given motion and entity data (no gravity, fuses, dangerous skulls,
 * arrow colours, item stacks) and destroyed by random packets, all handled by the real
 * {@code ClientPlayNetworkHandler}; between batches the client ticks ({@code ClientWorld.tickEntities})
 * over a stone floor with walls, a water pool and slippery or slow patches. Each tick line lists the
 * packets (name + body hex) and every entity as the client holds it after the packets, before the tick:
 * position, motion, rotation, ground flag (raw hex bits). The player is a spectator high above. A client
 * entity's random is unseeded in vanilla: the dump reseeds it with the entity id after the spawn, as the
 * Rust client seeds its copy. After those cases come a third as many orb cases (orbCase: our player on the
 * floor, other players around it, orbs following them). Schema: oracle/README.md,
 * "nonliving_tracking.jsonl.gz".
 */
final class NonLivingTrackDump {
    static final int CASES = 12;
    static final int TICKS = 48;
    private static final int ID_BASE = 100;
    private static final int ID_COUNT = 14;
    private static final int MAX_ENTITIES = 9;

    private NonLivingTrackDump() {}

    /*
     * Entity hits are not part of this dump (a projectile hits entities that collide: primed TNT, falling blocks
     * and the large fireball; a fishing bobber also hits item entities), so a case holds either projectiles that
     * nothing can hit (no items), or the colliding kinds without projectiles, or one large fireball among items
     * and orbs.
     */
    private static final String[] PROJECTILES = {
        "experience_orb", "arrow", "spectral_arrow", "trident", "snowball", "egg", "ender_pearl", "potion",
        "experience_bottle", "small_fireball", "dragon_fireball", "wither_skull", "fishing_bobber",
    };
    private static final String[] DROPS = {"item", "item", "experience_orb", "tnt", "falling_block"};
    private static final String[] FIREBALL = {"item", "experience_orb", "fireball"};

    private static String[] pool(int index) {
        return switch (index % 6) {
            case 0, 1, 3 -> PROJECTILES;
            case 2, 4 -> DROPS;
            default -> FIREBALL;
        };
    }

    private static TrackedData<Boolean> NO_GRAVITY;
    private static TrackedData<ItemStack> ITEM_STACK;
    private static TrackedData<Integer> TNT_FUSE;
    private static TrackedData<Boolean> SKULL_DANGEROUS;
    private static TrackedData<Integer> ARROW_COLOR;

    @SuppressWarnings("unchecked")
    private static void init() {
        Harness.init();
        if (ITEM_STACK != null) {
            return;
        }
        NO_GRAVITY = (TrackedData<Boolean>) Reflect.get(Entity.class, null, "NO_GRAVITY");
        ITEM_STACK = (TrackedData<ItemStack>) Reflect.get(ItemEntity.class, null, "STACK");
        TNT_FUSE = (TrackedData<Integer>) Reflect.get(TntEntity.class, null, "FUSE");
        SKULL_DANGEROUS = (TrackedData<Boolean>) Reflect.get(WitherSkullEntity.class, null, "CHARGED");
        ARROW_COLOR = (TrackedData<Integer>) Reflect.get(ArrowEntity.class, null, "COLOR");
    }

    static void lines(long seed, int cases, int ticks, Consumer<String> sink) {
        init();
        for (int c = 0; c < cases; c++) {
            one(seed, c, ticks, sink);
        }
        // Then a third as many cases of orbs around players (orbCase).
        for (int k = 0; k < (cases + 2) / 3; k++) {
            orbCase(seed, k, ticks, sink);
        }
        // Then a third as many pickup cases (pickupCase).
        for (int k = 0; k < (cases + 2) / 3; k++) {
            pickupCase(seed, k, ticks, sink);
        }
        // Then one case of falling blocks spawned on their own block (ownBlockCase).
        ownBlockCase(seed, ticks, sink);
    }

    // ---------------------------------------------------------------------------------------------
    // falling blocks on their own block

    /*
     * FallingBlockEntity.tick on the client: on its first tick (timeFalling 0, never synced) a falling block
     * whose cell holds its own block removes that block from the client world (World.removeBlock) and then
     * moves (no collision with the cell any more); on another block it stays inside it. Falling sand, gravel
     * and an anvil are spawned on sand / gravel / anvil cells (a pillar, a floating block, a floor cell), a
     * falling gravel on sand (no removal), and later a falling sand on a cell its predecessor already
     * cleared. Tick lines add "cells": the client's block state id (Block.getRawIdFromState) at each listed
     * cell, before the tick.
     */
    private static void ownBlockCase(long seed, int ticks, Consumer<String> sink) {
        Rng rng = new Rng(seed * 0x2545F4914F6CDD1DL + 0x6f776e62L);
        Scenario sc = new Scenario("nonliving_falling_own_block");
        sc.outside = Scenario.Outside.AIR;
        sc.gameMode = Scenario.GameMode.SPECTATOR;
        sc.flying = true;
        sc.spawn(0.5, 300, 0.5, 0, 0);
        for (int t = 0; t < ticks; t++) {
            sc.ticks.add(new Scenario.Tick(0, 0, 0, List.of()));
        }
        int k = 2 + sc.ticks.size() / 12;
        sc.fill(-16 * k, 63, -16 * k, 16 * k + 15, 63, 16 * k + 15, States.id("stone"), 0);
        int sand = Block.getRawIdFromState(Blocks.SAND.getDefaultState());
        int gravel = Block.getRawIdFromState(Blocks.GRAVEL.getDefaultState());
        int anvil = Block.getRawIdFromState(Blocks.ANVIL.getDefaultState());
        sc.fill(3, 64, 3, 3, 66, 3, sand, 0);
        sc.fill(-3, 63, -3, -3, 63, -3, gravel, 0);
        sc.fill(0, 70, 5, 0, 70, 5, sand, 0);
        sc.fill(5, 64, -2, 5, 64, -2, anvil, 0);
        sc.fill(-5, 64, 4, -5, 64, 4, sand, 0);
        Harness.Run run = new Harness.Run(sc);
        Case c = new Case(rng, run, DROPS);
        c.cells = List.of(new net.minecraft.util.math.BlockPos(3, 64, 3), new net.minecraft.util.math.BlockPos(3, 65, 3),
                new net.minecraft.util.math.BlockPos(3, 66, 3), new net.minecraft.util.math.BlockPos(-3, 63, -3),
                new net.minecraft.util.math.BlockPos(0, 70, 5), new net.minecraft.util.math.BlockPos(5, 64, -2),
                new net.minecraft.util.math.BlockPos(-5, 64, 4));
        String h = Recorder.header(sc, run, Main.VERSION);
        Json extra = new Json().beginObject().field("case", 0).field("seed", seed)
                .field("player_id", Harness.PLAYER_ENTITY_ID).field("own_block", true).endObject();
        sink.accept(h.substring(0, h.length() - 1) + ",\"tracking\":" + extra + "}");
        try {
            for (int t = 0; t < ticks; t++) {
                c.packets.clear();
                if (t == 0) {
                    fallingAt(c, 100, 3.5, 64, 3.5, sand);
                    fallingAt(c, 101, 3.5, 66, 3.5, sand);
                    fallingAt(c, 102, -2.5, 63, -2.5, gravel);
                    fallingAt(c, 103, 0.5, 70, 5.5, sand);
                    fallingAt(c, 104, 5.5, 64, -1.5, anvil);
                    fallingAt(c, 105, -4.5, 64, 4.5, gravel);
                } else if (t == 12) {
                    fallingAt(c, 106, 3.5, 64, 3.5, sand);
                }
                sink.accept(record(c, t));
                run.step(sc.ticks.get(t));
            }
        } finally {
            Harness.releaseKeys();
        }
    }

    /** A falling block of state {@code data} spawned at rest at a position (spawn_entity, no motion). */
    private static void fallingAt(Case c, int id, double x, double y, double z, int data) {
        EntityType<?> type = EntityType.FALLING_BLOCK;
        UUID uuid = new UUID(0x66616c6cL, id);
        send(c, "spawn_entity", EntitySpawnS2CPacket::new, b -> {
            b.writeVarInt(id);
            b.writeUuid(uuid);
            b.writeVarInt(Registry.ENTITY_TYPE.getRawId(type));
            b.writeDouble(x);
            b.writeDouble(y);
            b.writeDouble(z);
            b.writeByte(0);
            b.writeByte(0);
            b.writeInt(data);
            b.writeShort(0);
            b.writeShort(0);
            b.writeShort(0);
        });
        Entity e = c.run.world.getEntityById(id);
        if (e != null) {
            Reflect.set(Entity.class, e, "random", new Random(id));
        }
    }

    static final class Case {
        final Rng rng;
        final Harness.Run run;
        final List<String[]> packets = new ArrayList<>();
        final String[] pool;
        /** An orb case: other players come and go, our player stands on the floor. */
        boolean orbs;
        /** A pickup case: collect packets, item counts in the lines. */
        boolean pickup;
        /** Removals the server sends on the next tick (a pickup's discard seen a tick later). */
        final List<Integer> later = new ArrayList<>();
        /** Cells whose client block state the tick lines list ({@code cells}; empty: none). */
        List<net.minecraft.util.math.BlockPos> cells = List.of();

        Case(Rng rng, Harness.Run run, String[] pool) {
            this.rng = rng;
            this.run = run;
            this.pool = pool;
        }
    }

    // ---------------------------------------------------------------------------------------------
    // pickups

    /*
     * The plain setup (our player a spectator high above) with item entities, orbs, arrows, tridents and a
     * snowball, and collect packets among the others: onItemPickupAnimation shrinks an item's stack by the
     * amount (removed once empty) and removes anything else, orbs included. The collector is our player,
     * another player (standing far above, out of every orb's reach) or an id the client does not know (the
     * client falls back to its own player). The server's follow-up comes in vanilla order: a full pickup or an
     * arrow's discard is an entity_destroy right after the collect (or on the next tick), an orb may be
     * destroyed once its count ran out, a partial pickup may be followed by the stack's new entity data (a
     * merge). Tick lines add "count" (the stack size) to items.
     */
    private static final String[] PICKUP_POOL = {
        "item", "item", "item", "experience_orb", "experience_orb", "arrow", "trident", "snowball",
    };
    private static final int COLLECTOR_ID = 230;
    private static final int UNKNOWN_COLLECTOR_ID = 999;

    /** Drops the pickup particle (drawn only: it never reaches an entity's state). */
    static final class NoPickupParticles extends net.minecraft.client.particle.ParticleManager {
        private NoPickupParticles() {
            super(null, null); // never called: allocated without its constructor
        }

        @Override
        public void addParticle(net.minecraft.client.particle.Particle particle) {
        }
    }

    private static void pickupCase(long seed, int index, int ticks, Consumer<String> sink) {
        net.minecraft.client.MinecraftClient mc = net.minecraft.client.MinecraftClient.getInstance();
        net.minecraft.client.particle.ParticleManager particles = mc.particleManager;
        Reflect.set(net.minecraft.client.MinecraftClient.class, mc, "particleManager", Reflect.allocate(NoPickupParticles.class));
        try {
            pickupCase1(seed, index, ticks, sink);
        } finally {
            Reflect.set(net.minecraft.client.MinecraftClient.class, mc, "particleManager", particles);
        }
    }

    private static void pickupCase1(long seed, int index, int ticks, Consumer<String> sink) {
        Rng rng = new Rng(seed * 0x5851F42D4C957F2DL + index * 6151L + 0x7069636bL);
        Scenario sc = new Scenario("nonliving_pickup_" + index);
        sc.outside = Scenario.Outside.AIR;
        sc.gameMode = Scenario.GameMode.SPECTATOR;
        sc.flying = true;
        sc.spawn(0.5, 300, 0.5, 0, 0);
        for (int t = 0; t < ticks; t++) {
            sc.ticks.add(new Scenario.Tick(0, 0, 0, List.of()));
        }
        world(sc, rng);
        Harness.Run run = new Harness.Run(sc);
        Case c = new Case(rng, run, PICKUP_POOL);
        c.pickup = true;
        String h = Recorder.header(sc, run, Main.VERSION);
        Json extra = new Json().beginObject().field("case", index).field("seed", seed)
                .field("player_id", Harness.PLAYER_ENTITY_ID).field("pickup", true).field("collector", COLLECTOR_ID).endObject();
        sink.accept(h.substring(0, h.length() - 1) + ",\"tracking\":" + extra + "}");
        try {
            for (int t = 0; t < ticks; t++) {
                c.packets.clear();
                for (int id : c.later) {
                    destroy(c, id);
                }
                c.later.clear();
                if (t == 0) {
                    collector(c);
                }
                int actions = t == 0 ? 4 : c.rng.chance(0.45) ? 0 : c.rng.range(1, 3);
                for (int a = 0; a < actions; a++) {
                    Entity e = anyEntity(c);
                    if (e != null && c.rng.chance(0.3)) {
                        pickup(c, e);
                    } else {
                        action(c);
                    }
                }
                sink.accept(record(c, t));
                run.step(sc.ticks.get(t));
            }
        } finally {
            Harness.releaseKeys();
        }
    }

    /** The other player that picks things up: on the tab list, standing far above the entities. */
    private static void collector(Case c) {
        UUID uuid = new UUID(0x7069_636b_7570_0000L, 1);
        send(c, "player_info", net.minecraft.network.packet.s2c.play.PlayerListS2CPacket::new, b -> {
            b.writeVarInt(0); // ADD_PLAYER
            b.writeVarInt(1);
            b.writeUuid(uuid);
            b.writeString("collector");
            b.writeVarInt(0);
            b.writeVarInt(0);
            b.writeVarInt(0);
            b.writeBoolean(false);
        });
        send(c, "named_entity_spawn", net.minecraft.network.packet.s2c.play.PlayerSpawnS2CPacket::new, b -> {
            b.writeVarInt(COLLECTOR_ID);
            b.writeUuid(uuid);
            b.writeDouble(0.5);
            b.writeDouble(250);
            b.writeDouble(0.5);
            b.writeByte(0);
            b.writeByte(0);
        });
    }

    private static void pickup(Case c, Entity e) {
        Rng r = c.rng;
        int id = r.chance(0.08) ? ID_BASE + r.nextInt(ID_COUNT) : e.getEntityId();
        int w = r.nextInt(10);
        int collector = w < 4 ? Harness.PLAYER_ENTITY_ID : w < 8 ? COLLECTOR_ID : UNKNOWN_COLLECTOR_ID;
        Entity target = c.run.world.getEntityById(id);
        int held = target instanceof ItemEntity ? ((ItemEntity) target).getStack().getCount() : 0;
        int amount;
        if (target instanceof ItemEntity) {
            // The server sends the count it held: the client's, or a smaller or larger one when its view was stale.
            int k = r.nextInt(10);
            amount = k < 5 ? held : k < 8 ? r.range(1, Math.max(1, held - 1)) : k < 9 ? held + r.range(1, 5) : 0;
        } else {
            amount = r.chance(0.9) ? 1 : r.range(0, 3);
        }
        int amt = amount;
        send(c, "collect", net.minecraft.network.packet.s2c.play.ItemPickupAnimationS2CPacket::new, b -> {
            b.writeVarInt(id);
            b.writeVarInt(collector);
            b.writeVarInt(amt);
        });
        if (target == null) {
            return;
        }
        // The server's own follow-up (its entity is discarded, its orb count runs out, its stack shrinks).
        boolean discard;
        if (target instanceof ItemEntity) {
            if (amount >= held) {
                discard = r.chance(0.8);
            } else {
                discard = false;
                if (r.chance(0.4)) {
                    int left = r.chance(0.7) ? held - amount : r.range(1, 64);
                    List<DataTracker.Entry<?>> meta = new ArrayList<>();
                    meta.add(new DataTracker.Entry<>(ITEM_STACK, new ItemStack(Items.WHEAT, left)));
                    metadata(c, id, meta);
                }
            }
        } else if (kind(target).equals("experience_orb")) {
            discard = r.chance(0.5);
        } else {
            discard = r.chance(0.9);
        }
        if (discard) {
            if (r.chance(0.7)) {
                destroy(c, id);
            } else {
                c.later.add(id);
            }
        }
    }

    private static void one(long seed, int index, int ticks, Consumer<String> sink) {
        Rng rng = new Rng(seed * 0x9E3779B97F4A7C15L + index * 104729L + 31);
        Scenario sc = new Scenario("nonliving_tracking_" + index);
        sc.outside = Scenario.Outside.AIR;
        sc.gameMode = Scenario.GameMode.SPECTATOR;
        sc.flying = true;
        sc.spawn(0.5, 300, 0.5, 0, 0);
        for (int t = 0; t < ticks; t++) {
            sc.ticks.add(new Scenario.Tick(0, 0, 0, List.of()));
        }
        world(sc, rng);
        Harness.Run run = new Harness.Run(sc);
        Case c = new Case(rng, run, pool(index));
        String h = Recorder.header(sc, run, Main.VERSION);
        Json extra = new Json().beginObject().field("case", index).field("seed", seed)
                .field("player_id", Harness.PLAYER_ENTITY_ID).endObject();
        sink.accept(h.substring(0, h.length() - 1) + ",\"tracking\":" + extra + "}");
        try {
            for (int t = 0; t < ticks; t++) {
                c.packets.clear();
                int actions = t == 0 ? 4 : c.rng.chance(0.55) ? 0 : c.rng.range(1, 3);
                for (int a = 0; a < actions; a++) {
                    action(c);
                }
                sink.accept(record(c, t));
                run.step(sc.ticks.get(t));
            }
        } finally {
            Harness.releaseKeys();
        }
    }

    // ---------------------------------------------------------------------------------------------
    // orbs around players

    /*
     * Orbs (and some items) spawn around our player, who stands still on the floor in survival, and
     * around up to three other players. Those are listed (player_info), spawn, move (relative moves and
     * teleports: the client interpolates them over three ticks), crouch, glide or swim (entity flags with
     * the matching pose, as a server sends them), turn spectator and back, and leave. Each orb follows the
     * nearest non-spectator within 8 blocks (World.getPlayers(), the client's own tick of the orb). Each
     * other player keeps to its own half-plane away from our player, so nothing pushes ours.
     */
    private static final String[] ORB_POOL = {"experience_orb", "experience_orb", "experience_orb", "item"};
    private static final int ORB_PLAYERS = 3;
    private static final int PLAYER_ID_BASE = 200;
    private static final double OWN_X = 0.5, OWN_Y = 64, OWN_Z = 0.5;
    private static TrackedData<Byte> FLAGS;
    private static TrackedData<net.minecraft.entity.EntityPose> POSE;

    @SuppressWarnings("unchecked")
    private static UUID orbPlayerUuid(int k) {
        if (FLAGS == null) {
            FLAGS = (TrackedData<Byte>) Reflect.get(Entity.class, null, "FLAGS");
            POSE = (TrackedData<net.minecraft.entity.EntityPose>) Reflect.get(Entity.class, null, "POSE");
        }
        return new UUID(0x6f72_6270_6c61_7900L, k);
    }

    private static void orbCase(long seed, int index, int ticks, Consumer<String> sink) {
        orbPlayerUuid(0);
        Rng rng = new Rng(seed * 0x2545F4914F6CDD1DL + index * 7919L + 0x6f7262L);
        Scenario sc = new Scenario("nonliving_orbs_" + index);
        sc.outside = Scenario.Outside.AIR;
        sc.gameMode = Scenario.GameMode.SURVIVAL;
        sc.flying = false;
        sc.spawn(OWN_X, OWN_Y, OWN_Z, 0, 0);
        for (int t = 0; t < ticks; t++) {
            sc.ticks.add(new Scenario.Tick(0, 0, 0, List.of()));
        }
        orbWorld(sc, rng);
        Harness.Run run = new Harness.Run(sc);
        Case c = new Case(rng, run, ORB_POOL);
        c.orbs = true;
        String h = Recorder.header(sc, run, Main.VERSION);
        Json extra = new Json().beginObject().field("case", index).field("seed", seed)
                .field("player_id", Harness.PLAYER_ENTITY_ID).field("orbs", true)
                .fieldF64("own_x", OWN_X).fieldF64("own_y", OWN_Y).fieldF64("own_z", OWN_Z).endObject();
        sink.accept(h.substring(0, h.length() - 1) + ",\"tracking\":" + extra + "}");
        try {
            for (int t = 0; t < ticks; t++) {
                c.packets.clear();
                int actions = t == 0 ? 5 : c.rng.chance(0.4) ? 0 : c.rng.range(1, 3);
                for (int a = 0; a < actions; a++) {
                    orbAction(c);
                }
                sink.accept(record(c, t));
                run.step(sc.ticks.get(t));
            }
        } finally {
            Harness.releaseKeys();
        }
    }

    /** The stone floor with a few patches and walls, none within two blocks of our player. */
    private static void orbWorld(Scenario sc, Rng r) {
        int stone = States.id("stone");
        int k = 2 + sc.ticks.size() / 12;
        sc.fill(-16 * k, 63, -16 * k, 16 * k + 15, 63, 16 * k + 15, stone, 0);
        String[] patches = {"ice", "slime_block", "soul_sand", "honey_block"};
        String[] walls = {"stone", "glass", "oak_fence", "smooth_stone_slab[type=bottom]"};
        for (int i = r.range(1, 3); i > 0; i--) {
            int x = r.range(3, 7) * (r.chance(0.5) ? 1 : -1), z = r.range(-8, 8);
            int w = r.range(1, 3), d = r.range(1, 3);
            // away from our player on either side
            sc.fill(x < 0 ? x - w : x, 63, z, x < 0 ? x : x + w, 63, z + d, States.id(r.pick(patches)), 0);
        }
        for (int i = r.range(0, 2); i > 0; i--) {
            int x = r.range(-9, 9), z = r.range(3, 8) * (r.chance(0.5) ? 1 : -1);
            sc.fill(x, 64, z, x + r.range(1, 5), 63 + r.range(1, 3), z, States.id(r.pick(walls)), 0);
        }
    }

    private static List<net.minecraft.entity.player.PlayerEntity> remotes(Case c) {
        List<net.minecraft.entity.player.PlayerEntity> out = new ArrayList<>();
        for (Entity e : c.run.world.getEntities()) {
            if (e instanceof net.minecraft.entity.player.PlayerEntity p && e.getEntityId() != Harness.PLAYER_ENTITY_ID) {
                out.add(p);
            }
        }
        out.sort((a, b) -> Integer.compare(a.getEntityId(), b.getEntityId()));
        return out;
    }

    private static void orbAction(Case c) {
        Rng r = c.rng;
        List<net.minecraft.entity.player.PlayerEntity> ps = remotes(c);
        double w = r.nextDouble() * 100;
        if (w < 34) {
            Entity e = anyEntity(c);
            if (e == null || entities(c).size() < MAX_ENTITIES && r.chance(0.6)) {
                orbSpawn(c, ps);
            } else if (r.chance(0.12)) {
                destroy(c, e.getEntityId());
            } else if (r.chance(0.5)) {
                velocity(c, e, motion(r, kind(e)));
            } else if (r.chance(0.6)) {
                move(c, e);
            } else {
                teleport(c, e);
            }
        } else if (ps.isEmpty() || (ps.size() < ORB_PLAYERS && w < 44)) {
            spawnPlayer(c);
        } else {
            net.minecraft.entity.player.PlayerEntity p = ps.get(r.nextInt(ps.size()));
            if (w < 74) {
                movePlayer(c, p);
            } else if (w < 86) {
                // Crouching, gliding or swimming: the flags and the pose a server sends together.
                int f = r.nextInt(10);
                byte flags = (byte) (f < 5 ? 0x02 : f < 6 ? 0x80 : f < 7 ? 0x10 : 0);
                net.minecraft.entity.EntityPose pose = f < 5 ? net.minecraft.entity.EntityPose.CROUCHING
                        : f < 6 ? net.minecraft.entity.EntityPose.FALL_FLYING
                        : f < 7 ? net.minecraft.entity.EntityPose.SWIMMING : net.minecraft.entity.EntityPose.STANDING;
                List<DataTracker.Entry<?>> v = new ArrayList<>();
                v.add(new DataTracker.Entry<>(FLAGS, flags));
                v.add(new DataTracker.Entry<>(POSE, pose));
                metadata(c, p.getEntityId(), v);
            } else if (w < 94) {
                gameMode(c, p.getUuid(), p.isSpectator() ? r.pick(new Integer[] {0, 1}) : 3);
            } else {
                destroy(c, p.getEntityId());
            }
        }
    }

    static void destroy(Case c, int id) {
        send(c, "entity_destroy", EntitiesDestroyS2CPacket::new, b -> {
            b.writeVarInt(1);
            b.writeVarInt(id);
        });
    }

    /** An orb (or an item) near one of the players, ours or another. */
    private static void orbSpawn(Case c, List<net.minecraft.entity.player.PlayerEntity> ps) {
        Rng r = c.rng;
        int id = ID_BASE + r.nextInt(ID_COUNT);
        String kind = r.pick(c.pool);
        double ax = OWN_X, az = OWN_Z;
        if (!ps.isEmpty() && !r.chance(0.4)) {
            net.minecraft.entity.player.PlayerEntity p = ps.get(r.nextInt(ps.size()));
            ax = p.getX();
            az = p.getZ();
        }
        double x = near(r, ax, 8), y = 64 + r.nextDouble() * 4, z = near(r, az, 8);
        Vec3d movement = motion(r, kind);
        if (kind.equals("experience_orb")) {
            int amount = r.range(1, 20);
            send(c, "spawn_entity_experience_orb", ExperienceOrbSpawnS2CPacket::new, b -> {
                b.writeVarInt(id);
                b.writeDouble(x);
                b.writeDouble(y);
                b.writeDouble(z);
                b.writeShort(amount);
            });
        } else {
            UUID uuid = new UUID(r.nextLong(), r.nextLong());
            byte pitch = (byte) r.nextInt(256), yaw = (byte) r.nextInt(256);
            send(c, "spawn_entity", EntitySpawnS2CPacket::new, b -> {
                b.writeVarInt(id);
                b.writeUuid(uuid);
                b.writeVarInt(Registry.ENTITY_TYPE.getRawId(EntityType.ITEM));
                b.writeDouble(x);
                b.writeDouble(y);
                b.writeDouble(z);
                b.writeByte(pitch);
                b.writeByte(yaw);
                b.writeInt(0);
                b.writeShort(unit(movement.x));
                b.writeShort(unit(movement.y));
                b.writeShort(unit(movement.z));
            });
        }
        Entity e = c.run.world.getEntityById(id);
        if (e == null || e instanceof net.minecraft.entity.player.PlayerEntity) {
            return;
        }
        Reflect.set(Entity.class, e, "random", new Random(id));
        if (e instanceof ItemEntity) {
            List<DataTracker.Entry<?>> meta = new ArrayList<>();
            meta.add(new DataTracker.Entry<>(ITEM_STACK, new ItemStack(Items.WHEAT, r.range(1, 64))));
            metadata(c, id, meta);
        }
        velocity(c, e, movement);
    }

    /** Each other player keeps to its own half-plane away from our player's box (no pushes). */
    private static boolean allowed(int k, double x, double z) {
        return switch (k % 3) {
            case 0 -> x <= OWN_X - 1.3;
            case 1 -> x >= OWN_X + 1.3;
            default -> z >= OWN_Z + 1.3;
        };
    }

    /** A random place in player {@code k}'s half-plane within about 7.5 blocks (null: none). */
    private static double[] place(Rng r, int k) {
        for (int i = 0; i < 12; i++) {
            double a = r.nextDouble() * Math.PI * 2, d = 1.9 + r.nextDouble() * 5.6;
            double x = OWN_X + Math.cos(a) * d, z = OWN_Z + Math.sin(a) * d;
            if (allowed(k, x, z)) {
                return new double[] {x, r.chance(0.6) ? 64 : 64 + r.nextDouble() * 2.5, z};
            }
        }
        return null;
    }

    private static void gameMode(Case c, UUID uuid, int gm) {
        send(c, "player_info", net.minecraft.network.packet.s2c.play.PlayerListS2CPacket::new, b -> {
            b.writeVarInt(1); // UPDATE_GAME_MODE
            b.writeVarInt(1);
            b.writeUuid(uuid);
            b.writeVarInt(gm);
        });
    }

    private static void spawnPlayer(Case c) {
        Rng r = c.rng;
        int k = -1;
        for (int i = 0; i < ORB_PLAYERS; i++) {
            if (c.run.world.getEntityById(PLAYER_ID_BASE + i) == null) {
                k = i;
                break;
            }
        }
        if (k < 0) {
            return;
        }
        UUID uuid = orbPlayerUuid(k);
        String name = "orbplayer" + k;
        int gm = r.chance(0.2) ? 3 : r.pick(new Integer[] {0, 1, 2});
        if (Harness.net.getPlayerListEntry(uuid) == null || r.chance(0.3)) {
            send(c, "player_info", net.minecraft.network.packet.s2c.play.PlayerListS2CPacket::new, b -> {
                b.writeVarInt(0); // ADD_PLAYER
                b.writeVarInt(1);
                b.writeUuid(uuid);
                b.writeString(name);
                b.writeVarInt(0);
                b.writeVarInt(gm);
                b.writeVarInt(r.range(0, 300));
                b.writeBoolean(false);
            });
        }
        double[] at = place(r, k);
        if (at == null) {
            return;
        }
        int id = PLAYER_ID_BASE + k;
        byte yaw = (byte) r.nextInt(256);
        send(c, "named_entity_spawn", net.minecraft.network.packet.s2c.play.PlayerSpawnS2CPacket::new, b -> {
            b.writeVarInt(id);
            b.writeUuid(uuid);
            b.writeDouble(at[0]);
            b.writeDouble(at[1]);
            b.writeDouble(at[2]);
            b.writeByte(yaw);
            b.writeByte(0);
        });
    }

    private static void movePlayer(Case c, net.minecraft.entity.player.PlayerEntity p) {
        Rng r = c.rng;
        int id = p.getEntityId(), k = id - PLAYER_ID_BASE;
        Vec3d base = p.getTrackedPosition();
        if (r.chance(0.65)) {
            short dx = (short) r.range(-1500, 1500), dy = (short) (r.chance(0.7) ? 0 : r.range(-800, 800)),
                    dz = (short) r.range(-1500, 1500);
            double x = base.x + dx / 4096.0, y = base.y + dy / 4096.0, z = base.z + dz / 4096.0;
            if (!allowed(k, x, z) || y < 63.5 || y > 68) {
                return;
            }
            boolean ground = y == 64;
            byte yaw = (byte) r.nextInt(256), pitch = (byte) r.nextInt(256);
            if (r.chance(0.5)) {
                send(c, "rel_entity_move", EntityS2CPacket.MoveRelative::new, b -> {
                    b.writeVarInt(id);
                    b.writeShort(dx);
                    b.writeShort(dy);
                    b.writeShort(dz);
                    b.writeBoolean(ground);
                });
            } else {
                send(c, "entity_move_look", EntityS2CPacket.RotateAndMoveRelative::new, b -> {
                    b.writeVarInt(id);
                    b.writeShort(dx);
                    b.writeShort(dy);
                    b.writeShort(dz);
                    b.writeByte(yaw);
                    b.writeByte(pitch);
                    b.writeBoolean(ground);
                });
            }
            return;
        }
        double[] at = place(r, k);
        if (at == null) {
            return;
        }
        byte yaw = (byte) r.nextInt(256);
        boolean ground = at[1] == 64;
        send(c, "entity_teleport", EntityPositionS2CPacket::new, b -> {
            b.writeVarInt(id);
            b.writeDouble(at[0]);
            b.writeDouble(at[1]);
            b.writeDouble(at[2]);
            b.writeByte(yaw);
            b.writeByte(0);
            b.writeBoolean(ground);
        });
    }

    /** A stone floor at y 63 over the loaded area, with walls, a water pool and slippery / slow patches. */
    private static void world(Scenario sc, Rng r) {
        int stone = States.id("stone");
        // Harness.Run loads a square of 2 + ticks / 12 chunks around the spawn's chunk (0, 0).
        int k = 2 + sc.ticks.size() / 12;
        sc.fill(-16 * k, 63, -16 * k, 16 * k + 15, 63, 16 * k + 15, stone, 0);
        for (int i = r.range(0, 2); i > 0; i--) {
            int x = r.range(-10, 8), z = r.range(-10, 8);
            sc.fill(x, 60, z, x + 4, 60, z + 4, stone, 0);
            sc.fill(x, 61, z, x + 4, 63, z + 4, States.id("water"), 0);
        }
        String[] patches = {"ice", "packed_ice", "slime_block", "soul_sand", "honey_block", "blue_ice"};
        for (int i = r.range(1, 3); i > 0; i--) {
            int x = r.range(-14, 10), z = r.range(-14, 10);
            sc.fill(x, 63, z, x + r.range(2, 6), 63, z + r.range(2, 6), States.id(r.pick(patches)), 0);
        }
        String[] walls = {"stone", "glass", "oak_planks", "oak_fence", "smooth_stone_slab[type=bottom]", "cobweb"};
        for (int i = r.range(2, 5); i > 0; i--) {
            int x = r.range(-14, 14), z = r.range(-14, 14), h = r.range(1, 4), len = r.range(2, 10);
            int st = States.id(r.pick(walls));
            if (r.chance(0.5)) {
                sc.fill(x, 64, z, x + len, 63 + h, z, st, 0);
            } else {
                sc.fill(x, 64, z, x, 63 + h, z + len, st, 0);
            }
        }
    }

    // ---------------------------------------------------------------------------------------------
    // packets

    /** Writes a packet body, reads it into a fresh packet and lets the real handler apply it. */
    @SuppressWarnings("unchecked")
    static void send(Case c, String name, Supplier<Packet<?>> make, Consumer<PacketByteBuf> body) {
        PacketByteBuf b = Harness.buf();
        body.accept(b);
        byte[] bytes = new byte[b.readableBytes()];
        b.getBytes(b.readerIndex(), bytes);
        Packet<ClientPlayPacketListener> p = (Packet<ClientPlayPacketListener>) make.get();
        Harness.read(p, b);
        if (b.readableBytes() != 0) {
            throw new IllegalStateException("unread bytes in " + name);
        }
        if (NetworkState.PLAY.getPacketId(NetworkSide.CLIENTBOUND, p) == null) {
            throw new IllegalStateException("no id for " + name);
        }
        c.packets.add(new String[] {name, Combat.hex(bytes)});
        p.apply(Harness.net);
    }

    static List<Entity> entities(Case c) {
        List<Entity> out = new ArrayList<>();
        for (Entity e : c.run.world.getEntities()) {
            if (!(e instanceof net.minecraft.entity.player.PlayerEntity)) {
                out.add(e);
            }
        }
        out.sort((a, b) -> Integer.compare(a.getEntityId(), b.getEntityId()));
        return out;
    }

    static Entity anyEntity(Case c) {
        List<Entity> es = entities(c);
        return es.isEmpty() ? null : es.get(c.rng.nextInt(es.size()));
    }

    static String kind(Entity e) {
        return Registry.ENTITY_TYPE.getId(e.getType()).getPath();
    }

    private static void action(Case c) {
        Rng r = c.rng;
        int n = entities(c).size();
        double w = r.nextDouble() * 100;
        Entity e = anyEntity(c);
        if (e == null || (n < MAX_ENTITIES && w < (n < 4 ? 45 : 18))) {
            spawn(c);
        } else if (w < 46) {
            move(c, e);
        } else if (w < 58) {
            teleport(c, e);
        } else if (w < 74) {
            velocity(c, e, motion(r, kind(e)));
        } else if (w < 92) {
            data(c, e);
        } else {
            int id = e.getEntityId();
            send(c, "entity_destroy", EntitiesDestroyS2CPacket::new, b -> {
                b.writeVarInt(1);
                b.writeVarInt(id);
            });
        }
    }

    static double near(Rng r, double around, double spread) {
        return around + (r.nextDouble() * 2 - 1) * spread;
    }

    /** A motion a server could send for the kind (speeds of a throw, a shot, a drop). */
    private static Vec3d motion(Rng r, String kind) {
        double s = switch (kind) {
            case "item", "experience_orb" -> 0.2;
            case "tnt", "falling_block" -> 0.1;
            case "arrow", "spectral_arrow", "trident" -> 2.5;
            case "small_fireball", "fireball", "dragon_fireball", "wither_skull" -> 0.8;
            case "fishing_bobber" -> 0.6;
            default -> 1.4;
        };
        if (r.chance(0.15)) {
            return Vec3d.ZERO;
        }
        double up = kind.equals("tnt") ? 0.2 : kind.equals("falling_block") ? 0 : near(r, 0.1, s * 0.5);
        return new Vec3d(near(r, 0, s), up, near(r, 0, s));
    }

    /** The packet's motion unit: {@code (int) (clamp(v, -3.9, 3.9) * 8000)}. */
    private static int unit(double v) {
        return (int) (Math.max(-3.9, Math.min(3.9, v)) * 8000.0);
    }

    private static void spawn(Case c) {
        Rng r = c.rng;
        int id = ID_BASE + r.nextInt(ID_COUNT);
        String kind = r.pick(c.pool);
        if (kind.equals("fireball")) {
            for (Entity e : entities(c)) {
                if (kind(e).equals(kind)) {
                    kind = "item"; // one at a time: two could hit each other
                }
            }
        }
        EntityType<?> type = Registry.ENTITY_TYPE.get(new net.minecraft.util.Identifier(kind));
        UUID uuid = new UUID(r.nextLong(), r.nextLong());
        double x = near(r, 0.5, 11), y = 64 + r.nextDouble() * 7, z = near(r, 0.5, 11);
        Vec3d movement = motion(r, kind);
        byte pitch = (byte) r.nextInt(256), yaw = (byte) r.nextInt(256);
        if (kind.equals("experience_orb")) {
            int amount = r.range(1, 20);
            send(c, "spawn_entity_experience_orb", ExperienceOrbSpawnS2CPacket::new, b -> {
                b.writeVarInt(id);
                b.writeDouble(x);
                b.writeDouble(y);
                b.writeDouble(z);
                b.writeShort(amount);
            });
        } else {
            int data = switch (kind) {
                case "falling_block" -> Block.getRawIdFromState(r.pick(new Block[] {Blocks.SAND, Blocks.GRAVEL, Blocks.ANVIL})
                        .getDefaultState());
                case "fishing_bobber" -> Harness.PLAYER_ENTITY_ID;
                default -> 0;
            };
            send(c, "spawn_entity", EntitySpawnS2CPacket::new, b -> {
                b.writeVarInt(id);
                b.writeUuid(uuid);
                b.writeVarInt(Registry.ENTITY_TYPE.getRawId(type));
                b.writeDouble(x);
                b.writeDouble(y);
                b.writeDouble(z);
                b.writeByte(pitch);
                b.writeByte(yaw);
                b.writeInt(data);
                b.writeShort(unit(movement.x));
                b.writeShort(unit(movement.y));
                b.writeShort(unit(movement.z));
            });
        }
        Entity e = c.run.world.getEntityById(id);
        if (e == null) {
            return;
        }
        // A client entity's random is unseeded: the dump seeds it with the entity id, as the Rust client does.
        Reflect.set(Entity.class, e, "random", new Random(id));
        // EntityTrackerEntry.sendPackets: the entity data, then the motion.
        List<DataTracker.Entry<?>> meta = new ArrayList<>();
        if (e instanceof ItemEntity) {
            meta.add(new DataTracker.Entry<>(ITEM_STACK, new ItemStack(r.pick(new net.minecraft.item.Item[] {
                    Items.STONE, Items.WHEAT, Items.NETHERITE_INGOT}), r.range(1, 64))));
        } else if (e instanceof TntEntity && r.chance(0.7)) {
            meta.add(new DataTracker.Entry<>(TNT_FUSE, r.range(5, 80)));
        } else if (e instanceof ArrowEntity && r.chance(0.4)) {
            meta.add(new DataTracker.Entry<>(ARROW_COLOR, r.nextInt(0x1000000)));
        }
        if (!meta.isEmpty()) {
            metadata(c, id, meta);
        }
        // Items, orbs and TNT start with a random motion of the client's own: the server's motion follows.
        boolean always = e instanceof ItemEntity || e instanceof TntEntity || kind.equals("experience_orb");
        if (always || r.chance(0.7)) {
            velocity(c, e, movement);
        }
    }

    static void metadata(Case c, int id, List<DataTracker.Entry<?>> entries) {
        send(c, "entity_metadata", EntityTrackerUpdateS2CPacket::new, b -> {
            b.writeVarInt(id);
            try {
                DataTracker.entriesToPacket(entries, b);
            } catch (IOException ex) {
                throw new IllegalStateException(ex);
            }
        });
    }

    static void velocity(Case c, Entity e, Vec3d v) {
        int id = e.getEntityId();
        send(c, "entity_velocity", EntityVelocityUpdateS2CPacket::new, b -> {
            b.writeVarInt(id);
            b.writeShort(unit(v.x));
            b.writeShort(unit(v.y));
            b.writeShort(unit(v.z));
        });
    }

    private static short delta(Rng r) {
        return switch (r.nextInt(5)) {
            case 0 -> 0;
            default -> (short) r.range(-2500, 2500);
        };
    }

    static void move(Case c, Entity e) {
        Rng r = c.rng;
        int id = e.getEntityId();
        boolean ground = r.chance(0.3);
        byte yaw = (byte) r.nextInt(256), pitch = (byte) r.nextInt(256);
        short dx = delta(r), dy = delta(r), dz = delta(r);
        switch (r.nextInt(9)) {
            case 0, 1 -> send(c, "rel_entity_move", EntityS2CPacket.MoveRelative::new, b -> {
                b.writeVarInt(id);
                b.writeShort(dx);
                b.writeShort(dy);
                b.writeShort(dz);
                b.writeBoolean(ground);
            });
            case 2, 3 -> send(c, "entity_look", EntityS2CPacket.Rotate::new, b -> {
                b.writeVarInt(id);
                b.writeByte(yaw);
                b.writeByte(pitch);
                b.writeBoolean(ground);
            });
            case 4 -> send(c, "entity", EntityS2CPacket::new, b -> b.writeVarInt(id));
            default -> send(c, "entity_move_look", EntityS2CPacket.RotateAndMoveRelative::new, b -> {
                b.writeVarInt(id);
                b.writeShort(dx);
                b.writeShort(dy);
                b.writeShort(dz);
                b.writeByte(yaw);
                b.writeByte(pitch);
                b.writeBoolean(ground);
            });
        }
    }

    static void teleport(Case c, Entity e) {
        Rng r = c.rng;
        int id = e.getEntityId();
        Vec3d at = e.getTrackedPosition();
        double s = r.chance(0.8) ? 0.4 : 3;
        double x = near(r, at.x, s), y = near(r, at.y, s), z = near(r, at.z, s);
        byte yaw = (byte) r.nextInt(256), pitch = (byte) r.nextInt(256);
        boolean ground = r.chance(0.3);
        send(c, "entity_teleport", EntityPositionS2CPacket::new, b -> {
            b.writeVarInt(id);
            b.writeDouble(x);
            b.writeDouble(y);
            b.writeDouble(z);
            b.writeByte(yaw);
            b.writeByte(pitch);
            b.writeBoolean(ground);
        });
    }

    private static void data(Case c, Entity e) {
        Rng r = c.rng;
        List<DataTracker.Entry<?>> v = new ArrayList<>();
        if (r.chance(0.25)) {
            v.add(new DataTracker.Entry<>(NO_GRAVITY, r.chance(0.5)));
        } else if (e instanceof TntEntity) {
            v.add(new DataTracker.Entry<>(TNT_FUSE, r.range(1, 40)));
        } else if (e instanceof WitherSkullEntity) {
            v.add(new DataTracker.Entry<>(SKULL_DANGEROUS, r.chance(0.5)));
        } else if (e instanceof ArrowEntity) {
            v.add(new DataTracker.Entry<>(ARROW_COLOR, r.chance(0.5) ? -1 : r.nextInt(0x1000000)));
        } else if (e instanceof ItemEntity) {
            v.add(new DataTracker.Entry<>(ITEM_STACK, new ItemStack(r.chance(0.5) ? Items.NETHERITE_SCRAP : Items.STONE)));
        } else {
            return;
        }
        metadata(c, e.getEntityId(), v);
    }

    // ---------------------------------------------------------------------------------------------
    // record

    static String hex64(double d) {
        return String.format("%016x", Double.doubleToRawLongBits(d));
    }

    static String hex32(float f) {
        return String.format("%08x", Float.floatToRawIntBits(f));
    }

    private static String record(Case c, int tick) {
        Json j = new Json().beginObject().field("type", "tick").field("tick", tick);
        j.key("packets").beginArray();
        for (String[] p : c.packets) {
            j.beginArray().value(p[0]).value(p[1]).endArray();
        }
        j.endArray();
        j.key("entities").beginArray();
        for (Entity e : entities(c)) {
            j.beginObject().field("id", e.getEntityId()).field("type", kind(e));
            j.key("pos").beginArray().value(hex64(e.getX())).value(hex64(e.getY())).value(hex64(e.getZ())).endArray();
            Vec3d v = e.getVelocity();
            j.key("vel").beginArray().value(hex64(v.x)).value(hex64(v.y)).value(hex64(v.z)).endArray();
            j.key("rot").beginArray().value(hex32(e.yaw)).value(hex32(e.pitch)).endArray();
            j.field("ground", e.isOnGround());
            if (c.pickup && e instanceof ItemEntity) {
                j.field("count", ((ItemEntity) e).getStack().getCount());
            }
            j.endObject();
        }
        j.endArray();
        if (!c.cells.isEmpty()) {
            j.key("cells").beginArray();
            for (net.minecraft.util.math.BlockPos p : c.cells) {
                j.value(Block.getRawIdFromState(c.run.world.getBlockState(p)));
            }
            j.endArray();
        }
        if (c.orbs) {
            // Our player (it must stay where it stands: nothing pushes it).
            Entity own = c.run.player;
            j.key("own").beginArray().value(hex64(own.getX())).value(hex64(own.getY())).value(hex64(own.getZ())).endArray();
            // The other players as the orbs read them before this tick (position, eye height).
            j.key("players").beginArray();
            for (net.minecraft.entity.player.PlayerEntity p : remotes(c)) {
                j.beginObject().field("id", p.getEntityId());
                j.key("pos").beginArray().value(hex64(p.getX())).value(hex64(p.getY())).value(hex64(p.getZ())).endArray();
                j.field("eye", hex32(p.getStandingEyeHeight())).field("spectator", p.isSpectator());
                j.endObject();
            }
            j.endArray();
        }
        return j.endObject().toString();
    }
}
