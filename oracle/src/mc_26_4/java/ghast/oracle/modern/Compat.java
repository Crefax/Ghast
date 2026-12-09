package ghast.oracle.modern;

import net.minecraft.client.Camera;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.screens.social.PlayerSocialManager;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.multiplayer.ClientPacketListener;
import net.minecraft.client.multiplayer.LevelLoadTracker;
import net.minecraft.client.multiplayer.PlayerInfo;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.client.renderer.GameRenderer;
import net.minecraft.client.renderer.extract.LevelExtractor;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Holder;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.monster.cubemob.AbstractCubeMob;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.dimension.DimensionType;

/**
 * The 26.4 shim of the shared modern harness (same static methods as every version's
 * {@code Compat}). Started as a copy of the 26.3 shim; what 26.4 reshaped is marked "26.4" below
 * (client level without the debug flag and seed, explosion knockback as {@code add_entity_motion},
 * head rotation in the position sync, stepped paths that may start immediately, one fluid type with
 * a {@code source} property, the listener cookie's suggestion box, buffers with separate registry and
 * id providers, menu slots with a section). Carried over from the 26.2 shim (26.3 and 26.4 kept these shapes):
 * <ul>
 * <li>The client level reports block / section changes to a {@code LevelExtractor} (split from
 * {@code LevelRenderer}); the stand-in is an extractor.</li>
 * <li>The level-load tracker no longer polls the renderer: the extractor runs the listener's
 * {@code getPlayerCompiledSectionCallback} once the player's section is compiled (a frame between
 * ticks), which sets the tracker's {@code playerSectionReady} flag for good.</li>
 * <li>{@code GameRenderer.getMainCamera()} is {@code mainCamera()}; slimes / magma cubes (and the
 * new sulfur cube) share {@code AbstractCubeMob} in {@code monster.cubemob}; the social manager's
 * constructor takes friend services (it is allocated without it anyway).</li>
 * </ul>
 */
final class Compat {
    private Compat() {}

    /** Whether the player's section counts as compiled and visible (scenarios set when). */
    private static boolean compiled;

    static void installStubs(Minecraft client) {
        Reflect.set(Minecraft.class, client, "levelExtractor", NoLevelExtractor.create());
        Reflect.set(Minecraft.class, client, "playerSocialManager", NoSocialManager.create());
        Reflect.set(Minecraft.class, client, "itemModelResolver", NoItemModels.create());
        Reflect.set(Minecraft.class, client, "modelManager", NoModels.create());
        // ... and its tint (no tint sources: untinted).
        Reflect.set(Minecraft.class, client, "blockColors", new net.minecraft.client.color.block.BlockColors());
    }

    /** An allocated {@code Gui} whose {@code Hud} holds an allocated debug overlay (26.2 moved the overlay into the hud). */
    static void installGui(Minecraft client) {
        net.minecraft.client.gui.Gui gui = Reflect.allocate(net.minecraft.client.gui.Gui.class);
        net.minecraft.client.gui.Hud hud = Reflect.allocate(net.minecraft.client.gui.Hud.class);
        Reflect.set(net.minecraft.client.gui.Hud.class, hud, "debugOverlay",
                Reflect.allocate(net.minecraft.client.gui.components.DebugScreenOverlay.class));
        Reflect.set(net.minecraft.client.gui.Gui.class, gui, "hud", hud);
        Reflect.set(Minecraft.class, client, "gui", gui);
    }

    /** The open screen, set without {@code setScreen}'s side effects (26.2: the screen lives in the {@code Gui}). */
    static void setScreen(Minecraft client, net.minecraft.client.gui.screens.Screen screen) {
        Reflect.set(net.minecraft.client.gui.Gui.class, client.gui, "screen", screen);
    }

    static Camera camera(GameRenderer renderer) {
        return renderer.mainCamera();
    }

    static ClientLevel newLevel(Minecraft client, ClientPacketListener listener, ClientLevel.ClientLevelData data,
            ResourceKey<Level> key, Holder<DimensionType> type, int loadDistance, int simulationDistance, int seaLevel) {
        // 26.4: no debug-world flag and no biome zoom seed.
        return new ClientLevel(listener, data, key, type, loadDistance, simulationDistance, client.levelExtractor, seaLevel);
    }

    /**
     * {@link #newLevel} whose {@code clipIncludingBorder} hands every result to {@link Projectiles#clip} (the
     * projectile dump reads the block hit an entity's own tick computed).
     */
    static ClientLevel newRecordingLevel(Minecraft client, ClientPacketListener listener, ClientLevel.ClientLevelData data,
            ResourceKey<Level> key, Holder<DimensionType> type, int loadDistance, int simulationDistance, int seaLevel) {
        return new ClientLevel(listener, data, key, type, loadDistance, simulationDistance, client.levelExtractor, seaLevel) {
            @Override
            public net.minecraft.world.phys.BlockHitResult clipIncludingBorder(net.minecraft.world.level.ClipContext c) {
                return Projectiles.clip(super.clipIncludingBorder(c));
            }
        };
    }

    static void startClientLoad(Minecraft client, LevelLoadTracker tracker, LocalPlayer player, ClientLevel level) {
        tracker.startClientLoad(player, level);
    }

    static void setSectionsCompiled(boolean value) {
        compiled = value;
    }

    /**
     * The frame before the tick: once the player's section is compiled, the extractor runs the
     * tracker's callback (only while the tracker waits for the player's chunk; it returns null
     * otherwise).
     */
    static void beforeLoadTick(ClientPacketListener listener, LevelLoadTracker tracker) {
        if (compiled) {
            Runnable callback = listener.getPlayerCompiledSectionCallback();
            if (callback != null) {
                callback.run();
            }
        }
    }

    static boolean setCubeSize(Entity e, int size) {
        if (e instanceof AbstractCubeMob s) {
            s.setSize(size, true);
            return true;
        }
        return false;
    }

    static boolean isCubeMob(Entity e) {
        return e instanceof AbstractCubeMob;
    }

    // ---- API seams that 26.3 reshaped (the 26.1 / 26.2 shims keep the old shapes) ----

    /**
     * 26.3 moved the player's packets out of {@code LocalPlayer.tick}: {@code Minecraft.tick} calls
     * {@code LocalPlayer.sendChanges} (input, vehicle / movement packets) after the level's entities
     * and block entities ticked, before the level tick (border, time).
     */
    static void afterBlockEntities(LocalPlayer player) {
        if (!player.isRemoved()) {
            player.sendChanges();
        }
    }

    /**
     * How the entity follows position packets. 26.3: every entity has a handler ({@code NO_OP}: -1
     * as for no handler before); the steps live in {@code AbstractInterpolationHandler}, and the
     * kind is recorded as well: {@code linear} (boats, minecarts, displays, ...) or {@code stepped}
     * (living entities: position paths with steps, length from the type's update interval).
     */
    static void interpolation(ghast.oracle.Json j, Entity e) {
        net.minecraft.world.entity.InterpolationHandler h = e.getInterpolation();
        if (h instanceof net.minecraft.world.entity.AbstractInterpolationHandler a) {
            j.field("interpolation", Reflect.getInt(net.minecraft.world.entity.AbstractInterpolationHandler.class, a, "interpolationSteps"));
            j.field("interpolation_kind", a instanceof net.minecraft.world.entity.SteppedInterpolationHandler ? "stepped" : "linear");
        } else {
            j.field("interpolation", -1);
        }
    }

    /**
     * {@code ClientboundMoveEntityPacket} bytes, 26.3 layout: Pos / PosRot carry a VarInt of
     * {@code onGround | stepCount << 1} and a {@code VecDelta} (here always linear: step count 0,
     * three shorts) before the rotation; Rot sends on-ground before the rotation.
     */
    static void writeMoveEntity(net.minecraft.network.FriendlyByteBuf b, int id, boolean pos, short xa, short ya, short za,
            boolean rot, byte yRot, byte xRot, boolean ground) {
        b.writeVarInt(id);
        if (pos) {
            b.writeVarInt(ground ? 1 : 0);
            b.writeShort(xa);
            b.writeShort(ya);
            b.writeShort(za);
        } else {
            b.writeBoolean(ground);
        }
        if (rot) {
            b.writeByte(yRot);
            b.writeByte(xRot);
        }
    }

    /** Extra entity-tracking cases (after the plain ones) whose moves / syncs may carry stepped paths. */
    static int steppedEntityCases() {
        return 16;
    }

    /**
     * Stepped {@code ClientboundMoveEntityPacket.Pos} / {@code PosRot}: varint
     * {@code on_ground | steps << 1}, then (26.4) the start-immediately flag, then per step varint ticks
     * and three short deltas ({@code VecDelta.write}); each {@code steps[i]} is {ticks, xa, ya, za}.
     */
    static void writeSteppedMove(net.minecraft.network.FriendlyByteBuf b, int id, int[][] steps, boolean startImmediately, boolean rot,
            byte yRot, byte xRot, boolean ground) {
        b.writeVarInt(id);
        b.writeVarInt((ground ? 1 : 0) | steps.length << 1);
        b.writeBoolean(startImmediately);
        for (int[] s : steps) {
            b.writeVarInt(s[0]);
            b.writeShort(s[1]);
            b.writeShort(s[2]);
            b.writeShort(s[3]);
        }
        if (rot) {
            b.writeByte(yRot);
            b.writeByte(xRot);
        }
    }

    /**
     * Position sync whose path is stepped (absolute step positions, ticks since the previous step).
     * 26.4: the path carries a start-immediately flag (a server sets it when the entity's velocity was
     * pushed, {@code Entity.needsSync}; the client then drops the interpolation in progress), and the
     * sync carries the head rotation.
     */
    static net.minecraft.network.protocol.game.ClientboundEntityPositionSyncPacket steppedPositionSyncPacket(int id,
            java.util.List<net.minecraft.world.phys.Vec3> positions, int[] ticks, boolean startImmediately, float yRot, float xRot,
            float yHeadRot, boolean onGround) {
        java.util.List<net.minecraft.world.entity.PositionStep> steps = new java.util.ArrayList<>(positions.size());
        for (int i = 0; i < positions.size(); i++) {
            steps.add(new net.minecraft.world.entity.PositionStep(positions.get(i), ticks[i]));
        }
        return new net.minecraft.network.protocol.game.ClientboundEntityPositionSyncPacket(id,
                net.minecraft.world.entity.PositionPath.stepped(steps, startImmediately), yRot, xRot, yHeadRot, onGround);
    }

    /** The drop key of {@code Minecraft.handleKeybinds} (control up): 26.3 {@code MultiPlayerGameMode.dropItem}. */
    static void dropKey(Minecraft client, LocalPlayer player) {
        client.gameMode.dropItem(player, false);
    }

    /** Nothing to set up for the held-dig cases (26.3 keeps the first-person hands state in the player). */
    static void beforeHeldDig(Minecraft client) {}

    /**
     * 26.3: {@code startDestroyBlock} now spawns breaking particles at the start, which reads the
     * outline's bounds and throws for an empty outline. Such a state can never be a player's hit
     * result, so the dig cases skip it.
     */
    static boolean diggable(BlockState state, net.minecraft.world.level.BlockGetter level, BlockPos pos) {
        return !state.getShape(level, pos).isEmpty();
    }

    /** The client simulates a boat's bubble column effect on entity events 71 / 72 (`AbstractBoat.handleEntityEvent` -> `handleBubbleColumnEffect`). */
    static boolean boatBubbleEvents() {
        return true;
    }

    /** Trade cases appended after {@code count} click cases: a tenth of the click cases on 26.3 ({@code MerchantResultSlot.mayPickup} asks whether the payment still pays the active offer since 26.3). */
    static int tradeCases(int count) {
        return count / 10;
    }

    /**
     * An explosion near the player, as a 26.4 server sends it: the knockback first, as an
     * {@code add_entity_motion} to the player ({@code ServerExplosion.hurtEntities}; the client adds it to
     * its motion through {@code lerpMotion}), then the explosion packet, which no longer carries a
     * knockback ({@code ServerLevel.explode}); sound and particle are optional now (a vanilla explosion
     * sends both).
     */
    static void explode(ClientPacketListener listener, int playerId, net.minecraft.world.phys.Vec3 center,
            float radius, net.minecraft.world.phys.Vec3 knockback, net.minecraft.core.particles.ParticleOptions particle,
            net.minecraft.core.Holder<net.minecraft.sounds.SoundEvent> sound) {
        listener.handleAddEntityMotion(Harness.roundTrip(net.minecraft.network.protocol.game.ClientboundAddEntityMotionPacket.STREAM_CODEC,
                new net.minecraft.network.protocol.game.ClientboundAddEntityMotionPacket(playerId, knockback)));
        listener.handleExplosion(Harness.roundTrip(net.minecraft.network.protocol.game.ClientboundExplodePacket.STREAM_CODEC,
                new net.minecraft.network.protocol.game.ClientboundExplodePacket(center, radius, 0,
                        java.util.Optional.of(particle), java.util.Optional.of(sound), net.minecraft.util.random.WeightedList.of())));
    }

    // ---- seams 26.4 reshaped ----

    /** 26.4: the cookie carries the server's suggestion box (none from a fresh login). */
    static net.minecraft.client.multiplayer.CommonListenerCookie cookie(LevelLoadTracker tracker,
            com.mojang.authlib.GameProfile profile, net.minecraft.core.RegistryAccess.Frozen registries) {
        return new net.minecraft.client.multiplayer.CommonListenerCookie(tracker, profile, null, registries,
                net.minecraft.world.flag.FeatureFlags.DEFAULT_FLAGS, "vanilla", null, null, java.util.Map.of(), null,
                java.util.Map.of(), null, java.util.Map.of(), false, net.minecraft.commands.SuggestionBox.EMPTY);
    }

    /**
     * The registries a registry-aware buffer was made with. 26.4 splits them into a holder provider and
     * an id provider; every harness buffer is made from one {@code RegistryAccess}, which is both.
     */
    static net.minecraft.core.RegistryAccess access(net.minecraft.network.RegistryFriendlyByteBuf buf) {
        return (net.minecraft.core.RegistryAccess) buf.registries();
    }

    /** The creative screen's destroy-item slot (26.4: slots name their section). */
    static net.minecraft.world.inventory.Slot destroyItemSlot(net.minecraft.world.Container container, int index, int x, int y) {
        return new net.minecraft.world.inventory.Slot(container, index, x, y, net.minecraft.world.inventory.Slot.Section.DESTROY_ITEM);
    }

    /**
     * Whether the fluid falls. 26.4: one fluid type per liquid with {@code source} and {@code level}
     * (1-8) properties; falling = not a source at level 8 ({@code FlowingFluid.isFalling}).
     */
    static boolean falling(net.minecraft.world.level.material.FluidState fluid) {
        return fluid.isFalling();
    }

    /**
     * 26.4: the position sync carries the head rotation (a server sends {@code getYHeadRot}); for a
     * living target half the syncs turn the head away from the body by up to 60 degrees.
     */
    static float syncHeadRot(ghast.oracle.Rng r, float yRot) {
        return r.chance(0.5) ? yRot : yRot + (float) (r.nextDouble() * 120.0 - 60.0);
    }

    /** 26.4: a stepped path may start immediately (a server sets it after a velocity push). */
    static boolean startImmediately(ghast.oracle.Rng r) {
        return r.chance(0.3);
    }

    /**
     * 26.4: an experience orb in lava jumps with {@code synchronizedRandom}, reseeded from the UUID's low bits
     * xor the game time ({@code Entity.setSynchronizedRandomSeed}), so client and server agree.
     */
    static boolean syncedOrbRandom() {
        return true;
    }

    /** 26.4: the item-slot mouse actions moved into the slot widgets ({@link #creativeSlotClicked} gives each none). */
    static void noItemSlotMouseActions(net.minecraft.client.gui.screens.inventory.AbstractContainerScreen<?> screen) {}

    /**
     * {@code CreativeModeInventoryScreen.slotClicked}. 26.4: the screen clicks a {@code SlotWidget} (null: outside),
     * which runs its slot's item mouse action first ({@code SlotWidget.clickSlot}); the widget here wraps the
     * slot with an action that matches nothing (bundles are not modelled, as before 26.4).
     */
    static void creativeSlotClicked(net.minecraft.client.gui.screens.inventory.CreativeModeInventoryScreen screen,
            net.minecraft.world.inventory.Slot slot, int slotId, int button, net.minecraft.world.inventory.ContainerInput input) {
        net.minecraft.client.gui.components.inventory.SlotWidget widget = null;
        if (slot != null) {
            widget = Reflect.allocate(net.minecraft.client.gui.components.inventory.SlotWidget.class);
            Reflect.set(net.minecraft.client.gui.components.inventory.SlotWidget.class, widget, "slot", slot);
            Reflect.set(net.minecraft.client.gui.components.inventory.SlotWidget.class, widget, "itemSlotMouseAction", NO_MOUSE_ACTION);
        }
        ClickDump.call(net.minecraft.client.gui.screens.inventory.CreativeModeInventoryScreen.class, screen, "slotClicked",
                new Class<?>[] {net.minecraft.client.gui.components.inventory.SlotWidget.class, int.class, int.class,
                        net.minecraft.world.inventory.ContainerInput.class},
                widget, slotId, button, input);
    }

    private static final net.minecraft.client.gui.ItemSlotMouseAction NO_MOUSE_ACTION = new net.minecraft.client.gui.ItemSlotMouseAction() {
        @Override
        public boolean matches(net.minecraft.world.inventory.Slot slot) {
            return false;
        }

        @Override
        public boolean onMouseScrolled(double x, double y, int slotIndex, net.minecraft.world.item.ItemStack stack) {
            return false;
        }

        @Override
        public void onStopHovering(net.minecraft.world.inventory.Slot slot) {}

        @Override
        public void onSlotClicked(net.minecraft.world.inventory.Slot slot, net.minecraft.world.inventory.ContainerInput input) {}
    };

    /** Each piston case starts with an empty probe (no record shows the previous case's last tick). */
    static boolean freshProbePerCase() {
        return true;
    }

    /**
     * Every dump tool runs on 26.4. The login and chat dumps of 26.1-26.3 live in src/modern_pre_26_4 (written
     * against the RSA login and the command tree 26.4 replaced); 26.4's own versions are in this shim.
     */
    static boolean ported(String tool) {
        return true;
    }

    /** Offline services (no profile keys); 26.3's authlib moved the key set out of the yggdrasil package. */
    static net.minecraft.server.Services offlineServices() {
        return new net.minecraft.server.Services(null, com.mojang.authlib.services.ServicesKeySet.EMPTY, null, null, null);
    }

    /** 26.3: the player owns an {@code ItemActivation} (the listener passes a new one, as here). */
    static LocalPlayer createPlayer(net.minecraft.client.multiplayer.MultiPlayerGameMode gameMode, ClientLevel level,
            net.minecraft.stats.StatsCounter stats, net.minecraft.client.ClientRecipeBook recipes) {
        return gameMode.createPlayer(level, stats, recipes, new net.minecraft.client.player.ItemActivation());
    }

    /** 26.3: the chunk data is a stream-codec record and the chunk cache takes it whole. */
    static net.minecraft.world.level.chunk.LevelChunk loadChunkData(ClientLevel level,
            net.minecraft.network.protocol.game.ClientboundLevelChunkPacketData data,
            net.minecraft.network.RegistryFriendlyByteBuf wire, int cx, int cz) {
        var codec = net.minecraft.network.protocol.game.ClientboundLevelChunkPacketData.STREAM_CODEC;
        codec.encode(wire, data);
        var decoded = codec.decode(wire);
        if (wire.readableBytes() != 0) {
            throw new IllegalStateException("unread chunk bytes");
        }
        return level.getChunkSource().replaceWithPacketData(cx, cz, decoded);
    }

    /**
     * The use-item step of {@code Minecraft.startUseItem} (miss hit result). 26.3: the swing takes the
     * held item's interact animation, swings only for a {@code PREDICTED} source (swinging sends no
     * packet any more), and a success marks the item used ({@code LocalPlayer.itemUsed}).
     */
    static boolean useItem(net.minecraft.client.multiplayer.MultiPlayerGameMode gameMode, LocalPlayer player,
            net.minecraft.world.InteractionHand hand, net.minecraft.world.item.ItemStack held) {
        net.minecraft.world.item.component.SwingAnimation animation = held.getInteractAnimation();
        if (gameMode.useItem(player, hand) instanceof net.minecraft.world.InteractionResult.Success success) {
            if (success.swingSource() == net.minecraft.world.InteractionResult.SwingSource.PREDICTED) {
                player.swing(hand, animation, false);
            }
            player.itemUsed(hand);
            return true;
        }
        return false;
    }

    static net.minecraft.network.protocol.game.ClientboundMoveVehiclePacket moveVehiclePacket(
            net.minecraft.world.phys.Vec3 pos, float yaw, float pitch) {
        return new net.minecraft.network.protocol.game.ClientboundMoveVehiclePacket(
                net.minecraft.core.PositionAndRotation.of(pos, yaw, pitch));
    }

    /** 26.3 renamed the push reactions: {@code IMMOVEABLE} (was BLOCK) and {@code POPPED} (was DESTROY). */
    static boolean immovableOrPopped(net.minecraft.world.level.material.PushReaction r) {
        return r == net.minecraft.world.level.material.PushReaction.IMMOVEABLE || r == net.minecraft.world.level.material.PushReaction.POPPED;
    }

    /** 26.3: the sync carries a position path and no velocity ({@code dm} is not sent); 26.4 adds the head rotation. */
    static net.minecraft.network.protocol.game.ClientboundEntityPositionSyncPacket positionSyncPacket(int id,
            net.minecraft.world.phys.Vec3 pos, net.minecraft.world.phys.Vec3 dm, float yRot, float xRot, float yHeadRot, boolean onGround) {
        return new net.minecraft.network.protocol.game.ClientboundEntityPositionSyncPacket(id,
                net.minecraft.world.entity.PositionPath.of(pos), yRot, xRot, yHeadRot, onGround);
    }

    /** 26.3: {@code blocksMotion()} is gone; the heightmaps read the {@code blocks_motion_in_heightmap} tag. */
    static boolean blocksMotion(BlockState state) {
        return state.is(net.minecraft.tags.BlockTags.BLOCKS_MOTION_IN_HEIGHTMAP);
    }

    static int sequence(net.minecraft.network.protocol.game.ServerboundUseItemOnPacket p) {
        return p.sequence();
    }

    static net.minecraft.network.protocol.game.ServerboundChatPacket chatPacket(String content, java.time.Instant ts, long salt,
            net.minecraft.network.chat.MessageSignature signature, net.minecraft.network.chat.LastSeenMessages.Update update) {
        return new net.minecraft.network.protocol.game.ServerboundChatPacket(content, ts, salt, java.util.Optional.ofNullable(signature), update);
    }

    /** 26.3 renamed {@code hurtMarked} to {@code syncVelocity}. */
    static boolean velocityModified(Entity e) {
        return e.syncVelocity;
    }

    static final net.minecraft.server.RegistryLayer WORLD_LAYER = net.minecraft.server.RegistryLayer.WORLD;

    static java.util.List<net.minecraft.resources.RegistryDataLoader.RegistryData<?>> worldRegistries() {
        return net.minecraft.resources.RegistryDataLoader.WORLD_REGISTRIES;
    }

    static java.util.Map<ResourceKey<? extends net.minecraft.core.Registry<?>>, net.minecraft.tags.TagNetworkSerialization.NetworkPayload> tags(
            net.minecraft.network.protocol.common.ClientboundUpdateTagsPacket p) {
        return p.tags();
    }

    /**
     * 26.3: recipes are a reloadable data-pack registry ({@code RegistryDataLoader.RELOADABLE_REGISTRIES});
     * the server loads that layer ({@code ReloadableServerRegistries.reload}) and builds the recipe
     * manager from its lookup, as {@code ReloadableServerResources} does.
     */
    static net.minecraft.world.item.crafting.RecipeManager loadRecipes(net.minecraft.server.packs.resources.ResourceManager resources,
            net.minecraft.core.LayeredRegistryAccess<net.minecraft.server.RegistryLayer> layers,
            java.util.List<net.minecraft.core.Registry.PendingTags<?>> staticTags, net.minecraft.core.HolderLookup.Provider provider) {
        var loaded = net.minecraft.server.ReloadableServerRegistries.reload(layers, staticTags, resources, Runnable::run).join();
        return new net.minecraft.world.item.crafting.RecipeManager(loaded.lookupWithUpdatedTags());
    }

    /** 26.3: {@code AbstractFurnaceMenu.isFuel} = the stack carries the {@code cooking_fuel} component. */
    static boolean isFuel(Level level, net.minecraft.world.item.ItemStack st) {
        return st.has(net.minecraft.core.component.DataComponents.COOKING_FUEL);
    }

    /**
     * 26.3: the brewing stand's ingredient slot tests the synced {@code brewing_reagent} recipe
     * property set (brewing is data-driven recipes now).
     */
    static boolean isBrewingIngredient(Level level, net.minecraft.world.item.ItemStack st) {
        return level.recipeAccess().propertySet(net.minecraft.world.item.crafting.RecipePropertySet.BREWING_REAGENTS).test(st);
    }

    /** 26.3: the brewing stand's fuel slot = the stack carries the {@code brewing_fuel} component. */
    static boolean isBrewingFuel(net.minecraft.world.item.ItemStack st) {
        return st.has(net.minecraft.core.component.DataComponents.BREWING_FUEL);
    }

    /**
     * Item facts only 26.3 has. {@code brewing_potion_input}: the brewing stand's three potion
     * slots (and its shift-click route to them) accept the synced {@code brewing_input} recipe
     * property set or the {@code brewing_potion_inputs} item tag; before 26.3 this was the fixed
     * potion / splash / lingering / glass bottle list.
     */
    static void extraItemFacts(ghast.oracle.Json j, Level level, net.minecraft.world.item.ItemStack st) {
        j.field("brewing_potion_input", net.minecraft.world.item.crafting.PotionIngredient.isPotionInput(st, level.recipeAccess()));
    }

    /**
     * 26.3: the patch map holds the value itself, or a package-private {@code Removed} marker, instead
     * of an {@code Optional}; the entries keep the map's own order.
     */
    static java.util.Set<java.util.Map.Entry<net.minecraft.core.component.DataComponentType<?>, java.util.Optional<?>>> patchEntries(
            net.minecraft.core.component.DataComponentPatch patch) {
        @SuppressWarnings("unchecked")
        java.util.Map<net.minecraft.core.component.DataComponentType<?>, Object> map =
                (java.util.Map<net.minecraft.core.component.DataComponentType<?>, Object>) Reflect.get(
                        net.minecraft.core.component.DataComponentPatch.class, patch, "map");
        java.util.Map<net.minecraft.core.component.DataComponentType<?>, java.util.Optional<?>> out = new java.util.LinkedHashMap<>();
        for (java.util.Map.Entry<net.minecraft.core.component.DataComponentType<?>, Object> e : map.entrySet()) {
            Object v = e.getValue();
            boolean removed = v != null && v.getClass().getName().equals("net.minecraft.core.component.Removed");
            out.put(e.getKey(), removed ? java.util.Optional.empty() : java.util.Optional.of(v));
        }
        return out.entrySet();
    }

    /**
     * The packets whose record shape differs between versions; false for every other packet. 26.3:
     * the teleport confirm echoes the position / rotation the client took (recorded after the id),
     * attacking sends a hand-less {@code ServerboundPunchPacket} ("punch") and the arm swing packet
     * is gone.
     */
    static boolean recordPacket(ghast.oracle.Json j, net.minecraft.network.protocol.Packet<?> pk) {
        if (pk instanceof net.minecraft.network.protocol.game.ServerboundAcceptTeleportationPacket t) {
            j.field("name", "teleport_confirm").field("teleport_id", t.id());
            j.key("pos").beginArray().f64(t.x()).f64(t.y()).f64(t.z()).endArray();
            j.fieldF32("yaw", t.yRot()).fieldF32("pitch", t.xRot());
        } else if (pk instanceof net.minecraft.network.protocol.game.ServerboundUseItemPacket u) {
            j.field("name", "use_item").field("hand", u.hand().ordinal()).field("sequence", u.sequence());
            j.fieldF32("yaw", u.yRot()).fieldF32("pitch", u.xRot());
        } else if (pk instanceof net.minecraft.network.protocol.game.ServerboundPunchPacket) {
            j.field("name", "punch");
        } else if (pk instanceof net.minecraft.network.protocol.game.ServerboundMoveVehiclePacket v) {
            net.minecraft.core.PositionAndRotation to = v.movingTo();
            j.field("name", "vehicle_move");
            j.key("pos").beginArray().f64(to.position().x).f64(to.position().y).f64(to.position().z).endArray();
            j.fieldF32("yaw", to.yRot()).fieldF32("pitch", to.xRot()).field("on_ground", v.onGround());
        } else {
            return false;
        }
        return true;
    }

    /** The extractor the client level reports block / section changes to. */
    /**
     * 26.3: {@code LocalPlayer.tick} ticks the first-person hands / items state (moved out of the
     * renderer), which asks the item models whether a held-item change plays the swap animation.
     * Visual only (it moves no game state); answered as for an item without a model.
     */
    static final class NoItemModels extends net.minecraft.client.renderer.item.ItemModelResolver {
        private NoItemModels() {
            super(null); // never called
        }

        static NoItemModels create() {
            return Reflect.allocate(NoItemModels.class);
        }

        @Override
        public boolean shouldPlaySwapAnimation(net.minecraft.world.item.ItemStack stack) {
            return true;
        }

        @Override
        public float swapAnimationScale(net.minecraft.world.item.ItemStack stack) {
            return 1.0F;
        }
    }

    /**
     * 26.3: {@code ClientLevel.addBreakingParticles} builds its {@code TerrainParticle} itself, whose
     * constructor looks the block's particle sprite up in the model manager. The particle engine
     * stub drops the particle anyway; the sprite is a stand-in.
     */
    static final class NoModels extends net.minecraft.client.resources.model.ModelManager {
        private static final NoBlockModels BLOCKS = Reflect.allocate(NoBlockModels.class);

        private NoModels() {
            super(null, null, null); // never called
        }

        static NoModels create() {
            return Reflect.allocate(NoModels.class);
        }

        @Override
        public net.minecraft.client.renderer.block.BlockStateModelSet getBlockStateModelSet() {
            return BLOCKS;
        }
    }

    static final class NoBlockModels extends net.minecraft.client.renderer.block.BlockStateModelSet {
        private static final net.minecraft.client.resources.model.sprite.Material.Baked NO_MATERIAL =
                new net.minecraft.client.resources.model.sprite.Material.Baked(Reflect.allocate(NoSprite.class), false);

        private NoBlockModels() {
            super(null, null); // never called
        }

        @Override
        public net.minecraft.client.resources.model.sprite.Material.Baked getParticleMaterial(BlockState state) {
            return NO_MATERIAL;
        }
    }

    /** The particle's sprite: only its transparency and atlas are read (to pick the particle's render layer). */
    static final class NoSprite extends net.minecraft.client.renderer.texture.TextureAtlasSprite {
        private NoSprite() {
            super(null, null, 0, 0, 0, 0, 0); // never called
        }

        @Override
        public com.mojang.blaze3d.platform.Transparency transparency() {
            return com.mojang.blaze3d.platform.Transparency.NONE;
        }

        @Override
        public net.minecraft.resources.Identifier atlasLocation() {
            return net.minecraft.data.AtlasIds.BLOCKS;
        }
    }

    static final class NoLevelExtractor extends LevelExtractor {
        private NoLevelExtractor() {
            super(null, null, null); // never called
        }

        static NoLevelExtractor create() {
            return Reflect.allocate(NoLevelExtractor.class);
        }

        @Override
        public void setLevel(ClientLevel level) {
        }

        @Override
        public void allChanged() {
        }

        @Override
        public void blockChanged(BlockPos pos, int flags) {
        }

        @Override
        public void setBlocksDirty(int x0, int y0, int z0, int x1, int y1, int z1) {
        }

        @Override
        public void setBlockDirty(BlockPos pos, BlockState old, BlockState current) {
        }

        @Override
        public void setSectionDirtyWithNeighbors(int x, int y, int z) {
        }

        @Override
        public void setSectionRangeDirty(int x0, int y0, int z0, int x1, int y1, int z1) {
        }

        @Override
        public void setSectionDirty(int x, int y, int z) {
        }
    }

    /** The social interactions screen's player list (fed by player info packets). */
    static final class NoSocialManager extends PlayerSocialManager {
        private NoSocialManager() {
            super(null, null, null, null); // never called
        }

        static NoSocialManager create() {
            return Reflect.allocate(NoSocialManager.class);
        }

        @Override
        public void addPlayer(PlayerInfo info) {
        }

        @Override
        public void removePlayer(java.util.UUID id) {
        }
    }
}
