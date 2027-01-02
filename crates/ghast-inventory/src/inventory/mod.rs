//! The inventory state machine: what the vanilla client holds (player inventory, cursor, the
//! open window), fed by the server's window packets, plus click intents with vanilla's
//! prediction and the window confirm ("transaction") protocol.

use bytestring::ByteString;

use crate::crafting::RecipeBook;
use crate::rules::{Version, VersionNotEnabled};
use crate::sim::{Layout, Loc, Model, OUTSIDE, Screen, Sim};
use crate::stack::Stack;

/// Whether `l` is a crafting grid slot of the layout's screen.
fn is_grid(lay: Layout, l: Loc) -> bool {
    match (lay.screen, l) {
        (Screen::Player, Loc::Craft(_)) => true,
        (Screen::Container(WindowKind::Crafting), Loc::Container(k)) => (1..=9).contains(&k),
        _ => false,
    }
}
use crate::window::{SlotKind, WindowKind};

/// Version tags for loops monomorphised per version ([`Inventory::on_window_items`]).
const V18: u8 = 0;
const V112: u8 = 1;
const V1165: u8 = 2;
const V261: u8 = 3;
const V262: u8 = 4;
const V263: u8 = 5;
const V264: u8 = 6;

/// One incoming `window_items` slot: [`Incoming::settle`] stores it (normalised and clamped
/// like vanilla's handler) and says whether the slot changed.
trait Incoming {
    fn settle<const V: u8>(self, slot: &mut Option<Stack>, clamp: bool) -> bool;
}

impl Incoming for Option<Stack> {
    #[inline(always)]
    fn settle<const V: u8>(self, slot: &mut Option<Stack>, clamp: bool) -> bool {
        let s = normalize_as::<V>(self);
        let s = if clamp { clamp_as::<V>(s) } else { s };
        if same_slot(slot, &s) {
            false
        } else {
            // its data is a view into the packet: kept, it would hold the whole packet
            *slot = s.map(Stack::detached);
            true
        }
    }
}

#[cfg(any(feature = "v1_8", feature = "v1_12"))]
impl Incoming for &ghast_protocol::types::slot::legacy::Slot {
    #[inline(always)]
    fn settle<const V: u8>(self, slot: &mut Option<Stack>, clamp: bool) -> bool {
        if legacy_same::<V>(slot, self, clamp) {
            return false;
        }
        crate::stack::from_legacy_slot(self.clone()).settle::<V>(slot, clamp);
        true
    }
}

/// Whether `stored` equals the 1.8 / 1.12 wire slot `w` after normalising and clamping, i.e.
/// what [`Incoming::settle`] of the converted slot would compare.
#[cfg(any(feature = "v1_8", feature = "v1_12"))]
#[inline(always)]
fn legacy_same<const V: u8>(
    stored: &Option<Stack>,
    w: &ghast_protocol::types::slot::legacy::Slot,
    clamp: bool,
) -> bool {
    let Some(ws) = &w.0 else {
        return stored.is_none();
    };
    let id = i32::from(ws.id);
    let mut count = i32::from(ws.count);
    if V != V18 && (count <= 0 || id == 0) {
        return stored.is_none();
    }
    if V == V261 || V == V262 || V == V263 || V == V264 || V == V1165 {
        // legacy slots never reach these versions (see `on_window_items_legacy`)
        return false;
    }
    if clamp && count > 64 {
        count = 64;
    }
    let Some(st) = stored else {
        return false;
    };
    st.id == id
        && st.count == count
        && st.damage == ws.damage
        && match (&st.data, &ws.nbt) {
            (crate::stack::ItemData::None, None) => true,
            (crate::stack::ItemData::Nbt(a), Some(b)) => a == b,
            _ => false,
        }
}

/// [`Inventory::normalize`] with the version as a constant.
#[inline(always)]
fn normalize_as<const V: u8>(s: Option<Stack>) -> Option<Stack> {
    if V == V18 {
        return s;
    }
    let mut s = s.filter(|s| s.count > 0 && s.id != 0);
    if V != V112
        && let Some(st) = &mut s
    {
        st.damage = 0;
    }
    s
}

/// [`crate::sim::clamp_v`] with the version as a constant.
#[inline(always)]
fn clamp_as<const V: u8>(mut s: Option<Stack>) -> Option<Stack> {
    if V == V261 {
        crate::sim::clamp_v(Version::V26_1, &mut s);
    } else if V == V262 {
        crate::sim::clamp_v(Version::V26_2, &mut s);
    } else if V == V263 {
        crate::sim::clamp_v(Version::V26_3, &mut s);
    } else if V == V264 {
        crate::sim::clamp_v(Version::V26_4, &mut s);
    } else {
        crate::sim::clamp(&mut s);
    }
    s
}

/// `a == b` for slots, written out so the common equal-NBT case stays a few compares and one
/// `memcmp` whatever variants `ItemData` has.
#[inline(always)]
fn same_slot(a: &Option<Stack>, b: &Option<Stack>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.id == b.id && a.count == b.count && a.damage == b.damage && a.data == b.data
        }
        _ => false,
    }
}

/// The `Window::menu` of a 26.1 mount screen (`horse_screen_open`; not a `minecraft:menu` id).
#[cfg(modern)]
const MOUNT_MENU: i32 = 1000;

/// 26.1: ticks without a correcting container packet after which a click counts as accepted
/// (see [`Inventory::set_click_settle_ticks`]).
pub const DEFAULT_CLICK_SETTLE_TICKS: u32 = 4;

/// Ticks a click may wait for its confirm before it is given up ([`ClickOutcome::TimedOut`]).
pub const DEFAULT_CLICK_TIMEOUT_TICKS: u32 = 40;

/// Legacy: how long the server's answers to the last clicks took, in ticks. It says how long a
/// click without a confirm may still get one.
#[derive(Debug, Clone, Copy, Default)]
struct RoundTrips {
    last: [u32; 8],
    n: usize,
}

impl RoundTrips {
    /// The wait while no round trip is known: 800 ms and a little jitter.
    const UNKNOWN: u32 = 20;

    fn push(&mut self, ticks: u32) {
        self.last[self.n % self.last.len()] = ticks;
        self.n += 1;
    }

    /// The age from which a click gets no confirm any more: the longest of the last round
    /// trips, and jitter.
    fn limit(&self) -> u32 {
        if self.n == 0 {
            return Self::UNKNOWN;
        }
        let longest = self.last.iter().fold(0, |a, &b| a.max(b));
        longest.saturating_add(5 + longest / 3)
    }
}

/// Legacy: cursor packets read while a click waited for its confirm (see
/// [`PendingClick::resent`]), by the click's age.
#[derive(Debug, Clone, Copy)]
struct Resent {
    first: u32,
    last: u32,
    /// They came at one moment.
    single: bool,
}

/// Legacy: ticks after a cursor packet nobody asked for (a plugin that resends the inventory) in
/// which one during a click is not taken for the click's answer when measuring the round trip.
const RESENDS_TICKS: u32 = 100;

/// A click intent: the vanilla GUI gestures a bot needs. Slot numbers are the open screen's
/// (window 0 when only the player inventory is open); [`OUTSIDE`] (-999) is a click outside the
/// window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Click {
    /// Mode 0: left click (`right = false`: pick up / put down / swap the whole stack) or right
    /// click (pick up half / put down one). On [`OUTSIDE`] it drops the cursor stack (left) or
    /// one item of it (right).
    Pickup {
        /// Slot, or [`OUTSIDE`].
        slot: i16,
        /// Right mouse button.
        right: bool,
    },
    /// Mode 1: shift-click (move the stack to the other part of the window).
    QuickMove {
        /// Slot.
        slot: i16,
        /// Right mouse button (same effect).
        right: bool,
    },
    /// Mode 2: number key over a slot: swap it with hotbar slot `hotbar` (0..=8), or on 1.16.5
    /// `40` (the swap-hands key) with the offhand.
    Swap {
        /// Slot.
        slot: i16,
        /// Hotbar index 0..=8, or 40 (offhand, 1.16.5 only).
        hotbar: u8,
    },
    /// Mode 4: drop key over a slot (`all = false`: one item, Q; `all = true`: the stack,
    /// ctrl+Q). With an empty cursor and [`OUTSIDE`] this is what the vanilla GUI sends for a
    /// click outside the window (no effect).
    Drop {
        /// Slot, or [`OUTSIDE`].
        slot: i16,
        /// Whole stack.
        all: bool,
    },
    /// Mode 6: double click: gather items like the cursor stack into it.
    PickupAll {
        /// Slot (normally the now empty slot the stack was picked up from).
        slot: i16,
    },
    /// Mode 3: middle click in creative mode: a full stack of the slot's item onto the empty
    /// cursor (26.1; no effect outside creative mode).
    Clone {
        /// Slot.
        slot: i16,
    },
    /// Mode 5: one packet of a drag ("quick craft"): the GUI sends [`DragStage::Start`] (slot
    /// [`OUTSIDE`]), one [`DragStage::Slot`] per slot the mouse crosses, then
    /// [`DragStage::End`] (slot [`OUTSIDE`]), each its own click (26.1).
    QuickCraft {
        /// Slot ([`OUTSIDE`] for start and end).
        slot: i16,
        /// Which packet of the drag.
        stage: DragStage,
        /// How the carried stack is spread.
        kind: DragKind,
    },
}

/// The packet of a drag ([`Click::QuickCraft`]): vanilla's quick-craft header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DragStage {
    /// Mouse pressed over the screen (header 0).
    Start,
    /// The mouse crossed a slot (header 1).
    Slot,
    /// Mouse released: the stack is spread (header 2).
    End,
}

/// How a drag spreads the carried stack ([`Click::QuickCraft`]): vanilla's quick-craft type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DragKind {
    /// Left button: split evenly (type 0).
    Split,
    /// Right button: one item per slot (type 1).
    One,
    /// Middle button, creative mode: a full stack per slot (type 2).
    Clone,
}

impl Click {
    /// The wire `(slot, button, mode)`.
    #[must_use]
    pub fn wire(self) -> (i16, u8, u8) {
        match self {
            Click::Pickup { slot, right } => (slot, u8::from(right), 0),
            Click::QuickMove { slot, right } => (slot, u8::from(right), 1),
            Click::Swap { slot, hotbar } => (slot, hotbar, 2),
            Click::Drop { slot, all } => (slot, u8::from(all), 4),
            Click::PickupAll { slot } => (slot, 0, 6),
            Click::Clone { slot } => (slot, 2, 3),
            Click::QuickCraft { slot, stage, kind } => {
                let header = match stage {
                    DragStage::Start => 0,
                    DragStage::Slot => 1,
                    DragStage::End => 2,
                };
                let ty = match kind {
                    DragKind::Split => 0,
                    DragKind::One => 1,
                    DragKind::Clone => 2,
                };
                (slot, header | ty << 2, 5)
            }
        }
    }
}

/// Why a click (or open / close) was refused. Nothing was sent and nothing changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ClickError {
    /// The previous click's confirm has not arrived yet (one click in flight).
    Pending,
    /// The server rejected a click and its full window resync has not arrived yet.
    Resyncing,
    /// Nothing is open: open the player inventory ([`Inventory::open_inventory`]) or wait for a
    /// container window.
    NoScreen,
    /// A container window is open (the player inventory cannot be opened over it).
    WindowOpen,
    /// Same-tick packet order vanilla never produces (and Grim's PacketOrder checks flag): a
    /// second click this tick, a click / close in the tick the inventory was opened, or the
    /// other way round. Retry next tick.
    SameTick,
    /// The slot does not exist in the open screen (or `OUTSIDE` where not allowed).
    InvalidSlot,
    /// Invalid hotbar index for [`Click::Swap`].
    InvalidButton,
    /// The result depends on data ghast does not model (recipes, fuel, brewing, trading,
    /// enchanting, an unknown crafting result); sending it would desynchronise the inventory.
    Unpredictable,
    /// A creative mode action outside creative mode (the client sends it only with infinite
    /// materials, and the server ignores it otherwise).
    NotCreative,
}

impl std::fmt::Display for ClickError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ClickError::Pending => "a click is waiting for its confirm",
            ClickError::Resyncing => "waiting for the window resync after a rejected click",
            ClickError::NoScreen => "no inventory screen is open",
            ClickError::WindowOpen => "a container window is open",
            ClickError::SameTick => "not allowed in the same tick",
            ClickError::InvalidSlot => "invalid slot",
            ClickError::InvalidButton => "invalid button",
            ClickError::Unpredictable => "click outcome cannot be predicted",
            ClickError::NotCreative => "not in creative mode",
        })
    }
}

impl std::error::Error for ClickError {}

/// A window click as sent (`window_click`; 1.8 `ClickWindowC2SPacket`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ClickPacket {
    /// Window id (0 = player inventory).
    pub window_id: u8,
    /// Slot, or -999.
    pub slot: i16,
    /// Mouse button / hotbar key.
    pub button: u8,
    /// Click mode.
    pub mode: u8,
    /// Action number: the window's counter, incremented before each click.
    pub action: i16,
    /// What vanilla's `onSlotClick` returned (the server compares it with its own result).
    pub item: Option<Stack>,
    /// 1.16.5: arm swings (main hand) to send before the click: the client's
    /// `PlayerEntity.dropItem` swings for each stack the click drops (a throw, a click
    /// outside with a carried stack); 0 on the other versions.
    pub swings: u8,
}

/// A packet the inventory wants sent. Write it right away, in call order (before the tick's
/// movement packet when it comes from a behaviour action).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Outgoing {
    /// `window_click`.
    Click(ClickPacket),
    /// `transaction` answer to a rejected confirm (always `accepted = true`, like vanilla).
    Confirm {
        /// Window id as received.
        window_id: i8,
        /// Action number as received.
        action: i16,
    },
    /// `close_window` with this id (0 = player inventory).
    CloseWindow(u8),
    /// 1.8 only: `client_command` "open inventory achievement" (vanilla sends it when E opens
    /// the inventory).
    OpenInventory,
    /// 26.1 `container_click` (no confirm exists: the server applies every click and resends
    /// the slots whose hashes differ from its own result).
    ContainerClick(ContainerClick),
    /// 26.1 creative inventory screen (window 0 in creative mode): the packets the real
    /// client sends, in order (often none). See [`CreativePacket`].
    Creative(Vec<CreativePacket>),
    /// 26.1 `rename_item`: the anvil's name field ([`Inventory::anvil_rename_modern`]).
    RenameItem(String),
    /// A menu button: 26.x `container_button_click`, 1.8 – 1.16.5 `enchant_item`
    /// ([`Inventory::click_button`], [`Inventory::select_loom_pattern_modern`]).
    ButtonClick {
        /// Container id.
        window_id: i32,
        /// Button id.
        button: i32,
    },
    /// 26.1 `select_trade` ([`Inventory::select_trade_modern`]).
    SelectTrade(i32),
    /// 26.x `place_recipe`: a recipe clicked in the recipe book
    /// ([`Inventory::place_recipe_modern`]).
    PlaceRecipe {
        /// Container id (0 = player inventory).
        window_id: i32,
        /// The recipe's display id from the server's `recipe_book_add`.
        display_id: i32,
        /// Shift held: as many as the ingredients allow.
        make_all: bool,
    },
    /// 1.16.5 `arm_animation` (main hand) outside a click: the client dropped a carried stack
    /// (`PlayerEntity.dropItem` swings), e.g. when a server window replaced the open screen.
    Swing,
}

/// One packet the 26.1 creative inventory screen sends (`Outgoing::Creative`): the server
/// trusts these stacks, so they are exactly what the real client sends.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum CreativePacket {
    /// `swing` (main hand): a stack was dropped.
    Swing,
    /// `set_creative_mode_slot`: window 0 slot `slot` now holds `item` (`slot` -1: `item` is
    /// dropped).
    SetSlot {
        /// Window 0 slot, or -1 for a drop.
        slot: i16,
        /// The stack.
        item: Option<Stack>,
    },
}

/// A 26.1 click as sent: what vanilla `MultiPlayerGameMode.handleContainerInput` writes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ContainerClick {
    /// Container id (0 = player inventory).
    pub window_id: i32,
    /// The screen's state id (from the last `container_set_content` / `container_set_slot`).
    pub state_id: i32,
    /// Slot, or -999.
    pub slot: i16,
    /// Mouse button / hotbar key.
    pub button: u8,
    /// Click mode (`ContainerInput`).
    pub mode: u8,
    /// Slots whose stack the prediction changed, with the new stack (vanilla compares every slot
    /// before and after the simulated click).
    pub changed: Vec<(i16, Option<Stack>)>,
    /// The cursor after the click.
    pub carried: Option<Stack>,
    /// `false` when ghast could not predict this click (see [`Inventory::click`]): nothing
    /// changed locally, `changed` is empty, and the server's corrections bring the result.
    pub predicted: bool,
    /// ghast's own number for the click (per screen, like the legacy action number, but never
    /// sent): the [`ClickResult::action`] that resolves it.
    pub action: i16,
    /// How many `swing` (main hand) packets the vanilla client sends right before this click:
    /// every stack the click drops (outside the window, the drop key, a remainder that does not
    /// fit) swings the arm. Send them first, then the click (0 when unpredicted; always 0 in
    /// 26.3, whose swing sends no packet).
    pub swings: u8,
}

/// What became of a click.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ClickOutcome {
    /// The server agreed with the prediction.
    Accepted,
    /// The server disagreed. Legacy versions: it resends the window (the inventory waits for
    /// it), or a plugin cancelled the click (chest menus do; the server then resends the cursor
    /// and sends no confirm, which is known a few ticks later). 26.x: one of its updates
    /// contradicted the prediction (already applied; see
    /// [`Inventory::set_click_settle_ticks`]).
    Rejected,
    /// No confirm within the timeout (the server may not have had that window open), or none
    /// to come: the player was replaced meanwhile (a respawn, a join), or (legacy versions) the
    /// server opened or closed a window, as a menu does when its button is clicked.
    TimedOut,
}

/// A finished click.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ClickResult {
    /// Window id the click was sent for.
    pub window_id: i32,
    /// Its action number.
    pub action: i16,
    /// The outcome.
    pub outcome: ClickOutcome,
}

impl ClickResult {
    /// A result as [`Inventory::drain_events`] reports it (for tests and replays).
    #[must_use]
    pub fn new(window_id: i32, action: i16, outcome: ClickOutcome) -> ClickResult {
        ClickResult {
            window_id,
            action,
            outcome,
        }
    }
}

/// Changes since the last [`Inventory::drain_events`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Events {
    /// Something in the player's inventory (window 0, incl. crafting grid) changed.
    pub player_changed: bool,
    /// Something in the open window's own slots changed.
    pub window_changed: bool,
    /// The cursor stack changed.
    pub cursor_changed: bool,
    /// The server opened a window (its id).
    pub opened: Option<i32>,
    /// The open window was closed by the server.
    pub closed: bool,
    /// Clicks that were confirmed, rejected or timed out, in order.
    pub clicks: Vec<ClickResult>,
    /// The server sent the full contents of window 0 (`window_items` / 26.x
    /// `container_set_content` for the player inventory): every slot of it, armor and the
    /// crafting grid included, is the server's now. Servers send it at join, at respawn and
    /// after a rejected click; a kit given with single `set_slot`s does not set it.
    pub player_synced: bool,
    /// The server sent the full contents of the open window (its own slots and the player
    /// slots it shows).
    pub window_synced: bool,
    /// A property of the open window arrived ([`Window::property`]: a furnace's progress, the
    /// enchanting table's offers, …).
    pub property_changed: bool,
}

/// An open container window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    id: i32,
    kind: WindowKind,
    title: ByteString,
    action: i16,
    properties: Vec<(i16, i16)>,
    /// Its contents arrived.
    received: bool,
    /// 26.1 `minecraft:menu` registry id (-1 for other versions).
    menu: i32,
    /// 26.x: the title's component (`title` is its text).
    #[cfg(modern)]
    styled: Option<ghast_protocol::nbt::AnonNbt>,
}

impl Window {
    /// Window id (`syncId`).
    #[must_use]
    pub fn id(&self) -> i32 {
        self.id
    }
    /// Its type.
    #[must_use]
    pub fn kind(&self) -> WindowKind {
        self.kind
    }
    /// Whether the server has sent what is in the window since it opened it (until then its
    /// slots read empty). [`Events::window_synced`] is the moment of each such packet.
    #[must_use]
    pub fn contents_received(&self) -> bool {
        self.received
    }
    /// The title: the JSON chat component exactly as sent on 1.8 – 1.16.5, the plain text of the
    /// component on 26.x ([`Window::title_component`] has all of it on every version).
    #[must_use]
    pub fn title(&self) -> &ByteString {
        &self.title
    }
    /// The title's component as the server sent it, with its colours, fonts and translation keys:
    /// `to_json` reads it as JSON on every version.
    #[must_use]
    pub fn title_component(&self) -> ghast_protocol::chat::Component {
        use ghast_protocol::chat::Component;
        #[cfg(modern)]
        if let Some(nbt) = &self.styled {
            return Component::from_nbt(nbt.clone());
        }
        if self.menu >= 0 {
            return Component::from_text(&*self.title);
        }
        Component::from_json(self.title.clone())
    }
    /// A window property (`craft_progress_bar`: furnace progress, enchanting seeds, …).
    #[must_use]
    pub fn property(&self, id: i16) -> Option<i16> {
        self.properties.iter().find(|p| p.0 == id).map(|p| p.1)
    }
    /// Every window property the server sent, as `(id, value)` in the order they first came
    /// (a change: [`Events::property_changed`]).
    #[must_use]
    pub fn properties(&self) -> &[(i16, i16)] {
        &self.properties
    }
    /// 26.1: the `minecraft:menu` registry id of `open_screen` (`None` for other versions).
    #[must_use]
    pub fn menu_modern(&self) -> Option<i32> {
        (self.menu >= 0).then_some(self.menu)
    }
}

/// Which screen the client has open.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ScreenState {
    None,
    Inventory,
    Window(Window),
}

#[derive(Debug, Clone, Copy)]
struct PendingClick {
    window_id: i32,
    action: i16,
    age: u32,
    /// 26.x: the slots whose server updates can contradict the click's prediction (bits of
    /// [`watch_bit`]: the slots the click changed and the clicked slot, without the slots the
    /// menu itself changes); 0 for legacy and unpredicted clicks.
    watch: u128,
    /// 26.x: the click was predicted (its cursor can be contradicted too).
    predicted: bool,
    /// 26.x: the click takes a result only the server computes until there is none left.
    repeats: bool,
    /// Legacy: the server resent the cursor meanwhile, as it does for a click a plugin
    /// cancelled: without a confirm in time the click counts as rejected.
    resent: Option<Resent>,
}

/// 26.x: what a settling click predicted, kept in the menus whose contents Paper (CraftBukkit)
/// sends whole from the middle of a click or in answer to another packet (`sendAllDataToRemote`
/// in the anvil's and the grindstone's `createResult`, which a `rename_item` runs too, and in the
/// loom's and the stonecutter's buttons). Such contents may show the menu as it was before the
/// click, or half done: they make the click doubtful, and what the server sends after them tells.
#[derive(Debug, Clone)]
struct Settling {
    /// The watched slots ([`PendingClick::watch`]) after the click.
    slots: Vec<(Loc, Option<Stack>)>,
    cursor: Option<Stack>,
    /// The click's age when the slots began to contradict the prediction.
    doubt: Option<u32>,
}

/// Ticks a doubt ([`Settling::doubt`]) lasts before the click counts as rejected: the server
/// writes everything about a click in one of its ticks, the client may read it in two.
const DOUBT_TICKS: u32 = 2;

/// The bit of a slot location in [`PendingClick::watch`] (`None`: not representable).
#[inline]
fn watch_bit(l: Loc) -> Option<u32> {
    match l {
        Loc::Player(k) if k < 41 => Some(k as u32),
        Loc::Craft(k) if k < 4 => Some(41 + k as u32),
        Loc::CraftResult => Some(45),
        Loc::Container(k) if k < 82 => Some(46 + k as u32),
        _ => None,
    }
}

/// The slot location of a [`PendingClick::watch`] bit.
#[inline]
fn watch_loc(b: u32) -> Loc {
    let b = b as usize;
    match b {
        0..41 => Loc::Player(b),
        41..45 => Loc::Craft(b - 41),
        45 => Loc::CraftResult,
        _ => Loc::Container(b - 46),
    }
}

/// 26.x: whether the server's stack `now` in a watched slot contradicts the predicted `was`.
/// Fewer of the same item (or nothing) does not: the menu's own work consumes stacks (fuel
/// burning, an ingredient used up) and a rejected click always shows elsewhere too (the
/// cursor, or the other slot of the move gets its stack back).
#[inline]
fn contradicts(was: &Option<Stack>, now: &Option<Stack>) -> bool {
    match (was, now) {
        (_, None) => false,
        (None, Some(_)) => true,
        (Some(a), Some(b)) => !(a.id == b.id && b.count <= a.count && a.data_eq(b)),
    }
}

/// 26.x: [`contradicts`] for a click that takes a menu's result again and again
/// ([`PendingClick::repeats`]). The client knows no next result and predicts one batch; the
/// server goes on. So the player's slots may hold more of what the batch put there, and an input
/// may have become what its last item leaves behind (a bottle). Inputs given back contradict.
#[inline]
fn contradicts_batch(l: Loc, was: &Option<Stack>, now: &Option<Stack>) -> bool {
    match (was, now) {
        (Some(a), Some(b)) => {
            let same = a.id == b.id && a.data_eq(b);
            match l {
                Loc::Player(_) => !same,
                _ => same && b.count > a.count,
            }
        }
        _ => contradicts(was, now),
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct TickFlags {
    clicked: bool,
    opened: bool,
    closed: bool,
}

/// The client's inventory: player inventory, cursor, the open window, click prediction and
/// the confirm protocol. Pure and deterministic: packets in, packets out, no I/O or clock
/// ([`tick`](Inventory::tick) counts time).
#[derive(Debug, Clone)]
pub struct Inventory {
    version: Version,
    m: Model,
    screen: ScreenState,
    player_action: i16,
    pending: Option<PendingClick>,
    /// 26.x: more on `pending`, in some menus.
    settling: Option<Box<Settling>>,
    resync: Option<(i32, u32)>,
    /// Legacy: the next cursor packet belongs to a window's opening or to a rejected click.
    cursor_owed: bool,
    /// Legacy: how long the last answers took.
    trips: RoundTrips,
    /// Legacy: the last click given up without a confirm (window, action, age): a late one
    /// still tells the round trip.
    given_up: Option<(i32, i16, u32)>,
    /// Legacy: ticks left of [`RESENDS_TICKS`].
    resends: u32,
    flags: TickFlags,
    timeout: u32,
    settle: u32,
    events: Events,
    /// Server writes of each hotbar slot and (last) the off hand (`set_slot`,
    /// `window_items`), changed or not.
    hotbar_writes: [u16; 10],
    book: RecipeBook,
    /// 1.16.5: the server's item tags (they belong to the connection, like the recipes).
    tags16: Option<std::sync::Arc<crate::tags16::ItemTags16>>,
    /// 26.1 state ids: window 0 (`inventoryMenu`) and the open container.
    state_player: i32,
    state_window: i32,
    /// 26.x: the carried stack of window 0 while a container is open (each menu has its own; the
    /// model's cursor is the open menu's).
    #[cfg(modern)]
    cursor_player: Option<Stack>,
    /// 26.1 registry names for click hashes and the binding curse.
    #[cfg(modern)]
    reg26: crate::item26::HashRegistries,
    /// 26.1: recipe item sets, game mode, experience level.
    #[cfg(modern)]
    w26: crate::sim26::World26,
    /// 26.1: window 0's and the open container's per-screen click state (drags, …).
    #[cfg(modern)]
    s26: [crate::sim26::Screen26; 2],
    /// 26.1: window 0's `lastSlots` (what its last `broadcastChanges` saw; the creative
    /// screen's listener sends every slot that differs).
    #[cfg(modern)]
    creative_last: Vec<Option<Stack>>,
    /// 26.1: the creative inventory screen is open (window 0 in creative mode).
    #[cfg(modern)]
    creative_screen: bool,
    /// 26.1: packets the creative screen sends in answer to server packets
    /// ([`Inventory::take_creative_echo_modern`]).
    #[cfg(modern)]
    creative_echo: Vec<CreativePacket>,
    /// 26.1 `LocalPlayer.dropSpamThrottler`: +20 per creative drop, -1 per tick; drops are
    /// refused from 1280 (`canDropItems`).
    #[cfg(modern)]
    drop_throttle: i32,
    /// 26.1 `update_recipes` body, not parsed yet (parsed when a menu needs its item sets).
    #[cfg(modern)]
    recipes_raw: Option<bytes::Bytes>,
    /// 26.1 tags and enchantment definitions (raw until a menu needs them).
    #[cfg(modern)]
    d26: crate::data26::Data26,
    /// 1.8 – 1.16.5: the creative inventory screen, allocated at its first open.
    creative16: Option<Box<creative_legacy::CreativeLegacy>>,
}

mod click;
mod creative_legacy;
mod hands;
mod inbound;
#[cfg(modern)]
mod modern;
mod read;
mod screens;

pub use creative_legacy::CreativeTab;

/// The write counter of a hotbar slot (0 … 8) or the off hand (9) for a slot location.
#[inline]
fn hand_writes_index(l: Loc) -> Option<usize> {
    match l {
        Loc::Player(k @ 0..9) => Some(k),
        Loc::Player(40) => Some(9),
        _ => None,
    }
}

impl Inventory {
    /// An empty inventory (a fresh player entity).
    ///
    /// # Errors
    /// [`VersionNotEnabled`] when this build of the crate lacks the version's feature
    /// ([`Version::is_enabled`]).
    pub fn new(version: Version) -> Result<Inventory, VersionNotEnabled> {
        if version.is_enabled() {
            Ok(Inventory::empty(version))
        } else {
            Err(VersionNotEnabled(version))
        }
    }

    fn empty(version: Version) -> Inventory {
        Inventory {
            version,
            m: Model::default(),
            screen: ScreenState::None,
            player_action: 0,
            pending: None,
            settling: None,
            resync: None,
            cursor_owed: false,
            trips: RoundTrips::default(),
            given_up: None,
            resends: 0,
            flags: TickFlags::default(),
            timeout: DEFAULT_CLICK_TIMEOUT_TICKS,
            settle: DEFAULT_CLICK_SETTLE_TICKS,
            events: Events::default(),
            hotbar_writes: [0; 10],
            book: RecipeBook::default(),
            tags16: None,
            state_player: 0,
            state_window: 0,
            #[cfg(modern)]
            cursor_player: None,
            #[cfg(modern)]
            reg26: crate::item26::HashRegistries::default(),
            #[cfg(modern)]
            w26: crate::sim26::World26::default(),
            #[cfg(modern)]
            s26: Default::default(),
            #[cfg(modern)]
            creative_last: Vec::new(),
            #[cfg(modern)]
            creative_screen: false,
            #[cfg(modern)]
            creative_echo: Vec::new(),
            #[cfg(modern)]
            drop_throttle: 0,
            #[cfg(modern)]
            recipes_raw: None,
            #[cfg(modern)]
            d26: Default::default(),
            creative16: None,
        }
    }

    /// Sets how many ticks a click may wait for its confirm.
    pub fn set_click_timeout(&mut self, ticks: u32) {
        self.timeout = ticks.max(1);
    }

    /// 26.1: how many ticks after a click without a correcting container packet make it
    /// [`ClickOutcome::Accepted`]. 26.1 has no confirm: the server applies the click when it
    /// receives it and answers in the same moment, with `container_set_slot` /
    /// `container_set_content` / `set_cursor_item` only for slots its result disagrees with, and
    /// with nothing when the client predicted right. So silence is the acceptance; set this to
    /// cover the round trip (`ceil(rtt / 50 ms) + 1`; default
    /// [`DEFAULT_CLICK_SETTLE_TICKS`]). A correction before that which contradicts the
    /// prediction makes the click [`ClickOutcome::Rejected`] (already applied: no resync wait):
    /// another cursor stack, or a slot the click changed (or the clicked slot) holding another
    /// item or more of it than predicted. The menu's own updates do not: a new crafting,
    /// smithing or anvil result, a furnace burning its fuel, a hopper's flow, fewer of a
    /// predicted stack, more batches of a shift-clicked result. An unpredicted click
    /// ([`ContainerClick::predicted`] `false`) is never rejected (the server's updates are its
    /// result).
    pub fn set_click_settle_ticks(&mut self, ticks: u32) {
        self.settle = ticks.max(1);
    }

    /// The protocol version.
    #[must_use]
    pub fn version(&self) -> Version {
        self.version
    }

    /// The level of enchantment `name` (`sharpness` or `minecraft:sharpness`) on `stack`, on
    /// every version (1.8 / 1.12 numeric ids, 1.16.5 names, 26.x the server's enchantment
    /// registry from [`Inventory::set_registries_modern`]); 0 when it has none.
    #[must_use]
    pub fn enchantment_level(&self, stack: &crate::Stack, name: &str) -> i32 {
        let want = name.strip_prefix("minecraft:").unwrap_or(name);
        #[cfg(modern)]
        let registry: &[String] = self.reg26.enchantments();
        #[cfg(not(modern))]
        let registry: &[String] = &[];
        stack
            .enchantments(self.version)
            .iter()
            .find(|e| e.id.plain_name(registry) == Some(want))
            .map_or(0, |e| e.level)
    }

    /// The modern table set of this inventory's version (a placeholder for a legacy one: only
    /// modern code paths read it).
    #[cfg(modern)]
    #[inline]
    pub(crate) fn mv(&self) -> crate::tables::Mv {
        crate::tables::Mv::of(self.version).unwrap_or(crate::tables::Mv::ANY)
    }

    /// A new player entity (join, respawn, dimension change): everything is cleared,
    /// including the action counters; the server resends the inventory.
    /// The selected hotbar slot restarts at 0 too (a new `PlayerInventory`). A click still
    /// waiting for its confirm ends as [`ClickOutcome::TimedOut`].
    pub fn reset(&mut self) {
        // Results not drained yet stay: whoever clicked waits for them.
        let mut clicks = std::mem::take(&mut self.events.clicks);
        if let Some(p) = &self.pending {
            clicks.push(ClickResult {
                window_id: p.window_id,
                action: p.action,
                outcome: ClickOutcome::TimedOut,
            });
        }
        // the recipe book belongs to the connection, not to the player entity
        #[cfg(modern)]
        let reg26 = std::mem::take(&mut self.reg26);
        #[cfg(modern)]
        let w26 = std::mem::take(&mut self.w26);
        #[cfg(modern)]
        let recipes_raw = self.recipes_raw.take();
        #[cfg(modern)]
        let d26 = std::mem::take(&mut self.d26);
        *self = Inventory {
            timeout: self.timeout,
            settle: self.settle,
            trips: self.trips,
            resends: self.resends,
            book: std::mem::take(&mut self.book),
            hotbar_writes: self.hotbar_writes,
            tags16: self.tags16.take(),
            #[cfg(modern)]
            reg26,
            #[cfg(modern)]
            w26,
            #[cfg(modern)]
            recipes_raw,
            #[cfg(modern)]
            d26,
            creative16: self
                .creative16
                .take()
                .map(creative_legacy::CreativeLegacy::respawned),
            ..Inventory::empty(self.version)
        };
        self.events.player_changed = true;
        self.events.clicks = clicks;
    }

    /// Call once at the start of every client tick: resets the per-tick packet-order guard
    /// and ages the pending click.
    pub fn tick(&mut self) {
        self.flags = TickFlags::default();
        #[cfg(modern)]
        if self.drop_throttle > 0 {
            self.drop_throttle -= 1;
        }
        self.resends = self.resends.saturating_sub(1);
        if let Some((_, _, age)) = &mut self.given_up {
            *age = age.saturating_add(1);
        }
        if let Some(p) = &mut self.pending {
            p.age += 1;
            let p = *p;
            if let Some(since) = self.settling.as_ref().and_then(|s| s.doubt) {
                if p.age >= since + DOUBT_TICKS {
                    self.resolve_pending(ClickOutcome::Rejected);
                }
            } else if self.version.is_modern() && p.age >= self.settle {
                self.resolve_pending(ClickOutcome::Accepted);
            } else if let Some(r) = p
                .resent
                .filter(|r| p.age >= self.trips.limit().max(r.first + 3))
            {
                // the only cursor packet was the answer, as far as one can tell
                if r.single && self.resends == 0 {
                    self.trips.push(r.first);
                }
                self.given_up = Some((p.window_id, p.action, p.age));
                self.resolve_pending(ClickOutcome::Rejected);
            } else if p.age >= self.timeout {
                self.given_up = Some((p.window_id, p.action, p.age));
                self.resolve_pending(ClickOutcome::TimedOut);
            }
        }
        if let Some((_, age)) = &mut self.resync {
            *age += 1;
            if *age >= self.timeout {
                self.resync = None;
            }
        }
    }

    /// Takes the accumulated change flags and click results.
    pub fn drain_events(&mut self) -> Events {
        std::mem::take(&mut self.events)
    }
}
