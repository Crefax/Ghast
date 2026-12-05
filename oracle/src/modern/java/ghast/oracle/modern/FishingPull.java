package ghast.oracle.modern;

import ghast.oracle.Scenario;
import io.netty.buffer.ByteBufUtil;
import net.minecraft.network.RegistryFriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.Packet;
import net.minecraft.network.protocol.game.ClientboundAddEntityPacket;
import net.minecraft.network.protocol.game.ClientboundEntityEventPacket;
import net.minecraft.network.protocol.game.ClientboundPlayerInfoUpdatePacket;
import net.minecraft.network.protocol.game.ClientboundSetEntityDataPacket;
import net.minecraft.world.phys.Vec3;

import java.util.ArrayList;
import java.util.EnumSet;
import java.util.List;
import java.util.UUID;
import java.util.function.Consumer;

/**
 * Entity event 31 of a fishing hook hooked to our player (golden {@code fishing_pull.jsonl.gz},
 * every modern version): {@code FishingHook.handleEntityEvent} → {@code pullEntity} adds a tenth of
 * the way from the hook to its owner to our motion. In the {@link HeldDig} world and format: player
 * 100 ("angler") six blocks ahead, its hook 101 spawned on us at tick 2 with {@code DATA_HOOKED_ENTITY}
 * naming our player (or the angler itself: no pull), the events at the given ticks; our keys
 * (nothing, forward, sneak) from tick 2.
 */
final class FishingPull {
    private FishingPull() {}

    private static final int OWNER = 100, HOOK = 101;
    private static final UUID OWNER_UUID = new UUID(0x706c6179L, OWNER);
    private static final UUID HOOK_UUID = new UUID(0x656e74L, HOOK);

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

    private static HeldDig.Wire ownerInfo() {
        EnumSet<ClientboundPlayerInfoUpdatePacket.Action> actions = EnumSet.of(ClientboundPlayerInfoUpdatePacket.Action.ADD_PLAYER,
                ClientboundPlayerInfoUpdatePacket.Action.UPDATE_GAME_MODE, ClientboundPlayerInfoUpdatePacket.Action.UPDATE_LISTED);
        return packet(ClientboundPlayerInfoUpdatePacket.STREAM_CODEC, b -> {
            b.writeEnumSet(actions, ClientboundPlayerInfoUpdatePacket.Action.class);
            b.writeVarInt(1);
            b.writeUUID(OWNER_UUID);
            b.writeUtf("angler", 16);
            b.writeVarInt(0);
            b.writeVarInt(0);
            b.writeBoolean(true);
        });
    }

    private static HeldDig.Wire spawn(int id, UUID uuid, String type, double x, double y, double z, int data, float yaw) {
        ClientboundAddEntityPacket p = new ClientboundAddEntityPacket(id, uuid, x, y, z, 0.0F, yaw, Reg.entity(type), data, Vec3.ZERO, yaw);
        return packet(ClientboundAddEntityPacket.STREAM_CODEC, b -> ClientboundAddEntityPacket.STREAM_CODEC.encode(b, p));
    }

    /** {@code DATA_HOOKED_ENTITY} (entity data 8, an int: the hooked entity's id + 1). */
    private static HeldDig.Wire hooked(int hooked) {
        return packet(ClientboundSetEntityDataPacket.STREAM_CODEC, b -> {
            b.writeVarInt(HOOK);
            b.writeByte(8);
            b.writeVarInt(1);
            b.writeVarInt(hooked + 1);
            b.writeByte(0xff);
        });
    }

    private static HeldDig.Wire event(int id, int status) {
        return packet(ClientboundEntityEventPacket.STREAM_CODEC, b -> {
            b.writeInt(id);
            b.writeByte(status);
        });
    }

    private static Scenario pull(String name, int keys, int hookedId, int... statusTicks) {
        HeldDig.Case c = new HeldDig.Case(name, null, null, null);
        c.ev(ownerInfo()).ev(spawn(OWNER, OWNER_UUID, "player", 0.5, 64.0, 6.5, 0, 180.0F)).idle(2, HeldDig.SKY);
        c.ev(spawn(HOOK, HOOK_UUID, "fishing_bobber", 0.5, 65.2, 1.5, OWNER, 0.0F)).ev(hooked(hookedId));
        for (int i = 2; i < 30; i++) {
            for (int t : statusTicks) {
                if (t == i) {
                    c.ev(event(HOOK, 31));
                }
            }
            c.run(1, keys, HeldDig.SKY, null);
        }
        return c.sc;
    }

    static List<Scenario> cases() {
        List<Scenario> out = new ArrayList<>();
        out.add(pull("pull_standing", 0, Harness.PLAYER_ENTITY_ID, 6, 14));
        out.add(pull("pull_walking", Scenario.FORWARD, Harness.PLAYER_ENTITY_ID, 8));
        out.add(pull("pull_sneaking", Scenario.SNEAK, Harness.PLAYER_ENTITY_ID, 8));
        out.add(pull("pull_other_hooked", 0, OWNER, 8));
        return out;
    }

    static void lines(Consumer<String> sink) {
        HeldDig.prepare();
        for (Scenario sc : cases()) {
            HeldDig.run(sc, sink);
        }
    }
}
