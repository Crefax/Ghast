package ghast.oracle.modern;

import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import io.netty.buffer.ByteBufUtil;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.RegistryFriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.Packet;
import net.minecraft.network.protocol.game.ClientGamePacketListener;
import net.minecraft.network.protocol.game.ClientboundAddEntityPacket;
import net.minecraft.network.protocol.game.ClientboundEntityPositionSyncPacket;
import net.minecraft.network.protocol.game.ClientboundMoveEntityPacket;
import net.minecraft.network.protocol.game.ClientboundPlayerInfoUpdatePacket;
import net.minecraft.network.protocol.game.ClientboundProjectilePowerPacket;
import net.minecraft.network.protocol.game.ClientboundRemoveEntitiesPacket;
import net.minecraft.network.protocol.game.ClientboundSetEntityDataPacket;
import net.minecraft.network.protocol.game.ClientboundSetEntityMotionPacket;
import net.minecraft.network.protocol.game.ClientboundTakeItemEntityPacket;
import net.minecraft.network.protocol.game.ClientboundTeleportEntityPacket;
import net.minecraft.network.syncher.EntityDataAccessor;
import net.minecraft.network.syncher.SynchedEntityData;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.EntityType;
import net.minecraft.world.entity.PositionMoveRotation;
import net.minecraft.world.entity.Relative;
import net.minecraft.world.entity.item.ItemEntity;
import net.minecraft.world.entity.item.PrimedTnt;
import net.minecraft.world.entity.player.Player;
import net.minecraft.world.entity.projectile.arrow.AbstractArrow;
import net.minecraft.world.entity.projectile.hurtingprojectile.AbstractHurtingProjectile;
import net.minecraft.world.entity.projectile.hurtingprojectile.WitherSkull;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.phys.Vec3;

import java.util.ArrayList;
import java.util.EnumSet;
import java.util.List;
import java.util.Set;
import java.util.UUID;
import java.util.function.Consumer;

/**
 * The client-side physics of non-living entities through the real client: projectiles, item entities,
 * experience orbs, primed TNT and falling blocks are spawned with {@code add_entity} and then moved,
 * synced, teleported, given motion, entity data ({@code IN_GROUND}, fuses, dangerous skulls) and
 * projectile power by random packets, all handled by the real {@code ClientPacketListener}; between
 * batches the client level ticks them ({@code ClientLevel.tickEntities}: each entity's interpolation
 * step and its own client tick) over a stone floor with walls, a water pool and slippery or slow
 * patches. Each tick line lists the packets (name + body hex) and every entity as the client holds it
 * after the packets, before the tick: position, motion, rotation, ground flag (doubles and floats as
 * raw hex bits). The player is a spectator high above (no orb follows it, nothing hits it). After those
 * cases come a third as many orb cases ({@code nonliving_orbs_<k>}): our player stands on the floor in
 * survival and up to three other players come and go around it, so the orbs follow players; their lines
 * also hold our player's position and the other players (see orbCase). Schema: oracle/README.md,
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
     * Entity hits are not part of this dump (a projectile hits pickable entities: primed TNT, falling blocks,
     * fireballs and wind charges), so a case holds either projectiles that nothing can hit, or the pickable
     * kinds without projectiles, or one fireball / wind charge at a time among items and orbs.
     */
    private static final String[] PROJECTILES = {
        "item", "experience_orb", "arrow", "spectral_arrow", "trident", "snowball", "egg", "ender_pearl", "splash_potion",
        "experience_bottle", "small_fireball", "dragon_fireball", "wither_skull", "fishing_bobber",
    };
    private static final String[] DROPS = {"item", "item", "experience_orb", "tnt", "falling_block"};
    private static final String[] FIREBALL = {"item", "experience_orb", "fireball"};
    private static final String[] WIND = {"item", "experience_orb", "wind_charge"};

    private static String[] pool(int index) {
        return switch (index % 6) {
            case 0, 1, 3 -> PROJECTILES;
            case 2, 4 -> DROPS;
            default -> index % 12 == 5 ? FIREBALL : WIND;
        };
    }

    private static EntityDataAccessor<ItemStack> ITEM_STACK;
    private static EntityDataAccessor<Boolean> ARROW_IN_GROUND;
    private static EntityDataAccessor<Integer> TNT_FUSE;
    private static EntityDataAccessor<Boolean> SKULL_DANGEROUS;

    @SuppressWarnings("unchecked")
    private static void init() {
        Harness.init();
        if (ITEM_STACK != null) {
            return;
        }
        ITEM_STACK = (EntityDataAccessor<ItemStack>) Reflect.get(ItemEntity.class, null, "DATA_ITEM");
        ARROW_IN_GROUND = (EntityDataAccessor<Boolean>) Reflect.get(AbstractArrow.class, null, "IN_GROUND");
        TNT_FUSE = (EntityDataAccessor<Integer>) Reflect.get(PrimedTnt.class, null, "DATA_FUSE_ID");
        SKULL_DANGEROUS = (EntityDataAccessor<Boolean>) Reflect.get(WitherSkull.class, null, "DATA_DANGEROUS");
    }

    static void lines(long seed, int cases, int ticks, Consumer<String> sink) {
        init();
        for (int c = 0; c < cases; c++) {
            one(seed, c, ticks, sink);
        }
        // Then a third as many cases of orbs around players (OrbCases).
        for (int k = 0; k < (cases + 2) / 3; k++) {
            orbCase(seed, k, ticks, sink);
        }
        // Then a third as many pickup cases (pickupCase).
        for (int k = 0; k < (cases + 2) / 3; k++) {
            pickupCase(seed, k, ticks, sink);
        }
    }

    private static final class Case {
        final Rng rng;
        final Harness.Run run;
        final List<String[]> packets = new ArrayList<>();
        final String[] pool;
        /** An orb case: other players come and go, our player stands on the floor. */
        boolean orbs;
        /** A pickup case: take_item_entity packets, item counts in the lines. */
        boolean pickup;
        /** Removals the server sends on the next tick (a pickup's discard seen a tick later). */
        final List<Integer> later = new ArrayList<>();

        Case(Rng rng, Harness.Run run, String[] pool) {
            this.rng = rng;
            this.run = run;
            this.pool = pool;
        }
    }

    // ---------------------------------------------------------------------------------------------
    // orbs around players

    /*
     * Orbs (and some items) spawn around our player, who stands still on the floor in survival, and
     * around up to three other players. Those spawn, move (relative moves, syncs, teleports: the client
     * interpolates them over three ticks), crouch, glide or swim (shared flags with the matching pose, as a
     * server sends them), turn spectator and back, die and revive (health), and leave. Each orb follows the
     * nearest non-spectator within 8 blocks (ClientLevel.players(), the client's own tick of the orb). The
     * other players stay out of our player's box (no pushes).
     */
    private static final String[] ORB_POOL = {"experience_orb", "experience_orb", "experience_orb", "item"};
    private static final int ORB_PLAYERS = 3;
    private static final int PLAYER_ID_BASE = 200;
    private static final double OWN_X = 0.5, OWN_Y = 64, OWN_Z = 0.5;

    private static EntityDataAccessor<Byte> SHARED_FLAGS;
    private static EntityDataAccessor<net.minecraft.world.entity.Pose> POSE;
    private static EntityDataAccessor<Float> HEALTH;

    @SuppressWarnings("unchecked")
    private static void initPlayers() {
        if (SHARED_FLAGS == null) {
            SHARED_FLAGS = (EntityDataAccessor<Byte>) Reflect.get(Entity.class, null, "DATA_SHARED_FLAGS_ID");
            POSE = (EntityDataAccessor<net.minecraft.world.entity.Pose>) Reflect.get(Entity.class, null, "DATA_POSE");
            HEALTH = (EntityDataAccessor<Float>) Reflect.get(net.minecraft.world.entity.LivingEntity.class, null, "DATA_HEALTH_ID");
        }
    }

    private static UUID orbPlayerUuid(int k) {
        return new UUID(0x6f72_6270_6c61_7900L, k);
    }

    private static void orbCase(long seed, int index, int ticks, Consumer<String> sink) {
        initPlayers();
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

    private static List<Player> remotes(Case c) {
        List<Player> out = new ArrayList<>();
        for (Entity e : c.run.level.entitiesForRendering()) {
            if (e instanceof Player p && e.getId() != Harness.PLAYER_ENTITY_ID) {
                out.add(p);
            }
        }
        out.sort((a, b) -> Integer.compare(a.getId(), b.getId()));
        return out;
    }

    private static void orbAction(Case c) {
        Rng r = c.rng;
        List<Player> ps = remotes(c);
        double w = r.nextDouble() * 100;
        if (w < 34) {
            Entity e = anyEntity(c);
            if (e == null || entities(c).size() < MAX_ENTITIES && r.chance(0.6)) {
                orbSpawn(c);
            } else if (r.chance(0.12)) {
                int id = e.getId();
                send(c, "remove_entities", ClientboundRemoveEntitiesPacket.STREAM_CODEC, b -> {
                    b.writeVarInt(1);
                    b.writeVarInt(id);
                });
            } else if (r.chance(0.5)) {
                velocity(c, e);
            } else if (r.chance(0.6)) {
                move(c, e);
            } else {
                sync(c, e);
            }
        } else if (ps.isEmpty() || (ps.size() < ORB_PLAYERS && w < 44)) {
            spawnPlayer(c);
        } else {
            Player p = ps.get(r.nextInt(ps.size()));
            if (w < 70) {
                movePlayer(c, p);
            } else if (w < 82) {
                playerData(c, p);
            } else if (w < 90) {
                gameMode(c, p);
            } else if (w < 96) {
                health(c, p);
            } else {
                int id = p.getId();
                send(c, "remove_entities", ClientboundRemoveEntitiesPacket.STREAM_CODEC, b -> {
                    b.writeVarInt(1);
                    b.writeVarInt(id);
                });
            }
        }
    }

    /** An orb or item near one of the players (ours or another). */
    private static void orbSpawn(Case c) {
        Rng r = c.rng;
        int id = ID_BASE + r.nextInt(ID_COUNT);
        String kind = r.pick(c.pool);
        List<Player> ps = remotes(c);
        Vec3 at = ps.isEmpty() || r.chance(0.4) ? new Vec3(OWN_X, OWN_Y, OWN_Z) : ps.get(r.nextInt(ps.size())).position();
        double x = near(r, at.x, 8), y = 64 + r.nextDouble() * 4, z = near(r, at.z, 8);
        Vec3 movement = motion(r, kind);
        byte xRot = (byte) r.nextInt(256), yRot = (byte) r.nextInt(256);
        EntityType<?> type = Reg.entity(kind);
        UUID uuid = new UUID(r.nextLong(), r.nextLong());
        send(c, "add_entity", ClientboundAddEntityPacket.STREAM_CODEC, b -> {
            b.writeVarInt(id);
            b.writeUUID(uuid);
            b.writeVarInt(BuiltInRegistries.ENTITY_TYPE.getId(type));
            b.writeDouble(x);
            b.writeDouble(y);
            b.writeDouble(z);
            Vec3.LP_STREAM_CODEC.encode(b, movement);
            b.writeByte(xRot);
            b.writeByte(yRot);
            b.writeByte(yRot);
            b.writeVarInt(0);
        });
        Entity e = c.run.level.getEntity(id);
        if (e != null) {
            Reflect.set(Entity.class, e, "random", net.minecraft.util.RandomSource.create(id));
        }
        if (e instanceof ItemEntity item) {
            ItemStack s = new ItemStack(net.minecraft.world.item.Items.WHEAT, r.range(1, 64));
            sendPacket(c, "set_entity_data", ClientboundSetEntityDataPacket.STREAM_CODEC,
                    new ClientboundSetEntityDataPacket(item.getId(), List.of(SynchedEntityData.DataValue.create(ITEM_STACK, s))));
        }
    }

    /**
     * Each other player keeps to its own half-plane away from our player's box, so that no position
     * and no interpolation step between two of them comes near enough to push ours.
     */
    private static boolean allowed(int k, double x, double z) {
        return switch (k % 3) {
            case 0 -> x <= OWN_X - 1.3;
            case 1 -> x >= OWN_X + 1.3;
            default -> z >= OWN_Z + 1.3;
        };
    }

    /** A random place in player {@code k}'s half-plane within about 7.5 blocks (null: none found). */
    private static Vec3 place(Rng r, int k) {
        for (int i = 0; i < 12; i++) {
            double a = r.nextDouble() * Math.PI * 2, d = 1.9 + r.nextDouble() * 5.6;
            double x = OWN_X + Math.cos(a) * d, z = OWN_Z + Math.sin(a) * d;
            if (allowed(k, x, z)) {
                return new Vec3(x, r.chance(0.6) ? 64 : 64 + r.nextDouble() * 2.5, z);
            }
        }
        return null;
    }

    private static void spawnPlayer(Case c) {
        Rng r = c.rng;
        int k = -1;
        for (int i = 0; i < ORB_PLAYERS; i++) {
            if (c.run.level.getEntity(PLAYER_ID_BASE + i) == null) {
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
        if (Harness.listener.getPlayerInfo(uuid) == null || r.chance(0.3)) {
            EnumSet<ClientboundPlayerInfoUpdatePacket.Action> actions = EnumSet.of(ClientboundPlayerInfoUpdatePacket.Action.ADD_PLAYER,
                    ClientboundPlayerInfoUpdatePacket.Action.UPDATE_GAME_MODE, ClientboundPlayerInfoUpdatePacket.Action.UPDATE_LISTED);
            send(c, "player_info_update", ClientboundPlayerInfoUpdatePacket.STREAM_CODEC, b -> {
                b.writeEnumSet(actions, ClientboundPlayerInfoUpdatePacket.Action.class);
                b.writeVarInt(1);
                b.writeUUID(uuid);
                b.writeUtf(name, 16);
                b.writeVarInt(0);
                b.writeVarInt(gm);
                b.writeBoolean(true);
            });
        }
        Vec3 at = place(r, k);
        if (at == null) {
            return;
        }
        double x = at.x, y = at.y, z = at.z;
        byte yRot = (byte) r.nextInt(256);
        int id = PLAYER_ID_BASE + k;
        send(c, "add_entity", ClientboundAddEntityPacket.STREAM_CODEC, b -> {
            b.writeVarInt(id);
            b.writeUUID(uuid);
            b.writeVarInt(BuiltInRegistries.ENTITY_TYPE.getId(Reg.entity("player")));
            b.writeDouble(x);
            b.writeDouble(y);
            b.writeDouble(z);
            Vec3.LP_STREAM_CODEC.encode(b, Vec3.ZERO);
            b.writeByte(0);
            b.writeByte(yRot);
            b.writeByte(yRot);
            b.writeVarInt(0);
        });
    }

    private static void movePlayer(Case c, Player p) {
        Rng r = c.rng;
        int id = p.getId();
        Vec3 at = p.getPositionCodec().getBase();
        if (r.chance(0.65)) {
            short xa = (short) r.range(-1500, 1500), ya = (short) (r.chance(0.7) ? 0 : r.range(-800, 800)), za = (short) r.range(-1500, 1500);
            double x = at.x + xa / 4096.0, y = at.y + ya / 4096.0, z = at.z + za / 4096.0;
            if (!allowed(id - PLAYER_ID_BASE, x, z) || y < 63.5 || y > 68) {
                return;
            }
            byte yRot = (byte) r.nextInt(256), xRot = (byte) r.nextInt(256);
            boolean ground = Math.abs(y - 64) < 1e-9;
            if (r.chance(0.5)) {
                send(c, "move_entity_pos", ClientboundMoveEntityPacket.Pos.STREAM_CODEC,
                        b -> Compat.writeMoveEntity(b, id, true, xa, ya, za, false, yRot, xRot, ground));
            } else {
                send(c, "move_entity_pos_rot", ClientboundMoveEntityPacket.PosRot.STREAM_CODEC,
                        b -> Compat.writeMoveEntity(b, id, true, xa, ya, za, true, yRot, xRot, ground));
            }
            return;
        }
        Vec3 to = place(r, id - PLAYER_ID_BASE);
        if (to == null) {
            return;
        }
        if (r.chance(0.5)) {
            sendPacket(c, "entity_position_sync", ClientboundEntityPositionSyncPacket.STREAM_CODEC,
                    Compat.positionSyncPacket(id, to, Vec3.ZERO, angle(r), 0, 0, to.y == 64));
        } else {
            PositionMoveRotation v = new PositionMoveRotation(to, Vec3.ZERO, angle(r), 0);
            sendPacket(c, "teleport_entity", ClientboundTeleportEntityPacket.STREAM_CODEC,
                    new ClientboundTeleportEntityPacket(id, v, Set.of(), to.y == 64));
        }
    }

    /** Crouching, gliding or swimming: the shared flags and the pose a server sends together. */
    private static void playerData(Case c, Player p) {
        Rng r = c.rng;
        int w = r.nextInt(10);
        byte flags;
        net.minecraft.world.entity.Pose pose;
        if (w < 5) {
            flags = 0x02;
            pose = net.minecraft.world.entity.Pose.CROUCHING;
        } else if (w < 6) {
            flags = (byte) 0x80;
            pose = net.minecraft.world.entity.Pose.FALL_FLYING;
        } else if (w < 7) {
            flags = 0x10;
            pose = net.minecraft.world.entity.Pose.SWIMMING;
        } else {
            flags = 0;
            pose = net.minecraft.world.entity.Pose.STANDING;
        }
        sendPacket(c, "set_entity_data", ClientboundSetEntityDataPacket.STREAM_CODEC,
                new ClientboundSetEntityDataPacket(p.getId(), List.of(SynchedEntityData.DataValue.create(SHARED_FLAGS, flags),
                        SynchedEntityData.DataValue.create(POSE, pose))));
    }

    private static void gameMode(Case c, Player p) {
        UUID uuid = p.getUUID();
        int gm = p.isSpectator() ? c.rng.pick(new Integer[] {0, 1}) : 3;
        EnumSet<ClientboundPlayerInfoUpdatePacket.Action> actions = EnumSet.of(ClientboundPlayerInfoUpdatePacket.Action.UPDATE_GAME_MODE);
        send(c, "player_info_update", ClientboundPlayerInfoUpdatePacket.STREAM_CODEC, b -> {
            b.writeEnumSet(actions, ClientboundPlayerInfoUpdatePacket.Action.class);
            b.writeVarInt(1);
            b.writeUUID(uuid);
            b.writeVarInt(gm);
        });
    }

    private static void health(Case c, Player p) {
        float h = p.getHealth() > 0 ? 0 : 20;
        sendPacket(c, "set_entity_data", ClientboundSetEntityDataPacket.STREAM_CODEC,
                new ClientboundSetEntityDataPacket(p.getId(), List.of(SynchedEntityData.DataValue.create(HEALTH, h))));
    }

    // ---------------------------------------------------------------------------------------------
    // pickups

    /*
     * The plain setup (our player a spectator high above, a floor with walls, water and patches) with item
     * entities, orbs, arrows, tridents and a snowball, and take_item_entity packets among the others:
     * handleTakeItemEntity shrinks an item's stack by the amount (removed once empty), never removes an orb and
     * removes anything else. The collector is our player, another player (it stands far above, out of every
     * orb's reach) or an id the client does not know (the client falls back to its own player). The server's
     * follow-up comes in vanilla order: a full pickup or an arrow's discard is a remove_entities right after
     * the take (or on the next tick), an orb may be removed once its count ran out, a partial pickup may be
     * followed by the stack's new entity data (a merge). Tick lines add "count" (the stack size) to items.
     */
    private static final String[] PICKUP_POOL = {
        "item", "item", "item", "experience_orb", "experience_orb", "arrow", "trident", "snowball",
    };
    private static final int COLLECTOR_ID = 230;
    private static final int UNKNOWN_COLLECTOR_ID = 999;

    private static void pickupCase(long seed, int index, int ticks, Consumer<String> sink) {
        Reflect.set(net.minecraft.client.Minecraft.class, Harness.client, "entityRenderDispatcher", Stubs.NoEntityRenderers.create());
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
                    removeOne(c, id);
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
        EnumSet<ClientboundPlayerInfoUpdatePacket.Action> actions = EnumSet.of(ClientboundPlayerInfoUpdatePacket.Action.ADD_PLAYER,
                ClientboundPlayerInfoUpdatePacket.Action.UPDATE_GAME_MODE, ClientboundPlayerInfoUpdatePacket.Action.UPDATE_LISTED);
        send(c, "player_info_update", ClientboundPlayerInfoUpdatePacket.STREAM_CODEC, b -> {
            b.writeEnumSet(actions, ClientboundPlayerInfoUpdatePacket.Action.class);
            b.writeVarInt(1);
            b.writeUUID(uuid);
            b.writeUtf("collector", 16);
            b.writeVarInt(0);
            b.writeVarInt(0);
            b.writeBoolean(true);
        });
        send(c, "add_entity", ClientboundAddEntityPacket.STREAM_CODEC, b -> {
            b.writeVarInt(COLLECTOR_ID);
            b.writeUUID(uuid);
            b.writeVarInt(BuiltInRegistries.ENTITY_TYPE.getId(Reg.entity("player")));
            b.writeDouble(0.5);
            b.writeDouble(250);
            b.writeDouble(0.5);
            Vec3.LP_STREAM_CODEC.encode(b, Vec3.ZERO);
            b.writeByte(0);
            b.writeByte(0);
            b.writeByte(0);
            b.writeVarInt(0);
        });
    }

    private static void removeOne(Case c, int id) {
        send(c, "remove_entities", ClientboundRemoveEntitiesPacket.STREAM_CODEC, b -> {
            b.writeVarInt(1);
            b.writeVarInt(id);
        });
    }

    private static void pickup(Case c, Entity e) {
        Rng r = c.rng;
        int id = r.chance(0.08) ? ID_BASE + r.nextInt(ID_COUNT) : e.getId();
        int w = r.nextInt(10);
        int collector = w < 4 ? Harness.PLAYER_ENTITY_ID : w < 8 ? COLLECTOR_ID : UNKNOWN_COLLECTOR_ID;
        Entity target = c.run.level.getEntity(id);
        int amount;
        int held = target instanceof ItemEntity item ? item.getItem().getCount() : 0;
        if (target instanceof ItemEntity) {
            // The server sends the count it held: the client's, or a smaller or larger one when its view was stale.
            int k = r.nextInt(10);
            amount = k < 5 ? held : k < 8 ? r.range(1, Math.max(1, held - 1)) : k < 9 ? held + r.range(1, 5) : 0;
        } else {
            amount = r.chance(0.9) ? 1 : r.range(0, 3);
        }
        sendPacket(c, "take_item_entity", ClientboundTakeItemEntityPacket.STREAM_CODEC,
                new ClientboundTakeItemEntityPacket(id, collector, amount));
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
                    ItemStack s = new ItemStack(net.minecraft.world.item.Items.WHEAT, left);
                    sendPacket(c, "set_entity_data", ClientboundSetEntityDataPacket.STREAM_CODEC,
                            new ClientboundSetEntityDataPacket(id, List.of(SynchedEntityData.DataValue.create(ITEM_STACK, s))));
                }
            }
        } else if (target instanceof net.minecraft.world.entity.ExperienceOrb) {
            discard = r.chance(0.5);
        } else {
            discard = r.chance(0.9);
        }
        if (discard) {
            if (r.chance(0.7)) {
                removeOne(c, id);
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

    private static <P extends Packet<? super ClientGamePacketListener>> void send(Case c, String name,
            StreamCodec<? super RegistryFriendlyByteBuf, P> codec, Consumer<RegistryFriendlyByteBuf> body) {
        RegistryFriendlyByteBuf b = Harness.buf();
        body.accept(b);
        byte[] bytes = new byte[b.readableBytes()];
        b.getBytes(b.readerIndex(), bytes);
        P p = codec.decode(b);
        if (b.readableBytes() != 0) {
            throw new IllegalStateException("unread bytes in " + name);
        }
        c.packets.add(new String[] {name, ByteBufUtil.hexDump(bytes)});
        p.handle(Harness.listener);
    }

    private static <P extends Packet<? super ClientGamePacketListener>> void sendPacket(Case c, String name,
            StreamCodec<? super RegistryFriendlyByteBuf, P> codec, P packet) {
        send(c, name, codec, b -> codec.encode(b, packet));
    }

    private static List<Entity> entities(Case c) {
        List<Entity> out = new ArrayList<>();
        for (Entity e : c.run.level.entitiesForRendering()) {
            if (!(e instanceof Player)) {
                out.add(e);
            }
        }
        out.sort((a, b) -> Integer.compare(a.getId(), b.getId()));
        return out;
    }

    private static Entity anyEntity(Case c) {
        List<Entity> es = entities(c);
        return es.isEmpty() ? null : es.get(c.rng.nextInt(es.size()));
    }

    private static void action(Case c) {
        Rng r = c.rng;
        int n = entities(c).size();
        double w = r.nextDouble() * 100;
        Entity e = anyEntity(c);
        if (e == null || (n < MAX_ENTITIES && w < (n < 4 ? 45 : 18))) {
            spawn(c);
        } else if (w < 40) {
            move(c, e);
        } else if (w < 52) {
            sync(c, e);
        } else if (w < 60) {
            teleport(c, e);
        } else if (w < 74) {
            velocity(c, e);
        } else if (w < 86) {
            data(c, e);
        } else if (w < 92) {
            power(c, e);
        } else {
            int id = e.getId();
            send(c, "remove_entities", ClientboundRemoveEntitiesPacket.STREAM_CODEC, b -> {
                b.writeVarInt(1);
                b.writeVarInt(id);
            });
        }
    }

    private static double near(Rng r, double around, double spread) {
        return around + (r.nextDouble() * 2 - 1) * spread;
    }

    /** A motion a server could send for the kind (speeds of a throw, a shot, a drop). */
    private static Vec3 motion(Rng r, String kind) {
        double s = switch (kind) {
            case "item", "experience_orb" -> 0.2;
            case "tnt", "falling_block" -> 0.1;
            case "arrow", "spectral_arrow", "trident" -> 2.5;
            case "small_fireball", "fireball", "dragon_fireball", "wither_skull", "wind_charge" -> 0.8;
            case "fishing_bobber" -> 0.6;
            default -> 1.4;
        };
        if (r.chance(0.15)) {
            return Vec3.ZERO;
        }
        double up = kind.equals("tnt") ? 0.2 : kind.equals("falling_block") ? 0 : near(r, 0.1, s * 0.5);
        return new Vec3(near(r, 0, s), up, near(r, 0, s));
    }

    private static void spawn(Case c) {
        Rng r = c.rng;
        int id = ID_BASE + r.nextInt(ID_COUNT);
        String kind = r.pick(c.pool);
        if (kind.equals("fireball") || kind.equals("wind_charge")) {
            for (Entity e : entities(c)) {
                if (BuiltInRegistries.ENTITY_TYPE.getKey(e.getType()).getPath().equals(kind)) {
                    kind = "item"; // one at a time: two could hit each other
                }
            }
        }
        EntityType<?> type = Reg.entity(kind);
        UUID uuid = new UUID(r.nextLong(), r.nextLong());
        double x = near(r, 0.5, 11), y = 64 + r.nextDouble() * 7, z = near(r, 0.5, 11);
        Vec3 movement = motion(r, kind);
        byte xRot = (byte) r.nextInt(256), yRot = (byte) r.nextInt(256);
        int data = switch (kind) {
            case "falling_block" -> Block.getId(r.pick(new net.minecraft.world.level.block.Block[] {
                    net.minecraft.world.level.block.Blocks.SAND, net.minecraft.world.level.block.Blocks.GRAVEL,
                    net.minecraft.world.level.block.Blocks.ANVIL}).defaultBlockState());
            case "fishing_bobber" -> Harness.PLAYER_ENTITY_ID;
            default -> 0;
        };
        send(c, "add_entity", ClientboundAddEntityPacket.STREAM_CODEC, b -> {
            b.writeVarInt(id);
            b.writeUUID(uuid);
            b.writeVarInt(BuiltInRegistries.ENTITY_TYPE.getId(type));
            b.writeDouble(x);
            b.writeDouble(y);
            b.writeDouble(z);
            Vec3.LP_STREAM_CODEC.encode(b, movement);
            b.writeByte(xRot);
            b.writeByte(yRot);
            b.writeByte(yRot);
            b.writeVarInt(data);
        });
        Entity e = c.run.level.getEntity(id);
        if (e != null) {
            // A client entity's random is unseeded (a bobber's bobbing differs between two clients): the dump
            // seeds it with the entity id, as the Rust client does.
            Reflect.set(Entity.class, e, "random", net.minecraft.util.RandomSource.create(id));
        }
        if (e instanceof ItemEntity item) {
            ItemStack s = new ItemStack(r.pick(new net.minecraft.world.item.Item[] {
                    net.minecraft.world.item.Items.STONE, net.minecraft.world.item.Items.WHEAT,
                    net.minecraft.world.item.Items.NETHERITE_INGOT}), r.range(1, 64));
            sendPacket(c, "set_entity_data", ClientboundSetEntityDataPacket.STREAM_CODEC,
                    new ClientboundSetEntityDataPacket(item.getId(), List.of(SynchedEntityData.DataValue.create(ITEM_STACK, s))));
        } else if (e instanceof PrimedTnt tnt && r.chance(0.7)) {
            sendPacket(c, "set_entity_data", ClientboundSetEntityDataPacket.STREAM_CODEC,
                    new ClientboundSetEntityDataPacket(tnt.getId(), List.of(SynchedEntityData.DataValue.create(TNT_FUSE, r.range(5, 80)))));
        } else if (e instanceof AbstractHurtingProjectile hp && r.chance(0.6)) {
            double p = r.chance(0.5) ? 0.1 : r.nextDouble() * 0.3;
            sendPacket(c, "projectile_power", ClientboundProjectilePowerPacket.STREAM_CODEC,
                    new ClientboundProjectilePowerPacket(hp.getId(), p));
        }
    }

    private static short delta(Rng r) {
        return switch (r.nextInt(5)) {
            case 0 -> 0;
            default -> (short) r.range(-2500, 2500);
        };
    }

    private static void move(Case c, Entity e) {
        Rng r = c.rng;
        int id = e.getId();
        boolean ground = r.chance(0.3);
        byte yRot = (byte) r.nextInt(256), xRot = (byte) r.nextInt(256);
        short xa = delta(r), ya = delta(r), za = delta(r);
        switch (r.nextInt(4)) {
            case 0 -> send(c, "move_entity_pos", ClientboundMoveEntityPacket.Pos.STREAM_CODEC,
                    b -> Compat.writeMoveEntity(b, id, true, xa, ya, za, false, yRot, xRot, ground));
            case 1 -> send(c, "move_entity_rot", ClientboundMoveEntityPacket.Rot.STREAM_CODEC,
                    b -> Compat.writeMoveEntity(b, id, false, xa, ya, za, true, yRot, xRot, ground));
            default -> send(c, "move_entity_pos_rot", ClientboundMoveEntityPacket.PosRot.STREAM_CODEC,
                    b -> Compat.writeMoveEntity(b, id, true, xa, ya, za, true, yRot, xRot, ground));
        }
    }

    private static Vec3 target(Case c, Entity e) {
        Rng r = c.rng;
        Vec3 at = e.getPositionCodec().getBase();
        double s = r.chance(0.8) ? 0.4 : 3;
        return new Vec3(near(r, at.x, s), near(r, at.y, s), near(r, at.z, s));
    }

    private static float angle(Rng r) {
        return (float) near(r, 0, 180);
    }

    private static void sync(Case c, Entity e) {
        Rng r = c.rng;
        sendPacket(c, "entity_position_sync", ClientboundEntityPositionSyncPacket.STREAM_CODEC,
                // A non-living entity's head rotation is 0 (Entity.getYHeadRot), which a server sends since 26.4.
                Compat.positionSyncPacket(e.getId(), target(c, e), Vec3.ZERO, angle(r), angle(r), 0.0F, r.chance(0.3)));
    }

    private static void teleport(Case c, Entity e) {
        Rng r = c.rng;
        // Absolute position and rotation; sometimes a motion, sometimes a relative motion.
        int flags = r.chance(0.5) ? 0 : r.chance(0.5) ? 0x20 | 0x40 | 0x80 : 0x100;
        Set<Relative> rel = Relative.unpack(flags);
        Vec3 dm = r.chance(0.4) ? Vec3.ZERO : motion(r, BuiltInRegistries.ENTITY_TYPE.getKey(e.getType()).getPath());
        PositionMoveRotation v = new PositionMoveRotation(target(c, e), dm, angle(r), angle(r));
        sendPacket(c, "teleport_entity", ClientboundTeleportEntityPacket.STREAM_CODEC,
                new ClientboundTeleportEntityPacket(e.getId(), v, rel, r.chance(0.3)));
    }

    private static void velocity(Case c, Entity e) {
        Rng r = c.rng;
        Vec3 v = r.chance(0.15) ? Vec3.ZERO : motion(r, BuiltInRegistries.ENTITY_TYPE.getKey(e.getType()).getPath());
        sendPacket(c, "set_entity_motion", ClientboundSetEntityMotionPacket.STREAM_CODEC, new ClientboundSetEntityMotionPacket(e.getId(), v));
    }

    private static void data(Case c, Entity e) {
        Rng r = c.rng;
        SynchedEntityData.DataValue<?> v;
        if (e instanceof AbstractArrow) {
            v = SynchedEntityData.DataValue.create(ARROW_IN_GROUND, r.chance(0.5));
        } else if (e instanceof PrimedTnt) {
            v = SynchedEntityData.DataValue.create(TNT_FUSE, r.range(1, 40));
        } else if (e instanceof WitherSkull) {
            v = SynchedEntityData.DataValue.create(SKULL_DANGEROUS, r.chance(0.5));
        } else {
            return;
        }
        sendPacket(c, "set_entity_data", ClientboundSetEntityDataPacket.STREAM_CODEC,
                new ClientboundSetEntityDataPacket(e.getId(), List.of(v)));
    }

    private static void power(Case c, Entity e) {
        if (!(e instanceof AbstractHurtingProjectile)) {
            return;
        }
        double p = c.rng.nextDouble() * 0.3;
        sendPacket(c, "projectile_power", ClientboundProjectilePowerPacket.STREAM_CODEC, new ClientboundProjectilePowerPacket(e.getId(), p));
    }

    // ---------------------------------------------------------------------------------------------
    // record

    private static String hex64(double d) {
        return String.format("%016x", Double.doubleToRawLongBits(d));
    }

    private static String hex32(float f) {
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
            j.beginObject().field("id", e.getId()).field("type", BuiltInRegistries.ENTITY_TYPE.getKey(e.getType()).getPath());
            Vec3 p = e.position();
            j.key("pos").beginArray().value(hex64(p.x)).value(hex64(p.y)).value(hex64(p.z)).endArray();
            Vec3 v = e.getDeltaMovement();
            j.key("vel").beginArray().value(hex64(v.x)).value(hex64(v.y)).value(hex64(v.z)).endArray();
            j.key("rot").beginArray().value(hex32(e.getYRot())).value(hex32(e.getXRot())).endArray();
            j.field("ground", e.onGround());
            if (c.pickup && e instanceof ItemEntity item) {
                j.field("count", item.getItem().getCount());
            }
            j.endObject();
        }
        j.endArray();
        if (c.orbs) {
            // Our player (it must stay where it stands: nothing pushes it).
            Vec3 own = c.run.player.position();
            j.key("own").beginArray().value(hex64(own.x)).value(hex64(own.y)).value(hex64(own.z)).endArray();
            // The other players as the orbs read them before this tick (position, eye height).
            j.key("players").beginArray();
            for (Player p : remotes(c)) {
                Vec3 at = p.position();
                j.beginObject().field("id", p.getId());
                j.key("pos").beginArray().value(hex64(at.x)).value(hex64(at.y)).value(hex64(at.z)).endArray();
                j.field("eye", hex32(p.getEyeHeight())).field("spectator", p.isSpectator()).field("dead", p.isDeadOrDying());
                j.endObject();
            }
            j.endArray();
        }
        return j.endObject().toString();
    }
}
