//! The modern client player tick (`LocalPlayer.tick`): input, sprint and flight toggles, poses
//! scaled by the `scale` attribute, swimming, fluids, climbing, block effects, the movement
//! attributes, collision with candidate step-up heights, the sneak edge back-off, the
//! supporting block, inside-block effects swept along the move, auto-jump and the packets.

// Vanilla's negated float comparisons are kept as written: they decide the NaN cases.
#![allow(clippy::neg_cmp_op_on_partial_ord, clippy::nonminimal_bool)]

use super::rules::shared::{BlockKind, block_flags as bf, state_flags as sf};

use super::attr::{Attribute, ModifierId, SPRINT_AMOUNT, sprinting_id};
use super::collide::{
    Border, Ents, Extra, Moving, Placed, Plain, ShapeCtx, World, collide, make_box,
};
use super::ext::{self, PlayerExt};
use super::fluid::kind;
use super::inside::{Movement, Visited, axis_order, for_each_block_between};
use super::math::{
    self as m, DEG_TO_RAD, V3, approx_equal, bx, clamp, deflate, floor, intersects, java_max,
    java_min, mv, sqrt_f,
};
use super::rules::Rules;
use crate::input::{Abilities, Keys, Packet, Packets, TickInput};
use crate::math::Aabb;
use crate::world::{BlockView, TickCache};

/// Entity pose.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Pose {
    /// Standing (0.6 x 1.8, eyes 1.62).
    #[default]
    Standing,
    /// Crouching (0.6 x 1.5, eyes 1.27).
    Crouching,
    /// Swimming / crawling (0.6 x 0.6, eyes 0.4).
    Swimming,
    /// Elytra flight (0.6 x 0.6; not simulated).
    FallFlying,
    /// Riptide spin (0.6 x 0.6; not simulated).
    SpinAttack,
    /// Sleeping (0.2 x 0.2, not scaled; [`PlayerExt::sleeping`](super::PlayerExt::sleeping)).
    Sleeping,
    /// Dying (0.2 x 0.2, fixed; not simulated).
    Dying,
}

impl Pose {
    /// Unscaled `(width, height, eye height)` of the player in this pose (`Avatar.POSES`).
    #[must_use]
    pub fn dimensions(self) -> (f32, f32, f32) {
        match self {
            Pose::Standing => (0.6, 1.8, 1.62),
            Pose::Crouching => (0.6, 1.5, 1.27),
            Pose::Swimming | Pose::FallFlying | Pose::SpinAttack => (0.6, 0.6, 0.4),
            Pose::Sleeping => (0.2, 0.2, 0.2),
            Pose::Dying => (0.2, 0.2, 1.62),
        }
    }

    /// The dimensions scaled like `LivingEntity.getDimensions` (sleeping and dying are fixed).
    #[must_use]
    pub fn scaled(self, scale: f32) -> Dimensions {
        let (w, h, e) = self.dimensions();
        if matches!(self, Pose::Sleeping | Pose::Dying) || scale == 1.0 {
            Dimensions {
                width: w,
                height: h,
                eye_height: e,
            }
        } else {
            Dimensions {
                width: w * scale,
                height: h * scale,
                eye_height: e * scale,
            }
        }
    }
}

/// An entity's current box size and eye height (vanilla `dimensions` + `eyeHeight`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dimensions {
    /// Width.
    pub width: f32,
    /// Height.
    pub height: f32,
    /// Eye height.
    pub eye_height: f32,
}

/// The movement attributes of the client player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Attributes {
    /// `movement_speed` (player base 0.1F, range 0..1024).
    pub movement_speed: Attribute,
    /// `step_height` (0.6, 0..10).
    pub step_height: Attribute,
    /// `gravity` (0.08, -1..1).
    pub gravity: Attribute,
    /// `jump_strength` (0.42F, 0..32).
    pub jump_strength: Attribute,
    /// `sneaking_speed` (0.3, 0..1).
    pub sneaking_speed: Attribute,
    /// `movement_efficiency` (0, 0..1).
    pub movement_efficiency: Attribute,
    /// `water_movement_efficiency` (0, 0..1).
    pub water_movement_efficiency: Attribute,
    /// `scale` (1, 0.0625..16).
    pub scale: Attribute,
    /// `safe_fall_distance` (3, -1024..1024).
    pub safe_fall_distance: Attribute,
}

impl Default for Attributes {
    fn default() -> Self {
        Attributes {
            movement_speed: Attribute::new(f64::from(0.1f32), 0.0, 1024.0),
            step_height: Attribute::new(0.6, 0.0, 10.0),
            gravity: Attribute::new(0.08, -1.0, 1.0),
            jump_strength: Attribute::new(f64::from(0.42f32), 0.0, 32.0),
            sneaking_speed: Attribute::new(0.3, 0.0, 1.0),
            movement_efficiency: Attribute::new(0.0, 0.0, 1.0),
            water_movement_efficiency: Attribute::new(0.0, 0.0, 1.0),
            scale: Attribute::new(1.0, 0.0625, 16.0),
            safe_fall_distance: Attribute::new(3.0, -1024.0, 1024.0),
        }
    }
}

/// Which attribute an attributes packet entry is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AttributeKind {
    /// `minecraft:movement_speed`.
    MovementSpeed,
    /// `minecraft:step_height`.
    StepHeight,
    /// `minecraft:gravity`.
    Gravity,
    /// `minecraft:jump_strength`.
    JumpStrength,
    /// `minecraft:sneaking_speed`.
    SneakingSpeed,
    /// `minecraft:movement_efficiency`.
    MovementEfficiency,
    /// `minecraft:water_movement_efficiency`.
    WaterMovementEfficiency,
    /// `minecraft:scale`.
    Scale,
    /// `minecraft:safe_fall_distance`.
    SafeFallDistance,
}

impl AttributeKind {
    /// The kind for a registry name (`minecraft:` optional); `None` for attributes movement
    /// does not read.
    #[must_use]
    pub fn from_name(name: &str) -> Option<AttributeKind> {
        Some(match name.strip_prefix("minecraft:").unwrap_or(name) {
            "movement_speed" => AttributeKind::MovementSpeed,
            "step_height" => AttributeKind::StepHeight,
            "gravity" => AttributeKind::Gravity,
            "jump_strength" => AttributeKind::JumpStrength,
            "sneaking_speed" => AttributeKind::SneakingSpeed,
            "movement_efficiency" => AttributeKind::MovementEfficiency,
            "water_movement_efficiency" => AttributeKind::WaterMovementEfficiency,
            "scale" => AttributeKind::Scale,
            "safe_fall_distance" => AttributeKind::SafeFallDistance,
            _ => return None,
        })
    }
}

impl Attributes {
    /// The instance of an attribute kind.
    pub fn get_mut(&mut self, k: AttributeKind) -> &mut Attribute {
        match k {
            AttributeKind::MovementSpeed => &mut self.movement_speed,
            AttributeKind::StepHeight => &mut self.step_height,
            AttributeKind::Gravity => &mut self.gravity,
            AttributeKind::JumpStrength => &mut self.jump_strength,
            AttributeKind::SneakingSpeed => &mut self.sneaking_speed,
            AttributeKind::MovementEfficiency => &mut self.movement_efficiency,
            AttributeKind::WaterMovementEfficiency => &mut self.water_movement_efficiency,
            AttributeKind::Scale => &mut self.scale,
            AttributeKind::SafeFallDistance => &mut self.safe_fall_distance,
        }
    }
}

/// Status effects the client reads for movement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Effects {
    /// Jump boost amplifier.
    pub jump_boost: Option<i32>,
    /// Blindness (no sprinting: `isMobilityRestricted`).
    pub blindness: bool,
    /// Slow falling (gravity capped at 0.01 while falling).
    pub slow_falling: bool,
    /// Levitation amplifier.
    pub levitation: Option<i32>,
    /// Dolphin's grace (water drag 0.96).
    pub dolphins_grace: bool,
    /// Weaving (cobweb slows less).
    pub weaving: bool,
}

/// The item use effects of the item in use (`minecraft:use_effects` component; vanilla default:
/// no sprinting, speed x0.2).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UseEffects {
    /// `can_sprint`.
    pub can_sprint: bool,
    /// `speed_multiplier`.
    pub speed_multiplier: f32,
}

impl Default for UseEffects {
    fn default() -> Self {
        UseEffects {
            can_sprint: false,
            speed_multiplier: 0.2,
        }
    }
}

/// The client's movement input (`ClientInput`): held keys and the normalised move vector.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ClientInput {
    /// Key presses (`Input`).
    pub keys: Keys,
    /// `(left impulse, forward impulse)`, normalised.
    pub move_vector: [f32; 2],
}

impl ClientInput {
    fn has_forward_impulse(&self) -> bool {
        self.move_vector[1] > 1.0e-5
    }
}

/// What the server was last told (`LocalPlayer` `xLast`, ... fields).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SentState {
    /// Last sent position.
    pub pos: [f64; 3],
    /// Last sent yaw.
    pub yaw: f32,
    /// Last sent pitch.
    pub pitch: f32,
    /// Last sent on-ground flag.
    pub on_ground: bool,
    /// Last sent horizontal collision flag.
    pub horizontal_collision: bool,
    /// Last sent sprint state.
    pub sprinting: bool,
    /// Ticks since the last position packet.
    pub position_reminder: i32,
    /// Last sent key state (`player_input`).
    pub input: Keys,
}

/// The level the player is in (from the login / respawn packet's dimension type).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LevelInfo {
    /// Lowest block Y.
    pub min_y: i32,
    /// Number of block rows.
    pub height: i32,
    /// `fast_lava` dimension attribute (the nether: lava pushes 0.007 instead of 0.0023333).
    pub fast_lava: bool,
}

impl Default for LevelInfo {
    fn default() -> Self {
        LevelInfo {
            min_y: -64,
            height: 384,
            fast_lava: false,
        }
    }
}

/// Client options movement reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClientOptions {
    /// Auto-jump (vanilla default off in 26.1).
    pub auto_jump: bool,
    /// Sprint double-tap window in ticks (vanilla default 7).
    pub sprint_window: i32,
}

impl Default for ClientOptions {
    fn default() -> Self {
        ClientOptions {
            auto_jump: false,
            sprint_window: 7,
        }
    }
}

/// The complete modern movement state of the client player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerState {
    /// Position (feet).
    pub pos: [f64; 3],
    /// Bounding box.
    pub bb: Aabb,
    /// Velocity (`deltaMovement`).
    pub vel: [f64; 3],
    /// Yaw.
    pub yaw: f32,
    /// Pitch.
    pub pitch: f32,
    /// Pose.
    pub pose: Pose,
    /// Current box size (vanilla `dimensions`; refreshed on pose and scale changes).
    pub dims: Dimensions,
    /// On ground.
    pub on_ground: bool,
    /// Horizontal collision of the last move.
    pub horizontal_collision: bool,
    /// The horizontal collision was "minor" (sprinting continues).
    pub minor_horizontal_collision: bool,
    /// Vertical collision of the last move.
    pub vertical_collision: bool,
    /// Vertical collision while moving down.
    pub vertical_collision_below: bool,
    /// Fall distance (a double in 26.x).
    pub fall_distance: f64,
    /// Stuck multiplier for the next move (cobweb, berry bush, powder snow); zero when unset.
    pub stuck_multiplier: [f64; 3],
    /// Main supporting block.
    pub supporting_block: Option<[i32; 3]>,
    /// On ground without a supporting block.
    pub on_ground_no_blocks: bool,
    /// Touching water (`wasTouchingWater`).
    pub touching_water: bool,
    /// Water height above the box bottom.
    pub water_height: f64,
    /// Lava height above the box bottom.
    pub lava_height: f64,
    /// Eyes in water (from the last fluid sweep).
    pub eye_in_water: bool,
    /// Eyes in lava (from the last fluid sweep).
    pub eye_in_lava: bool,
    /// `Player.wasUnderwater` (eyes in water at the start of the tick).
    pub was_underwater: bool,
    /// In powder snow (set by the inside-block sweep).
    pub in_powder_snow: bool,
    /// In powder snow last tick.
    pub was_in_powder_snow: bool,
    /// Before the first entity tick (`firstTick`: lava is ignored).
    pub first_tick: bool,
    /// Swimming flag.
    pub swimming: bool,
    /// Sprinting flag.
    pub sprinting: bool,
    /// Client crouching decision of this tick.
    pub crouching: bool,
    /// Abilities.
    pub abilities: Abilities,
    /// Spectator mode.
    pub spectator: bool,
    /// No-clip movement (set from spectator mode each tick).
    pub no_physics: bool,
    /// Jump cooldown (`noJumpDelay`).
    pub no_jump_delay: i32,
    /// Jump input copied into the entity.
    pub jumping: bool,
    /// Sideways input after modification (`xxa`).
    pub xxa: f32,
    /// Forward input after modification (`zza`).
    pub zza: f32,
    /// Creative flight double-tap window (`jumpTriggerTime`).
    pub jump_trigger_time: i32,
    /// Sprint double-tap window (`sprintTriggerTime`).
    pub sprint_trigger_time: i32,
    /// `autoJumpEnabled`: starts `true` and copies the option after each tick's packets.
    pub auto_jump_enabled: bool,
    /// Ticks of forced jump input left from an auto-jump.
    pub auto_jump_time: i32,
    /// Food level.
    pub food_level: i32,
    /// Ticks lived (`tickCount`).
    pub age: i32,
    /// Movement input of the last tick.
    pub input: ClientInput,
    /// Packet bookkeeping.
    pub sent: SentState,
    /// Movement attributes.
    pub attributes: Attributes,
    /// Status effects.
    pub effects: Effects,
    /// Use effects of the item in use.
    pub use_effects: UseEffects,
    /// Leather boots in the feet slot (powder snow).
    pub leather_boots: bool,
    /// Client options.
    pub options: ClientOptions,
    /// The level.
    pub level: LevelInfo,
    /// The scale attribute changed since dimensions were last refreshed.
    pub scale_dirty: bool,
}

impl PlayerState {
    /// A freshly spawned client player (survival defaults, nothing sent yet).
    #[must_use]
    pub fn new(pos: [f64; 3], yaw: f32, pitch: f32) -> PlayerState {
        let dims = Pose::Standing.scaled(1.0);
        PlayerState {
            pos,
            bb: make_box(dims.width, dims.height, pos[0], pos[1], pos[2]),
            vel: [0.0; 3],
            yaw,
            pitch,
            pose: Pose::Standing,
            dims,
            on_ground: false,
            horizontal_collision: false,
            minor_horizontal_collision: false,
            vertical_collision: false,
            vertical_collision_below: false,
            fall_distance: 0.0,
            stuck_multiplier: [0.0; 3],
            supporting_block: None,
            on_ground_no_blocks: false,
            touching_water: false,
            water_height: 0.0,
            lava_height: 0.0,
            eye_in_water: false,
            eye_in_lava: false,
            was_underwater: false,
            in_powder_snow: false,
            was_in_powder_snow: false,
            first_tick: true,
            swimming: false,
            sprinting: false,
            crouching: false,
            abilities: Abilities::default(),
            spectator: false,
            no_physics: false,
            no_jump_delay: 0,
            jumping: false,
            xxa: 0.0,
            zza: 0.0,
            jump_trigger_time: 0,
            sprint_trigger_time: 0,
            auto_jump_enabled: true,
            auto_jump_time: 0,
            food_level: 20,
            age: 0,
            input: ClientInput::default(),
            sent: SentState::default(),
            attributes: Attributes::default(),
            effects: Effects::default(),
            use_effects: UseEffects::default(),
            leather_boots: false,
            options: ClientOptions::default(),
            level: LevelInfo::default(),
            scale_dirty: false,
        }
    }

    /// `getAttributeValue(MOVEMENT_SPEED)`.
    #[must_use]
    pub fn movement_speed(&self) -> f64 {
        self.attributes.movement_speed.value()
    }

    /// `Player.getSpeed()` (the attribute, as a float).
    #[must_use]
    pub fn speed(&self) -> f32 {
        self.movement_speed() as f32
    }

    /// `maxUpStep()`.
    #[must_use]
    pub fn step_height(&self) -> f32 {
        self.attributes.step_height.value() as f32
    }

    /// `getScale()`.
    #[must_use]
    pub fn scale(&self) -> f32 {
        self.attributes.scale.value() as f32
    }

    /// The height of `getVehicleAttachmentPoint` (how far below the vehicle's passenger point
    /// the feet go): 0.6 scaled in the standing and crouching poses, which carry the vehicle
    /// attachment; the other poses' dimensions have none (at the feet: 0).
    #[must_use]
    pub(crate) fn vehicle_attachment(&self) -> f64 {
        match self.pose {
            Pose::Standing | Pose::Crouching => 0.6 * f64::from(self.scale()),
            _ => 0.0,
        }
    }

    /// `isSwimming()` for players.
    #[must_use]
    pub fn is_swimming(&self) -> bool {
        !self.abilities.flying && !self.spectator && self.swimming
    }

    /// `isInLava()`.
    #[must_use]
    pub fn in_lava(&self) -> bool {
        !self.first_tick && self.lava_height > 0.0
    }

    /// `isInWater()`.
    #[must_use]
    pub fn in_water(&self) -> bool {
        self.touching_water
    }

    /// `LocalPlayer.isUnderWater()`.
    #[must_use]
    pub fn is_underwater(&self) -> bool {
        self.was_underwater
    }

    /// `isShiftKeyDown()`.
    #[must_use]
    pub fn shift(&self) -> bool {
        self.input.keys.sneak
    }

    /// `isVisuallyCrawling()`.
    #[must_use]
    pub fn visually_crawling(&self) -> bool {
        self.pose == Pose::Swimming && !self.touching_water
    }

    /// `getEyeY()`.
    #[must_use]
    pub fn eye_y(&self) -> f64 {
        self.pos[1] + f64::from(self.dims.eye_height)
    }

    /// Moves to a position, rebuilding the box from the current dimensions (vanilla `setPos`).
    pub fn set_pos(&mut self, x: f64, y: f64, z: f64) {
        self.pos = [x, y, z];
        self.bb = make_box(self.dims.width, self.dims.height, x, y, z);
    }

    /// `Entity.setPose` with its `refreshDimensions` (the box rebuilt around the position): the
    /// server's pose in our entity data (asleep, awake) takes this path at once.
    pub fn set_pose(&mut self, pose: Pose) {
        if pose == self.pose {
            return;
        }
        self.pose = pose;
        self.dims = pose.scaled(self.scale());
        let [x, y, z] = self.pos;
        self.set_pos(x, y, z);
    }

    /// Sets sprinting like vanilla `LivingEntity.setSprinting`: the flag and the client's sprint
    /// speed modifier (removed, then added again when sprinting).
    pub fn set_sprinting(&mut self, on: bool) {
        self.sprinting = on;
        let id = sprinting_id();
        self.attributes.movement_speed.remove(id);
        if on {
            self.attributes.movement_speed.add(id, SPRINT_AMOUNT, 2);
        }
    }

    /// The attributes packet entry for one attribute: base and modifiers `(id, amount,
    /// operation)` in packet order (the client's sprint modifier is dropped like in vanilla
    /// unless the packet carries it).
    pub fn apply_attribute(
        &mut self,
        kind: AttributeKind,
        base: f64,
        modifiers: &[(ModifierId, f64, u8)],
    ) {
        self.attributes.get_mut(kind).apply_packet(base, modifiers);
        if kind == AttributeKind::Scale {
            self.scale_dirty = true;
        }
    }

    /// Entity motion packet (already decoded from its `LpVec3`).
    pub fn apply_velocity(&mut self, v: [f64; 3]) {
        if v.iter().all(|c| c.is_finite()) {
            self.vel = v;
        }
    }

    /// 26.4 `add_entity_motion` for the player (`handleAddEntityMotion`: `lerpMotion(motion +
    /// impulse)`, no finite check), with the impulse already decoded from its `LpVec3`. 26.4
    /// sends an explosion's knockback this way, before the explosion packet (see
    /// [`Rules::EXPLOSION_MOTION_PACKET`]).
    pub fn add_entity_motion(&mut self, impulse: [f64; 3]) {
        let v = self.vel;
        self.vel = [v[0] + impulse[0], v[1] + impulse[1], v[2] + impulse[2]];
    }

    /// Server position packet with its relative flags (`Relative` bit set: 0 X, 1 Y, 2 Z,
    /// 3 Y_ROT, 4 X_ROT, 5 DELTA_X, 6 DELTA_Y, 7 DELTA_Z, 8 ROTATE_DELTA) and its delta movement.
    /// The client answers with `teleport_confirm` and a position-rotation packet (returned); it
    /// does not update the last sent position. The 26.1 – 26.3 sine table (`ROTATE_DELTA` turns
    /// the motion with it); [`PlayerState::apply_teleport_in`] picks the rule set's.
    pub fn apply_teleport(
        &mut self,
        pos: [f64; 3],
        delta: [f64; 3],
        yaw: f32,
        pitch: f32,
        relative: u32,
    ) -> Packet {
        self.apply_teleport_with(m::Trig::TRUNCATED, pos, delta, yaw, pitch, relative)
    }

    /// [`PlayerState::apply_teleport`] with rule set `R`'s `Mth.sin` / `Mth.cos` (26.4 rounds
    /// the table index).
    pub fn apply_teleport_in<R: Rules>(
        &mut self,
        pos: [f64; 3],
        delta: [f64; 3],
        yaw: f32,
        pitch: f32,
        relative: u32,
    ) -> Packet {
        self.apply_teleport_with(m::Trig::of::<R>(), pos, delta, yaw, pitch, relative)
    }

    fn apply_teleport_with(
        &mut self,
        t: m::Trig,
        pos: [f64; 3],
        delta: [f64; 3],
        yaw: f32,
        pitch: f32,
        relative: u32,
    ) -> Packet {
        let rel = |bit: u32| relative & (1 << bit) != 0;
        let ox = if rel(0) { self.pos[0] } else { 0.0 };
        let oy = if rel(1) { self.pos[1] } else { 0.0 };
        let oz = if rel(2) { self.pos[2] } else { 0.0 };
        let oyaw = if rel(3) { self.yaw } else { 0.0 };
        let opitch = if rel(4) { self.pitch } else { 0.0 };
        let new_pos = [ox + pos[0], oy + pos[1], oz + pos[2]];
        let new_yaw = oyaw + yaw;
        let new_pitch = m::clamp(f64::from(opitch + pitch), -90.0, 90.0) as f32;
        let mut cur = V3::of(self.vel);
        if rel(8) {
            let dy = self.yaw - new_yaw;
            let dx = self.pitch - new_pitch;
            cur = m::x_rot(t, cur, f64::from(dx).to_radians() as f32);
            cur = m::y_rot(t, cur, f64::from(dy).to_radians() as f32);
        }
        let d = |c: f64, ch: f64, bit: u32| if rel(bit) { c + ch } else { ch };
        let vel = [
            d(cur.x, delta[0], 5),
            d(cur.y, delta[1], 6),
            d(cur.z, delta[2], 7),
        ];
        self.set_pos(new_pos[0], new_pos[1], new_pos[2]);
        self.apply_velocity(vel);
        if new_yaw.is_finite() {
            self.yaw = new_yaw;
        }
        if new_pitch.is_finite() {
            self.pitch = (new_pitch % 360.0).clamp(-90.0, 90.0);
        }
        Packet::Move {
            pos: Some(self.pos),
            look: Some((self.yaw, self.pitch)),
            on_ground: false,
            horizontal_collision: false,
        }
    }

    /// Server abilities packet.
    pub fn apply_abilities(&mut self, a: Abilities) {
        self.abilities = a;
    }
}

/// `true` when the player is on a climbable block (vanilla `onClimbable`).
#[must_use]
pub fn on_climbable<R: Rules, W: BlockView<State = R::State>>(p: &PlayerState, w: &W) -> bool {
    let border = Border::new(&w.world_border());
    let world = World::<R, W> {
        w,
        border: &border,
        min_y: p.level.min_y,
        max_y: p.level.min_y + p.level.height - 1,
        ext: Plain,
        _r: core::marker::PhantomData,
    };
    climbable::<R, W, Plain>(&world, p, false)
}

/// `true` when the player is on a climbable block (vanilla `onClimbable`), with the extension
/// state: a gliding player is not on a `#can_glide_through` block (vines).
#[must_use]
pub fn on_climbable_ext<R: Rules, W: BlockView<State = R::State>>(
    p: &PlayerState,
    x: &PlayerExt,
    w: &W,
) -> bool {
    let border = Border::new(&w.world_border());
    let world = World::<R, W> {
        w,
        border: &border,
        min_y: p.level.min_y,
        max_y: p.level.min_y + p.level.height - 1,
        ext: Plain,
        _r: core::marker::PhantomData,
    };
    climbable::<R, W, Plain>(&world, p, x.fall_flying)
}

/// The entity-dependent part of a block collision query (vanilla `EntityCollisionContext`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CollisionContext {
    /// `entity.getY()` (scaffolding / powder snow "above" tests).
    pub feet_y: f64,
    /// `isDescending()` (sneaking players).
    pub descending: bool,
    /// `fallDistance` (over 2.5, powder snow collides as its falling shape).
    pub fall_distance: f64,
    /// `PowderSnowBlock.canEntityWalkOnPowderSnow` (leather boots, or a type in
    /// `#powder_snow_walkable_mobs`), or a falling block.
    pub walks_on_powder_snow: bool,
}

/// The block and world-border part of `Level.noCollision(entity, box)`: `true` when `bb`
/// (`[min_x, min_y, min_z, max_x, max_y, max_z]`) overlaps no block collision shape (unloaded
/// columns have none) and, for an entity at `pos` close to the border, not the border either.
/// Collidable entities (boats, minecarts, shulkers) are not checked. For
/// `ghast_entity::v26_1::Tracker::tick_with`.
#[must_use]
pub fn no_block_collision<R: Rules, W: BlockView<State = R::State>>(
    w: &W,
    level: &LevelInfo,
    pos: [f64; 3],
    bb: [f64; 6],
    ctx: &CollisionContext,
) -> bool {
    let border = Border::new(&w.world_border());
    let world = World::<R, W> {
        w,
        border: &border,
        min_y: level.min_y,
        max_y: level.min_y + level.height - 1,
        ext: Plain,
        _r: core::marker::PhantomData,
    };
    let c = ShapeCtx {
        feet_y: ctx.feet_y,
        descending: ctx.descending,
        fall_distance: ctx.fall_distance,
        leather_boots: ctx.walks_on_powder_snow,
    };
    let q = crate::math::Aabb::new(bb[0], bb[1], bb[2], bb[3], bb[4], bb[5]);
    world.no_collision(pos, &q, &c)
}

/// `Entity.isColliding(pos, state)`: the collision shape of `state` at block `pos` for the
/// entity's context (scaffolding, powder snow) and with the block's model offset (bamboo,
/// pointed dripstone) overlaps `bb` (`[min_x, min_y, min_z, max_x, max_y, max_z]`;
/// `Shapes.joinIsNotEmpty(…, AND)`). The client uses it when a restored block moves the player
/// back (`ClientLevel.syncBlockState`).
#[must_use]
pub fn state_collides<R: Rules>(
    state: R::State,
    pos: [i32; 3],
    bb: [f64; 6],
    ctx: &CollisionContext,
) -> bool {
    let c = ShapeCtx {
        feet_y: ctx.feet_y,
        descending: ctx.descending,
        fall_distance: ctx.fall_distance,
        leather_boots: ctx.walks_on_powder_snow,
    };
    let q = crate::math::Aabb::new(bb[0], bb[1], bb[2], bb[3], bb[4], bb[5]);
    super::collide::placed_shape::<R>(state, pos[0], pos[1], pos[2], Some(&c))
        .is_some_and(|s| super::collide::placed_intersects(&s, &q))
}

fn climbable<R: Rules, W: BlockView<State = R::State>, E: Extra>(
    w: &World<'_, R, W, E>,
    p: &PlayerState,
    gliding: bool,
) -> bool {
    // Player.onClimbable: never while flying; LivingEntity: never for spectators.
    if p.abilities.flying || p.spectator {
        return false;
    }
    let (x, y, z) = (floor(p.pos[0]), floor(p.pos[1]), floor(p.pos[2]));
    let s = w.state(x, y, z);
    let flags = R::block_flags(s);
    if gliding && flags & bf::CAN_GLIDE_THROUGH != 0 {
        return false;
    }
    if flags & bf::CLIMBABLE != 0 {
        return true;
    }
    if flags & bf::TRAPDOOR != 0 {
        let aux = R::phys(s).aux();
        if aux & 1 == 0 {
            return false;
        }
        let below = R::phys(w.state(x, y - 1, z));
        return below.kind() == BlockKind::Ladder as u8 && below.aux() == (aux >> 1) & 3;
    }
    false
}

/// Runs one modern client tick: `LocalPlayer.tick` and its movement packets, in order.
///
/// `input.using_item` is "an item is in use" (`isUsingItem`); its slowdown and sprint rule come
/// from [`PlayerState::use_effects`]. `tick_end` (sent by `Minecraft.tick` after every tick) is not
/// part of the output.
///
/// The same as [`tick_ext`] with a default [`PlayerExt`] (no glider, not gliding).
#[inline(never)]
pub fn tick<R: Rules, W: BlockView<State = R::State>>(
    p: &mut PlayerState,
    input: &TickInput,
    world: &W,
    out: &mut Packets,
) {
    tick_core::<R, W, Plain>(p, &mut Glide::default(), None, Plain, input, world, out);
}

/// [`tick`] with the extension state of the mechanics added after 0.4.0 (gliding and rockets, see
/// [`PlayerExt`]): one `LocalPlayer.tick`, then the tick of every rocket attached to the player
/// (rockets are entities the client ticks after its player).
pub fn tick_ext<R: Rules, W: BlockView<State = R::State>>(
    p: &mut PlayerState,
    x: &mut PlayerExt,
    input: &TickInput,
    world: &W,
    out: &mut Packets,
) {
    tick_in::<R, W>(p, x, &super::Surroundings::default(), input, world, out);
}

/// [`tick_ext`] with the player's surroundings that are not blocks: the boxes of the entities it
/// collides with ([`Surroundings::entities`](super::Surroundings)).
pub fn tick_in<R: Rules, W: BlockView<State = R::State>>(
    p: &mut PlayerState,
    x: &mut PlayerExt,
    around: &super::Surroundings<'_>,
    input: &TickInput,
    world: &W,
    out: &mut Packets,
) {
    let mut g = Glide {
        fall_flying: x.fall_flying,
        glider: x.glider,
        spin_attack: x.spin_attack,
        auto_spin_ticks: x.auto_spin_ticks,
        riding: None,
        last_yd: 0.0,
        ..Glide::with_attributes(x)
    };
    let pending = x.pending_move.take();
    let ext = Ents(around.entities, around.others);
    tick_core::<R, W, Ents<'_>>(p, &mut g, pending, ext, input, world, out);
    x.fall_flying = g.fall_flying;
    x.auto_spin_ticks = g.auto_spin_ticks;
    if R::FLUID_TRACKERS {
        x.fluid_touched = g.touched;
    }
    x.tick_rockets::<R>(p, |cx, cz| world.is_chunk_loaded(cx, cz));
}

/// [`tick_in`] among moving piston blocks: their shapes collide (`shapes`).
pub(crate) fn tick_among_moving<R: Rules, W: BlockView<State = R::State>>(
    p: &mut PlayerState,
    x: &mut PlayerExt,
    around: &super::Surroundings<'_>,
    input: &TickInput,
    world: &W,
    shapes: &super::moving::MovingShapes,
    out: &mut Packets,
) {
    let mut g = Glide {
        fall_flying: x.fall_flying,
        glider: x.glider,
        spin_attack: x.spin_attack,
        auto_spin_ticks: x.auto_spin_ticks,
        riding: None,
        last_yd: 0.0,
        ..Glide::with_attributes(x)
    };
    let pending = x.pending_move.take();
    let ext = Moving {
        ents: around.entities,
        shapes,
        others: around.others,
    };
    tick_core::<R, W, Moving<'_>>(p, &mut g, pending, ext, input, world, out);
    x.fall_flying = g.fall_flying;
    x.auto_spin_ticks = g.auto_spin_ticks;
    if R::FLUID_TRACKERS {
        x.fluid_touched = g.touched;
    }
    x.tick_rockets::<R>(p, |cx, cz| world.is_chunk_loaded(cx, cz));
}

/// [`tick_in`] for a tick in which something moves the player after its own tick and before the
/// level's entities finished (an opening shulker that ticks after it,
/// [`push_by_opening_shulker`](super::push_by_opening_shulker)): on a rule set that sends the
/// movement packets after the level's entities and block entities
/// ([`Rules::SEND_AFTER_ENTITIES`], 26.3) nothing is sent here; call [`send_after_entities`]
/// once the rest of the level ticked. On the other rule sets it is [`tick_in`].
#[cold]
#[inline(never)]
pub fn tick_in_deferred<R: Rules, W: BlockView<State = R::State>>(
    p: &mut PlayerState,
    x: &mut PlayerExt,
    around: &super::Surroundings<'_>,
    input: &TickInput,
    world: &W,
    out: &mut Packets,
) {
    let shapes = super::moving::MovingShapes::new();
    tick_among_moving::<R, W>(p, x, around, input, world, &shapes, out);
}

/// The movement packets of a tick run with [`tick_in_deferred`] on a rule set that sends them
/// after the level's entities and block entities ([`Rules::SEND_AFTER_ENTITIES`], 26.3:
/// `LocalPlayer.sendChanges` from `Minecraft.tick`); nothing on the other rule sets.
pub fn send_after_entities<R: Rules>(p: &mut PlayerState, out: &mut Packets) {
    if R::SEND_AFTER_ENTITIES {
        send_changes::<R>(p, out);
    }
}

/// A piston moves the player (`PistonMovingBlockEntity.moveEntityByPiston`): `delta` is already
/// within the piston budget of the world tick; `ents` are the entity boxes the move collides with,
/// `shapes` the moving blocks as this move sees them (the pushing direction's left out).
pub(crate) fn move_player_by_piston<R: Rules, W: BlockView<State = R::State>>(
    p: &mut PlayerState,
    x: &mut PlayerExt,
    ents: &[Aabb],
    world: &W,
    shapes: &super::moving::MovingShapes,
    delta: [f64; 3],
) {
    let cache = TickCache::new(world, floor(p.pos[0]), floor(p.pos[1]), floor(p.pos[2]));
    let border = Border::new(&world.world_border());
    let w = World::<R, TickCache<'_, W>, Moving<'_>> {
        w: &cache,
        border: &border,
        min_y: p.level.min_y,
        max_y: p.level.min_y + p.level.height - 1,
        ext: Moving {
            ents,
            shapes,
            others: &[],
        },
        _r: core::marker::PhantomData,
    };
    let mut t = Ctx {
        p,
        x: Glide {
            fall_flying: x.fall_flying,
            glider: x.glider,
            spin_attack: x.spin_attack,
            auto_spin_ticks: x.auto_spin_ticks,
            riding: None,
            last_yd: 0.0,
            ..Glide::with_attributes(x)
        },
        w: &w,
        old_pos: V3::ZERO,
        moves: [None; 4],
        using_item: false,
    };
    t.move_by_piston(V3::new(delta[0], delta[1], delta[2]));
    if R::FLUID_TRACKERS {
        x.fluid_touched = t.x.touched;
    }
}

/// A shulker box lid or an opening shulker moves the player (`Entity.move` with the shulker box
/// or shulker move type, outside the player's own tick): `ents` are the entity boxes the move
/// collides with, `shapes` the moving blocks and lids. The recorded movement is kept for the
/// block effects of the player's next tick (`movementThisTick`; only the first of several such
/// moves between two ticks is kept).
#[cold]
#[inline(never)]
pub(crate) fn move_player_by_shulker<R: Rules, W: BlockView<State = R::State>>(
    p: &mut PlayerState,
    x: &mut PlayerExt,
    ents: &[Aabb],
    world: &W,
    shapes: &super::moving::MovingShapes,
    delta: [f64; 3],
) {
    let cache = TickCache::new(world, floor(p.pos[0]), floor(p.pos[1]), floor(p.pos[2]));
    let border = Border::new(&world.world_border());
    let w = World::<R, TickCache<'_, W>, Moving<'_>> {
        w: &cache,
        border: &border,
        min_y: p.level.min_y,
        max_y: p.level.min_y + p.level.height - 1,
        ext: Moving {
            ents,
            shapes,
            others: &[],
        },
        _r: core::marker::PhantomData,
    };
    let mut t = Ctx {
        p,
        x: Glide {
            fall_flying: x.fall_flying,
            glider: x.glider,
            spin_attack: x.spin_attack,
            auto_spin_ticks: x.auto_spin_ticks,
            riding: None,
            last_yd: 0.0,
            ..Glide::with_attributes(x)
        },
        w: &w,
        old_pos: V3::ZERO,
        moves: [None; 4],
        using_item: false,
    };
    let m = t.move_by_shulker(V3::new(delta[0], delta[1], delta[2]));
    if x.pending_move.is_none() {
        x.pending_move = m;
    }
}

/// `Entity.collide(delta)` of another entity of the client level (a piston moves it): its box,
/// position and step height, the collidable entity boxes `ents`, the moving blocks `shapes` as
/// this move sees them. Returns the movement.
#[allow(clippy::too_many_arguments)]
pub(crate) fn collide_other<R: Rules, W: BlockView<State = R::State>>(
    world: &W,
    level: &LevelInfo,
    pos: [f64; 3],
    bb: &Aabb,
    delta: [f64; 3],
    on_ground: bool,
    step: f32,
    ents: &[Aabb],
    shapes: &super::moving::MovingShapes,
) -> [f64; 3] {
    let border = Border::new(&world.world_border());
    let w = World::<R, W, Moving<'_>> {
        w: world,
        border: &border,
        min_y: level.min_y,
        max_y: level.min_y + level.height - 1,
        ext: Moving {
            ents,
            shapes,
            others: &[],
        },
        _r: core::marker::PhantomData,
    };
    // The entity's collision context (no fall distance, not descending: a mob's client copy).
    let ctx = ShapeCtx {
        feet_y: pos[1],
        descending: false,
        fall_distance: 0.0,
        leather_boots: false,
    };
    collide::<R, W, Moving<'_>>(
        &w,
        pos,
        bb,
        V3::new(delta[0], delta[1], delta[2]),
        on_ground,
        step,
        &ctx,
    )
    .arr()
}

/// The part of [`PlayerExt`] the player's own tick reads and writes (kept small so a plain
/// [`tick`] does not build the rocket list).
///
/// `repr(C)` keeps the fields that start at zero in one run (`last_yd` to `touched`), so the
/// plain tick's [`Glide::default`] is written with as few stores as before 26.4 added
/// `touched` (the two float modifiers, 1 by default, come last).
#[derive(Clone, Copy)]
#[repr(C)]
pub(super) struct Glide {
    /// The player rides a boat (its tick as a passenger, see `boat.rs`).
    pub(super) riding: Option<Ride>,
    /// A boat's `lastYd` (its fall check), boat ticks only.
    pub(super) last_yd: f64,
    /// 26.2 `bounciness` attribute value (see [`Rules::RESTITUTION`]).
    pub(super) bounciness: f64,
    pub(super) auto_spin_ticks: i32,
    pub(super) fall_flying: bool,
    pub(super) glider: bool,
    pub(super) spin_attack: bool,
    /// [`PlayerExt::sleeping`].
    pub(super) sleeping: bool,
    /// 26.4 `Tracker.touchedWhileMoving` since the last fluid update (bit 0 water, bit 1 lava;
    /// see [`Rules::FALL_IN_BLOCK_EFFECTS`]).
    pub(super) touched: u8,
    /// 26.2 `air_drag_modifier` attribute value, as the float `LivingEntity` reads.
    pub(super) air_drag_modifier: f32,
    /// 26.2 `friction_modifier` attribute value, as the float `LivingEntity` reads.
    pub(super) friction_modifier: f32,
}

impl Default for Glide {
    fn default() -> Self {
        Glide {
            fall_flying: false,
            glider: false,
            spin_attack: false,
            auto_spin_ticks: 0,
            sleeping: false,
            riding: None,
            last_yd: 0.0,
            bounciness: 0.0,
            air_drag_modifier: 1.0,
            friction_modifier: 1.0,
            touched: 0,
        }
    }
}

impl Glide {
    /// The movement attribute values and the sleeping flag of the extension state (the rest
    /// default).
    pub(super) fn with_attributes(x: &PlayerExt) -> Glide {
        let a = &x.attributes;
        Glide {
            sleeping: x.sleeping,
            bounciness: a.bounciness.value(),
            air_drag_modifier: a.air_drag_modifier.value() as f32,
            friction_modifier: a.friction_modifier.value() as f32,
            touched: x.fluid_touched,
            ..Glide::default()
        }
    }
}

/// 26.2 `LivingEntity.computeModifiedFriction`: `clamp(1 - (1 - friction) * modifier, 0, 1)`
/// in float (the identity for a modifier of 1 and frictions in `[0.5, 1]`).
#[inline]
fn modified_friction(friction: f32, modifier: f32) -> f32 {
    let v = 1.0f32 - (1.0f32 - friction) * modifier;
    if v < 0.0 { 0.0 } else { v.min(1.0) }
}

/// What a passenger's tick reads from its boat (after the boat's tick).
#[derive(Clone, Copy, Debug)]
pub(super) struct Ride {
    /// Top of the boat's box (the passenger's fluid box starts there).
    pub(super) top: f64,
    /// The boat is under water (the passenger's fluid box is then not cut).
    pub(super) under_water: bool,
    /// The vehicle is a boat (the passenger's fluid box is cut at its top).
    pub(super) boat: bool,
    /// The client moves the vehicle (it sends `vehicle_move` and the sprint state).
    pub(super) controlled: bool,
    /// The boat's position, rotation and ground flag for the move-vehicle packet.
    pub(super) pos: [f64; 3],
    pub(super) yaw: f32,
    pub(super) pitch: f32,
    pub(super) on_ground: bool,
    /// The vehicle is `LocalPlayer.jumpableVehicle()` (a saddled horse) with no jump cooldown:
    /// the jump key charges its jump bar.
    pub(super) jumpable: bool,
    /// `vehicleCanSprint`: the vehicle can sprint (a camel) and the client moves it.
    pub(super) can_sprint: bool,
    /// The player's `jumpRidingTicks` and `jumpRidingScale` (in and out).
    pub(super) jump_ticks: i32,
    pub(super) jump_scale: f32,
    /// The jump key was let go with the bar at this strength (`onPlayerJump` of the vehicle).
    pub(super) jump_out: Option<i32>,
}

impl Ride {
    /// A vehicle that is no living mount (a boat, a minecart).
    pub(super) fn vehicle(boat: bool, controlled: bool, pos: [f64; 3]) -> Ride {
        Ride {
            top: 0.0,
            under_water: false,
            boat,
            controlled,
            pos,
            yaw: 0.0,
            pitch: 0.0,
            on_ground: false,
            jumpable: false,
            can_sprint: false,
            jump_ticks: 0,
            jump_scale: 0.0,
            jump_out: None,
        }
    }
}

#[inline(always)]
pub(super) fn tick_core<R: Rules, W: BlockView<State = R::State>, E: Extra>(
    p: &mut PlayerState,
    x: &mut Glide,
    pending: Option<Movement>,
    ext: E,
    input: &TickInput,
    world: &W,
    out: &mut Packets,
) {
    if f32::is_finite(input.yaw) {
        p.yaw = input.yaw;
    }
    if f32::is_finite(input.pitch) {
        p.pitch = (input.pitch % 360.0).clamp(-90.0, 90.0);
    }
    let [x0, y0, z0] = p.pos.map(floor);
    let rows = (p.level.min_y, p.level.min_y + p.level.height - 1);
    match world.shared_cache() {
        Some(c) => {
            let cache = c.lend(world, [x0, y0, z0], rows);
            tick_cached::<R, _, E>(p, x, pending, ext, input, &cache, rows, out);
        }
        None => {
            let cache = TickCache::new(world, x0, y0, z0);
            tick_cached::<R, _, E>(p, x, pending, ext, input, &cache, rows, out);
        }
    }
}

/// The tick itself, on the block cache it was given.
#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn tick_cached<R: Rules, C: BlockView<State = R::State>, E: Extra>(
    p: &mut PlayerState,
    x: &mut Glide,
    pending: Option<Movement>,
    ext: E,
    input: &TickInput,
    cache: &C,
    (min_y, max_y): (i32, i32),
    out: &mut Packets,
) {
    let border = Border::new(&cache.world_border());
    let w = World::<R, C, E> {
        w: cache,
        border: &border,
        min_y,
        max_y,
        ext,
        _r: core::marker::PhantomData,
    };
    let mut t = Ctx {
        p,
        x: *x,
        w: &w,
        old_pos: V3::ZERO,
        moves: [pending, None, None, None],
        using_item: input.using_item,
    };
    t.tick(&input.keys, out);
    *x = t.x;
}

/// The client's riptide launch (`TridentItem.releaseUsing` with riptide, on the client), in vanilla
/// order: the push along the look vector with `strength`, the 20-tick spin counter, and on the
/// ground a move 1.2 blocks up (`LocalPlayer.move`, collisions and auto-jump included).
///
/// Call it where the client releases the use key (before the tick, in `Minecraft.handleKeybinds`)
/// when vanilla's conditions hold: the trident was in use for at least 10 player ticks, its
/// riptide strength (`EnchantmentHelper.getTridentSpinAttackStrength`, from the enchantment's
/// `minecraft:trident_spin_attack_strength` effect) is above 0, the player is in water or rain
/// ([`in_water_or_rain`]) and not riding, and the next point of damage will not break the
/// trident. The release packet (`player_action` `RELEASE_USE_ITEM`) is the caller's.
pub fn riptide<R: Rules, W: BlockView<State = R::State>>(
    p: &mut PlayerState,
    x: &mut PlayerExt,
    world: &W,
    strength: f32,
) {
    riptide_in::<R, W>(p, x, &super::Surroundings::default(), world, strength);
}

/// [`riptide`] with the boxes of the entities the player collides with
/// ([`Surroundings::entities`](super::Surroundings), as they are at the key handling, before
/// the tick): the ground launch's move up stops at a boat, raft or shulker over the player like
/// at a block (`Entity.collide` reads the level's entity collisions).
pub fn riptide_in<R: Rules, W: BlockView<State = R::State>>(
    p: &mut PlayerState,
    x: &mut PlayerExt,
    around: &super::Surroundings<'_>,
    world: &W,
    strength: f32,
) {
    let d = DEG_TO_RAD;
    let (yaw, pitch) = (p.yaw, p.pitch);
    let mut xd = -R::sin(f64::from(yaw * d)) * R::cos(f64::from(pitch * d));
    let mut yd = -R::sin(f64::from(pitch * d));
    let mut zd = R::cos(f64::from(yaw * d)) * R::cos(f64::from(pitch * d));
    let dist = sqrt_f(xd * xd + yd * yd + zd * zd);
    xd *= strength / dist;
    yd *= strength / dist;
    zd *= strength / dist;
    // Entity.push(double, double, double)
    let (fx, fy, fz) = (f64::from(xd), f64::from(yd), f64::from(zd));
    if fx.is_finite() && fy.is_finite() && fz.is_finite() {
        let v = V3::of(p.vel).add(V3::new(fx, fy, fz));
        if v.is_finite() {
            p.vel = v.arr();
        }
    }
    x.auto_spin_ticks = 20;
    if p.on_ground {
        let cache = TickCache::new(world, floor(p.pos[0]), floor(p.pos[1]), floor(p.pos[2]));
        let border = Border::new(&world.world_border());
        let w = World::<R, TickCache<'_, W>, Ents<'_>> {
            w: &cache,
            border: &border,
            min_y: p.level.min_y,
            max_y: p.level.min_y + p.level.height - 1,
            ext: Ents(around.entities, &[]),
            _r: core::marker::PhantomData,
        };
        let mut t = Ctx {
            p,
            x: Glide {
                fall_flying: x.fall_flying,
                glider: x.glider,
                spin_attack: x.spin_attack,
                auto_spin_ticks: x.auto_spin_ticks,
                riding: None,
                last_yd: 0.0,
                ..Glide::with_attributes(x)
            },
            w: &w,
            old_pos: V3::ZERO,
            moves: [None; 4],
            using_item: false,
        };
        t.old_pos = t.pos();
        t.move_self(V3::new(0.0, f64::from(1.199_999_9f32), 0.0));
        // The move is recorded for the tick's inside-block sweep (Entity.movementThisTick).
        x.pending_move = t.moves[0];
    }
}

/// `isInWaterOrRain()`: in water, or `raining` and rain reaches the block position or the block
/// at the top of the box: it is not below the world and no motion-blocking block (one that
/// `blocksMotion()` or holds a fluid) is at or above it in its column. Biome precipitation and sky light are the caller's (`raining`:
/// the level rains and the biome at the player has rain; vanilla also needs sky light there).
#[must_use]
pub fn in_water_or_rain<R: Rules, W: BlockView<State = R::State>>(
    p: &PlayerState,
    world: &W,
    raining: bool,
) -> bool {
    if p.touching_water {
        return true;
    }
    if !raining {
        return false;
    }
    let (bx_, bz) = (floor(p.pos[0]), floor(p.pos[2]));
    let top = p.level.min_y + p.level.height;
    // The MOTION_BLOCKING heightmap is at least the bottom of the world: below it no rain.
    let open = |y: i32| {
        y >= p.level.min_y
            && (y..top).all(|yy| {
                let ph = R::phys(world.block(bx_, yy, bz));
                ph.flags() & sf::BLOCKS_MOTION == 0 && kind(ph.fluid()) == 0
            })
    };
    open(floor(p.pos[1])) || open(floor(p.bb.max_y))
}

/// See [`Ctx::fit_key`].
#[derive(Clone, Copy, PartialEq)]
struct FitKey {
    pos: [u64; 3],
    fall_distance: u64,
    scale: u32,
    descending: bool,
    leather_boots: bool,
}

#[cfg(test)]
thread_local! {
    /// How many ticks of this thread answered their second standing-pose test from the first.
    pub(super) static STILL: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

pub(super) struct Ctx<'a, 'b, R: Rules, W, E: Extra> {
    pub(super) p: &'a mut PlayerState,
    pub(super) x: Glide,
    pub(super) w: &'a World<'b, R, W, E>,
    pub(super) old_pos: V3,
    pub(super) moves: [Option<Movement>; 4],
    pub(super) using_item: bool,
}

impl<R: Rules, W: BlockView<State = R::State>, E: Extra> Ctx<'_, '_, R, W, E> {
    /// `isPassenger()` (the extended tick only).
    #[inline(always)]
    fn riding(&self) -> bool {
        E::ON && self.x.riding.is_some()
    }

    pub(super) fn ctx(&self) -> ShapeCtx {
        ShapeCtx {
            feet_y: self.p.pos[1],
            descending: self.p.shift(),
            fall_distance: self.p.fall_distance,
            leather_boots: self.p.leather_boots,
        }
    }

    fn vel(&self) -> V3 {
        V3::of(self.p.vel)
    }

    fn set_vel(&mut self, v: V3) {
        if v.is_finite() {
            self.p.vel = v.arr();
        }
    }

    fn pos(&self) -> V3 {
        V3::of(self.p.pos)
    }

    fn tick(&mut self, keys: &Keys, out: &mut Packets) {
        // ClientLevel.tickNonPassenger
        self.old_pos = self.pos();
        self.p.age += 1;
        // Player.tick
        self.p.no_physics = self.p.spectator;
        if self.p.spectator || self.riding() {
            self.set_on_ground(false, None);
        }
        // LocalPlayer.updateIsUnderwater
        self.p.was_underwater = self.p.eye_in_water;
        // LivingEntity.tick -> Entity.baseTick
        self.base_tick();
        // (updatingUsingItem: the caller tracks item use.)
        let stood = self.ai_step(keys, out);
        // refreshDirtyAttributes: a scale change rebuilds the box from the position.
        if self.p.scale_dirty {
            self.p.scale_dirty = false;
            self.refresh_dimensions();
        }
        // Player.tick continues
        let x = clamp(self.p.pos[0], -2.999_999_9e7, 2.999_999_9e7);
        let z = clamp(self.p.pos[2], -2.999_999_9e7, 2.999_999_9e7);
        if x != self.p.pos[0] || z != self.p.pos[2] {
            let y = self.p.pos[1];
            self.p.set_pos(x, y, z);
        }
        self.update_pose(stood);
        if R::SEND_AFTER_ENTITIES && E::MOVING {
            // 26.3 among moving blocks: `sendChanges` runs after the pistons moved the player
            // (`send_changes`, called by the piston module).
            return;
        }
        // LocalPlayer.tick (26.3: sendChanges): player input, then position.
        if self.p.input.keys != self.p.sent.input {
            out.push(Packet::PlayerInput(self.p.input.keys));
            self.p.sent.input = self.p.input.keys;
        }
        if let Some(r) = self.x.riding.filter(|_| E::ON) {
            self.send_passenger(r, out);
        } else {
            self.send_position(out);
        }
    }

    fn base_tick(&mut self) {
        let p = &mut *self.p;
        p.was_in_powder_snow = p.in_powder_snow;
        p.in_powder_snow = false;
        if R::FLUID_TRACKERS {
            // 26.4: `isInLava` has no `firstTick` guard (the only reader of the flag here).
            p.first_tick = false;
        }
        self.update_fluid_interaction();
        // updateSwimming (Player: flying -> false)
        let riding = self.riding();
        let p = &mut *self.p;
        if p.abilities.flying || riding {
            p.swimming = false;
        } else if p.is_swimming() {
            p.swimming = p.sprinting && p.touching_water;
        } else {
            let fluid_here = kind(
                self.w
                    .fluid(floor(p.pos[0]), floor(p.pos[1]), floor(p.pos[2])),
            );
            // 26.4: `isEyeInFluid(#swimmable)` of this tick's sweep.
            let eyes = if R::EYE_IN_FLUID_NOW {
                p.eye_in_water
            } else {
                p.is_underwater()
            };
            p.swimming = p.sprinting && eyes && fluid_here == 1;
        }
        let p = &mut *self.p;
        if !R::FLUID_TRACKERS && p.in_lava() {
            p.fall_distance *= 0.5;
        }
        p.first_tick = false;
    }

    /// `Entity.updateFluidInteraction`.
    pub(super) fn update_fluid_interaction(&mut self) {
        let p = &*self.p;
        // isPushedByFluid (a nautilus is not).
        let pushed = !p.abilities.flying && !(E::MOUNT && self.w.ext.mount().not_pushed_by_fluid);
        let block_xz = [floor(p.pos[0]), floor(p.pos[2])];
        let fi = if let Some(r) = self.x.riding.filter(|_| E::ON) {
            self.passenger_fluids(r, block_xz, !pushed)
        } else {
            self.w
                .fluid_interaction(&p.bb, block_xz, p.eye_y(), !pushed)
        };
        let p = &mut *self.p;
        // 26.4: a tracker of the last update outlives this one while it had a height or the eyes
        // in it (`Tracker.reset`); the movement's fluid visits start over.
        let kept = R::FLUID_TRACKERS
            && (p.water_height != 0.0 || p.eye_in_water || p.lava_height != 0.0 || p.eye_in_lava);
        if R::FLUID_TRACKERS {
            self.x.touched = 0;
        }
        p.water_height = fi.water.height;
        p.lava_height = fi.lava.height;
        p.eye_in_water = fi.water.eyes_inside;
        p.eye_in_lava = fi.lava.eyes_inside;
        let in_water = fi.water.height > 0.0;
        if in_water && !R::FLUID_TRACKERS {
            p.fall_distance = 0.0;
        }
        p.touching_water = in_water;
        if pushed && R::FLUID_TRACKERS {
            let lava_scale = if p.level.fast_lava {
                0.007
            } else {
                0.002_333_333_333_333_333_5
            };
            let player = !(E::VEHICLE || E::MOUNT);
            if let Some(i) = fi.summed_impulse(V3::of(p.vel), lava_scale, player, kept) {
                let v = V3::of(p.vel).add(i);
                if v.is_finite() {
                    p.vel = v.arr();
                }
            }
        } else if pushed {
            let water = if E::VEHICLE || E::MOUNT {
                fi.water.current_impulse_entity(V3::of(p.vel), 0.014)
            } else {
                fi.water.current_impulse(V3::of(p.vel), 0.014)
            };
            if in_water && let Some(i) = water {
                let v = V3::of(p.vel).add(i);
                if v.is_finite() {
                    p.vel = v.arr();
                }
            }
            if fi.lava.height > 0.0 {
                let scale = if p.level.fast_lava {
                    0.007
                } else {
                    0.002_333_333_333_333_333_5
                };
                let lava = if E::VEHICLE || E::MOUNT {
                    fi.lava.current_impulse_entity(V3::of(p.vel), scale)
                } else {
                    fi.lava.current_impulse(V3::of(p.vel), scale)
                };
                if let Some(i) = lava {
                    let v = V3::of(p.vel).add(i);
                    if v.is_finite() {
                        p.vel = v.arr();
                    }
                }
            }
        }
    }

    /// The fluid interaction of a boat's passenger (`AbstractBoat.modifyPassengerFluidInteractionBox`):
    /// out of the water while the boat's top is at or above the passenger's, else the box above it.
    #[cold]
    #[inline(never)]
    fn passenger_fluids(
        &self,
        r: Ride,
        block_xz: [i32; 2],
        ignore: bool,
    ) -> super::fluid::Interaction {
        let p = &*self.p;
        let mut b = super::math::deflate(&p.bb, 0.001);
        if r.boat && !r.under_water {
            if r.top >= b.max_y {
                return super::fluid::Interaction::default();
            }
            b.min_y = super::math::java_max(b.min_y, r.top);
        }
        self.w
            .fluid_interaction_in(&b, p.bb.min_y, block_xz, p.eye_y(), ignore)
    }

    /// `canPlayerFitWithinBlocksAndEntitiesWhen(pose)`.
    fn fits(&self, pose: Pose) -> bool {
        let d = pose.scaled(self.p.scale());
        let b = deflate(
            &make_box(
                d.width,
                d.height,
                self.p.pos[0],
                self.p.pos[1],
                self.p.pos[2],
            ),
            1.0e-7,
        );
        self.w.no_collision(self.p.pos, &b, &self.ctx())
    }

    /// Whether this tick probably leaves the player where it is, so that its answers are worth
    /// remembering. Only a guess: [`Self::fit_key`] decides whether an answer still holds.
    #[inline]
    fn at_rest(&self) -> bool {
        self.p.on_ground && self.p.vel[0] == 0.0 && self.p.vel[2] == 0.0
    }

    /// What [`Self::fits`] reads besides the world and the surroundings, which stay the same for
    /// the whole tick.
    fn fit_key(&self) -> FitKey {
        FitKey {
            pos: self.p.pos.map(f64::to_bits),
            fall_distance: self.p.fall_distance.to_bits(),
            scale: self.p.scale().to_bits(),
            descending: self.p.shift(),
            leather_boots: self.p.leather_boots,
        }
    }

    /// `LocalPlayer.aiStep`. Returns the key of its "does the standing pose fit" test when it
    /// does and the player is at rest.
    fn ai_step(&mut self, keys: &Keys, out: &mut Packets) -> Option<FitKey> {
        let mut stood = None;
        let p = &mut *self.p;
        if p.sprint_trigger_time > 0 {
            p.sprint_trigger_time -= 1;
        }
        let was_jumping = p.input.keys.jump;
        let was_shift = p.input.keys.sneak;
        let had_forward = p.input.has_forward_impulse();
        // Vanilla: fits(crouching) && (shift || !fits(standing)). At one scale the pose boxes are
        // nested (same feet and width, heights 0.6 < 1.5 < 1.8), so a fitting standing box
        // answers the crouching one.
        let crouching = if p.abilities.flying || p.is_swimming() || self.riding() {
            false
        } else if self.fits(Pose::Standing) {
            stood = self.at_rest().then(|| self.fit_key());
            self.p.shift()
        } else {
            self.fits(Pose::Crouching)
        };
        let p = &mut *self.p;
        p.crouching = crouching;
        // KeyboardInput.tick
        p.input = read_keys(keys);
        let mut was_auto_jump = false;
        if p.auto_jump_time > 0 {
            p.auto_jump_time -= 1;
            was_auto_jump = true;
            p.input.keys.jump = true;
        }
        // 26.3: no push-out for a passenger (`!isPassenger()`).
        if !p.no_physics && !(R::SEND_AFTER_ENTITIES && self.riding()) {
            let p = &mut *self.p;
            let r = f64::from(p.dims.width) * 0.35;
            let (x, z) = (p.pos[0], p.pos[2]);
            // The four probes mostly test the same few columns and the box does not move in
            // between: each column's answer is remembered.
            let mut memo = ColumnMemo::default();
            self.move_towards_closest_space(x - r, z + r, &mut memo);
            self.move_towards_closest_space(x - r, z - r, &mut memo);
            self.move_towards_closest_space(x + r, z - r, &mut memo);
            self.move_towards_closest_space(x + r, z + r, &mut memo);
        }
        let slow_using = self.using_item && !self.p.use_effects.can_sprint && !self.riding();
        let p = &mut *self.p;
        if was_shift || slow_using || p.input.keys.back {
            p.sprint_trigger_time = 0;
        }
        if self.can_start_sprinting() {
            if !had_forward {
                if self.p.sprint_trigger_time > 0 {
                    self.p.set_sprinting(true);
                } else {
                    self.p.sprint_trigger_time = self.p.options.sprint_window;
                }
            }
            if self.p.input.keys.sprint {
                self.p.set_sprinting(true);
            }
        }
        if self.p.sprinting {
            let stop = if self.p.is_swimming() {
                self.should_stop_swim_sprinting()
            } else {
                self.should_stop_run_sprinting()
            };
            if stop {
                self.p.set_sprinting(false);
            }
        }
        let mut just_toggled = false;
        let riding = self.riding();
        let p = &mut *self.p;
        if p.abilities.allow_flying {
            if p.spectator {
                if !p.abilities.flying {
                    p.abilities.flying = true;
                    just_toggled = true;
                    out.push(Packet::Abilities(p.abilities));
                }
            } else if !was_jumping && p.input.keys.jump && !was_auto_jump {
                if p.jump_trigger_time == 0 {
                    p.jump_trigger_time = 7;
                } else if !p.is_swimming() && (!riding || self.x.riding.is_some_and(|r| r.jumpable))
                {
                    p.abilities.flying = !p.abilities.flying;
                    if p.abilities.flying && p.on_ground {
                        self.jump_from_ground();
                    }
                    just_toggled = true;
                    out.push(Packet::Abilities(self.p.abilities));
                    self.p.jump_trigger_time = 0;
                }
            }
        }
        // jump && !justToggled && !onClimbable && tryToStartFallFlying (the cheap glide conditions
        // first: onClimbable reads the world and has no effect on movement state).
        if self.p.input.keys.jump
            && !just_toggled
            && !was_jumping
            && self.can_start_fall_flying()
            && !self.on_climbable()
        {
            self.x.fall_flying = true;
            out.push(Packet::StartFallFlying);
        }
        let p = &mut *self.p;
        if p.touching_water && p.input.keys.sneak && !p.abilities.flying {
            p.vel[1] += f64::from(-0.04f32);
        }
        if p.abilities.flying {
            let ya = i32::from(p.input.keys.jump) - i32::from(p.input.keys.sneak);
            if ya != 0 {
                p.vel[1] += f64::from(ya as f32 * p.abilities.fly_speed * 3.0);
            }
        }
        if riding {
            self.riding_jump(was_jumping, out);
        }
        let p = &mut *self.p;
        // Player.aiStep
        if p.jump_trigger_time > 0 {
            p.jump_trigger_time -= 1;
        }
        if p.abilities.flying && !riding {
            p.fall_distance = 0.0;
        }
        self.living_ai_step();
        let p = &mut *self.p;
        if p.on_ground && p.abilities.flying && !p.spectator {
            p.abilities.flying = false;
            out.push(Packet::Abilities(p.abilities));
        }
        stood
    }

    /// `LocalPlayer.aiStep`'s jump bar of a jumpable vehicle: charged while the jump key is held,
    /// released into `onPlayerJump` and the `start_riding_jump` action; 10 ticks of cooldown after.
    #[cold]
    #[inline(never)]
    fn riding_jump(&mut self, was_jumping: bool, out: &mut Packets) {
        let jump = self.p.input.keys.jump;
        let Some(r) = self.x.riding.as_mut() else {
            return;
        };
        if !r.jumpable {
            r.jump_scale = 0.0;
            return;
        }
        if r.jump_ticks < 0 {
            r.jump_ticks += 1;
            if r.jump_ticks == 0 {
                r.jump_scale = 0.0;
            }
        }
        if was_jumping && !jump {
            r.jump_ticks = -10;
            let amount = (r.jump_scale * 100.0).floor() as i32;
            r.jump_out = Some(amount);
            out.push(Packet::StartRidingJump { strength: amount });
        } else if !was_jumping && jump {
            r.jump_ticks = 0;
            r.jump_scale = 0.0;
        } else if was_jumping {
            r.jump_ticks += 1;
            r.jump_scale = if r.jump_ticks < 10 {
                r.jump_ticks as f32 * 0.1
            } else {
                0.8 + 2.0 / (r.jump_ticks - 9) as f32 * 0.1
            };
        }
    }

    /// The condition of `Player.tryToStartFallFlying`: not gliding, `canGlide` (not flying, not on
    /// the ground, not riding, no levitation, a usable glider) and not in water (26.3: in no
    /// liquid).
    fn can_start_fall_flying(&self) -> bool {
        let p = &self.p;
        (E::ON && self.x.glider)
            && !(E::ON && self.x.fall_flying)
            && !p.abilities.flying
            && !p.on_ground
            && p.effects.levitation.is_none()
            && !p.touching_water
            && !(R::GLIDE_START_NOT_IN_LAVA && p.in_lava())
            && !self.riding()
    }

    /// `isVisuallyCrawling()`: the swimming pose out of water, or (`LivingEntity`) the gliding pose
    /// kept after gliding stopped.
    fn visually_crawling(&self) -> bool {
        let p = &self.p;
        (p.pose == Pose::Swimming || !(E::ON && self.x.fall_flying) && p.pose == Pose::FallFlying)
            && !p.touching_water
    }

    fn sprinting_possible(&self, allow_shallow: bool) -> bool {
        let p = &self.p;
        // A passenger: vehicleCanSprint (a camel the client moves; no boat can sprint).
        let food = if self.riding() {
            self.x.riding.is_some_and(|r| r.can_sprint)
        } else {
            p.food_level as f32 > 6.0 || p.abilities.allow_flying
        };
        !p.effects.blindness && food && (allow_shallow || !(p.touching_water && !p.is_underwater()))
    }

    fn can_start_sprinting(&self) -> bool {
        let p = &self.p;
        let slow_using = self.using_item && !p.use_effects.can_sprint;
        let moving_slowly = p.crouching || self.visually_crawling();
        // 26.4: `isEyeInFluid(#swimmable)` of this tick's sweep (26.3: `isUnderWater()`).
        let eyes = if R::EYE_IN_FLUID_NOW {
            p.eye_in_water
        } else {
            p.is_underwater()
        };
        !p.sprinting
            && p.input.has_forward_impulse()
            && self.sprinting_possible(p.abilities.flying)
            && !slow_using
            && (!(E::ON && self.x.fall_flying) || eyes)
            && (!moving_slowly || eyes)
    }

    fn should_stop_run_sprinting(&self) -> bool {
        let p = &self.p;
        !self.sprinting_possible(p.abilities.flying)
            || !p.input.has_forward_impulse()
            || p.horizontal_collision && !p.minor_horizontal_collision
    }

    fn should_stop_swim_sprinting(&self) -> bool {
        let p = &self.p;
        !self.sprinting_possible(true)
            || !p.touching_water
            || !p.input.has_forward_impulse() && !p.on_ground && !p.input.keys.sneak
    }

    /// `LocalPlayer.moveTowardsClosestSpace(x, z)`.
    fn move_towards_closest_space(&mut self, x: f64, z: f64, memo: &mut ColumnMemo) {
        let (bx_, bz) = (floor(x), floor(z));
        if !self.suffocates_memo(bx_, bz, memo) {
            return;
        }
        let xd = x - f64::from(bx_);
        let zd = z - f64::from(bz);
        let mut best: Option<(i32, i32)> = None;
        let mut closest = f64::MAX;
        // WEST, EAST, NORTH, SOUTH
        for (dx, dz, d) in [(-1, 0, xd), (1, 0, 1.0 - xd), (0, -1, zd), (0, 1, 1.0 - zd)] {
            if d < closest && !self.suffocates_memo(bx_ + dx, bz + dz, memo) {
                closest = d;
                best = Some((dx, dz));
            }
        }
        match best {
            Some((dx, 0)) => self.p.vel[0] = 0.1 * f64::from(dx),
            Some((0, dz)) => self.p.vel[2] = 0.1 * f64::from(dz),
            _ => {}
        }
    }

    fn suffocates_memo(&self, x: i32, z: i32, memo: &mut ColumnMemo) -> bool {
        if let Some(&(_, r)) = memo.entries[..memo.len].iter().find(|e| e.0 == (x, z)) {
            return r;
        }
        let r = self.suffocates_at(x, z);
        if memo.len < memo.entries.len() {
            memo.entries[memo.len] = ((x, z), r);
            memo.len += 1;
        }
        r
    }

    fn suffocates_at(&self, x: i32, z: i32) -> bool {
        let b = self.p.bb;
        let area = deflate(
            &bx(
                f64::from(x),
                b.min_y,
                f64::from(z),
                f64::from(x) + 1.0,
                b.max_y,
                f64::from(z) + 1.0,
            ),
            1.0e-7,
        );
        self.w.suffocates_in_column(&area, &self.ctx())
    }

    fn living_ai_step(&mut self) {
        let p = &mut *self.p;
        if p.no_jump_delay > 0 {
            p.no_jump_delay -= 1;
        }
        let mut v = V3::of(p.vel);
        if v.horizontal_sqr() < R::HORIZONTAL_CUTOFF_SQ {
            v.x = 0.0;
            v.z = 0.0;
        }
        if v.y.abs() < 0.003 {
            v.y = 0.0;
        }
        p.vel = v.arr();
        // LocalPlayer.applyInput
        let mv_in = self.modify_input(self.p.input.move_vector);
        let p = &mut *self.p;
        p.xxa = mv_in[0];
        p.zza = mv_in[1];
        p.jumping = p.input.keys.jump;
        // jump
        if p.jumping && !p.abilities.flying && R::LIQUID_JUMP_ANY {
            // 26.4: getFluidsToJumpIn(onGround ? threshold : 0).
            let thr = if !p.on_ground || p.dims.eye_height < 0.4 {
                0.0
            } else {
                0.4
            };
            if p.water_height > thr || p.lava_height > thr {
                // addDeltaMovement(0, 0.04F, 0): a signed zero becomes +0.0.
                let v = p.vel;
                p.vel = [v[0] + 0.0, v[1] + f64::from(0.04f32), v[2] + 0.0];
            } else if p.on_ground && p.no_jump_delay == 0 {
                self.jump_from_ground();
                self.p.no_jump_delay = 10;
            }
        } else if p.jumping && !p.abilities.flying {
            let h = if p.in_lava() {
                p.lava_height
            } else {
                p.water_height
            };
            let in_water = p.touching_water && h > 0.0;
            let thr = if p.dims.eye_height < 0.4 { 0.0 } else { 0.4 };
            if !in_water || p.on_ground && !(h > thr) {
                if !p.in_lava() || p.on_ground && !(h > thr) {
                    if (p.on_ground || in_water && h <= thr) && p.no_jump_delay == 0 {
                        self.jump_from_ground();
                        self.p.no_jump_delay = 10;
                    }
                } else {
                    p.vel[1] += f64::from(0.04f32);
                }
            } else {
                p.vel[1] += f64::from(0.04f32);
            }
        } else {
            p.no_jump_delay = 0;
        }
        let p = &mut *self.p;
        // updateFallFlying (client: checkFallDistanceAccumulation only).
        if (E::ON && self.x.fall_flying) && p.vel[1] > -0.5 && p.fall_distance > 1.0 {
            p.fall_distance = 1.0;
        }
        let input = V3::new(f64::from(p.xxa), 0.0, f64::from(p.zza));
        if p.effects.slow_falling || p.effects.levitation.is_some() {
            p.fall_distance = 0.0;
        }
        // The box before the travel (`beforeTravelBox`), kept only while the spin counter runs
        // and other entities are around (the extended tick only).
        let spin_from = if E::ON && self.x.auto_spin_ticks > 0 && !self.w.ext.others().is_empty() {
            Some(p.bb)
        } else {
            None
        };
        self.player_travel(input);
        self.apply_effects_from_blocks();
        // checkAutoSpinAttack: without other entities a horizontal collision ends the counter.
        if E::ON && self.x.auto_spin_ticks > 0 {
            self.x.auto_spin_ticks -= 1;
            if let Some(before) = spin_from {
                self.spin_touch(&before);
            } else if self.p.horizontal_collision {
                self.x.auto_spin_ticks = 0;
            }
        }
    }

    /// `LivingEntity.checkAutoSpinAttack` with other entities around: those in the box the
    /// travel swept (`before` united with the box now). A living one is attacked: the counter
    /// ends and the motion is scaled by -0.2. Others there end nothing and keep a horizontal
    /// collision from ending the counter.
    #[cold]
    #[inline(never)]
    fn spin_touch(&mut self, before: &Aabb) {
        let b = self.p.bb;
        let (x0, y0, z0) = (
            java_min(before.min_x, b.min_x),
            java_min(before.min_y, b.min_y),
            java_min(before.min_z, b.min_z),
        );
        let (x1, y1, z1) = (
            java_max(before.max_x, b.max_x),
            java_max(before.max_y, b.max_y),
            java_max(before.max_z, b.max_z),
        );
        let mut any = false;
        for o in self.w.ext.others() {
            if intersects(&o.bb, x0, y0, z0, x1, y1, z1) {
                any = true;
                if o.living {
                    // Player.attack: the target's hurtClient refuses, the player's motion is
                    // untouched by the attack itself.
                    self.x.auto_spin_ticks = 0;
                    let v = &mut self.p.vel;
                    *v = [v[0] * -0.2, v[1] * -0.2, v[2] * -0.2];
                    return;
                }
            }
        }
        if !any && self.p.horizontal_collision {
            self.x.auto_spin_ticks = 0;
        }
    }

    /// `LocalPlayer.modifyInput`.
    fn modify_input(&self, v: [f32; 2]) -> [f32; 2] {
        let [x, y] = v;
        if x * x + y * y == 0.0 {
            return v;
        }
        let (mut x, mut y) = (x * 0.98, y * 0.98);
        if self.using_item && !self.riding() {
            let k = self.p.use_effects.speed_multiplier;
            x *= k;
            y *= k;
        }
        if self.p.crouching || self.visually_crawling() {
            let k = self.p.attributes.sneaking_speed.value() as f32;
            x *= k;
            y *= k;
        }
        // modifyInputSpeedForSquareMovement
        let len = sqrt_f(x * x + y * y);
        if len <= 0.0 {
            return [x, y];
        }
        let inv = 1.0 / len;
        let (dx, dy) = (x * inv, y * inv);
        let (ax, ay) = (dx.abs(), dy.abs());
        let tan = if ay > ax { ax / ay } else { ay / ax };
        let to_square = sqrt_f(1.0 + tan * tan);
        let l = (len * to_square).min(1.0);
        [dx * l, dy * l]
    }

    fn jump_power(&self) -> f32 {
        let p = &self.p;
        let boost = p.effects.jump_boost.map_or(0.0, |a| 0.1 * (a as f32 + 1.0));
        p.attributes.jump_strength.value() as f32 * 1.0 * self.block_jump_factor() + boost
    }

    /// `jumpFromGround`.
    fn jump_from_ground(&mut self) {
        let jp = self.jump_power();
        if jp <= 1.0e-5 {
            return;
        }
        let p = &mut *self.p;
        p.vel[1] = java_max(f64::from(jp), p.vel[1]);
        if p.sprinting {
            let a = p.yaw * DEG_TO_RAD;
            let add = V3::new(
                f64::from(-R::sin(f64::from(a))) * 0.2,
                0.0,
                f64::from(R::cos(f64::from(a))) * 0.2,
            );
            let v = V3::of(p.vel).add(add);
            if v.is_finite() {
                p.vel = v.arr();
            }
        }
    }

    /// `getBlockJumpFactor`.
    pub(super) fn block_jump_factor(&self) -> f32 {
        let p = &self.p;
        let here = R::jump_factor(
            self.w
                .state(floor(p.pos[0]), floor(p.pos[1]), floor(p.pos[2])),
        );
        let [x, y, z] = self.on_pos(0.500_001);
        let below = R::jump_factor(self.w.state(x, y, z));
        if here == 1.0 { below } else { here }
    }

    /// `getBlockSpeedFactor` (Player, LivingEntity, Entity).
    pub(super) fn block_speed_factor(&self) -> f32 {
        let p = &self.p;
        if p.abilities.flying || (E::ON && self.x.fall_flying) {
            return 1.0;
        }
        let s = self
            .w
            .state(floor(p.pos[0]), floor(p.pos[1]), floor(p.pos[2]));
        let here = R::speed_factor(s);
        let k = R::phys(s).kind();
        let base = if k == BlockKind::Water as u8 || k == BlockKind::BubbleColumn as u8 {
            here
        } else if here == 1.0 {
            let [x, y, z] = self.on_pos(0.500_001);
            R::speed_factor(self.w.state(x, y, z))
        } else {
            here
        };
        let eff = p.attributes.movement_efficiency.value() as f32;
        base + eff * (1.0 - base)
    }

    /// `getOnPos(offset)`.
    pub(super) fn on_pos(&self, offset: f32) -> [i32; 3] {
        let p = &self.p;
        if let Some(s) = p.supporting_block {
            if !(offset > 1.0e-5) {
                return s;
            }
            let flags = R::block_flags(self.w.state(s[0], s[1], s[2]));
            let keep = (f64::from(offset) <= 0.5 && flags & bf::FENCES != 0)
                || flags & bf::WALLS != 0
                || flags & bf::FENCE_GATE != 0;
            if keep {
                return s;
            }
            return [s[0], floor(p.pos[1] - f64::from(offset)), s[2]];
        }
        [
            floor(p.pos[0]),
            floor(p.pos[1] - f64::from(offset)),
            floor(p.pos[2]),
        ]
    }

    /// `Player.travel`.
    fn player_travel(&mut self, input: V3) {
        if self.riding() {
            // Player.travel of a passenger: LivingEntity.travel only.
            self.travel(input);
            return;
        }
        if self.p.is_swimming() {
            let look_y = f64::from(-R::sin(f64::from(self.p.pitch * DEG_TO_RAD)));
            let k = if look_y < -0.2 { 0.085 } else { 0.06 };
            let p = &self.p;
            let above = kind(self.w.fluid(
                floor(p.pos[0]),
                floor(p.pos[1] + 1.0 - 0.1),
                floor(p.pos[2]),
            )) != 0;
            if look_y <= 0.0 || p.jumping || above {
                let v = self.vel();
                self.set_vel(v.add(V3::new(0.0, (look_y - v.y) * k, 0.0)));
            }
        }
        if self.p.abilities.flying {
            let y = self.p.vel[1];
            self.travel(input);
            self.p.vel[1] = y * 0.6;
        } else {
            self.travel(input);
        }
    }

    /// `getFlyingSpeed` (Player; a mount the player controls: a tenth of its speed).
    fn flying_speed(&self) -> f32 {
        let p = &self.p;
        if E::MOUNT {
            p.speed() * 0.1
        } else if p.abilities.flying {
            if p.sprinting {
                p.abilities.fly_speed * 2.0
            } else {
                p.abilities.fly_speed
            }
        } else if p.sprinting {
            0.025_999_999
        } else {
            0.02
        }
    }

    fn gravity(&self) -> f64 {
        let g = self.p.attributes.gravity.value();
        if self.p.vel[1] <= 0.0 && self.p.effects.slow_falling {
            java_min(g, 0.01)
        } else {
            g
        }
    }

    /// `LivingEntity.travel`.
    pub(super) fn travel(&mut self, input: V3) {
        let p = &self.p;
        if (p.touching_water || p.in_lava()) && !p.abilities.flying && !self.stands_in_lava() {
            let falling = p.vel[1] <= 0.0;
            let old_y = p.pos[1];
            let g = self.gravity();
            if self.p.touching_water {
                self.travel_in_water(input, g, falling, old_y);
            } else {
                self.travel_in_lava(input, g, falling, old_y);
            }
        } else if E::ON && self.x.fall_flying {
            self.travel_fall_flying(input);
        } else {
            self.travel_in_air(input);
        }
    }

    /// A strider in a block with lava (`canStandOnFluid` of `shouldTravelInFluid`): it travels as
    /// on land.
    #[inline(always)]
    fn stands_in_lava(&self) -> bool {
        E::MOUNT && self.w.ext.mount().lava_walker && {
            let p = &self.p;
            super::fluid::kind(
                self.w
                    .fluid(floor(p.pos[0]), floor(p.pos[1]), floor(p.pos[2])),
            ) == 2
        }
    }

    /// `LivingEntity.travelFallFlying` (the client part: no wall damage).
    fn travel_fall_flying(&mut self, input: V3) {
        if self.on_climbable() {
            self.travel_in_air(input);
            // stopFallFlying
            self.x.fall_flying = false;
        } else {
            let g = self.gravity();
            let v = ext::glide::<R>(self.vel(), self.p.yaw, self.p.pitch, g);
            self.set_vel(v);
            let v = self.vel();
            self.move_self(v);
        }
    }

    fn travel_in_water(&mut self, input: V3, g: f64, falling: bool, old_y: f64) {
        let p = &self.p;
        let water_slow_down = if E::MOUNT {
            self.w.ext.mount().water_slow_down
        } else {
            0.8
        };
        let mut slow: f32 = if p.sprinting { 0.9 } else { water_slow_down };
        let mut speed: f32 = 0.02;
        let mut ww = p.attributes.water_movement_efficiency.value() as f32;
        if !p.on_ground {
            ww *= 0.5;
        }
        if ww > 0.0 {
            slow += (0.546_000_06 - slow) * ww;
            speed += (p.speed() - speed) * ww;
        }
        if p.effects.dolphins_grace {
            slow = 0.96;
        }
        self.move_relative(speed, input);
        let v = self.vel();
        self.move_self(v);
        let mut v = self.vel();
        if self.p.horizontal_collision && self.on_climbable() {
            v.y = 0.2;
        }
        let v = v.mul(f64::from(slow), f64::from(0.8f32), f64::from(slow));
        let v = self.fluid_falling(g, falling, v);
        self.set_vel(v);
        self.jump_out_of_fluid(old_y);
    }

    fn travel_in_lava(&mut self, input: V3, g: f64, falling: bool, old_y: f64) {
        self.move_relative(0.02, input);
        let v = self.vel();
        self.move_self(v);
        let thr = if self.p.dims.eye_height < 0.4 {
            0.0
        } else {
            0.4
        };
        if self.p.lava_height <= thr {
            let v = self.vel().mul(0.5, f64::from(0.8f32), 0.5);
            let v = self.fluid_falling(g, falling, v);
            self.set_vel(v);
        } else {
            let v = self.vel().scale(0.5);
            self.set_vel(v);
        }
        if g != 0.0 {
            let v = self.vel().add(V3::new(0.0, -g / 4.0, 0.0));
            self.set_vel(v);
        }
        self.jump_out_of_fluid(old_y);
    }

    /// `getFluidFallingAdjustedMovement`.
    fn fluid_falling(&self, g: f64, falling: bool, v: V3) -> V3 {
        if g != 0.0 && !self.p.sprinting {
            let y = if falling && (v.y - 0.005).abs() >= 0.003 && (v.y - g / 16.0).abs() < 0.003 {
                -0.003
            } else {
                v.y - g / 16.0
            };
            V3::new(v.x, y, v.z)
        } else {
            v
        }
    }

    fn jump_out_of_fluid(&mut self, old_y: f64) {
        // 26.4: only while jumping, swimming or steered (a mount the player controls).
        if R::JUMP_OUT_GATED && !(E::MOUNT || self.p.jumping || self.p.is_swimming()) {
            return;
        }
        let v = self.vel();
        if !self.p.horizontal_collision {
            return;
        }
        let dy = v.y + f64::from(0.6f32) - self.p.pos[1] + old_y;
        let probe = mv(&self.p.bb, v.x, dy, v.z);
        if self.w.no_collision(self.p.pos, &probe, &self.ctx())
            && !self.w.contains_any_liquid(&probe)
        {
            self.set_vel(V3::new(v.x, f64::from(0.3f32), v.z));
        }
    }

    fn travel_in_air(&mut self, input: V3) {
        let below = self.on_pos(0.500_001);
        let bf_ = if self.p.on_ground {
            let f = R::friction(self.w.state(below[0], below[1], below[2]));
            if R::RESTITUTION {
                modified_friction(f, self.x.friction_modifier)
            } else {
                f
            }
        } else {
            1.0
        };
        // 26.2: both drags under the air drag modifier (the identity at its default 1).
        let (air_drag, vertical_drag) = if R::RESTITUTION {
            let m = self.x.air_drag_modifier;
            (modified_friction(0.91, m), modified_friction(0.98, m))
        } else {
            (0.91, 0.98)
        };
        let friction = bf_ * air_drag;
        // handleRelativeFrictionAndCalculateMovement (26.2: no friction scaling at or below 0.6)
        let speed = if self.p.on_ground {
            if R::RESTITUTION && f64::from(bf_) <= 0.6 {
                self.p.speed()
            } else {
                self.p.speed() * (0.216_000_02 / (bf_ * bf_ * bf_))
            }
        } else {
            self.flying_speed()
        };
        self.move_relative(speed, input);
        let v = self.handle_on_climbable(self.vel());
        self.set_vel(v);
        let v = self.vel();
        self.move_self(v);
        let mut mvm = self.vel();
        if (self.p.horizontal_collision || self.p.jumping)
            && (self.on_climbable() || self.p.was_in_powder_snow && self.p.leather_boots)
        {
            mvm.y = 0.2;
        }
        let mut y = mvm.y;
        if let Some(amp) = self.p.effects.levitation {
            y += (0.05 * f64::from(amp + 1) - mvm.y) * 0.2;
        } else {
            // The client always has the chunk (ClientLevel.hasChunk is true).
            y -= self.gravity();
        }
        let f = f64::from(friction);
        self.set_vel(V3::new(mvm.x * f, y * f64::from(vertical_drag), mvm.z * f));
    }

    fn on_climbable(&self) -> bool {
        if E::MOUNT && !self.w.ext.mount().climbs {
            return false;
        }
        climbable::<R, W, E>(self.w, self.p, E::ON && self.x.fall_flying)
    }

    /// `handleOnClimbable`.
    fn handle_on_climbable(&mut self, d: V3) -> V3 {
        if !self.on_climbable() {
            return d;
        }
        self.p.fall_distance = 0.0;
        let l = f64::from(0.15f32);
        let xd = clamp(d.x, -l, l);
        let zd = clamp(d.z, -l, l);
        let mut yd = java_max(d.y, -l);
        let p = &self.p;
        let in_scaffolding = R::phys(self.w.state(
            floor(p.pos[0]),
            floor(p.pos[1]),
            floor(p.pos[2]),
        ))
        .kind()
            == BlockKind::Scaffolding as u8;
        if yd < 0.0 && !in_scaffolding && !p.abilities.flying && p.shift() {
            yd = 0.0;
        }
        V3::new(xd, yd, zd)
    }

    /// `moveRelative(speed, input)`.
    fn move_relative(&mut self, speed: f32, input: V3) {
        let len = input.length_sqr();
        if len < 1.0e-7 {
            // getInputVector is Vec3.ZERO: adding it turns a signed zero (26.2 restitution)
            // into +0.0.
            let v = self.vel();
            self.set_vel(V3::new(v.x + 0.0, v.y + 0.0, v.z + 0.0));
            return;
        }
        let v = if len > 1.0 { input.normalize() } else { input }.scale(f64::from(speed));
        let r = f64::from(self.p.yaw * DEG_TO_RAD);
        let (s, c) = (f64::from(R::sin(r)), f64::from(R::cos(r)));
        let add = V3::new(v.x * c - v.z * s, v.y, v.z * c + v.x * s);
        let nv = self.vel().add(add);
        self.set_vel(nv);
    }

    /// `LocalPlayer.move`: the entity move, then auto-jump (a mount: the entity move only).
    fn move_self(&mut self, delta: V3) {
        if E::MOUNT {
            self.entity_move(delta);
            return;
        }
        let (x, z) = (self.p.pos[0], self.p.pos[2]);
        self.entity_move(delta);
        let dx = (self.p.pos[0] - x) as f32;
        let dz = (self.p.pos[2] - z) as f32;
        self.update_auto_jump(dx, dz);
    }

    pub(super) fn set_on_ground(&mut self, on_ground: bool, movement: Option<V3>) {
        self.p.on_ground = on_ground;
        self.check_supporting_block(on_ground, movement);
    }

    /// `checkSupportingBlock`.
    fn check_supporting_block(&mut self, on_ground: bool, movement: Option<V3>) {
        if !on_ground {
            self.p.on_ground_no_blocks = false;
            self.p.supporting_block = None;
            return;
        }
        let b = self.p.bb;
        let test = bx(
            b.min_x,
            b.min_y - 1.0e-6,
            b.min_z,
            b.max_x,
            b.min_y,
            b.max_z,
        );
        let ctx = self.ctx();
        let mut s = self.w.supporting_block(self.p.pos, &test, &ctx);
        if s.is_some() || self.p.on_ground_no_blocks {
            self.p.supporting_block = s;
        } else if let Some(m) = movement {
            let t2 = mv(&test, -m.x, 0.0, -m.z);
            s = self.w.supporting_block(self.p.pos, &t2, &ctx);
            self.p.supporting_block = s;
        }
        self.p.on_ground_no_blocks = s.is_none();
    }

    /// `Entity.move(SELF, delta)`.
    #[inline(always)]
    pub(super) fn entity_move(&mut self, delta: V3) {
        self.entity_move_as::<false, false>(delta);
    }

    /// `LocalPlayer.move(SHULKER_BOX or SHULKER, delta)` (a shulker box lid or a shulker shell
    /// opening into the player): the entity move with the stuck multiplier but without the edge
    /// back-off, then auto-jump. The move stays recorded for the next tick's block effects
    /// (returned).
    #[cold]
    #[inline(never)]
    pub(super) fn move_by_shulker(&mut self, delta: V3) -> Option<Movement> {
        let (x, z) = (self.p.pos[0], self.p.pos[2]);
        self.entity_move_as::<false, true>(delta);
        let dx = (self.p.pos[0] - x) as f32;
        let dz = (self.p.pos[2] - z) as f32;
        self.update_auto_jump(dx, dz);
        self.moves.iter().rev().flatten().next().copied()
    }

    /// `Entity.move(SHULKER_BOX, delta)` of a vehicle or mount the client moves itself (a shulker
    /// box lid opening into it): the entity move without the edge back-off (no auto-jump, that is
    /// the local player's). The move stays recorded in `moves`.
    #[cold]
    #[inline(never)]
    pub(super) fn vehicle_move_by_shulker(&mut self, delta: V3) {
        self.entity_move_as::<false, true>(delta);
    }

    /// `LocalPlayer.move(PISTON, delta)` with `delta` within the piston budget of the world tick
    /// (`limitPistonMovement`, the caller's): the entity move without the stuck multiplier and the
    /// edge back-off, auto-jump, then, as `PistonMovingBlockEntity.moveEntityByPiston` does, the
    /// block effects of that one move at once (its recorded movement is dropped again).
    pub(super) fn move_by_piston(&mut self, delta: V3) {
        let from = self.pos();
        let (x, z) = (self.p.pos[0], self.p.pos[2]);
        self.entity_move_as::<true, false>(delta);
        let dx = (self.p.pos[0] - x) as f32;
        let dz = (self.p.pos[2] - z) as f32;
        self.update_auto_jump(dx, dz);
        let to = self.pos();
        self.apply_effects_of(&[Some(Movement {
            from,
            to,
            axis_dependent: None,
        })]);
        // removeLatestMovementRecording
        if let Some(i) = self.moves.iter().rposition(Option::is_some) {
            self.moves[i] = None;
        }
    }

    /// `Entity.move(SELF or PISTON, delta)`; `SHULKER`: the shulker box / shulker move types
    /// (no edge back-off).
    #[allow(clippy::too_many_lines)]
    fn entity_move_as<const PISTON: bool, const SHULKER: bool>(&mut self, delta: V3) {
        if self.p.no_physics {
            let p = self.pos();
            let n = p.add(delta);
            self.p.set_pos(n.x, n.y, n.z);
            let p = &mut *self.p;
            p.horizontal_collision = false;
            p.vertical_collision = false;
            p.vertical_collision_below = false;
            p.minor_horizontal_collision = false;
            return;
        }
        let mut delta = delta;
        let sm = V3::of(self.p.stuck_multiplier);
        if sm.length_sqr() > 1.0e-7 {
            if !PISTON {
                delta = delta.mul(sm.x, sm.y, sm.z);
            }
            self.p.stuck_multiplier = [0.0; 3];
            self.set_vel(V3::ZERO);
        }
        // Player.maybeBackOffFromEdge: SELF and PLAYER moves only.
        if !E::VEHICLE && !E::MOUNT && !PISTON && !SHULKER {
            delta = self.back_off_from_edge(delta);
        }
        let ctx = self.ctx();
        // A boat has no step height (Entity.maxUpStep).
        let step = if E::VEHICLE {
            0.0
        } else if E::MOUNT {
            // LivingEntity.maxUpStep with a player in control: at least one block.
            f32::max(self.p.step_height(), 1.0)
        } else {
            self.p.step_height()
        };
        let movement = collide::<R, _, E>(
            self.w,
            self.p.pos,
            &self.p.bb,
            delta,
            self.p.on_ground,
            step,
            &ctx,
        );
        let len = movement.length_sqr();
        if len > 1.0e-7 || delta.length_sqr() - len < 1.0e-7 {
            if !R::FALL_IN_BLOCK_EFFECTS
                && self.p.fall_distance != 0.0
                && len >= 1.0
                && self.fall_reset_raycast(movement)
            {
                self.p.fall_distance = 0.0;
            }
            let from = self.pos();
            let to = from.add(movement);
            self.record_movement(Movement {
                from,
                to,
                axis_dependent: Some(delta),
            });
            self.p.set_pos(to.x, to.y, to.z);
        }
        let xc = !approx_equal(delta.x, movement.x);
        let zc = !approx_equal(delta.z, movement.z);
        self.p.horizontal_collision = xc || zc;
        // isLocalInstanceAuthoritative: always for the client player.
        self.p.vertical_collision = delta.y != movement.y;
        self.p.vertical_collision_below = self.p.vertical_collision && delta.y < 0.0;
        let below = self.p.vertical_collision_below;
        self.set_on_ground(below, Some(movement));
        self.p.minor_horizontal_collision = !E::VEHICLE
            && !E::MOUNT
            && self.p.horizontal_collision
            && self.minor_collision(movement);
        let effect_pos = self.on_pos(0.2);
        let effect = self.w.state(effect_pos[0], effect_pos[1], effect_pos[2]);
        if R::FALL_IN_BLOCK_EFFECTS {
            // 26.4: the fall is updated by `applyEffectsFromBlocks` (`update_fall`).
        } else if E::VEHICLE {
            self.boat_fall(movement.y);
        } else if E::MOUNT && self.w.ext.mount().no_fall_check {
            // HappyGhast.checkFallDamage: nothing.
        } else {
            self.check_fall_damage(movement.y);
        }
        if R::RESTITUTION {
            // canSimulateMovement: the client player and the boat it controls.
            if delta.y.abs() > 0.0 && self.p.vertical_collision || self.p.horizontal_collision {
                self.restitute(effect, xc, zc, movement);
            }
        } else {
            if self.p.horizontal_collision {
                let v = self.vel();
                self.set_vel(V3::new(
                    if xc { 0.0 } else { v.x },
                    v.y,
                    if zc { 0.0 } else { v.z },
                ));
            }
            if delta.y != movement.y {
                self.after_fall_on(effect);
            }
        }
        let k = f64::from(self.block_speed_factor());
        let v = self.vel();
        self.set_vel(V3::new(v.x * k, v.y, v.z * k));
    }

    /// 26.2 `Entity.restituteMovementAfterCollisions` (see [`Rules::RESTITUTION`]).
    fn restitute(&mut self, effect: R::State, xc: bool, zc: bool, movement: V3) {
        // isSuppressingBounce: the player's shift key; a boat never.
        let suppress = !E::VEHICLE && self.p.shift();
        // getEntityBounciness: the bounciness attribute of a living entity, 0 for a boat.
        let mut r = if suppress || E::VEHICLE {
            0.0
        } else {
            self.x.bounciness
        };
        let c = self.vel();
        let mut o = c;
        if xc {
            o.x = -c.x * r;
        }
        if zc {
            o.z = -c.z * r;
        }
        if self.p.vertical_collision {
            // getEffectiveGravity: a boat's default gravity, the player's with slow falling.
            let g = if E::VEHICLE { 0.04 } else { self.gravity() };
            if self.p.vertical_collision_below {
                // 26.3 bounces only above the gravity (`-y > g`), 26.2 from it on.
                let fast = if R::BOUNCE_ABOVE_GRAVITY {
                    -c.y > g
                } else {
                    -c.y >= g
                };
                r = if fast && !suppress && R::phys(effect).kind() != BlockKind::HoneyBlock as u8 {
                    java_max(r, f64::from(self.block_bounciness(effect)))
                } else {
                    0.0
                };
            }
            let (gc, drag) = if r > 0.0 {
                let portion = movement.y / c.y;
                (
                    portion * g,
                    m::lerp(portion, 1.0, f64::from(self.air_drag())),
                )
            } else {
                (0.0, 1.0)
            };
            o.y = (gc - c.y) * drag * r;
        }
        self.set_vel(o);
    }

    /// 26.2 `Entity.getBlockBounciness`: the block's bounce restitution (slime blocks 1, beds
    /// 0.75), times 0.8 for an entity that is not living (a boat).
    fn block_bounciness(&self, s: R::State) -> f32 {
        let b = R::bounce_restitution(s);
        if E::VEHICLE { b * 0.8f32 } else { b }
    }

    /// `getAirDrag`: a boat's 1; a living entity's 0.98 under its `air_drag_modifier`.
    fn air_drag(&self) -> f32 {
        if E::VEHICLE {
            1.0
        } else {
            modified_friction(0.98, self.x.air_drag_modifier)
        }
    }

    /// `updateEntityMovementAfterFallOn` of the block landed on.
    fn after_fall_on(&mut self, s: R::State) {
        let flags = R::block_flags(s);
        let kind_ = R::phys(s).kind();
        let v = self.vel();
        // bounceUp: a factor of 1 for living entities, 0.8 for others (a boat).
        let factor = if E::VEHICLE { 0.8 } else { 1.0 };
        if !self.p.shift() && kind_ == BlockKind::SlimeBlock as u8 {
            if v.y < 0.0 {
                self.set_vel(V3::new(v.x, -v.y * factor, v.z));
            }
        } else if !self.p.shift() && flags & bf::BED != 0 {
            if v.y < 0.0 {
                self.set_vel(V3::new(v.x, -v.y * f64::from(0.66f32) * factor, v.z));
            }
        } else {
            self.set_vel(V3::new(v.x, v.y * 0.0, v.z));
        }
    }

    /// `AbstractBoat.checkFallDamage` (the boat is no passenger): the last vertical speed, then the
    /// fall distance (not over water).
    fn boat_fall(&mut self, ya: f64) {
        self.x.last_yd = self.p.vel[1];
        if self.p.on_ground {
            self.p.fall_distance = 0.0;
        } else if ya < 0.0 {
            let (x, y, z) = (
                floor(self.p.pos[0]),
                floor(self.p.pos[1]),
                floor(self.p.pos[2]),
            );
            if kind(self.w.fluid(x, y - 1, z)) != 1 {
                self.p.fall_distance -= f64::from(ya as f32);
            }
        }
    }

    /// `LivingEntity.checkFallDamage` + `Entity.checkFallDamage` (client: no damage).
    fn check_fall_damage(&mut self, ya: f64) {
        if E::MOUNT && self.w.ext.mount().lava_walker && self.p.in_lava() {
            // Strider.checkFallDamage: no fall distance in lava.
            self.p.fall_distance = 0.0;
            return;
        }
        if !self.p.touching_water {
            self.update_fluid_interaction();
        }
        if !self.p.touching_water && ya < 0.0 {
            self.p.fall_distance -= f64::from(ya as f32);
        }
        if self.p.on_ground {
            self.p.fall_distance = 0.0;
        }
    }

    /// `LocalPlayer.isHorizontalCollisionMinor`.
    fn minor_collision(&self, mvm: V3) -> bool {
        let p = &self.p;
        let r = f64::from(p.yaw * DEG_TO_RAD);
        let (s, c) = (f64::from(R::sin(r)), f64::from(R::cos(r)));
        let gx = f64::from(p.xxa) * c - f64::from(p.zza) * s;
        let gz = f64::from(p.zza) * c + f64::from(p.xxa) * s;
        let a = gx * gx + gz * gz;
        let b = mvm.x * mvm.x + mvm.z * mvm.z;
        let tiny = f64::from(1.0e-5f32);
        if !(a < tiny) && !(b < tiny) {
            let dot = gx * mvm.x + gz * mvm.z;
            let angle = m::acos(dot / (a * b).sqrt());
            angle < f64::from(0.139_626_34f32)
        } else {
            false
        }
    }

    /// The fall-distance reset raycast of `Entity.move` for moves of a block or more: a hit on a
    /// `#fall_damage_resetting` block or water along up to 8 blocks of the move.
    fn fall_reset_raycast(&self, movement: V3) -> bool {
        let dist = java_min(movement.length(), 8.0);
        let from = self.pos();
        let to = from.add(movement.normalize().scale(dist));
        if from == to {
            return false;
        }
        let lerp = m::lerp;
        let t = V3::new(
            lerp(-1.0e-7, to.x, from.x),
            lerp(-1.0e-7, to.y, from.y),
            lerp(-1.0e-7, to.z, from.z),
        );
        let f = V3::new(
            lerp(-1.0e-7, from.x, to.x),
            lerp(-1.0e-7, from.y, to.y),
            lerp(-1.0e-7, from.z, to.z),
        );
        let mut c = [floor(f.x), floor(f.y), floor(f.z)];
        if self.clip_hits(c, from, to) {
            return true;
        }
        let d = t.sub(f);
        let s = [m::sign(d.x), m::sign(d.y), m::sign(d.z)];
        let td = [0, 1, 2].map(|a| {
            if s[a] == 0 {
                f64::MAX
            } else {
                f64::from(s[a]) / d.get(a)
            }
        });
        let fa = f.arr();
        let mut tt = [0, 1, 2].map(|a| {
            td[a]
                * if s[a] > 0 {
                    1.0 - m::frac(fa[a])
                } else {
                    m::frac(fa[a])
                }
        });
        while tt[0] <= 1.0 || tt[1] <= 1.0 || tt[2] <= 1.0 {
            if tt[0] < tt[1] {
                if tt[0] < tt[2] {
                    c[0] += s[0];
                    tt[0] += td[0];
                } else {
                    c[2] += s[2];
                    tt[2] += td[2];
                }
            } else if tt[1] < tt[2] {
                c[1] += s[1];
                tt[1] += td[1];
            } else {
                c[2] += s[2];
                tt[2] += td[2];
            }
            if self.clip_hits(c, from, to) {
                return true;
            }
        }
        false
    }

    /// One block of the raycast: the block's full cube when it resets fall damage, the water's
    /// box when the block holds water.
    fn clip_hits(&self, c: [i32; 3], from: V3, to: V3) -> bool {
        let s = self.w.state(c[0], c[1], c[2]);
        let p = R::phys(s);
        let cell = |h: f64| {
            bx(
                f64::from(c[0]),
                f64::from(c[1]),
                f64::from(c[2]),
                f64::from(c[0]) + 1.0,
                f64::from(c[1]) + h,
                f64::from(c[2]) + 1.0,
            )
        };
        let shape_clip = |b: &Aabb| {
            let diff = to.sub(from);
            if diff.length_sqr() < 1.0e-7 {
                return false;
            }
            let tp = from.add(diff.scale(0.001));
            super::math::contains(b, tp) || m::clip_box(b, from, to).is_some()
        };
        if R::block_flags(s) & bf::FALL_DAMAGE_RESETTING != 0 && shape_clip(&cell(1.0)) {
            return true;
        }
        let f = p.fluid();
        if kind(f) == 1 {
            let h = f64::from(self.w.fluid_height(c[0], c[1], c[2], f));
            if shape_clip(&cell(h)) {
                return true;
            }
        }
        false
    }

    fn record_movement(&mut self, mvt: Movement) {
        if let Some(slot) = self.moves.iter_mut().find(|m| m.is_none()) {
            *slot = Some(mvt);
        } else {
            // Vanilla merges the oldest two above 100 entries; a tick records one or two.
            self.moves[3] = Some(mvt);
        }
    }

    /// `Player.maybeBackOffFromEdge`.
    fn back_off_from_edge(&self, d: V3) -> V3 {
        let p = &self.p;
        let step = p.step_height();
        if p.abilities.flying || d.y > 0.0 || !p.shift() || !self.above_ground(step) {
            return d;
        }
        let (mut dx, mut dz) = (d.x, d.z);
        let sx = sign_f(dx) * 0.05;
        let sz = sign_f(dz) * 0.05;
        let h = f64::from(step);
        while dx != 0.0 && self.can_fall_at_least(dx, 0.0, h) {
            if dx.abs() <= 0.05 {
                dx = 0.0;
                break;
            }
            dx -= sx;
        }
        while dz != 0.0 && self.can_fall_at_least(0.0, dz, h) {
            if dz.abs() <= 0.05 {
                dz = 0.0;
                break;
            }
            dz -= sz;
        }
        while dx != 0.0 && dz != 0.0 && self.can_fall_at_least(dx, dz, h) {
            if dx.abs() <= 0.05 {
                dx = 0.0;
            } else {
                dx -= sx;
            }
            if dz.abs() <= 0.05 {
                dz = 0.0;
            } else {
                dz -= sz;
            }
        }
        V3::new(dx, d.y, dz)
    }

    fn above_ground(&self, step: f32) -> bool {
        let p = &self.p;
        p.on_ground
            || p.fall_distance < f64::from(step)
                && !self.can_fall_at_least(0.0, 0.0, f64::from(step) - p.fall_distance)
    }

    fn can_fall_at_least(&self, dx: f64, dz: f64, h: f64) -> bool {
        let b = self.p.bb;
        let q = bx(
            b.min_x + 1.0e-7 + dx,
            b.min_y - h - 1.0e-7,
            b.min_z + 1.0e-7 + dz,
            b.max_x - 1.0e-7 + dx,
            b.min_y,
            b.max_z - 1.0e-7 + dz,
        );
        self.w.no_collision(self.p.pos, &q, &self.ctx())
    }

    /// `applyEffectsFromBlocks(movements)`: step-on effects, then the inside-block sweep.
    fn apply_effects_of(&mut self, list: &[Option<Movement>]) {
        if self.p.no_physics {
            return;
        }
        if self.p.on_ground {
            let ep = self.on_pos(0.2);
            let s = self.w.state(ep[0], ep[1], ep[2]);
            if R::phys(s).kind() == BlockKind::SlimeBlock as u8 {
                let v = self.vel();
                let ad = v.y.abs();
                if ad < 0.1 && !self.p.shift() {
                    let k = 0.4 + ad * 0.2;
                    self.set_vel(V3::new(v.x * k, v.y, v.z * k));
                }
            }
        }
        let mut visited = Visited::default();
        for mvt in list.iter().flatten() {
            let mut budget = 16i32;
            let delta = mvt.to.sub(mvt.from);
            match mvt.axis_dependent {
                Some(orig) if delta.length_sqr() > 0.0 => {
                    let mut pos = mvt.from;
                    for axis in axis_order(orig) {
                        let am = delta.get(axis);
                        if am != 0.0 {
                            let to = pos.with(axis, pos.get(axis) + am);
                            budget -= self.check_inside(pos, to, &mut visited, budget);
                            pos = to;
                        }
                    }
                }
                _ => budget -= self.check_inside(mvt.from, mvt.to, &mut visited, 16),
            }
            if budget <= 0 {
                self.check_inside(mvt.to, mvt.to, &mut visited, 1);
            }
        }
        visited.clear();
        if R::FALL_IN_BLOCK_EFFECTS {
            // `applyEffectsFromBlocks(from, to)` accumulates.
            self.update_fall(fall_drop(list));
        }
    }

    /// `applyEffectsFromBlocks()`: step-on effects, then the inside-block sweep (26.4: then the
    /// fall update, [`Ctx::update_fall`]).
    #[inline(always)]
    pub(super) fn apply_effects_from_blocks(&mut self) {
        self.apply_effects_from_blocks_with(true);
    }

    /// 26.4 `applyEffectsFromBlocks(oldPosition -> position, false)`: a boat's second sweep, or
    /// one of an entity this client does not simulate (no fall update); before 26.4 the same as
    /// [`Ctx::apply_effects_from_blocks`].
    #[inline(always)]
    pub(super) fn apply_effects_from_blocks_no_fall(&mut self) {
        self.apply_effects_from_blocks_with(false);
    }

    fn apply_effects_from_blocks_with(&mut self, fall: bool) {
        let mut list = [None; 5];
        let mut n = 0;
        for mvt in self.moves.iter().flatten() {
            list[n] = Some(*mvt);
            n += 1;
        }
        self.moves = [None; 4];
        let pos = self.pos();
        if n == 0 {
            list[0] = Some(Movement {
                from: self.old_pos,
                to: pos,
                axis_dependent: None,
            });
            n = 1;
        } else if list[n - 1].is_some_and(|l| l.to.dist_sqr(pos) > f64::from(9.999_999_4e-11f32)) {
            let last = list[n - 1].map(|l| l.to).unwrap_or(pos);
            list[n] = Some(Movement {
                from: last,
                to: pos,
                axis_dependent: None,
            });
            n += 1;
        }
        if self.p.no_physics {
            return;
        }
        if self.p.on_ground {
            let ep = self.on_pos(0.2);
            let s = self.w.state(ep[0], ep[1], ep[2]);
            if R::phys(s).kind() == BlockKind::SlimeBlock as u8 {
                let v = self.vel();
                let ad = v.y.abs();
                if ad < 0.1 && !self.p.shift() {
                    let k = 0.4 + ad * 0.2;
                    self.set_vel(V3::new(v.x * k, v.y, v.z * k));
                }
            }
        }
        let mut visited = Visited::default();
        for mvt in list[..n].iter().flatten() {
            let mut budget = 16i32;
            let delta = mvt.to.sub(mvt.from);
            match mvt.axis_dependent {
                Some(orig) if delta.length_sqr() > 0.0 => {
                    let mut pos = mvt.from;
                    for axis in axis_order(orig) {
                        let am = delta.get(axis);
                        if am != 0.0 {
                            let to = pos.with(axis, pos.get(axis) + am);
                            budget -= self.check_inside(pos, to, &mut visited, budget);
                            pos = to;
                        }
                    }
                }
                _ => budget -= self.check_inside(mvt.from, mvt.to, &mut visited, 16),
            }
            if budget <= 0 {
                self.check_inside(mvt.to, mvt.to, &mut visited, 1);
            }
        }
        visited.clear();
        if R::FALL_IN_BLOCK_EFFECTS && fall {
            self.update_fall(fall_drop(&list[..n]));
        }
    }

    /// 26.4 `Entity.updateFallDistanceAndCheckFallDamage` and the client's `checkFallDamage`
    /// (see [`Rules::FALL_IN_BLOCK_EFFECTS`]): the drop `y` (the vertical part of the swept
    /// movements) grows the fall distance, the liquids scale it
    /// (`EntityFluidInteraction.getFallDistanceMultiplier`), the ground ends it.
    fn update_fall(&mut self, y: f64) {
        let p = &mut *self.p;
        if y < 0.0 {
            p.fall_distance -= y;
        }
        // Water (0) touched during the movements or around: 0; lava (0.5) around: 0.5.
        let multiplier: f32 = if self.x.touched & 1 != 0 || p.water_height > 0.0 {
            0.0
        } else if p.lava_height > 0.0 {
            0.5
        } else {
            1.0
        };
        p.fall_distance *= f64::from(multiplier);
        if E::VEHICLE {
            // AbstractBoat.checkFallDamage (the boat is no passenger).
            self.x.last_yd = p.vel[1];
            if p.on_ground {
                p.fall_distance = 0.0;
            }
        } else if E::MOUNT && self.w.ext.mount().no_fall_check {
            // HappyGhast.checkFallDamage: nothing.
        } else if E::MOUNT && self.w.ext.mount().lava_walker && p.in_lava() {
            // Strider.checkFallDamage: no fall distance in lava.
            p.fall_distance = 0.0;
        } else if p.on_ground {
            p.fall_distance = 0.0;
        }
    }

    /// One `checkInsideBlocks(from, to, collector, visited, maxIterations)`; returns
    /// `iterations + 1`.
    fn check_inside(&mut self, from: V3, to: V3, visited: &mut Visited, max: i32) -> i32 {
        let d = self.p.dims;
        let at_target = deflate(
            &make_box(d.width, d.height, to.x, to.y, to.z),
            f64::from(1.0e-5f32),
        );
        let far = from.dist_sqr(to) > 0.999_990_000_000_252_6 * 0.999_990_000_000_252_6;
        let mut last_iter = 0;
        for_each_block_between(from, to, &at_target, |pos, it| {
            if it >= max {
                return false;
            }
            last_iter = it;
            let s = self.w.state(pos[0], pos[1], pos[2]);
            let ph = R::phys(s);
            if ph.flags() & sf::AIR != 0 {
                return true;
            }
            // Only blocks with a movement effect are acted on (their "inside" test: the full block
            // for all but powder snow, whose shape is swept); every other block just counts.
            let k = ph.kind();
            let effect_kind = k == BlockKind::Cobweb as u8
                || k == BlockKind::SweetBerryBush as u8
                || k == BlockKind::PowderSnow as u8
                || k == BlockKind::HoneyBlock as u8
                || k == BlockKind::BubbleColumn as u8;
            if R::FALL_IN_BLOCK_EFFECTS {
                // 26.4: liquids are visited too (`visitedFluidDuringMovement`), and a
                // `#fall_damage_resetting` block resets the fall where the feet path passes
                // through it (`onInsideBlock`). Every non-air block but powder snow is "inside",
                // so a block is acted on at its first meeting only.
                let fluid = ph.fluid();
                let resets = R::block_flags(s) & bf::FALL_DAMAGE_RESETTING != 0;
                // A liquid already touched changes nothing more (a cell holding only it is a
                // no-op at any meeting, so it need not be marked visited either).
                if !effect_kind
                    && !resets
                    && (kind(fluid) == 0 || self.x.touched & kind(fluid) != 0)
                {
                    return true;
                }
                let inside_block =
                    k != BlockKind::PowderSnow as u8 || self.inside_powder_snow(pos, s, from, to);
                let inside_fluid =
                    kind(fluid) != 0 && self.collided_with_fluid(pos, fluid, from, to);
                if !(inside_block || inside_fluid) || !visited.add(pos) {
                    return true;
                }
                if inside_block {
                    if effect_kind {
                        let precise = far
                            || intersects(
                                &at_target,
                                f64::from(pos[0]),
                                f64::from(pos[1]),
                                f64::from(pos[2]),
                                f64::from(pos[0]) + 1.0,
                                f64::from(pos[1]) + 1.0,
                                f64::from(pos[2]) + 1.0,
                            );
                        self.entity_inside(pos, s, precise);
                    }
                    if resets && m::cube_clip(pos, from, to) {
                        self.p.fall_distance = 0.0;
                    }
                }
                if inside_fluid {
                    self.x.touched |= kind(fluid);
                }
                return true;
            }
            if !effect_kind
                || (k == BlockKind::PowderSnow as u8 && !self.inside_powder_snow(pos, s, from, to))
                || !visited.add(pos)
            {
                return true;
            }
            let precise = far
                || intersects(
                    &at_target,
                    f64::from(pos[0]),
                    f64::from(pos[1]),
                    f64::from(pos[2]),
                    f64::from(pos[0]) + 1.0,
                    f64::from(pos[1]) + 1.0,
                    f64::from(pos[2]) + 1.0,
                );
            self.entity_inside(pos, s, precise);
            true
        });
        last_iter + 1
    }

    /// 26.4 `Entity.collidedWithFluid`: the box at `from` swept to `to` meets the liquid's box
    /// (`FluidState.getAABB`: the cell up to the liquid's height).
    fn collided_with_fluid(&self, pos: [i32; 3], fluid: u8, from: V3, to: V3) -> bool {
        let h = self.w.fluid_height(pos[0], pos[1], pos[2], fluid);
        let (x, y, z) = (f64::from(pos[0]), f64::from(pos[1]), f64::from(pos[2]));
        let cell = bx(x, y, z, x + 1.0, y + f64::from(h), z + 1.0);
        let d = self.p.dims;
        let at_from = make_box(d.width, d.height, from.x, from.y, from.z);
        m::collided_along(&at_from, to.sub(from), [cell].into_iter())
    }

    /// `getEntityInsideCollisionShape` of powder snow (its collision shape, or the full block when
    /// that is empty) swept from `from` to `to`.
    fn inside_powder_snow(&self, pos: [i32; 3], s: R::State, from: V3, to: V3) -> bool {
        let ctx = self.ctx();
        match self.w.shape_of_state(s, pos[0], pos[1], pos[2], Some(&ctx)) {
            None | Some(Placed::Cube(_)) => true,
            Some(sh @ Placed::Shape(..)) => {
                let d = self.p.dims;
                let at_from = make_box(d.width, d.height, from.x, from.y, from.z);
                let mut boxes = [Aabb::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0); 8];
                let mut n = 0;
                sh.for_boxes(|b| {
                    if n < boxes.len() {
                        boxes[n] = b;
                        n += 1;
                    }
                    true
                });
                m::collided_along(&at_from, to.sub(from), boxes[..n].iter().copied())
            }
            Some(Placed::Border) => false,
            Some(Placed::Moving(n, _)) => match n {},
        }
    }

    /// `entityInside` of the movement-relevant blocks.
    fn entity_inside(&mut self, pos: [i32; 3], s: R::State, precise: bool) {
        let ph = R::phys(s);
        let k = ph.kind();
        // Player.makeStuckInBlock: flying players are not stuck.
        let stuck = !self.p.abilities.flying;
        if k == BlockKind::Cobweb as u8 {
            if !stuck {
                return;
            }
            self.p.fall_distance = 0.0;
            self.p.stuck_multiplier = if self.p.effects.weaving {
                [0.5, 0.25, 0.5]
            } else {
                [0.25, f64::from(0.05f32), 0.25]
            };
        } else if k == BlockKind::SweetBerryBush as u8 {
            // Living entities only.
            if !stuck || E::VEHICLE {
                return;
            }
            self.p.fall_distance = 0.0;
            self.p.stuck_multiplier = [f64::from(0.8f32), 0.75, f64::from(0.8f32)];
        } else if k == BlockKind::PowderSnow as u8 {
            let p = &self.p;
            let in_block = R::phys(
                self.w
                    .state(floor(p.pos[0]), floor(p.pos[1]), floor(p.pos[2])),
            )
            .kind()
                == BlockKind::PowderSnow as u8;
            // Living entities only while inside the block; a boat always.
            if (in_block || E::VEHICLE) && stuck {
                self.p.fall_distance = 0.0;
                self.p.stuck_multiplier = [f64::from(0.9f32), 1.5, f64::from(0.9f32)];
            }
            // FREEZE (deferred in vanilla; nothing reads it during the sweep).
            self.p.in_powder_snow = true;
        } else if k == BlockKind::HoneyBlock as u8 {
            if self.honey_sliding(pos) {
                let v = self.vel();
                let old = v.y / f64::from(0.98f32) + 0.08;
                let new_y = (-0.05 - 0.08) * f64::from(0.98f32);
                if old < -0.13 {
                    let r = -0.05 / old;
                    self.set_vel(V3::new(v.x * r, new_y, v.z * r));
                } else {
                    self.set_vel(V3::new(v.x, new_y, v.z));
                }
                self.p.fall_distance = 0.0;
            }
        } else if k == BlockKind::BubbleColumn as u8 && precise {
            let above = R::phys(self.w.state(pos[0], pos[1] + 1, pos[2]));
            let nothing_above = above.flags() & sf::EMPTY != 0 && above.flags() & sf::CONTEXT == 0
                || above.flags() & sf::CONTEXT != 0 && above.kind() == BlockKind::PowderSnow as u8;
            let nothing_above = nothing_above && kind(above.fluid()) == 0;
            let drag = ph.aux() & 1 != 0;
            // A boat on top of a column: only its server-side bubble timer (onAboveBubbleColumn).
            if self.p.abilities.flying || E::VEHICLE && nothing_above {
                return;
            }
            let v = self.vel();
            if nothing_above {
                let y = if drag {
                    java_max(-0.9, v.y - 0.03)
                } else {
                    java_min(1.8, v.y + 0.1)
                };
                self.set_vel(V3::new(v.x, y, v.z));
            } else {
                let y = if drag {
                    java_max(-0.3, v.y - 0.03)
                } else {
                    java_min(0.7, v.y + 0.06)
                };
                self.set_vel(V3::new(v.x, y, v.z));
                self.p.fall_distance = 0.0;
            }
        }
    }

    /// `HoneyBlock.isSlidingDown`.
    fn honey_sliding(&self, pos: [i32; 3]) -> bool {
        let p = &self.p;
        if p.on_ground {
            return false;
        }
        if p.pos[1] > f64::from(pos[1]) + 0.9375 - 1.0e-7 {
            return false;
        }
        if p.vel[1] / f64::from(0.98f32) + 0.08 >= -0.08 {
            return false;
        }
        let dx = (f64::from(pos[0]) + 0.5 - p.pos[0]).abs();
        let dz = (f64::from(pos[2]) + 0.5 - p.pos[2]).abs();
        let o = 0.4375 + f64::from(p.dims.width / 2.0);
        dx + 1.0e-7 > o || dz + 1.0e-7 > o
    }

    /// `LocalPlayer.updateAutoJump(xa, za)`.
    #[allow(clippy::too_many_lines)]
    fn update_auto_jump(&mut self, xa: f32, za: f32) {
        let p = &*self.p;
        let moving = p.input.move_vector[0] * p.input.move_vector[0]
            + p.input.move_vector[1] * p.input.move_vector[1]
            > 0.0;
        if !(p.auto_jump_enabled
            && p.auto_jump_time <= 0
            && p.on_ground
            && !p.shift()
            && !self.riding()
            && moving
            && f64::from(self.block_jump_factor()) >= 1.0)
        {
            return;
        }
        let begin = self.pos();
        let end0 = begin.add(V3::new(f64::from(xa), 0.0, f64::from(za)));
        let mut diff = V3::new(f64::from(xa), 0.0, f64::from(za));
        let speed = p.speed();
        let mut dsq = diff.length_sqr() as f32;
        if dsq <= 0.001 {
            let mvv = p.input.move_vector;
            let ix = speed * mvv[0];
            let iz = speed * mvv[1];
            let r = f64::from(p.yaw * DEG_TO_RAD);
            let (s, c) = (R::sin(r), R::cos(r));
            diff = V3::new(
                f64::from(ix * c - iz * s),
                diff.y,
                f64::from(iz * c + ix * s),
            );
            dsq = diff.length_sqr() as f32;
            if dsq <= 0.001 {
                return;
            }
        }
        let inv = 1.0 / sqrt_f(dsq);
        let dir = diff.scale(f64::from(inv));
        let facing = direction_from_rotation::<R>(p.pitch, p.yaw);
        let dot = (facing.x * dir.x + facing.z * dir.z) as f32;
        if dot < -0.15 {
            return;
        }
        let ctx = self.ctx();
        let shape_empty = |x: i32, y: i32, z: i32| {
            self.w
                .shape_of_state(self.w.state(x, y, z), x, y, z, Some(&ctx))
                .is_none_or(|s| s.is_empty())
        };
        let (cx, mut cy, cz) = (floor(p.pos[0]), floor(p.bb.max_y), floor(p.pos[2]));
        if !shape_empty(cx, cy, cz) {
            return;
        }
        cy += 1;
        if !shape_empty(cx, cy, cz) {
            return;
        }
        let mut jump_h = 1.2f32;
        if let Some(a) = p.effects.jump_boost {
            jump_h += (a + 1) as f32 * 0.75;
        }
        let look = (speed * 7.0).max(1.0 / inv);
        let seg_end = end0.add(dir.scale(f64::from(look)));
        let (w, h) = (p.dims.width, p.dims.height);
        let raw = bx(
            begin.x,
            begin.y,
            begin.z,
            seg_end.x,
            seg_end.y + f64::from(h),
            seg_end.z,
        );
        let test = super::math::inflate(&raw, f64::from(w), 0.0, f64::from(w));
        let lift = f64::from(0.51f32);
        let sb = begin.add(V3::new(0.0, lift, 0.0));
        let se = seg_end.add(V3::new(0.0, lift, 0.0));
        let right = V3::new(
            dir.y * 0.0 - dir.z * 1.0,
            dir.z * 0.0 - dir.x * 0.0,
            dir.x * 1.0 - dir.y * 0.0,
        );
        let ro = right.scale(f64::from(w * 0.5));
        let (l0, l1) = (sb.sub(ro), se.sub(ro));
        let (r0, r1) = (sb.add(ro), se.add(ro));
        let seg = |b: &Aabb, u: V3, v: V3| {
            intersects(
                b,
                java_min(u.x, v.x),
                java_min(u.y, v.y),
                java_min(u.z, v.z),
                java_max(u.x, v.x),
                java_max(u.y, v.y),
                java_max(u.z, v.z),
            )
        };
        // Float.MIN_VALUE marks "nothing hit".
        let mut obstacle = f32::from_bits(1);
        let mut hit: Option<Aabb> = None;
        // getCollisions: the entity shapes first, then the blocks.
        if E::ON && !self.w.ext.entities().is_empty() {
            hit = self
                .w
                .entity_colliders(&test)
                .find(|b| seg(b, l0, l1) || seg(b, r0, r1));
        }
        if hit.is_none() {
            self.w
                .each_collision(&test, Some(&ctx), false, |_, _, _, s| {
                    let mut go = true;
                    s.for_boxes(|b| {
                        if seg(&b, l0, l1) || seg(&b, r0, r1) {
                            hit = Some(b);
                            go = false;
                            return false;
                        }
                        true
                    });
                    go
                });
        }
        if let Some(b) = hit {
            obstacle = b.max_y as f32;
            let c = super::math::center(&b);
            let (ox, oy, oz) = (floor(c.x), floor(c.y), floor(c.z));
            let mut steps = 1;
            while (steps as f32) < jump_h {
                let ay = oy + steps;
                let st = self.w.state(ox, ay, oz);
                if let Some(my) = self
                    .w
                    .shape_of_state(st, ox, ay, oz, Some(&ctx))
                    .and_then(|sh| sh.local_max_y())
                {
                    obstacle = my as f32 + ay as f32;
                    if f64::from(obstacle) - p.pos[1] > f64::from(jump_h) {
                        return;
                    }
                }
                if steps > 1 {
                    cy += 1;
                    if !shape_empty(cx, cy, cz) {
                        return;
                    }
                }
                steps += 1;
            }
        }
        if obstacle != f32::from_bits(1) {
            let yd = (f64::from(obstacle) - p.pos[1]) as f32;
            if !(yd <= 0.5) && !(yd > jump_h) {
                self.p.auto_jump_time = 1;
            }
        }
    }

    /// `refreshDimensions` (pose / scale change): new dimensions, box rebuilt from the position.
    fn refresh_dimensions(&mut self) {
        let d = self.p.pose.scaled(self.p.scale());
        self.p.dims = d;
        let [x, y, z] = self.p.pos;
        self.p.set_pos(x, y, z);
    }

    /// `Player.updatePlayerPose`. `stood`: the standing pose fit with this key earlier in the tick;
    /// a player that has not moved since need not ask again.
    fn update_pose(&mut self, stood: Option<FitKey>) {
        let p = &self.p;
        let desired = if E::ON && self.x.sleeping {
            Pose::Sleeping
        } else if p.is_swimming() {
            Pose::Swimming
        } else if E::ON && self.x.fall_flying {
            Pose::FallFlying
        } else if E::ON && self.x.spin_attack {
            Pose::SpinAttack
        } else if p.shift() && !p.abilities.flying {
            Pose::Crouching
        } else {
            Pose::Standing
        };
        // Vanilla asks "does the swimming box fit", then the desired pose, then crouching. At one
        // scale the boxes are nested (same feet and width, heights 0.6 < 1.5 < 1.8), so a fitting
        // standing box answers all of them: the common case costs one query instead of two.
        let still =
            stood.is_some_and(|k| k.pos == self.p.pos.map(f64::to_bits) && k == self.fit_key());
        #[cfg(test)]
        STILL.with(|c| c.set(c.get() + u32::from(still)));
        debug_assert!(!still || self.fits(Pose::Standing));
        let actual = if still || self.fits(Pose::Standing) {
            desired
        } else if !self.fits(Pose::Swimming) {
            return;
        } else if self.p.spectator
            || self.riding()
            || desired == Pose::Swimming
            || self.fits(desired)
        {
            desired
        } else if self.fits(Pose::Crouching) {
            Pose::Crouching
        } else {
            Pose::Swimming
        };
        if actual != self.p.pose {
            self.p.pose = actual;
            self.refresh_dimensions();
        }
    }

    /// `LocalPlayer.tick`'s packets for a passenger: the rotation (with the player's own ground and
    /// collision flags), the vehicle's move, then `sendIsSprintingIfNeeded`. The last sent position
    /// and rotation are not updated (vanilla's `sendPosition` does not run).
    #[cold]
    #[inline(never)]
    fn send_passenger(&mut self, r: Ride, out: &mut Packets) {
        let p = &mut *self.p;
        out.push(Packet::Move {
            pos: None,
            look: Some((p.yaw, p.pitch)),
            on_ground: p.on_ground,
            horizontal_collision: p.horizontal_collision,
        });
        if !r.controlled {
            return;
        }
        out.push(Packet::MoveVehicle {
            pos: r.pos,
            yaw: r.yaw,
            pitch: r.pitch,
            on_ground: r.on_ground,
        });
        if p.sprinting != p.sent.sprinting {
            out.push(if p.sprinting {
                Packet::StartSprinting
            } else {
                Packet::StopSprinting
            });
            p.sent.sprinting = p.sprinting;
        }
    }

    /// `LocalPlayer.sendPosition` (with `sendIsSprintingIfNeeded`).
    fn send_position(&mut self, out: &mut Packets) {
        send_position::<R>(self.p, out);
    }
}

/// 26.3 `LocalPlayer.sendChanges` of a player that is no passenger: the input packet when the
/// keys changed, then `sendPosition`. The piston module calls it after the moving blocks ticked
/// ([`Rules::SEND_AFTER_ENTITIES`]).
pub(crate) fn send_changes<R: Rules>(p: &mut PlayerState, out: &mut Packets) {
    if p.input.keys != p.sent.input {
        out.push(Packet::PlayerInput(p.input.keys));
        p.sent.input = p.input.keys;
    }
    send_position::<R>(p, out);
}

/// `LocalPlayer.sendPosition` (with `sendIsSprintingIfNeeded`).
#[inline(always)]
fn send_position<R: Rules>(p: &mut PlayerState, out: &mut Packets) {
    if p.sprinting != p.sent.sprinting {
        out.push(if p.sprinting {
            Packet::StartSprinting
        } else {
            Packet::StopSprinting
        });
        p.sent.sprinting = p.sprinting;
    }
    let [x, y, z] = p.pos;
    let dx = x - p.sent.pos[0];
    let dy = y - p.sent.pos[1];
    let dz = z - p.sent.pos[2];
    let dyaw = f64::from(p.yaw) - f64::from(p.sent.yaw);
    let dpitch = f64::from(p.pitch) - f64::from(p.sent.pitch);
    p.sent.position_reminder += 1;
    let moved = dx * dx + dy * dy + dz * dz > R::POSITION_THRESHOLD_SQ
        || p.sent.position_reminder >= R::POSITION_REMINDER;
    let rot = dyaw != 0.0 || dpitch != 0.0;
    let (og, hc) = (p.on_ground, p.horizontal_collision);
    if moved || rot || p.sent.on_ground != og || p.sent.horizontal_collision != hc {
        out.push(Packet::Move {
            pos: moved.then_some(p.pos),
            look: rot.then_some((p.yaw, p.pitch)),
            on_ground: og,
            horizontal_collision: hc,
        });
    }
    if moved {
        p.sent.pos = p.pos;
        p.sent.position_reminder = 0;
    }
    if rot {
        p.sent.yaw = p.yaw;
        p.sent.pitch = p.pitch;
    }
    p.sent.on_ground = og;
    p.sent.horizontal_collision = hc;
    p.auto_jump_enabled = p.options.auto_jump;
}

/// Answers of the push-out column test within one tick.
#[derive(Default)]
struct ColumnMemo {
    entries: [((i32, i32), bool); 12],
    len: usize,
}

fn sign_f(v: f64) -> f64 {
    if v > 0.0 {
        1.0
    } else if v < 0.0 {
        -1.0
    } else {
        v
    }
}

/// 26.4 `applyEffectsFromBlocks`: the vertical part of the swept movements, summed in order.
fn fall_drop(list: &[Option<Movement>]) -> f64 {
    let mut y = 0.0;
    for m in list.iter().flatten() {
        y += m.to.y - m.from.y;
    }
    y
}

/// `Vec3.directionFromRotation(xRot, yRot)` (`getForward`).
fn direction_from_rotation<R: Rules>(x_rot: f32, y_rot: f32) -> V3 {
    let pi = std::f32::consts::PI;
    let yc = R::cos(f64::from(-y_rot * DEG_TO_RAD - pi));
    let ys = R::sin(f64::from(-y_rot * DEG_TO_RAD - pi));
    let xc = -R::cos(f64::from(-x_rot * DEG_TO_RAD));
    let xs = R::sin(f64::from(-x_rot * DEG_TO_RAD));
    V3::new(f64::from(ys * xc), f64::from(xs), f64::from(yc * xc))
}

fn read_keys(k: &Keys) -> ClientInput {
    let imp = |a: bool, b: bool| {
        if a == b {
            0.0f32
        } else if a {
            1.0
        } else {
            -1.0
        }
    };
    let (x, y) = (imp(k.left, k.right), imp(k.forward, k.back));
    let d = sqrt_f(x * x + y * y);
    let mv = if d < 1.0e-4 {
        [0.0, 0.0]
    } else {
        [x / d, y / d]
    };
    ClientInput {
        keys: *k,
        move_vector: mv,
    }
}
