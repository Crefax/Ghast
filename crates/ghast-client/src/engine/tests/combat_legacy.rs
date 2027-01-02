//! Engine replays of the legacy attack and item-use goldens (`tests/golden/<version>/attacks.jsonl.gz`,
//! `item_use.jsonl.gz`, oracle `Combat`): the mouse buttons went through the real client's key
//! handling and crosshair; every server packet (spawns and moves of other entities, our slots,
//! health, flags, velocity, status) is a recorded wire packet. Here the same packets pass the
//! client's packet filter into the sim, the inventory and the engine (as `Client` routes them),
//! the attack / use keys are the behaviour's mouse buttons, and every packet the engine sends,
//! encoded by the version's wire layer, must equal what the real client sent (id and bytes), and
//! the player's velocity after every tick must be the same bits.

use super::tests::opts;
use super::*;
use crate::common::JoinGame;
use crate::interest::Interests;
use crate::version::ClientVersion;
use ghast_protocol::RawPacket;
use ghast_protocol::frame::{FrameDecoder, FrameEncoder};
use ghast_protocol::packet::PacketFilter;
use serde_json::Value;
use std::io::BufRead;

fn f64v(v: &Value) -> f64 {
    f64::from_bits(u64::from_str_radix(v[1].as_str().unwrap(), 16).unwrap())
}

fn f32v(v: &Value) -> f32 {
    f32::from_bits(u32::from_str_radix(v[1].as_str().unwrap(), 16).unwrap())
}

fn unhex(s: &str) -> bytes::Bytes {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect::<Vec<u8>>()
        .into()
}

fn hex(b: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        let _ = write!(s, "{x:02x}");
    }
    s
}

/// The packets of a tick as the version's wire layer writes them: (id, body hex).
fn wire_of<V: ClientVersion>(out: &[Outbound], wire: &mut V::Wire) -> Vec<(i64, String)> {
    let mut enc = FrameEncoder::new();
    for o in out {
        V::write_play(&mut enc, o, wire).unwrap();
    }
    let bytes = enc.take();
    let mut dec = FrameDecoder::new();
    dec.push(&bytes);
    let mut v = Vec::new();
    while let Some(p) = dec.next_packet().unwrap() {
        v.push((i64::from(p.id), hex(&p.body)));
    }
    v
}

fn wire_want(rec: &Value) -> Vec<(i64, String)> {
    rec["wire"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p[0].as_i64().unwrap(), p[1].as_str().unwrap().to_owned()))
        .collect()
}

/// The behaviour of a replay tick: the movement keys, the mouse buttons, a hotbar key, the
/// queued left presses (`clicks` events: [`TickContext::press`]).
struct Hands {
    controls: Controls,
    buttons: Buttons,
    hotbar: Option<u8>,
    presses: u8,
    /// Click the crosshair's block with [`TickContext::place`].
    place: bool,
}

impl Behavior for Hands {
    fn name(&self) -> &str {
        "combat-replay"
    }
    fn tick(&mut self, ctx: &mut TickContext<'_>) {
        if let Some(s) = self.hotbar.take() {
            ctx.select_slot(s);
        }
        ctx.set_controls(self.controls);
        ctx.set_buttons(self.buttons);
        if self.place {
            let t = ctx.target().expect("a block under the crosshair");
            assert!(ctx.place(t.pos, t.face, t.hit));
        }
        for _ in 0..self.presses {
            assert!(ctx.press(crate::hands::Button::Left));
        }
    }
}

/// A server packet through the client's route: dropped unless the packet filter of a client
/// with entity tracking lets it in, then the sim, the inventory and the engine.
fn feed<V: ClientVersion, S: Sim>(
    e: &mut Engine<S>,
    filter: &PacketFilter,
    wire: &mut V::Wire,
    raw: &RawPacket,
) {
    if !filter.contains(raw.id) {
        return;
    }
    e.sim.world_packet(raw).unwrap();
    if let Some(o) = V::inventory_packet(e.inventory_mut(), raw).unwrap() {
        e.outbound().push(Outbound::Inventory(o));
    }
    if let Some(p) = V::decode_play(raw, wire).unwrap() {
        e.handle(p);
    }
}

/// The packet filter `Client` sets for `Interests::ENTITY_TRACKING` (with
/// `Interests::ENTITIES` too when `metadata`: the entity data is tracked).
fn filter_of<V: ClientVersion, S: Sim>(e: &mut Engine<S>, metadata: bool) -> PacketFilter {
    let interests = if metadata {
        Interests::ENTITY_TRACKING | Interests::ENTITIES
    } else {
        Interests::ENTITY_TRACKING
    };
    // GHAST_COMBAT_UNTRACKED=1: the client without entity tracking (the other entities'
    // records are then not compared; only meaningful for cases without attacks on them).
    let tracked = std::env::var_os("GHAST_COMBAT_UNTRACKED").is_none();
    e.sim
        .set_entities(crate::client::entity_config(interests, V::GAME.caps()).filter(|_| tracked));
    // The replay starts the tracker after its join packet, before any entity spawns.
    e.sim.test_tracker_from_join();
    let mut filter = V::play_filter(interests);
    for id in e.sim.entity_packet_ids() {
        filter.insert(id);
    }
    if LATE_TRACKER.get() {
        // Started again after the setup packets (`replay`).
        e.sim.set_entities(None);
    }
    for id in e.sim.world_packet_ids() {
        filter.insert(id);
    }
    for &id in V::inventory_packet_ids(e.inventory_mut()) {
        filter.insert(id);
    }
    filter
}

fn game_mode(setup: &Value) -> GameMode {
    match setup["game_mode"].as_str().unwrap() {
        "spectator" => GameMode::Spectator,
        "creative" => GameMode::Creative,
        "adventure" => GameMode::Adventure,
        _ => GameMode::Survival,
    }
}

/// The abilities the server sends with a game mode (`GameMode.setAbilities` on its side).
fn abilities(mode: GameMode) -> crate::common::Abilities {
    let flags = match mode {
        GameMode::Creative => 0x01 | 0x04 | 0x08,
        GameMode::Spectator => 0x01 | 0x02 | 0x04,
        _ => 0,
    };
    crate::common::Abilities {
        flags,
        flying_speed: 0.05,
        walking_speed: 0.1,
    }
}

/// What a replay counted.
#[derive(Default, Debug)]
struct Summary {
    cases: usize,
    ticks: usize,
    packets: usize,
    failed: Vec<String>,
    /// Cases ended where the engine flagged a piston case it does not model
    /// (`piston_uncertain`): (case, tick).
    flagged: Vec<(String, usize)>,
}

/// The packet ids of a version's block action and block change (the piston events of the
/// oracle's `Pistons` part).
#[derive(Clone, Copy)]
struct PistonIds {
    action: i32,
    change: i32,
    /// 1.12.2: the world-time packet (the oracle's `world_time` events).
    time: Option<i32>,
}

/// The block-action / block-change packet of an oracle piston event (1.8 / 1.12 layout).
fn piston_packet(ev: &Value, ids: PistonIds) -> RawPacket {
    fn varint(b: &mut Vec<u8>, v: i32) {
        let mut u = v as u32;
        loop {
            let x = (u & 0x7f) as u8;
            u >>= 7;
            if u == 0 {
                b.push(x);
                return;
            }
            b.push(x | 0x80);
        }
    }
    let mut b = Vec::new();
    let p = &ev["pos"];
    let c = |k: usize| p[k].as_i64().unwrap();
    let v = ((c(0) & 0x3FF_FFFF) << 38) | ((c(1) & 0xFFF) << 26) | (c(2) & 0x3FF_FFFF);
    b.extend_from_slice(&v.to_be_bytes());
    let n = |k: &str| ev[k].as_i64().unwrap() as i32;
    let id = if ev["type"] == "block_action" {
        b.push(n("action") as u8);
        b.push(n("data") as u8);
        varint(&mut b, n("block"));
        ids.action
    } else {
        varint(&mut b, n("raw"));
        ids.change
    };
    RawPacket::new(id, bytes::Bytes::from(b))
}

thread_local! {
    /// The replay starts entity tracking only after the case's setup packets (its spawns):
    /// a tracker started mid-session, which has not seen those entities.
    static LATE_TRACKER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Each tick's look arrives as the behaviour's aim (the turn of the tick) instead of being
    /// set before the key handling: the key handling must pick with the look the turn reaches,
    /// as vanilla's picks with the look the frames turned to before the tick.
    static AIM_LOOKS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The standing player's right clicks are the behaviour's [`TickContext::place`] calls
    /// instead of the right button (`_still_` cases: the sent pose is the client's own).
    static PLACE_CALLS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Sets this tick's look as the golden's input names it: forced before the key handling, or
/// as the tick's turn ([`AIM_LOOKS`]).
fn set_look<S: Sim>(e: &mut Engine<S>, look: (f32, f32), aim: bool) {
    if aim {
        e.core.force_look(look);
        e.core.test.aim = true;
        e.core.aimed = true;
    } else {
        e.core.force_look(look);
    }
}

/// Runs `f` with [`AIM_LOOKS`] on.
fn with_aims<T>(f: impl FnOnce() -> T) -> T {
    AIM_LOOKS.set(true);
    let r = f();
    AIM_LOOKS.set(false);
    r
}

/// Replays one version's file: `setup` builds the engine (join, world, player) from the case
/// header and its tick 0 record; `vel` reads the player's velocity.
fn replay<V: ClientVersion, S: Sim>(
    path: &std::path::Path,
    mut setup: impl FnMut(&Value, &Value) -> Engine<S>,
    vel: impl Fn(&Engine<S>) -> [f64; 3],
    mut wire: V::Wire,
    pistons: Option<PistonIds>,
) -> Summary
where
    V::Wire: Clone,
{
    let f = std::fs::File::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut lines = std::io::BufReader::new(flate2::read::GzDecoder::new(f))
        .lines()
        .map(|l| serde_json::from_str::<Value>(&l.unwrap()).unwrap())
        .peekable();
    let mut sum = Summary::default();
    let fresh = wire.clone();
    // GHAST_COMBAT_CASE=<name>: only that case, every tick printed.
    let only = std::env::var("GHAST_COMBAT_CASE").ok();
    while let Some(sc) = lines.next() {
        let name = sc["name"].as_str().unwrap().to_owned();
        let mut ticks = Vec::new();
        while let Some(t) = lines.next_if(|l| l["type"] == "tick") {
            ticks.push(t);
        }
        if only.as_ref().is_some_and(|o| *o != name) {
            continue;
        }
        sum.cases += 1;
        wire = fresh.clone();
        let mut e = setup(&sc, &ticks[0]);
        // Mobs in a state other than fresh: their outcome needs the entity data.
        let state = ["_sheared", "_red", "_baby", "_saddled", "_tamed"]
            .iter()
            .any(|k| name.starts_with("mob_") && name.ends_with(k))
            // A shulker's attached block.
            || name.contains("_shulker_")
            // A bobber's hooked entity (the pull of entity status 31 reads it).
            || name.starts_with("pull_")
            // An age change resizes the mob.
            || name.starts_with("age_")
            // A horse's click reads its flags, type and age.
            || name.starts_with("mob_horse");
        let filter = filter_of::<V, S>(&mut e, state);
        let mode = game_mode(&sc["setup"]);
        if mode != GameMode::Survival {
            e.handle(Inbound::Abilities(abilities(mode)));
        }
        for p in sc["setup"]["ext"]["packets"].as_array().unwrap() {
            let raw = RawPacket::new(p[0].as_i64().unwrap() as i32, unhex(p[1].as_str().unwrap()));
            feed::<V, S>(&mut e, &filter, &mut wire, &raw);
        }
        if LATE_TRACKER.get() {
            e.sim.set_entities(crate::client::entity_config(
                Interests::ENTITY_TRACKING | Interests::ENTITIES,
                V::GAME.caps(),
            ));
        }
        e.core.ready = true;
        e.outbound().clear();
        let calls = PLACE_CALLS.get() && name.contains("_still_");
        let mut used = false;
        let t0 = Instant::now();
        for (k, rec) in ticks.iter().enumerate().skip(1) {
            let input = &rec["input"];
            let (mut hotbar, mut presses) = (None, 0);
            for ev in input["events"].as_array().into_iter().flatten() {
                match ev["type"].as_str().unwrap() {
                    "wire" => {
                        let raw = RawPacket::new(
                            ev["id"].as_i64().unwrap() as i32,
                            unhex(ev["hex"].as_str().unwrap()),
                        );
                        feed::<V, S>(&mut e, &filter, &mut wire, &raw);
                    }
                    "hotbar" => hotbar = Some(ev["slot"].as_u64().unwrap() as u8),
                    "clicks" => presses = ev["n"].as_u64().unwrap() as u8,
                    "block_action" | "block_change" if pistons.is_some() => {
                        let raw = piston_packet(ev, pistons.unwrap());
                        feed::<V, S>(&mut e, &filter, &mut wire, &raw);
                    }
                    "world_time" if pistons.is_some_and(|p| p.time.is_some()) => {
                        let t = ev["time"].as_i64().unwrap();
                        let mut b = t.to_be_bytes().to_vec();
                        b.extend_from_slice(&t.to_be_bytes());
                        let raw = RawPacket::new(pistons.unwrap().time.unwrap(), b.into());
                        feed::<V, S>(&mut e, &filter, &mut wire, &raw);
                    }
                    other => panic!("{name}: event {other}"),
                }
            }
            let keys = input["keys"].as_str().unwrap();
            let has = |k: &str| keys.split(',').any(|n| n == k);
            let place = calls && has("use") && !used;
            used = has("use");
            let mut b = Hands {
                controls: Controls {
                    forward: has("forward"),
                    back: has("back"),
                    left: has("left"),
                    right: has("right"),
                    jump: has("jump"),
                    sneak: has("sneak"),
                    sprint: has("sprint"),
                },
                buttons: Buttons {
                    left: has("attack"),
                    right: has("use") && !calls,
                },
                hotbar,
                presses,
                place,
            };
            let look = (f32v(&input["yaw"]), f32v(&input["pitch"]));
            set_look(&mut e, look, AIM_LOOKS.get());
            e.note_inbound(t0);
            e.tick(&mut b, t0);
            if e.sim.piston_uncertain() {
                // A case the model does not cover: the engine says so; the case ends here.
                sum.flagged.push((name.clone(), k));
                break;
            }
            let out = std::mem::take(e.outbound());
            let got = wire_of::<V>(&out, &mut wire);
            let want = wire_want(rec);
            if only.is_some() {
                eprintln!(
                    "t{k} keys {keys} ours {out:?}\n    got {got:?}\n   want {want:?}\n   swing {} speed {} using {} food {} vel {:?} oracle {}",
                    e.core.hands.ticks_since_swing,
                    e.core.attack.speed,
                    e.core.hands.using_item(),
                    e.core.health.food,
                    vel(&e),
                    rec["combat"]
                );
            }
            if got != want {
                sum.failed.push(format!(
                    "{name} tick {k}: packets {got:?} want {want:?} (ours {out:?}; oracle {})",
                    rec["combat"]
                ));
                break;
            }
            let v = vel(&e);
            let want_v: Vec<u64> = (0..3)
                .map(|i| f64v(&rec["state"]["vel"][i]).to_bits())
                .collect();
            if v.iter().map(|x| x.to_bits()).collect::<Vec<_>>() != want_v {
                sum.failed.push(format!(
                    "{name} tick {k}: velocity {v:?} want {:?}",
                    want_v
                        .iter()
                        .map(|b| f64::from_bits(*b))
                        .collect::<Vec<_>>()
                ));
                break;
            }
            // The stacks in the hands (the client's own changes at a finish, before the server's
            // slot updates).
            // The oracle's damage: 1.8 / 1.12 the metadata, 1.16.5 the `Damage` tag.
            let inv_version = e.core.inv.version();
            let mine = |st: Option<&ghast_inventory::Stack>| {
                st.map(|st| {
                    let damage = if inv_version == ghast_inventory::Version::V1_16_5 {
                        i64::from(st.damage_value(inv_version))
                    } else {
                        i64::from(st.damage())
                    };
                    (i64::from(st.id()), i64::from(st.count()), damage)
                })
            };
            let theirs = |v: &Value| {
                v.as_array().map(|a| {
                    (
                        a[0].as_i64().unwrap(),
                        a[1].as_i64().unwrap(),
                        a[2].as_i64().unwrap(),
                    )
                })
            };
            let hands = (mine(e.core.inv.held()), mine(e.core.inv.offhand()));
            let want_hands = (
                theirs(&rec["combat"]["held"]),
                theirs(&rec["combat"]["off"]),
            );
            if rec["combat"].is_object() && hands != want_hands {
                sum.failed.push(format!(
                    "{name} tick {k}: hands {hands:?} want {want_hands:?}"
                ));
                break;
            }
            // The respawn cases: the health and absorption a behaviour is told, the pose's eyes. (The
            // air is not compared: ours is the server's word, vanilla's client counts its own.)
            let own = &rec["combat"]["self"];
            if own.is_object() {
                let h = &e.core.health;
                let got = (h.health, h.absorption, e.core.shown.max_health);
                let want = (
                    f32v(&own["health"]),
                    f32v(&own["absorption"]),
                    f32v(&own["max_health"]),
                );
                let eyes = rec["state"]["eye_height"].as_array().and_then(|_| {
                    let want = f64::from(f32v(&rec["state"]["eye_height"]));
                    let got = e.sim.eye_height()?;
                    (got != want).then_some((got, want))
                });
                if got != want || eyes.is_some() {
                    sum.failed.push(format!(
                        "{name} tick {k}: health, absorption, maximum {got:?} want {want:?}; eyes {eyes:?}"
                    ));
                    break;
                }
            }
            // Every other entity's drawn position after the tick (what the next pick reads).
            if let Some(d) = entities_differ(&e, rec) {
                sum.failed.push(format!("{name} tick {k}: {d}"));
                break;
            }
            // With pistons: every other entity's box, ground and web state, and its section.
            if let Some(d) = piston_others_differ(&e, rec) {
                sum.failed.push(format!("{name} tick {k}: {d}"));
                break;
            }
            sum.packets += want.len();
            sum.ticks += 1;
        }
    }
    sum
}

/// A fishing bobber (1.12.2 object 90, 1.16.5 `fishing_bobber`).
fn fishing_bobber(ty: ghast_entity::EntityType) -> bool {
    match ty {
        ghast_entity::EntityType::LegacyObject(90) => true,
        ghast_entity::EntityType::Registry(_) => {
            ghast_entity::v1_16_5::info(ty).is_some_and(|i| i.name == "fishing_bobber")
        }
        _ => false,
    }
}

/// The first entity whose drawn position differs from the oracle's (removed ones skipped).
fn entities_differ<S: Sim>(e: &Engine<S>, rec: &Value) -> Option<String> {
    let list = rec["combat"]["entities"].as_array()?;
    // Not tracked (GHAST_COMBAT_UNTRACKED) or tracked late: nothing to compare.
    if LATE_TRACKER.get() {
        return None;
    }
    let view = Some(e.sim.entities()?);
    for x in list {
        if x[4].as_bool() == Some(true) {
            continue;
        }
        let id = x[0].as_i64().unwrap() as i32;
        let want = [f64v(&x[1]), f64v(&x[2]), f64v(&x[3])];
        match view.and_then(|v| v.get(id)) {
            // A fishing bobber's client copy follows what it hooked on its own client tick
            // (the non-living entity physics, not on here): its drawn position is the server's.
            Some(en) if fishing_bobber(en.entity_type()) => {}
            Some(en) => {
                let got = en.drawn_position();
                if got.map(f64::to_bits) != want.map(f64::to_bits) {
                    return Some(format!(
                        "entity {id} ({:?}) drawn at {got:?} want {want:?}",
                        en.entity_type()
                    ));
                }
            }
            None => return Some(format!("entity {id} not tracked (want {want:?})")),
        }
    }
    None
}

/// The first entity whose client copy (drawn box, ground and web state, filed section) differs
/// from the oracle's `pistons.others` record.
fn piston_others_differ<S: Sim>(e: &Engine<S>, rec: &Value) -> Option<String> {
    let list = rec["pistons"]["others"].as_array()?;
    if LATE_TRACKER.get() {
        return None;
    }
    let view = e.sim.entities()?;
    for x in list {
        let id = x[0].as_i64().unwrap() as i32;
        let want: Vec<u64> = (1..7).map(|k| f64v(&x[k]).to_bits()).collect();
        let Some(en) = view.get(id) else {
            return Some(format!("entity {id} not tracked"));
        };
        // The vehicle the player rides: its client copy is the ride's (the vehicle replays
        // compare it), not the tracker's.
        if en.passengers().contains(&1) {
            continue;
        }
        // Items, orbs and projectiles: the view does not follow their client copies (their drawn
        // state is the server's).
        if matches!(
            en.entity_type(),
            ghast_entity::EntityType::ExperienceOrb
                | ghast_entity::EntityType::LegacyObject(
                    2 | 60 | 61 | 62 | 64 | 65 | 66 | 72 | 73 | 75 | 76 | 90
                )
        ) {
            continue;
        }
        let got: Vec<u64> = en
            .drawn_bounding_box()
            .map(|b| b.iter().map(|v| v.to_bits()).collect())
            .unwrap_or_default();
        let state = (en.drawn_on_ground(), en.drawn_in_web());
        let want_state = (x[7].as_bool().unwrap(), x[8].as_bool().unwrap());
        let section = en.search_order().map(|o| [o.0, o.2, o.1]);
        let want_section = [
            x[9].as_i64().unwrap() as i32,
            x[10].as_i64().unwrap() as i32,
            x[11].as_i64().unwrap() as i32,
        ];
        if got != want || state != want_state || section.is_some_and(|s| s != want_section) {
            let f = |v: &[u64]| v.iter().map(|b| f64::from_bits(*b)).collect::<Vec<_>>();
            return Some(format!(
                "entity {id} ({:?}) box {:?} ground/web {state:?} section {section:?}, want {:?} {want_state:?} {want_section:?}",
                en.entity_type(),
                f(&got),
                f(&want)
            ));
        }
    }
    None
}

fn golden(version: &str, file: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/golden")
        .join(version)
        .join(file)
}

fn check(what: &str, s: &Summary, min_cases: usize) {
    eprintln!(
        "{what}: {} cases, {} ticks, {} packets identical, {} cases differ, {} flagged",
        s.cases,
        s.ticks,
        s.packets,
        s.failed.len(),
        s.flagged.len()
    );
    // Cases end where the engine flags them (`piston_uncertain`): listed, not failed.
    let hand: Vec<_> = s
        .flagged
        .iter()
        .filter(|(n, _)| !n.starts_with("fuzz_"))
        .collect();
    if !hand.is_empty() {
        eprintln!("{what}: flagged hand cases {hand:?}");
    }
    assert!(
        s.failed.is_empty(),
        "{what}: {} of {} cases differ:\n{}",
        s.failed.len(),
        s.cases,
        s.failed.join("\n")
    );
    assert!(s.cases >= min_cases, "{what}: {} cases", s.cases);
}

mod v1_8 {
    use super::*;
    use crate::phys_golden as golden;
    use crate::sim::Sim18;
    use ghast_protocol::v1_8::V1_8;

    /// A 1.8 join packet: our entity id 1, the game mode, the overworld.
    fn login_packet(mode: GameMode) -> RawPacket {
        let gm = match mode {
            GameMode::Survival => 0u8,
            GameMode::Creative => 1,
            GameMode::Adventure => 2,
            GameMode::Spectator => 3,
            GameMode::Other(m) => m,
        };
        let mut b = vec![0, 0, 0, 1, gm, 0, 1, 20, 4];
        b.extend_from_slice(b"flat");
        b.push(0);
        RawPacket::new(
            ghast_protocol::v1_8::play::clientbound::id::LOGIN,
            bytes::Bytes::from(b),
        )
    }

    fn setup(sc: &Value, t0: &Value) -> Engine<Sim18> {
        let setup = &sc["setup"];
        let mode = game_mode(setup);
        let mut e = Engine::new(opts(GameVersion::V1_8_9), Sim18::new());
        e.handle(Inbound::JoinGame(JoinGame {
            entity_id: 1,
            game_mode: mode,
            dimension: "0".into(),
            hardcore: false,
            dimension_nbt: None,
            respawn_screen: true,
        }));
        // (the oracle starts without a screen)
        e.core.hands.after_screen = false;
        e.sim.world_packet(&login_packet(mode)).unwrap();
        for r in sc["loaded_chunks"].as_array().unwrap() {
            let r: Vec<i32> = (0..4).map(|k| r[k].as_i64().unwrap() as i32).collect();
            for x in r[0]..=r[2] {
                for z in r[1]..=r[3] {
                    e.sim
                        .world_packet(&crate::sim::test_chunks::v1_8(x, z))
                        .unwrap();
                }
            }
            for x in r[0] * 16..r[2] * 16 + 16 {
                for z in r[1] * 16..r[3] * 16 + 16 {
                    e.sim.predict_air(x, 63, z);
                }
            }
        }
        for fill in sc["fills"].as_array().unwrap() {
            let v: Vec<i64> = (0..8).map(|k| fill[k].as_i64().unwrap()).collect();
            let st = ghast_data::v1_8::BlockState::from_raw_vanilla(
                ((v[6] as u16) << 4) | (v[7] as u16 & 15),
            );
            for x in v[0]..=v[3] {
                for y in v[1]..=v[4] {
                    for z in v[2]..=v[5] {
                        e.sim.test_set_block(x as i32, y as i32, z as i32, st);
                    }
                }
            }
        }
        e.handle(Inbound::Teleport(crate::common::Teleport {
            x: f64v(&setup["pos"][0]),
            y: f64v(&setup["pos"][1]),
            z: f64v(&setup["pos"][2]),
            yaw: f32v(&setup["yaw"]),
            pitch: f32v(&setup["pitch"]),
            teleport_id: None,
            ..Default::default()
        }));
        let p = golden::player_of(sc, t0);
        let mut pose = e.core.pose;
        e.sim.test_set_player(&mut pose, p);
        e.core.pose = pose;
        e
    }

    fn run(file: &str) -> Summary {
        super::replay::<V1_8, Sim18>(
            &super::golden("1.8.9", file),
            setup,
            |e| e.sim.test_player().vel,
            (),
            None,
        )
    }

    /// Pistons moving the other entities on the client (`piston_entities.jsonl.gz`): their
    /// drawn boxes, ground and web state after every tick, and the crosshair's hits and misses
    /// on them (the attack packets); a boat, minecart or rider in a push is flagged.
    #[test]
    fn piston_entities_match_the_oracle_1_8_9() {
        use ghast_protocol::v1_8::play::clientbound::id;
        let s = super::replay::<V1_8, Sim18>(
            &super::golden("1.8.9", "piston_entities.jsonl.gz"),
            setup,
            |e| e.sim.test_player().vel,
            (),
            Some(PistonIds {
                action: id::BLOCK_ACTION,
                change: id::BLOCK_CHANGE,
                time: None,
            }),
        );
        check("1.8.9 piston entities", &s, 80);
        let flagged: Vec<&str> = s.flagged.iter().map(|f| f.0.as_str()).collect();
        for n in [
            "piston_entity_flagged_boat",
            "piston_entity_flagged_minecart",
            "piston_entity_flagged_rider",
        ] {
            assert!(flagged.contains(&n), "{n} is not flagged");
        }
        // The player riding: the moving blocks tick without its push (followed to the end);
        // a push of the rider or its vehicle is flagged.
        for kind in ["boat", "minecart", "pig_saddled"] {
            let near = format!("piston_ride_{kind}_near");
            assert!(!flagged.contains(&near.as_str()), "{near} is flagged");
            for part in ["head", "pushed", "moved_block"] {
                let n = format!("piston_ride_{kind}_{part}");
                assert!(flagged.contains(&n.as_str()), "{n} is not flagged");
            }
        }
        // An empty boat or a minecart at rest does not move through `Entity.move` on the
        // client: the bounds the ray left stay (not flagged with entity tracking).
        if std::env::var_os("GHAST_COMBAT_UNTRACKED").is_none() {
            for n in [
                "piston_entity_boat_stairs_1",
                "piston_entity_boat_stairs_3",
                "piston_entity_boat_head_bounds_down",
                "piston_entity_minecart_stairs_1",
                "piston_entity_minecart_stairs_3",
                "piston_entity_minecart_head_bounds_down",
            ] {
                assert!(!flagged.contains(&n), "{n} is flagged");
            }
        }
    }

    /// The items at rest of [`piston_entities_match_the_oracle_1_8_9`] with a tracker that
    /// started after they spawned (it does not know them): the shared bounds are not known,
    /// so the pushes are flagged.
    #[test]
    fn piston_entities_late_tracker_1_8_9() {
        use ghast_protocol::v1_8::play::clientbound::id;
        super::LATE_TRACKER.set(true);
        let s = super::replay::<V1_8, Sim18>(
            &super::golden("1.8.9", "piston_entities.jsonl.gz"),
            setup,
            |e| e.sim.test_player().vel,
            (),
            Some(PistonIds {
                action: id::BLOCK_ACTION,
                change: id::BLOCK_CHANGE,
                time: None,
            }),
        );
        super::LATE_TRACKER.set(false);
        let flagged: Vec<&str> = s.flagged.iter().map(|f| f.0.as_str()).collect();
        let items: Vec<&String> = s.failed.iter().filter(|f| f.contains("_item_")).collect();
        assert!(items.is_empty(), "{items:?}");
        for n in ["piston_entity_item_stairs_1", "piston_entity_item_stairs_3"] {
            assert!(flagged.contains(&n), "{n} is not flagged");
        }
    }

    /// The cached fuzz of [`piston_entities_match_the_oracle_1_8_9`]
    /// (`oracle/cache/1.8.9/fuzz-piston-entities/*.jsonl.gz`, `oracle/run.sh fuzz
    /// --piston-entities true`).
    #[test]
    #[ignore = "needs the oracle cache"]
    fn piston_entities_cache_1_8_9() {
        use ghast_protocol::v1_8::play::clientbound::id;
        // GHAST_PISTON_ENTITIES_DIR=<dir>: another directory of such files.
        let dir = std::env::var_os("GHAST_PISTON_ENTITIES_DIR").map_or_else(
            || {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../oracle/cache/1.8.9/fuzz-piston-entities")
            },
            std::path::PathBuf::from,
        );
        let mut files: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.to_string_lossy().ends_with(".jsonl.gz"))
            .collect();
        files.sort();
        let mut all = Summary::default();
        for f in files {
            let s = super::replay::<V1_8, Sim18>(
                &f,
                setup,
                |e| e.sim.test_player().vel,
                (),
                Some(PistonIds {
                    action: id::BLOCK_ACTION,
                    change: id::BLOCK_CHANGE,
                    time: None,
                }),
            );
            all.cases += s.cases;
            all.ticks += s.ticks;
            all.packets += s.packets;
            all.failed.extend(s.failed);
            all.flagged.extend(s.flagged);
        }
        check("1.8.9 piston entities (cache)", &all, 1000);
    }

    /// Attacks through the left button: the crosshair, the miss delay, the hit's slow-down
    /// (players, boats, minecarts, end crystals; not mobs), sprint and knockback.
    #[test]
    fn attacks_match_the_oracle_1_8_9() {
        check("1.8.9 attacks", &run("attacks.jsonl.gz"), 80);
    }

    /// Item use through the right button: start, the slow-down, the server's finish,
    /// release, hotbar switches and slot updates.
    #[test]
    fn item_use_matches_the_oracle_1_8_9() {
        check("1.8.9 item use", &run("item_use.jsonl.gz"), 80);
    }

    /// [`attacks_match_the_oracle_1_8_9`] and [`item_use_matches_the_oracle_1_8_9`] with each
    /// tick's look as the tick's turn: the held buttons pick with the turned look.
    #[test]
    fn buttons_pick_with_the_turned_look_1_8_9() {
        let (a, u) = super::with_aims(|| (run("attacks.jsonl.gz"), run("item_use.jsonl.gz")));
        check("1.8.9 attacks (aimed)", &a, 80);
        check("1.8.9 item use (aimed)", &u, 80);
    }
}

mod v1_12 {
    use super::*;
    use crate::phys_golden::v112 as golden;
    use crate::sim::Sim12;
    use ghast_protocol::v1_12_2::V1_12_2;

    /// A 1.12.2 join packet: our entity id 1, the game mode, the overworld.
    fn login_packet(mode: GameMode) -> RawPacket {
        let gm = match mode {
            GameMode::Survival => 0u8,
            GameMode::Creative => 1,
            GameMode::Adventure => 2,
            GameMode::Spectator => 3,
            GameMode::Other(m) => m,
        };
        let mut b = vec![0, 0, 0, 1, gm, 0, 0, 0, 0, 1, 20, 4];
        b.extend_from_slice(b"flat");
        b.push(0);
        RawPacket::new(
            ghast_protocol::v1_12_2::play::clientbound::id::LOGIN,
            bytes::Bytes::from(b),
        )
    }

    fn setup(sc: &Value, t0: &Value) -> Engine<Sim12> {
        let setup = &sc["setup"];
        let mode = game_mode(setup);
        let mut sim = Sim12::new();
        sim.test_set_profile_name("oracle");
        let mut e = Engine::new(opts(GameVersion::V1_12_2), sim);
        e.handle(Inbound::JoinGame(JoinGame {
            entity_id: 1,
            game_mode: mode,
            dimension: "0".into(),
            hardcore: false,
            dimension_nbt: None,
            respawn_screen: true,
        }));
        // (the oracle starts without a screen)
        e.core.hands.after_screen = false;
        e.sim.world_packet(&login_packet(mode)).unwrap();
        for r in sc["loaded_chunks"].as_array().unwrap() {
            let r: Vec<i32> = (0..4).map(|k| r[k].as_i64().unwrap() as i32).collect();
            for x in r[0]..=r[2] {
                for z in r[1]..=r[3] {
                    e.sim
                        .world_packet(&crate::sim::test_chunks::v1_12_2(x, z))
                        .unwrap();
                }
            }
            for x in r[0] * 16..r[2] * 16 + 16 {
                for z in r[1] * 16..r[3] * 16 + 16 {
                    e.sim.predict_air(x, 63, z);
                }
            }
        }
        for fill in sc["fills"].as_array().unwrap() {
            let v: Vec<i64> = (0..8).map(|k| fill[k].as_i64().unwrap()).collect();
            let st = ghast_data::v1_12::BlockState::from_raw_vanilla(
                ((v[6] as u16) << 4) | (v[7] as u16 & 15),
            );
            for x in v[0]..=v[3] {
                for y in v[1]..=v[4] {
                    for z in v[2]..=v[5] {
                        e.sim.test_set_block(x as i32, y as i32, z as i32, st);
                    }
                }
            }
        }
        e.handle(Inbound::Teleport(crate::common::Teleport {
            x: f64v(&setup["pos"][0]),
            y: f64v(&setup["pos"][1]),
            z: f64v(&setup["pos"][2]),
            yaw: f32v(&setup["yaw"]),
            pitch: f32v(&setup["pitch"]),
            teleport_id: None,
            ..Default::default()
        }));
        let mut p = golden::player_of(sc, t0);
        // The oracle's setup put the player into its (loaded) chunk.
        p.added_to_chunk = true;
        e.sim.test_set_player(p);
        e
    }

    fn run(file: &str) -> Summary {
        super::replay::<V1_12_2, Sim12>(
            &super::golden("1.12.2", file),
            setup,
            |e| e.sim.test_player().vel,
            crate::version::Wire1_12::default(),
            None,
        )
    }

    fn run_pistons(path: &std::path::Path) -> Summary {
        use ghast_protocol::v1_12_2::play::clientbound::id;
        super::replay::<V1_12_2, Sim12>(
            path,
            setup,
            |e| e.sim.test_player().vel,
            crate::version::Wire1_12::default(),
            Some(PistonIds {
                action: id::BLOCK_ACTION,
                change: id::BLOCK_CHANGE,
                time: Some(id::UPDATE_TIME),
            }),
        )
    }

    /// Pistons moving the other entities on 1.12.2 (`piston_entities.jsonl.gz`): the client
    /// moves its copies itself and the crosshair picks them there (the attack packets show the
    /// hits and misses); their boxes, ground and web state after every tick.
    #[test]
    fn piston_entities_match_the_oracle_1_12_2() {
        let s = run_pistons(&super::golden("1.12.2", "piston_entities.jsonl.gz"));
        check("1.12.2 piston entities", &s, 80);
        let flagged: Vec<&str> = s.flagged.iter().map(|f| f.0.as_str()).collect();
        // The player riding: the moving blocks push the other entities without the rider
        // (followed to the end); a push of the rider or its vehicle is flagged.
        let mut want = vec!["piston_entity_flagged_rider".to_owned()];
        for kind in ["boat", "minecart", "pig_saddled"] {
            for part in ["head", "pushed", "moved_block"] {
                want.push(format!("piston_ride_{kind}_{part}"));
            }
        }
        assert_eq!(flagged, want);
        assert!(s.ticks > 4000, "{} ticks compared", s.ticks);
    }

    /// The cached fuzz of [`piston_entities_match_the_oracle_1_12_2`]
    /// (`oracle/cache/1.12.2/fuzz-piston-entities/*.jsonl.gz`).
    #[test]
    #[ignore = "needs the oracle cache"]
    fn piston_entities_cache_1_12_2() {
        let dir = std::env::var_os("GHAST_PISTON_ENTITIES_DIR").map_or_else(
            || {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../oracle/cache/1.12.2/fuzz-piston-entities")
            },
            std::path::PathBuf::from,
        );
        let mut files: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.to_string_lossy().ends_with(".jsonl.gz"))
            .collect();
        files.sort();
        let mut all = Summary::default();
        for f in files {
            let s = run_pistons(&f);
            all.cases += s.cases;
            all.ticks += s.ticks;
            all.packets += s.packets;
            all.failed.extend(s.failed);
            all.flagged.extend(s.flagged);
        }
        check("1.12.2 piston entities (cache)", &all, 1000);
    }

    /// Attacks through the left button on 1.12.2: the cooldown, the sprint knockback at full
    /// strength, the slow-down, the miss delay.
    #[test]
    fn attacks_match_the_oracle_1_12_2() {
        check("1.12.2 attacks", &run("attacks.jsonl.gz"), 80);
    }

    /// Item use through the right button on 1.12.2, with the server's living flags.
    #[test]
    fn item_use_matches_the_oracle_1_12_2() {
        check("1.12.2 item use", &run("item_use.jsonl.gz"), 80);
    }

    /// The 1.12.2 attacks and item uses with each tick's look as the tick's turn.
    #[test]
    fn buttons_pick_with_the_turned_look_1_12_2() {
        let (a, u) = super::with_aims(|| (run("attacks.jsonl.gz"), run("item_use.jsonl.gz")));
        check("1.12.2 attacks (aimed)", &a, 80);
        check("1.12.2 item use (aimed)", &u, 80);
    }

    /// A block placed and dug right after (`place_dig.jsonl.gz`): the same packets in the same
    /// ticks with the right button, with each tick's look as its turn, and with
    /// [`TickContext::place`].
    #[test]
    fn a_dig_right_after_a_place_matches_the_oracle_1_12_2() {
        let file = "place_dig.jsonl.gz";
        check("1.12.2 place and dig", &run(file), 47);
        let aimed = super::with_aims(|| run(file));
        check("1.12.2 place and dig (aimed)", &aimed, 47);
        super::PLACE_CALLS.set(true);
        let calls = run(file);
        super::PLACE_CALLS.set(false);
        check("1.12.2 place and dig (place calls)", &calls, 47);
    }

    /// What the real 1.12.2 client writes between a placement and the start of the next tick's
    /// dig (`place_dig.jsonl.gz`; Grim compatibility case 15 in the README): a standing client
    /// nothing but the swing, unless its 20-tick position packet or a window confirmation falls
    /// there; a turning or walking one always a movement packet.
    #[test]
    fn a_standing_client_is_silent_between_place_and_dig_1_12_2() {
        use ghast_protocol::v1_12_2::play::serverbound::id;
        let f = std::fs::File::open(super::golden("1.12.2", "place_dig.jsonl.gz")).unwrap();
        // Per case: the packets after the first placement and before the first dig.
        let mut cases: Vec<(String, Vec<i32>, u8)> = Vec::new();
        for l in std::io::BufReader::new(flate2::read::GzDecoder::new(f)).lines() {
            let v: Value = serde_json::from_str(&l.unwrap()).unwrap();
            if v["type"] == "scenario" {
                cases.push((v["name"].as_str().unwrap().to_owned(), Vec::new(), 0));
                continue;
            }
            let (_, between, stage) = cases.last_mut().unwrap();
            for (p, _) in super::wire_want(&v) {
                let p = p as i32;
                match (*stage, p) {
                    (0, id::BLOCK_PLACE) => *stage = 1,
                    (1, id::BLOCK_DIG) => *stage = 2,
                    (1, id::ARM_ANIMATION) => {}
                    (1, p) => between.push(p),
                    _ => {}
                }
            }
        }
        let of = |name: &str| {
            let c = cases.iter().find(|c| c.0 == name).unwrap();
            assert_eq!(c.2, 2, "{name}: a place and a dig");
            c.1.clone()
        };
        for gap in 0..3 {
            for answer in ["", "_late", "_unanswered"] {
                let still = of(&format!("place_dig_still_gap{gap}{answer}"));
                assert!(still.is_empty(), "gap {gap}{answer}: {still:?}");
                let turn = of(&format!("place_dig_turn_gap{gap}{answer}"));
                assert_eq!(turn, vec![id::LOOK; gap + 1]);
                let walk = of(&format!("place_dig_walk_gap{gap}{answer}"));
                assert_eq!(walk, vec![id::POSITION; gap + 1]);
            }
        }
        // The position packet is due in tick 21, after that tick's key handling.
        for place in 18..=22 {
            for gap in 0..3 {
                let dig = place + 1 + gap;
                let want = vec![id::POSITION; usize::from(place <= 21 && dig > 21)];
                assert_eq!(of(&format!("place_dig_still_at{place}_gap{gap}")), want);
            }
        }
        assert_eq!(of("place_dig_still_confirm"), [id::TRANSACTION]);
        for name in ["use_held", "creative", "again", "again_held"] {
            assert!(of(&format!("place_dig_still_{name}")).is_empty(), "{name}");
        }
    }

    /// Item cooldowns on 1.12.2 (`cooldowns.jsonl.gz`, the 1.16.5 cases).
    #[test]
    fn cooldowns_match_the_oracle_1_12_2() {
        check("1.12.2 cooldowns", &run("cooldowns.jsonl.gz"), 10);
    }

    /// A bobber hooked to our player, reeled in (entity status 31): the client's pull toward
    /// the angler (`fishing_pull.jsonl.gz`: standing, walking, sneaking, a bobber on another
    /// entity).
    #[test]
    fn fishing_pull_matches_the_oracle_1_12_2() {
        check("1.12.2 fishing pull", &run("fishing_pull.jsonl.gz"), 4);
    }
}

pub(in crate::engine) mod v1_16_5 {
    use super::*;
    use crate::phys_golden::v116 as golden;
    use crate::sim::Sim16;
    use ghast_protocol::v1_16_5::V1_16_5;

    /// A 1.16.5 join packet: our entity id 1, the game mode, the overworld (a dimension type
    /// compound with the fields the movement reads).
    pub(in crate::engine) fn login_packet(mode: GameMode) -> RawPacket {
        let gm = match mode {
            GameMode::Survival => 0u8,
            GameMode::Creative => 1,
            GameMode::Adventure => 2,
            GameMode::Spectator => 3,
            GameMode::Other(m) => m,
        };
        let name = b"minecraft:overworld";
        let mut b = vec![0, 0, 0, 1, 0, gm, 0xff, 1, name.len() as u8];
        b.extend_from_slice(name);
        // The registry codec (empty compound), then the dimension type.
        b.extend_from_slice(&[10, 0, 0, 0]);
        b.extend_from_slice(&[10, 0, 0, 1, 0, 9]);
        b.extend_from_slice(b"ultrawarm");
        b.push(0);
        b.extend_from_slice(&[1, 0, 12]);
        b.extend_from_slice(b"has_skylight");
        b.push(1);
        b.push(0);
        b.push(name.len() as u8);
        b.extend_from_slice(name);
        b.extend_from_slice(&[0; 8]);
        b.extend_from_slice(&[20, 10, 0, 1, 0, 0]);
        RawPacket::new(
            ghast_protocol::v1_16_5::play::clientbound::id::LOGIN,
            bytes::Bytes::from(b),
        )
    }

    fn setup(sc: &Value, t0: &Value) -> Engine<Sim16> {
        let setup = &sc["setup"];
        let mode = game_mode(setup);
        let mut sim = Sim16::new();
        sim.test_set_profile_name("oracle");
        let mut e = Engine::new(opts(GameVersion::V1_16_5), sim);
        e.handle(Inbound::JoinGame(JoinGame {
            entity_id: 1,
            game_mode: mode,
            dimension: "0".into(),
            hardcore: false,
            dimension_nbt: None,
            respawn_screen: true,
        }));
        // (the oracle starts without a screen)
        e.core.hands.after_screen = false;
        e.sim.world_packet(&login_packet(mode)).unwrap();
        for r in sc["loaded_chunks"].as_array().unwrap() {
            let r: Vec<i32> = (0..4).map(|k| r[k].as_i64().unwrap() as i32).collect();
            for x in r[0]..=r[2] {
                for z in r[1]..=r[3] {
                    e.sim
                        .world_packet(&crate::sim::test_chunks::v1_16_5(x, z))
                        .unwrap();
                }
            }
        }
        for fill in sc["fills"].as_array().unwrap() {
            let v: Vec<i64> = (0..7).map(|k| fill[k].as_i64().unwrap()).collect();
            let st = ghast_data::v1_16_5::BlockState::from_id(v[6] as u16).unwrap();
            for x in v[0]..=v[3] {
                for y in v[1]..=v[4] {
                    for z in v[2]..=v[5] {
                        e.sim.test_set_block(x as i32, y as i32, z as i32, st);
                    }
                }
            }
        }
        e.handle(Inbound::Teleport(crate::common::Teleport {
            x: f64v(&setup["pos"][0]),
            y: f64v(&setup["pos"][1]),
            z: f64v(&setup["pos"][2]),
            yaw: f32v(&setup["yaw"]),
            pitch: f32v(&setup["pitch"]),
            teleport_id: None,
            ..Default::default()
        }));
        let p = golden::player_of(sc, t0);
        e.core.pose.pos = Vec3::new(p.pos[0], p.pos[1], p.pos[2]);
        e.core.pose.yaw = p.yaw;
        e.core.pose.pitch = p.pitch;
        e.sim.test_set_player(p);
        e
    }

    fn run(file: &str) -> Summary {
        super::replay::<V1_16_5, Sim16>(
            &super::golden("1.16.5", file),
            setup,
            |e| e.sim.test_player().vel,
            (),
            None,
        )
    }

    /// Attacks through the left button on 1.16.5.
    #[test]
    fn attacks_match_the_oracle_1_16_5() {
        check("1.16.5 attacks", &run("attacks.jsonl.gz"), 80);
    }

    /// Item use through the right button on 1.16.5, with the server's living flags.
    #[test]
    fn item_use_matches_the_oracle_1_16_5() {
        check("1.16.5 item use", &run("item_use.jsonl.gz"), 80);
    }

    /// The 1.16.5 attacks and item uses with each tick's look as the tick's turn.
    #[test]
    fn buttons_pick_with_the_turned_look_1_16_5() {
        let (a, u) = super::with_aims(|| (run("attacks.jsonl.gz"), run("item_use.jsonl.gz")));
        check("1.16.5 attacks (aimed)", &a, 80);
        check("1.16.5 item use (aimed)", &u, 80);
    }

    /// Item cooldowns on 1.16.5 (`cooldowns.jsonl.gz`): held right clicks with ender pearls
    /// (the client's own cooldown, the server's echo, the off hand's turn, creative, on a
    /// block), the server's cooldowns mid-hold (set, replaced, removed, another item), chorus
    /// fruit, a disabled shield, a block item that cannot be placed while it cools down.
    #[test]
    fn cooldowns_match_the_oracle_1_16_5() {
        check("1.16.5 cooldowns", &run("cooldowns.jsonl.gz"), 10);
    }

    /// A bobber hooked to our player, reeled in (entity status 31): the client's pull toward
    /// the angler (`fishing_pull.jsonl.gz`: standing, walking, sneaking with the crouching
    /// box, a bobber on another entity).
    #[test]
    fn fishing_pull_matches_the_oracle_1_16_5() {
        check("1.16.5 fishing pull", &run("fishing_pull.jsonl.gz"), 4);
    }
}
