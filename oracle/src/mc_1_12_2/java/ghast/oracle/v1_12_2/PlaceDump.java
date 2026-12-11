package ghast.oracle.v1_12_2;

import ghast.oracle.Rng;
import ghast.oracle.Scenario;
import io.netty.buffer.Unpooled;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.render.GameRenderer;
import net.minecraft.client.render.item.HeldItemRenderer;
import net.minecraft.entity.player.ClientPlayerEntity;
import net.minecraft.item.Item;
import net.minecraft.item.ItemStack;
import net.minecraft.network.Packet;
import net.minecraft.network.packet.c2s.play.PlayerInteractBlockC2SPacket;
import net.minecraft.util.PacketByteBuf;
import net.minecraft.util.hit.BlockHitResult;
import net.minecraft.util.math.BlockPos;
import net.minecraft.util.profiler.Profiler;
import net.minecraft.world.GameMode;

import java.io.IOException;
import java.io.UncheckedIOException;
import java.lang.reflect.Method;
import java.util.function.Consumer;

/**
 * 1.12.2 right clicks on blocks through the real client: {@code place.jsonl.gz}.
 *
 * <p>Per case a small world around the clicked block (the area x -4..4, y 63..69, z -2..6 is
 * rewritten, so nothing a case placed survives into the next: a stone floor at y 63, the clicked block at
 * (0, 64 or 65, 2) from a palette of full cubes, partial blocks, activated blocks and replaceable
 * plants, the block next to the clicked face air, a fluid, a replaceable plant or a solid block,
 * random blocks around it), the player at a random spot near it (sometimes so close that the
 * new block would overlap it) looking at a random point of a random face, sneaking or not, in a
 * random game mode, holding a random stack (block items of every kind, items that place blocks,
 * other items, nothing). Real: the crosshair ({@code GameRenderer.updateTargetedEntity}), the
 * use key ({@code MinecraftClient.doUse}: {@code onRightClick} with the block's {@code onUse},
 * {@code BlockItem.canPlaceItemBlock}, the item's {@code use} on the client world, the arm swing,
 * the emptied slot, the fallback {@code interactItem}). Faked: the game renderer and its held
 * item renderer are allocated (the use key only resets their equip progress), the particle
 * manager is silent.
 *
 * <p>First the facts lines {@code {"type":"item","id","block","class","meta":[getMeta(0..15)]}} of
 * every block item. Then per case: {@code {"case","mode","sneaking","pos":[x,y,z],"yaw","pitch","selected","held":hex,
 * "blocks":[[x,y,z,raw]...] (every non-air block of the area before), "target":{"type",
 * "pos","face","hit":[3 f64]}|null, "packets":[...], "changed":[[x,y,z,before,after]...],
 * "held_after":hex,"slot_after":hex}}}. Packets: {@code "p"} + the {@code block_place} body,
 * {@code "o:"} + any other packet's class, {@code ':'} and its body. After the {@code count} random
 * cases come {@code count / 4} focused ones (clicked blocks and held items from {@link #FOCUS_CLICKED} /
 * {@link #FOCUS_HELD} more often, a random food level, written as {@code "food"}).
 */
final class PlaceDump {
    private PlaceDump() {}

    static final int CASES = 4000;
    static final BlockPos BASE = new BlockPos(0, 64, 2);

    /** Clicked blocks: raw {@code id << 4 | meta}. */
    static final int[] CLICKED = {
        1 << 4, 2 << 4, 3 << 4, 4 << 4, 5 << 4, 5 << 4 | 2, 7 << 4, 12 << 4, 13 << 4, 17 << 4, 17 << 4 | 4,
        18 << 4, 20 << 4, 24 << 4, 35 << 4 | 14, 41 << 4, 45 << 4, 46 << 4, 48 << 4, 49 << 4, 80 << 4, 82 << 4,
        87 << 4, 89 << 4, 98 << 4, 112 << 4, 121 << 4, 155 << 4, 159 << 4 | 3, 172 << 4,
        // partial / special
        44 << 4, 44 << 4 | 8, 53 << 4, 53 << 4 | 4, 85 << 4, 101 << 4, 102 << 4, 78 << 4, 78 << 4 | 3, 31 << 4 | 1,
        32 << 4, 106 << 4 | 1, 50 << 4 | 5, 55 << 4, 60 << 4, 88 << 4, 118 << 4, 171 << 4, 70 << 4, 72 << 4,
        96 << 4, 154 << 4, 145 << 4, 120 << 4, 81 << 4, 39 << 4, 37 << 4,
        // activated
        54 << 4 | 2, 58 << 4, 61 << 4 | 2, 23 << 4, 25 << 4, 69 << 4 | 5, 77 << 4 | 1, 64 << 4, 107 << 4,
        84 << 4, 116 << 4, 117 << 4, 130 << 4 | 2, 138 << 4, 146 << 4 | 2, 154 << 4, 158 << 4, 26 << 4,
        93 << 4, 149 << 4, 92 << 4, 122 << 4,
        // fluids (the crosshair passes them)
        9 << 4, 11 << 4,
        // 1.9 - 1.12
        198 << 4 | 1, 201 << 4, 202 << 4, 205 << 4, 213 << 4, 216 << 4, 218 << 4, 219 << 4 | 1, 235 << 4,
        251 << 4 | 3, 252 << 4, 208 << 4, 255 << 4,
    };

    /** The block next to the clicked face. */
    static final int[] TARGET = {
        0, 0, 0, 0, 0, 0, 0, 0, 9 << 4, 8 << 4 | 3, 11 << 4, 10 << 4 | 2, 31 << 4 | 1, 32 << 4, 78 << 4, 78 << 4 | 5,
        106 << 4 | 4, 51 << 4, 1 << 4, 3 << 4, 20 << 4, 50 << 4 | 5, 55 << 4, 171 << 4, 175 << 4 | 2, 175 << 4 | 8,
    };

    /** Blocks around. */
    static final int[] AROUND = {1 << 4, 3 << 4, 5 << 4, 20 << 4, 44 << 4, 85 << 4, 18 << 4, 2 << 4, 12 << 4};

    /** Held items: block items of every kind, items that place blocks, other items. */
    static final int[] HELD = {
        1, 2, 3, 4, 5, 12, 13, 17, 20, 24, 35, 45, 46, 48, 49, 79, 80, 82, 87, 89, 98, 112, 121, 155, 159, 162,
        170, 172, 173, 162, 6, 18, 23, 25, 26, 27, 28, 29, 30, 31, 32, 33, 37, 38, 39, 40, 44, 50, 53, 54, 58, 61,
        65, 66, 67, 69, 70, 72, 76, 77, 78, 81, 85, 86, 91, 96, 101, 102, 106, 107, 108, 111, 114, 116, 120,
        126, 130, 131, 134, 138, 139, 143, 145, 146, 151, 154, 158, 167, 171, 175, 182,
        // items that place blocks or use the clicked block
        323, 324, 325, 326, 327, 330, 331, 332, 338, 354, 355, 356, 359, 361, 362, 372, 379, 380, 390, 397,
        404, 425, 427, 259, 351, 295, 391, 392, 260, 263, 280, 276, 383, 389, 321, 416, 328, 333,
        // 1.9 - 1.12
        198, 199, 200, 201, 202, 203, 205, 208, 210, 211, 213, 214, 215, 216, 218, 219, 225, 235, 240,
        251, 252, 255, 426, 435, 442, 444, 445,
    };

    /** The focused cases' clicked blocks: cake (the hunger decides), cauldrons (the held item). */
    static final int[] FOCUS_CLICKED = {
        92 << 4, 92 << 4 | 3, 92 << 4 | 6, 118 << 4, 118 << 4 | 1, 118 << 4 | 2, 118 << 4 | 3,
    };

    /** The focused cases' held items: what cake and cauldrons read. */
    static final int[] FOCUS_HELD = {326, 325, 374, 373, 425, 299, 354, 297, 1, 260, 35};

    private static GameRenderer renderer;
    private static Method doUse;

    static void cases(long seed, int count, Consumer<String> sink) {
        Scenario sc = new Scenario("place").spawn(0.5, 64, 0.5, 0, 0);
        sc.fill(-4, 63, -3, 4, 63, 7, 1, 0);
        Harness.Run run = new Harness.Run(sc);
        MinecraftClient c = MinecraftClient.getInstance();
        if (renderer == null) {
            renderer = Reflect.allocate(GameRenderer.class);
            Reflect.set(GameRenderer.class, renderer, "client", c);
            Reflect.set(GameRenderer.class, renderer, "firstPersonRenderer", Reflect.allocate(HeldItemRenderer.class));
            try {
                doUse = MinecraftClient.class.getDeclaredMethod("doUse");
                doUse.setAccessible(true);
            } catch (NoSuchMethodException e) {
                throw new IllegalStateException(e);
            }
        }
        if (c.profiler == null) {
            Reflect.set(MinecraftClient.class, c, "profiler", new Profiler());
        }
        // facts: per block item its block and `getMeta(damage)` for damage 0..15
        for (Object o : Item.REGISTRY) {
            Item item = (Item) o;
            if (item instanceof net.minecraft.item.BlockItem bi) {
                StringBuilder f = new StringBuilder("{\"type\":\"item\",\"id\":").append(Item.getRawId(item))
                        .append(",\"block\":").append(net.minecraft.block.Block.getIdByBlock(bi.getBlock()))
                        .append(",\"class\":\"").append(item.getClass().getSimpleName()).append("\",\"meta\":[");
                for (int d = 0; d < 16; d++) {
                    f.append(d > 0 ? "," : "").append(item.getMeta(d));
                }
                sink.accept(f.append("]}").toString());
            }
        }
        // facts: per item whether its class has its own use-on-block (`Item.use` with a position)
        for (Object o : Item.REGISTRY) {
            Item item = (Item) o;
            boolean own;
            try {
                own = item.getClass().getMethod("use", net.minecraft.entity.player.PlayerEntity.class,
                        net.minecraft.world.World.class, BlockPos.class, net.minecraft.util.Hand.class,
                        net.minecraft.util.math.Direction.class, float.class, float.class, float.class)
                        .getDeclaringClass() != Item.class;
            } catch (NoSuchMethodException e) {
                throw new IllegalStateException(e);
            }
            sink.accept("{\"type\":\"use\",\"id\":" + Item.getRawId(item) + ",\"class\":\"" + item.getClass().getSimpleName()
                    + "\",\"own\":" + own + "}");
        }
        for (int i = 0; i < count; i++) {
            sink.accept(one(run, c, new Rng(seed * 1_000_117L + i + 11), i, false));
        }
        // the focused cases, appended (the lines above stay as they were)
        for (int i = count; i < count + count / 4; i++) {
            sink.accept(one(run, c, new Rng(seed * 1_000_117L + i + 11), i, true));
        }
        run.player.getHungerManager().setFoodLevel(20);
        run.player.input.sneaking = false;
        run.player.inventory.field_15084.set(0, ItemStack.EMPTY);
        c.interactionManager.setGameMode(GameMode.SURVIVAL);
    }

    private static int pick(Rng r, int[] a) {
        return a[r.nextInt(a.length)];
    }

    private static String one(Harness.Run run, MinecraftClient c, Rng r, int index, boolean focus) {
        ClientPlayerEntity player = run.player;
        int food = focus ? r.nextInt(21) : 20;
        player.getHungerManager().setFoodLevel(food);
        // the area: stone floor, the rest air
        for (int x = -4; x <= 4; x++) {
            for (int z = -2; z <= 6; z++) {
                run.setRaw(x, 63, z, r.chance(0.1) ? pick(r, AROUND) : 1 << 4);
                for (int y = 63; y <= 69; y++) {
                    // no block entity of an earlier case survives either
                    run.world.removeBlockEntity(new BlockPos(x, y, z));
                }
                for (int y = 64; y <= 69; y++) {
                    run.setRaw(x, y, z, 0);
                }
            }
        }
        BlockPos pos = r.chance(0.6) ? BASE : BASE.up();
        int clicked = focus && r.chance(0.6) ? pick(r, FOCUS_CLICKED) : pick(r, CLICKED);
        run.setRaw(pos.getX(), pos.getY(), pos.getZ(), clicked);
        if (pos.getY() == 65) {
            run.setRaw(pos.getX(), 64, pos.getZ(), r.chance(0.7) ? 1 << 4 : pick(r, AROUND));
        }
        int face = r.nextInt(6);
        net.minecraft.util.math.Direction dir = net.minecraft.util.math.Direction.getById(face);
        BlockPos target = pos.offset(dir);
        if (target.getY() >= 64) {
            run.setRaw(target.getX(), target.getY(), target.getZ(), pick(r, TARGET));
        }
        for (int k = r.nextInt(6); k > 0; k--) {
            BlockPos q = target.add(r.nextInt(3) - 1, r.nextInt(3) - 1, r.nextInt(3) - 1);
            if (!q.equals(pos) && !q.equals(target) && q.getY() >= 64) {
                run.setRaw(q.getX(), q.getY(), q.getZ(), pick(r, AROUND));
            }
        }
        // game mode, sneaking, held stack
        double m = r.nextDouble();
        GameMode mode = m < 0.7 ? GameMode.SURVIVAL : m < 0.9 ? GameMode.CREATIVE
                : m < 0.95 ? GameMode.ADVENTURE : GameMode.SPECTATOR;
        c.interactionManager.setGameMode(mode);
        boolean sneaking = r.chance(0.2);
        player.input.sneaking = sneaking;
        ItemStack held = ItemStack.EMPTY;
        if (r.chance(0.92)) {
            Item item = Item.byRawId(focus && r.chance(0.6) ? pick(r, FOCUS_HELD) : pick(r, HELD));
            if (item != null) {
                int n = r.chance(0.3) ? 1 : r.range(1, Math.max(1, item.getMaxCount()));
                // items with subtypes: one of their creative-tab variants (others crash the client)
                int damage = 0;
                if (item.isUnbreakable()) {
                    net.minecraft.util.collection.DefaultedList<ItemStack> variants = net.minecraft.util.collection.DefaultedList.of();
                    item.appendToItemGroup(net.minecraft.item.itemgroup.ItemGroup.SEARCH, variants);
                    if (!variants.isEmpty()) {
                        damage = variants.get(r.nextInt(variants.size())).getData();
                    }
                } else if (item.getMaxDamage() > 0 && r.chance(0.2)) {
                    damage = r.nextInt(item.getMaxDamage());
                }
                held = new ItemStack(item, n, damage);
            }
        }
        // no armor an earlier case equipped (the focused cases hold armor)
        for (int k = 0; k < player.inventory.field_15083.size(); k++) {
            player.inventory.field_15083.set(k, ItemStack.EMPTY);
        }
        player.inventory.selectedSlot = r.nextInt(9);
        player.inventory.field_15082.set(player.inventory.selectedSlot, held);
        // sometimes something in the off hand (its use follows a main hand that does nothing)
        player.inventory.field_15084.set(0, r.chance(0.15) ? new ItemStack(Item.byRawId(pick(r, HELD)), 1, 0) : ItemStack.EMPTY);
        // the player near the block, looking at a random point of a random face
        double px, py = 64.0, pz;
        if (r.chance(0.25)) {
            // next to the spot the block goes to (the own body in the way)
            px = target.getX() + 0.5 + (r.nextDouble() - 0.5) * 1.8;
            pz = target.getZ() + 0.5 + (r.nextDouble() - 0.5) * 1.8;
            py = r.chance(0.5) ? 64.0 : 64.0 + r.nextInt(2);
        } else {
            px = -1.5 + r.nextDouble() * 3.0;
            pz = -0.5 + r.nextDouble() * 1.5;
        }
        // keep the feet out of solid blocks: stand on the floor in an air column
        for (int y = (int) Math.floor(py); y <= (int) Math.floor(py) + 1; y++) {
            BlockPos q = new BlockPos(Math.floor(px), y, Math.floor(pz));
            if (!q.equals(pos) && !q.equals(target)) {
                run.setRaw(q.getX(), q.getY(), q.getZ(), 0);
            }
        }
        player.updatePosition(px, py, pz);
        player.onGround = true;
        double eyeY = py + player.getEyeHeight();
        net.minecraft.util.math.Direction lookFace = r.chance(0.7) ? dir : net.minecraft.util.math.Direction.getById(r.nextInt(6));
        double hx = pos.getX() + 0.5 + lookFace.getOffsetX() * 0.5 + (lookFace.getOffsetX() == 0 ? r.nextDouble() - 0.5 : 0) * 0.98;
        double hy = pos.getY() + 0.5 + lookFace.getOffsetY() * 0.5 + (lookFace.getOffsetY() == 0 ? r.nextDouble() - 0.5 : 0) * 0.98;
        double hz = pos.getZ() + 0.5 + lookFace.getOffsetZ() * 0.5 + (lookFace.getOffsetZ() == 0 ? r.nextDouble() - 0.5 : 0) * 0.98;
        double dx = hx - px, dy = hy - eyeY, dz = hz - pz;
        float yaw = (float) (Math.toDegrees(Math.atan2(dz, dx)) - 90.0);
        float pitch = (float) -Math.toDegrees(Math.atan2(dy, Math.sqrt(dx * dx + dz * dz)));
        player.yaw = yaw;
        player.pitch = pitch;
        player.prevYaw = yaw;
        player.prevPitch = pitch;
        player.headYaw = yaw;

        StringBuilder b = new StringBuilder(4096);
        b.append("{\"case\":").append(index).append(",\"mode\":\"").append(mode.getGameModeName()).append("\",\"sneaking\":").append(sneaking);
        b.append(",\"pos\":[").append(f64(px)).append(',').append(f64(py)).append(',').append(f64(pz)).append(']');
        b.append(",\"yaw\":").append(f32(yaw)).append(",\"pitch\":").append(f32(pitch));
        if (focus) {
            b.append(",\"food\":").append(food);
        }
        b.append(",\"selected\":").append(player.inventory.selectedSlot);
        b.append(",\"held\":\"").append(ClickDump.hex(held)).append('"');
        b.append(",\"offhand\":\"").append(ClickDump.hex(player.inventory.field_15084.get(0))).append('"');
        int[][] before = area(run);
        b.append(",\"blocks\":[");
        boolean first = true;
        for (int[] q : before) {
            if (q[3] != 0) {
                b.append(first ? "" : ",").append('[').append(q[0]).append(',').append(q[1]).append(',').append(q[2]).append(',').append(q[3]).append(']');
                first = false;
            }
        }
        b.append(']');

        Object was = c.gameRenderer;
        net.minecraft.client.particle.ParticleManager particles = c.particleManager;
        c.gameRenderer = renderer;
        c.particleManager = SilentParticleManager.get();
        CapturingNetworkHandler net = run.net;
        try {
            // what the client did before the click: the last tick's move queried the blocks
            // around the player's box (`Entity.move`, the on-ground gravity step), then the
            // frame's crosshair ray trace
            run.world.doesBoxCollide(player, player.getBoundingBox().stretch(0.0, -0.0784000015258789, 0.0));
            c.result = null;
            renderer.updateTargetedEntity(1.0F);
            BlockHitResult t = c.result;
            b.append(",\"target\":");
            if (t == null) {
                b.append("null");
            } else {
                b.append("{\"type\":\"").append(t.type.name()).append('"');
                if (t.type == BlockHitResult.Type.BLOCK) {
                    BlockPos tp = t.getBlockPos();
                    b.append(",\"pos\":[").append(tp.getX()).append(',').append(tp.getY()).append(',').append(tp.getZ())
                            .append("],\"face\":").append(t.direction.getId());
                }
                if (t.pos != null) {
                    b.append(",\"hit\":[").append(f64(t.pos.x)).append(',').append(f64(t.pos.y)).append(',').append(f64(t.pos.z)).append(']');
                }
                b.append('}');
            }
            // the selected slot as the server already has it (the slot sync of earlier ticks)
            call(c.interactionManager, "syncSelectedSlot");
            net.sent.clear();
            Reflect.setInt(MinecraftClient.class, c, "blockPlaceDelay", 0);
            if (t != null) {
                doUse.invoke(c);
            }
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        } finally {
            c.gameRenderer = (GameRenderer) was;
            c.particleManager = particles;
        }
        b.append(",\"packets\":[");
        for (int k = 0; k < net.sent.size(); k++) {
            Packet<?> p = net.sent.get(k);
            b.append(k > 0 ? "," : "").append('"');
            if (p instanceof PlayerInteractBlockC2SPacket q) {
                b.append('p').append(body(q));
            } else {
                // 1.12: the body too (the hand of a swing or an item use)
                b.append("o:").append(p.getClass().getSimpleName()).append(':').append(body(p));
            }
            b.append('"');
        }
        b.append(']');
        net.sent.clear();
        int[][] after = area(run);
        b.append(",\"changed\":[");
        first = true;
        for (int k = 0; k < before.length; k++) {
            if (before[k][3] != after[k][3]) {
                int[] q = after[k];
                b.append(first ? "" : ",").append('[').append(q[0]).append(',').append(q[1]).append(',').append(q[2]).append(',')
                        .append(before[k][3]).append(',').append(q[3]).append(']');
                first = false;
            }
        }
        b.append(']');
        b.append(",\"held_after\":\"").append(ClickDump.hex(held)).append('"');
        b.append(",\"slot_after\":\"").append(ClickDump.hex(player.inventory.field_15082.get(player.inventory.selectedSlot))).append('"');
        b.append(",\"offhand_after\":\"").append(ClickDump.hex(player.inventory.field_15084.get(0))).append("\"}");
        player.inventory.field_15082.set(player.inventory.selectedSlot, ItemStack.EMPTY);
        return b.toString();
    }

    /** Every position of the area with its raw state. */
    private static int[][] area(Harness.Run run) {
        int[][] out = new int[9 * 7 * 9][];
        int k = 0;
        for (int x = -4; x <= 4; x++) {
            for (int y = 63; y <= 69; y++) {
                for (int z = -2; z <= 6; z++) {
                    net.minecraft.block.BlockState s = run.world.getBlockState(new BlockPos(x, y, z));
                    int raw = net.minecraft.block.Block.getIdByBlock(s.getBlock()) << 4 | s.getBlock().getData(s);
                    out[k++] = new int[] {x, y, z, raw};
                }
            }
        }
        return out;
    }

    private static void call(Object target, String name) throws ReflectiveOperationException {
        Method m = target.getClass().getDeclaredMethod(name);
        m.setAccessible(true);
        m.invoke(target);
    }

    private static String body(Packet<?> p) {
        PacketByteBuf buf = new PacketByteBuf(Unpooled.buffer());
        try {
            p.write(buf);
        } catch (IOException e) {
            throw new UncheckedIOException(e);
        }
        StringBuilder s = new StringBuilder();
        while (buf.isReadable()) {
            int v = buf.readUnsignedByte();
            s.append(Character.forDigit(v >> 4, 16)).append(Character.forDigit(v & 15, 16));
        }
        return s.toString();
    }

    private static String f64(double d) {
        return "[" + d + ",\"" + Long.toHexString(Double.doubleToRawLongBits(d)) + "\"]";
    }

    private static String f32(float f) {
        return "[" + f + ",\"" + Integer.toHexString(Float.floatToRawIntBits(f)) + "\"]";
    }
}
