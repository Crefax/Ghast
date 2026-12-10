//! 1.12.2 golden replay (format: `oracle/README.md`, section "1.12.2"): the 1.8.9 record layout
//! plus the 1.9+ fields (`width`, `height`, `upward_speed`, `sent.on_ground`, `teleport_confirm`).

use ghast_physics::v1_12::{self, Effects, MovementInput, PlayerState, SentState};
use ghast_physics::{Abilities, Packets, TickInput};
use serde_json::{Value, json};

use super::{Case, Mismatch, Summary, b, cases, diff, f3, f32_of, f64_of, i, jf32, jf64, keys_of};

/// Packets ghast-physics produces plus the teleport confirmation the replay adds itself.
const PACKETS: [&str; 10] = [
    "entity_action",
    "abilities",
    "flying",
    "position",
    "look",
    "position_look",
    "teleport_confirm",
    "steer_vehicle",
    "vehicle_move",
    "steer_boat",
];

/// The riding packets as the 1.12.2 recorder names them, the rest as the shared helper does.
fn packet_json(p: &ghast_physics::Packet) -> Value {
    use ghast_physics::Packet;
    match *p {
        Packet::SteerVehicle {
            sideways,
            forward,
            jump,
            sneak,
        } => {
            json!({"name": "steer_vehicle", "sideways": jf32(sideways), "forward": jf32(forward), "jump": jump, "sneak": sneak})
        }
        Packet::MoveVehicle {
            pos, yaw, pitch, ..
        } => json!({
            "name": "vehicle_move", "pos": [jf64(pos[0]), jf64(pos[1]), jf64(pos[2])],
            "yaw": jf32(yaw), "pitch": jf32(pitch),
        }),
        Packet::PaddleBoat { left, right } => {
            json!({"name": "steer_boat", "left": left, "right": right})
        }
        ref other => super::packet_json(other),
    }
}

/// The boat the player rides in the riding cases.
const BOAT: i64 = 100;

/// The case's world: `[x0, y0, z0, x1, y1, z1, id, meta]` fills inside the loaded rectangles.
pub fn world_of(header: &Value) -> v1_12::MemoryWorld {
    let mut w = v1_12::memory_world();
    for r in header["loaded_chunks"].as_array().unwrap() {
        let r: Vec<i32> = r.as_array().unwrap().iter().map(i).collect();
        w.load_chunks(r[0], r[1], r[2], r[3]);
    }
    for f in header["fills"].as_array().unwrap() {
        let f: Vec<i32> = f.as_array().unwrap().iter().map(i).collect();
        let raw = ((f[6] as u16) << 4) | (f[7] as u16 & 15);
        w.fill_raw([f[0], f[1], f[2]], [f[3], f[4], f[5]], raw);
    }
    w
}

fn effects_of(list: &Value) -> Effects {
    let mut effects = Effects::default();
    for e in list.as_array().unwrap() {
        match (i(&e[0]), i(&e[1])) {
            (8, amp) => effects.jump_boost = Some(amp),
            (15, _) => effects.blindness = true,
            (25, amp) => effects.levitation = Some(amp),
            (id, _) => panic!("effect {id} not modelled"),
        }
    }
    effects
}

fn uuid_of(s: &str) -> u128 {
    u128::from_str_radix(&s.replace('-', ""), 16).expect("uuid")
}

/// The player state from the tick-0 record (plus header-only data).
pub fn player_of(header: &Value, t0: &Value) -> PlayerState {
    let s = &t0["state"];
    let setup = &header["setup"];
    let bb = &s["bb"];
    let mut p = PlayerState::new(f3(&s["pos"]), f32_of(&s["yaw"]), f32_of(&s["pitch"]));
    p.bb = ghast_physics::math::Aabb::new(
        f64_of(&bb[0]),
        f64_of(&bb[1]),
        f64_of(&bb[2]),
        f64_of(&bb[3]),
        f64_of(&bb[4]),
        f64_of(&bb[5]),
    );
    p.width = f32_of(&s["width"]);
    p.height = f32_of(&s["height"]);
    p.vel = f3(&s["vel"]);
    p.on_ground = b(&s["on_ground"]);
    p.horizontal_collision = b(&s["horizontal_collision"]);
    p.vertical_collision = b(&s["vertical_collision"]);
    p.velocity_dirty = b(&s["velocity_dirty"]);
    p.fall_distance = f32_of(&s["fall_distance"]);
    p.in_web = b(&s["in_web"]);
    p.touching_water = b(&s["touching_water"]);
    p.outside_world_border = b(&s["outside_world_border"]);
    p.sprinting = b(&s["sprinting"]);
    p.abilities = Abilities {
        invulnerable: b(&s["invulnerable"]),
        flying: b(&s["flying"]),
        allow_flying: b(&s["allow_flying"]),
        creative: b(&s["creative"]),
        fly_speed: f32_of(&s["fly_speed"]),
        walk_speed: f32_of(&s["walk_speed"]),
    };
    p.jump_cooldown = i(&s["jump_cooldown"]);
    p.jumping = b(&s["jumping"]);
    p.forward_speed = f32_of(&s["forward_speed"]);
    p.sideways_speed = f32_of(&s["sideways_speed"]);
    p.upward_speed = f32_of(&s["upward_speed"]);
    p.flying_speed = f32_of(&s["flying_speed"]);
    p.movement_speed = f32_of(&s["movement_speed"]);
    p.movement_speed_base = f64_of(&setup["movement_speed_base"]);
    if let Some(mods) = setup.get("speed_modifiers").and_then(Value::as_array) {
        // The oracle gives modifier k the UUID (most 0x6f7261636c65, least k).
        for (k, m) in mods.iter().enumerate() {
            let uuid = (0x6f72_6163_6c65_u128 << 64) | k as u128;
            p.speed_modifiers
                .insert(uuid, f64_of(&m[0]), i(&m[1]) as u8);
        }
    }
    p.speed_modifiers.set_sprint(p.sprinting);
    p.spectator = setup["game_mode"] == "spectator";
    p.depth_strider = setup
        .get("depth_strider")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u8;
    p.fly_toggle_timer = i(&s["fly_toggle_timer"]);
    p.sprint_toggle_timer = i(&s["sprint_toggle_timer"]);
    p.ticks_since_sprint_change = i(&s["sprinting_ticks_left"]);
    p.food_level = i(&s["food_level"]);
    p.ticks_alive = i(&s["ticks_alive"]);
    let inp = &s["input"];
    p.input = MovementInput {
        forward: f32_of(&inp["forward"]),
        sideways: f32_of(&inp["sideways"]),
        jump: b(&inp["jump"]),
        sneak: b(&inp["sneak"]),
    };
    let sent = &s["sent"];
    p.sent = SentState {
        pos: f3(&sent["pos"]),
        yaw: f32_of(&sent["yaw"]),
        pitch: f32_of(&sent["pitch"]),
        sprinting: b(&sent["sprinting"]),
        sneaking: b(&sent["sneaking"]),
        ticks_since_pos: i(&sent["ticks_since_pos"]),
        on_ground: b(&sent["on_ground"]),
    };
    p.effects = effects_of(&setup["effects"]);
    // The oracle's setup ran the chunk bookkeeping once at the spawn position.
    p.added_to_chunk = false;
    p
}

/// The state in the oracle's record layout.
pub fn state_json(p: &PlayerState, w: &v1_12::MemoryWorld, using_item: bool) -> Value {
    let bb = p.bb;
    json!({
        "pos": [jf64(p.pos[0]), jf64(p.pos[1]), jf64(p.pos[2])],
        "bb": [jf64(bb.min_x), jf64(bb.min_y), jf64(bb.min_z), jf64(bb.max_x), jf64(bb.max_y), jf64(bb.max_z)],
        "vel": [jf64(p.vel[0]), jf64(p.vel[1]), jf64(p.vel[2])],
        "yaw": jf32(p.yaw),
        "pitch": jf32(p.pitch),
        "on_ground": p.on_ground,
        "horizontal_collision": p.horizontal_collision,
        "vertical_collision": p.vertical_collision,
        "colliding": p.colliding(),
        "velocity_dirty": p.velocity_dirty,
        "fall_distance": jf32(p.fall_distance),
        "in_web": p.in_web,
        "touching_water": p.touching_water,
        "touching_lava": v1_12::is_touching_lava(p, w),
        "climbing": v1_12::is_climbing(p, w),
        "sprinting": p.sprinting,
        "sneaking": p.sneaking(),
        "outside_world_border": p.outside_world_border,
        "no_clip": p.no_clip,
        "step_height": jf32(v1_12::STEP_HEIGHT),
        "width": jf32(p.width),
        "height": jf32(p.height),
        "flying": p.abilities.flying,
        "allow_flying": p.abilities.allow_flying,
        "creative": p.abilities.creative,
        "invulnerable": p.abilities.invulnerable,
        "fly_speed": jf32(p.abilities.fly_speed),
        "walk_speed": jf32(p.abilities.walk_speed),
        "jump_cooldown": p.jump_cooldown,
        "jumping": p.jumping,
        "forward_speed": jf32(p.forward_speed),
        "sideways_speed": jf32(p.sideways_speed),
        "upward_speed": jf32(p.upward_speed),
        "flying_speed": jf32(p.flying_speed),
        "movement_speed": jf32(p.movement_speed),
        "movement_speed_attr": jf64(p.movement_speed_attr()),
        "fly_toggle_timer": p.fly_toggle_timer,
        "sprint_toggle_timer": p.sprint_toggle_timer,
        "sprinting_ticks_left": p.ticks_since_sprint_change,
        "food_level": p.food_level,
        "ticks_alive": p.ticks_alive,
        "using_item": using_item,
        "input": {
            "forward": jf32(p.input.forward),
            "sideways": jf32(p.input.sideways),
            "jump": p.input.jump,
            "sneak": p.input.sneak,
        },
        "sent": {
            "pos": [jf64(p.sent.pos[0]), jf64(p.sent.pos[1]), jf64(p.sent.pos[2])],
            "yaw": jf32(p.sent.yaw),
            "pitch": jf32(p.sent.pitch),
            "sprinting": p.sent.sprinting,
            "sneaking": p.sent.sneaking,
            "ticks_since_pos": p.sent.ticks_since_pos,
            "on_ground": p.sent.on_ground,
        },
    })
}

/// The team collision rules and tab-list game modes of a case with entities (`setup.entities`
/// and the tick events), as far as the push rules read them: team name -> rule, scoreboard name
/// -> team, player entity id -> game mode.
#[derive(Default)]
struct EntityRules {
    rules: std::collections::HashMap<String, String>,
    member_of: std::collections::HashMap<String, String>,
    game_mode: std::collections::HashMap<i64, i64>,
}

impl EntityRules {
    fn apply(&mut self, e: &Value) {
        match e["type"].as_str().unwrap() {
            "tab" => {
                self.game_mode
                    .insert(e["id"].as_i64().unwrap(), e["game_mode"].as_i64().unwrap());
            }
            "team" => {
                let name = e["name"].as_str().unwrap().to_string();
                let mode = e["mode"].as_i64().unwrap();
                let members = e["members"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|m| m.as_str().unwrap().to_string());
                if mode == 0 || mode == 2 {
                    // An unknown rule name keeps the team's rule (new teams: always).
                    let rule = e["rule"].as_str().unwrap();
                    if ["always", "never", "pushOtherTeams", "pushOwnTeam"].contains(&rule) {
                        self.rules.insert(name.clone(), rule.to_string());
                    } else {
                        self.rules
                            .entry(name.clone())
                            .or_insert_with(|| "always".into());
                    }
                }
                match mode {
                    0 | 3 => members.for_each(|m| {
                        self.member_of.insert(m, name.clone());
                    }),
                    4 => members.for_each(|m| {
                        if self.member_of.get(&m) == Some(&name) {
                            self.member_of.remove(&m);
                        }
                    }),
                    1 => {
                        self.member_of.retain(|_, t| *t != name);
                        self.rules.remove(&name);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn team(&self, who: &str) -> (Option<&String>, &str) {
        match self.member_of.get(who) {
            Some(t) => (Some(t), self.rules.get(t).map_or("always", String::as_str)),
            None => (None, "always"),
        }
    }

    /// `EntityPredicate.method_13025(pusher)` for the local player (`"oracle"`).
    fn may_push(&self, pusher: &str) -> bool {
        let (own, own_rule) = self.team(pusher);
        let (theirs, their_rule) = self.team("oracle");
        if own_rule == "never" || their_rule == "never" {
            return false;
        }
        // The rule names read the other way round in vanilla's test (`pushOwnTeam` is
        // HIDE_FOR_OWN_TEAM, `pushOtherTeams` HIDE_FOR_OTHER_TEAMS).
        let same = own.is_some() && own == theirs;
        if (own_rule == "pushOwnTeam" || their_rule == "pushOwnTeam") && same {
            return false;
        }
        (own_rule != "pushOtherTeams" && their_rule != "pushOtherTeams") || same
    }
}

fn aabb_of(v: &Value) -> ghast_physics::math::Aabb {
    let c: Vec<f64> = v.as_array().unwrap().iter().map(f64_of).collect();
    ghast_physics::math::Aabb::new(c[0], c[1], c[2], c[3], c[4], c[5])
}

/// The scoreboard name of a recorded entity: `p<id>` for players, else its UUID string
/// (most `0x656e74`, least the id).
fn scoreboard_name(e: &Value) -> String {
    let id = e["id"].as_u64().unwrap();
    if e["type"] == "player" {
        format!("p{id}")
    } else {
        format!("00000000-0065-6e74-0000-{id:012x}")
    }
}

/// The entity boxes the player collides with in tick record `rec` (boats and live shulkers, as
/// they are when the player ticks) and the pushes of the entities ticking after it.
/// The entity side of one tick record.
#[derive(Default)]
struct EntityInputs {
    /// Boxes the player collides with.
    solid: Vec<ghast_physics::math::Aabb>,
    /// Pushes of the entities ticking before / after the player.
    before: Vec<v1_12::Pusher>,
    after: Vec<v1_12::Pusher>,
    /// Boxes of the boats after their ticks (they break lily pads), before / after the player.
    boats_before: Vec<ghast_physics::math::Aabb>,
    boats_after: Vec<ghast_physics::math::Aabb>,
    /// The ones after the player in tick order: a pusher (index into `after`) or a rocket.
    after_order: Vec<Option<usize>>,
    /// Rockets that tick before the player.
    rockets_before: usize,
    /// While riding: the boxes the ridden boat collides with (other boats and living entities
    /// as they are when it ticks).
    boat_solid: Vec<ghast_physics::math::Aabb>,
}

/// Removes the lily pads the boats with these boxes break.
fn break_lily_pads(world: &mut v1_12::MemoryWorld, boats: &[ghast_physics::math::Aabb]) {
    let mut hit = Vec::new();
    for bb in boats {
        v1_12::lily_pads_broken_by_boat(world, bb, &mut hit);
    }
    for [x, y, z] in hit {
        world.set_raw(x, y, z, 0);
    }
}

/// `riding`: the player is the passenger of [`BOAT`] and ticks right after it (its own place in
/// the list is skipped).
fn entity_inputs(
    rec: &Value,
    rules: &EntityRules,
    riding: bool,
    world: &v1_12::MemoryWorld,
    mates: &[i64],
    prev: &Value,
) -> EntityInputs {
    let mut out = EntityInputs::default();
    let Some(list) = rec.get("entities").and_then(Value::as_array) else {
        return out;
    };
    let mut before_player = true;
    for e in list {
        let id = e["id"].as_i64();
        // The boat's other passengers: not pushing a player in the same boat
        // (isConnectedThroughVehicle); else they push right after the boat's tick
        // (`updatePassenger`), from where they sat before their tick.
        if e.get("player").is_none() && id.is_some_and(|id| mates.contains(&id)) {
            continue;
        }
        if !riding && id == Some(BOAT) && !mates.is_empty() {
            mate_pushers(list, prev, mates, before_player, rules, &mut out);
        }
        if e.get("player").is_some() {
            if !riding {
                before_player = false;
            }
            continue;
        }
        if riding && e["id"].as_i64() == Some(BOAT) {
            before_player = false;
            continue;
        }
        let name = e["type"].as_str().unwrap();
        let removed = e.get("removed").is_some();
        if riding && !removed {
            // World.doesBoxCollide for the boat: getBox (boats) and getHardCollisionBox
            // (pushable entities), as they are when the boat ticks.
            let living = !matches!(name, "boat" | "item" | "minecart");
            let bb = if before_player {
                e.get("post")
            } else {
                e.get("pre")
            };
            if let Some(bb) = bb {
                let bb = aabb_of(bb);
                let alive = e.get("alive").is_none_or(b);
                let pos = if before_player {
                    f3(&e["pos"])
                } else {
                    [
                        (bb.min_x + bb.max_x) / 2.0,
                        bb.min_y,
                        (bb.min_z + bb.max_z) / 2.0,
                    ]
                };
                let climbing = v1_12::entity_climbing(world, pos, bb.min_y);
                if v1_12::blocks_boat(name, living, alive, climbing, false) {
                    out.boat_solid.push(bb);
                }
            }
        }
        // Entities before the player have ticked when it moves.
        let at_tick = if before_player {
            e.get("post")
        } else {
            e.get("pre")
        };
        if v1_12::collides(name)
            && let Some(bb) = at_tick
        {
            // A shulker collides while alive; a removed boat is still in its chunk's list.
            let alive = !removed && e.get("alive").is_none_or(b);
            if name == "boat" || alive {
                out.solid.push(aabb_of(bb));
            }
        }
        if removed {
            continue;
        }
        if name == "boat" {
            let bb = aabb_of(&e["post"]);
            if before_player {
                out.boats_before.push(bb);
            } else {
                out.boats_after.push(bb);
            }
        }
        if name == "fireworks_rocket" {
            if before_player {
                out.rockets_before += 1;
            } else {
                out.after_order.push(None);
            }
            continue;
        }
        let living = !matches!(name, "boat" | "item" | "minecart");
        let Some(kind) = v1_12::push_kind(name, living) else {
            continue;
        };
        // A spectator player has noClip and pushes nothing.
        if name == "player" && rules.game_mode.get(&e["id"].as_i64().unwrap()) == Some(&3) {
            continue;
        }
        if !rules.may_push(&scoreboard_name(e)) {
            continue;
        }
        // A shulker's crowding push (in its tick before the shell moves) uses its box from
        // before its tick.
        let bb = match e.get("pre") {
            Some(pre) if name == "shulker" => aabb_of(pre),
            _ => aabb_of(&e["post"]),
        };
        let p = v1_12::Pusher::new(f3(&e["pos"]), bb, kind);
        if before_player {
            out.before.push(p);
        } else {
            out.after_order.push(Some(out.after.len()));
            out.after.push(p);
        }
    }
    out
}

/// The pushes of the boat's other passengers on a player not in it, in seat order (see
/// [`entity_inputs`]); their collision boxes as for any entity.
fn mate_pushers(
    list: &[Value],
    prev: &Value,
    mates: &[i64],
    before_player: bool,
    rules: &EntityRules,
    out: &mut EntityInputs,
) {
    for &id in mates {
        let Some(e) = list.iter().find(|e| e["id"].as_i64() == Some(id)) else {
            continue;
        };
        let name = e["type"].as_str().unwrap();
        let at_tick = if before_player {
            e.get("post")
        } else {
            e.get("pre")
        };
        if v1_12::collides(name)
            && let Some(bb) = at_tick
        {
            out.solid.push(aabb_of(bb));
        }
        let living = !matches!(name, "boat" | "item" | "minecart");
        let Some(kind) = v1_12::push_kind(name, living) else {
            continue;
        };
        if name == "player" && rules.game_mode.get(&id) == Some(&3) {
            continue;
        }
        if !rules.may_push(&scoreboard_name(e)) {
            continue;
        }
        let Some(pre) = e.get("pre") else { continue };
        let bb = aabb_of(pre);
        let pos = prev
            .get("entities")
            .and_then(Value::as_array)
            .and_then(|l| l.iter().find(|q| q["id"].as_i64() == Some(id)))
            .and_then(|q| q.get("pos"))
            .map_or(
                [
                    (bb.min_x + bb.max_x) / 2.0,
                    bb.min_y,
                    (bb.min_z + bb.max_z) / 2.0,
                ],
                f3,
            );
        let p = v1_12::Pusher::new(pos, bb, kind);
        if before_player {
            out.before.push(p);
        } else {
            out.after_order.push(Some(out.after.len()));
            out.after.push(p);
        }
    }
}

/// Replays one case. Returns the number of ticks compared or the first mismatch.
pub fn replay(case: &Case) -> Result<usize, Mismatch> {
    let name = case.header["name"].as_str().unwrap_or("?").to_string();
    let mut world = world_of(&case.header);
    let t0 = &case.ticks[0];
    assert_eq!(t0["t"], 0);
    let mut p = player_of(&case.header, t0);
    p.added_to_chunk = ghast_physics::BlockView::is_chunk_loaded(
        &world,
        (p.pos[0].floor() as i32) >> 4,
        (p.pos[2].floor() as i32) >> 4,
    );
    let mm = |tick: i64, (field, expected, actual): (String, String, String)| Mismatch {
        case: name.clone(),
        tick,
        field,
        expected,
        actual,
    };
    if let Some(d) = diff("state", &t0["state"], &state_json(&p, &world, false)) {
        return Err(mm(0, d));
    }
    let mut out = Packets::new();
    let mut teleport_id = 0;
    let mut rules = EntityRules::default();
    for e in case.header["setup"]["entities"]
        .as_array()
        .into_iter()
        .flatten()
    {
        rules.apply(e);
    }
    // Elytra cases (`setup.ext.glide`): the extended tick.
    let x = case.header["setup"].get("ext");
    let mut ext: Option<v1_12::PlayerExt> = x.map(|x| {
        let mut e = v1_12::PlayerExt::new();
        e.elytra = x.get("chest").and_then(Value::as_str) == Some("elytra")
            && x.get("chest_damage").map_or(0, i) < 431;
        e.fall_flying = x.get("fall_flying").and_then(Value::as_bool) == Some(true);
        e
    });
    // Riding cases (`setup.ext.ride`): the boat the player boards.
    let mut boat: Option<v1_12::Boat> = None;
    // The boat while the player is not in it (it ticks on in the world).
    let mut parked: Option<v1_12::Boat> = None;
    // The boat's passengers by the last set-passengers packet.
    let mut boat_list: Vec<i64> = Vec::new();
    // Or the minecart (entity 100) the player sits in.
    let mut cart: Option<v1_12::Minecart> = None;
    let spawn_of = |id: i64| {
        case.header["setup"]["entities"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|e| e["type"] == "spawn" && e["id"].as_i64() == Some(id))
            .cloned()
    };
    // Piston cases (`setup.ext.pistons`): moving blocks, the watched region's blocks.
    let watch: Option<Vec<i32>> = x
        .and_then(|x| x.get("pistons"))
        .map(|x| x["watch"].as_array().unwrap().iter().map(i).collect());
    let mut pistons = v1_12::Pistons::new();
    let mut edits = v1_12::Edits::new();
    let mut snapshot = watch.as_ref().map(|w| watch_snapshot(&world, w));
    // The client world's time (advanced after each tick, set by time packets).
    let mut world_time: i64 = 0;
    // Other entities' piston state carried between ticks: on the ground, in a web, budget.
    let mut piston_carry: std::collections::HashMap<i64, (bool, bool, v1_12::PistonCarry)> =
        std::collections::HashMap::new();
    // Shulkers' client state: attached face, peek, has an attached block, opening after and
    // before its tick.
    let mut shulkers: std::collections::HashMap<i64, (u8, u8, bool, f32, f32)> =
        std::collections::HashMap::new();
    let mut scratch_ext = v1_12::PlayerExt::default();
    // A rocket in the hand: `FireworkItem.use` never starts an item use.
    let rocket_hand = x.and_then(|x| x.get("hand")).and_then(Value::as_str) == Some("fireworks");
    for (k, rec) in case.ticks[1..].iter().enumerate() {
        let prev_rec = &case.ticks[k];
        let t = rec["t"].as_i64().unwrap();
        let input = &rec["input"];
        out.clear();
        let mut sent: Vec<Value> = Vec::new();
        if let Some(events) = input.get("events").and_then(Value::as_array) {
            for e in events {
                match e["type"].as_str().unwrap() {
                    "velocity" => p.apply_velocity_packet(i(&e["x"]), i(&e["y"]), i(&e["z"])),
                    "explosion" => {
                        let k = super::explosion_f32(e);
                        for (v, k) in p.vel.iter_mut().zip(k) {
                            *v += k;
                        }
                    }
                    "teleport" => {
                        let flags = e.get("flags").and_then(Value::as_u64).unwrap_or(0);
                        let rel = [0, 1, 2, 3, 4].map(|bit| flags & (1 << bit) != 0);
                        let reply = p.apply_teleport(
                            f3(&e["pos"]),
                            f32_of(&e["yaw"]),
                            f32_of(&e["pitch"]),
                            rel,
                        );
                        teleport_id += 1;
                        sent.push(json!({"name": "teleport_confirm", "teleport_id": teleport_id}));
                        sent.push(super::packet_json(&reply));
                    }
                    "abilities" => p.apply_abilities(Abilities {
                        invulnerable: b(&e["invulnerable"]),
                        flying: b(&e["flying"]),
                        allow_flying: b(&e["allow_flying"]),
                        creative: b(&e["creative"]),
                        fly_speed: f32_of(&e["fly_speed"]),
                        walk_speed: f32_of(&e["walk_speed"]),
                    }),
                    "effects" => p.effects = effects_of(&e["effects"]),
                    "speed_attribute" => {
                        let mods: Vec<(u128, f64, u8)> = e["modifiers"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|m| {
                                (
                                    uuid_of(m[0].as_str().unwrap()),
                                    f64_of(&m[1]),
                                    i(&m[2]) as u8,
                                )
                            })
                            .collect();
                        p.apply_speed_attribute(f64_of(&e["base"]), &mods);
                    }
                    // The server's moves of the minecart the player sits in.
                    "entity_move" if cart.is_some() && e["id"].as_i64() == Some(BOAT) => {
                        let yaw = (f32_of(&e["yaw"]) * 256.0 / 360.0).floor() as i32 as i8;
                        cart.as_mut()
                            .unwrap()
                            .server_teleport(f3(&e["pos"]), yaw, 0);
                    }
                    "entity_rel_move" if cart.is_some() && e["id"].as_i64() == Some(BOAT) => {
                        cart.as_mut().unwrap().server_update(
                            [i(&e["dx"]) as i16, i(&e["dy"]) as i16, i(&e["dz"]) as i16],
                            None,
                        );
                    }
                    // The server's moves of the boat (interpolated unless the player drives it).
                    "entity_move" | "entity_rel_move"
                        if e["id"].as_i64() == Some(BOAT)
                            && (boat.is_some() || parked.is_some()) =>
                    {
                        let bt = boat.as_mut().or(parked.as_mut()).unwrap();
                        let on_ground = e.get("on_ground").is_some_and(b);
                        if e["type"] == "entity_move" {
                            let yaw = (f32_of(&e["yaw"]) * 256.0 / 360.0).floor() as i32 as i8;
                            bt.server_teleport(f3(&e["pos"]), yaw, 0, on_ground);
                        } else {
                            bt.server_update(
                                [i(&e["dx"]) as i16, i(&e["dy"]) as i16, i(&e["dz"]) as i16],
                                None,
                                on_ground,
                            );
                        }
                    }
                    // `onGround` of the moved entity's client copy.
                    "entity_move" | "entity_rel_move" => {
                        let c = piston_carry.entry(e["id"].as_i64().unwrap()).or_insert((
                            false,
                            false,
                            Default::default(),
                        ));
                        c.0 = e.get("on_ground").is_some_and(b);
                    }
                    "spawn" | "remove_entity" => {}
                    "tab" | "team" => rules.apply(e),
                    "shared_flags" => {
                        let x = ext.as_mut().expect("shared flags need the extended tick");
                        let cur = x.shared_flags(&p);
                        let next = (cur & !(i(&e["clear"]) as u8)) | i(&e["set"]) as u8;
                        x.apply_shared_flags(&mut p, next);
                    }
                    "equip" => {
                        let x = ext.as_mut().expect("equipment needs the extended tick");
                        assert_eq!(e["slot"], "chest");
                        x.elytra = e.get("item").and_then(Value::as_str) == Some("elytra")
                            && i(&e["damage"]) < 431;
                    }
                    // The rocket entity comes with the tick records.
                    "firework" => {}
                    "ride" => {
                        let on = e["passengers"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|v| v.as_i64() == Some(1));
                        assert_eq!(e["vehicle"].as_i64(), Some(BOAT));
                        let sp = spawn_of(BOAT).expect("vehicle spawn");
                        if sp["entity"] == "minecart" {
                            if on && cart.is_none() {
                                let yaw = (f32_of(&sp["yaw"]) * 256.0 / 360.0).floor() as i32 as i8;
                                let yaw = (i32::from(yaw) * 360) as f32 / 256.0;
                                cart = Some(v1_12::Minecart::new(f3(&sp["pos"]), yaw, 0.0));
                            } else if !on {
                                cart = None;
                            }
                        } else {
                            let list = e["passengers"].as_array().unwrap();
                            boat_list = list.iter().filter_map(Value::as_i64).collect();
                            if on && boat.is_none() {
                                boat = Some(parked.take().unwrap_or_else(|| {
                                    // The spawn packet's position; the angle byte's yaw.
                                    let sp = spawn_of(BOAT).expect("boat spawn");
                                    let yaw =
                                        (f32_of(&sp["yaw"]) * 256.0 / 360.0).floor() as i32 as i8;
                                    let yaw = (i32::from(yaw) * 360) as f32 / 256.0;
                                    v1_12::Boat::new(f3(&sp["pos"]), yaw, 0.0)
                                }));
                            } else if !on && let Some(mut bt) = boat.take() {
                                bt.leave();
                                parked = Some(bt);
                            }
                            if let Some(bt) = boat.as_mut() {
                                let me = list.iter().position(|v| v.as_i64() == Some(1)).unwrap();
                                bt.set_seat(me, list.len());
                            }
                        }
                    }
                    "vehicle_move" => {
                        if let Some(bt) = boat.as_mut().filter(|b| b.controlled()) {
                            let reply = bt.server_move(
                                f3(&e["pos"]),
                                f32_of(&e["yaw"]),
                                f32_of(&e["pitch"]),
                            );
                            sent.push(packet_json(&reply));
                        }
                    }
                    "block_action" => {
                        let q = &e["pos"];
                        edits.clear();
                        pistons.block_event(
                            &world,
                            [i(&q[0]), i(&q[1]), i(&q[2])],
                            i(&e["block"]) as u8,
                            i(&e["action"]) as u8,
                            i(&e["data"]) as u8,
                            &mut edits,
                        );
                        for &([x, y, z], st) in &edits {
                            world.set_raw(x, y, z, st.raw());
                        }
                    }
                    "world_time" => world_time = e["time"].as_i64().unwrap(),
                    "block_change" => {
                        let q = &e["pos"];
                        let (x, y, z) = (i(&q[0]), i(&q[1]), i(&q[2]));
                        let old = ghast_physics::BlockView::block(&world, x, y, z);
                        let new = v1_12::BlockState::from_raw_vanilla(i(&e["raw"]) as u16);
                        world.set_raw(x, y, z, new.raw());
                        pistons.block_changed([x, y, z], old, new);
                    }
                    // A shulker's face, peek and attached block (boxes come with the records;
                    // its opening push needs the progress).
                    "shulker_data" => {
                        let s = shulkers
                            .entry(e["id"].as_i64().unwrap())
                            .or_insert((0, 0, false, 0.0, 0.0));
                        if e["face"].as_i64().unwrap() >= 0 {
                            s.0 = e["face"].as_i64().unwrap() as u8;
                        }
                        if e["peek"].as_i64().unwrap() >= 0 {
                            s.1 = e["peek"].as_i64().unwrap() as u8;
                        }
                        if e.get("attached").is_some() {
                            s.2 = true;
                        }
                    }
                    other => panic!("unknown event {other}"),
                }
            }
        }
        let (keys, using_item) = keys_of(input["keys"].as_str().unwrap());
        let using_item = using_item && !rocket_hand;
        let ti = TickInput {
            keys,
            yaw: f32_of(&input["yaw"]),
            pitch: f32_of(&input["pitch"]),
            using_item,
        };
        // Piston cases record the other entities as they were when their own ticks ended
        // (before the moving blocks pushed them): what their pushes on the player used.
        let mid_rec;
        let rec_ent = match rec.get("pistons").and_then(|x| x.get("entities_mid")) {
            Some(mid) => {
                let mut r = rec.clone();
                if let Some(list) = r.get_mut("entities").and_then(Value::as_array_mut) {
                    for e in list.iter_mut() {
                        if let Some(m) = mid.as_array().unwrap().iter().find(|m| m["id"] == e["id"])
                            && e.get("post").is_some()
                        {
                            e["post"] = m["post"].clone();
                            e["pos"] = m["pos"].clone();
                        }
                    }
                }
                mid_rec = r;
                &mid_rec
            }
            None => rec,
        };
        let mates: Vec<i64> = boat_list.iter().copied().filter(|&v| v != 1).collect();
        let ent = entity_inputs(
            rec_ent,
            &rules,
            boat.is_some() || cart.is_some(),
            &world,
            &mates,
            prev_rec,
        );
        // What the piston moves collide with: the solid entities after their ticks.
        let be_solid: Vec<ghast_physics::math::Aabb> = rec_ent["entities"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|e| {
                e.get("player").is_none()
                    && e.get("removed").is_none()
                    && e.get("post").is_some()
                    && v1_12::collides(e["type"].as_str().unwrap())
                    && (e["type"] == "boat" || e.get("alive").is_none_or(b))
            })
            .map(|e| aabb_of(&e["post"]))
            .collect();
        break_lily_pads(&mut world, &ent.boats_before);
        for pusher in &ent.before {
            if p.added_to_chunk {
                v1_12::push_by(&mut p, &world, pusher);
            }
        }
        if let Some(x) = &ext {
            for _ in 0..ent.rockets_before {
                let mut q = p;
                q.yaw = ti.yaw;
                q.pitch = ti.pitch;
                v1_12::rocket_boost(&mut q, x);
                p.vel = q.vel;
            }
        }
        match &mut ext {
            Some(x) if cart.is_some() => {
                let c = cart.as_mut().unwrap();
                v1_12::tick_minecart(&mut p, x, c, &ent.solid, &ti, &world, &mut out);
            }
            Some(x) if boat.is_some() => {
                let bt = boat.as_mut().unwrap();
                let still = v1_12::tick_boat(
                    &mut p,
                    x,
                    bt,
                    &ent.solid,
                    &ent.boat_solid,
                    &ti,
                    &world,
                    &mut out,
                );
                for &[x, y, z] in bt.broken_lily_pads() {
                    world.set_raw(x, y, z, 0);
                }
                if !still {
                    boat = None;
                }
            }
            Some(x) if parked.is_some() => {
                // The boat without the player ticks in the world too (it does not touch the
                // player's state here).
                let bt = parked.as_mut().unwrap();
                bt.tick_unridden(&world);
                for &[x, y, z] in bt.broken_lily_pads() {
                    world.set_raw(x, y, z, 0);
                }
                v1_12::tick_ext(
                    &mut p,
                    x,
                    &ti,
                    &world,
                    &v1_12::Options::default(),
                    &ent.solid,
                    &mut out,
                );
            }
            Some(x) if watch.is_some() => {
                v1_12::tick_player_among_pistons(
                    &mut p,
                    x,
                    &ti,
                    &world,
                    &v1_12::Options::default(),
                    &ent.solid,
                    &pistons,
                    &mut out,
                );
            }
            Some(x) => v1_12::tick_ext(
                &mut p,
                x,
                &ti,
                &world,
                &v1_12::Options::default(),
                &ent.solid,
                &mut out,
            ),
            None => v1_12::tick_in(
                &mut p,
                &ti,
                &world,
                &v1_12::Options::default(),
                &ent.solid,
                &mut out,
            ),
        }
        // The other entities tick after the player and push it (only once it is in a chunk's
        // entity list); attached rockets boost it.
        for k in &ent.after_order {
            match k {
                Some(k) => {
                    if p.added_to_chunk {
                        v1_12::push_by(&mut p, &world, &ent.after[*k]);
                    }
                }
                None => v1_12::rocket_boost(
                    &mut p,
                    ext.as_ref().expect("rockets need the extended tick"),
                ),
            }
        }
        // Shulkers (after the player): the opening moves towards the peek; an opening shell
        // moves the player in its new box.
        if !shulkers.is_empty()
            && let Some(list) = rec.get("entities").and_then(Value::as_array)
        {
            for e in list {
                let (Some(id), Some(post)) = (e["id"].as_i64(), e.get("post")) else {
                    continue;
                };
                let Some(s) = shulkers.get_mut(&id) else {
                    continue;
                };
                let g = f32::from(s.1) * 0.01;
                s.4 = s.3;
                if s.3 > g {
                    s.3 = (s.3 - 0.05).max(g).min(1.0);
                } else if s.3 < g {
                    s.3 = (s.3 + 0.05).max(0.0).min(g);
                }
                if s.2 && p.added_to_chunk {
                    let x = ext.as_mut().unwrap_or(&mut scratch_ext);
                    v1_12::push_by_opening_shulker(
                        &mut p,
                        x,
                        &ent.solid,
                        &world,
                        &pistons,
                        &aabb_of(post),
                        s.0,
                        s.3,
                        s.4,
                    );
                }
            }
        }
        break_lily_pads(&mut world, &ent.boats_after);
        // The moving blocks tick after every entity and push the other entities too; the
        // player's piston moves collide with the solid entities as they are then.
        if watch.is_some() {
            edits.clear();
            let x = ext.as_mut().expect("piston cases run the extended tick");
            let mid = rec
                .get("pistons")
                .and_then(|x| x.get("entities_mid"))
                .and_then(Value::as_array);
            match mid {
                None => pistons
                    .tick_after_entities(&mut p, x, &world, &be_solid, world_time, &mut edits),
                Some(mid) => {
                    let query: Vec<i64> = rec["pistons"]["query"]
                        .as_array()
                        .map(|q| q.iter().map(|v| v.as_i64().unwrap()).collect())
                        .unwrap_or_default();
                    // (query place, id, entity)
                    let mut others: Vec<(usize, i64, v1_12::PistonEntity)> = Vec::new();
                    for m in mid {
                        let id = m["id"].as_i64().unwrap();
                        let Some(e) = rec["entities"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .find(|e| e["id"].as_i64() == Some(id))
                        else {
                            continue;
                        };
                        let Some(q) = query.iter().position(|&v| v == id) else {
                            continue;
                        };
                        let name = e["type"].as_str().unwrap();
                        let living = !matches!(name, "boat" | "item" | "minecart");
                        let alive = e.get("removed").is_none() && e.get("alive").is_none_or(b);
                        let pos = f3(&m["pos"]);
                        let bb = aabb_of(&m["post"]);
                        let carry =
                            piston_carry
                                .entry(id)
                                .or_insert((false, false, Default::default()));
                        let pe = v1_12::PistonEntity {
                            bb,
                            pos,
                            on_ground: carry.0,
                            // A boat's own tick: its cobweb contacts.
                            in_web: carry.1
                                || (name == "boat" && v1_12::boat_tick_in_web(&world, &bb)),
                            step_height: v1_12::step_height(name, living),
                            moved: m["piston"] == 0,
                            collidable: v1_12::collides(name) && (name == "boat" || alive),
                            pushable: v1_12::blocks_boat(
                                name,
                                living,
                                alive,
                                v1_12::entity_climbing(&world, pos, bb.min_y),
                                false,
                            ),
                            hits_pushable: v1_12::hits_pushable(name),
                            section: m
                                .get("section")
                                .map_or([0; 3], |v| [i(&v[0]), i(&v[1]), i(&v[2])]),
                            carry: carry.2,
                        };
                        // The client's own state of the entity, as the oracle saw it.
                        let what = [
                            ("on_ground", Value::Bool(pe.on_ground)),
                            ("in_web", Value::Bool(pe.in_web)),
                            ("step", jf32(pe.step_height)),
                            ("collidable", Value::Bool(pe.collidable)),
                            ("pushable", Value::Bool(pe.pushable)),
                        ];
                        for (k, got) in what {
                            let same = match (&m[k], &got) {
                                (Value::Array(a), Value::Array(c)) => a.get(1) == c.get(1),
                                (a, c) => a == c,
                            };
                            if !same {
                                return Err(mm(
                                    t,
                                    (
                                        format!("entities_mid {id} {name} {k}"),
                                        m[k].to_string(),
                                        got.to_string(),
                                    ),
                                ));
                            }
                        }
                        others.push((q, id, pe));
                    }
                    others.sort_by_key(|c| c.0);
                    let rank = query
                        .iter()
                        .position(|&v| v == 1)
                        .map_or(others.len(), |at| {
                            others.iter().filter(|c| c.0 < at).count()
                        });
                    let ids: Vec<i64> = others.iter().map(|c| c.1).collect();
                    let mut list: Vec<v1_12::PistonEntity> =
                        others.into_iter().map(|c| c.2).collect();
                    let filed = p.pos;
                    // The solid entities are among the others.
                    pistons.tick_after_entities_among(
                        &mut p,
                        x,
                        &world,
                        &[],
                        &mut list,
                        v1_12::PlayerPlace {
                            rank,
                            section: rec["pistons"].get("player_section").map_or(
                                [
                                    ghast_physics::math::floor(filed[0]) >> 4,
                                    (ghast_physics::math::floor(filed[1]) >> 4).clamp(0, 15),
                                    ghast_physics::math::floor(filed[2]) >> 4,
                                ],
                                |v| [i(&v[0]), i(&v[1]), i(&v[2])],
                            ),
                        },
                        world_time,
                        &mut edits,
                    );
                    for (id, o) in ids.iter().zip(&list) {
                        piston_carry.insert(*id, (o.on_ground, o.in_web, o.carry));
                        let want = rec["entities"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .find(|e| e["id"].as_i64() == Some(*id));
                        if let Some(w) = want.filter(|w| w.get("post").is_some()) {
                            let got = json!([
                                jf64(o.bb.min_x),
                                jf64(o.bb.min_y),
                                jf64(o.bb.min_z),
                                jf64(o.bb.max_x),
                                jf64(o.bb.max_y),
                                jf64(o.bb.max_z)
                            ]);
                            if let Some(d) = diff(&format!("entity {id} post"), &w["post"], &got) {
                                return Err(mm(t, d));
                            }
                            let got = json!([jf64(o.pos[0]), jf64(o.pos[1]), jf64(o.pos[2])]);
                            if let Some(d) = diff(&format!("entity {id} pos"), &w["pos"], &got) {
                                return Err(mm(t, d));
                            }
                        }
                    }
                }
            }
            for &([x, y, z], st) in &edits {
                world.set_raw(x, y, z, st.raw());
            }
        }
        world_time += 1;
        sent.extend(out.as_slice().iter().map(packet_json));
        if let Some(from) = std::env::var("GHAST_DEBUG_FROM")
            .ok()
            .and_then(|s| s.parse::<i64>().ok())
            && t >= from
        {
            let s = &rec["state"];
            eprintln!(
                "t{t} ours pos {:?} vel {:?} og {} hc {} h {} bb {:?}\n    vanilla pos {:?} vel {:?} h {:?} bb {:?}",
                p.pos,
                p.vel,
                p.on_ground,
                p.horizontal_collision,
                p.height,
                p.bb,
                f3(&s["pos"]),
                f3(&s["vel"]),
                f32_of(&s["height"]),
                s["bb"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(f64_of)
                    .collect::<Vec<_>>()
            );
        }
        if let Some(d) = diff("state", &rec["state"], &state_json(&p, &world, using_item)) {
            return Err(mm(t, d));
        }
        if let (Some(want), Some(w)) = (rec.get("pistons"), watch.as_ref()) {
            let moving: Vec<Value> = pistons
                .iter()
                .map(|m| {
                    json!({
                        "pos": m.pos,
                        "pushed": m.pushed.raw(),
                        "facing": m.facing,
                        "extending": m.extending,
                        "source": m.source,
                        "progress": jf32(m.progress),
                        "last_progress": jf32(m.last_progress),
                    })
                })
                .collect();
            let now = watch_snapshot(&world, w);
            let prev = snapshot.replace(now.clone()).unwrap();
            let mut changes = Vec::new();
            let mut k = 0;
            for x in w[0]..=w[3] {
                for y in w[1]..=w[4] {
                    for z in w[2]..=w[5] {
                        if now[k] != prev[k] {
                            changes.push(json!([x, y, z, now[k]]));
                        }
                        k += 1;
                    }
                }
            }
            let mut got = json!({"moving": moving, "changes": changes});
            let sorted;
            let want = if let Some(l) = want.get("lids") {
                // Compared by position: vanilla ticks the block entities in the client world's
                // list order (chunk data order), the model in event order.
                let mut want_lids = l.as_array().unwrap().clone();
                want_lids.sort_by_key(|l| l["pos"].to_string());
                let mut lids: Vec<_> = pistons.lids().collect();
                lids.sort_by_key(|l| json!(l.pos).to_string());
                got["lids"] = lids
                    .into_iter()
                    .map(|l| {
                        json!({
                            "pos": l.pos,
                            "stage": l.stage,
                            "progress": jf32(l.progress),
                            "last_progress": jf32(l.last_progress),
                        })
                    })
                    .collect();
                let mut w = want.clone();
                w["lids"] = Value::Array(want_lids);
                sorted = w;
                &sorted
            } else {
                want
            };
            // The entity snapshot is replay input, not a result.
            for k in ["query", "player_section"] {
                if let Some(m) = want.get(k) {
                    got[k] = m.clone();
                }
            }
            if let Some(m) = want.get("entities_mid") {
                got["entities_mid"] = m.clone();
            }
            if let Some(d) = diff("pistons", want, &got) {
                if std::env::var_os("GHAST_DEBUG_PISTONS").is_some() {
                    eprintln!("ours {got}\nwant {want}");
                }
                return Err(mm(t, d));
            }
        }
        if let (Some(want), Some(c)) = (rec.get("vehicle"), &cart) {
            let got = json!({
                "pos": [jf64(c.pos[0]), jf64(c.pos[1]), jf64(c.pos[2])],
                "yaw": jf32(c.yaw),
                "pitch": jf32(c.pitch),
                "lerp_steps": c.interpolation_steps(),
            });
            let want = json!({
                "pos": want["pos"], "yaw": want["yaw"], "pitch": want["pitch"],
                "lerp_steps": want["lerp_steps"],
            });
            if let Some(d) = diff("vehicle", &want, &got) {
                return Err(mm(t, d));
            }
        }
        if let (Some(want), Some(bt)) = (rec.get("vehicle"), &boat) {
            let got = json!({
                "pos": [jf64(bt.pos[0]), jf64(bt.pos[1]), jf64(bt.pos[2])],
                "vel": [jf64(bt.vel[0]), jf64(bt.vel[1]), jf64(bt.vel[2])],
                "yaw": jf32(bt.yaw),
                "input": bt.input(),
                "paddle": bt.paddles(),
            });
            let want = json!({
                "pos": want["pos"], "vel": want["vel"], "yaw": want["yaw"],
                "input": want["input"], "paddle": want["paddle"],
            });
            if let Some(d) = diff("vehicle", &want, &got) {
                return Err(mm(t, d));
            }
        }
        if let (Some(want), Some(x)) = (rec.get("ext"), &ext) {
            let got = json!({
                "fall_flying": x.fall_flying,
                "shared_flags": i(&want["shared_flags"]) as u8 & !0x88 | x.shared_flags(&p),
            });
            if let Some(d) = diff("ext", want, &got) {
                return Err(mm(t, d));
            }
        }
        let expected: Vec<Value> = rec["packets"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| PACKETS.contains(&p["name"].as_str().unwrap_or("")))
            .cloned()
            .collect();
        if let Some(d) = diff("packets", &Value::Array(expected), &Value::Array(sent)) {
            return Err(mm(t, d));
        }
    }
    Ok(case.ticks.len() - 1)
}

/// Replays every case of a file.
/// Raw states of the watched region in the oracle's order (x, then y, then z).
fn watch_snapshot(world: &v1_12::MemoryWorld, w: &[i32]) -> Vec<u16> {
    let mut v = Vec::new();
    for x in w[0]..=w[3] {
        for y in w[1]..=w[4] {
            for z in w[2]..=w[5] {
                v.push(ghast_physics::BlockView::block(world, x, y, z).raw());
            }
        }
    }
    v
}

pub fn replay_file(path: &std::path::Path) -> Summary {
    let mut s = Summary::default();
    for case in cases(path) {
        s.cases += 1;
        match replay(&case) {
            Ok(n) => s.ticks += n,
            Err(m) => s.failures.push(m),
        }
    }
    s
}
