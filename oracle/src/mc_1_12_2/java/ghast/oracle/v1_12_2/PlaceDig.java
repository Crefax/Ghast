package ghast.oracle.v1_12_2;

import ghast.oracle.Scenario;
import io.netty.buffer.Unpooled;
import net.minecraft.block.Block;
import net.minecraft.network.packet.s2c.play.BlockUpdateS2CPacket;
import net.minecraft.network.packet.s2c.play.ConfirmGuiActionS2CPacket;
import net.minecraft.util.PacketByteBuf;
import net.minecraft.util.math.BlockPos;

import java.util.ArrayList;
import java.util.List;

import static ghast.oracle.Scenario.ATTACK;
import static ghast.oracle.Scenario.FORWARD;
import static ghast.oracle.Scenario.USE;

/**
 * A block placed with the use key and dug with the attack key right after (golden {@code
 * place_dig.jsonl.gz}): which packets the real 1.12.2 client writes between the placement and the
 * dig's start. The {@link Combat} machinery: the real key dispatch, crosshair and interaction manager;
 * server packets as wire bytes.
 *
 * <p>The player stands on a stone floor (the top at y 64) with dirt in the hand, looks at the floor and
 * clicks; the block appears under the crosshair and the attack button goes down {@code gap + 1} ticks
 * later. Varied: the gap (0 - 2 ticks), the player (still, turning, walking), the server's answer (the
 * block and slot updates before the next tick, three ticks late, or never), the place tick against the
 * client's 20-tick position packet (tick 21 when nothing moves), and what else may stand between.
 */
final class PlaceDig {
    private PlaceDig() {}

    private static final int DIRT = 3, HELD = 8, PLACE = 14;

    private enum Player { STILL, TURN, WALK }

    /** Ticks after the place tick at which the server's answer arrives; {@code NEVER}: it does not. */
    private static final int AT_ONCE = 1, LATE = 3, NEVER = -1;

    static List<Scenario> golden() {
        List<Scenario> out = new ArrayList<>();
        for (Player player : Player.values()) {
            for (int gap = 0; gap <= 2; gap++) {
                for (int answer : new int[] {AT_ONCE, LATE, NEVER}) {
                    out.add(one("place_dig_" + player.name().toLowerCase() + "_gap" + gap
                            + (answer == AT_ONCE ? "" : answer == LATE ? "_late" : "_unanswered"), player, PLACE, gap, answer));
                }
            }
        }
        // The position packet of the standing client is in tick 21: before the place, in its tick,
        // between place and dig, in the dig's tick, after it.
        for (int place = 18; place <= 22; place++) {
            for (int gap = 0; gap <= 2; gap++) {
                out.add(one("place_dig_still_at" + place + "_gap" + gap, Player.STILL, place, gap, AT_ONCE));
            }
        }
        // The server asks for a window confirmation before the tick of the dig: the reply stands between.
        Scenario confirm = one("place_dig_still_confirm", Player.STILL, PLACE, 0, AT_ONCE);
        event(confirm, PLACE + 1, confirm());
        out.add(confirm);
        // The use button stays down: its repeat delay (4 ticks) holds the next use back, not the dig.
        Scenario held = one("place_dig_still_use_held", Player.STILL, PLACE, 0, AT_ONCE);
        keys(held, PLACE + 1, PLACE + 10, USE);
        out.add(held);
        Scenario creative = one("place_dig_still_creative", Player.STILL, PLACE, 0, AT_ONCE);
        creative.gameMode = Scenario.GameMode.CREATIVE;
        out.add(creative);
        // Dug through (15 ticks and a few), then placed and dug again: the button released before the
        // second place, or down all the time (the 5 ticks after a break delay the held button's dig).
        for (boolean down : new boolean[] {false, true}) {
            Scenario again = one(down ? "place_dig_still_again_held" : "place_dig_still_again", Player.STILL, PLACE, 0, AT_ONCE);
            int second = PLACE + 19;
            if (!down) {
                clear(again, second - 1, second, ATTACK);
            }
            keys(again, second, second, USE);
            keys(again, second + 1, second + 12, ATTACK);
            out.add(again);
        }
        return out;
    }

    private static Scenario one(String name, Player player, int place, int gap, int answer) {
        Scenario sc = Combat.flat(name, 0.0F).desc("dirt placed in tick " + place + ", the attack button down "
                + (gap + 1) + " tick(s) later; the player: " + player.name().toLowerCase() + "; the server's answer: "
                + (answer == NEVER ? "none" : answer + " tick(s) after the place"));
        Combat.Setup s = Combat.setupOf(sc, "attack");
        Combat.hold(s, Combat.stack(DIRT, HELD, 0), null);
        int start = place + gap + 1;
        for (int t = 1; t <= start + 32; t++) {
            int keys = (player == Player.WALK ? FORWARD : 0) | (t == place ? USE : 0)
                    | (t >= start && t < start + 20 ? ATTACK : 0);
            float yaw = player == Player.TURN ? t * 0.45F : 0.0F;
            // The floor 2 blocks ahead; walking 3.5, so that the block stays under the crosshair.
            float pitch = player == Player.WALK ? 25.0F : 39.0F;
            sc.ticks.add(new Scenario.Tick(keys, yaw, pitch, List.of()));
        }
        if (answer != NEVER) {
            event(sc, place + answer, blockUpdate(0));
            event(sc, place + answer, blockUpdate(1));
            event(sc, place + answer, Combat.slot(36, Combat.stack(DIRT, HELD - 1, 0)));
        }
        return sc;
    }

    /**
     * The server's update of the clicked floor block ({@code up} 0) or of the placed block (1), both of
     * which it sends after a use: whatever the client has there (the server agrees with it).
     */
    private static Scenario.VersionEvent blockUpdate(int up) {
        return new Combat.Lazy(run -> {
            int z = 0;
            while (Block.getIdByBlock(run.world.getBlockState(new BlockPos(0, 64, z)).getBlock()) != DIRT) {
                if (++z > 24) {
                    throw new IllegalStateException("nothing was placed");
                }
            }
            PacketByteBuf b = new PacketByteBuf(Unpooled.buffer());
            b.writeBlockPos(new BlockPos(0, 63 + up, z));
            b.writeVarInt((up == 0 ? 1 : DIRT) << 4);
            return Combat.wire(new BlockUpdateS2CPacket(), b);
        });
    }

    /** A refused window click of window 0: the client confirms it at once. */
    private static Combat.Wire confirm() {
        PacketByteBuf b = new PacketByteBuf(Unpooled.buffer());
        b.writeByte(0).writeShort(-7);
        b.writeBoolean(false);
        return Combat.wire(new ConfirmGuiActionS2CPacket(), b);
    }

    // Scenario tick t is list index t - 1 (the record's tick 0 is the state after the setup).

    private static void event(Scenario sc, int t, Scenario.Event e) {
        Scenario.Tick old = sc.ticks.get(t - 1);
        List<Scenario.Event> events = new ArrayList<>(old.events());
        events.add(e);
        sc.ticks.set(t - 1, new Scenario.Tick(old.keys(), old.yaw(), old.pitch(), events));
    }

    private static void keys(Scenario sc, int from, int to, int keys) {
        for (int t = from; t <= to; t++) {
            Scenario.Tick old = sc.ticks.get(t - 1);
            sc.ticks.set(t - 1, new Scenario.Tick(old.keys() | keys, old.yaw(), old.pitch(), old.events()));
        }
    }

    private static void clear(Scenario sc, int from, int to, int keys) {
        for (int t = from; t <= to; t++) {
            Scenario.Tick old = sc.ticks.get(t - 1);
            sc.ticks.set(t - 1, new Scenario.Tick(old.keys() & ~keys, old.yaw(), old.pitch(), old.events()));
        }
    }
}
