//! Movement recorder (every version: 1.8.9, 1.12.2, 1.16.5, 26.1, 26.2, 26.3 and the rows they
//! serve): writes a session in the oracle's replay format so vanilla can replay exactly what the
//! client did (`MC=<version> oracle/run.sh replay --in <file>`).
//!
//! - `setup` is the player at the first movement step (right after the first server
//!   position, before any move): pose, the exact bounding box (`bb`, so a replay needs no
//!   box rebuild), and on 1.16.5 / 26.x the pose, with the abilities and food known then
//!   (26.x: and the attributes the server sent before, as `attribute_bases` /
//!   `attribute_modifiers`).
//! - `loaded_chunks` / `fills`: every chunk column that was loaded within 3 chunks of the
//!   player at any step of the session, with its blocks as first seen (non-air x-runs). The
//!   header is therefore written when the session ends (the tick lines are kept in memory).
//! - One `tick` line per movement step: `input` (keys, yaw, pitch used, and the inbound
//!   events applied before it — teleports with the reply the client sent (`ghast_reply`),
//!   our entity velocity, abilities) and ghast's own `state` after the step plus
//!   `ghast_packets`, so a replay diff shows the first tick where vanilla and ghast disagree.
//!
//! 26.x riding: the packets of the mounts and boats whose spawn the session saw (`entity_packet`
//! events with the wire bytes, our entity id swapped with the oracle's), the hands and the game
//! time; packets from before the first movement step are applied in its tick (noted).
//! 1.16.5 / 1.12.2 riding: the same for living mounts (horse family, llamas, pigs, striders),
//! with the hands as `mount_hand` / off-hand `equip` events and our real entity id in the
//! setup (`entity_id`: where the player ticks among the entities, which orders the pushes);
//! boats and minecarts are noted.
//!
//! Limits: block changes after a column was first seen (a column loaded again included), the
//! new player of a respawn or another world, and explosion pushes are not representable
//! (`ghast_note` lines). Teleports are written with the raw values and their `flags` byte (the
//! oracle applies them like the client handler).

// One build may include only some of the recorded versions.
#![cfg_attr(
    not(all(
        feature = "v1_8",
        feature = "v1_12_2",
        feature = "v1_16_5",
        feature = "v26_1"
    )),
    allow(dead_code)
)]

use std::collections::BTreeMap;
use std::io::Write as _;

use ghast_protocol::BlockPos;

#[cfg(feature = "v1_8")]
use ghast_physics::v1_8::PlayerState;

/// Hex-tagged value pairs as the oracle writes them.
fn f64p(v: f64) -> String {
    format!("[{v:?},\"{:016x}\"]", v.to_bits())
}

fn f32p(v: f32) -> String {
    format!("[{v:?},\"{:08x}\"]", v.to_bits())
}

fn f64x3(v: [f64; 3]) -> String {
    format!("[{},{},{}]", f64p(v[0]), f64p(v[1]), f64p(v[2]))
}

fn bb6(bb: &ghast_data::Aabb) -> String {
    format!(
        "[{},{},{},{},{},{}]",
        f64p(bb.min_x),
        f64p(bb.min_y),
        f64p(bb.min_z),
        f64p(bb.max_x),
        f64p(bb.max_y),
        f64p(bb.max_z)
    )
}

/// A run of equal blocks along x: `(x0, y, z, x1, state)`.
type Run = (i32, i32, i32, i32, u32);

/// Protocol version of a recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ver {
    /// Numeric blocks with metadata (`fills` carry id and meta): 1.8.9 or 1.12.2.
    Legacy(&'static str),
    V1_16,
    /// 26.x: global state ids named in `states` (`fills` carry the id).
    Modern(&'static str),
}

/// Names a 26.x state id (`minecraft:oak_stairs[...]`).
pub(crate) type StateName = fn(u32) -> Option<String>;

/// One attribute packet entry: base and modifiers `(id, amount, operation)`.
type AttributeEntry = (f64, Vec<(String, f64, i8)>);

/// The recorder of one session.
pub(crate) struct Recorder {
    path: std::path::PathBuf,
    ver: Option<Ver>,
    setup: String,
    /// Tick lines, streamed to `<path>.part` (the header needs the whole session).
    lines: std::io::BufWriter<std::fs::File>,
    part: std::path::PathBuf,
    chunks: BTreeMap<(i32, i32), Vec<Run>>,
    t: u64,
    events: Vec<String>,
    finished: bool,
    /// Block rows `min_y..max_y` a column snapshot covers.
    rows: (i32, i32),
    /// 26.x: the state names for the header.
    state_name: Option<StateName>,
    /// 26.x: the last attribute packet per attribute before the setup (base, modifiers as
    /// `(id, amount, operation)`).
    attributes: BTreeMap<&'static str, AttributeEntry>,
    /// Notes already written once.
    noted: Vec<&'static str>,
    /// 26.x: the vehicles (mounts, boats) whose spawn was recorded: their entity packets are
    /// recorded as `entity_packet` events.
    pub(crate) vehicles: Vec<i32>,
    /// 26.x: the vehicles' events before the setup (applied in the first tick).
    pre: Vec<String>,
    /// 1.16.5 / 1.12.2: our entity id, written into the setup (`entity_id`).
    pub(crate) entity_id: Option<i32>,
    /// 1.12.2: the item ids in the hands last recorded.
    pub(crate) hands: Option<[Option<i32>; 2]>,
    /// The last tick line, held back until the next one (or the end) so the entity tick
    /// after the step can amend its state ([`Recorder::amend_state`]): `(before, after)` the
    /// state object.
    last: Option<(String, String)>,
}

impl std::fmt::Debug for Recorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Recorder")
            .field("path", &self.path)
            .field("t", &self.t)
            .finish_non_exhaustive()
    }
}

impl Recorder {
    /// A recorder writing to `path` when the session ends (checked for writability now).
    pub(crate) fn create(path: &std::path::Path) -> std::io::Result<Recorder> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::File::create(path)?;
        let part = path.with_extension("part");
        Ok(Recorder {
            path: path.to_owned(),
            ver: None,
            setup: String::new(),
            lines: std::io::BufWriter::new(std::fs::File::create(&part)?),
            part,
            chunks: BTreeMap::new(),
            t: 0,
            events: Vec::new(),
            finished: false,
            rows: (0, 256),
            state_name: None,
            attributes: BTreeMap::new(),
            noted: Vec::new(),
            vehicles: Vec::new(),
            pre: Vec::new(),
            entity_id: None,
            hands: None,
            last: None,
        })
    }

    /// Whether the setup has been taken.
    pub(crate) fn started(&self) -> bool {
        self.ver.is_some()
    }

    /// Takes the 1.8.9 setup at the first movement step.
    #[cfg(feature = "v1_8")]
    pub(crate) fn start_1_8(&mut self, p: &PlayerState) {
        let a = &p.abilities;
        self.setup = format!(
            r#"{{"game_mode":"{}","pos":{},"bb":{},"yaw":{},"pitch":{},"vel":{},"on_ground":{},"fall_distance":{},"sprinting":false,"flying":{},"allow_flying":{},"fly_speed":{},"walk_speed":{},"movement_speed_base":{},"food_level":{},"effects":[]}}"#,
            if a.creative { "creative" } else { "survival" },
            f64x3(p.pos),
            bb6(&p.bb),
            f32p(p.yaw),
            f32p(p.pitch),
            f64x3(p.vel),
            p.on_ground,
            f32p(p.fall_distance),
            a.flying,
            a.allow_flying,
            f32p(a.fly_speed),
            f32p(a.walk_speed),
            f64p(p.movement_speed_base),
            p.food_level,
        );
        self.ver = Some(Ver::Legacy("1.8.9"));
        self.events.clear();
    }

    /// Takes the 1.12.2 setup at the first movement step.
    #[cfg(feature = "v1_12_2")]
    pub(crate) fn start_1_12(&mut self, p: &ghast_physics::v1_12::PlayerState) {
        let a = &p.abilities;
        self.setup = format!(
            r#"{{"game_mode":"{}","pos":{},"bb":{},"yaw":{},"pitch":{},"vel":{},"on_ground":{},"fall_distance":{},"sprinting":false,"flying":{},"allow_flying":{},"fly_speed":{},"walk_speed":{},"movement_speed_base":{},"speed_modifiers":[],"food_level":{},"effects":[],"depth_strider":{}}}"#,
            if a.creative { "creative" } else { "survival" },
            f64x3(p.pos),
            bb6(&p.bb),
            f32p(p.yaw),
            f32p(p.pitch),
            f64x3(p.vel),
            p.on_ground,
            f32p(p.fall_distance),
            a.flying,
            a.allow_flying,
            f32p(a.fly_speed),
            f32p(a.walk_speed),
            f64p(p.movement_speed_base),
            p.food_level,
            p.depth_strider,
        );
        self.ver = Some(Ver::Legacy("1.12.2"));
        self.events.clear();
        self.legacy_entity_id();
        self.take_pre();
    }

    /// Takes the 26.x setup at the first movement step. `version` is the row's name (`26.1`,
    /// `26.2`), `state_name` names the version's state ids for the header.
    #[cfg(ghast_modern)]
    pub(crate) fn start_modern(
        &mut self,
        p: &ghast_physics::modern::PlayerState,
        version: &'static str,
        state_name: StateName,
    ) {
        let a = &p.abilities;
        let mut bases = Vec::new();
        let mut mods = Vec::new();
        let (mut speed_base, mut speed_mods) = (p.attributes.movement_speed.base(), Vec::new());
        for (name, (base, m)) in &self.attributes {
            if *name == "movement_speed" {
                speed_base = *base;
                speed_mods = m.clone();
            }
            bases.push(format!(r#""minecraft:{name}":{}"#, f64p(*base)));
            for (id, amount, op) in m {
                mods.push(format!(
                    r#"["minecraft:{name}","{id}",{},{op}]"#,
                    f64p(*amount)
                ));
            }
        }
        let speed: Vec<String> = speed_mods
            .iter()
            .map(|(_, amount, op)| format!("[{},{op}]", f64p(*amount)))
            .collect();
        self.setup = format!(
            r#"{{"game_mode":"{}","pos":{},"bb":{},"pose":"{}","yaw":{},"pitch":{},"vel":{},"on_ground":{},"fall_distance":{},"sprinting":false,"flying":{},"allow_flying":{},"fly_speed":{},"walk_speed":{},"movement_speed_base":{},"speed_modifiers":[{}],"attribute_bases":{{{}}},"attribute_modifiers":[{}],"food_level":{},"effects":[],"auto_jump":{},"soul_speed":0,"depth_strider":0}}"#,
            if a.creative { "creative" } else { "survival" },
            f64x3(p.pos),
            bb6(&p.bb),
            format!("{:?}", p.pose).to_lowercase(),
            f32p(p.yaw),
            f32p(p.pitch),
            f64x3(p.vel),
            p.on_ground,
            f64p(p.fall_distance),
            a.flying,
            a.allow_flying,
            f32p(a.fly_speed),
            f32p(a.walk_speed),
            f64p(speed_base),
            speed.join(","),
            bases.join(","),
            mods.join(","),
            p.food_level,
            p.auto_jump_enabled,
        );
        self.rows = (p.level.min_y, p.level.min_y + p.level.height);
        self.state_name = Some(state_name);
        self.ver = Some(Ver::Modern(version));
        self.events.clear();
        self.take_pre();
    }

    /// Our entity id into the setup (`entity_id`), when known.
    fn legacy_entity_id(&mut self) {
        if let Some(id) = self.entity_id
            && self.setup.ends_with('}')
        {
            let at = self.setup.len() - 1;
            self.setup.insert_str(at, &format!(r#","entity_id":{id}"#));
        }
    }

    /// The vehicles' packets before the start: applied in the first tick (noted).
    fn take_pre(&mut self) {
        if !self.pre.is_empty() {
            self.events.append(&mut self.pre);
            self.note("entity packets of vehicles from before the first movement step: applied in its tick");
        }
    }

    /// A 26.x attribute packet entry: kept for the setup before it, an `attribute` event after.
    pub(crate) fn attribute(
        &mut self,
        name: &'static str,
        base: f64,
        mods: Vec<(String, f64, i8)>,
    ) {
        if self.started() {
            let m: Vec<String> = mods
                .iter()
                .map(|(id, amount, op)| format!(r#"["{id}",{},{op}]"#, f64p(*amount)))
                .collect();
            self.events.push(format!(
                r#"{{"type":"attribute","attribute":"minecraft:{name}","base":{},"modifiers":[{}]}}"#,
                f64p(base),
                m.join(",")
            ));
        } else {
            self.attributes.insert(name, (base, mods));
        }
    }

    /// A 26.x server teleport (`player_position`): raw values with the velocity delta and the
    /// relative-flag set, and the replies the client sent with the pose it then had
    /// (`ghast_reply`: 26.1 / 26.2 the accept and a `PositionLook` off the ground, 26.3+ one
    /// accept that carries the pose).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn teleport_modern(
        &mut self,
        raw_pos: [f64; 3],
        delta: [f64; 3],
        raw_yaw: f32,
        raw_pitch: f32,
        relative: i32,
        teleport_id: Option<i32>,
        reply: ([f64; 3], f32, f32),
        confirm_pose: bool,
    ) {
        if !self.started() {
            return;
        }
        let ([x, y, z], yaw, pitch) = reply;
        let id = teleport_id.unwrap_or(0);
        let reply = if confirm_pose {
            format!(
                r#""TeleportConfirmPose {{ id: {id}, x: {x:?}, y: {y:?}, z: {z:?}, yaw: {yaw:?}, pitch: {pitch:?} }}""#
            )
        } else {
            let confirm = teleport_id
                .map(|id| format!(r#""TeleportConfirm({id})","#))
                .unwrap_or_default();
            format!(
                r#"{confirm}"PositionLook {{ x: {x:?}, y: {y:?}, z: {z:?}, yaw: {yaw:?}, pitch: {pitch:?}, on_ground: false }}""#
            )
        };
        self.events.push(format!(
            r#"{{"type":"teleport","pos":{},"delta":{},"yaw":{},"pitch":{},"flags":{relative},"ghast_teleport_id":{id},"ghast_reply":[{reply}]}}"#,
            f64x3(raw_pos),
            f64x3(delta),
            f32p(raw_yaw),
            f32p(raw_pitch),
        ));
    }

    /// Like [`Recorder::note`], once per session.
    pub(crate) fn note_once(&mut self, what: &'static str) {
        if self.started() && !self.noted.contains(&what) {
            self.noted.push(what);
            self.note(what);
        }
    }

    /// Takes the 1.16.5 setup at the first movement step.
    #[cfg(feature = "v1_16_5")]
    pub(crate) fn start_1_16(&mut self, p: &ghast_physics::v1_16_5::PlayerState) {
        let a = &p.abilities;
        self.setup = format!(
            r#"{{"game_mode":"{}","pos":{},"bb":{},"pose":"{}","yaw":{},"pitch":{},"vel":{},"on_ground":{},"fall_distance":{},"sprinting":false,"flying":{},"allow_flying":{},"fly_speed":{},"walk_speed":{},"movement_speed_base":{},"food_level":{},"effects":[],"speed_modifiers":[],"auto_jump":{},"soul_speed":0,"depth_strider":0}}"#,
            if a.creative { "creative" } else { "survival" },
            f64x3(p.pos),
            bb6(&p.bb),
            format!("{:?}", p.pose).to_lowercase(),
            f32p(p.yaw),
            f32p(p.pitch),
            f64x3(p.vel),
            p.on_ground,
            f32p(p.fall_distance),
            a.flying,
            a.allow_flying,
            f32p(a.fly_speed),
            f32p(a.walk_speed),
            f64p(p.movement_speed_base),
            p.food_level,
            p.auto_jump,
        );
        self.ver = Some(Ver::V1_16);
        self.events.clear();
        self.legacy_entity_id();
        self.take_pre();
    }

    /// Snapshots the loaded columns within 3 chunks of `pos` not seen before. `block`
    /// returns the raw state (1.8 `id << 4 | meta`, 1.16 global id), `None` when the column
    /// is not loaded.
    pub(crate) fn observe(&mut self, pos: [f64; 3], block: impl Fn(i32, i32, i32) -> Option<u32>) {
        if !self.started() {
            return;
        }
        let cx = (pos[0].floor() as i32) >> 4;
        let cz = (pos[2].floor() as i32) >> 4;
        for x in cx - 3..=cx + 3 {
            for z in cz - 3..=cz + 3 {
                if self.chunks.contains_key(&(x, z)) || block(x * 16, 0, z * 16).is_none() {
                    continue;
                }
                self.chunks.insert((x, z), runs(x, z, self.rows, &block));
            }
        }
    }

    /// The server set the block at `pos` to the raw state `state`: noted when the recording has
    /// another one there.
    pub(crate) fn block_change(&mut self, pos: BlockPos, state: u32) {
        const NOTE: &str = "block changes after a column was first seen not representable";
        if self.noted.contains(&NOTE) {
            return;
        }
        let Some(runs) = self.chunks.get(&(pos.x >> 4, pos.z >> 4)) else {
            return;
        };
        // The runs are in (y, z, x) order; what none covers is air.
        let at = runs.partition_point(|r| (r.1, r.2, r.3) < (pos.y, pos.z, pos.x));
        let seen = runs
            .get(at)
            .filter(|r| (r.1, r.2) == (pos.y, pos.z) && r.0 <= pos.x)
            .map_or(0, |r| r.4);
        if seen != state {
            self.note_once(NOTE);
        }
    }

    /// [`Recorder::block_change`] for a `multi_block_change` of 1.8 – 1.12: column, then
    /// `(x << 4 | z, y, state)`.
    pub(crate) fn column_changes(
        &mut self,
        (cx, cz): (i32, i32),
        records: impl Iterator<Item = (u8, u8, i32)>,
    ) {
        // (any column number may arrive: it wraps, as in Java)
        let (bx, bz) = (cx.wrapping_mul(16), cz.wrapping_mul(16));
        for (xz, y, state) in records {
            let (x, z) = (i32::from(xz >> 4), i32::from(xz & 15));
            self.block_change(BlockPos::new(bx + x, i32::from(y), bz + z), state as u32);
        }
    }

    /// [`Recorder::block_change`] for a `multi_block_change` of 1.16+: the section's
    /// coordinates (y as its 20 bits), then `state << 12 | x << 8 | z << 4 | y`.
    pub(crate) fn section_changes(&mut self, (cx, cy, cz): (i32, i32, i32), records: &[i64]) {
        let cy = (cy << 12) >> 12;
        for &r in records {
            let local = (r & 0xFFF) as i32;
            let pos = BlockPos::new(
                cx * 16 + (local >> 8),
                cy * 16 + (local & 15),
                cz * 16 + ((local >> 4) & 15),
            );
            self.block_change(pos, ((r as u64) >> 12) as u32);
        }
    }

    /// The blocks an explosion of 1.8 – 1.16 removes: its centre and the offsets from it.
    pub(crate) fn explosion(
        &mut self,
        [x, y, z]: [f32; 3],
        offsets: impl Iterator<Item = [i8; 3]>,
    ) {
        for [dx, dy, dz] in offsets {
            let at = |c: f32, d: i8| (c as i32).wrapping_add(i32::from(d));
            self.block_change(BlockPos::new(at(x, dx), at(y, dy), at(z, dz)), 0);
        }
    }

    /// The server sent the column `(x, z)`: noted when the recording has it from before.
    pub(crate) fn column_sent(&mut self, x: i32, z: i32) {
        if self.chunks.contains_key(&(x, z)) {
            self.note_once("a column sent again keeps the blocks first seen");
        }
    }

    /// A new client player (a respawn, another world).
    pub(crate) fn new_player(&mut self) {
        self.note_once("respawn or new world: the new player not representable");
    }

    /// A server teleport applied before the next step: the raw packet values (`raw_*`, with
    /// `flags`, which the oracle applies like the client handler) and the resolved pose the
    /// client then had and replied with.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn teleport(
        &mut self,
        raw_pos: [f64; 3],
        raw_yaw: f32,
        raw_pitch: f32,
        flags: i8,
        teleport_id: Option<i32>,
        pos: [f64; 3],
        yaw: f32,
        pitch: f32,
    ) {
        if !self.started() {
            return;
        }
        let confirm = teleport_id
            .map(|id| format!(r#""TeleportConfirm({id})","#))
            .unwrap_or_default();
        self.events.push(format!(
            r#"{{"type":"teleport","pos":{},"yaw":{},"pitch":{},"flags":{},"ghast_reply":[{confirm}"PositionLook {{ x: {:?}, y: {:?}, z: {:?}, yaw: {:?}, pitch: {:?}, on_ground: false }}"]}}"#,
            f64x3(raw_pos),
            f32p(raw_yaw),
            f32p(raw_pitch),
            flags as u8,
            pos[0],
            pos[1],
            pos[2],
            yaw,
            pitch
        ));
    }

    /// Our entity velocity (raw 1/8000 units).
    pub(crate) fn velocity(&mut self, raw: [i32; 3]) {
        if self.started() {
            self.events.push(format!(
                r#"{{"type":"velocity","x":{},"y":{},"z":{}}}"#,
                raw[0], raw[1], raw[2]
            ));
        }
    }

    /// 26.x: our entity motion as exact doubles (`motion` event of the modern harness; the wire
    /// carries an LpVec3, which 1/8000 units would round).
    pub(crate) fn motion(&mut self, v: [f64; 3]) {
        if self.started() {
            self.events
                .push(format!(r#"{{"type":"motion","motion":{}}}"#, f64x3(v)));
        }
    }

    /// Our movement speed attribute (entity properties): base and every modifier.
    pub(crate) fn speed_attribute(&mut self, base: f64, modifiers: &[(u128, f64, u8)]) {
        if self.started() {
            let mods: Vec<String> = modifiers
                .iter()
                .map(|(id, amount, op)| {
                    format!(
                        "[\"{}\",{},{op}]",
                        uuid::Uuid::from_u128(*id),
                        f64p(*amount)
                    )
                })
                .collect();
            self.events.push(format!(
                r#"{{"type":"speed_attribute","base":{},"modifiers":[{}]}}"#,
                f64p(base),
                mods.join(",")
            ));
        }
    }

    /// Our status effects after a change (id → amplifier), as the full set.
    pub(crate) fn effects(&mut self, effects: &std::collections::BTreeMap<i8, i16>) {
        if self.started() {
            // 26.x: the oracle takes the `mob_effect` registry id (the engine's number - 1).
            let shift = i16::from(matches!(self.ver, Some(Ver::Modern(_))));
            let e: Vec<String> = effects
                .iter()
                .map(|(id, a)| format!("[{},{a}]", i16::from(*id) - shift))
                .collect();
            self.events.push(format!(
                r#"{{"type":"effects","effects":[{}]}}"#,
                e.join(",")
            ));
        }
    }

    /// Server abilities.
    pub(crate) fn abilities(&mut self, a: &ghast_physics::Abilities) {
        if self.started() {
            self.events.push(format!(
                r#"{{"type":"abilities","invulnerable":{},"flying":{},"allow_flying":{},"creative":{},"fly_speed":{},"walk_speed":{}}}"#,
                a.invulnerable,
                a.flying,
                a.allow_flying,
                a.creative,
                f32p(a.fly_speed),
                f32p(a.walk_speed)
            ));
        }
    }

    /// A clientbound entity packet of a vehicle as its name and wire body (the harness's
    /// `entity_packet` event: the oracle decodes and handles the same bytes; 26.x: the vanilla
    /// packet name, 1.16.5 / 1.12.2: minecraft-data's). The body's entity ids are the oracle's
    /// (ours is 1).
    pub(crate) fn entity_packet(&mut self, name: &str, body: &[u8]) {
        use std::fmt::Write as _;
        let mut hex = String::with_capacity(body.len() * 2);
        for b in body {
            let _ = write!(hex, "{b:02x}");
        }
        self.vehicle_event(format!(
            r#"{{"type":"entity_packet","packet":"{name}","hex":"{hex}"}}"#
        ));
    }

    /// 26.x: the items in the main hand and the off hand (`hand` and off-hand `equipment`
    /// events; registry names without the namespace, `None`: empty).
    pub(crate) fn hands(&mut self, main: Option<&str>, off: Option<&str>) {
        let item = |i: Option<&str>| i.map_or_else(|| "null".to_owned(), |n| format!("\"{n}\""));
        self.vehicle_event(format!(r#"{{"type":"hand","item":{}}}"#, item(main)));
        self.vehicle_event(format!(
            r#"{{"type":"equipment","slot":"offhand","item":{}}}"#,
            item(off)
        ));
    }

    /// 1.16.5 / 1.12.2: the items in the main hand and the off hand (`equip` events of our
    /// entity: the client puts the main hand into the selected hotbar slot); 1.16.5: registry
    /// names without the namespace, 1.12.2: numeric item ids; `None`: empty.
    pub(crate) fn hands_legacy(&mut self, main: Option<&str>, off: Option<&str>) {
        for (slot, i) in [("mainhand", main), ("offhand", off)] {
            let item = i.map_or_else(String::new, |n| format!(r#","item":"{n}""#));
            self.vehicle_event(format!(
                r#"{{"type":"equip","slot":"{slot}"{item},"damage":0}}"#
            ));
        }
    }

    /// 1.16.5 / 1.12.2: the client's answer to the server's `vehicle_move` just recorded (sent at
    /// once, with the teleport replies: `ghast_reply` of that event).
    pub(crate) fn vehicle_reply(&mut self, pos: [f64; 3], yaw: f32, pitch: f32, on_ground: bool) {
        let list = if self.started() {
            &mut self.events
        } else {
            &mut self.pre
        };
        if let Some(e) = list.last_mut()
            && e.contains(r#""packet":"vehicle_move""#)
            && e.ends_with('}')
        {
            let at = e.len() - 1;
            e.insert_str(
                at,
                &format!(
                    r#","ghast_reply":["MoveVehicle {{ pos: [{:?}, {:?}, {:?}], yaw: {yaw:?}, pitch: {pitch:?}, on_ground: {on_ground} }}"]"#,
                    pos[0], pos[1], pos[2]
                ),
            );
        }
    }

    /// 26.x: the server's game time (`set_time`; a camel's pose changes are timed by it).
    pub(crate) fn game_time(&mut self, time: i64) {
        self.vehicle_event(format!(r#"{{"type":"game_time","time":{time}}}"#));
    }

    /// A vehicle event: into this tick's events, or kept for the first tick before the setup.
    fn vehicle_event(&mut self, e: String) {
        if self.started() {
            self.events.push(e);
        } else if self.pre.len() < 4096 {
            self.pre.push(e);
        }
    }

    /// Something the format cannot express.
    pub(crate) fn note(&mut self, what: &str) {
        if self.started() {
            self.flush_last();
            let _ = writeln!(
                self.lines,
                r#"{{"type":"ghast_note","before_t":{},"note":"{what}"}}"#,
                self.t + 1
            );
        }
    }

    /// One movement step: its input and ghast's result (`state`: a JSON object).
    pub(crate) fn tick(
        &mut self,
        input: &ghast_physics::TickInput,
        state: &str,
        packets: &ghast_physics::Packets,
    ) {
        if !self.started() {
            return;
        }
        self.t += 1;
        let k = &input.keys;
        let keys: Vec<&str> = [
            (k.forward, "forward"),
            (k.back, "back"),
            (k.left, "left"),
            (k.right, "right"),
            (k.jump, "jump"),
            (k.sneak, "sneak"),
            (k.sprint, "sprint"),
            (input.using_item, "use"),
        ]
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, n)| *n)
        .collect();
        let events = if self.events.is_empty() {
            String::new()
        } else {
            format!(r#","events":[{}]"#, self.events.join(","))
        };
        self.events.clear();
        let pk: Vec<String> = packets
            .as_slice()
            .iter()
            .map(|p| format!("\"{p:?}\""))
            .collect();
        self.flush_last();
        self.last = Some((
            format!(
                r#"{{"type":"tick","t":{},"input":{{"keys":"{}","yaw":{},"pitch":{}{events}}},"state":{state}"#,
                self.t,
                keys.join(","),
                f32p(input.yaw),
                f32p(input.pitch),
            ),
            format!(r#","ghast_packets":[{}]}}"#, pk.join(",")),
        ));
    }

    /// The player's state of the last tick line after the entity tick that followed its step
    /// (the pushes of the entities that tick after the player: vanilla's tick record is the
    /// state after the whole world tick).
    pub(crate) fn amend_state(&mut self, state: &str) {
        if let Some((head, tail)) = self.last.take()
            && let Some(at) = head.rfind(r#","state":"#)
        {
            self.last = Some((format!(r#"{},"state":{state}"#, &head[..at]), tail));
        }
    }

    fn flush_last(&mut self) {
        if let Some((head, tail)) = self.last.take() {
            let _ = writeln!(self.lines, "{head}{tail}");
        }
    }

    /// Writes the file (header + tick lines). Called when the session ends.
    pub(crate) fn finish(&mut self) {
        if self.finished {
            return;
        }
        self.finished = true;
        let Some(ver) = self.ver else {
            let _ = std::fs::remove_file(&self.part);
            return;
        };
        let loaded: Vec<String> = self
            .chunks
            .keys()
            .map(|(x, z)| format!("[{x},{z},{x},{z}]"))
            .collect();
        let mut fills = Vec::new();
        let mut ids = Vec::new();
        for runs in self.chunks.values() {
            for &(x0, y, z, x1, r) in runs {
                fills.push(match ver {
                    Ver::Legacy(_) => format!("[{x0},{y},{z},{x1},{y},{z},{},{}]", r >> 4, r & 15),
                    Ver::V1_16 | Ver::Modern(_) => {
                        ids.push(r);
                        format!("[{x0},{y},{z},{x1},{y},{z},{r}]")
                    }
                });
            }
        }
        let (version, states) = match ver {
            Ver::Legacy(v) => (v, String::new()),
            Ver::Modern(v) => {
                ids.sort_unstable();
                ids.dedup();
                let name = self.state_name.expect("26.x recordings name their states");
                let names: Vec<String> = ids
                    .iter()
                    .filter_map(|&id| Some(format!("\"{id}\":\"{}\"", name(id)?)))
                    .collect();
                (v, format!(r#""states":{{{}}},"#, names.join(",")))
            }
            Ver::V1_16 => {
                ids.sort_unstable();
                ids.dedup();
                #[cfg(feature = "v1_16_5")]
                let names: Vec<String> = ids
                    .iter()
                    .filter_map(|&id| {
                        let s = ghast_data::v1_16_5::BlockState::from_id(u16::try_from(id).ok()?)?;
                        Some(format!("\"{id}\":\"{s}\""))
                    })
                    .collect();
                #[cfg(not(feature = "v1_16_5"))]
                let names: Vec<String> = Vec::new();
                ("1.16.5", format!(r#""states":{{{}}},"#, names.join(",")))
            }
        };
        let mut write = || -> std::io::Result<()> {
            let mut out = std::io::BufWriter::new(std::fs::File::create(&self.path)?);
            writeln!(
                out,
                r#"{{"type":"scenario","format":1,"version":"{version}","name":"ghast_client_recording","description":"recorded by ghast-client: setup = first movement step","outside":"unloaded","loaded_chunks":[{}],"fills":[{}],{states}"setup":{},"ticks":{}}}"#,
                loaded.join(","),
                fills.join(","),
                self.setup,
                self.t
            )?;
            self.flush_last();
            self.lines.flush()?;
            std::io::copy(&mut std::fs::File::open(&self.part)?, &mut out)?;
            out.flush()
        };
        if let Err(e) = write() {
            log::warn!("recording {}: {e}", self.path.display());
        }
        let _ = std::fs::remove_file(&self.part);
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.finish();
    }
}

/// Non-air x-runs of one chunk column.
fn runs(
    cx: i32,
    cz: i32,
    (y0, y1): (i32, i32),
    block: &impl Fn(i32, i32, i32) -> Option<u32>,
) -> Vec<Run> {
    let mut out = Vec::new();
    for y in y0..y1 {
        for bz in 0..16 {
            let z = cz * 16 + bz;
            let mut run: Option<(i32, u32)> = None;
            for bx in 0..=16 {
                let x = cx * 16 + bx;
                let raw = if bx < 16 {
                    block(x, y, z).unwrap_or(0)
                } else {
                    u32::MAX
                };
                match run {
                    Some((_, r)) if r == raw => {}
                    Some((x0, r)) => {
                        if r != 0 {
                            out.push((x0, y, z, x - 1, r));
                        }
                        run = Some((x, raw));
                    }
                    None => run = Some((x, raw)),
                }
            }
        }
    }
    out
}

/// The 1.8 state fields the oracle writes (subset).
#[cfg(feature = "v1_8")]
pub(crate) fn state_1_8(p: &PlayerState) -> String {
    format!(
        r#"{{"pos":{},"bb":{},"vel":{},"yaw":{},"pitch":{},"on_ground":{},"horizontal_collision":{},"fall_distance":{},"sprinting":{}}}"#,
        f64x3(p.pos),
        bb6(&p.bb),
        f64x3(p.vel),
        f32p(p.yaw),
        f32p(p.pitch),
        p.on_ground,
        p.horizontal_collision,
        f32p(p.fall_distance),
        p.sprinting,
    )
}

/// The 1.16.5 state fields the oracle writes (subset).
#[cfg(feature = "v1_16_5")]
pub(crate) fn state_1_16(p: &ghast_physics::v1_16_5::PlayerState) -> String {
    format!(
        r#"{{"pos":{},"bb":{},"vel":{},"yaw":{},"pitch":{},"on_ground":{},"horizontal_collision":{},"vertical_collision":{},"fall_distance":{},"sprinting":{},"swimming":{},"touching_water":{}}}"#,
        f64x3(p.pos),
        bb6(&p.bb),
        f64x3(p.vel),
        f32p(p.yaw),
        f32p(p.pitch),
        p.on_ground,
        p.horizontal_collision,
        p.vertical_collision,
        f32p(p.fall_distance),
        p.sprinting,
        p.swimming,
        p.touching_water,
    )
}

/// The 1.12.2 state fields the oracle writes (subset).
#[cfg(feature = "v1_12_2")]
pub(crate) fn state_1_12(p: &ghast_physics::v1_12::PlayerState) -> String {
    format!(
        r#"{{"pos":{},"bb":{},"vel":{},"yaw":{},"pitch":{},"on_ground":{},"horizontal_collision":{},"vertical_collision":{},"fall_distance":{},"sprinting":{},"touching_water":{}}}"#,
        f64x3(p.pos),
        bb6(&p.bb),
        f64x3(p.vel),
        f32p(p.yaw),
        f32p(p.pitch),
        p.on_ground,
        p.horizontal_collision,
        p.vertical_collision,
        f32p(p.fall_distance),
        p.sprinting,
        p.touching_water,
    )
}

/// The 26.x state fields the oracle writes (subset).
#[cfg(ghast_modern)]
pub(crate) fn state_modern(p: &ghast_physics::modern::PlayerState) -> String {
    format!(
        r#"{{"pos":{},"bb":{},"vel":{},"yaw":{},"pitch":{},"on_ground":{},"horizontal_collision":{},"vertical_collision":{},"fall_distance":{},"pose":"{}","sprinting":{},"swimming":{},"touching_water":{}}}"#,
        f64x3(p.pos),
        bb6(&p.bb),
        f64x3(p.vel),
        f32p(p.yaw),
        f32p(p.pitch),
        p.on_ground,
        p.horizontal_collision,
        p.vertical_collision,
        f64p(p.fall_distance),
        format!("{:?}", p.pose).to_lowercase(),
        p.sprinting,
        p.swimming,
        p.touching_water,
    )
}

/// 1.16.5 / 1.12.2 recordings: the body of an entity packet of a recorded vehicle, or `None`
/// when it concerns none (the ids stay ours: the setup carries our entity id). Every packet
/// starts with the entity id except `set_passengers` (the vehicle, then a list) and `destroy`
/// (a list); a spawn for which `spawns_vehicle` holds records that entity from now on, a destroy
/// forgets it.
pub(crate) fn vehicle_packet_body(
    raw: &ghast_protocol::RawPacket,
    set_passengers: i32,
    destroy: i32,
    vehicles: &mut Vec<i32>,
    spawns_vehicle: impl FnOnce(i32) -> bool,
) -> Option<Vec<u8>> {
    let mut rd = ghast_protocol::Reader::new(&raw.body);
    if raw.id == set_passengers || raw.id == destroy {
        let head = if raw.id == set_passengers {
            Some(rd.read_varint().ok()?)
        } else {
            None
        };
        let n = rd.read_varint().ok()?;
        let mut ids = Vec::new();
        for _ in 0..n.clamp(0, 1024) {
            ids.push(rd.read_varint().ok()?);
        }
        match head {
            Some(v) if !vehicles.contains(&v) => return None,
            Some(_) => {}
            None if !ids.iter().any(|i| vehicles.contains(i)) => return None,
            None => vehicles.retain(|v| !ids.contains(v)),
        }
    } else {
        let id = rd.read_varint().ok()?;
        if !vehicles.contains(&id) {
            if !spawns_vehicle(id) {
                return None;
            }
            vehicles.push(id);
        }
    }
    Some(raw.body.to_vec())
}
