package ghast.oracle;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * Version-agnostic description of one oracle run: a sparse world, the initial player state and the
 * per-tick input. Version harnesses turn it into real vanilla objects.
 */
public final class Scenario {
    /** Key bits (what a human holds down on that tick). */
    /**
     * Key bits (what a human holds down on that tick). {@code USE} is the use key (right mouse button)
     * held while looking at nothing; the harness puts a sword in the hand for it. {@code ATTACK} is the
     * attack key (left mouse button); only the combat cases of the legacy harnesses read it (and their
     * use key goes through the client's own key handling and crosshair instead).
     */
    public static final int FORWARD = 1, BACK = 2, LEFT = 4, RIGHT = 8, JUMP = 16, SNEAK = 32, SPRINT = 64, USE = 128,
            ATTACK = 256;
    public static final String[] KEY_NAMES = {"forward", "back", "left", "right", "jump", "sneak", "sprint", "use", "attack"};

    /** What the world contains outside explicitly loaded chunks. */
    public enum Outside {
        /** Every chunk column is loaded; anything not listed is air. */
        AIR,
        /** Only chunks that contain a listed block (or are listed in {@link #extraChunks}) are loaded. */
        UNLOADED
    }

    public enum GameMode { SURVIVAL, CREATIVE, ADVENTURE, SPECTATOR }

    public record Block(int x, int y, int z, int id, int meta) {}

    /** Inclusive cuboid fill; fills are applied in order, later ones overwrite earlier ones. */
    public record Fill(int x0, int y0, int z0, int x1, int y1, int z1, int id, int meta) {}

    /** A server packet applied at the start of a tick (before the keys / tick). */
    public sealed interface Event permits Velocity, Teleport, Abilities, SpeedAttribute, Effects, Attribute, LoadStart,
            SectionCompiled, LoadTimeout, Explosion, VersionEvent {}

    /**
     * Explosion packet: centre, radius (no destroyed blocks) and the player knockback it carries. The legacy
     * packet holds the knockback as three floats (its harnesses narrow it), the 26.x packet as doubles.
     */
    public record Explosion(double x, double y, double z, float radius, double kx, double ky, double kz) implements Event {}

    /**
     * A server packet only one version harness knows (defined, recorded and read back by that harness, e.g.
     * the 26.1 entity, equipment and vehicle packets); other harnesses never see one.
     */
    public non-sealed interface VersionEvent extends Event {}

    /** 26.1: the server's {@code LEVEL_CHUNKS_LOAD_START} game event (the client waits for its chunk next). */
    public record LoadStart() implements Event {}

    /** 26.1: the player's chunk section is (or stops being) compiled and visible in the level renderer. */
    public record SectionCompiled(boolean compiled) implements Event {}

    /** 26.1: the client's 30 s level-load timeout has run out. */
    public record LoadTimeout() implements Event {}

    /** Entity velocity packet: raw protocol units (1/8000 block per tick). */
    public record Velocity(int x, int y, int z) implements Event {}

    /**
     * Position/look packet. {@code flags} is the packet's relative-flags byte (bit 0 x, 1 y, 2 z, 3 yaw,
     * 4 pitch; 26.1+ also 5..7 delta x / y / z, 8 rotate delta): set bits make that value relative to the
     * current one; 0 = absolute. {@code dx, dy, dz}: the 26.1+ delta movement (velocity) the packet carries.
     */
    public record Teleport(double x, double y, double z, float yaw, float pitch, int flags, double dx, double dy, double dz)
            implements Event {
        public Teleport(double x, double y, double z, float yaw, float pitch) {
            this(x, y, z, yaw, pitch, 0);
        }

        public Teleport(double x, double y, double z, float yaw, float pitch, int flags) {
            this(x, y, z, yaw, pitch, flags, 0.0, 0.0, 0.0);
        }

        /** 26.1+: the packet's delta movement is non-zero. */
        public boolean hasDelta() {
            return dx != 0.0 || dy != 0.0 || dz != 0.0;
        }
    }

    /** Player abilities packet. */
    public record Abilities(boolean invulnerable, boolean flying, boolean allowFlying, boolean creative,
                            float flySpeed, float walkSpeed) implements Event {}

    /** One attribute modifier as sent by the server. */
    public record Modifier(java.util.UUID uuid, double amount, int operation) {}

    /**
     * Entity properties packet for the player's movement speed: the base value is set and ALL modifiers
     * are replaced by these, in this order (the server's copy of the sprint modifier included if sent).
     */
    public record SpeedAttribute(double base, List<Modifier> modifiers) implements Event {}

    /** The player's full active effect set after an add/remove effect packet: {id, amplifier} pairs. */
    public record Effects(List<int[]> effects) implements Event {}

    /**
     * Attributes packet entry for any attribute (26.x: modifiers are identified by name): the base is set
     * and all modifiers are replaced by these, in this order.
     */
    public record Attribute(String attribute, double base, List<AttributeModifierSpec> modifiers) implements Event {}

    public record Tick(int keys, float yaw, float pitch, List<Event> events) {}

    public final String name;
    public String description = "";
    public Outside outside = Outside.AIR;
    /** Chunk columns (x, z) loaded in addition to the ones holding blocks (UNLOADED mode only). */
    public final List<int[]> extraChunks = new ArrayList<>();
    /** World edits in order (a single block is a 1x1x1 fill). */
    public final List<Fill> fills = new ArrayList<>();

    // Initial player state (applied like the join + abilities + position packets of a real login).
    public GameMode gameMode = GameMode.SURVIVAL;
    public double x, y, z;
    public float yaw, pitch;
    public double vx, vy, vz;
    public boolean onGround;
    public float fallDistance;
    public boolean sprinting;
    public boolean flying;
    /** null = what the game mode implies. */
    public Boolean allowFlying;
    public float flySpeed = 0.05f;
    public float walkSpeed = 0.1f;
    /** Base value of the movement speed attribute (what the server's entity properties packet sets). */
    public double movementSpeedBase = 0.1;
    public int foodLevel = 20;
    /**
     * The player's entity id (setup {@code entity_id}; null = the harness's 1): a ghast-client
     * recording keeps the real one, which decides where the player ticks among the entities.
     */
    public Integer playerEntityId;
    /** 26.1: the health of the set-health packet at join ({@code null} = 20). */
    public Float health;
    /** Status effects: id -> amplifier (speed = 1, slowness = 2, jump boost = 8). */
    public final Map<Integer, Integer> effects = new LinkedHashMap<>();

    /**
     * Optional exact bounding box {minX, minY, minZ, maxX, maxY, maxZ} after the position packet. When
     * set it replaces the box the game derives from the position, so a run restarted from a recorded
     * state continues bit for bit (the box carries rounding history the position does not).
     */
    public double[] bb;
    /** 1.16.5+: optional pose name ("standing", "crouching", "swimming", ...) set before the box. */
    public String pose;

    // Used by the 1.16.5+ harnesses only (ignored by 1.8.9).
    /** The client's auto-jump option (vanilla default true; bots turn it off). */
    public boolean autoJump;
    /** Enchantment levels of the boots the player wears (0 = no boots). */
    public int soulSpeed, depthStrider;
    /** Extra movement speed attribute modifiers {amount, operation} as an entity properties packet sends them. */
    public final List<double[]> speedModifiers = new ArrayList<>();

    /** 26.1+: one attribute modifier of an update-attributes packet (attribute and modifier ids are identifiers). */
    public record AttributeModifierSpec(String attribute, String id, double amount, int operation) {}

    /** 26.1+: attribute base values the server sends at setup (attribute id -> base), e.g. step height, gravity, scale. */
    public final Map<String, Double> attributeBases = new LinkedHashMap<>();
    /** 26.1+: extra attribute modifiers the server sends at setup (other than the movement speed ones above). */
    public final List<AttributeModifierSpec> attributeModifiers = new ArrayList<>();

    /** 26.x: leather boots in the feet slot (walk on powder snow); enchanted with the boots enchantments. */
    public boolean leatherBoots;
    /**
     * 26.1: the level is not loaded at the start; the real {@code LevelLoadTracker} gates the player
     * ({@link LoadStart}, {@link SectionCompiled}, {@link LoadTimeout} events drive it).
     */
    public boolean delayedLoad;
    /** 26.x: the used item's {@code use_effects} component (null = the item's default). */
    public Float useSpeed;
    public Boolean useCanSprint;
    /** 26.x: the client's sprint double-tap window option (null = vanilla default 7). */
    public Integer sprintWindow;
    /**
     * Version-specific setup (an object of the version harness's own type, e.g. 26.1 equipment, vehicles and
     * nearby entities); null when unused, so the header of older cases keeps its bytes.
     */
    public Object versionSetup;

    public final List<Tick> ticks = new ArrayList<>();

    /** Whether any tick holds the use key. */
    public boolean usesItem() {
        for (Tick t : ticks) {
            if ((t.keys() & USE) != 0) {
                return true;
            }
        }
        return false;
    }

    public Scenario(String name) {
        this.name = name;
    }

    public static long posKey(int x, int y, int z) {
        return ((long) (x & 0x3ffffff) << 38) | ((long) (z & 0x3ffffff) << 12) | (y & 0xfff);
    }

    // ---- builder helpers -------------------------------------------------------------------------

    public Scenario desc(String d) {
        this.description = d;
        return this;
    }

    public Scenario outside(Outside o) {
        this.outside = o;
        return this;
    }

    public Scenario block(int x, int y, int z, int id, int meta) {
        return fill(x, y, z, x, y, z, id, meta);
    }

    public Scenario block(int x, int y, int z, int id) {
        return block(x, y, z, id, 0);
    }

    /** Fills the inclusive box with one block. */
    public Scenario fill(int x0, int y0, int z0, int x1, int y1, int z1, int id, int meta) {
        fills.add(new Fill(Math.min(x0, x1), Math.min(y0, y1), Math.min(z0, z1),
                Math.max(x0, x1), Math.max(y0, y1), Math.max(z0, z1), id, meta));
        return this;
    }

    /** The resulting non-air blocks (after applying all fills in order). */
    public Map<Long, Block> blocks() {
        Map<Long, Block> m = new LinkedHashMap<>();
        for (Fill f : fills) {
            for (int x = f.x0(); x <= f.x1(); x++) {
                for (int y = f.y0(); y <= f.y1(); y++) {
                    for (int z = f.z0(); z <= f.z1(); z++) {
                        long k = posKey(x, y, z);
                        m.remove(k);
                        m.put(k, new Block(x, y, z, f.id(), f.meta()));
                    }
                }
            }
        }
        return m;
    }

    public Scenario fill(int x0, int y0, int z0, int x1, int y1, int z1, int id) {
        return fill(x0, y0, z0, x1, y1, z1, id, 0);
    }

    public Scenario spawn(double x, double y, double z, float yaw, float pitch) {
        this.x = x;
        this.y = y;
        this.z = z;
        this.yaw = yaw;
        this.pitch = pitch;
        return this;
    }

    public Scenario mode(GameMode m) {
        this.gameMode = m;
        return this;
    }

    public Scenario flying(boolean f) {
        this.flying = f;
        return this;
    }

    public Scenario velocity(double vx, double vy, double vz) {
        this.vx = vx;
        this.vy = vy;
        this.vz = vz;
        return this;
    }

    public Scenario effect(int id, int amplifier) {
        effects.put(id, amplifier);
        return this;
    }

    /** Appends {@code n} ticks with the same keys and the current look. */
    public Scenario run(int n, int keys) {
        return run(n, keys, lastYaw(), lastPitch());
    }

    public Scenario run(int n, int keys, float yaw, float pitch) {
        for (int i = 0; i < n; i++) {
            ticks.add(new Tick(keys, yaw, pitch, List.of()));
        }
        return this;
    }

    /** Appends one tick that first applies the given server events. */
    public Scenario event(int keys, Event... events) {
        ticks.add(new Tick(keys, lastYaw(), lastPitch(), List.of(events)));
        return this;
    }

    /** Appends {@code n} ticks turning the yaw by {@code dyaw} each tick. */
    public Scenario turn(int n, int keys, float dyaw, float dpitch) {
        float yaw = lastYaw();
        float pitch = lastPitch();
        for (int i = 0; i < n; i++) {
            yaw += dyaw;
            pitch += dpitch;
            ticks.add(new Tick(keys, yaw, pitch, List.of()));
        }
        return this;
    }

    public float lastYaw() {
        return ticks.isEmpty() ? yaw : ticks.get(ticks.size() - 1).yaw();
    }

    public float lastPitch() {
        return ticks.isEmpty() ? pitch : ticks.get(ticks.size() - 1).pitch();
    }

    public static String keyNames(int keys) {
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i < KEY_NAMES.length; i++) {
            if ((keys & (1 << i)) != 0) {
                if (sb.length() > 0) {
                    sb.append(',');
                }
                sb.append(KEY_NAMES[i]);
            }
        }
        return sb.toString();
    }
}
