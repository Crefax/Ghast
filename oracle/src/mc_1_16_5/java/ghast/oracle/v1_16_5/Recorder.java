package ghast.oracle.v1_16_5;

import ghast.oracle.Json;
import ghast.oracle.Scenario;
import net.minecraft.client.network.ClientPlayerEntity;
import net.minecraft.entity.Entity;
import net.minecraft.entity.LivingEntity;
import net.minecraft.entity.attribute.EntityAttributes;
import net.minecraft.entity.player.PlayerAbilities;
import net.minecraft.entity.player.PlayerEntity;
import net.minecraft.network.Packet;
import net.minecraft.network.packet.c2s.play.ClientCommandC2SPacket;
import net.minecraft.network.packet.c2s.play.PlayerActionC2SPacket;
import net.minecraft.network.packet.c2s.play.PlayerInteractItemC2SPacket;
import net.minecraft.network.packet.c2s.play.PlayerMoveC2SPacket;
import net.minecraft.network.packet.c2s.play.TeleportConfirmC2SPacket;
import net.minecraft.network.packet.c2s.play.UpdatePlayerAbilitiesC2SPacket;
import net.minecraft.network.packet.c2s.play.UpdateSelectedSlotC2SPacket;
import net.minecraft.tag.FluidTags;
import net.minecraft.util.math.Box;
import net.minecraft.util.math.Vec3d;

import java.util.Map;

/** Serialises 1.16.5 scenario headers, player state and captured packets (schema: oracle/README.md). */
final class Recorder {
    private Recorder() {}

    static String header(Scenario sc, Harness.Run run, String version) {
        Json j = new Json().beginObject();
        j.field("type", "scenario");
        j.field("format", 1);
        j.field("version", version);
        j.field("name", sc.name);
        j.field("description", sc.description);
        j.field("outside", sc.outside.name().toLowerCase());
        j.key("loaded_chunks").beginArray();
        for (int[] r : run.loadedRects) {
            j.beginArray().value(r[0]).value(r[1]).value(r[2]).value(r[3]).endArray();
        }
        j.endArray();
        // 1.16.5: [x0, y0, z0, x1, y1, z1, state] with the global block state id.
        j.key("fills").beginArray();
        for (Scenario.Fill f : sc.fills) {
            j.beginArray().value(f.x0()).value(f.y0()).value(f.z0()).value(f.x1()).value(f.y1()).value(f.z1())
                    .value(f.id()).endArray();
        }
        j.endArray();
        j.key("states").beginObject();
        for (Map.Entry<Integer, String> e : run.statesUsed.entrySet()) {
            j.field(Integer.toString(e.getKey()), e.getValue());
        }
        j.endObject();
        j.key("setup").beginObject();
        j.field("game_mode", sc.gameMode.name().toLowerCase());
        j.key("pos").beginArray().f64(sc.x).f64(sc.y).f64(sc.z).endArray();
        j.fieldF32("yaw", sc.yaw);
        j.fieldF32("pitch", sc.pitch);
        j.key("vel").beginArray().f64(sc.vx).f64(sc.vy).f64(sc.vz).endArray();
        j.field("on_ground", sc.onGround);
        j.fieldF32("fall_distance", sc.fallDistance);
        j.field("sprinting", sc.sprinting);
        j.field("flying", sc.flying);
        if (sc.allowFlying != null) {
            j.field("allow_flying", sc.allowFlying);
        }
        j.fieldF32("fly_speed", sc.flySpeed);
        j.fieldF32("walk_speed", sc.walkSpeed);
        j.fieldF64("movement_speed_base", sc.movementSpeedBase);
        j.key("speed_modifiers").beginArray();
        for (double[] m : sc.speedModifiers) {
            j.beginArray().f64(m[0]).value((long) m[1]).endArray();
        }
        j.endArray();
        if (sc.bb != null) {
            j.key("bb").beginArray();
            for (double d : sc.bb) {
                j.f64(d);
            }
            j.endArray();
        }
        if (sc.pose != null) {
            j.field("pose", sc.pose);
        }
        j.field("food_level", sc.foodLevel);
        if (sc.playerEntityId != null) {
            j.field("entity_id", sc.playerEntityId);
        }
        j.key("effects").beginArray();
        sc.effects.forEach((id, amp) -> j.beginArray().value(id).value(amp).endArray());
        j.endArray();
        j.field("auto_jump", sc.autoJump);
        j.field("soul_speed", sc.soulSpeed);
        j.field("depth_strider", sc.depthStrider);
        Ents.header(j, sc);
        Combat.header(j, sc);
        Pistons.header(j, sc);
        j.endObject();
        j.field("ticks", sc.ticks.size());
        return j.endObject().toString();
    }

    static String tick(Harness.Run run, Scenario.Tick input) {
        Json j = new Json().beginObject();
        j.field("type", "tick");
        j.field("t", run.tick);
        if (input != null) {
            j.key("input").beginObject();
            j.field("keys", Scenario.keyNames(input.keys()));
            j.fieldF32("yaw", input.yaw());
            j.fieldF32("pitch", input.pitch());
            // The use key's click went to an entity that handled it (no item use this tick).
            if (run.useEntity) {
                j.field("use_entity", true);
            }
            if (!input.events().isEmpty()) {
                j.key("events").beginArray();
                for (Scenario.Event e : input.events()) {
                    event(j, e);
                }
                j.endArray();
            }
            j.endObject();
        }
        j.key("state");
        state(j, run.player);
        Ents.tickRecord(j, run);
        Ext.tickRecord(j, run);
        Ext.vehicleRecord(j, run);
        Pistons.tickRecord(j, run);
        j.key("packets").beginArray();
        for (Packet<?> p : Harness.connection.sent) {
            packet(j, p);
        }
        j.endArray();
        Combat.tickRecord(j, run, Harness.connection.sent);
        Harness.connection.sent.clear();
        return j.endObject().toString();
    }

    private static void event(Json j, Scenario.Event e) {
        j.beginObject();
        if (e instanceof Scenario.Velocity v) {
            j.field("type", "velocity").field("x", v.x()).field("y", v.y()).field("z", v.z());
        } else if (e instanceof Scenario.Explosion x) {
            // Centre, radius and knockback as the client reads them from the packet's floats.
            net.minecraft.network.packet.s2c.play.ExplosionS2CPacket p = Harness.explosionPacket(x);
            j.field("type", "explosion");
            j.key("center").beginArray().f64(p.getX()).f64(p.getY()).f64(p.getZ()).endArray();
            j.fieldF32("radius", p.getRadius());
            j.key("knockback").beginArray().f32(p.getPlayerVelocityX()).f32(p.getPlayerVelocityY())
                    .f32(p.getPlayerVelocityZ()).endArray();
        } else if (e instanceof Scenario.Teleport t) {
            j.field("type", "teleport");
            j.key("pos").beginArray().f64(t.x()).f64(t.y()).f64(t.z()).endArray();
            j.fieldF32("yaw", t.yaw()).fieldF32("pitch", t.pitch());
            if (t.flags() != 0) {
                j.field("flags", t.flags());
            }
        } else if (e instanceof Scenario.SpeedAttribute sa) {
            j.field("type", "speed_attribute").fieldF64("base", sa.base());
            j.key("modifiers").beginArray();
            for (Scenario.Modifier m : sa.modifiers()) {
                j.beginArray().value(m.uuid().toString()).f64(m.amount()).value(m.operation()).endArray();
            }
            j.endArray();
        } else if (e instanceof Scenario.Effects fx) {
            j.field("type", "effects");
            j.key("effects").beginArray();
            for (int[] f : fx.effects()) {
                j.beginArray().value(f[0]).value(f[1]).endArray();
            }
            j.endArray();
        } else if (e instanceof Scenario.Abilities a) {
            j.field("type", "abilities").field("invulnerable", a.invulnerable()).field("flying", a.flying())
                    .field("allow_flying", a.allowFlying()).field("creative", a.creative())
                    .fieldF32("fly_speed", a.flySpeed()).fieldF32("walk_speed", a.walkSpeed());
        } else if (e instanceof Scenario.VersionEvent ve) {
            if (!Pistons.event(j, ve) && !Ext.event(j, ve) && !Combat.event(j, ve)) {
                Ents.event(j, ve);
            }
        }
        j.endObject();
    }

    static void state(Json j, ClientPlayerEntity p) {
        j.beginObject();
        j.key("pos").beginArray().f64(p.getX()).f64(p.getY()).f64(p.getZ()).endArray();
        Box bb = p.getBoundingBox();
        j.key("bb").beginArray().f64(bb.minX).f64(bb.minY).f64(bb.minZ).f64(bb.maxX).f64(bb.maxY).f64(bb.maxZ).endArray();
        Vec3d v = p.getVelocity();
        j.key("vel").beginArray().f64(v.x).f64(v.y).f64(v.z).endArray();
        j.fieldF32("yaw", p.yaw);
        j.fieldF32("pitch", p.pitch);
        j.field("on_ground", p.isOnGround());
        j.field("horizontal_collision", p.horizontalCollision);
        j.field("vertical_collision", p.verticalCollision);
        j.field("velocity_modified", p.velocityModified);
        j.fieldF32("fall_distance", p.fallDistance);
        Vec3d mm = (Vec3d) Reflect.get(Entity.class, p, "movementMultiplier");
        j.key("movement_multiplier").beginArray().f64(mm.x).f64(mm.y).f64(mm.z).endArray();
        j.field("pose", p.getPose().name().toLowerCase());
        j.fieldF32("width", p.getWidth());
        j.fieldF32("height", p.getHeight());
        j.fieldF32("eye_height", p.getStandingEyeHeight());
        j.field("touching_water", p.isTouchingWater());
        j.field("submerged_in_water", p.isSubmergedInWater());
        Object tag = Reflect.get(Entity.class, p, "field_25599");
        j.field("submerged_fluid", tag == null ? null : tag == FluidTags.WATER ? "water" : tag == FluidTags.LAVA ? "lava" : "other");
        j.fieldF64("water_height", p.getFluidHeight(FluidTags.WATER));
        j.fieldF64("lava_height", p.getFluidHeight(FluidTags.LAVA));
        j.field("in_lava", p.isInLava());
        j.field("first_update", Reflect.getBoolean(Entity.class, p, "firstUpdate"));
        j.field("climbing", p.isClimbing());
        j.field("swimming", p.isSwimming());
        j.field("sprinting", p.isSprinting());
        j.field("sneaking", p.isSneaking());
        j.field("in_sneaking_pose", p.isInSneakingPose());
        j.field("fall_flying", p.isFallFlying());
        j.field("using_item", p.isUsingItem());
        j.field("no_clip", p.noClip);
        j.fieldF32("step_height", p.stepHeight);

        PlayerAbilities ab = p.abilities;
        j.field("flying", ab.flying);
        j.field("allow_flying", ab.allowFlying);
        j.field("creative", ab.creativeMode);
        j.field("invulnerable", ab.invulnerable);
        j.fieldF32("fly_speed", ab.getFlySpeed());
        j.fieldF32("walk_speed", ab.getWalkSpeed());

        j.field("jump_cooldown", Reflect.getInt(LivingEntity.class, p, "jumpingCooldown"));
        j.field("jumping", Reflect.getBoolean(LivingEntity.class, p, "jumping"));
        j.fieldF32("forward_speed", p.forwardSpeed);
        j.fieldF32("sideways_speed", p.sidewaysSpeed);
        j.fieldF32("upward_speed", p.upwardSpeed);
        j.fieldF32("flying_speed", p.flyingSpeed);
        j.fieldF32("movement_speed", Reflect.getFloat(LivingEntity.class, p, "movementSpeed"));
        j.fieldF64("movement_speed_attr", p.getAttributeInstance(EntityAttributes.GENERIC_MOVEMENT_SPEED).getValue());
        Object lastBlockPos = Reflect.get(LivingEntity.class, p, "lastBlockPos");
        j.field("last_block_pos", lastBlockPos == null ? null : lastBlockPos.toString());

        j.field("fly_toggle_timer", Reflect.getInt(PlayerEntity.class, p, "abilityResyncCountdown"));
        j.field("sprint_toggle_timer", Reflect.getInt(ClientPlayerEntity.class, p, "ticksLeftToDoubleTapSprint"));
        j.field("ticks_since_sprinting_changed", p.ticksSinceSprintingChanged);
        j.field("auto_jump_enabled", Reflect.getBoolean(ClientPlayerEntity.class, p, "autoJumpEnabled"));
        j.field("ticks_to_next_autojump", Reflect.getInt(ClientPlayerEntity.class, p, "ticksToNextAutojump"));
        j.field("food_level", p.getHungerManager().getFoodLevel());
        j.field("age", p.age);

        j.key("input").beginObject();
        j.fieldF32("forward", p.input.movementForward);
        j.fieldF32("sideways", p.input.movementSideways);
        j.field("jump", p.input.jumping);
        j.field("sneak", p.input.sneaking);
        j.field("pressing_forward", p.input.pressingForward);
        j.field("pressing_back", p.input.pressingBack);
        j.field("pressing_left", p.input.pressingLeft);
        j.field("pressing_right", p.input.pressingRight);
        j.endObject();

        j.key("sent").beginObject();
        j.key("pos").beginArray()
                .f64(Reflect.getDouble(ClientPlayerEntity.class, p, "lastX"))
                .f64(Reflect.getDouble(ClientPlayerEntity.class, p, "lastBaseY"))
                .f64(Reflect.getDouble(ClientPlayerEntity.class, p, "lastZ")).endArray();
        j.fieldF32("yaw", Reflect.getFloat(ClientPlayerEntity.class, p, "lastYaw"));
        j.fieldF32("pitch", Reflect.getFloat(ClientPlayerEntity.class, p, "lastPitch"));
        j.field("on_ground", Reflect.getBoolean(ClientPlayerEntity.class, p, "lastOnGround"));
        j.field("sprinting", Reflect.getBoolean(ClientPlayerEntity.class, p, "lastSprinting"));
        j.field("sneaking", Reflect.getBoolean(ClientPlayerEntity.class, p, "lastSneaking"));
        j.field("ticks_since_pos", Reflect.getInt(ClientPlayerEntity.class, p, "ticksSinceLastPositionPacketSent"));
        j.endObject();
        j.endObject();
    }

    /** Packet names follow minecraft-data's 1.16.2 play.toServer names. */
    static void packet(Json j, Packet<?> pk) {
        j.beginObject();
        if (pk instanceof PlayerMoveC2SPacket m) {
            boolean pos = Reflect.getBoolean(PlayerMoveC2SPacket.class, m, "changePosition");
            boolean look = Reflect.getBoolean(PlayerMoveC2SPacket.class, m, "changeLook");
            j.field("name", pos ? (look ? "position_look" : "position") : (look ? "look" : "flying"));
            if (pos) {
                j.key("pos").beginArray().f64(m.getX(0)).f64(m.getY(0)).f64(m.getZ(0)).endArray();
            }
            if (look) {
                j.fieldF32("yaw", m.getYaw(0)).fieldF32("pitch", m.getPitch(0));
            }
            j.field("on_ground", m.isOnGround());
        } else if (pk instanceof ClientCommandC2SPacket c) {
            j.field("name", "entity_action");
            j.field("action", c.getMode().ordinal());
            j.field("action_name", c.getMode().name().toLowerCase());
            if (c.getMode() == ClientCommandC2SPacket.Mode.START_RIDING_JUMP) {
                j.field("jump_boost", c.getMountJumpHeight());
            }
        } else if (pk instanceof UpdatePlayerAbilitiesC2SPacket a) {
            j.field("name", "abilities").field("flying", a.isFlying());
        } else if (pk instanceof TeleportConfirmC2SPacket t) {
            j.field("name", "teleport_confirm").field("teleport_id", t.getTeleportId());
        } else if (pk instanceof PlayerInteractItemC2SPacket u) {
            j.field("name", "use_item").field("hand", u.getHand().ordinal());
        } else if (pk instanceof PlayerActionC2SPacket d) {
            j.field("name", "block_dig");
            j.field("status", d.getAction().ordinal());
            j.field("status_name", d.getAction().name().toLowerCase());
        } else if (pk instanceof net.minecraft.network.packet.c2s.play.PlayerInputC2SPacket in) {
            j.field("name", "steer_vehicle").fieldF32("sideways", in.getSideways()).fieldF32("forward", in.getForward())
                    .field("jump", in.isJumping()).field("sneak", in.isSneaking());
        } else if (pk instanceof net.minecraft.network.packet.c2s.play.VehicleMoveC2SPacket vm) {
            j.field("name", "vehicle_move");
            j.key("pos").beginArray().f64(vm.getX()).f64(vm.getY()).f64(vm.getZ()).endArray();
            j.fieldF32("yaw", vm.getYaw()).fieldF32("pitch", vm.getPitch());
        } else if (pk instanceof net.minecraft.network.packet.c2s.play.BoatPaddleStateC2SPacket bp) {
            j.field("name", "steer_boat").field("left", Reflect.getBoolean(net.minecraft.network.packet.c2s.play.BoatPaddleStateC2SPacket.class, bp, "leftPaddling"))
                    .field("right", Reflect.getBoolean(net.minecraft.network.packet.c2s.play.BoatPaddleStateC2SPacket.class, bp, "rightPaddling"));
        } else if (pk instanceof UpdateSelectedSlotC2SPacket s) {
            j.field("name", "held_item_slot").field("slot", s.getSelectedSlot());
        } else {
            j.field("name", "other");
            j.field("class", pk.getClass().getName());
        }
        j.endObject();
    }
}
