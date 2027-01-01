//! The behaviour wrapper that feeds a viewer from the bot's tick.

use std::borrow::Cow;

use ghast_client::common::{ActiveEffect, Outbound, Weather};
use ghast_client::cooldown::ItemCooldowns;
use ghast_client::hud::Hud;
use ghast_client::scoreboard::Scoreboard;
use ghast_client::teams::Teams;
use ghast_client::{
    Behavior, ChatMessage, GameMode, GameVersion, Health, Interests, Pose, RawInbound, TickContext,
    TickView,
};
use ghast_entity::Entities;
use ghast_inventory::{Inventory, Stack};
use ghast_protocol::BlockPos;

use crate::feed::{BotView, RAW_ALWAYS_1_8};
use crate::limits::finite;
use crate::protocol2::{Status, channel};
use crate::{ChatLog, PanelTracking, Viewer};

/// A behaviour that also feeds a [`Viewer`]. It only reads the tick context: it never writes to
/// the connection and does not change the bot's timing. While nobody watches it only has the client
/// keep what a page that comes later needs, as [`crate::ViewerConfig`] says, and does nothing else.
///
/// Side effects on the wrapped behaviour: while a page is open, `TickEvents::block_updates`,
/// `TickEvents::chat` and `TickEvents::raw` may hold entries it did not ask for (filter `raw` by packet
/// id). With [`crate::ViewerConfig::panels`] on, the client keeps teams, scoreboard and HUD for the
/// session, and with [`crate::ViewerConfig::entities`] on, entity tracking (with the tab list, skins
/// and equipment) is enabled for it. With [`crate::EntityTracking::WhileWatched`] it is on only while a
/// page is open, or for as long as the behaviour tracks entities itself: a page that opens or
/// closes never restarts the tracker the behaviour uses. A wrapped behaviour that finishes stops
/// being ticked, but the viewer keeps showing the bot standing there.
///
/// The viewer reads the bot in [`Behavior::after_tick`] (the pose after the movement step). For
/// biomes and block entities (sign text, heads …) the client must keep them: build it with
/// `Client::world_config(viewer.world_config())`.
pub struct Watched<B> {
    inner: B,
    viewer: Viewer,
    inner_done: bool,
}

impl<B> Watched<B> {
    pub(crate) fn new(inner: B, viewer: Viewer) -> Self {
        Watched {
            inner,
            viewer,
            inner_done: false,
        }
    }

    /// The wrapped behaviour.
    pub fn inner(&self) -> &B {
        &self.inner
    }

    /// The wrapped behaviour.
    pub fn inner_mut(&mut self) -> &mut B {
        &mut self.inner
    }

    /// Unwraps.
    pub fn into_inner(self) -> B {
        self.inner
    }
}

impl<B: Behavior> Behavior for Watched<B> {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn interests(&self) -> Interests {
        let i = if self.inner_done {
            Interests::NONE
        } else {
            self.inner.interests()
        };
        i | self.viewer.feed_interests_with(i)
    }

    fn raw_packets(&self, version: GameVersion) -> Cow<'static, [i32]> {
        let inner = if self.inner_done {
            Cow::Borrowed(&[][..])
        } else {
            self.inner.raw_packets(version)
        };
        let ours = self.viewer.feed_raw_packets(version);
        if ours.is_empty() {
            return inner;
        }
        if inner.is_empty() {
            return Cow::Borrowed(ours);
        }
        let mut all: Vec<i32> = inner.into_owned();
        all.extend_from_slice(ours);
        all.sort_unstable();
        all.dedup();
        Cow::Owned(all)
    }

    fn start(&mut self, ctx: &mut TickContext<'_>) {
        self.inner.start(ctx);
        self.inner_done = !self.inner.running();
    }

    fn tick(&mut self, ctx: &mut TickContext<'_>) {
        if !self.inner_done {
            self.inner.tick(ctx);
            self.inner_done = !self.inner.running();
        }
    }

    fn after_tick(&mut self, view: &TickView<'_>) {
        // the engine calls this also once the inner behaviour has finished, like for any behaviour
        self.inner.after_tick(view);
        self.viewer.feed_tick(view);
    }

    fn running(&self) -> bool {
        // a finished behaviour is not ticked any more, but the viewer keeps its packets
        true
    }

    fn stop(&mut self, reason: &str) {
        self.inner.stop(reason);
        self.viewer.feed_session_ended(reason);
    }
}

/// What the page shows of entities: positions and metadata, player names, skins, armour and held
/// items with their colours and trims, the hearts of a mount.
const PAGE_ENTITIES: Interests = Interests::ENTITIES
    .union(Interests::PLAYER_LIST)
    .union(Interests::PLAYER_SKINS)
    .union(Interests::ENTITY_EQUIPMENT)
    .union(Interests::ENTITY_DETAILS);

/// What the page's panels show beyond the bot itself. Switching these does not restart the entity
/// tracker, but what the server said at the join is not said again.
const PAGE_PANELS: Interests = Interests::TEAMS
    .union(Interests::SCOREBOARD)
    .union(Interests::HUD);

/// The viewer's side of a bot session, shared by [`Watched`] and the plugin form
/// (`crate::plugin`).
impl Viewer {
    /// The packet groups the feed needs now (more while a page watches), without knowing what
    /// the rest of the bot asks for (the plugin form).
    #[cfg(feature = "plugin")]
    pub(crate) fn feed_interests(&self) -> Interests {
        self.feed_interests_with(Interests::NONE)
    }

    /// The packet groups the feed needs now next to `inner`, the wrapped behaviour's.
    ///
    /// Each group of [`PAGE_ENTITIES`] is part of the entity tracker's configuration, and
    /// another configuration starts the tracker empty. So where `inner` tracks entities itself
    /// the page's groups stay on with [`crate::EntityTracking::WhileWatched`] too, whether a page
    /// watches or not: a page that opens or closes must not make the behaviour lose the
    /// entities it knows.
    fn feed_interests_with(&self, inner: Interests) -> Interests {
        let watched = self.hub().active();
        let entities = match self.config().entities {
            crate::EntityTracking::Always => true,
            crate::EntityTracking::WhileWatched => {
                watched
                    || inner.contains(Interests::ENTITIES)
                    || inner.contains(Interests::ENTITY_TRACKING)
            }
            crate::EntityTracking::Off => false,
        };
        let mut i = Interests::NONE;
        if entities {
            i |= PAGE_ENTITIES;
        }
        if watched {
            i |= Interests::BLOCK_UPDATES;
        }
        let shown = self.hub().wanted() & channel::SOCIAL != 0;
        let cfg = self.config();
        if match cfg.panels {
            PanelTracking::Always => true,
            PanelTracking::WhileWatched => shown,
            PanelTracking::Off => false,
        } {
            i |= PAGE_PANELS;
        }
        if match cfg.chat {
            ChatLog::Always => true,
            ChatLog::WhileWatched => shown,
            ChatLog::Off => false,
        } {
            i |= Interests::CHAT;
        }
        i
    }

    /// The raw packet ids the feed needs now: those of the world and of entity events while a page
    /// watches, else 1.8's weather and experience.
    pub(crate) fn feed_raw_packets(&self, version: GameVersion) -> &'static [i32] {
        if self.hub().active() {
            let fx = self.config().particles && self.hub().wanted() & channel::FX != 0;
            crate::version::of(version).map_or(&[], |v| if fx { v.raw_fx } else { v.raw })
        } else if version == GameVersion::V1_8_9 {
            RAW_ALWAYS_1_8
        } else {
            &[]
        }
    }

    /// Feeds one tick (the pose after the movement step).
    pub(crate) fn feed_tick(&self, view: &TickView<'_>) {
        #[cfg(feature = "plugin")]
        self.tick_walks();
        self.hub().tick(&View(view));
    }

    /// The session ended.
    pub(crate) fn feed_session_ended(&self, reason: &str) {
        self.hub()
            .session_ended(&format!("The bot left the game ({reason})"));
    }
}

/// [`BotView`] over ghast's after-tick view (the pose after this tick's movement step).
struct View<'a, 'b>(&'a TickView<'b>);

impl BotView for View<'_, '_> {
    fn tick(&self) -> u64 {
        self.0.tick()
    }
    fn version(&self) -> GameVersion {
        self.0.version()
    }
    fn pose(&self) -> Pose {
        *self.0.pose()
    }
    fn entity_id(&self) -> i32 {
        self.0.entity_id()
    }
    fn health(&self) -> Health {
        self.0.health()
    }
    fn held_slot(&self) -> u8 {
        self.0.held_slot()
    }
    fn hotbar(&self, k: usize) -> Option<&Stack> {
        self.0.inventory().hotbar(k)
    }
    fn armor(&self, a: usize) -> Option<&Stack> {
        self.0.inventory().armor(a)
    }
    fn mining(&self) -> Option<(BlockPos, f32)> {
        self.0.mining()
    }
    fn broken(&self) -> u64 {
        self.0.broken()
    }
    fn swings(&self) -> Option<u64> {
        Some(self.0.swings())
    }
    fn swung_off_hand(&self) -> bool {
        let off = |o: &Outbound| matches!(o, Outbound::SwingOffHand);
        self.0.outbound().iter().any(off)
    }
    fn using_item(&self) -> bool {
        self.0.using_item()
    }
    fn dimension(&self) -> &str {
        self.0.dimension()
    }
    fn world_time(&self) -> Option<ghast_client::WorldTime> {
        self.0.world_time()
    }
    fn is_column_loaded(&self, cx: i32, cz: i32) -> bool {
        self.0.world().is_column_loaded(cx, cz)
    }
    fn loaded_columns(&self) -> Option<usize> {
        Some(self.0.world().loaded_columns())
    }
    fn column_snapshot(&self, cx: i32, cz: i32) -> Option<ghast_world::ColumnSnapshot> {
        self.0.world().column_snapshot(cx, cz)
    }
    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        self.0.world().raw_block(x, y, z)
    }
    fn column(&self, cx: i32, cz: i32) -> Option<&ghast_world::Column> {
        self.0.world().column(cx, cz)
    }
    fn block_entity_at(&self, x: i32, y: i32, z: i32) -> Option<&ghast_world::BlockEntity> {
        self.0.world().block_entity_at(x, y, z)
    }
    fn entities(&self) -> Option<&Entities> {
        self.0.entities()
    }
    fn block_updates(&self) -> &[(BlockPos, u32)] {
        &self.0.events().block_updates
    }
    fn raw(&self) -> &[RawInbound] {
        &self.0.events().raw
    }
    fn updates_lost(&self) -> bool {
        let e = self.0.events();
        e.block_updates_dropped > 0 || e.raw_dropped > 0
    }
    fn joined(&self) -> bool {
        self.0.events().joined
    }
    fn respawned(&self) -> bool {
        self.0.events().respawned
    }
    fn build_height(&self) -> Option<(i32, i32)> {
        self.0.world().build_height()
    }
    fn dimension_info(&self) -> Option<ghast_client::DimensionInfo> {
        self.0.world().dimension_info()
    }
    fn biome_registry(&self) -> Vec<ghast_client::BiomeEntry> {
        self.0.world().biome_registry()
    }
    fn biome_zoom_seed(&self) -> Option<i64> {
        self.0.world().biome_zoom_seed()
    }
    fn border(&self) -> Option<&ghast_world::Border> {
        self.0.world().border()
    }
    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    fn enchantment_name(&self, id: i32) -> Option<&str> {
        self.0.inventory().enchantment_name_modern(id)
    }
    fn inventory(&self) -> Option<&Inventory> {
        Some(self.0.inventory())
    }
    fn window_opened(&self) -> bool {
        self.0.events().inventory.opened.is_some()
    }
    fn status(&self) -> Option<Status> {
        let v = self.0;
        let (h, xp) = (v.health(), v.experience());
        let vehicle = v.vehicle_health().map_or([0.0; 2], |(h, max)| [h, max]);
        let short = |n: i32| n.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
        Some(Status {
            health: finite(h.health, 0.0),
            max_health: finite(v.max_health(), 20.0),
            absorption: finite(h.absorption, 0.0),
            food: h.food.clamp(0, 255) as u8,
            saturation: finite(h.saturation, 0.0),
            xp_level: xp.level,
            xp_progress: finite(xp.progress, 0.0).clamp(0.0, 1.0),
            armour: v.armor_points(),
            air: short(v.air_supply().unwrap_or(TickView::MAX_AIR)),
            max_air: short(TickView::MAX_AIR),
            frozen: v.frozen_ticks().clamp(0, 0xffff) as u16,
            game_mode: match v.game_mode() {
                GameMode::Creative => 1,
                GameMode::Adventure => 2,
                GameMode::Spectator => 3,
                _ => 0,
            },
            hardcore: v.hardcore(),
            vehicle: vehicle.map(|n| finite(n, 0.0)),
            jump: v.mount_jump().map_or(-1.0, |j| finite(j.bar, 0.0).max(0.0)),
        })
    }
    fn effects(&self) -> &[ActiveEffect] {
        self.0.effects()
    }
    fn cooldowns(&self) -> Option<&ItemCooldowns> {
        Some(self.0.item_cooldowns())
    }
    fn hud(&self) -> Option<&Hud> {
        self.0.hud()
    }
    fn teams(&self) -> Option<&Teams> {
        self.0.teams()
    }
    fn scoreboard(&self) -> Option<&Scoreboard> {
        self.0.scoreboard()
    }
    fn weather(&self) -> Option<Weather> {
        Some(self.0.weather())
    }
    fn chat(&self) -> &[ChatMessage] {
        &self.0.events().chat
    }
    fn gliding(&self) -> bool {
        self.0.is_gliding()
    }
    fn sleeping(&self) -> Option<[i32; 3]> {
        self.0.sleeping().map(|p| [p.x, p.y, p.z])
    }
}
