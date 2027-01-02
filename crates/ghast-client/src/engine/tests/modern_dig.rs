//! The engine replay of a modern version's held-dig golden (`tests/golden/<version>/held_dig.jsonl.gz`,
//! oracle `HeldDig`): per tick a scripted look, the attack / use buttons, hotbar / drop / swap keys
//! and server packets (block updates, our slots, the held slot, teleports, game mode changes, a
//! zombie to attack, as wire bytes); the real client's pick and `handleKeybinds` attack / use part turned them into
//! packets. Here the server packets take the client's route (sim, inventory, engine), the keys are
//! the behaviour's, and every packet the engine sends in a tick, encoded by the version's wire
//! layer, must equal the real client's (name order and body bytes). Mounted once per modern
//! version with that version's modules as `super::*` (as `modern.rs`).

#![allow(clippy::too_many_lines)]

use super::*;
use crate::interest::Interests;
use crate::version::ClientVersion;
use ghast_protocol::packet::PacketFilter;
use serde_json::Value;
use std::io::BufRead;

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

/// The clientbound id of a server packet the golden names (official names).
fn cb_id(name: &str) -> i32 {
    use proto::play::clientbound::id;
    match name {
        "block_update" => id::BLOCK_CHANGE,
        "container_set_slot" => id::SET_SLOT,
        "player_position" => id::POSITION,
        "set_held_slot" => id::HELD_ITEM_SLOT,
        "game_event" => id::GAME_STATE_CHANGE,
        "player_abilities" => id::ABILITIES,
        "add_entity" => id::SPAWN_ENTITY,
        "cooldown" => id::SET_COOLDOWN,
        "set_health" => id::UPDATE_HEALTH,
        "entity_event" => id::ENTITY_STATUS,
        "player_info_update" => id::PLAYER_INFO,
        "set_entity_data" => id::ENTITY_METADATA,
        "update_attributes" => id::ENTITY_UPDATE_ATTRIBUTES,
        other => panic!("clientbound {other}"),
    }
}

/// The official name of a serverbound packet id, for the ids the engine sends here.
fn sb_name(id: i32) -> String {
    use proto::play::serverbound::id as sb;
    let names: &[(i32, &str)] = &[
        (sb::TELEPORT_CONFIRM, "accept_teleportation"),
        (sb::BLOCK_DIG, "player_action"),
        (sb::ATTACK, "attack"),
        (sb::HELD_ITEM_SLOT, "set_carried_item"),
        (sb::USE_ITEM, "use_item"),
        (sb::BLOCK_PLACE, "use_item_on"),
        (sb::FLYING, "move_player_status_only"),
        (sb::POSITION, "move_player_pos"),
        (sb::LOOK, "move_player_rot"),
        (sb::POSITION_LOOK, "move_player_pos_rot"),
        (sb::TICK_END, "client_tick_end"),
        (sb::PLAYER_INPUT, "player_input"),
        (sb::ENTITY_ACTION, "player_command"),
        (sb::USE_ENTITY, "interact"),
    ];
    if let Some((_, n)) = names.iter().find(|(i, _)| *i == id) {
        return (*n).to_owned();
    }
    if GAME.caps().sends_punch && Some(id) == punch_id() {
        return "punch".to_owned();
    }
    let swing = match GAME {
        GameVersion::V26_1 => Some(ghast_protocol::v26_1::play::serverbound::id::ARM_ANIMATION),
        GameVersion::V26_2 => Some(ghast_protocol::v26_2::play::serverbound::id::ARM_ANIMATION),
        _ => None,
    };
    if swing == Some(id) {
        return "swing".to_owned();
    }
    if let Some(name) = spectate_name(id) {
        return name.to_owned();
    }
    format!("id_{id:#x}")
}

/// The spectator attack packet (26.1 `spectate_entity`, 26.2+ `spectator_action`).
fn spectate_name(id: i32) -> Option<&'static str> {
    match GAME {
        #[cfg(feature = "v26_1")]
        GameVersion::V26_1 => (id == ghast_protocol::v26_1::play::serverbound::id::SPECTATE_ENTITY)
            .then_some("spectate_entity"),
        #[cfg(feature = "v26_2")]
        GameVersion::V26_2 => (id
            == ghast_protocol::v26_2::play::serverbound::id::SPECTATOR_ACTION)
            .then_some("spectator_action"),
        #[cfg(feature = "v26_3")]
        GameVersion::V26_3 => (id
            == ghast_protocol::v26_3::play::serverbound::id::SPECTATOR_ACTION)
            .then_some("spectator_action"),
        #[cfg(feature = "v26_4")]
        GameVersion::V26_4 => (id
            == ghast_protocol::v26_4::play::serverbound::id::SPECTATOR_ACTION)
            .then_some("spectator_action"),
        _ => None,
    }
}

/// The payload-less `punch` (26.3+).
fn punch_id() -> Option<i32> {
    match GAME {
        #[cfg(feature = "v26_3")]
        GameVersion::V26_3 => Some(ghast_protocol::v26_3::play::serverbound::id::PUNCH),
        #[cfg(feature = "v26_4")]
        GameVersion::V26_4 => Some(ghast_protocol::v26_4::play::serverbound::id::PUNCH),
        _ => None,
    }
}

/// The behaviour of a replay tick: the mouse buttons and this tick's keys, in vanilla's
/// `handleKeybinds` order (hotbar, swap, drop, then the buttons).
struct Keys {
    buttons: Buttons,
    hotbar: Option<u8>,
    swap: bool,
    drop: bool,
    /// Queued left presses (`clicks` events: [`TickContext::press`]).
    presses: u8,
    /// The movement keys (`forward`, `sneak` in the record's keys).
    controls: Controls,
}

impl Behavior for Keys {
    fn name(&self) -> &str {
        "held-dig-replay"
    }
    fn tick(&mut self, ctx: &mut TickContext<'_>) {
        if let Some(s) = self.hotbar.take() {
            ctx.select_slot(s);
        }
        if std::mem::take(&mut self.swap) {
            ctx.swap_hands();
        }
        if std::mem::take(&mut self.drop) {
            ctx.drop_held(false);
        }
        ctx.set_buttons(self.buttons);
        ctx.set_controls(self.controls);
        for _ in 0..std::mem::take(&mut self.presses) {
            assert!(ctx.press(crate::hands::Button::Left));
        }
    }
}

/// The packet filter of a client without entity tracking: the play packets, the world's and the
/// inventory's.
fn filter_of(e: &mut Engine<Box<dyn Sim>>) -> PacketFilter {
    let mut filter = Marker::play_filter(Interests::default());
    for id in e.sim.world_packet_ids() {
        filter.insert(id);
    }
    for id in e.sim.entity_packet_ids() {
        filter.insert(id);
    }
    for &id in Marker::inventory_packet_ids(e.inventory_mut()) {
        filter.insert(id);
    }
    filter
}

/// A server packet through the client's route (as `Client` routes it).
fn feed(e: &mut Engine<Box<dyn Sim>>, filter: &PacketFilter, wire: &mut Wire, raw: &RawPacket) {
    if !filter.contains(raw.id) {
        return;
    }
    e.sim.world_packet(raw).unwrap();
    if let Some(o) = Marker::inventory_packet(e.inventory_mut(), raw).unwrap() {
        e.outbound().push(Outbound::Inventory(o));
    }
    if let Some(p) = Marker::decode_play(raw, wire).unwrap() {
        e.handle(p);
    }
}

/// The result of a replay: cases, ticks and packets compared, the failures (first per case).
#[derive(Default)]
pub(super) struct DigSummary {
    pub cases: usize,
    pub ticks: usize,
    pub packets: usize,
    pub failed: Vec<String>,
    pub skipped: Vec<String>,
}

/// Replays `held_dig.jsonl.gz` (`GHAST_DIG_CASE=<name>`: that case alone, every tick printed).
pub(super) fn held_dig_replay() -> DigSummary {
    replay("held_dig.jsonl.gz", 7, false)
}

/// The item cooldowns after a tick as the oracle records them (`cooldowns.jsonl.gz`): group,
/// ticks left, duration, sorted by group.
fn cooldowns_of(e: &Engine<Box<dyn Sim>>) -> Vec<(String, i64, i64)> {
    let mut v: Vec<(String, i64, i64)> = e
        .core
        .cooldowns
        .iter()
        .map(|c| match c.key {
            crate::cooldown::CooldownKey::Group(g) => {
                (g, i64::from(c.ticks_left), i64::from(c.duration))
            }
            k => panic!("modern cooldown under {k:?}"),
        })
        .collect();
    v.sort();
    v
}

/// The hands' stacks as the oracle records them: `[item id, count]` or none.
fn hands_of(e: &Engine<Box<dyn Sim>>) -> [Option<(i64, i64)>; 2] {
    let of =
        |s: Option<&ghast_inventory::Stack>| s.map(|s| (i64::from(s.id()), i64::from(s.count())));
    [of(e.core.inv.held()), of(e.core.inv.offhand())]
}

/// Replays a held-dig format golden (`file` under the version's golden directory; our entity
/// id `own_id`). Records with `cooldowns` / `hands` (`cooldowns.jsonl.gz`) are compared too.
/// `aim`: each tick's look arrives as the tick's turn (toward the behaviour's aim) instead of
/// being set before the key handling.
fn replay(file: &str, own_id: i32, aim: bool) -> DigSummary {
    use golden::{ext_of, player_of};
    use proto::play::clientbound as cb;
    let path = format!(
        "{}/../../tests/golden/{GOLDEN}/{file}",
        env!("CARGO_MANIFEST_DIR")
    );
    let f = std::fs::File::open(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let lines: Vec<Value> = std::io::BufReader::new(flate2::read::GzDecoder::new(f))
        .lines()
        .map(|l| serde_json::from_str(&l.unwrap()).unwrap())
        .collect();
    let f64v = |v: &Value| f64::from_bits(u64::from_str_radix(v[1].as_str().unwrap(), 16).unwrap());
    let f32v = |v: &Value| f32::from_bits(u32::from_str_radix(v[1].as_str().unwrap(), 16).unwrap());
    let only = std::env::var("GHAST_DIG_CASE").ok();
    let mut sum = DigSummary::default();
    let mut i = 0;
    while i < lines.len() {
        let sc = &lines[i];
        let name = sc["name"].as_str().unwrap().to_owned();
        let mut ticks = Vec::new();
        i += 1;
        while i < lines.len() && lines[i]["type"] == "tick" {
            ticks.push(&lines[i]);
            i += 1;
        }
        if only.as_ref().is_some_and(|o| *o != name) {
            continue;
        }
        sum.cases += 1;
        let setup = &sc["setup"];
        let mut o = opts(GAME);
        o.inventory = INVENTORY;
        let mut e: Engine<Box<dyn Sim>> = Engine::new(o, Box::new(ModernSim::test_overworld()));
        e.core.test.record_hits = true;
        e.handle(Inbound::JoinGame(JoinGame {
            entity_id: own_id,
            game_mode: GameMode::Survival,
            dimension: "0".into(),
            hardcore: false,
            dimension_nbt: None,
            respawn_screen: true,
        }));
        // (the oracle starts without a screen)
        e.core.hands.after_screen = false;
        e.sim.test_set_own_id(own_id);
        // The server's instrument registry (the goat horn cases name its entries by id).
        let mut reg = ghast_inventory::modern::HashRegistries::default();
        reg.add(
            "minecraft:instrument",
            [
                "admire", "call", "dream", "feel", "ponder", "seek", "sing", "yearn",
            ]
            .map(|n| format!("minecraft:{n}_goat_horn"))
            .iter()
            .map(String::as_str),
        );
        // ... and its enchantment registry (vanilla's, in key order: the Quick Charge cases).
        reg.add(
            "minecraft:enchantment",
            [
                "aqua_affinity",
                "bane_of_arthropods",
                "binding_curse",
                "blast_protection",
                "breach",
                "channeling",
                "density",
                "depth_strider",
                "efficiency",
                "feather_falling",
                "fire_aspect",
                "fire_protection",
                "flame",
                "fortune",
                "frost_walker",
                "impaling",
                "infinity",
                "knockback",
                "looting",
                "loyalty",
                "luck_of_the_sea",
                "lunge",
                "lure",
                "mending",
                "multishot",
                "piercing",
                "power",
                "projectile_protection",
                "protection",
                "punch",
                "quick_charge",
                "respiration",
                "riptide",
                "sharpness",
                "silk_touch",
                "smite",
                "soul_speed",
                "sweeping_edge",
                "swift_sneak",
                "thorns",
                "unbreaking",
                "vanishing_curse",
                "wind_burst",
            ]
            .map(|n| format!("minecraft:{n}"))
            .iter()
            .map(String::as_str),
        );
        e.core.inv.set_registries_modern(reg);
        // Entity tracking: the attack cases' zombie is picked.
        e.sim.set_entities(Some(
            ghast_entity::Config::default()
                .with_equipment(false)
                .with_effects(false)
                .with_events(false),
        ));
        let filter = filter_of(&mut e);
        let mut wire = Wire::default();
        let (cx, cz) = (
            (f64v(&setup["pos"][0]).floor() as i32) >> 4,
            (f64v(&setup["pos"][2]).floor() as i32) >> 4,
        );
        let body_view = {
            let mut b = bytes::BytesMut::new();
            ghast_protocol::codec::McWrite::put_varint(&mut b, cx);
            ghast_protocol::codec::McWrite::put_varint(&mut b, cz);
            b.freeze()
        };
        e.sim
            .world_packet(&RawPacket::new(cb::id::UPDATE_VIEW_POSITION, body_view))
            .unwrap();
        for r in sc["loaded_chunks"].as_array().unwrap() {
            let r: Vec<i32> = (0..4).map(|k| r[k].as_i64().unwrap() as i32).collect();
            for x in r[0]..=r[2] {
                for z in r[1]..=r[3] {
                    e.sim.world_packet(&chunk(x, z)).unwrap();
                    for bx in x * 16..x * 16 + 16 {
                        for bz in z * 16..z * 16 + 16 {
                            e.sim.predict_air(bx, 63, bz);
                        }
                    }
                }
            }
        }
        for fill in sc["fills"].as_array().unwrap() {
            let v: Vec<i64> = (0..7).map(|k| fill[k].as_i64().unwrap()).collect();
            for x in v[0]..=v[3] {
                for y in v[1]..=v[4] {
                    for z in v[2]..=v[5] {
                        let pos = ((x & 0x3FF_FFFF) << 38) | ((z & 0x3FF_FFFF) << 12) | (y & 0xFFF);
                        let mut b = bytes::BytesMut::from(&pos.to_be_bytes()[..]);
                        ghast_protocol::codec::McWrite::put_varint(&mut b, v[6] as i32);
                        e.sim
                            .world_packet(&RawPacket::new(cb::id::BLOCK_CHANGE, b.freeze()))
                            .unwrap();
                    }
                }
            }
        }
        e.handle(Inbound::Teleport(Teleport {
            x: f64v(&setup["pos"][0]),
            y: f64v(&setup["pos"][1]),
            z: f64v(&setup["pos"][2]),
            yaw: f32v(&setup["yaw"]),
            pitch: f32v(&setup["pitch"]),
            teleport_id: None,
            ..Default::default()
        }));
        let p = player_of(sc, ticks[0]);
        e.sim.test_set_modern(p, ext_of(sc, ticks[0]));
        e.core.pose.pos = Vec3::new(p.pos[0], p.pos[1], p.pos[2]);
        e.core.pose.yaw = p.yaw;
        e.core.pose.pitch = p.pitch;
        e.core.level.started = true;
        e.core.test_set_loaded();
        e.core.ready = true;
        e.outbound().clear();
        let t0 = Instant::now();
        for (k, rec) in ticks.iter().enumerate().skip(1) {
            let input = &rec["input"];
            let mut b = Keys {
                buttons: Buttons::default(),
                hotbar: None,
                swap: false,
                drop: false,
                presses: 0,
                controls: Controls::NONE,
            };
            for ev in input["events"].as_array().into_iter().flatten() {
                match ev["type"].as_str().unwrap() {
                    "wire" => {
                        let raw = RawPacket::new(
                            cb_id(ev["name"].as_str().unwrap()),
                            unhex(ev["hex"].as_str().unwrap()),
                        );
                        feed(&mut e, &filter, &mut wire, &raw);
                    }
                    "hotbar" => b.hotbar = Some(ev["slot"].as_u64().unwrap() as u8),
                    "drop" => b.drop = true,
                    "swap" => b.swap = true,
                    "clicks" => b.presses = ev["n"].as_u64().unwrap() as u8,
                    other => panic!("{name}: event {other}"),
                }
            }
            let keys = input["keys"].as_str().unwrap();
            let has = |n: &str| keys.split(',').any(|x| x == n);
            b.buttons = Buttons {
                left: has("attack"),
                right: has("use"),
            };
            b.controls = Controls {
                forward: has("forward"),
                sprint: has("sprint"),
                sneak: has("sneak"),
                ..Controls::NONE
            };
            let look = (f32v(&input["yaw"]), f32v(&input["pitch"]));
            if aim {
                e.core.force_look(look);
                e.core.test.aim = true;
                e.core.aimed = true;
            } else {
                e.core.force_look(look);
            }
            e.note_inbound(t0);
            e.tick(&mut b, t0);
            let out = std::mem::take(e.outbound());
            Marker::prepare_play(&out, &mut wire);
            let mut enc = ghast_protocol::FrameEncoder::new();
            for o in &out {
                Marker::write_play(&mut enc, o, &mut wire).unwrap();
            }
            let bytes = enc.take();
            let mut dec = ghast_protocol::frame::FrameDecoder::new();
            dec.push(&bytes);
            let mut got = Vec::new();
            while let Some(p) = dec.next_packet().unwrap() {
                got.push((sb_name(p.id), hex(&p.body)));
            }
            let want: Vec<(String, String)> = rec["wire"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| {
                    (
                        p[0].as_str().unwrap().to_owned(),
                        p[1].as_str().unwrap().to_owned(),
                    )
                })
                .collect();
            if only.is_some() {
                eprintln!(
                    "t{k} keys {keys} ours {out:?}\n    got  {got:?}\n    want {want:?}\n    mining {:?}",
                    e.core.hands.mining()
                );
            }
            if got != want {
                sum.failed.push(format!(
                    "{name} tick {k}: packets {got:?} want {want:?} (ours {out:?})"
                ));
                break;
            }
            // `attacks.jsonl.gz`: the attack strength ticker and the miss delay after the tick.
            // Vanilla counts the ticker in the player tick after the key handling (a changed
            // held item resets it there); the engine counts it at the next key handling, and
            // counts the miss delay down there too (vanilla: at the end of this one).
            if let Some(atk) = rec["atk"].as_array() {
                let want = (atk[0].as_i64().unwrap(), atk[1].as_i64().unwrap());
                let h = &e.core.hands;
                let ticker = if h.cooldown_reset_pending {
                    0
                } else {
                    i64::from(h.ticks_since_swing) + 1
                };
                let got = (ticker, (i64::from(h.left_click_counter) - 1).max(0));
                if only.is_some() {
                    eprintln!("    atk {got:?} want {want:?} hit {}", rec["hit"]);
                }
                if got != want {
                    sum.failed
                        .push(format!("{name} tick {k}: atk {got:?} want {want:?}"));
                    break;
                }
            }
            // The crosshair of the key handling, on the ticks the engine picks (a button down).
            if let Some(t) = e.core.test.hit.take()
                && let Some(want) = rec["hit"].as_str()
            {
                use crate::sim::Crosshair;
                let got = match t {
                    Crosshair::Entity { index, .. } => format!("e{}", e.core.pick.ids[index].0),
                    Crosshair::Block(Some(_)) => "block".to_owned(),
                    Crosshair::Block(None) => "miss".to_owned(),
                };
                if got != want {
                    sum.failed
                        .push(format!("{name} tick {k}: crosshair {got} want {want}"));
                    break;
                }
            }
            if let Some(cds) = rec["cooldowns"].as_array() {
                let want: Vec<(String, i64, i64)> = cds
                    .iter()
                    .map(|c| {
                        (
                            c[0].as_str().unwrap().to_owned(),
                            c[1].as_i64().unwrap(),
                            c[2].as_i64().unwrap(),
                        )
                    })
                    .collect();
                let got = cooldowns_of(&e);
                if only.is_some() {
                    eprintln!("    cooldowns {got:?} want {want:?}");
                }
                if got != want {
                    sum.failed
                        .push(format!("{name} tick {k}: cooldowns {got:?} want {want:?}"));
                    break;
                }
                let of = |v: &Value| {
                    v.as_array()
                        .map(|a| (a[0].as_i64().unwrap(), a[1].as_i64().unwrap()))
                };
                let want = [of(&rec["hands"][0]), of(&rec["hands"][1])];
                let got = hands_of(&e);
                if got != want {
                    sum.failed
                        .push(format!("{name} tick {k}: hands {got:?} want {want:?}"));
                    break;
                }
            }
            sum.packets += want.len();
            sum.ticks += 1;
        }
    }
    sum
}

/// The item cooldown cases (`cooldowns.jsonl.gz`, oracle `Cooldowns`): every tick's packets,
/// cooldowns and hands as the real client's.
#[test]
fn cooldowns_match_the_oracle() {
    let s = replay("cooldowns.jsonl.gz", 1, false);
    let first: Vec<&String> = s.failed.iter().take(8).collect();
    eprintln!(
        "cooldowns {GOLDEN}: {} cases, {} ticks, {} packets, {} failed",
        s.cases,
        s.ticks,
        s.packets,
        s.failed.len()
    );
    assert!(s.failed.is_empty(), "{} failed: {first:#?}", s.failed.len());
    assert!(s.cases >= 12, "{} cases", s.cases);
}

/// Left clicks on entities (`attacks.jsonl.gz`, oracle `Attacks`): every tick's packets, the
/// attack strength ticker and the miss delay as the real client's.
#[test]
fn attacks_match_the_oracle() {
    let s = replay("attacks.jsonl.gz", 1, false);
    if std::env::var_os("GHAST_DIG_LIST").is_some() {
        for f in &s.failed {
            eprintln!("FAIL {GOLDEN} {f}");
        }
    }
    let first: Vec<&String> = s.failed.iter().take(8).collect();
    eprintln!(
        "attacks {GOLDEN}: {} cases, {} ticks, {} packets, {} failed",
        s.cases,
        s.ticks,
        s.packets,
        s.failed.len()
    );
    assert!(s.failed.is_empty(), "{} failed: {first:#?}", s.failed.len());
    assert!(s.cases >= 180, "{} cases", s.cases);
}

/// A fishing hook of another player hooked to our player, entity event 31 (`fishing_pull.jsonl.gz`,
/// oracle `FishingPull`): the client's pull toward the angler (standing, walking, sneaking, a hook
/// on the angler itself).
#[test]
fn fishing_pull_matches_the_oracle() {
    let s = replay("fishing_pull.jsonl.gz", 1, false);
    let first: Vec<&String> = s.failed.iter().take(8).collect();
    assert!(s.failed.is_empty(), "{} failed: {first:#?}", s.failed.len());
    assert_eq!(s.cases, 4);
}

/// Every held-dig case of the version through the engine: 0 diffs.
#[test]
fn held_dig_matches_the_oracle() {
    let s = held_dig_replay();
    if std::env::var_os("GHAST_DIG_LIST").is_some() {
        for f in &s.failed {
            eprintln!("FAIL {GOLDEN} {f}");
        }
    }
    let first: Vec<&String> = s.failed.iter().take(8).collect();
    eprintln!(
        "held_dig {GOLDEN}: {} cases, {} ticks, {} packets, {} failed, skipped {:?}",
        s.cases,
        s.ticks,
        s.packets,
        s.failed.len(),
        s.skipped
    );
    assert!(s.failed.is_empty(), "{} failed: {first:#?}", s.failed.len());
    assert!(s.cases >= 250, "{} cases", s.cases);
}

/// [`held_dig_matches_the_oracle`] with each tick's look as the tick's turn: vanilla's key
/// handling picks with the look the frames turned to before the tick, so the held buttons
/// pick with the turned look (the look the movement packet carries).
#[test]
fn held_buttons_pick_with_the_turned_look() {
    let s = replay("held_dig.jsonl.gz", 7, true);
    let first: Vec<&String> = s.failed.iter().take(8).collect();
    eprintln!(
        "held_dig {GOLDEN} (aimed): {} cases, {} ticks, {} failed",
        s.cases,
        s.ticks,
        s.failed.len()
    );
    assert!(s.failed.is_empty(), "{} failed: {first:#?}", s.failed.len());
    assert!(s.cases >= 250, "{} cases", s.cases);
}
