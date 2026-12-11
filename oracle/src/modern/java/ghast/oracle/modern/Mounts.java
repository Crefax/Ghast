package ghast.oracle.modern;

import com.google.gson.JsonObject;
import com.mojang.datafixers.util.Pair;
import ghast.oracle.Io;
import ghast.oracle.Json;
import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import net.minecraft.core.BlockPos;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.protocol.game.ClientboundSetEntityDataPacket;
import net.minecraft.network.protocol.game.ClientboundSetEquipmentPacket;
import net.minecraft.network.protocol.game.ClientboundUpdateAttributesPacket;
import net.minecraft.network.syncher.EntityDataAccessor;
import net.minecraft.network.syncher.SynchedEntityData;
import net.minecraft.tags.FluidTags;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.entity.ai.attributes.AttributeInstance;
import net.minecraft.world.entity.animal.equine.AbstractHorse;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.Vec3;

import java.io.IOException;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Optional;

import static ghast.oracle.Scenario.BACK;
import static ghast.oracle.Scenario.FORWARD;
import static ghast.oracle.Scenario.JUMP;
import static ghast.oracle.Scenario.LEFT;
import static ghast.oracle.Scenario.RIGHT;
import static ghast.oracle.Scenario.SNEAK;
import static ghast.oracle.Scenario.SPRINT;

/**
 * Living mounts the local player rides (added for ghast 0.5.2): horses, donkeys, mules, skeleton and
 * zombie horses. The mount is a real client entity (add-entity packet), saddled through the real
 * equipment packet, with its attributes from a real update-attributes packet and its flags from a real
 * entity-data packet; the player boards it with a real set-passengers packet. The client then ticks the
 * mount in the level's own order ({@code ClientLevel.tickNonPassenger}: the mount, then its passenger),
 * with the real {@code LocalPlayer} input, jump charge ({@code jumpRidingTicks}) and packets.
 *
 * <p>Faked, beyond what {@link Harness} fakes: nothing else; the player's main hand item (events
 * {@code hand}) is put into the selected hotbar slot directly, as the harness does for its shield.
 *
 * <p>Golden file: {@code mounts.jsonl.gz} (hand cases + the golden fuzz); cached runs:
 * {@code mounts-fuzz} into {@code cache/<version>/fuzz-mounts/}.
 */
final class Mounts {
    private Mounts() {}

    /** Entity id of the mount in every case. */
    static final int MOUNT = 100;

    /** Equipment of entity {@code id}: {@code item} (null = empty) in {@code slot} (e.g. {@code saddle}). */
    record Equip(int id, String slot, String item) implements Scenario.VersionEvent {}

    /** Entity data of a horse: the {@code AbstractHorse} flags byte (2 tame, 8 bred, 16 eating, 32 standing, 64 open mouth). */
    record HorseFlags(int id, int flags) implements Scenario.VersionEvent {}

    /** Update-attributes packet for entity {@code id}: one attribute with a base value and no modifiers. */
    record Attribute(int id, String attribute, double base) implements Scenario.VersionEvent {}

    /** The player's main hand item (selected hotbar slot), null for empty. */
    record Hand(String item) implements Scenario.VersionEvent {}

    /**
     * No mouse turn this tick: {@link Harness.Run#step} leaves the look the tick's packets gave the
     * player (a boarding's {@code AbstractHorse.addPassenger} snap) instead of setting the tick's yaw
     * and pitch.
     */
    record NoTurn() implements Scenario.VersionEvent {}

    // ---- events ------------------------------------------------------------------------------------

    static boolean apply(Harness.Run run, Scenario.VersionEvent e) {
        if (e instanceof Equip q) {
            ItemStack stack = q.item() == null ? ItemStack.EMPTY : new ItemStack(Ext.item(q.item()));
            Harness.listener.handleSetEquipment(Harness.roundTrip(ClientboundSetEquipmentPacket.STREAM_CODEC,
                    new ClientboundSetEquipmentPacket(q.id(), List.of(Pair.of(EquipmentSlot.byName(q.slot()), stack)))));
            return true;
        }
        if (e instanceof HorseFlags f) {
            @SuppressWarnings("unchecked")
            EntityDataAccessor<Byte> flags = (EntityDataAccessor<Byte>) Reflect.get(AbstractHorse.class, null, "DATA_ID_FLAGS");
            Harness.listener.handleSetEntityData(Harness.roundTrip(ClientboundSetEntityDataPacket.STREAM_CODEC,
                    new ClientboundSetEntityDataPacket(f.id(), List.of(SynchedEntityData.DataValue.create(flags, (byte) f.flags())))));
            return true;
        }
        if (e instanceof Attribute a) {
            AttributeInstance inst = new AttributeInstance(Harness.attribute(a.attribute()), i -> {});
            inst.setBaseValue(a.base());
            Harness.listener.handleUpdateAttributes(Harness.roundTrip(ClientboundUpdateAttributesPacket.STREAM_CODEC,
                    new ClientboundUpdateAttributesPacket(a.id(), List.of(inst))));
            return true;
        }
        if (e instanceof Hand h) {
            ItemStack stack = h.item() == null ? ItemStack.EMPTY : new ItemStack(Ext.item(h.item()));
            run.player.getInventory().setItem(run.player.getInventory().getSelectedSlot(), stack);
            return true;
        }
        if (e instanceof NoTurn) {
            // Read by the step itself.
            return true;
        }
        return MountsSteer.apply(run, e);
    }

    static boolean event(Json j, Scenario.VersionEvent e) {
        if (e instanceof Equip q) {
            j.field("type", "entity_equipment").field("id", q.id()).field("slot", q.slot()).field("item", q.item());
        } else if (e instanceof HorseFlags f) {
            j.field("type", "horse_flags").field("id", f.id()).field("flags", f.flags());
        } else if (e instanceof Attribute a) {
            j.field("type", "entity_attribute").field("id", a.id()).field("attribute", a.attribute()).fieldF64("base", a.base());
        } else if (e instanceof Hand h) {
            j.field("type", "hand").field("item", h.item());
        } else if (e instanceof NoTurn) {
            j.field("type", "no_turn");
        } else {
            return MountsSteer.event(j, e);
        }
        return true;
    }

    static Scenario.VersionEvent read(JsonObject ev) {
        return switch (ev.get("type").getAsString()) {
            case "entity_equipment" -> new Equip(ev.get("id").getAsInt(), ev.get("slot").getAsString(),
                    ev.get("item").isJsonNull() ? null : ev.get("item").getAsString());
            case "horse_flags" -> new HorseFlags(ev.get("id").getAsInt(), ev.get("flags").getAsInt());
            case "entity_attribute" -> new Attribute(ev.get("id").getAsInt(), ev.get("attribute").getAsString(),
                    ScenarioReader.f64(ev.get("base")));
            case "hand" -> new Hand(ev.get("item").isJsonNull() ? null : ev.get("item").getAsString());
            case "no_turn" -> new NoTurn();
            default -> MountsSteer.read(ev);
        };
    }

    // ---- recording ---------------------------------------------------------------------------------

    /**
     * The {@code vehicle} of a tick record when the player rides a living mount: everything the mount's
     * client tick reads and writes, plus the player's jump charge. False when the vehicle is not living.
     */
    static boolean record(Json j, Harness.Run run) {
        if (!(run.player.getVehicle() instanceof LivingEntity m)) {
            return false;
        }
        j.key("vehicle").beginObject().field("id", m.getId()).field("type", BuiltInRegistries.ENTITY_TYPE.getKey(m.getType()).getPath());
        j.field("living", true);
        j.key("pos").beginArray().f64(m.getX()).f64(m.getY()).f64(m.getZ()).endArray();
        Vec3 v = m.getDeltaMovement();
        j.key("vel").beginArray().f64(v.x).f64(v.y).f64(v.z).endArray();
        j.fieldF32("yaw", m.getYRot()).fieldF32("pitch", m.getXRot());
        AABB b = m.getBoundingBox();
        j.key("bb").beginArray().f64(b.minX).f64(b.minY).f64(b.minZ).f64(b.maxX).f64(b.maxY).f64(b.maxZ).endArray();
        j.field("on_ground", m.onGround()).field("horizontal_collision", m.horizontalCollision).field("vertical_collision", m.verticalCollision);
        j.fieldF64("fall_distance", m.fallDistance);
        Vec3 mm = (Vec3) Reflect.get(Entity.class, m, "stuckSpeedMultiplier");
        j.key("movement_multiplier").beginArray().f64(mm.x).f64(mm.y).f64(mm.z).endArray();
        @SuppressWarnings("unchecked")
        Optional<BlockPos> support = (Optional<BlockPos>) Reflect.get(Entity.class, m, "mainSupportingBlockPos");
        j.key("supporting_block");
        if (support.isPresent()) {
            BlockPos s = support.get();
            j.beginArray().value(s.getX()).value(s.getY()).value(s.getZ()).endArray();
        } else {
            j.raw("null");
        }
        j.field("touching_water", m.isInWater()).field("in_lava", m.isInLava());
        j.fieldF64("water_height", m.getFluidHeight(FluidTags.WATER)).fieldF64("lava_height", m.getFluidHeight(FluidTags.LAVA));
        j.field("jump_cooldown", Reflect.getInt(LivingEntity.class, m, "noJumpDelay"));
        j.field("jumping", Reflect.getBoolean(LivingEntity.class, m, "jumping"));
        j.fieldF32("speed", m.getSpeed());
        j.fieldF32("step_height", m.maxUpStep());
        j.field("controlled", m.getControllingPassenger() == run.player);
        j.field("authoritative", m.isLocalInstanceAuthoritative());
        j.field("interpolating", m.isInterpolating());
        if (m instanceof AbstractHorse h) {
            Class<?> c = AbstractHorse.class;
            @SuppressWarnings("unchecked")
            EntityDataAccessor<Byte> flags = (EntityDataAccessor<Byte>) Reflect.get(c, null, "DATA_ID_FLAGS");
            j.field("horse_flags", (int) h.getEntityData().get(flags));
            j.fieldF32("jump_pending", Reflect.getFloat(c, h, "playerJumpPendingScale"));
            j.field("allow_stand_sliding", Reflect.getBoolean(c, h, "allowStandSliding"));
            j.field("stand_counter", Reflect.getInt(c, h, "standCounter"));
            j.fieldF32("stand_anim", Reflect.getFloat(c, h, "standAnim"));
            j.fieldF32("stand_anim_o", Reflect.getFloat(c, h, "standAnimO"));
        }
        Class<?> lp = net.minecraft.client.player.LocalPlayer.class;
        j.field("jump_riding_ticks", Reflect.getInt(lp, run.player, "jumpRidingTicks"));
        j.fieldF32("jump_riding_scale", Reflect.getFloat(lp, run.player, "jumpRidingScale"));
        MountsSteer.record(j, m);
        j.endObject();
        return true;
    }

    // ---- cases -------------------------------------------------------------------------------------

    private static int s(String spec) {
        return States.id(spec);
    }

    private static void addEvent(Scenario sc, int tick, Scenario.Event e) {
        Scenario.Tick tk = sc.ticks.get(tick);
        List<Scenario.Event> events = new ArrayList<>(tk.events());
        events.add(e);
        sc.ticks.set(tick, new Scenario.Tick(tk.keys(), tk.yaw(), tk.pitch(), List.copyOf(events)));
    }

    /** The tame bit of the horse flags. */
    static final int TAME = 2;

    /** Horse types (every one the player steers with a saddle). */
    static final String[] HORSES = {"horse", "donkey", "mule", "skeleton_horse", "zombie_horse"};

    /**
     * A case with a mount of {@code type} at a position: spawned at setup, then in the first tick
     * saddled ({@code saddled}), given the attributes {@code attrs} (name, base pairs) and boarded.
     */
    static Scenario mount(Scenario sc, String type, double x, double y, double z, float yaw, boolean saddled, Object... attrs) {
        Ext.Setup st = Ext.setup(sc);
        if (st.entities == null) {
            st.entities = new ArrayList<>();
        }
        st.entities.add(new Ext.Spawn(MOUNT, type, x, y, z, yaw));
        if (saddled) {
            addEvent(sc, 0, new Equip(MOUNT, "saddle", "saddle"));
            if (type.equals("donkey") || type.equals("mule")) {
                // A donkey's or mule's saddle counts only when it is tame (AbstractHorse.canUseSlot).
                addEvent(sc, 0, new HorseFlags(MOUNT, TAME));
            }
        }
        for (int i = 0; i < attrs.length; i += 2) {
            addEvent(sc, 0, new Attribute(MOUNT, (String) attrs[i], ((Number) attrs[i + 1]).doubleValue()));
        }
        addEvent(sc, 0, new Ext.Ride(MOUNT, new int[] {Harness.PLAYER_ENTITY_ID}));
        return sc;
    }

    private static Scenario flat(String name) {
        return new Scenario(name).fill(-32, 63, -32, 32, 63, 32, s("stone"), 0);
    }

    static List<Scenario> cases() {
        Harness.init();
        List<Scenario> l = new ArrayList<>();
        l.add(mount(flat("horse_walk").desc("ride a horse: forward, strafe, back, idle, turning")
                .spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(30, FORWARD).run(15, FORWARD | LEFT, 40, 10).run(10, RIGHT, 80, -20)
                .run(15, BACK).run(10, FORWARD | SPRINT, -30, 0).run(20, 0), "horse", 0.5, 64, 0.5, 0.0F, true,
                "movement_speed", 0.3, "jump_strength", 0.7));
        Scenario charge = flat("horse_jump_charge").desc("jump charges of 1, 5, 9, 12 and 30 ticks, standing and moving");
        charge.spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(1, JUMP).run(25, 0).run(5, JUMP).run(25, 0).run(9, JUMP).run(25, 0)
                .run(12, FORWARD | JUMP).run(25, FORWARD).run(30, FORWARD | JUMP).run(30, 0);
        l.add(mount(charge, "horse", 0.5, 64, 0.5, 0.0F, true, "movement_speed", 0.25, "jump_strength", 0.9));
        Scenario steps = flat("horse_steps").fill(-3, 64, 4, 3, 64, 6, s("stone"), 0).fill(-3, 65, 9, 3, 65, 11, s("stone"), 0)
                .fill(-3, 64, 9, 3, 64, 11, s("stone"), 0).fill(-3, 64, 14, 3, 64, 14, s("smooth_stone_slab"), 0)
                .fill(-3, 64, 17, 3, 64, 17, s("oak_fence"), 0);
        l.add(mount(steps.desc("walk up one block, two blocks, a slab, into a fence").spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(70, FORWARD),
                "donkey", 0.5, 64, 0.5, 0.0F, true, "movement_speed", 0.2));
        Scenario pool = flat("horse_water").fill(-6, 61, 3, 6, 63, 12, s("water"), 0).fill(-6, 60, 3, 6, 60, 12, s("stone"), 0);
        l.add(mount(pool.desc("walk into deep water (floating while ridden), swim, jump out").spawn(0.5, 64, 0.5, 0, 0).run(3, 0)
                .run(40, FORWARD).run(20, FORWARD | JUMP).run(20, FORWARD), "horse", 0.5, 64, 0.5, 0.0F, true, "movement_speed", 0.3));
        Scenario pool2 = flat("skeleton_horse_water").fill(-6, 61, 3, 6, 63, 12, s("water"), 0).fill(-6, 60, 3, 6, 60, 12, s("stone"), 0);
        l.add(mount(pool2.desc("a skeleton horse in water (no floating, its own water slowdown)").spawn(0.5, 64, 0.5, 0, 0).run(3, 0)
                .run(50, FORWARD).run(20, JUMP), "skeleton_horse", 0.5, 64, 0.5, 0.0F, true));
        Scenario lava = flat("zombie_horse_lava").fill(-6, 63, 3, 6, 63, 8, s("lava"), 0);
        l.add(mount(lava.desc("a zombie horse walks through lava").spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(40, FORWARD),
                "zombie_horse", 0.5, 64, 0.5, 0.0F, true));
        Scenario ground = flat("mule_grounds").fill(-3, 63, 3, 3, 63, 6, s("ice"), 0).fill(-3, 63, 7, 3, 63, 10, s("soul_sand"), 0)
                .fill(-3, 63, 11, 3, 63, 13, s("honey_block"), 0).fill(-3, 63, 14, 3, 63, 16, s("slime_block"), 0)
                .fill(-3, 64, 18, 3, 64, 18, s("cobweb"), 0).fill(-3, 63, 20, 3, 63, 24, s("blue_ice"), 0);
        l.add(mount(ground.desc("a mule over ice, soul sand, honey, slime, a cobweb, blue ice").spawn(0.5, 64, 0.5, 0, 0).run(3, 0)
                .run(90, FORWARD).run(10, FORWARD | JUMP).run(20, 0), "mule", 0.5, 64, 0.5, 0.0F, true, "movement_speed", 0.3375));
        Scenario ceiling = flat("horse_low_ceiling").fill(-4, 66, 2, 4, 66, 10, s("glass"), 0);
        l.add(mount(ceiling.desc("jump under a low ceiling; walk out from under it").spawn(0.5, 64, 0.5, 0, 0).run(3, 0).run(10, FORWARD)
                .run(15, FORWARD | JUMP).run(10, FORWARD).run(15, JUMP).run(20, 0), "horse", 0.5, 64, 0.5, 0.0F, true, "jump_strength", 1.0));
        Scenario ledge = flat("horse_ledge").fill(-4, 64, -4, 4, 68, 4, s("stone"), 0);
        l.add(mount(ledge.desc("ride off a 5 block ledge (fall distance); jump on landing").spawn(0.5, 69, 0.5, 0, 0).run(3, 0)
                .run(30, FORWARD).run(10, JUMP).run(20, 0), "horse", 0.5, 69, 0.5, 0.0F, true));
        l.add(mount(flat("horse_unsaddled").desc("ride a horse without a saddle: the server moves it (no vehicle_move)")
                .spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(20, FORWARD).run(10, JUMP).run(10, 0), "horse", 0.5, 64, 0.5, 0.0F, false));
        Scenario fix = mount(flat("horse_server_correction").desc("the server corrects the horse (move-vehicle packets)")
                .spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(40, FORWARD), "horse", 0.5, 64, 0.5, 0.0F, true);
        addEvent(fix, 12, new Ext.VehicleMove(0.5, 64.0, 2.0, 10.0F, 0.0F));
        addEvent(fix, 25, new Ext.VehicleMove(1.5, 64.0, 3.0, -20.0F, 5.0F));
        addEvent(fix, 26, new Ext.VehicleMove(1.5, 64.0, 3.0, -20.0F, 5.0F));
        l.add(fix);
        Scenario off = mount(flat("horse_dismount").desc("sneak, then the server takes the player off; it rides again")
                .spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(15, FORWARD).run(5, FORWARD | SNEAK).run(10, 0).run(15, FORWARD), "horse", 0.5, 64, 0.5, 0.0F, true);
        addEvent(off, 22, new Ext.Ride(MOUNT, new int[0]));
        addEvent(off, 30, new Ext.Ride(MOUNT, new int[] {Harness.PLAYER_ENTITY_ID}));
        l.add(off);
        Scenario rear = mount(flat("horse_rearing").desc("the server makes the horse stand (flag 32), then clears it")
                .spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(40, FORWARD), "horse", 0.5, 64, 0.5, 0.0F, true);
        addEvent(rear, 10, new HorseFlags(MOUNT, TAME | 32));
        addEvent(rear, 30, new HorseFlags(MOUNT, TAME));
        l.add(rear);
        Scenario attrs = mount(flat("horse_attributes").desc("the server changes speed, jump strength, step height and gravity while riding")
                .fill(-3, 64, 8, 3, 65, 8, s("stone"), 0).spawn(0.5, 64, 0.5, 0, 0).run(5, 0).run(20, FORWARD).run(15, FORWARD | JUMP)
                .run(30, FORWARD), "horse", 0.5, 64, 0.5, 0.0F, true);
        addEvent(attrs, 8, new Attribute(MOUNT, "movement_speed", 0.15));
        addEvent(attrs, 14, new Attribute(MOUNT, "jump_strength", 0.5));
        addEvent(attrs, 20, new Attribute(MOUNT, "step_height", 2.5));
        addEvent(attrs, 30, new Attribute(MOUNT, "gravity", 0.04));
        l.add(attrs);
        return l;
    }

    /**
     * Randomized horse cases: a terrain of steps, slabs, fences, water and lava pools, ice, soul sand,
     * honey, cobwebs and ceilings around a horse of a random type with random attributes; random
     * keys, jump charges of random length, looks, server corrections, rearing flags, dismounts.
     * Cases get a {@code _ho} suffix.
     */
    static Scenario fuzz(long seed, int index, int ticks) {
        Harness.init();
        Rng x = new Rng(seed * 0x9E3779B97F4A7C15L + index ^ 0x686f727365L);
        Scenario sc = new Scenario("fuzz_s" + seed + "_" + index + "_ho");
        sc.fill(-32, 58, -32, 32, 63, 32, s("stone"), 0);
        String[] grounds = {"grass_block", "ice", "packed_ice", "blue_ice", "soul_sand", "slime_block", "honey_block", "sand", "magma_block",
                "water", "water", "lava", "water[level=3]", "mud", "dirt_path", "farmland"};
        int patches = x.range(3, 12);
        for (int i = 0; i < patches; i++) {
            int cx = x.range(-12, 12), cz = x.range(-12, 12), r = x.range(1, 5);
            String g = x.pick(grounds);
            if (g.startsWith("water") || g.equals("lava")) {
                int depth = x.range(1, 4);
                sc.fill(cx - r, 63 - depth + 1, cz - r, cx + r, 63, cz + r, s(g), 0);
            } else {
                sc.fill(cx - r, 63, cz - r, cx + r, 63, cz + r, s(g), 0);
            }
        }
        int obstacles = x.range(0, 8);
        String[] blocks = {"stone", "stone", "oak_planks", "smooth_stone_slab", "oak_stairs[facing=north]", "oak_fence", "cobblestone_wall",
                "glass_pane", "cobweb", "oak_slab[type=top]", "snow[layers=4]", "white_carpet", "hay_block"};
        for (int i = 0; i < obstacles; i++) {
            int cx = x.range(-10, 10), cz = x.range(-10, 10), len = x.range(1, 6), h = x.range(0, 2);
            String b = x.pick(blocks);
            if (x.chance(0.5)) {
                sc.fill(cx, 64, cz, cx + len, 64 + h, cz, s(b), 0);
            } else {
                sc.fill(cx, 64, cz, cx, 64 + h, cz + len, s(b), 0);
            }
        }
        if (x.chance(0.25)) {
            int cx = x.range(-8, 8), cz = x.range(-8, 8), r = x.range(2, 5), y = x.range(65, 67);
            sc.fill(cx - r, y, cz - r, cx + r, y, cz + r, s("glass"), 0);
        }
        double bx = x.range(-3, 3) + 0.5, bz = x.range(-3, 3) + 0.5;
        double by = x.chance(0.85) ? 64 : 64 + x.range(1, 4);
        float yaw = (float) (x.nextDouble() * 360 - 180);
        sc.spawn(bx, by + 0.5, bz, yaw, 0);
        float look = yaw, pitch = 0;
        int[] keySets = {0, FORWARD, FORWARD, FORWARD, FORWARD | LEFT, FORWARD | RIGHT, LEFT, RIGHT, BACK, BACK | LEFT, FORWARD | SPRINT,
                FORWARD | SNEAK, SNEAK};
        int keys = 0, jumpLeft = 0;
        for (int t = 0; t < ticks; t++) {
            if (x.chance(0.12)) {
                keys = keySets[x.nextInt(keySets.length)];
            }
            if (jumpLeft == 0 && x.chance(0.08)) {
                jumpLeft = x.chance(0.3) ? x.range(10, 25) : x.range(1, 10);
            }
            int k = keys;
            if (jumpLeft > 0) {
                k |= JUMP;
                jumpLeft--;
            }
            if (x.chance(0.2)) {
                look += (float) ((x.nextDouble() - 0.5) * 90);
                pitch = (float) Math.max(-90, Math.min(90, pitch + (x.nextDouble() - 0.5) * 40));
            }
            sc.run(1, k, look, pitch);
        }
        String type = x.pick(HORSES);
        List<Object> attrs = new ArrayList<>();
        attrs.add("movement_speed");
        attrs.add(0.1125 + x.nextDouble() * 0.225);
        attrs.add("jump_strength");
        attrs.add(0.4 + x.nextDouble() * 0.6);
        if (x.chance(0.15)) {
            attrs.add("step_height");
            attrs.add(x.pick(new Double[] {0.0, 0.5, 1.5, 2.0}));
        }
        if (x.chance(0.1)) {
            attrs.add("gravity");
            attrs.add(x.pick(new Double[] {0.0, 0.02, 0.12}));
        }
        if (x.chance(0.1)) {
            attrs.add("movement_efficiency");
            attrs.add(x.pick(new Double[] {0.5, 1.0}));
        }
        if (x.chance(0.1)) {
            attrs.add("water_movement_efficiency");
            attrs.add(x.pick(new Double[] {0.33, 1.0}));
        }
        mount(sc, type, bx, by, bz, yaw, !x.chance(0.05), attrs.toArray());
        for (int t = 5; t < ticks; t++) {
            if (x.chance(0.015)) {
                addEvent(sc, t, new Ext.VehicleMove(bx + (x.nextDouble() - 0.5) * 6, 64 + x.nextDouble(), bz + (x.nextDouble() - 0.5) * 6,
                        (float) (x.nextDouble() * 360 - 180), 0.0F));
            }
            if (x.chance(0.01)) {
                // Rearing on and off; rarely the tame bit dropped (a donkey's saddle then stops counting).
                addEvent(sc, t, new HorseFlags(MOUNT, (x.chance(0.9) ? TAME : 0) | (x.chance(0.5) ? 32 : 0)));
            }
            if (x.chance(0.01)) {
                addEvent(sc, t, new Attribute(MOUNT, "movement_speed", 0.1125 + x.nextDouble() * 0.225));
            }
        }
        if (x.chance(0.1)) {
            int t = x.range(ticks / 2, ticks - 1);
            addEvent(sc, t, new Ext.Ride(MOUNT, new int[0]));
            if (x.chance(0.5) && t + 3 < ticks) {
                addEvent(sc, t + 3, new Ext.Ride(MOUNT, new int[] {Harness.PLAYER_ENTITY_ID}));
            }
        }
        sc.description = "randomized horse case: steps, fluids, grounds, ceilings; keys, jump charges, looks, corrections";
        return sc;
    }

    static final long GOLDEN_SEED = 1;
    static final int GOLDEN_COUNT = 60;
    static final int GOLDEN_TICKS = 80;

    static List<Scenario> golden() {
        List<Scenario> l = new ArrayList<>(cases());
        for (int i = 0; i < GOLDEN_COUNT; i++) {
            l.add(fuzz(GOLDEN_SEED, i, GOLDEN_TICKS));
        }
        l.addAll(ExtBoard.mounts());
        l.addAll(snapCases());
        return l;
    }

    /**
     * Boarding snaps the look (appended cases): {@code AbstractHorse.addPassenger} turns the new
     * passenger to the mount's view of the frame start ({@code absSnapRotationTo(getViewYRot(0),
     * getViewXRot(0))}: its {@code yHeadRotO} and {@code xRotO}, here the spawn's 135 and 0). The
     * player looks at 0 / 20 and walks for 3 ticks; the set-passengers packet comes in tick 3, whose
     * tick and the next 7 have no mouse turn ({@link NoTurn}), so the ride starts along the mount's
     * view; then the mouse turns back to 0 / 20.
     */
    static List<Scenario> snapCases() {
        List<Scenario> l = new ArrayList<>();
        l.add(snapCase("board_snap_horse", "horse", true));
        l.add(snapCase("board_snap_horse_unsaddled", "horse", false));
        l.add(snapCase("board_snap_donkey", "donkey", false));
        l.add(snapCase("board_snap_camel", "camel", true));
        l.add(snapCase("board_snap_skeleton_horse", "skeleton_horse", true));
        return l;
    }

    private static Scenario snapCase(String name, String type, boolean saddled) {
        Scenario sc = flat(name).desc("board a " + type + (saddled ? "" : " (no saddle)") + " turned to 135 degrees: the look snaps to it")
                .spawn(0.5, 64, 2.5, 0, 20).run(3, FORWARD, 0, 20).run(8, FORWARD, 0, 20).run(12, FORWARD, 0, 20);
        Ext.Setup st = Ext.setup(sc);
        if (st.entities == null) {
            st.entities = new ArrayList<>();
        }
        st.entities.add(new Ext.Spawn(MOUNT, type, 0.5, 64, 4.5, 135.0F));
        if (saddled) {
            addEvent(sc, 0, new Equip(MOUNT, "saddle", "saddle"));
            if (type.equals("donkey") || type.equals("mule")) {
                addEvent(sc, 0, new HorseFlags(MOUNT, TAME));
            }
        }
        addEvent(sc, 3, new Ext.Ride(MOUNT, new int[] {Harness.PLAYER_ENTITY_ID}));
        for (int i = 3; i < 11; i++) {
            addEvent(sc, i, new NoTurn());
        }
        return sc;
    }

    static void writeGolden(Path dir) throws IOException {
        Io.write(dir.resolve("mounts.jsonl.gz"), sink -> Main.runAll(golden(), sink));
    }

    /**
     * Commands: {@code mounts [--out FILE]} (the golden file) and {@code mounts-fuzz [--seed N] [--count N]
     * [--ticks N] [--out FILE]}. Returns false for an unknown command.
     */
    static boolean command(String cmd, Io.Args a, Path golden) throws IOException {
        if (cmd.equals("mounts")) {
            Io.bestCompression = true;
            Io.write(a.path("--out", golden.resolve("mounts.jsonl.gz")), sink -> Main.runAll(golden(), sink));
            return true;
        }
        if (cmd.equals("mounts-fuzz")) {
            long seed = a.lng("--seed", 1);
            int count = (int) a.lng("--count", 100);
            int ticks = (int) a.lng("--ticks", 120);
            Path out = a.path("--out", Path.of("cache", Main.VERSION, "fuzz-mounts", "mounts_s" + seed + ".jsonl.gz"));
            Io.write(out, sink -> {
                for (int i = 0; i < count; i++) {
                    Main.run(fuzz(seed, i, ticks), sink);
                }
            });
            return true;
        }
        return false;
    }
}
