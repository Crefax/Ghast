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
 * The 26.2 shim of the shared modern harness (same static methods as every version's
 * {@code Compat}). What 26.2 changed for the harness:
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
        return new ClientLevel(listener, data, key, type, loadDistance, simulationDistance, client.levelExtractor, false, 0L, seaLevel);
    }

    /**
     * {@link #newLevel} whose {@code clipIncludingBorder} hands every result to {@link Projectiles#clip} (the
     * projectile dump reads the block hit an entity's own tick computed).
     */
    static ClientLevel newRecordingLevel(Minecraft client, ClientPacketListener listener, ClientLevel.ClientLevelData data,
            ResourceKey<Level> key, Holder<DimensionType> type, int loadDistance, int simulationDistance, int seaLevel) {
        return new ClientLevel(listener, data, key, type, loadDistance, simulationDistance, client.levelExtractor, false, 0L, seaLevel) {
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

    // ---- API seams that 26.3 reshaped (26.1 / 26.2 shapes; same output as before the seams) ----

    /** The player sends its movement inside its own tick here ({@code LocalPlayer.tick}): nothing after the block entities. */
    static void afterBlockEntities(LocalPlayer player) {
    }

    /** How the entity follows position packets: its interpolation steps, -1 without a handler. */
    static void interpolation(ghast.oracle.Json j, Entity e) {
        net.minecraft.world.entity.InterpolationHandler h = e.getInterpolation();
        j.field("interpolation", h == null ? -1 : Reflect.getInt(net.minecraft.world.entity.InterpolationHandler.class, h, "interpolationSteps"));
    }

    /** {@code ClientboundMoveEntityPacket} Pos / Rot / PosRot bytes: id, deltas, rotation, on-ground. */
    static void writeMoveEntity(net.minecraft.network.FriendlyByteBuf b, int id, boolean pos, short xa, short ya, short za,
            boolean rot, byte yRot, byte xRot, boolean ground) {
        b.writeVarInt(id);
        if (pos) {
            b.writeShort(xa);
            b.writeShort(ya);
            b.writeShort(za);
        }
        if (rot) {
            b.writeByte(yRot);
            b.writeByte(xRot);
        }
        b.writeBoolean(ground);
    }

    /** Extra entity-tracking cases with stepped paths: none (no stepped entity paths before 26.3). */
    static int steppedEntityCases() {
        return 0;
    }

    static void writeSteppedMove(net.minecraft.network.FriendlyByteBuf b, int id, int[][] steps, boolean startImmediately, boolean rot,
            byte yRot, byte xRot, boolean ground) {
        throw new UnsupportedOperationException("no stepped entity paths before 26.3");
    }

    static net.minecraft.network.protocol.game.ClientboundEntityPositionSyncPacket steppedPositionSyncPacket(int id,
            java.util.List<net.minecraft.world.phys.Vec3> positions, int[] ticks, boolean startImmediately, float yRot, float xRot,
            float yHeadRot, boolean onGround) {
        throw new UnsupportedOperationException("no stepped entity paths before 26.3");
    }

    /** The drop key of {@code Minecraft.handleKeybinds} (control up): {@code LocalPlayer.drop}, the swing when it dropped. */
    static void dropKey(Minecraft client, LocalPlayer player) {
        if (player.drop(false)) {
            player.swing(net.minecraft.world.InteractionHand.MAIN_HAND);
        }
    }

    /**
     * Parts of the client the real attack / use methods reach that the movement harness leaves unset:
     * the first-person item renderer ({@code startUseItem} tells it an item was used; drawing only).
     */
    static void beforeHeldDig(Minecraft client) {
        net.minecraft.client.renderer.GameRenderer r = client.gameRenderer;
        if (Reflect.get(net.minecraft.client.renderer.GameRenderer.class, r, "itemInHandRenderer") == null) {
            Reflect.set(net.minecraft.client.renderer.GameRenderer.class, r, "itemInHandRenderer",
                    Reflect.allocate(net.minecraft.client.renderer.ItemInHandRenderer.class));
        }
        // Crack particles (below) and their tint.
        if (client.getModelManager() == null) {
            Reflect.set(Minecraft.class, client, "modelManager", Reflect.allocate(NoModels.class));
        }
        if (Reflect.get(Minecraft.class, client, "blockColors") == null) {
            Reflect.set(Minecraft.class, client, "blockColors", new net.minecraft.client.color.block.BlockColors());
        }
    }

    /** Every non-air state is dug here. */
    static boolean diggable(BlockState state, net.minecraft.world.level.BlockGetter level, BlockPos pos) {
        return true;
    }

    /** Whether the client simulates a boat's bubble column effect on entity events 71 / 72 (`AbstractBoat.handleEntityEvent`). Here false: the server moves the boat. */
    static boolean boatBubbleEvents() {
        return false;
    }

    /** Trade cases appended after {@code count} click cases: none on 26.2 (its committed golden predates the family). */
    static int tradeCases(int count) {
        return 0;
    }

    /**
     * An explosion near the player: one explosion packet carrying the player's knockback (26.2 has no
     * play-sound flag; the client always plays it).
     */
    static void explode(ClientPacketListener listener, int playerId, net.minecraft.world.phys.Vec3 center,
            float radius, net.minecraft.world.phys.Vec3 knockback, net.minecraft.core.particles.ParticleOptions particle,
            net.minecraft.core.Holder<net.minecraft.sounds.SoundEvent> sound) {
        listener.handleExplosion(Harness.roundTrip(net.minecraft.network.protocol.game.ClientboundExplodePacket.STREAM_CODEC,
                new net.minecraft.network.protocol.game.ClientboundExplodePacket(center, radius, 0,
                        java.util.Optional.of(knockback), particle, sound, net.minecraft.util.random.WeightedList.of())));
    }

    // ---- seams 26.4 reshaped (old shapes) ----

    static net.minecraft.client.multiplayer.CommonListenerCookie cookie(LevelLoadTracker tracker,
            com.mojang.authlib.GameProfile profile, net.minecraft.core.RegistryAccess.Frozen registries) {
        return new net.minecraft.client.multiplayer.CommonListenerCookie(tracker, profile, null, registries,
                net.minecraft.world.flag.FeatureFlags.DEFAULT_FLAGS, "vanilla", null, null, java.util.Map.of(), null,
                java.util.Map.of(), null, java.util.Map.of(), false);
    }

    /** The registries a registry-aware buffer was made with. */
    static net.minecraft.core.RegistryAccess access(net.minecraft.network.RegistryFriendlyByteBuf buf) {
        return buf.registryAccess();
    }

    /** The creative screen's destroy-item slot. */
    static net.minecraft.world.inventory.Slot destroyItemSlot(net.minecraft.world.Container container, int index, int x, int y) {
        return new net.minecraft.world.inventory.Slot(container, index, x, y);
    }

    /** The fluid's {@code falling} property (flowing fluids only). */
    static boolean falling(net.minecraft.world.level.material.FluidState fluid) {
        return fluid.hasProperty(net.minecraft.world.level.material.FlowingFluid.FALLING)
                && fluid.getValue(net.minecraft.world.level.material.FlowingFluid.FALLING);
    }

    /** The head rotation a position sync carries: none before 26.4 (no random draw). */
    static float syncHeadRot(ghast.oracle.Rng r, float yRot) {
        return yRot;
    }

    /** A stepped path's start-immediately flag: none before 26.4 (no random draw). */
    static boolean startImmediately(ghast.oracle.Rng r) {
        return false;
    }

    /** Whether an experience orb in lava jumps with a UUID / game-time seeded random: not before 26.4 (its own random). */
    static boolean syncedOrbRandom() {
        return false;
    }

    /** The creative screen (allocated) without item-slot mouse actions (bundles are not modelled). */
    static void noItemSlotMouseActions(net.minecraft.client.gui.screens.inventory.AbstractContainerScreen<?> screen) {
        Reflect.set(net.minecraft.client.gui.screens.inventory.AbstractContainerScreen.class, screen, "itemSlotMouseActions",
                new java.util.ArrayList<>());
    }

    /** {@code CreativeModeInventoryScreen.slotClicked} with the clicked slot (null: outside). */
    static void creativeSlotClicked(net.minecraft.client.gui.screens.inventory.CreativeModeInventoryScreen screen,
            net.minecraft.world.inventory.Slot slot, int slotId, int button, net.minecraft.world.inventory.ContainerInput input) {
        ClickDump.call(net.minecraft.client.gui.screens.inventory.CreativeModeInventoryScreen.class, screen, "slotClicked",
                new Class<?>[] {net.minecraft.world.inventory.Slot.class, int.class, int.class, net.minecraft.world.inventory.ContainerInput.class},
                slot, slotId, button, input);
    }

    /** Each piston case starts with an empty probe (no record shows the previous case's last tick). */
    static boolean freshProbePerCase() {
        return true;
    }

    /** Every dump tool works on this version. */
    static boolean ported(String tool) {
        return true;
    }

    /** Offline services (no profile keys): the player info handler asks whether chat can be signed. */
    static net.minecraft.server.Services offlineServices() {
        return new net.minecraft.server.Services(null, com.mojang.authlib.yggdrasil.ServicesKeySet.EMPTY, null, null, null);
    }

    static LocalPlayer createPlayer(net.minecraft.client.multiplayer.MultiPlayerGameMode gameMode, ClientLevel level,
            net.minecraft.stats.StatsCounter stats, net.minecraft.client.ClientRecipeBook recipes) {
        return gameMode.createPlayer(level, stats, recipes);
    }

    /** Writes the chunk packet data to {@code wire}, decodes it again and lets the client chunk cache take it. */
    static net.minecraft.world.level.chunk.LevelChunk loadChunkData(ClientLevel level,
            net.minecraft.network.protocol.game.ClientboundLevelChunkPacketData data,
            net.minecraft.network.RegistryFriendlyByteBuf wire, int cx, int cz) {
        data.write(wire);
        var decoded = new net.minecraft.network.protocol.game.ClientboundLevelChunkPacketData(wire, cx, cz);
        if (wire.readableBytes() != 0) {
            throw new IllegalStateException("unread chunk bytes");
        }
        return level.getChunkSource().replaceWithPacketData(cx, cz, decoded.getReadBuffer(), decoded.getHeightmaps(),
                decoded.getBlockEntitiesTagsConsumer(cx, cz));
    }

    /** The use-item step of {@code Minecraft.startUseItem} (miss hit result); true when it succeeded. */
    static boolean useItem(net.minecraft.client.multiplayer.MultiPlayerGameMode gameMode, LocalPlayer player,
            net.minecraft.world.InteractionHand hand, net.minecraft.world.item.ItemStack held) {
        if (gameMode.useItem(player, hand) instanceof net.minecraft.world.InteractionResult.Success success) {
            if (success.swingSource() == net.minecraft.world.InteractionResult.SwingSource.CLIENT) {
                player.swing(hand);
            }
            return true;
        }
        return false;
    }

    static net.minecraft.network.protocol.game.ClientboundMoveVehiclePacket moveVehiclePacket(
            net.minecraft.world.phys.Vec3 pos, float yaw, float pitch) {
        return new net.minecraft.network.protocol.game.ClientboundMoveVehiclePacket(pos, yaw, pitch);
    }

    /** Push reactions a piston never moves: {@code BLOCK} (immovable) and {@code DESTROY} (popped). */
    static boolean immovableOrPopped(net.minecraft.world.level.material.PushReaction r) {
        return r == net.minecraft.world.level.material.PushReaction.BLOCK || r == net.minecraft.world.level.material.PushReaction.DESTROY;
    }

    static net.minecraft.network.protocol.game.ClientboundEntityPositionSyncPacket positionSyncPacket(int id,
            net.minecraft.world.phys.Vec3 pos, net.minecraft.world.phys.Vec3 dm, float yRot, float xRot, float yHeadRot, boolean onGround) {
        return new net.minecraft.network.protocol.game.ClientboundEntityPositionSyncPacket(id,
                new net.minecraft.world.entity.PositionMoveRotation(pos, dm, yRot, xRot), onGround);
    }

    static boolean blocksMotion(BlockState state) {
        return state.blocksMotion();
    }

    static int sequence(net.minecraft.network.protocol.game.ServerboundUseItemOnPacket p) {
        return p.getSequence();
    }

    static net.minecraft.network.protocol.game.ServerboundChatPacket chatPacket(String content, java.time.Instant ts, long salt,
            net.minecraft.network.chat.MessageSignature signature, net.minecraft.network.chat.LastSeenMessages.Update update) {
        return new net.minecraft.network.protocol.game.ServerboundChatPacket(content, ts, salt, signature, update);
    }

    static boolean velocityModified(Entity e) {
        return e.hurtMarked;
    }

    static final net.minecraft.server.RegistryLayer WORLD_LAYER = net.minecraft.server.RegistryLayer.WORLDGEN;

    static java.util.List<net.minecraft.resources.RegistryDataLoader.RegistryData<?>> worldRegistries() {
        return net.minecraft.resources.RegistryDataLoader.WORLDGEN_REGISTRIES;
    }

    static java.util.Map<ResourceKey<? extends net.minecraft.core.Registry<?>>, net.minecraft.tags.TagNetworkSerialization.NetworkPayload> tags(
            net.minecraft.network.protocol.common.ClientboundUpdateTagsPacket p) {
        return p.getTags();
    }

    /** The data pack's recipes as a server's reload loads them (the recipe manager reads the files itself). */
    static net.minecraft.world.item.crafting.RecipeManager loadRecipes(net.minecraft.server.packs.resources.ResourceManager resources,
            net.minecraft.core.LayeredRegistryAccess<net.minecraft.server.RegistryLayer> layers,
            java.util.List<net.minecraft.core.Registry.PendingTags<?>> staticTags, net.minecraft.core.HolderLookup.Provider provider) {
        var rm = new net.minecraft.world.item.crafting.RecipeManager(provider);
        Object prepared = ClickDump.call(net.minecraft.world.item.crafting.RecipeManager.class, rm, "prepare",
                new Class<?>[] {net.minecraft.server.packs.resources.ResourceManager.class, net.minecraft.util.profiling.ProfilerFiller.class},
                resources, net.minecraft.util.profiling.InactiveProfiler.INSTANCE);
        ClickDump.call(net.minecraft.world.item.crafting.RecipeManager.class, rm, "apply",
                new Class<?>[] {net.minecraft.world.item.crafting.RecipeMap.class, net.minecraft.server.packs.resources.ResourceManager.class,
                        net.minecraft.util.profiling.ProfilerFiller.class},
                prepared, resources, net.minecraft.util.profiling.InactiveProfiler.INSTANCE);
        return rm;
    }

    static boolean isFuel(Level level, net.minecraft.world.item.ItemStack st) {
        return level.fuelValues().isFuel(st);
    }

    static boolean isBrewingIngredient(Level level, net.minecraft.world.item.ItemStack st) {
        return level.potionBrewing().isIngredient(st);
    }

    static boolean isBrewingFuel(net.minecraft.world.item.ItemStack st) {
        return st.is(net.minecraft.tags.ItemTags.BREWING_FUEL);
    }

    /** Item facts only newer versions have (none here). */
    static void extraItemFacts(ghast.oracle.Json j, Level level, net.minecraft.world.item.ItemStack st) {
    }

    static java.util.Set<java.util.Map.Entry<net.minecraft.core.component.DataComponentType<?>, java.util.Optional<?>>> patchEntries(
            net.minecraft.core.component.DataComponentPatch patch) {
        return patch.entrySet();
    }

    /** The packets whose record shape differs between versions; false for every other packet. */
    static boolean recordPacket(ghast.oracle.Json j, net.minecraft.network.protocol.Packet<?> pk) {
        if (pk instanceof net.minecraft.network.protocol.game.ServerboundAcceptTeleportationPacket t) {
            j.field("name", "teleport_confirm").field("teleport_id", t.getId());
        } else if (pk instanceof net.minecraft.network.protocol.game.ServerboundUseItemPacket u) {
            j.field("name", "use_item").field("hand", u.getHand().ordinal()).field("sequence", u.getSequence());
            j.fieldF32("yaw", u.getYRot()).fieldF32("pitch", u.getXRot());
        } else if (pk instanceof net.minecraft.network.protocol.game.ServerboundSwingPacket s) {
            j.field("name", "arm_animation").field("hand", s.getHand().ordinal());
        } else if (pk instanceof net.minecraft.network.protocol.game.ServerboundMoveVehiclePacket v) {
            j.field("name", "vehicle_move");
            j.key("pos").beginArray().f64(v.position().x).f64(v.position().y).f64(v.position().z).endArray();
            j.fieldF32("yaw", v.yRot()).fieldF32("pitch", v.xRot()).field("on_ground", v.onGround());
        } else {
            return false;
        }
        return true;
    }

    /** The extractor the client level reports block / section changes to. */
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
    /**
     * The held dig's {@code continueAttack} adds a crack particle per tick ({@code ClientLevel.addBreakingBlockEffect}),
     * whose {@code TerrainParticle} constructor looks the block's particle sprite up in the model manager. The
     * particle engine stub drops the particle; the sprite is a stand-in (as the 26.3 shim's).
     */
    static final class NoModels extends net.minecraft.client.resources.model.ModelManager {
        private static final NoBlockModels BLOCKS = Reflect.allocate(NoBlockModels.class);

        private NoModels() {
            super(null, null, null); // never called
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
}
