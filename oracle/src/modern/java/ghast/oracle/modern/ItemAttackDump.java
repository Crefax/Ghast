package ghast.oracle.modern;

import ghast.oracle.Json;
import io.netty.buffer.ByteBufUtil;
import io.netty.buffer.Unpooled;
import net.minecraft.core.Holder;
import net.minecraft.core.component.DataComponentPatch;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.RegistryFriendlyByteBuf;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.entity.EquipmentSlotGroup;
import net.minecraft.world.entity.ai.attributes.Attribute;
import net.minecraft.world.entity.ai.attributes.AttributeInstance;
import net.minecraft.world.entity.ai.attributes.AttributeModifier;
import net.minecraft.world.entity.ai.attributes.Attributes;
import net.minecraft.world.entity.player.Player;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.component.AttackRange;
import net.minecraft.world.item.component.ItemAttributeModifiers;

import java.util.ArrayList;
import java.util.List;
import java.util.function.Consumer;

/**
 * {@code item_attacks.jsonl.gz} (26.x): what a stack held in the main hand does to the player's attack
 * attributes, as a server applies it, and the attack components the client reads on a left click.
 *
 * <p>First line {@code {"type":"base"}}: the base values of the real player's {@code attack_damage} /
 * {@code attack_speed} instances. Then per item of the registry (its default stack) a line
 * {@code "type":"item"} with every modifier {@code ItemStack.forEachModifier(MAINHAND)} hands out
 * (attribute id, operation id, amount, modifier id, in that order), the attribute values after they
 * were added to the player's instances as transient modifiers (and removed again before the next),
 * {@code delay}: the client's {@code Player.getCurrentItemAttackStrengthDelay} with them, and the
 * stack's {@code attack_range} (six floats or null), {@code minimum_attack_charge} (0 when absent) and
 * {@code piercing} ({@code piercing_weapon} present). Then {@code "type":"stack"} lines: stacks with a
 * component patch (wire bytes, {@code ItemStack.OPTIONAL_STREAM_CODEC}) and the same fields: custom
 * {@code attribute_modifiers} in several slot groups and operations, removed ones, and spears with
 * patched attack components. The codegen keeps the base and per-item additive sums (as the legacy
 * versions); the stack lines prove {@code Stack::attack} on patches.
 *
 * <p>Real: the item components, {@code forEachModifier}, the player's attribute instances and their
 * value computation. Faked: the movement harness's world around the player.
 */
final class ItemAttackDump {
    private ItemAttackDump() {}

    static void lines(Consumer<String> sink) {
        Harness.Run run = new Harness.Run(new ghast.oracle.Scenario("item_attacks").spawn(0.5, 100, 0.5, 0, 0));
        Player player = run.player;
        AttributeInstance damage = player.getAttribute(Attributes.ATTACK_DAMAGE);
        AttributeInstance speed = player.getAttribute(Attributes.ATTACK_SPEED);
        sink.accept(new Json().beginObject().field("type", "base").fieldF64("attack_damage", damage.getBaseValue())
                .fieldF64("attack_speed", speed.getBaseValue()).endObject().toString());
        for (Item item : BuiltInRegistries.ITEM) {
            Json j = new Json().beginObject().field("type", "item").field("id", BuiltInRegistries.ITEM.getId(item));
            j.field("name", BuiltInRegistries.ITEM.getKey(item).toString());
            sink.accept(fields(j, player, new ItemStack(item)).endObject().toString());
        }
        for (ItemStack st : patched()) {
            RegistryFriendlyByteBuf b = new RegistryFriendlyByteBuf(Unpooled.buffer(), Harness.listener.registryAccess());
            ItemStack.OPTIONAL_STREAM_CODEC.encode(b, st);
            byte[] wire = new byte[b.readableBytes()];
            b.readBytes(wire);
            Json j = new Json().beginObject().field("type", "stack").field("name", BuiltInRegistries.ITEM.getKey(st.getItem()).toString());
            j.field("wire", ByteBufUtil.hexDump(wire));
            sink.accept(fields(j, player, st).endObject().toString());
        }
        Harness.releaseKeys();
    }

    private static Json fields(Json j, Player player, ItemStack stack) {
        AttributeInstance damage = player.getAttribute(Attributes.ATTACK_DAMAGE);
        AttributeInstance speed = player.getAttribute(Attributes.ATTACK_SPEED);
        List<Object[]> mods = new ArrayList<>();
        stack.forEachModifier(EquipmentSlot.MAINHAND, (Holder<Attribute> a, AttributeModifier m) -> mods.add(new Object[] {a, m}));
        j.key("modifiers").beginArray();
        for (Object[] e : mods) {
            @SuppressWarnings("unchecked")
            Holder<Attribute> a = (Holder<Attribute>) e[0];
            AttributeModifier m = (AttributeModifier) e[1];
            j.beginObject().field("attribute", a.unwrapKey().orElseThrow().identifier().toString()).field("op", m.operation().id())
                    .fieldF64("amount", m.amount()).field("id", m.id().toString()).endObject();
        }
        j.endArray();
        List<Object[]> applied = new ArrayList<>();
        for (Object[] e : mods) {
            @SuppressWarnings("unchecked")
            AttributeInstance inst = player.getAttribute((Holder<Attribute>) e[0]);
            AttributeModifier m = (AttributeModifier) e[1];
            if (inst != null) {
                inst.removeModifier(m.id());
                inst.addTransientModifier(m);
                applied.add(new Object[] {inst, m});
            }
        }
        j.fieldF64("attack_damage", damage.getValue());
        j.fieldF64("attack_speed", speed.getValue());
        j.fieldF32("delay", player.getCurrentItemAttackStrengthDelay());
        for (Object[] e : applied) {
            ((AttributeInstance) e[0]).removeModifier(((AttributeModifier) e[1]).id());
        }
        if (damage.getValue() != damage.getBaseValue() || speed.getValue() != speed.getBaseValue()) {
            throw new IllegalStateException("modifiers of " + stack + " not removed");
        }
        AttackRange r = stack.get(DataComponents.ATTACK_RANGE);
        if (r == null) {
            j.key("attack_range").raw("null");
        } else {
            j.key("attack_range").beginArray().f32(r.minReach()).f32(r.maxReach()).f32(r.minCreativeReach()).f32(r.maxCreativeReach())
                    .f32(r.hitboxMargin()).f32(r.mobFactor()).endArray();
        }
        j.fieldF32("minimum_attack_charge", stack.getOrDefault(DataComponents.MINIMUM_ATTACK_CHARGE, 0.0F));
        j.field("piercing", stack.has(DataComponents.PIERCING_WEAPON));
        return j;
    }

    private static AttributeModifier mod(String id, double amount, AttributeModifier.Operation op) {
        return new AttributeModifier(Identifier.fromNamespaceAndPath("test", id), amount, op);
    }

    private static ItemStack with(String item, ItemAttributeModifiers mods) {
        return new ItemStack(BuiltInRegistries.ITEM.wrapAsHolder(Reg.item(item)), 1,
                DataComponentPatch.builder().set(DataComponents.ATTRIBUTE_MODIFIERS, mods).build());
    }

    /** Stacks with a component patch the attack attributes or components read. */
    static List<ItemStack> patched() {
        AttributeModifier.Operation add = AttributeModifier.Operation.ADD_VALUE;
        List<ItemStack> out = new ArrayList<>();
        // A sword with its own list: one damage and one speed modifier for the main hand.
        out.add(with("diamond_sword", ItemAttributeModifiers.builder()
                .add(Attributes.ATTACK_DAMAGE, mod("dmg", 11.5, add), EquipmentSlotGroup.MAINHAND)
                .add(Attributes.ATTACK_SPEED, mod("spd", -1.25, add), EquipmentSlotGroup.MAINHAND).build()));
        // Slot groups: hand and any apply to the main hand, off hand and armor slots do not.
        out.add(with("stick", ItemAttributeModifiers.builder()
                .add(Attributes.ATTACK_DAMAGE, mod("dmg", 3.0, add), EquipmentSlotGroup.HAND)
                .add(Attributes.ATTACK_SPEED, mod("spd", 0.75, add), EquipmentSlotGroup.ANY)
                .add(Attributes.ATTACK_KNOCKBACK, mod("kb", 1.0, add), EquipmentSlotGroup.MAINHAND).build()));
        out.add(with("stone", ItemAttributeModifiers.builder()
                .add(Attributes.ATTACK_DAMAGE, mod("dmg", 3.0, add), EquipmentSlotGroup.OFFHAND)
                .add(Attributes.ATTACK_SPEED, mod("spd", -2.0, add), EquipmentSlotGroup.HEAD).build()));
        // An empty list replaces the item's own modifiers; a removed component too.
        out.add(with("iron_axe", ItemAttributeModifiers.EMPTY));
        out.add(new ItemStack(BuiltInRegistries.ITEM.wrapAsHolder(Reg.item("netherite_sword")), 1,
                DataComponentPatch.builder().remove(DataComponents.ATTRIBUTE_MODIFIERS).build()));
        // Only speed: the damage is the base value.
        out.add(with("golden_hoe", ItemAttributeModifiers.builder()
                .add(Attributes.ATTACK_SPEED, mod("spd", 12.0, add), EquipmentSlotGroup.MAINHAND).build()));
        // A multiplying modifier (not an additive sum).
        out.add(with("wooden_sword", ItemAttributeModifiers.builder()
                .add(Attributes.ATTACK_DAMAGE, mod("dmg", 0.5, AttributeModifier.Operation.ADD_MULTIPLIED_BASE), EquipmentSlotGroup.MAINHAND)
                .build()));
        // Two additive modifiers on one attribute.
        out.add(with("wooden_sword", ItemAttributeModifiers.builder()
                .add(Attributes.ATTACK_DAMAGE, mod("a", 1.5, add), EquipmentSlotGroup.MAINHAND)
                .add(Attributes.ATTACK_DAMAGE, mod("b", 2.25, add), EquipmentSlotGroup.MAINHAND).build()));
        // Spears with patched attack components, and a sword given them.
        out.add(new ItemStack(BuiltInRegistries.ITEM.wrapAsHolder(Reg.item("iron_spear")), 1, DataComponentPatch.builder()
                .set(DataComponents.ATTACK_RANGE, new AttackRange(1.0F, 6.0F, 0.5F, 8.0F, 0.25F, 1.0F))
                .set(DataComponents.MINIMUM_ATTACK_CHARGE, 0.5F).build()));
        out.add(new ItemStack(BuiltInRegistries.ITEM.wrapAsHolder(Reg.item("wooden_spear")), 1, DataComponentPatch.builder()
                .remove(DataComponents.ATTACK_RANGE).remove(DataComponents.PIERCING_WEAPON).remove(DataComponents.MINIMUM_ATTACK_CHARGE)
                .build()));
        out.add(new ItemStack(BuiltInRegistries.ITEM.wrapAsHolder(Reg.item("iron_sword")), 1, DataComponentPatch.builder()
                .set(DataComponents.ATTACK_RANGE, new AttackRange(0.0F, 5.0F, 0.0F, 7.0F, 0.0F, 1.0F))
                .set(DataComponents.PIERCING_WEAPON, Reg.item("iron_spear").components().get(DataComponents.PIERCING_WEAPON))
                .set(DataComponents.MINIMUM_ATTACK_CHARGE, 0.9F).build()));
        return out;
    }
}
