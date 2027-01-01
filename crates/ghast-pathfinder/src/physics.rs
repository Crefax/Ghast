//! A version-generic face over `ghast-physics`, used for costs, the follower's one-tick
//! look-ahead and path validation.

use ghast_physics::{BlockView, Keys, Packets, SharedCache, TickInput, WorldBorder};

use crate::Version;
use crate::glide::Cut;
use crate::world::BlockSource;

/// What the follower observes of the player (the client's `Pose`, version-free).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Observation {
    /// Feet position.
    pub pos: [f64; 3],
    /// Motion per tick (as stored after the last tick).
    pub vel: [f64; 3],
    /// On ground.
    pub on_ground: bool,
    /// Yaw (degrees).
    pub yaw: f32,
    /// Pitch (degrees).
    pub pitch: f32,
    /// Sprinting.
    pub sprinting: bool,
    /// Food level (sprinting needs more than 6).
    pub food: i32,
}

/// What the caller knows of the live player beyond the [`Observation`]: on 26.1 the complete
/// movement state (attributes such as movement speed, step height, jump strength and scale come
/// from the server; effects, abilities, the level's build height). Without it, vanilla defaults.
#[derive(Clone, Debug, Default)]
pub(crate) struct Live {
    /// An item is in use ([`PlayerView::using_item`]).
    pub(crate) using_item: bool,
    /// 26.1: the client player's state.
    #[cfg(ghast_modern)]
    pub(crate) modern: Option<Box<ghast_physics::modern::PlayerState>>,
    /// 1.8 – 1.16: what the client keeps from the last tick and the observation lacks (the
    /// sprint double-tap timer, the movement input the next tick's toggles compare against,
    /// whether the last move ran into something sideways: that stops a sprint, or keeps one
    /// from starting), tracked by the controller from the keys it pressed
    /// ([`Physics::carry`]).
    pub(crate) carried: Carried,
    /// 1.8.9: the client player's state; its effects, movement speed modifiers and boots
    /// enchantments go into every rebuilt state (the rest comes from the observation).
    #[cfg(feature = "v1_8")]
    pub(crate) v18: Option<Box<ghast_physics::v1_8::PlayerState>>,
    /// 1.12.2: like [`Live::v18`].
    #[cfg(feature = "v1_12_2")]
    pub(crate) v12: Option<Box<ghast_physics::v1_12::PlayerState>>,
    /// 1.16.5: like [`Live::v18`].
    #[cfg(feature = "v1_16_5")]
    pub(crate) v16: Option<Box<ghast_physics::v1_16_5::PlayerState>>,
}

/// Stores `p` in `slot`, reusing the allocation.
#[cfg_attr(
    not(any(feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5")),
    allow(dead_code)
)]
pub(crate) fn store<T: Copy>(slot: &mut Option<Box<T>>, p: &T) {
    match slot {
        Some(b) => **b = *p,
        None => *slot = Some(Box::new(*p)),
    }
}

/// 1.8 – 1.16: copies the live player's movement speed (base and modifiers), effects and boots
/// enchantments into a rebuilt state `$s` sprinting as `$sprint` says. The live modifier list
/// is kept as it is (vanilla's summation order) when its sprint modifier agrees.
#[cfg(any(feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
macro_rules! legacy_live {
    ($s:ident, $t:expr, $sprint:expr, $($extra:ident),*) => {
        if let Some(t) = $t {
            $s.movement_speed_base = t.movement_speed_base;
            $s.speed_modifiers = t.speed_modifiers;
            if $s.speed_modifiers.contains(ghast_physics::attribute::SPRINT_UUID) != $sprint {
                $s.speed_modifiers.set_sprint($sprint);
            }
            $s.effects = t.effects;
            $($s.$extra = t.$extra;)*
        }
    };
}

/// 1.8 – 1.16: [`Physics::walker_speed`] of the live state `$t` (the rebuilt state takes only its
/// movement speed, effects and boots enchantments), `$plain` its effects being harmless ones.
#[cfg(any(feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
macro_rules! legacy_walker {
    ($o:expr, $t:expr, |$e:ident| $plain:expr) => {{
        if !(1.0..=253.0).contains(&$o.pos[1]) {
            return None;
        }
        match $t {
            Some(t) => {
                let $e = &t.effects;
                let v = t.speed_modifiers.value(t.movement_speed_base);
                let sprint = t
                    .speed_modifiers
                    .contains(ghast_physics::attribute::SPRINT_UUID);
                $plain.then_some(if sprint { v } else { v * SPRINT_FACTOR })
            }
            None => Some(f64::from(0.1f32) * SPRINT_FACTOR),
        }
    }};
}

/// 1.8 – 1.16: the conditions of [`Physics::coasts`] these versions share.
#[cfg(any(feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
macro_rules! legacy_coasts {
    ($s:expr) => {
        !$s.spectator
            && !$s.no_clip
            && !$s.abilities.flying
            && !$s.removed
            && (3.0..=250.0).contains(&$s.pos[1])
    };
}

/// What sprinting multiplies the movement speed by, rounded up.
const SPRINT_FACTOR: f64 = 1.300_001;

/// The legacy client state carried from one tick to the next (see [`Live::carried`]): the
/// sprint double-tap timer, the movement input and the horizontal collision of the last tick.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) enum Carried {
    /// Nothing known yet: a rebuilt state starts with no timer and no input.
    #[default]
    None,
    #[cfg(feature = "v1_8")]
    V18(i32, ghast_physics::v1_8::MovementInput, bool),
    #[cfg(feature = "v1_12_2")]
    V12(i32, ghast_physics::v1_12::MovementInput, bool),
    #[cfg(feature = "v1_16_5")]
    V16(i32, ghast_physics::v1_16_5::MovementInput, bool),
}

impl Live {
    /// 1.8 – 1.16: the planner's movement limits of the live player stored here (jump boost,
    /// movement speed, levitation, slow falling); `None` without one.
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    pub(crate) fn legacy_limits(&self) -> Option<crate::plan::Limits> {
        #[cfg(feature = "v1_8")]
        if let Some(p) = self.v18.as_deref() {
            return Some(crate::plan::Limits::of_v18(p));
        }
        #[cfg(feature = "v1_12_2")]
        if let Some(p) = self.v12.as_deref() {
            return Some(crate::plan::Limits::of_v12(p));
        }
        #[cfg(feature = "v1_16_5")]
        if let Some(p) = self.v16.as_deref() {
            return Some(crate::plan::Limits::of_v16(p));
        }
        None
    }

    /// Stores the 26.1 player state (reusing the allocation).
    #[cfg(ghast_modern)]
    pub(crate) fn set_modern(&mut self, p: &ghast_physics::modern::PlayerState) {
        match &mut self.modern {
            Some(b) => **b = *p,
            None => self.modern = Some(Box::new(*p)),
        }
    }
}

/// 1.8 – 1.16: a box rebuilt from the observed feet position (`pos ± width / 2`) can differ
/// from the player's real box by a rounding error. A face the real box rests on a block's face
/// with (block faces lie on 1/16 steps) then overlaps the block by ~1e-15, and the collision
/// ignores a block the box already overlaps: the look-ahead would walk through a wall the
/// player is pressed against. Such faces go back onto the step.
#[cfg_attr(
    not(any(feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5")),
    allow(dead_code)
)]
fn snap_faces(faces: [&mut f64; 4]) {
    for v in faces {
        let g = (*v * 16.0).round() / 16.0;
        if (*v - g).abs() <= 1e-9_f64.max(v.abs() * 1e-14) {
            *v = g;
        }
    }
}

/// A world to tick the player in, with what the player does besides the keys.
pub(crate) trait PlayerView: BlockView {
    /// The player eats, draws a bow, holds a shield up, ...: it walks slowly and does not sprint.
    fn using_item(&self) -> bool;
}

/// One version's movement rules.
pub(crate) trait Physics: 'static {
    type State: Copy;
    type Block: Copy;
    const VERSION: Version;
    /// Below which speed a tick starts from rest.
    const CUT: Cut;

    /// A player standing still at `pos` (settled: on ground if a floor is right below).
    fn new_state(pos: [f64; 3], yaw: f32, pitch: f32) -> Self::State;
    /// A standing player like [`Physics::new_state`], with the live player's attributes,
    /// effects, abilities and level when `live` has them (26.1; 1.8 – 1.16: movement speed,
    /// effects and boots enchantments).
    fn new_state_live(pos: [f64; 3], yaw: f32, pitch: f32, live: &Live) -> Self::State {
        let _ = live;
        Self::new_state(pos, yaw, pitch)
    }
    /// A state rebuilt from what the client exposes (approximate where `live` has nothing:
    /// timers are not known).
    fn from_observation(o: &Observation, live: &Live) -> Self::State;
    /// 1.8 – 1.16: stores what [`Physics::from_observation`] needs from the tick `s` just ran
    /// (the controller runs each tick's keys once from the rebuilt state).
    #[cfg_attr(
        not(any(feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5")),
        allow(dead_code)
    )]
    fn carry(live: &mut Live, s: &Self::State) {
        let _ = (live, s);
    }
    /// Records a simulated state as the live player (26.1), so a controller driven by a
    /// simulation sees what a client would expose.
    fn feed(live: &mut Live, s: &Self::State) {
        let _ = (live, s);
    }
    /// The state as the 26.1 movement state (tests drive the follower with it).
    #[cfg(all(
        test,
        feature = "v1_8",
        feature = "v1_12_2",
        feature = "v1_16_5",
        feature = "v26_1"
    ))]
    fn as_modern(s: &Self::State) -> Option<&ghast_physics::modern::PlayerState> {
        let _ = s;
        None
    }
    /// The observation of a state.
    fn observe(s: &Self::State) -> Observation;
    /// The most ground speed (the movement speed attribute, sprinting) of the next tick, when
    /// the player [`Physics::from_observation`] builds is an ordinary walker: standing, in no
    /// flight, held by no block, under ordinary gravity (no levitation or slow falling), inside
    /// the build height, not about to jump by itself. `None`: anything else, or not sure.
    fn walker_speed(o: &Observation, live: &Live) -> Option<f64>;
    /// Whether `s`, with no keys pressed, slides and falls as [`crate::glide`] has it wherever
    /// there is nothing but ordinary floors: no flight, no effect on gravity, held by no block,
    /// no taller or wider than a standing player and stepping no higher, inside the build height.
    fn coasts(s: &Self::State) -> bool;
    /// One tick ([`PlayerView::using_item`] of `world` included).
    fn tick<W: PlayerView<State = Self::Block>>(
        s: &mut Self::State,
        keys: Keys,
        yaw: f32,
        pitch: f32,
        world: &W,
    );
    /// Horizontal collision in the last tick.
    fn horizontal_collision(s: &Self::State) -> bool;
    /// Fall distance so far (reset on landing).
    fn fall_distance(s: &Self::State) -> f32;
    /// Decodes a raw state the way the world reads it.
    fn decode(raw: u32) -> Self::Block;
    /// Air.
    fn air() -> Self::Block;
}

#[cfg(feature = "v1_8")]
pub(crate) struct P18;
#[cfg(feature = "v1_12_2")]
pub(crate) struct P12;
#[cfg(feature = "v1_16_5")]
pub(crate) struct P16;
#[cfg(feature = "v26_1")]
pub(crate) struct P26;
#[cfg(feature = "v26_2")]
pub(crate) struct P262;
#[cfg(feature = "v26_3")]
pub(crate) struct P263;
#[cfg(feature = "v26_4")]
pub(crate) struct P264;

#[cfg(feature = "v1_8")]
impl Physics for P18 {
    type State = ghast_physics::v1_8::PlayerState;
    type Block = ghast_data::v1_8::BlockState;
    const VERSION: Version = Version::V1_8;
    const CUT: Cut = Cut::Axis(0.005);

    fn new_state(pos: [f64; 3], yaw: f32, pitch: f32) -> Self::State {
        let mut s = ghast_physics::v1_8::PlayerState::new(pos, yaw, pitch);
        s.sent.pos = pos;
        s.sent.yaw = yaw;
        s.sent.pitch = pitch;
        s
    }

    fn from_observation(o: &Observation, live: &Live) -> Self::State {
        let mut s = Self::new_state(o.pos, o.yaw, o.pitch);
        s.vel = o.vel;
        s.on_ground = o.on_ground;
        // Through the setter: sprinting also carries the speed modifier.
        s.set_sprinting(o.sprinting);
        s.sent.sprinting = o.sprinting;
        s.food_level = o.food;
        snap_faces([
            &mut s.bb.min_x,
            &mut s.bb.max_x,
            &mut s.bb.min_z,
            &mut s.bb.max_z,
        ]);
        if let Carried::V18(timer, input, hit) = live.carried {
            s.sprint_toggle_timer = timer;
            s.input = input;
            s.horizontal_collision = hit;
        }
        legacy_live!(
            s,
            live.v18.as_deref(),
            o.sprinting,
            depth_strider,
            outside_world_border
        );
        s
    }

    fn new_state_live(pos: [f64; 3], yaw: f32, pitch: f32, live: &Live) -> Self::State {
        let mut s = Self::new_state(pos, yaw, pitch);
        legacy_live!(
            s,
            live.v18.as_deref(),
            false,
            depth_strider,
            outside_world_border
        );
        s
    }

    fn carry(live: &mut Live, s: &Self::State) {
        live.carried = Carried::V18(s.sprint_toggle_timer, s.input, s.horizontal_collision);
    }

    fn walker_speed(o: &Observation, live: &Live) -> Option<f64> {
        legacy_walker!(o, live.v18.as_deref(), |_e| true)
    }

    fn coasts(s: &Self::State) -> bool {
        legacy_coasts!(s) && !s.in_web
    }

    fn feed(live: &mut Live, s: &Self::State) {
        store(&mut live.v18, s);
    }

    fn observe(s: &Self::State) -> Observation {
        Observation {
            pos: [s.pos[0], s.bb.min_y, s.pos[2]],
            vel: s.vel,
            on_ground: s.on_ground,
            yaw: s.yaw,
            pitch: s.pitch,
            sprinting: s.sprinting,
            food: s.food_level,
        }
    }

    #[inline]
    fn tick<W: PlayerView<State = Self::Block>>(
        s: &mut Self::State,
        keys: Keys,
        yaw: f32,
        pitch: f32,
        world: &W,
    ) {
        let mut out = Packets::new();
        let input = TickInput {
            keys,
            yaw,
            pitch,
            using_item: world.using_item(),
        };
        ghast_physics::v1_8::tick(s, &input, world, &mut out);
    }

    fn horizontal_collision(s: &Self::State) -> bool {
        s.horizontal_collision
    }

    fn fall_distance(s: &Self::State) -> f32 {
        s.fall_distance
    }

    #[inline]
    fn decode(raw: u32) -> Self::Block {
        ghast_data::v1_8::BlockState::from_raw_vanilla(raw as u16)
    }

    fn air() -> Self::Block {
        ghast_data::v1_8::BlockState::AIR
    }
}

#[cfg(feature = "v1_12_2")]
impl Physics for P12 {
    type State = ghast_physics::v1_12::PlayerState;
    type Block = ghast_data::v1_12::BlockState;
    const VERSION: Version = Version::V1_12;
    const CUT: Cut = Cut::Axis(0.003);

    fn new_state(pos: [f64; 3], yaw: f32, pitch: f32) -> Self::State {
        let mut s = ghast_physics::v1_12::PlayerState::new(pos, yaw, pitch);
        s.sent.pos = pos;
        s.sent.yaw = yaw;
        s.sent.pitch = pitch;
        s
    }

    fn from_observation(o: &Observation, live: &Live) -> Self::State {
        let mut s = Self::new_state(o.pos, o.yaw, o.pitch);
        s.vel = o.vel;
        s.on_ground = o.on_ground;
        // Through the setter: sprinting also carries the speed modifier.
        s.set_sprinting(o.sprinting);
        s.sent.sprinting = o.sprinting;
        s.food_level = o.food;
        snap_faces([
            &mut s.bb.min_x,
            &mut s.bb.max_x,
            &mut s.bb.min_z,
            &mut s.bb.max_z,
        ]);
        if let Carried::V12(timer, input, hit) = live.carried {
            s.sprint_toggle_timer = timer;
            s.input = input;
            s.horizontal_collision = hit;
        }
        legacy_live!(
            s,
            live.v12.as_deref(),
            o.sprinting,
            depth_strider,
            outside_world_border
        );
        s
    }

    fn new_state_live(pos: [f64; 3], yaw: f32, pitch: f32, live: &Live) -> Self::State {
        let mut s = Self::new_state(pos, yaw, pitch);
        legacy_live!(
            s,
            live.v12.as_deref(),
            false,
            depth_strider,
            outside_world_border
        );
        s
    }

    fn carry(live: &mut Live, s: &Self::State) {
        live.carried = Carried::V12(s.sprint_toggle_timer, s.input, s.horizontal_collision);
    }

    fn walker_speed(o: &Observation, live: &Live) -> Option<f64> {
        legacy_walker!(o, live.v12.as_deref(), |e| e.levitation.is_none())
    }

    fn coasts(s: &Self::State) -> bool {
        legacy_coasts!(s)
            && !s.in_web
            && s.width == 0.6
            && s.height <= 1.8
            && s.effects.levitation.is_none()
    }

    fn feed(live: &mut Live, s: &Self::State) {
        store(&mut live.v12, s);
    }

    fn observe(s: &Self::State) -> Observation {
        Observation {
            pos: [s.pos[0], s.bb.min_y, s.pos[2]],
            vel: s.vel,
            on_ground: s.on_ground,
            yaw: s.yaw,
            pitch: s.pitch,
            sprinting: s.sprinting,
            food: s.food_level,
        }
    }

    #[inline]
    fn tick<W: PlayerView<State = Self::Block>>(
        s: &mut Self::State,
        keys: Keys,
        yaw: f32,
        pitch: f32,
        world: &W,
    ) {
        let mut out = Packets::new();
        let input = TickInput {
            keys,
            yaw,
            pitch,
            using_item: world.using_item(),
        };
        ghast_physics::v1_12::tick(s, &input, world, &mut out);
    }

    fn horizontal_collision(s: &Self::State) -> bool {
        s.horizontal_collision
    }

    fn fall_distance(s: &Self::State) -> f32 {
        s.fall_distance
    }

    #[inline]
    fn decode(raw: u32) -> Self::Block {
        ghast_data::v1_12::BlockState::from_raw_vanilla(raw as u16)
    }

    fn air() -> Self::Block {
        ghast_data::v1_12::BlockState::AIR
    }
}

#[cfg(feature = "v1_16_5")]
impl Physics for P16 {
    type State = ghast_physics::v1_16_5::PlayerState;
    type Block = ghast_data::v1_16_5::BlockState;
    const VERSION: Version = Version::V1_16_5;
    const CUT: Cut = Cut::Axis(0.003);

    fn new_state(pos: [f64; 3], yaw: f32, pitch: f32) -> Self::State {
        let mut s = ghast_physics::v1_16_5::PlayerState::new(pos, yaw, pitch);
        s.sent.pos = pos;
        s.sent.yaw = yaw;
        s.sent.pitch = pitch;
        s.first_update = false;
        s.auto_jump_enabled = false;
        s
    }

    fn from_observation(o: &Observation, live: &Live) -> Self::State {
        let mut s = Self::new_state(o.pos, o.yaw, o.pitch);
        s.vel = o.vel;
        s.on_ground = o.on_ground;
        // Through the setter: sprinting also carries the speed modifier.
        s.set_sprinting(o.sprinting);
        s.sent.sprinting = o.sprinting;
        s.food_level = o.food;
        snap_faces([
            &mut s.bb.min_x,
            &mut s.bb.max_x,
            &mut s.bb.min_z,
            &mut s.bb.max_z,
        ]);
        if let Carried::V16(timer, input, hit) = live.carried {
            s.sprint_toggle_timer = timer;
            s.input = input;
            s.horizontal_collision = hit;
        }
        legacy_live!(s, live.v16.as_deref(), o.sprinting, enchantments);
        s
    }

    fn new_state_live(pos: [f64; 3], yaw: f32, pitch: f32, live: &Live) -> Self::State {
        let mut s = Self::new_state(pos, yaw, pitch);
        legacy_live!(s, live.v16.as_deref(), false, enchantments);
        s
    }

    fn carry(live: &mut Live, s: &Self::State) {
        live.carried = Carried::V16(s.sprint_toggle_timer, s.input, s.horizontal_collision);
    }

    fn walker_speed(o: &Observation, live: &Live) -> Option<f64> {
        legacy_walker!(o, live.v16.as_deref(), |e| e.levitation.is_none()
            && !e.slow_falling)
    }

    fn coasts(s: &Self::State) -> bool {
        use ghast_physics::v1_16_5::Pose;
        legacy_coasts!(s)
            && matches!(s.pose, Pose::Standing | Pose::Crouching)
            && !s.swimming
            && s.movement_multiplier == [0.0; 3]
            && !s.auto_jump_enabled
            && s.ticks_to_next_autojump <= 0
            && s.effects.levitation.is_none()
            && !s.effects.slow_falling
    }

    fn feed(live: &mut Live, s: &Self::State) {
        store(&mut live.v16, s);
    }

    fn observe(s: &Self::State) -> Observation {
        Observation {
            pos: s.pos,
            vel: s.vel,
            on_ground: s.on_ground,
            yaw: s.yaw,
            pitch: s.pitch,
            sprinting: s.sprinting,
            food: s.food_level,
        }
    }

    #[inline]
    fn tick<W: PlayerView<State = Self::Block>>(
        s: &mut Self::State,
        keys: Keys,
        yaw: f32,
        pitch: f32,
        world: &W,
    ) {
        let mut out = Packets::new();
        let input = TickInput {
            keys,
            yaw,
            pitch,
            using_item: world.using_item(),
        };
        ghast_physics::v1_16_5::tick(s, &input, world, &mut out);
    }

    fn horizontal_collision(s: &Self::State) -> bool {
        s.horizontal_collision
    }

    fn fall_distance(s: &Self::State) -> f32 {
        s.fall_distance
    }

    #[inline]
    fn decode(raw: u32) -> Self::Block {
        ghast_data::v1_16_5::BlockState::from_id(raw as u16)
            .unwrap_or(ghast_data::v1_16_5::BlockState::AIR)
    }

    fn air() -> Self::Block {
        ghast_data::v1_16_5::BlockState::AIR
    }
}

/// [`Physics::walker_speed`] of the modern versions, from the whole live state.
#[cfg(ghast_modern)]
fn modern_walker_speed(
    o: &Observation,
    live: Option<&ghast_physics::modern::PlayerState>,
) -> Option<f64> {
    let y = o.pos[1];
    let Some(t) = live else {
        // Vanilla defaults: the overworld's build height.
        return (-63.0..=317.0)
            .contains(&y)
            .then_some(f64::from(0.1f32) * SPRINT_FACTOR);
    };
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
    let (min_y, top) = (
        f64::from(t.level.min_y),
        f64::from(t.level.min_y) + f64::from(t.level.height),
    );
    // The state's own box is used only where its position is the observed one.
    let boxed = t.pos != o.pos
        || (t.bb.min_y == y
            && near(t.bb.max_y - y, 1.8)
            && near(o.pos[0] - t.bb.min_x, 0.3)
            && near(t.bb.max_x - o.pos[0], 0.3)
            && near(o.pos[2] - t.bb.min_z, 0.3)
            && near(t.bb.max_z - o.pos[2], 0.3));
    // The friction of the first tick is the supporting block's: one under the box.
    let supported = t.supporting_block.is_none_or(|b| {
        f64::from(b[1]) == y - 1.0
            && (f64::from(b[0]) + 0.5 - o.pos[0]).abs() <= 0.8
            && (f64::from(b[2]) + 0.5 - o.pos[2]).abs() <= 0.8
    });
    let g = t.attributes.gravity.value();
    let plain = (min_y + 1.0..=top - 3.0).contains(&y)
        && boxed
        && supported
        && t.pose == ghast_physics::modern::Pose::Standing
        && t.dims.width == 0.6
        && t.dims.height == 1.8
        && !t.scale_dirty
        && !t.spectator
        && !t.no_physics
        && !t.swimming
        && !t.abilities.flying
        && t.stuck_multiplier == [0.0; 3]
        && !t.auto_jump_enabled
        && t.auto_jump_time <= 0
        && t.effects.levitation.is_none()
        && !t.effects.slow_falling
        && (0.05..=0.5).contains(&g);
    let v = t.attributes.movement_speed.value();
    let sprint = t
        .attributes
        .movement_speed
        .contains(ghast_physics::modern::sprinting_id());
    plain.then_some(if sprint { v } else { v * SPRINT_FACTOR })
}

/// [`Physics::coasts`] of the modern versions.
#[cfg(ghast_modern)]
fn modern_coasts(s: &ghast_physics::modern::PlayerState) -> bool {
    use ghast_physics::modern::Pose;
    let (y, min_y) = (s.pos[1], f64::from(s.level.min_y));
    (min_y + 3.0..=min_y + f64::from(s.level.height) - 6.0).contains(&y)
        && matches!(s.pose, Pose::Standing | Pose::Crouching)
        && s.dims.width == 0.6
        && s.dims.height <= 1.8
        && !s.scale_dirty
        && !s.spectator
        && !s.no_physics
        && !s.swimming
        && !s.abilities.flying
        && s.stuck_multiplier == [0.0; 3]
        && !s.auto_jump_enabled
        && s.auto_jump_time <= 0
        && s.effects.levitation.is_none()
        && !s.effects.slow_falling
        && s.attributes.gravity.value() == crate::glide::GRAVITY
        && s.attributes.step_height.value() <= 0.6 + 1e-6
        // The friction of the next tick is that of the supporting block's column: one under the box.
        && (!s.on_ground
            || s.supporting_block.is_none_or(|b| {
                f64::from(b[1]) == y.ceil() - 1.0
                    && (f64::from(b[0]) + 0.5 - s.pos[0]).abs() <= 0.8
                    && (f64::from(b[2]) + 0.5 - s.pos[2]).abs() <= 0.8
            }))
}

/// The movement rules of a modern version: the shared modern core with the version's rule set
/// and block states (one row per version).
#[cfg(ghast_modern)]
macro_rules! modern_physics {
    ($p:ident, $version:expr, $block:ty, $rules:ty) => {
        impl Physics for $p {
            type State = ghast_physics::modern::PlayerState;
            type Block = $block;
            const VERSION: Version = $version;
            const CUT: Cut = Cut::Plane(0.003);

            fn new_state(pos: [f64; 3], yaw: f32, pitch: f32) -> Self::State {
                let mut s = ghast_physics::modern::PlayerState::new(pos, yaw, pitch);
                s.sent.pos = pos;
                s.sent.yaw = yaw;
                s.sent.pitch = pitch;
                s.first_tick = false;
                s.auto_jump_enabled = false;
                s
            }

            fn new_state_live(pos: [f64; 3], yaw: f32, pitch: f32, live: &Live) -> Self::State {
                let mut s = Self::new_state(pos, yaw, pitch);
                if let Some(t) = live.modern.as_deref() {
                    s.attributes = t.attributes;
                    s.effects = t.effects;
                    s.abilities = t.abilities;
                    s.spectator = t.spectator;
                    s.food_level = t.food_level;
                    s.leather_boots = t.leather_boots;
                    s.options = t.options;
                    s.level = t.level;
                    // The box follows the scale attribute.
                    s.dims = t.dims;
                    s.scale_dirty = t.scale_dirty;
                    s.set_pos(pos[0], pos[1], pos[2]);
                    // Sprinting is the controller's choice: the copied speed modifier goes.
                    s.set_sprinting(false);
                }
                s
            }

            fn from_observation(o: &Observation, live: &Live) -> Self::State {
                let Some(t) = live.modern.as_deref() else {
                    let mut s = Self::new_state(o.pos, o.yaw, o.pitch);
                    s.vel = o.vel;
                    s.on_ground = o.on_ground;
                    s.set_sprinting(o.sprinting);
                    s.sent.sprinting = o.sprinting;
                    s.food_level = o.food;
                    return s;
                };
                // The live state is exact (timers, input, attributes); the observation only wins
                // where they differ.
                let mut s = *t;
                if s.pos != o.pos {
                    s.set_pos(o.pos[0], o.pos[1], o.pos[2]);
                }
                s.vel = o.vel;
                s.on_ground = o.on_ground;
                s.yaw = o.yaw;
                s.pitch = o.pitch;
                if s.sprinting != o.sprinting {
                    s.set_sprinting(o.sprinting);
                }
                s.food_level = o.food;
                s
            }

            fn walker_speed(o: &Observation, live: &Live) -> Option<f64> {
                modern_walker_speed(o, live.modern.as_deref())
            }

            fn coasts(s: &Self::State) -> bool {
                modern_coasts(s)
            }

            fn feed(live: &mut Live, s: &Self::State) {
                live.set_modern(s);
            }

            #[cfg(all(
                test,
                feature = "v1_8",
                feature = "v1_12_2",
                feature = "v1_16_5",
                ghast_modern
            ))]
            fn as_modern(s: &Self::State) -> Option<&ghast_physics::modern::PlayerState> {
                Some(s)
            }

            fn observe(s: &Self::State) -> Observation {
                Observation {
                    pos: s.pos,
                    vel: s.vel,
                    on_ground: s.on_ground,
                    yaw: s.yaw,
                    pitch: s.pitch,
                    sprinting: s.sprinting,
                    food: s.food_level,
                }
            }

            #[inline]
            fn tick<W: PlayerView<State = Self::Block>>(
                s: &mut Self::State,
                keys: Keys,
                yaw: f32,
                pitch: f32,
                world: &W,
            ) {
                let mut out = Packets::new();
                let input = TickInput {
                    keys,
                    yaw,
                    pitch,
                    using_item: world.using_item(),
                };
                ghast_physics::modern::tick::<$rules, W>(s, &input, world, &mut out);
            }

            fn horizontal_collision(s: &Self::State) -> bool {
                s.horizontal_collision
            }

            fn fall_distance(s: &Self::State) -> f32 {
                s.fall_distance as f32
            }

            #[inline]
            fn decode(raw: u32) -> Self::Block {
                u16::try_from(raw)
                    .ok()
                    .and_then(<$block>::from_id)
                    .unwrap_or(<$block>::AIR)
            }

            fn air() -> Self::Block {
                <$block>::AIR
            }
        }
    };
}

#[cfg(feature = "v26_1")]
modern_physics!(
    P26,
    Version::V26_1,
    ghast_data::v26_1::BlockState,
    ghast_physics::modern::V26_1
);

#[cfg(feature = "v26_2")]
modern_physics!(
    P262,
    Version::V26_2,
    ghast_data::v26_2::BlockState,
    ghast_physics::modern::V26_2
);
#[cfg(feature = "v26_3")]
modern_physics!(
    P263,
    Version::V26_3,
    ghast_data::v26_3::BlockState,
    ghast_physics::modern::V26_3
);
#[cfg(feature = "v26_4")]
modern_physics!(
    P264,
    Version::V26_4,
    ghast_data::v26_4::BlockState,
    ghast_physics::modern::V26_4
);

/// A physics world view over a [`BlockSource`] (unknown reads as air, like the vanilla client),
/// with optional block overrides (simulated digs and places).
///
/// All physics ticks run in one view share its block cache: the look-ahead of a game tick starts
/// dozens of short runs from one place. The source is borrowed for as long as the view lives, so
/// its blocks stay the same meanwhile, and [`SourceView::set`] drops the cache.
pub(crate) struct SourceView<'a, P: Physics, S: ?Sized> {
    pub(crate) src: &'a S,
    overrides: Vec<([i32; 3], u32)>,
    cache: SharedCache<P::Block>,
    /// The ticks run in this view are ones with an item in use ([`PlayerView::using_item`]).
    pub(crate) using_item: bool,
}

impl<'a, P: Physics, S: BlockSource + ?Sized> SourceView<'a, P, S> {
    pub(crate) fn new(src: &'a S) -> Self {
        Self::with_overrides(src, Vec::new())
    }

    /// A view with earlier overrides (a resumed simulation).
    pub(crate) fn with_overrides(src: &'a S, overrides: Vec<([i32; 3], u32)>) -> Self {
        SourceView {
            src,
            overrides,
            cache: SharedCache::new(),
            using_item: false,
        }
    }

    /// The raw state including overrides.
    pub(crate) fn raw(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        if let Some((_, r)) = self.overrides.iter().rev().find(|(p, _)| *p == [x, y, z]) {
            return Some(*r);
        }
        self.src.raw_block(x, y, z)
    }

    pub(crate) fn set(&mut self, p: [i32; 3], raw: u32) {
        self.overrides.push((p, raw));
        self.cache.clear();
    }

    /// The overrides, for a later view ([`SourceView::with_overrides`]).
    pub(crate) fn into_overrides(self) -> Vec<([i32; 3], u32)> {
        self.overrides
    }
}

impl<P: Physics, S: BlockSource + ?Sized> BlockSource for SourceView<'_, P, S> {
    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        self.raw(x, y, z)
    }

    fn is_column_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        self.src.is_column_loaded(chunk_x, chunk_z)
    }

    fn world_border(&self) -> Option<WorldBorder> {
        self.src.world_border()
    }
}

impl<P: Physics, S: BlockSource + ?Sized> BlockView for SourceView<'_, P, S> {
    type State = P::Block;

    #[inline]
    fn block(&self, x: i32, y: i32, z: i32) -> P::Block {
        match self.raw(x, y, z) {
            Some(r) => P::decode(r),
            None => P::air(),
        }
    }

    #[inline]
    fn is_chunk_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        self.src.is_column_loaded(chunk_x, chunk_z)
    }

    fn world_border(&self) -> WorldBorder {
        self.src.world_border().unwrap_or_default()
    }

    #[inline(always)]
    fn shared_cache(&self) -> Option<&SharedCache<P::Block>> {
        Some(&self.cache)
    }
}

impl<P: Physics, S: BlockSource + ?Sized> PlayerView for SourceView<'_, P, S> {
    #[inline]
    fn using_item(&self) -> bool {
        self.using_item
    }
}

#[cfg(all(test, feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
mod tests {
    use super::*;
    use crate::MemorySource;

    /// A block set in a view counts from the next tick on, whatever its ticks have read before.
    fn dug<P: Physics>() {
        let mut world = MemorySource::new();
        let stone = P::VERSION.block_state("stone").unwrap();
        world.fill([-3, 60, -3], [3, 63, 3], stone);
        let mut view = SourceView::<P, _>::new(&world);
        let mut s = P::new_state([0.5, 64.0, 0.5], 0.0, 0.0);
        let mut run = |view: &SourceView<'_, P, _>| {
            for _ in 0..8 {
                P::tick(&mut s, Keys::NONE, 0.0, 0.0, view);
            }
            P::observe(&s).pos[1]
        };
        assert_eq!(run(&view), 64.0, "{:?}", P::VERSION);
        view.set([0, 63, 0], 0);
        assert_eq!(run(&view), 63.0, "{:?}", P::VERSION);
        view.set([0, 62, 0], 0);
        assert_eq!(run(&view), 62.0, "{:?}", P::VERSION);
        let later = SourceView::<P, _>::with_overrides(&world, view.into_overrides());
        assert_eq!(run(&later), 62.0, "{:?}", P::VERSION);
    }

    #[test]
    fn set_blocks_count_at_once() {
        dug::<P18>();
        dug::<P12>();
        dug::<P16>();
        #[cfg(feature = "v26_1")]
        dug::<P26>();
        #[cfg(feature = "v26_2")]
        dug::<P262>();
        #[cfg(feature = "v26_3")]
        dug::<P263>();
        #[cfg(feature = "v26_4")]
        dug::<P264>();
    }
}
