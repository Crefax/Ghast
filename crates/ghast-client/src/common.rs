//! The version-agnostic layer: what the client core receives from and sends to the server,
//! independent of the protocol version.
//!
//! Each supported version (see [`crate::version`]) maps its generated packets to [`Inbound`]
//! and [`Outbound`] values. Only the packets the core or the behaviour needs are mapped; the
//! rest is dropped by the frame decoder's filter before it is decoded.

use bytes::Bytes;
use ghast_protocol::types::ByteString;
use uuid::Uuid;

/// A position or direction in world space.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Vec3 {
    /// East (+) / west (−).
    pub x: f64,
    /// Up (+) / down (−).
    pub y: f64,
    /// South (+) / north (−).
    pub z: f64,
}

impl Vec3 {
    /// A vector from its components.
    #[must_use]
    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Vec3 { x, y, z }
    }
}

/// The player's pose: feet position, look, motion and movement flags.
///
/// `yaw` / `pitch` are degrees in vanilla's convention (yaw is an unbounded `f32` like the
/// client's `Entity.yaw`; 0 = south, 90 = west; pitch 90 = straight down).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Pose {
    /// Feet position (bounding box minimum Y).
    pub pos: Vec3,
    /// Yaw in degrees.
    pub yaw: f32,
    /// Pitch in degrees.
    pub pitch: f32,
    /// Motion per tick.
    pub motion: Vec3,
    /// On ground as the client computes it (and sends it).
    pub on_ground: bool,
    /// Creative / ability flight.
    pub flying: bool,
    /// Sneaking (as sent with `entity_action`).
    pub sneaking: bool,
    /// Sprinting (as sent with `entity_action`).
    pub sprinting: bool,
}

impl Pose {
    /// Eye position: feet + 1.62 (1.54 while sneaking in 1.8; 1.16.5 uses a crouching pose
    /// with eyes at 1.27, see [`crate::GameVersion::sneak_eye_height`]).
    #[must_use]
    pub fn eyes(&self, eye_height: f64) -> Vec3 {
        Vec3::new(self.pos.x, self.pos.y + eye_height, self.pos.z)
    }
}

/// Movement keys held for the next movement step (the keyboard state in vanilla).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Controls {
    /// Walk forward (W).
    pub forward: bool,
    /// Walk backward (S).
    pub back: bool,
    /// Strafe left (A).
    pub left: bool,
    /// Strafe right (D).
    pub right: bool,
    /// Jump (space).
    pub jump: bool,
    /// Sneak (shift).
    pub sneak: bool,
    /// Sprint key (ctrl).
    pub sprint: bool,
}

impl Controls {
    /// No key held.
    pub const NONE: Controls = Controls {
        forward: false,
        back: false,
        left: false,
        right: false,
        jump: false,
        sneak: false,
        sprint: false,
    };
}

/// Where a chat message is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ChatPosition {
    /// A player chat message.
    Chat,
    /// A system message (command feedback, server announcements).
    System,
    /// The action bar above the hotbar.
    ActionBar,
    /// A value this client does not know.
    Other(i8),
}

impl ChatPosition {
    /// From the wire byte (same values in every supported version).
    #[must_use]
    pub fn from_wire(v: i8) -> Self {
        match v {
            0 => Self::Chat,
            1 => Self::System,
            2 => Self::ActionBar,
            v => Self::Other(v),
        }
    }
}

/// A chat message from the server. The text stays raw JSON until asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ChatMessage {
    /// The chat component as the server sent it (JSON).
    pub json: ByteString,
    /// Where it is shown.
    pub position: ChatPosition,
    /// Sender UUID (1.16+; `None` on 1.8 and for system messages with the nil UUID).
    pub sender: Option<Uuid>,
    /// 1.20.3+: the text already rendered from the NBT component (`json` is empty then), and
    /// the component itself where it is kept. One box: a JSON message clones and drops one
    /// `None`, and `ChatMessage` stays small (see the `death_fits_beside_the_tag` test).
    pub(crate) rendered: Option<Box<Rendered>>,
}

/// A chat message's text rendered from its NBT component (1.20.3+).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Rendered {
    /// The plain text, with legacy `§` codes kept.
    text: Box<str>,
    component: Kept,
}

/// What a rendered message has of its component (a copy, not a part of the receive buffer).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Kept {
    /// Nothing: only the text is known.
    Text,
    /// A 26.x system message's own, for [`ChatMessage::component`], [`ChatMessage::plain_with`]
    /// and [`ChatMessage::translation`].
    Sent(ghast_protocol::nbt::AnonNbt),
    /// 26.x player chat: the NBT of what the message's chat type makes of its parts. Nobody has
    /// read it yet: [`ChatMessage::component`] does.
    Made(Bytes),
}

impl Rendered {
    /// The component of a system message.
    fn system(&self) -> Option<&ghast_protocol::nbt::AnonNbt> {
        match &self.component {
            Kept::Sent(c) => Some(c),
            Kept::Text | Kept::Made(_) => None,
        }
    }
}

impl ChatMessage {
    /// A message from its JSON chat component.
    #[must_use]
    pub fn from_json(json: ByteString, position: ChatPosition, sender: Option<Uuid>) -> Self {
        ChatMessage {
            json,
            position,
            sender,
            rendered: None,
        }
    }

    /// A message already rendered to plain text (1.20.3+ NBT components).
    #[must_use]
    pub fn from_text(text: String, position: ChatPosition, sender: Option<Uuid>) -> Self {
        ChatMessage {
            json: ByteString::from_static(""),
            position,
            sender,
            rendered: Some(Box::new(Rendered {
                text: text.into_boxed_str(),
                component: Kept::Text,
            })),
        }
    }

    /// A 26.x player chat message: its plain text and the NBT of the component its chat type
    /// makes of the sender, the content and the target (read when somebody asks for it).
    #[cfg_attr(not(ghast_modern), allow(dead_code))]
    pub(crate) fn decorated(text: String, made: Bytes, sender: Option<Uuid>) -> Self {
        ChatMessage {
            json: ByteString::from_static(""),
            position: ChatPosition::Chat,
            sender,
            rendered: Some(Box::new(Rendered {
                text: text.into_boxed_str(),
                component: Kept::Made(made),
            })),
        }
    }

    /// A 26.x message from its NBT component: rendered now, the component kept (copied out
    /// of the receive buffer).
    #[cfg_attr(not(ghast_modern), allow(dead_code))]
    pub(crate) fn from_component(
        nbt: &ghast_protocol::nbt::AnonNbt,
        position: ChatPosition,
        sender: Option<Uuid>,
    ) -> Self {
        let mut own = nbt.clone();
        own.detach();
        ChatMessage {
            json: ByteString::from_static(""),
            position,
            sender,
            rendered: Some(Box::new(Rendered {
                text: ghast_protocol::chat::nbt_to_plain_text(nbt).into_boxed_str(),
                component: Kept::Sent(own),
            })),
        }
    }

    /// The message's component as the server sent it, with its colours, translation keys and
    /// hover texts: [`Component::to_json`] reads it as JSON on every version. A 26.x player
    /// message is the component its chat type makes of it, as the vanilla client shows it (e.g.
    /// `{"translate":"chat.type.text","with":[sender,message]}`).
    ///
    /// ```
    /// use ghast_client::ChatMessage;
    /// use ghast_client::common::ChatPosition;
    /// let json = r#"{"text":"Hi","color":"red"}"#;
    /// let msg = ChatMessage::from_json(json.into(), ChatPosition::System, None);
    /// assert_eq!(msg.component().to_json(), json);
    /// ```
    ///
    /// [`Component::to_json`]: ghast_protocol::chat::Component::to_json
    #[must_use]
    pub fn component(&self) -> ghast_protocol::chat::Component {
        use ghast_protocol::chat::Component;
        let Some(r) = self.rendered.as_deref() else {
            return Component::from_json(self.json.clone());
        };
        let nbt = match &r.component {
            Kept::Sent(c) => Some(c.clone()),
            // (parts nested so deep that they are no component together: the text)
            Kept::Made(b) => ghast_protocol::nbt::AnonNbt::from_bytes(b.clone()).ok(),
            Kept::Text => None,
        };
        nbt.map_or_else(|| Component::from_text(r.text.clone()), Component::from_nbt)
    }

    /// The message as plain text without `§` codes, with `translate` components rendered
    /// through a language table as the vanilla client shows them (`%s` / `%n$s` arguments,
    /// `fallback`, the key when the table lacks it); [`ChatMessage::plain`] instead writes
    /// each key followed by its arguments. 26.x player chat is already rendered through the
    /// server's chat types and is returned as [`ChatMessage::plain`] gives it.
    ///
    /// The game's language file is a game asset that ghast does not ship: load your own (the
    /// client's `en_us.json`, or a 1.8 – 1.12 `.lang` file), e.g.
    ///
    /// ```no_run
    /// # fn f(msg: &ghast_client::ChatMessage) -> std::io::Result<()> {
    /// let json = std::fs::read_to_string("en_us.json")?;
    /// let lang = ghast_client::lang::parse_language_json(&json)?;
    /// println!("{}", msg.plain_with(&lang));
    /// # Ok(()) }
    /// ```
    #[must_use]
    pub fn plain_with(&self, tr: &(impl crate::lang::Translate + ?Sized)) -> String {
        let text = match self.rendered.as_deref() {
            Some(r) => match r.system() {
                Some(c) => ghast_protocol::chat::nbt_to_plain_text_with(c, tr),
                None => r.text.to_string(),
            },
            None => ghast_protocol::chat::to_plain_text_with(&self.json, tr),
        };
        ghast_protocol::chat::strip_formatting(&text)
    }

    /// The message's translation key and its arguments as plain text, when the whole message
    /// is one `translate` component (most command feedback and server messages): language
    /// independent, no table needed. An argument that is itself a translation shows its key
    /// (render it with [`ChatMessage::plain_with`]).
    ///
    /// ```
    /// # fn f(msg: &ghast_client::ChatMessage) {
    /// if let Some(t) = msg.translation()
    ///     && t.key == "commands.list.players"
    /// {
    ///     let online = &t.args[2];
    ///     # let _ = online;
    /// }
    /// # }
    /// ```
    #[must_use]
    pub fn translation(&self) -> Option<ghast_protocol::chat::Translation> {
        let none = std::collections::HashMap::<String, String>::new();
        match self.rendered.as_deref() {
            Some(r) => ghast_protocol::chat::nbt_translation(r.system()?, &none),
            None => ghast_protocol::chat::json_translation(&self.json, &none),
        }
    }

    /// The message as plain text, with legacy `§` formatting codes kept.
    #[must_use]
    pub fn text(&self) -> String {
        match &self.rendered {
            Some(r) => r.text.to_string(),
            None => ghast_protocol::chat::to_plain_text(&self.json),
        }
    }

    /// The message as plain text without `§` formatting codes.
    #[must_use]
    pub fn plain(&self) -> String {
        ghast_protocol::chat::strip_formatting(&self.text())
    }
}

/// The number behind the `revision()` of a state (teams, scoreboard, HUD …): another one after
/// every change, and no two states of a process share one, so a state made anew (a join, an
/// interest switched off and on) differs from the one before it as well.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Revision(u64);

impl Default for Revision {
    fn default() -> Self {
        static STATES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let state = STATES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Revision(u64::from(state) << 32)
    }
}

impl Revision {
    #[inline]
    pub(crate) fn bump(&mut self) {
        self.0 = self.0.wrapping_add(1);
    }

    #[inline]
    pub(crate) fn get(self) -> u64 {
        self.0
    }
}

/// Two states are equal by what they hold, however they came to it.
impl PartialEq for Revision {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// Converts a chat component (JSON) to plain text without formatting codes.
#[must_use]
pub fn chat_to_plain(json: &str) -> String {
    ghast_protocol::chat::strip_formatting(&ghast_protocol::chat::to_plain_text(json))
}

/// `text` as a JSON text component.
pub(crate) fn text_json(text: &str) -> String {
    let mut s = String::with_capacity(text.len() + 12);
    s.push_str("{\"text\":\"");
    for c in text.chars() {
        match c {
            '"' => s.push_str("\\\""),
            '\\' => s.push_str("\\\\"),
            '\n' => s.push_str("\\n"),
            c if (c as u32) < 0x20 => s.push_str(&format!("\\u{:04x}", c as u32)),
            c => s.push(c),
        }
    }
    s.push_str("\"}");
    s
}

/// Game mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GameMode {
    /// Survival.
    #[default]
    Survival,
    /// Creative.
    Creative,
    /// Adventure.
    Adventure,
    /// Spectator.
    Spectator,
    /// A value this client does not know.
    Other(u8),
}

impl GameMode {
    /// From the wire value (the hardcore bit 0x08 of 1.8 is ignored).
    #[must_use]
    pub fn from_wire(v: u8) -> Self {
        match v & 0x07 {
            0 => Self::Survival,
            1 => Self::Creative,
            2 => Self::Adventure,
            3 => Self::Spectator,
            _ => Self::Other(v),
        }
    }
}

/// Player abilities (`abilities` packet).
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct Abilities {
    /// Raw flags: 1 invulnerable, 2 flying, 4 may fly, 8 creative (instant break).
    pub flags: i8,
    /// Flying speed (0.05 by default).
    pub flying_speed: f32,
    /// Walking speed (0.1 by default).
    pub walking_speed: f32,
}

impl Default for Abilities {
    fn default() -> Self {
        Abilities {
            flags: 0,
            flying_speed: 0.05,
            walking_speed: 0.1,
        }
    }
}

impl Abilities {
    /// The server allows flight.
    #[must_use]
    pub fn may_fly(&self) -> bool {
        self.flags & 4 != 0
    }

    /// The server says the player is flying.
    #[must_use]
    pub fn flying(&self) -> bool {
        self.flags & 2 != 0
    }

    /// The server says the player takes no damage (creative, spectator).
    #[must_use]
    pub fn invulnerable(&self) -> bool {
        self.flags & 1 != 0
    }

    /// The server says the player builds as in creative (`abilities.creativeMode`).
    #[must_use]
    pub(crate) fn creative_mode(&self) -> bool {
        self.flags & 8 != 0
    }
}

/// Health, food and saturation (`update_health`).
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct Health {
    /// Health points (20 = full; ≤ 0 = dead).
    pub health: f32,
    /// Food level 0 … 20.
    pub food: i32,
    /// Food saturation.
    pub saturation: f32,
    /// Absorption hearts (the player entity data's absorption amount; not part of
    /// `update_health`, kept from our own `entity_metadata` on every version without entity
    /// tracking, refreshed once per behaviour tick).
    pub absorption: f32,
}

impl Default for Health {
    fn default() -> Self {
        Health {
            health: 20.0,
            food: 20,
            saturation: 5.0,
            absorption: 0.0,
        }
    }
}

/// The player's experience as the HUD shows it (`experience`; [`crate::TickContext::experience`]).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[non_exhaustive]
pub struct Experience {
    /// The level (the number above the bar).
    pub level: i32,
    /// How far the bar is filled to the next level, 0 – 1.
    pub progress: f32,
    /// Experience points gathered in all.
    pub total: i32,
}

impl Experience {
    /// As in the packet.
    #[must_use]
    pub const fn new(level: i32, progress: f32, total: i32) -> Self {
        Experience {
            level,
            progress,
            total,
        }
    }
}

/// The weather of the client's world ([`crate::TickContext::weather`]), as the server's game
/// events set it: vanilla servers fade both levels in and out by 0.01 a tick.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[non_exhaustive]
pub struct Weather {
    /// How hard it rains (or snows), 0 – 1.
    pub rain: f32,
    /// The thunder level, 0 – 1, as sent; the client darkens the sky by
    /// [`Weather::thunder_drawn`].
    pub thunder: f32,
}

impl Weather {
    /// The thunder level the client draws with (`getThunderLevel`: thunder times rain).
    #[must_use]
    pub fn thunder_drawn(&self) -> f32 {
        self.thunder * self.rain
    }

    /// A weather game event: 1 starts the rain at level 0 (the server raises it from there), 2
    /// stops it at level 1, 7 and 8 set the levels.
    pub(crate) fn event(&mut self, reason: u8, value: f32) {
        let level = if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        };
        match reason {
            1 => self.rain = 0.0,
            2 => self.rain = 1.0,
            7 => self.rain = level,
            8 => self.thunder = level,
            _ => {}
        }
    }
}

/// The world's time (`update_time`), counted on between the server's updates like the
/// vanilla client does (the server sends one a second).
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct WorldTime {
    /// Game time: the ticks the world has run (the packet's `age`).
    pub age: i64,
    /// The dimension's day clock in ticks, days included (`time_of_day + 24000 * day`);
    /// `None` when the dimension has no day (26.x: the nether) or the server sent none.
    pub day_time: Option<i64>,
    /// Day clock ticks per game tick: 1 normally, 0 while the day stands still (the
    /// `doDaylightCycle` / `advance_time` game rule off, or a paused 26.x clock).
    pub day_rate: f32,
}

impl WorldTime {
    /// The time of day, `0..24000` (0 = sunrise, 6000 = noon, 18000 = midnight).
    #[must_use]
    pub fn time_of_day(&self) -> Option<i64> {
        self.day_time.map(|t| t.rem_euclid(24000))
    }

    /// The day number (`day_time / 24000`).
    #[must_use]
    pub fn day(&self) -> Option<i64> {
        self.day_time.map(|t| t.div_euclid(24000))
    }

    /// The day stands still (`day_rate` is 0).
    #[must_use]
    pub fn day_frozen(&self) -> bool {
        self.day_rate == 0.0
    }
}

/// The server's tick rate (1.20.3+ `ticking_state` / `ticking_step`, the `/tick` command) as
/// the vanilla client's `TickRateManager` holds it. While the game is frozen and no steps are
/// left, the vanilla client stops its world's game time and other entities (the player still
/// moves); see [`crate::TickContext::tick_rate`].
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct TickRate {
    /// Ticks per second the server runs at (20 normally; at least 1).
    pub rate: f32,
    /// `/tick freeze` is on.
    pub frozen: bool,
    /// Frozen ticks still to run (`/tick step`), counted down once per client tick.
    pub frozen_steps: i32,
}

impl Default for TickRate {
    fn default() -> Self {
        TickRate {
            rate: 20.0,
            frozen: false,
            frozen_steps: 0,
        }
    }
}

impl TickRate {
    /// `TickRateManager.tick`: whether this client tick runs the game elements (not frozen,
    /// or a step left), counting a step down.
    #[inline]
    pub(crate) fn tick(&mut self) -> bool {
        let steps = self.frozen_steps > 0;
        if steps {
            self.frozen_steps -= 1;
        }
        !self.frozen || steps
    }

    /// The client's tick length while the game runs normally
    /// (`TickRateManager.millisecondsPerTick`, never below 50 ms in the vanilla client's
    /// timer). ghast keeps its own 50 ms tick.
    #[must_use]
    pub fn millis_per_tick(&self) -> f32 {
        let nanos = (1_000_000_000.0_f64 / f64::from(self.rate.max(1.0))) as i64;
        nanos as f32 / 1_000_000.0
    }
}

/// One clock of a [`TimeUpdate`]: a 26.x world clock (its `minecraft:world_clock` network id)
/// or, on 1.8 – 1.16.5, the world's single day ([`ClockUpdate::LEGACY_DAY`]).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[non_exhaustive]
pub struct ClockUpdate {
    /// Clock id.
    pub id: i32,
    /// Ticks of the clock.
    pub total_ticks: i64,
    /// Fraction of a tick (rates other than whole numbers).
    pub partial_tick: f32,
    /// Clock ticks per game tick (0 = stands still).
    pub rate: f32,
}

impl ClockUpdate {
    /// The id of the legacy day.
    pub const LEGACY_DAY: i32 = -1;
}

/// `update_time` as the core reads it: the game time and the clocks it sets (at most
/// [`TimeUpdate::MAX_CLOCKS`]; vanilla has two, further ones are dropped).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[non_exhaustive]
pub struct TimeUpdate {
    /// Game time.
    pub age: i64,
    /// The clocks, `clocks[..len]`.
    pub clocks: [ClockUpdate; TimeUpdate::MAX_CLOCKS],
    /// Number of clocks.
    pub len: u8,
}

impl TimeUpdate {
    /// Clocks one update carries.
    pub const MAX_CLOCKS: usize = 3;

    /// 1.8 – 1.16.5: `age` and the day's `time`, negative while the daylight cycle is off
    /// (vanilla's `WorldClient.setWorldTime`).
    #[must_use]
    pub fn legacy(age: i64, time: i64) -> TimeUpdate {
        let mut u = TimeUpdate {
            age,
            ..TimeUpdate::default()
        };
        u.push(ClockUpdate {
            id: ClockUpdate::LEGACY_DAY,
            total_ticks: time.wrapping_abs(),
            partial_tick: 0.0,
            rate: if time < 0 { 0.0 } else { 1.0 },
        });
        u
    }

    /// Adds a clock (dropped when full).
    pub fn push(&mut self, c: ClockUpdate) {
        if let Some(slot) = self.clocks.get_mut(usize::from(self.len)) {
            *slot = c;
            self.len += 1;
        }
    }

    /// 26.x `update_time` body: `age` (long), then a map of world clock (var-int id) to state
    /// (var-long ticks, float partial tick, float rate). Decoded in place, nothing allocated.
    ///
    /// # Errors
    /// A malformed body.
    pub fn decode_modern(body: &bytes::Bytes) -> Result<TimeUpdate, ghast_protocol::DecodeError> {
        let mut r = ghast_protocol::Reader::new(body);
        let mut u = TimeUpdate {
            age: r.read_i64()?,
            ..TimeUpdate::default()
        };
        let n = r.read_varint()?;
        for _ in 0..n.max(0) {
            let c = ClockUpdate {
                id: r.read_varint()?,
                total_ticks: r.read_varlong()?,
                partial_tick: r.read_f32()?,
                rate: r.read_f32()?,
            };
            u.push(c);
        }
        Ok(u)
    }

    /// The clocks.
    #[must_use]
    pub fn clocks(&self) -> &[ClockUpdate] {
        &self.clocks[..usize::from(self.len)]
    }
}

/// The client's clocks (vanilla `ClientClockManager`; the legacy day is one of them).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Clocks {
    known: bool,
    age: i64,
    last: i64,
    /// The game time of the server's last update, as sent (not counted on).
    server_age: i64,
    len: u8,
    c: [ClockUpdate; Clocks::CAP],
}

impl Clocks {
    /// The game time of the server's last `update_time` (`None` before the first one).
    pub(crate) fn server_age(&self) -> Option<i64> {
        self.known.then_some(self.server_age)
    }

    const CAP: usize = 4;

    /// An `update_time` arrived (the clocks move on each tick from then on).
    pub(crate) fn known(&self) -> bool {
        self.known
    }

    /// One client tick (`ClientLevel.tickTime`): game time + 1, the clocks follow.
    #[inline]
    pub(crate) fn tick(&mut self) {
        if self.known {
            self.age = self.age.wrapping_add(1);
            self.advance();
        }
    }

    /// `ClientClockManager.tick`: each clock moves by the game time passed times its rate.
    fn advance(&mut self) {
        let d = self.age.wrapping_sub(self.last);
        self.last = self.age;
        for c in &mut self.c[..usize::from(self.len)] {
            let t = f64::from(c.partial_tick) + d as f64 * f64::from(c.rate);
            // Mth.floor(double) -> int
            let i = t as i32;
            let whole = if t < f64::from(i) {
                i.wrapping_sub(1)
            } else {
                i
            };
            c.partial_tick = (t - f64::from(whole)) as f32;
            c.total_ticks = c.total_ticks.wrapping_add(i64::from(whole));
        }
    }

    /// `handleSetTime`: the game time, the clocks moved up to it, then the sent states.
    pub(crate) fn apply(&mut self, u: &TimeUpdate) {
        if !self.known {
            self.known = true;
            self.last = u.age;
        }
        self.age = u.age;
        self.server_age = u.age;
        self.advance();
        for s in u.clocks() {
            let n = usize::from(self.len);
            match self.c[..n].iter_mut().find(|c| c.id == s.id) {
                Some(c) => *c = *s,
                None if n < Clocks::CAP => {
                    self.c[n] = *s;
                    self.len += 1;
                }
                None => {}
            }
        }
    }

    /// The time with `day` as the day clock (`None` before the first update).
    pub(crate) fn world_time(&self, day: Option<i32>) -> Option<WorldTime> {
        if !self.known {
            return None;
        }
        let c = day.and_then(|id| self.c[..usize::from(self.len)].iter().find(|c| c.id == id));
        Some(WorldTime {
            age: self.age,
            day_time: c.map(|c| c.total_ticks),
            day_rate: c.map_or(0.0, |c| c.rate),
        })
    }
}

/// Relative-teleport flag bits of the server's position packet.
pub mod teleport_flags {
    /// X is relative.
    pub const X: i8 = 0x01;
    /// Y is relative.
    pub const Y: i8 = 0x02;
    /// Z is relative.
    pub const Z: i8 = 0x04;
    /// Yaw is relative.
    pub const YAW: i8 = 0x08;
    /// Pitch is relative.
    pub const PITCH: i8 = 0x10;
}

/// A server teleport (position packet), before it is applied to the pose.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[non_exhaustive]
pub struct Teleport {
    /// X (absolute or relative, see `flags`).
    pub x: f64,
    /// Y.
    pub y: f64,
    /// Z.
    pub z: f64,
    /// Yaw.
    pub yaw: f32,
    /// Pitch.
    pub pitch: f32,
    /// [`teleport_flags`] bits.
    pub flags: i8,
    /// Teleport id to confirm (1.9+).
    pub teleport_id: Option<i32>,
    /// Every relative bit as on the wire: `flags` (bits 0 – 4) plus, from 1.21.2 on, 5 – 7
    /// delta X / Y / Z relative and 8 "rotate the delta".
    pub relative: u32,
    /// The motion the teleport sets (1.21.2+; zero before).
    pub delta: Vec3,
}

/// Login-state packets from the server, common to every version.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum LoginInbound {
    /// The server refused the login (chat JSON).
    Disconnect(ByteString),
    /// Online mode: the server asks for encryption.
    EncryptionRequest {
        /// Server id (usually empty) for the session hash.
        server_id: ByteString,
        /// The server's RSA public key (DER).
        public_key: Bytes,
        /// Token to encrypt and send back.
        verify_token: Bytes,
    },
    /// The server asks for encryption without a session-server check (1.20.5+
    /// `shouldAuthenticate = false`): the client encrypts and skips the `join` call, so an
    /// offline account can answer it too.
    EncryptionRequestUnauthenticated {
        /// Server id (usually empty).
        server_id: ByteString,
        /// The server's RSA public key (DER).
        public_key: Bytes,
        /// Token to encrypt and send back.
        verify_token: Bytes,
    },
    /// Compression starts with the next packet.
    Compress(i32),
    /// Login finished; the connection is in the play state.
    Success {
        /// The player's UUID as the server assigned it.
        uuid: Option<Uuid>,
        /// The player's name.
        username: ByteString,
    },
    /// A login plugin request (1.13+): answered with "not understood" unless
    /// [`crate::Client::on_login_plugin_request`] answers it.
    PluginRequest {
        /// Message id to answer.
        message_id: i32,
        /// Channel name.
        channel: ByteString,
        /// The request's data.
        data: Bytes,
    },
    /// The server asks for a cookie (1.20.5+): answered with none.
    CookieRequest(ByteString),
    /// 26.4+ `key`: the server starts the X25519 key exchange (online-mode servers; offline ones
    /// skip it). The client answers with its own key and the integrity signature, after posting
    /// the join digest to the session server when `should_authenticate`.
    KeyExchange {
        /// The exchange's salt.
        salt: i64,
        /// The server's name in the exchange (`"server"` on vanilla).
        server_id: ByteString,
        /// The server's X25519 public key (X.509).
        server_key: Bytes,
        /// The client must post the join digest to the session server.
        should_authenticate: bool,
    },
    /// 26.4+ `setup_compression`: the threshold a later compression switch uses (nothing
    /// changes yet).
    SetupCompression(i32),
    /// 26.4+ `apply_options`: switches the connection's framing on: inbound at once, then the
    /// `options_applied` answer in the old framing, then outbound.
    ApplyOptions(ConnectionSwitch),
    /// 26.4+ `login_finished` with its connection options, switched like
    /// [`LoginInbound::ApplyOptions`] around the `login_acknowledged` answer; the configuration
    /// state starts.
    Finished {
        /// The player's UUID as the server assigned it.
        uuid: Uuid,
        /// The player's name.
        username: ByteString,
        /// What the acknowledgement switches on.
        switch: ConnectionSwitch,
    },
}

/// What a 26.4+ `apply_options` / `login_finished` switches on (`ConnectionOptionsPacket` flags).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct ConnectionSwitch {
    /// Encryption with the keys of the key exchange.
    pub encryption: bool,
    /// Compression with the threshold of the last `setup_compression` (0 without one).
    pub compression: bool,
}

impl ConnectionSwitch {
    /// The flags `encryption` and `compression`.
    #[must_use]
    pub const fn new(encryption: bool, compression: bool) -> Self {
        Self {
            encryption,
            compression,
        }
    }
}

/// A data pack the server offers as known (configuration `select_known_packs`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct KnownPack {
    /// Namespace (`minecraft`).
    pub namespace: ByteString,
    /// Pack id (`core`).
    pub id: ByteString,
    /// Pack version (the game version, e.g. `26.1.2`).
    pub version: ByteString,
}

/// Configuration-state packets from the server the client reacts to (1.20.2+).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum ConfigInbound {
    /// Keep-alive to echo.
    KeepAlive(i64),
    /// Ping to answer with a pong.
    Ping(i32),
    /// Configuration is done: answer and enter play.
    Finish,
    /// The server ends the connection (plain text).
    Disconnect(String),
    /// The packs the server can skip sending data for.
    SelectKnownPacks(Vec<KnownPack>),
    /// A registry (`registry_data`), kept raw for the world and the wire layer.
    RegistryData(ghast_protocol::RawPacket),
    /// A server resource pack ([`crate::packs`]).
    ResourcePackPush(Box<crate::packs::ResourcePackOffer>),
    /// The server removes a resource pack (`None`: all of them).
    ResourcePackPop(Option<Uuid>),
    /// The server asks for a cookie.
    CookieRequest(ByteString),
    /// The server's code of conduct (26.x): the player accepts it to continue.
    CodeOfConduct(String),
    /// The server sends the client to another server (`host:port`): the session ends with
    /// [`crate::SessionEnd::Transferred`] (followed with [`crate::Client::follow_transfers`]).
    Transfer(String),
    /// The server shows a dialog (26.1+, see [`crate::dialog`]).
    ShowDialog(Box<crate::dialog::Dialog>),
    /// The server closes the open dialog.
    ClearDialog,
}

/// Configuration-state packets the client writes (1.20.2+).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum ConfigOutbound {
    /// Keep-alive answer.
    KeepAlive(i64),
    /// Pong.
    Pong(i32),
    /// Acknowledge the end of configuration.
    Finish,
    /// The packs the client knows too.
    SelectKnownPacks(Vec<KnownPack>),
    /// Resource pack status (see [`Outbound::ResourcePackStatus`]).
    ResourcePackStatus {
        /// Pack id.
        id: Uuid,
        /// Status.
        result: i32,
    },
    /// Cookie answer.
    CookieResponse {
        /// Key.
        key: ByteString,
    },
    /// Accept the code of conduct.
    AcceptCodeOfConduct,
    /// The client brand.
    Brand(String),
    /// A plugin message (see [`Outbound::PluginMessage`]).
    PluginMessage(crate::plugin_channel::PluginMessage),
    /// Client settings.
    Settings(ClientSettings),
    /// A dialog button's custom action (26.1+, see [`Outbound::CustomClickAction`]).
    CustomClickAction {
        /// Action id.
        id: String,
        /// Payload tag.
        payload: Option<ghast_protocol::nbt::AnonNbt>,
    },
}

/// Static information from the join game packet.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct JoinGame {
    /// The player's entity id.
    pub entity_id: i32,
    /// Game mode.
    pub game_mode: GameMode,
    /// Dimension: the 1.8 id (−1 nether, 0 overworld, 1 end) as a string, or the 1.16 world
    /// name (e.g. `minecraft:overworld`).
    pub dimension: String,
    /// Hardcore world.
    pub hardcore: bool,
    /// 1.16: the dimension codec and dimension type NBT, kept raw (not parsed).
    pub dimension_nbt: Option<(ghast_protocol::nbt::RawNbt, ghast_protocol::nbt::RawNbt)>,
    /// 1.16: the respawn screen is shown (false = immediate respawn gamerule).
    pub respawn_screen: bool,
}

/// Clientbound play packets the core understands, common to every version.
// `repr(u8)`: the tag is a byte of its own. Left alone, rustc keeps it inside a `String` of the
// largest variant whenever the others fit beside that, and every `match` and drop then decodes a
// 64-bit value (about 40 instructions per plain engine tick).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
#[repr(u8)]
pub enum Inbound {
    /// Keep-alive to echo.
    KeepAlive(i64),
    /// Join game (also sent again on a proxy server switch).
    JoinGame(JoinGame),
    /// Respawn / dimension change.
    Respawn {
        /// Dimension key (see [`JoinGame::dimension`]).
        dimension: String,
        /// Game mode after the respawn.
        game_mode: GameMode,
        /// 1.20.2+ data kept from the old player: bit 1 attributes, bit 2 entity data (the
        /// last sent input and sprinting); 0 before.
        keep: u8,
    },
    /// Server teleport / position correction.
    Teleport(Teleport),
    /// Chat message.
    Chat(ChatMessage),
    /// The server ends the session (chat JSON).
    Disconnect(ByteString),
    /// Health, food and saturation.
    Health(Health),
    /// The world's time (`update_time`).
    Time(TimeUpdate),
    /// Abilities.
    Abilities(Abilities),
    /// The server selects a hotbar slot.
    HeldSlot(i8),
    /// Game state change (`reason`, `value`), e.g. reason 3 = game mode.
    GameState {
        /// Reason id (same numbering in all supported versions).
        reason: u8,
        /// Value.
        value: f32,
    },
    /// Window confirm transaction.
    Transaction {
        /// Window id.
        window_id: i8,
        /// Action number.
        action: i16,
        /// Accepted.
        accepted: bool,
    },
    /// A window opened.
    OpenWindow(i32),
    /// The open window was closed by the server.
    CloseWindow(i32),
    /// Compression threshold change in the play state (1.8).
    SetCompression(i32),
    /// Entity velocity (blocks per tick; the wire's 1/8000 units converted).
    Velocity {
        /// The entity.
        entity_id: i32,
        /// Motion per tick.
        motion: Vec3,
    },
    /// The player motion an explosion adds.
    ExplosionPush(Vec3),
    /// 26.4+ `add_entity_motion`: an impulse added to an entity's motion (explosions push the
    /// player and the vehicle it controls with it).
    AddVelocity {
        /// The entity.
        entity_id: i32,
        /// The impulse (blocks per tick).
        impulse: Vec3,
    },
    /// Movement speed attribute of an entity (entity properties packet).
    MovementSpeed {
        /// The entity.
        entity_id: i32,
        /// Base value.
        base: f64,
        /// Modifiers `(uuid, amount, operation)` in packet order.
        modifiers: Vec<(Uuid, f64, i8)>,
    },
    /// The attributes of an entity the core reads (1.9 – 1.16 entity properties packet):
    /// base and modifiers `(uuid, amount, operation)` in packet order, when the packet has them.
    LegacyAttributes {
        /// The entity.
        entity_id: i32,
        /// `generic.movement_speed`.
        movement_speed: Option<LegacyAttribute>,
        /// `generic.attack_speed`.
        attack_speed: Option<LegacyAttribute>,
    },
    /// [`Inbound::LegacyAttributes`] with the values the HUD shows (1.8 – 1.16.5 entity
    /// properties packet).
    LivingAttributes {
        /// The entity.
        entity_id: i32,
        /// `generic.movement_speed`.
        movement_speed: Option<LegacyAttribute>,
        /// `generic.attack_speed` (1.9+).
        attack_speed: Option<LegacyAttribute>,
        /// The value of `generic.max_health`.
        max_health: Option<f32>,
        /// The value of `generic.armor` (1.9+).
        armor: Option<f32>,
    },
    /// The player's experience (`experience`).
    Experience(Experience),
    /// A status effect was applied to an entity.
    EffectApplied(StatusEffect),
    /// The world's spawn point.
    SpawnPoint(SpawnPoint),
    /// A player died (1.8 – 1.16 `combat_event` "entity dead", 1.17+ `player_combat_kill`).
    Death(Death),
    /// 26.x `damage_event`: an entity was hurt (with the damage source).
    Damage(Hurt),
    /// A scoreboard team packet (decoded with [`crate::Interests::TEAMS`]; parsed by the engine
    /// into [`crate::teams::Teams`]).
    Teams(crate::teams::TeamsPacket),
    /// A scoreboard objective, score or display slot packet (decoded with
    /// [`crate::Interests::SCOREBOARD`]; parsed by the engine into
    /// [`crate::scoreboard::Scoreboard`]).
    Scoreboard(crate::scoreboard::ScoreboardPacket),
    /// A map item's data (decoded with [`crate::Interests::MAPS`]; parsed by the engine into
    /// [`crate::maps::Maps`]).
    Map(crate::maps::MapPacket),
    /// A status effect ended.
    EffectRemoved {
        /// The entity.
        entity_id: i32,
        /// Effect id (classic numbering, see [`ActiveEffect::id`]).
        id: i32,
    },
    /// Entity status (e.g. 9 = our item use finished).
    EntityStatus {
        /// The entity.
        entity_id: i32,
        /// Status id.
        status: i8,
    },
    /// `set_cooldown` (1.9+): an item (1.12.2, 1.16.5) or cooldown group (26.x) cools down for
    /// `ticks`; 0 removes its cooldown (see [`crate::cooldown`]).
    ItemCooldown {
        /// The item or group.
        key: crate::cooldown::CooldownKey,
        /// Its length in ticks (0: removed).
        ticks: i32,
    },
    /// Movement attributes of an entity (1.20.5+ registry attributes; only the ones movement
    /// reads are kept).
    Attributes {
        /// The entity.
        entity_id: i32,
        /// The attributes in packet order.
        attributes: Vec<AttributeUpdate>,
    },
    /// The server's ping (1.17+): answered with a pong.
    Ping(i32),
    /// A chunk batch starts (1.20.2+).
    ChunkBatchStart,
    /// A chunk batch ended with this many chunks (1.20.2+): answered with the chunks per tick.
    ChunkBatchFinished(i32),
    /// The server moves the connection back to the configuration state (1.20.2+).
    StartConfiguration,
    /// A server resource pack with an id (1.20.3+; [`crate::packs`]).
    ResourcePackPush(Box<crate::packs::ResourcePackOffer>),
    /// The server removes a resource pack (1.20.3+; `None`: all of them).
    ResourcePackPop(Option<Uuid>),
    /// The server asks for a cookie (1.20.5+).
    CookieRequest(ByteString),
    /// The server sends the client to another server (1.20.5+ `transfer`): the session ends
    /// with [`crate::SessionEnd::Transferred`] (followed with [`crate::Client::follow_transfers`]).
    Transfer {
        /// Target host.
        host: String,
        /// Target port.
        port: u16,
    },
    /// The server stores a cookie (1.20.5+).
    StoreCookie {
        /// Key.
        key: ByteString,
        /// Value.
        value: Bytes,
    },
    /// A rotation-only server turn (1.21.2+ `player_rotation`).
    Rotate {
        /// Yaw (added when `relative_yaw`).
        yaw: f32,
        /// Pitch (added when `relative_pitch`).
        pitch: f32,
        /// Yaw is relative.
        relative_yaw: bool,
        /// Pitch is relative.
        relative_pitch: bool,
    },
    /// The server turns the player to face a point (1.13+ `face_player` / `player_look_at`,
    /// `tp … facing`): applied like a mouse-free turn, answered by the next movement packet.
    FaceAt {
        /// Look from the eyes (`true`) or the feet.
        from_eyes: bool,
        /// The target point the server sent.
        target: [f64; 3],
        /// The entity to face instead, with its anchor (`true` = eyes), when it is known to
        /// the client (else `target`).
        entity: Option<(i32, bool)>,
    },
    /// The server's tick rate and freeze state (1.20.3+ `ticking_state`).
    TickingState {
        /// Ticks per second.
        rate: f32,
        /// Frozen.
        frozen: bool,
    },
    /// Frozen ticks to run (1.20.3+ `ticking_step`, `/tick step`; 0 stops a step).
    TickingStep(i32),
    /// The server shows a dialog (26.1+ `show_dialog`, only with
    /// [`crate::Interests::DIALOGS`]).
    ShowDialog(std::sync::Arc<crate::dialog::Dialog>),
    /// The server closes the open dialog (`clear_dialog`).
    ClearDialog,
    /// A boss bar operation (1.9+ `boss_bar`, only with [`crate::Interests::HUD`]).
    BossBar(crate::hud::BossBarOp),
    /// A title operation (`title`, 26.x `set_title_text` / `set_subtitle_text` /
    /// `set_titles_animation` / `clear_titles`; only with [`crate::Interests::HUD`]).
    Title(crate::hud::TitleOp),
    /// An action bar message (1.12 / 1.16.5 `title` action, 26.x `set_action_bar_text`; only
    /// with [`crate::Interests::HUD`]). Chat messages at [`ChatPosition::ActionBar`] show there
    /// too.
    ActionBar(crate::hud::Text),
    /// The tab list's header and footer (`playerlist_header`, only with
    /// [`crate::Interests::HUD`]); `None` where the version's client drops an empty one.
    TabList {
        /// Header.
        header: Option<crate::hud::Text>,
        /// Footer.
        footer: Option<crate::hud::Text>,
    },
    /// The answer to a tab-completion request (`tab_complete` / `command_suggestions`).
    TabComplete(crate::hud::TabCompleteResponse),
    /// The server opens the sign editor (`open_sign_entity`; see [`crate::sign`]).
    OpenSign(crate::sign::SignEditor),
    /// 1.8 / 1.12: an entity went to sleep in the bed at `bed` (`bed` packet; 1.13+ use the
    /// entity data instead).
    UseBed {
        /// The sleeping entity.
        entity_id: i32,
        /// The bed (its head block).
        bed: ghast_protocol::BlockPos,
    },
    /// An entity woke up (`animation` 2, 26.3+ 0). 26.3+ receive it only while our player sleeps or
    /// with entity tracking.
    WakeUp(i32),
    /// An entity swings an arm (`animation` 0 / 3, up to 26.2; the other animations are not
    /// decoded).
    ArmSwing {
        /// The entity.
        entity_id: i32,
        /// The off hand's arm (1.9+).
        off_hand: bool,
    },
    /// The client looks through this entity from now on (`camera` / `set_camera`; its own id: its
    /// own eyes again). The server sends it to spectators.
    SetCamera(i32),
}

/// One attribute of a 1.9 – 1.16 entity properties packet: base and modifiers
/// `(uuid, amount, operation)` in packet order.
pub type LegacyAttribute = (f64, Vec<(Uuid, f64, i8)>);

/// One entry of a 1.20.5+ attributes packet.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct AttributeUpdate {
    /// Registry name without namespace (`movement_speed`, `step_height`, …).
    pub name: &'static str,
    /// Base value.
    pub base: f64,
    /// Modifiers `(id, amount, operation)` in packet order.
    pub modifiers: Vec<(ByteString, f64, i8)>,
}

/// The player went to sleep or woke up ([`crate::TickEvents::sleep`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SleepEvent {
    /// The server put the player in the bed at this position (its head block): 1.8 / 1.12
    /// `bed` packet, 1.16.5+ our sleeping position in the entity data. The client put the
    /// player on the bed (see [`crate::TickContext::sleeping`]). Told again for the new player
    /// of a respawn that copies the sleeping position (1.16.5 always, 26.x with the entity
    /// data), at its first tick; servers wake a player they move, so it is rarely seen.
    FellAsleep(ghast_protocol::BlockPos),
    /// The player woke up (the server's wake-up `animation`, or on 1.16.5+ the sleeping position
    /// cleared, whichever comes first; the server's teleport to the stand-up position follows).
    WokeUp,
}

/// Sneak / sprint `entity_action` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum EntityAction {
    /// Start sneaking.
    StartSneaking,
    /// Stop sneaking.
    StopSneaking,
    /// Start sprinting.
    StartSprinting,
    /// Stop sprinting.
    StopSprinting,
    /// Start gliding with an elytra (1.9+ `START_FALL_FLYING`; ghast sends it on 26.1).
    StartFallFlying,
    /// The mount jump ended (`STOP_RIDING_JUMP`, 1.9+; not on the wire on 1.8). Its start
    /// carries a strength and is [`Outbound::RidingJump`].
    StopRidingJump,
    /// Leave the bed (`STOP_SLEEPING`: the sleep screen's "Leave Bed" button,
    /// [`crate::TickContext::leave_bed`]).
    LeaveBed,
}

/// The one movement packet of a tick.
///
/// `horizontal_collision` is sent from 1.21.2 on (always `false` for older versions).
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum MovePacket {
    /// `flying` (C03): only on-ground.
    Flying {
        /// On ground.
        on_ground: bool,
        /// Horizontal collision (1.21.2+).
        horizontal_collision: bool,
    },
    /// `position` (C04).
    Position {
        /// Feet position.
        pos: Vec3,
        /// On ground.
        on_ground: bool,
        /// Horizontal collision (1.21.2+).
        horizontal_collision: bool,
    },
    /// `look` (C05).
    Look {
        /// Yaw.
        yaw: f32,
        /// Pitch.
        pitch: f32,
        /// On ground.
        on_ground: bool,
        /// Horizontal collision (1.21.2+).
        horizontal_collision: bool,
    },
    /// `position_look` (C06).
    PositionLook {
        /// Feet position.
        pos: Vec3,
        /// Yaw.
        yaw: f32,
        /// Pitch.
        pitch: f32,
        /// On ground.
        on_ground: bool,
        /// Horizontal collision (1.21.2+).
        horizontal_collision: bool,
    },
}

impl MovePacket {
    /// The 1.8 trace name (`C03` … `C06`).
    #[must_use]
    pub fn trace_id(&self) -> &'static str {
        match self {
            Self::Flying { .. } => "C03",
            Self::Position { .. } => "C04",
            Self::Look { .. } => "C05",
            Self::PositionLook { .. } => "C06",
        }
    }
}

/// Client settings (`settings` packet), sent right after join game like vanilla.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ClientSettings {
    /// Locale, e.g. `en_US` (1.8) / `en_us` (1.16).
    pub locale: String,
    /// View distance in chunks.
    pub view_distance: i8,
    /// Chat visibility: 0 full, 1 commands only, 2 hidden.
    pub chat_mode: i8,
    /// Chat colours.
    pub chat_colors: bool,
    /// Displayed skin parts (bit mask; 0x7f = all).
    pub skin_parts: u8,
    /// Main hand (1.9+): 0 left, 1 right.
    pub main_hand: i32,
}

impl ClientSettings {
    /// The locale, e.g. `en_US` (1.8) / `en_us` (1.16).
    #[must_use]
    pub fn with_locale(mut self, locale: impl Into<String>) -> Self {
        self.locale = locale.into();
        self
    }

    /// The view distance in chunks.
    #[must_use]
    pub const fn with_view_distance(mut self, chunks: i8) -> Self {
        self.view_distance = chunks;
        self
    }

    /// Chat visibility: 0 full, 1 commands only, 2 hidden.
    #[must_use]
    pub const fn with_chat_mode(mut self, mode: i8) -> Self {
        self.chat_mode = mode;
        self
    }

    /// Chat colours.
    #[must_use]
    pub const fn with_chat_colors(mut self, on: bool) -> Self {
        self.chat_colors = on;
        self
    }

    /// Displayed skin parts (bit mask; 0x7f = all).
    #[must_use]
    pub const fn with_skin_parts(mut self, mask: u8) -> Self {
        self.skin_parts = mask;
        self
    }

    /// Main hand (1.9+): 0 left, 1 right.
    #[must_use]
    pub const fn with_main_hand(mut self, hand: i32) -> Self {
        self.main_hand = hand;
        self
    }
}

impl Default for ClientSettings {
    fn default() -> Self {
        ClientSettings {
            locale: "en_US".to_owned(),
            view_distance: 8,
            chat_mode: 0,
            chat_colors: true,
            skin_parts: 0x7f,
            main_hand: 1,
        }
    }
}

/// A block face, as in the dig / place packets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Face {
    /// −Y (0).
    Down,
    /// +Y (1).
    Up,
    /// −Z (2).
    North,
    /// +Z (3).
    South,
    /// −X (4).
    West,
    /// +X (5).
    East,
}

impl Face {
    /// The wire value 0 … 5.
    #[must_use]
    pub const fn id(self) -> i8 {
        match self {
            Face::Down => 0,
            Face::Up => 1,
            Face::North => 2,
            Face::South => 3,
            Face::West => 4,
            Face::East => 5,
        }
    }

    /// From the wire value.
    #[must_use]
    pub const fn from_id(id: i8) -> Option<Face> {
        Some(match id {
            0 => Face::Down,
            1 => Face::Up,
            2 => Face::North,
            3 => Face::South,
            4 => Face::West,
            5 => Face::East,
            _ => return None,
        })
    }

    /// The neighbouring block in this direction.
    #[must_use]
    pub const fn offset(self, p: ghast_protocol::BlockPos) -> ghast_protocol::BlockPos {
        let (x, y, z) = match self {
            Face::Down => (0, -1, 0),
            Face::Up => (0, 1, 0),
            Face::North => (0, 0, -1),
            Face::South => (0, 0, 1),
            Face::West => (-1, 0, 0),
            Face::East => (1, 0, 0),
        };
        ghast_protocol::BlockPos::new(p.x + x, p.y + y, p.z + z)
    }
}

/// The `use_entity` action.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum EntityUse {
    /// Right click (0).
    Interact,
    /// Left click (1).
    Attack,
    /// Right click at a point relative to the entity position (2).
    InteractAt(Vec3),
}

/// `block_dig` status values used by the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DigStatus {
    /// Start destroying a block (0).
    Start,
    /// Abort destroying (1).
    Abort,
    /// Finish destroying (2).
    Finish,
    /// Release the used item: stop eating / blocking / drawing (5).
    ReleaseUseItem,
    /// Drop the whole held stack (3; the drop key with control held).
    DropStack,
    /// Drop one item of the held stack (4; the drop key).
    DropItem,
    /// Swap the main- and off-hand stacks (6; 1.9+, the swap-hands key).
    SwapHands,
    /// 26.3 `CHANGE_DESTROY_DIRECTION` (1 on the 26.3 wire, which shifts the later ids by
    /// one): the crosshair moved to another face of the block being dug.
    ChangeDirection,
    /// 26.x `STAB` (7; 26.3: 8; 26.4: 9): a left click with a piercing weapon (a spear); the server
    /// finds the entities along the look.
    Stab,
}

impl DigStatus {
    /// The wire value.
    #[must_use]
    pub const fn id(self) -> i32 {
        match self {
            DigStatus::Start => 0,
            DigStatus::Abort => 1,
            DigStatus::Finish => 2,
            DigStatus::ReleaseUseItem => 5,
            DigStatus::DropStack => 3,
            DigStatus::DropItem => 4,
            DigStatus::SwapHands => 6,
            DigStatus::Stab => 7,
            // 26.3 only (its own numbering: `id_777`)
            DigStatus::ChangeDirection => 1,
        }
    }

    /// The 26.3 wire value: `CHANGE_DESTROY_DIRECTION` took 1 and every later action moved
    /// up by one (abort 2, stop 3, drop all 4, drop 5, release 6, swap 7).
    #[cfg_attr(not(any(feature = "v26_3", feature = "v26_4")), allow(dead_code))]
    pub(crate) const fn id_777(self) -> i32 {
        match self {
            DigStatus::Start => 0,
            DigStatus::ChangeDirection => 1,
            DigStatus::Abort => 2,
            DigStatus::Finish => 3,
            DigStatus::DropStack => 4,
            DigStatus::DropItem => 5,
            DigStatus::ReleaseUseItem => 6,
            DigStatus::SwapHands => 7,
            DigStatus::Stab => 8,
        }
    }

    /// The 26.4 wire value: the 26.3 numbering with `CANCEL_USE_ITEM` (a server-side action
    /// the client never sends) inserted at 7, so swap is 8 and stab 9.
    #[cfg_attr(not(feature = "v26_4"), allow(dead_code))]
    pub(crate) const fn id_778(self) -> i32 {
        match self {
            DigStatus::SwapHands => 8,
            DigStatus::Stab => 9,
            s => s.id_777(),
        }
    }
}

/// The vehicle the player rides ([`crate::TickContext::vehicle`]).
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct Vehicle {
    /// Its entity id.
    pub entity_id: i32,
    /// Position after this tick (the client's, for a vehicle it controls).
    pub pos: Vec3,
    /// Yaw.
    pub yaw: f32,
    /// Pitch.
    pub pitch: f32,
    /// On the ground.
    pub on_ground: bool,
    /// The client moves it (a boat) rather than the server (a minecart).
    pub controlled: bool,
}

/// The rider's jump bar and the mount's dash cooldown ([`crate::TickContext::mount_jump`]), as
/// the client's last tick left them.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct MountJump {
    /// The jump bar (vanilla's float). It charges one tenth per tick the key is held after the
    /// press, is full (1) after 10 ticks and falls again when held longer. Stays 0 on a mount
    /// that does not jump (pig, strider, happy ghast, a camel or nautilus while its dash cools
    /// down, a mount the player does not control).
    ///
    /// It can be negative: a counter left negative by a release (see [`MountJump::ticks`])
    /// that is still negative when the key is held again without a fresh press (the key held
    /// across a moment the mount could not jump) counts up to 0, and the bar follows it
    /// (counter × 0.1, e.g. −0.3).
    ///
    /// The riding jump sent on the release carries the bar × 100 as an int: 1.8.9 casts it
    /// (toward zero: −0.3 sends −30), 1.12.2 and later floor it (`MathHelper.floor` /
    /// `Mth.floor`: −0.3 sends −31). Both agree for a bar of 0 or more.
    pub bar: f32,
    /// The client's jump counter: ticks the jump key has charged the bar, or negative after a
    /// release (−10, counting up to 0; the bar is emptied when it reaches 0).
    pub ticks: i32,
    /// Ticks left of the mount's dash cooldown (a camel's 55, a nautilus's 40 after a dash;
    /// 26.x), during which the bar does not charge. 0 on other mounts and versions.
    pub dash_cooldown: i32,
}

/// How a version's client turns the jump bar into the riding jump's int (bar × 100 as `f32`).
/// (Single-version test builds use only one of them.)
#[cfg(test)]
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BarToStrength {
    /// 1.8.9: a cast, toward zero (−30.000001 → −30).
    Cast,
    /// 1.12.2 and later: `MathHelper.floor` / `Mth.floor` (−30.000001 → −31).
    Floor,
}

#[cfg(test)]
#[allow(dead_code)]
impl BarToStrength {
    pub(crate) fn strength(self, bar: f32) -> i32 {
        let v = bar * 100.0;
        match self {
            Self::Cast => v as i32,
            Self::Floor => v.floor() as i32,
        }
    }
}

/// The engine replays' check of [`MountJump`] after a tick: a riding jump sent this tick carries
/// the bar the getter reports (×100, converted by `rule`, the version's), and the counter
/// restarted at −10. `Ok(true)` when a release was checked. (Single-version test builds
/// compile none of those replays.)
#[cfg(test)]
#[allow(dead_code)]
pub(crate) fn check_mount_jump(
    jump: Option<MountJump>,
    out: &[Outbound],
    rule: BarToStrength,
) -> Result<bool, String> {
    let Some(strength) = out.iter().find_map(|o| match o {
        Outbound::RidingJump { strength, .. } => Some(*strength),
        _ => None,
    }) else {
        return Ok(false);
    };
    match jump {
        Some(j) if j.ticks == -10 && rule.strength(j.bar) == strength => Ok(true),
        _ => Err(format!("riding jump {strength}, mount_jump {jump:?}")),
    }
}

#[cfg(test)]
mod mount_jump_check_tests {
    use super::{BarToStrength, MountJump, Outbound, check_mount_jump};

    fn release(bar: f32, strength: i32, rule: BarToStrength) -> Result<bool, String> {
        let jump = MountJump {
            bar,
            ticks: -10,
            dash_cooldown: 0,
        };
        let out = [Outbound::RidingJump {
            entity_id: 1,
            strength,
        }];
        check_mount_jump(Some(jump), &out, rule)
    }

    #[test]
    fn a_negative_bar_is_cast_on_1_8_and_floored_later() {
        // -0.3f32 * 100 = -30.000002: 1.8.9 sent -30 (oracle case), later clients send -31.
        let bar = -0.3f32;
        assert_eq!(release(bar, -30, BarToStrength::Cast), Ok(true));
        assert!(release(bar, -31, BarToStrength::Cast).is_err());
        assert_eq!(release(bar, -31, BarToStrength::Floor), Ok(true));
        assert!(release(bar, -30, BarToStrength::Floor).is_err());
    }

    #[test]
    fn a_positive_bar_is_the_same_under_both_rules() {
        // The bars vanilla charges: counter × 0.1 below 10 ticks, then 0.8 + 2 / (n − 9) × 0.1.
        let charged = (0..10).map(|n| (n as f32 * 0.1, n * 10));
        let held = (10..13).map(|n| {
            (
                0.8 + 2.0 / (n - 9) as f32 * 0.1,
                [100, 90, 86][n as usize - 10],
            )
        });
        for (bar, s) in charged.chain(held) {
            for rule in [BarToStrength::Cast, BarToStrength::Floor] {
                assert_eq!(rule.strength(bar), s, "{bar} {rule:?}");
            }
        }
    }

    #[test]
    fn no_riding_jump_is_not_a_release() {
        assert_eq!(check_mount_jump(None, &[], BarToStrength::Cast), Ok(false));
    }
}

/// Serverbound play packets the core writes, common to every version.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Outbound {
    /// Keep-alive answer.
    KeepAlive(i64),
    /// Teleport confirm (1.9+; never produced for 1.8).
    TeleportConfirm(i32),
    /// 26.3 teleport confirm: the teleport id with the position and rotation the player took
    /// (`ServerboundAcceptTeleportationPacket`; no movement packet follows it).
    TeleportConfirmPose {
        /// Teleport id.
        id: i32,
        /// The player's position after the teleport.
        pos: Vec3,
        /// Yaw after the teleport.
        yaw: f32,
        /// Pitch after the teleport.
        pitch: f32,
    },
    /// The movement packet.
    Move(MovePacket),
    /// Sneak / sprint change.
    EntityAction {
        /// Our entity id.
        entity_id: i32,
        /// The action.
        action: EntityAction,
    },
    /// The mount jump bar was released: the `entity_action` packet's `START_RIDING_JUMP` with
    /// the jump strength ×100 as its jump-boost value.
    RidingJump {
        /// Our entity id.
        entity_id: i32,
        /// The jump bar ×100.
        strength: i32,
    },
    /// Chat line or command (already truncated to the version's limit).
    Chat(String),
    /// Respawn request (client command "perform respawn").
    Respawn,
    /// Window confirm transaction answer.
    Transaction {
        /// Window id.
        window_id: i8,
        /// Action number.
        action: i16,
        /// Accepted.
        accepted: bool,
    },
    /// Abilities (sent when the client toggles flight).
    Abilities {
        /// Flags (1 invulnerable, 2 flying, 4 may fly, 8 creative).
        flags: i8,
        /// Flying speed.
        flying_speed: f32,
        /// Walking speed.
        walking_speed: f32,
    },
    /// Select a hotbar slot (0 … 8).
    HeldSlot(i16),
    /// Arm swing (main hand).
    Swing,
    /// 26.x: the attack key in spectator mode: the entity under the crosshair to watch (26.1
    /// `spectate_entity`, sent only for an entity; 26.2+ `spectator_action`, `None` when the
    /// crosshair is on no entity).
    Spectate(Option<i32>),
    /// 26.3 `punch`: the payload-less packet an attack or a dig click sends where earlier
    /// versions sent the main-hand swing.
    Punch,
    /// `block_dig`.
    Dig {
        /// Status.
        status: DigStatus,
        /// Block.
        pos: ghast_protocol::BlockPos,
        /// Face.
        face: Face,
    },
    /// `block_place` on a block face (1.8 with the held stack; 1.16 main hand).
    Place {
        /// The block clicked.
        pos: ghast_protocol::BlockPos,
        /// The face clicked.
        face: Face,
        /// Hit point relative to the block (floats, 0 … 1).
        cursor: Vec3,
        /// The held stack (1.8 sends it; vanilla servers / Grim compare it with the hand).
        held: Option<ghast_inventory::Stack>,
        /// 1.9+: the off hand.
        off_hand: bool,
    },
    /// [`Outbound::Place`] of a ray that started inside the clicked block's outline (1.14+
    /// `insideBlock`; 1.8 – 1.12 write it as a plain placement).
    PlaceInside {
        /// The block clicked.
        pos: ghast_protocol::BlockPos,
        /// The face clicked.
        face: Face,
        /// Hit point relative to the block (floats, 0 … 1).
        cursor: Vec3,
        /// The held stack.
        held: Option<ghast_inventory::Stack>,
        /// The off hand.
        off_hand: bool,
    },
    /// Use the held item: 1.8 `block_place` in vanilla's own form (position −1/−1/−1, face 255,
    /// the held stack, cursor 0/0/0 — what servers and anticheats expect; other forms are
    /// flagged as bad packets); 1.9+ `use_item` with the hand.
    UseItem {
        /// The held stack.
        held: Option<ghast_inventory::Stack>,
        /// 1.9+: the off hand.
        off_hand: bool,
    },
    /// 1.9+: off-hand arm swing.
    SwingOffHand,
    /// `use_entity`: attack or interact with an entity.
    UseEntity {
        /// The entity.
        target: i32,
        /// What to do.
        action: EntityUse,
        /// 1.9+: the off hand (interactions).
        off_hand: bool,
        /// 1.16: the sneak key is held.
        sneaking: bool,
    },
    /// Client settings.
    Settings(ClientSettings),
    /// A packet of the inventory (window click, confirm answer, close, open inventory).
    Inventory(ghast_inventory::Outgoing),
    /// The client brand plugin message (`MC|Brand` on 1.8, `minecraft:brand` on 1.13+).
    Brand(String),
    /// A plugin message (`custom_payload`, [`crate::plugin_channel`]): the channel as on the
    /// wire and the payload.
    PluginMessage(crate::plugin_channel::PluginMessage),
    /// Held movement keys (1.21.2+ `player_input`; sneaking is sent this way).
    PlayerInput(Controls),
    /// End of the client tick (1.21.2+ `tick_end`, every tick).
    TickEnd,
    /// The client finished loading the level (1.21.4+ `player_loaded`).
    PlayerLoaded,
    /// Announce the chat session the wire layer holds (1.19.3+ `chat_session_update`; the
    /// keys never pass through the core).
    ChatSessionUpdate,
    /// Chunk batch acknowledgement with the desired chunks per tick (1.20.2+).
    ChunkBatchReceived(f32),
    /// Pong for a server ping (1.17+).
    Pong(i32),
    /// Resource pack status (1.20.3+): 0 loaded, 1 declined, 3 accepted, 4 downloaded, …
    ResourcePackStatus {
        /// Pack id.
        id: Uuid,
        /// Status.
        result: i32,
    },
    /// Cookie answer (1.20.5+): the stored value, if any.
    CookieResponse {
        /// Key.
        key: ByteString,
        /// Value.
        value: Option<Bytes>,
    },
    /// Rotation-only movement packet, as the answer to a server turn (1.21.2+).
    LookAnswer {
        /// Yaw.
        yaw: f32,
        /// Pitch.
        pitch: f32,
    },
    /// `move_vehicle` (serverbound): where the vehicle the player controls is (26.1 boats).
    VehicleMove {
        /// Position.
        pos: Vec3,
        /// Yaw.
        yaw: f32,
        /// Pitch.
        pitch: f32,
        /// The vehicle's on-ground flag.
        on_ground: bool,
    },
    /// `steer_vehicle` (1.9 - 1.21.1): a passenger's movement input after its tick, every
    /// tick while riding (1.12.2, 1.16.5 boats).
    SteerVehicle {
        /// Sideways input.
        sideways: f32,
        /// Forward input.
        forward: f32,
        /// Jump key.
        jump: bool,
        /// Sneak key.
        sneak: bool,
    },
    /// `paddle_boat` / `steer_boat`: the boat's paddle states (26.1, every boat tick).
    SteerBoat {
        /// Left paddle.
        left: bool,
        /// Right paddle.
        right: bool,
    },
    /// `custom_click_action` (26.1+): a dialog button's custom action, with its payload tag
    /// (written as vanilla does: the tag length-prefixed, `TAG_End` for none).
    CustomClickAction {
        /// Action id.
        id: String,
        /// Payload tag.
        payload: Option<ghast_protocol::nbt::AnonNbt>,
    },
    /// A dialog's command as vanilla sends it (`sendUnattendedCommand` after its checks): an
    /// unsigned `chat_command` (without the `/`).
    DialogCommand(String),
    /// A tab-completion request (`tab_complete` / `command_suggestion`,
    /// [`crate::TickContext::tab_complete`]).
    TabComplete {
        /// 1.13+ transaction id (not sent on 1.8 – 1.12.2).
        id: i32,
        /// The text to complete (commands with their leading `/`).
        text: String,
        /// 1.12.2: complete as a command without the leading `/` (command blocks).
        assume_command: bool,
        /// 1.8 – 1.12.2: the block the crosshair is on (the vanilla chat screen sends it).
        block: Option<ghast_protocol::BlockPos>,
    },
    /// The sign editor's lines (`update_sign`, [`crate::TickContext::write_sign`]): already
    /// filtered like the vanilla screen ([`crate::sign::vanilla_line`]).
    UpdateSign {
        /// The sign.
        pos: ghast_protocol::BlockPos,
        /// 1.20+: the front side (not sent before 1.20).
        front: bool,
        /// The four lines.
        lines: Box<[String; 4]>,
    },
    /// The book screen's Done or Sign (1.8 / 1.12 `MC|BEdit` / `MC|BSign`, 1.13+ `edit_book`;
    /// [`crate::TickContext::edit_book`]).
    EditBook(Box<crate::book::BookEdit>),
    /// A packet the behaviour built itself ([`crate::TickContext::send_raw`]), written as given.
    Raw(ghast_protocol::RawPacket),
}

/// A status effect on the player as the server applied it (`entity_effect`; a re-application
/// with the same values is a new one).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ActiveEffect {
    /// Effect id in the classic 1-based numbering (1 speed, 5 strength, 10 regeneration, 11
    /// resistance, 22 absorption …; 26.x: the registry id + 1, the same numbers; also in
    /// [`ghast_entity::Effect::id`]).
    pub id: i32,
    /// Amplifier (level − 1): 26.x takes 0 to 255; before it, the signed byte of the packet,
    /// as those clients read it (the server's 255 is −1).
    pub amplifier: i16,
    /// Duration in ticks when the packet arrived (−1: infinite, 1.19.4+).
    pub duration: i32,
    /// The flags as sent: 1.8 bit 0 = hide particles; 1.9+ bit 0 ambient, bit 1 show
    /// particles, bit 2 show icon (1.14+).
    pub flags: u8,
    /// The tick ([`crate::TickContext::tick`]) in which the behaviour first saw it.
    pub received_tick: u64,
}

impl ActiveEffect {
    /// Ticks left at tick `now` as the vanilla client counts them down (one per client tick
    /// from the packet on; at least 0), `None` for an infinite effect.
    #[must_use]
    pub fn remaining(&self, now: u64) -> Option<i32> {
        if self.is_infinite() {
            return None;
        }
        let gone = i64::try_from(now.saturating_sub(self.received_tick)).unwrap_or(i64::MAX);
        Some((i64::from(self.duration) - gone).max(0) as i32)
    }

    /// An effect without an end (duration −1).
    #[must_use]
    pub fn is_infinite(&self) -> bool {
        self.duration == -1
    }
}

/// A change of the player's status effects ([`crate::TickEvents::effects`]), one per packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum EffectEvent {
    /// An effect was applied (new, upgraded, refreshed or re-sent).
    Applied(ActiveEffect),
    /// The server removed the effect with this id.
    Removed(i32),
    /// Every effect ended with the player entity (respawn, dimension change, join).
    Cleared,
}

/// `entity_effect` with its duration and flags (see [`ActiveEffect`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct StatusEffect {
    /// The entity.
    pub entity_id: i32,
    /// Effect id (classic 1-based numbering).
    pub id: i32,
    /// Amplifier (level − 1; see [`ActiveEffect::amplifier`]).
    pub amplifier: i16,
    /// Duration in ticks (−1: infinite).
    pub duration: i32,
    /// Flags as sent.
    pub flags: u8,
}

/// The world's spawn point as the server sent it (`spawn_position`): where the compass points
/// and where a player without a bed respawns.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct SpawnPoint {
    /// Block position.
    pub pos: ghast_protocol::BlockPos,
    /// Spawn yaw (1.17+; 0 before).
    pub yaw: f32,
    /// Spawn pitch (26.x; 0 before).
    pub pitch: f32,
    /// The dimension (26.x; `None` before: the current one).
    pub dimension: Option<String>,
}

/// A player death the server announced (1.8 – 1.16.5 `combat_event` "entity dead", 1.17+
/// `player_combat_kill`). The server sends it only to the player who died.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Death {
    /// The dead player's entity id (ours).
    pub entity_id: i32,
    /// The killer's entity id (1.8 – 1.19.4; `None` when the server sent −1 and on 1.20+,
    /// whose packet has no killer).
    pub killer_id: Option<i32>,
    /// The death message.
    pub message: ChatMessage,
}

/// A push of the server on the player ([`crate::TickEvents::knockback`]): our own entity's
/// velocity packet (an attack's knockback, a launch, any velocity the server sets) or an
/// explosion's push.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct Knockback {
    /// The motion per tick: the velocity the client takes over (a velocity packet) or the one
    /// it adds to its own (an explosion).
    pub motion: Vec3,
    /// An explosion's push (added; 26.4+: any `add_entity_motion`, which is how explosions push
    /// there), not a velocity packet (set).
    pub explosion: bool,
}

/// A hurt of the player ([`crate::TickEvents::hurt`]): 1.8 – 1.16.5 a hurt entity status, 26.x
/// a `damage_event` with its source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Hurt {
    /// The hurt entity (ours in [`crate::TickEvents::hurt`]).
    pub entity_id: i32,
    /// 1.8 – 1.16.5: the entity status (2 hurt; 1.9+ 33 thorns, 36 drowning, 37 burning; 1.14+
    /// 44 sweet berry bush). `None` on 26.x.
    pub status: Option<i8>,
    /// 26.x: the damage type's registry id (`minecraft:damage_type`). `None` before.
    pub source_type: Option<i32>,
    /// 26.x: the entity that caused the damage (the shooter for a projectile), if any.
    pub attacker: Option<i32>,
    /// 26.x: the entity that dealt it directly (the projectile, or the attacker), if any.
    pub direct: Option<i32>,
}

impl Hurt {
    /// A legacy hurt status.
    #[must_use]
    pub fn from_status(entity_id: i32, status: i8) -> Self {
        Hurt {
            entity_id,
            status: Some(status),
            source_type: None,
            attacker: None,
            direct: None,
        }
    }

    /// A 26.x damage event (`cause` / `direct`: the wire's optional entity ids, already
    /// decoded: `None` for none).
    #[must_use]
    pub fn from_damage(
        entity_id: i32,
        source_type: i32,
        cause: Option<i32>,
        direct: Option<i32>,
    ) -> Self {
        Hurt {
            entity_id,
            status: None,
            source_type: Some(source_type),
            attacker: cause,
            direct,
        }
    }
}

/// A step of an item use (eating, drinking, blocking, drawing a bow) of the player
/// ([`crate::TickEvents::item_use`]). `item` is the used stack's item id (the version's
/// numbering, as [`ghast_inventory::Stack::id`]), `off_hand` the hand it is in (always `false`
/// on 1.8), `ticks` the player ticks the use lasted (vanilla's `getItemUseTime` /
/// `getTicksUsingItem`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum UseEvent {
    /// The right button started a use (the client's `setCurrentHand` / `startUsingItem`, in the
    /// key handling that sent the `use_item`).
    Started {
        /// The used item.
        item: i32,
        /// In the off hand.
        off_hand: bool,
    },
    /// The server finished the use (entity status 9 for our entity: the food was eaten, the
    /// potion drunk; the item's effects and the stack's new count follow in their own
    /// packets).
    Finished {
        /// The used item.
        item: i32,
        /// In the off hand.
        off_hand: bool,
        /// Player ticks it lasted.
        ticks: u32,
    },
    /// The right button was released before the server finished it (`release_use_item` sent:
    /// a bow shot, a lowered shield, eating cut short).
    Released {
        /// The used item.
        item: i32,
        /// In the off hand.
        off_hand: bool,
        /// Player ticks it lasted.
        ticks: u32,
    },
    /// The use ended without a release or a finish: the held slot changed (the behaviour's
    /// `select_slot` or the server's), the used hand no longer holds that item, the drop key
    /// dropped it, the game mode became spectator (26.x), or a new player entity (join,
    /// respawn). On 1.8 / 1.12 also a server `set_slot` of the used stack (a new stack object,
    /// as the real client compares): a use restarted by the held button in the tick of a
    /// finish ends this way when the eaten stack's update comes a tick later, while the server
    /// keeps using (see the README's Grim notes; release the button for one tick on
    /// [`UseEvent::Finished`] to avoid it).
    Interrupted {
        /// The used item.
        item: i32,
        /// In the off hand.
        off_hand: bool,
        /// Player ticks it lasted.
        ticks: u32,
    },
}

#[cfg(test)]
mod clock_tests {
    use super::{Clocks, TimeUpdate};

    /// A world age far below the last one (another world of a proxy) moves the clocks by more
    /// than an `int`: it wraps, and the sent state replaces it.
    #[test]
    fn a_huge_step_back_wraps() {
        let mut c = Clocks::default();
        c.apply(&TimeUpdate::legacy(1 << 40, 6000));
        c.tick();
        c.apply(&TimeUpdate::legacy(5, 18_000));
        c.tick();
        let t = c.world_time(Some(-1)).unwrap();
        assert_eq!((t.age, t.day_time), (6, Some(18_001)));
    }
}
