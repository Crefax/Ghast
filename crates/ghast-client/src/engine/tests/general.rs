//! The engine's own tests and the helpers every engine test module shares (`opts`, `engine`,
//! `load`, `join`, `names`, `Script`): join and teleport replies, the tick order of actions and
//! the movement packet, raw packets, the silent-server hold, panics, chat, deaths and respawns,
//! the buttons (dig, place, planting), block updates, flight, held turns, clicks, the planned
//! look, teleport events, windows, swings, the world view and `after_tick`.

use super::*;
use crate::common::Teleport;
use crate::common::{ChatPosition, EntityAction, JoinGame};
use ghast_protocol::RawPacket;

pub(super) fn opts(version: GameVersion) -> CoreOptions {
    CoreOptions {
        name: "test".into(),
        caps: version.caps(),
        settings: ClientSettings::default(),
        brand: Some("vanilla".into()),
        sensitivity: 0.5,
        // never by itself: a test that stalls on a busy machine is no silent server
        silent_hold: Duration::from_secs(3600),
        click_settle_ticks: None,
        silent_budget_sq: None,
        correction_history: false,
        hold_turn_on_action: true,
        packs: Default::default(),
        entity_push: true,
        turn_rate: (
            crate::rotation::Rotation::MAX_YAW_PER_TICK,
            crate::rotation::Rotation::MAX_PITCH_PER_TICK,
        ),
        gui_releases_keys: true,
        terrain_screen_keep_alive: true,
        max_maps: crate::maps::MAX_MAPS,
        inventory: match version.instance() {
            GameVersion::V1_8_9 => ghast_inventory::Version::V1_8,
            GameVersion::V1_12_2 => ghast_inventory::Version::V1_12,
            GameVersion::V26_1 => ghast_inventory::Version::V26_1,
            #[cfg(feature = "v26_2")]
            GameVersion::V26_2 => ghast_inventory::Version::V26_2,
            #[cfg(feature = "v26_3")]
            GameVersion::V26_3 => ghast_inventory::Version::V26_3,
            #[cfg(feature = "v26_4")]
            GameVersion::V26_4 => ghast_inventory::Version::V26_4,
            _ => ghast_inventory::Version::V1_16_5,
        },
    }
}

/// A 1.8.9 engine (physics) or a 1.16.5 one (stand-still mover).
pub(super) fn engine(version: GameVersion) -> Engine<Box<dyn Sim>> {
    let sim: Box<dyn Sim> = match version.instance() {
        GameVersion::V1_8_9 => Box::new(crate::sim::Sim18::new()),
        GameVersion::V1_12_2 => Box::new(crate::sim::Sim12::new()),
        GameVersion::V26_1 => Box::new(crate::sim::Sim26::test_overworld()),
        #[cfg(feature = "v26_2")]
        GameVersion::V26_2 => Box::new(crate::sim::Sim262::test_overworld()),
        #[cfg(feature = "v26_3")]
        GameVersion::V26_3 => Box::new(crate::sim::Sim263::test_overworld()),
        #[cfg(feature = "v26_4")]
        GameVersion::V26_4 => Box::new(crate::sim::Sim264::test_overworld()),
        _ => Box::new(crate::sim::Sim16::new()),
    };
    Engine::new(opts(version), sim)
}

/// Loads the column of chunk (x, z) the way the connection does.
pub(super) fn load(e: &mut Engine<Box<dyn Sim>>, x: i32, z: i32) {
    let raw = match e.core.opts.caps.version.instance() {
        GameVersion::V1_8_9 => crate::sim::test_chunks::v1_8(x, z),
        GameVersion::V1_12_2 => crate::sim::test_chunks::v1_12_2(x, z),
        GameVersion::V26_1 => crate::sim::test_chunks::v26_1(x, z),
        #[cfg(feature = "v26_2")]
        GameVersion::V26_2 => crate::sim::test_chunks::v26_2(x, z),
        #[cfg(feature = "v26_3")]
        GameVersion::V26_3 => crate::sim::test_chunks::v26_3(x, z),
        #[cfg(feature = "v26_4")]
        GameVersion::V26_4 => crate::sim::test_chunks::v26_4(x, z),
        _ => crate::sim::test_chunks::v1_16_5(x, z),
    };
    e.sim.world_packet(&raw).unwrap();
}

/// In the game without a screen before it, as the oracle's clients start.
pub(super) fn join(e: &mut Engine<Box<dyn Sim>>) {
    join_from_screen(e);
    e.core.hands.after_screen = false;
}

/// [`join`] as a client comes in: from the loading screen.
pub(super) fn join_from_screen(e: &mut Engine<Box<dyn Sim>>) {
    e.handle(Inbound::JoinGame(JoinGame {
        entity_id: 7,
        game_mode: GameMode::Survival,
        dimension: "0".into(),
        hardcore: false,
        dimension_nbt: None,
        respawn_screen: true,
    }));
    // The player's column and its neighbours (1.21.4+ loads the level only with all nine).
    for x in -1..=1 {
        for z in -1..=1 {
            load(e, x, z);
        }
    }
    e.handle(Inbound::Teleport(Teleport {
        x: 8.5,
        y: 64.0,
        z: 8.5,
        yaw: 90.0,
        pitch: 0.0,
        flags: 0,
        teleport_id: None,
        ..Default::default()
    }));
    // 1.21.4+: the server says the level's chunks are coming (game event 13).
    e.handle(Inbound::GameState {
        reason: 13,
        value: 0.0,
    });
    // The nine columns arrived before the previous tick: the level loads on the next one.
    e.core.level.near_loaded = 1;
    e.outbound().clear();
}

/// Records the tick's packets as names.
pub(super) fn names(out: &mut Vec<Outbound>) -> Vec<&'static str> {
    let v = out
        .iter()
        .map(|o| match o {
            Outbound::Move(m) => m.trace_id(),
            Outbound::Chat(_) => "chat",
            Outbound::HeldSlot(_) => "held_slot",
            Outbound::Swing => "swing",
            Outbound::EntityAction { .. } | Outbound::RidingJump { .. } => "entity_action",
            Outbound::KeepAlive(_) => "keep_alive",
            Outbound::Transaction { .. } => "transaction",
            Outbound::TeleportConfirm(_) | Outbound::TeleportConfirmPose { .. } => {
                "teleport_confirm"
            }
            Outbound::Punch => "punch",
            Outbound::Spectate(_) => "spectate",
            Outbound::Respawn => "respawn",
            Outbound::Settings(_) => "settings",
            Outbound::Brand(_) => "brand",
            Outbound::PluginMessage(_) => "custom_payload",
            Outbound::Abilities { .. } => "abilities",
            Outbound::Dig { .. } => "block_dig",
            Outbound::Place { .. } | Outbound::PlaceInside { .. } | Outbound::UseItem { .. } => {
                "block_place"
            }
            Outbound::SwingOffHand => "swing_off",
            Outbound::UseEntity { .. } => "use_entity",
            Outbound::Inventory(_) => "inventory",
            Outbound::PlayerInput(_) => "player_input",
            Outbound::TickEnd => "tick_end",
            Outbound::PlayerLoaded => "player_loaded",
            Outbound::ChatSessionUpdate => "chat_session_update",
            Outbound::ChunkBatchReceived(_) => "chunk_batch_received",
            Outbound::Pong(_) => "pong",
            Outbound::ResourcePackStatus { .. } => "resource_pack",
            Outbound::CookieResponse { .. } => "cookie_response",
            Outbound::LookAnswer { .. } => "C05",
            Outbound::VehicleMove { .. } => "vehicle_move",
            Outbound::SteerBoat { .. } => "steer_boat",
            Outbound::SteerVehicle { .. } => "steer_vehicle",
            Outbound::CustomClickAction { .. } => "custom_click_action",
            Outbound::DialogCommand(_) => "chat_command",
            Outbound::TabComplete { .. } => "tab_complete",
            Outbound::UpdateSign { .. } => "update_sign",
            Outbound::EditBook(_) => "edit_book",
            Outbound::Raw(_) => "raw",
        })
        .collect();
    out.clear();
    v
}

pub(super) struct Script<F: FnMut(&mut TickContext<'_>)>(pub(super) F);
impl<F: FnMut(&mut TickContext<'_>)> Behavior for Script<F> {
    fn tick(&mut self, ctx: &mut TickContext<'_>) {
        (self.0)(ctx);
    }
}

#[test]
fn join_sends_settings_then_brand() {
    let mut e = engine(GameVersion::V1_8_9);
    e.handle(Inbound::JoinGame(JoinGame {
        entity_id: 1,
        game_mode: GameMode::Creative,
        dimension: "0".into(),
        hardcore: false,
        dimension_nbt: None,
        respawn_screen: true,
    }));
    assert_eq!(names(e.outbound()), ["settings", "brand"]);
}

#[test]
fn nothing_before_the_first_teleport() {
    let mut e = engine(GameVersion::V1_8_9);
    let mut b = Idle;
    let t0 = Instant::now();
    load(&mut e, 0, 0);
    e.outbound().clear();
    for i in 0..5 {
        e.tick(&mut b, t0 + Duration::from_millis(50 * i));
    }
    assert!(e.outbound().is_empty());
}

#[test]
fn teleport_reply_per_version() {
    let mut e = engine(GameVersion::V1_16_5);
    e.handle(Inbound::Teleport(Teleport {
        x: 1.0,
        y: 2.0,
        z: 3.0,
        yaw: 450.0,
        pitch: 100.0,
        flags: 0,
        teleport_id: Some(5),
        ..Default::default()
    }));
    let out = std::mem::take(e.outbound());
    assert_eq!(out[0], Outbound::TeleportConfirm(5));
    match out[1] {
        Outbound::Move(MovePacket::PositionLook {
            yaw,
            pitch,
            on_ground,
            ..
        }) => {
            assert_eq!((yaw, pitch, on_ground), (90.0, 90.0, false));
        }
        ref o => panic!("unexpected {o:?}"),
    }
    let mut e = engine(GameVersion::V1_8_9);
    e.handle(Inbound::Teleport(Teleport {
        x: 1.0,
        y: 2.0,
        z: 3.0,
        yaw: 450.0,
        pitch: 100.0,
        flags: 0,
        teleport_id: None,
        ..Default::default()
    }));
    let out = std::mem::take(e.outbound());
    assert_eq!(out.len(), 1);
    // 1.8 does not clamp the pitch.
    assert!(matches!(
        out[0],
        Outbound::Move(MovePacket::PositionLook {
            yaw: 90.0,
            pitch: 100.0,
            ..
        })
    ));
}

/// The crosshair is one pick (`ghast_physics::pick::v1_8::pick_target`, oracle-proven on
/// `tests/golden/1.8.9/picks.jsonl.gz`) over the tracked entities: a zombie in front is the
/// target and hides the block; one hit beyond 3 blocks but before the block leaves neither
/// (vanilla's miss), so the block behind it is not dug either.
#[test]
fn entity_pick_uses_the_tracker_and_the_proven_pick() {
    use ghast_protocol::v1_8::play::clientbound::id;
    use std::cell::Cell;
    let raw = |id: i32, b: Vec<u8>| RawPacket {
        id,
        body: bytes::Bytes::from(b),
    };
    let zombie = |eid: u8, x: f64| {
        let mut b = vec![eid, 54];
        for v in [x, 64.0, 8.5] {
            b.extend(((v * 32.0) as i32).to_be_bytes());
        }
        b.extend([0, 0, 0, 0, 0, 0, 0, 0, 0, 0x7f]);
        raw(id::SPAWN_ENTITY_LIVING, b)
    };
    let mut e = engine(GameVersion::V1_8_9);
    let mut login = 7i32.to_be_bytes().to_vec();
    login.extend([0, 0, 2, 20, 7]);
    login.extend(b"default");
    login.push(0);
    e.sim.world_packet(&raw(id::LOGIN, login)).unwrap();
    e.sim.set_entities(Some(ghast_entity::Config::default()));
    join(&mut e);
    // Stone at (4, 65, 8): its east face is 3.5 blocks west of the eyes (8.5, 65.62, 8.5),
    // which look west (yaw 90).
    let pos: i64 = (4 << 38) | (65 << 26) | 8;
    let mut b = pos.to_be_bytes().to_vec();
    b.push(1 << 4);
    e.sim.world_packet(&raw(id::BLOCK_CHANGE, b)).unwrap();
    let t0 = Instant::now();
    e.note_inbound(t0);
    let seen = Cell::new((None, None));
    let look = |e: &mut Engine<Box<dyn Sim>>| {
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            seen.set((
                ctx.target_entity().map(|h| (h.id, h.distance)),
                ctx.target().map(|t| (t.pos, t.face)),
            ));
        });
        e.tick(&mut b, t0);
        seen.get()
    };
    assert_eq!(
        look(&mut e),
        (
            None,
            Some((ghast_protocol::BlockPos::new(4, 65, 8), crate::Face::East))
        )
    );
    // A zombie 2 blocks west: its box (0.6 wide) grown by the 1.8 margin 0.1 is hit at
    // x = 6.9, 1.6 away; the block behind is not the target.
    e.sim.world_packet(&zombie(50, 6.5)).unwrap();
    let (ent, block) = look(&mut e);
    let (eid, d) = ent.unwrap();
    assert_eq!(eid, 50);
    assert!((d - 1.6).abs() < 1e-6, "{d}");
    assert_eq!(block, None);
    // Gone, and one at x = 5.0 instead: hit at 5.4, 3.1 away (> 3) but before the block.
    e.sim
        .world_packet(&raw(id::ENTITY_DESTROY, vec![1, 50]))
        .unwrap();
    e.sim.world_packet(&zombie(51, 5.0)).unwrap();
    assert_eq!(look(&mut e), (None, None));
}

#[test]
fn actions_precede_the_single_movement_packet() {
    let mut e = engine(GameVersion::V1_8_9);
    join(&mut e);
    let t0 = Instant::now();
    e.note_inbound(t0);
    let mut b = Script(|ctx: &mut TickContext<'_>| {
        if ctx.tick() == 2 {
            ctx.select_slot(3);
            ctx.chat("hello");
            ctx.swing();
            ctx.set_controls(Controls {
                sneak: true,
                ..Controls::default()
            });
        }
    });
    e.tick(&mut b, t0);
    assert_eq!(names(e.outbound()), ["C06"]);
    e.tick(&mut b, t0);
    assert_eq!(
        names(e.outbound()),
        ["held_slot", "chat", "swing", "entity_action", "C03"]
    );
    for _ in 0..100 {
        e.tick(&mut b, t0);
        let n = names(e.outbound());
        assert_eq!(n.len(), 1, "one movement packet per tick: {n:?}");
    }
}

/// Raw packets go out in call order with the other actions, before the movement packet,
/// and the wire writes them as given (the same frame as the typed packet).
#[test]
fn raw_packets_keep_the_call_order() {
    use crate::version::ClientVersion;
    for v in [GameVersion::V1_8_9, GameVersion::V26_1] {
        let mut e = engine(v);
        join(&mut e);
        let t0 = Instant::now();
        e.note_inbound(t0);
        let mut refused = None;
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            if ctx.tick() == 3 {
                ctx.swing();
                ctx.send_raw(0x7f, vec![1, 2, 3]);
                ctx.send_packet(&ghast_protocol::v26_1::play::serverbound::ArmAnimation {
                    hand: ghast_protocol::v26_1::play::serverbound::ArmAnimationHand::OFF_HAND,
                })
                .unwrap();
                refused = Some(ctx.send_packet(
                    &ghast_protocol::v26_1::play::clientbound::KeepAlive { keep_alive_id: 1 },
                ));
                ctx.chat("after");
            }
        });
        for _ in 0..2 {
            e.tick(&mut b, t0);
        }
        e.outbound().clear();
        e.tick(&mut b, t0);
        let out = e.outbound().clone();
        let n = names(e.outbound());
        assert_eq!(n[..4], ["swing", "raw", "raw", "chat"], "{v:?} {n:?}");
        let movement = n.iter().position(|x| {
            x.starts_with('C') || x.contains("position") || *x == "flying" || *x == "look"
        });
        assert!(movement.is_none_or(|m| m > 3), "{v:?} {n:?}");
        assert!(refused.unwrap().is_err());
        // The wire writes the raw packet as the typed one.
        let typed = ghast_protocol::v26_1::play::serverbound::ArmAnimation {
            hand: ghast_protocol::v26_1::play::serverbound::ArmAnimationHand::OFF_HAND,
        };
        let mut want = ghast_protocol::FrameEncoder::new();
        want.write_packet(&typed).unwrap();
        let mut got = ghast_protocol::FrameEncoder::new();
        let mut wire = crate::version::Wire26_1::default();
        crate::version::V26_1::write_play(&mut got, &out[2], &mut wire).unwrap();
        assert_eq!(got.take(), want.take());
    }
}

#[test]
fn standing_bot_packets() {
    let mut e = engine(GameVersion::V1_8_9);
    join(&mut e);
    let mut b = Idle;
    let t0 = Instant::now();
    e.note_inbound(t0);
    // First tick: the position differs from the fresh player's lastReported (origin).
    e.tick(&mut b, t0);
    let out = std::mem::take(e.outbound());
    assert!(matches!(
        out[..],
        [Outbound::Move(MovePacket::PositionLook {
            on_ground: false,
            ..
        })]
    ));
    // Then flying (on ground) with a position refresh every 21st tick.
    let mut kinds = Vec::new();
    for _ in 0..42 {
        e.tick(&mut b, t0);
        kinds.extend(names(e.outbound()));
    }
    assert_eq!(kinds.iter().filter(|k| **k == "C04").count(), 2);
    assert_eq!(kinds.iter().filter(|k| **k == "C03").count(), 40);
    assert_eq!((kinds[20], kinds[41]), ("C04", "C04"));
    assert!(e.core.sent.on_ground);
}

/// The default of [`crate::Client::silent_hold`], for the tests of the silent-server guard.
const SILENT_HOLD: Duration = Duration::from_millis(1500);

#[test]
fn silent_server_freezes_behaviour() {
    let mut e = engine(GameVersion::V1_8_9);
    e.core.opts.silent_hold = SILENT_HOLD;
    join(&mut e);
    let t0 = Instant::now();
    e.note_inbound(t0);
    let mut ticks = 0;
    let mut b = Script(|ctx: &mut TickContext<'_>| {
        ticks += 1;
        ctx.set_controls(Controls {
            sneak: true,
            ..Controls::default()
        });
    });
    e.tick(&mut b, t0 + Duration::from_millis(100));
    e.tick(&mut b, t0 + Duration::from_millis(1600));
    // Frozen: keys released, so the sneak stops; still one movement packet.
    let n = names(e.outbound());
    assert_eq!(n, ["entity_action", "C06", "entity_action", "C03"]);
    e.note_inbound(t0 + Duration::from_millis(1700));
    e.tick(&mut b, t0 + Duration::from_millis(1700));
    let _ = b;
    assert_eq!(ticks, 2);
}

/// On hold because the server is silent, `after_tick` still runs but sees no events: a batch
/// is seen by one tick only, and what arrives with the server's next answer by the next one.
#[test]
fn silent_server_does_not_repeat_the_events() {
    #[derive(Default)]
    struct Seen {
        ticks: u32,
        views: Vec<TickEvents>,
    }
    impl Behavior for Seen {
        fn tick(&mut self, _: &mut TickContext<'_>) {
            self.ticks += 1;
        }
        fn after_tick(&mut self, view: &TickView<'_>) {
            self.views.push(view.events().clone());
        }
    }
    fn chat(e: &mut Engine<Box<dyn Sim>>, text: &str) {
        e.handle(Inbound::Chat(ChatMessage {
            rendered: None,
            json: format!(r#"{{"text":"{text}"}}"#).into(),
            position: ChatPosition::System,
            sender: None,
        }));
    }
    let said = |b: &Seen| -> Vec<Vec<String>> {
        let plain = |v: &TickEvents| v.chat.iter().map(ChatMessage::plain).collect();
        b.views.iter().map(plain).collect()
    };
    for v in [
        GameVersion::V1_8_9,
        GameVersion::V1_16_5,
        GameVersion::V26_1,
    ] {
        let mut e = engine(v);
        e.core.opts.silent_hold = SILENT_HOLD;
        join(&mut e);
        chat(&mut e, "one");
        let t0 = Instant::now();
        let at = |i: u64| t0 + Duration::from_millis(50 * i);
        e.note_inbound(t0);
        let mut b = Seen::default();
        e.tick(&mut b, at(1));
        assert!(b.views[0].joined && b.views[0].teleported, "{v:?}");
        // silent for more than 1.5 s: on hold
        for i in 31..41 {
            e.tick(&mut b, at(i));
        }
        assert_eq!((b.ticks, b.views.len()), (1, 11), "{v:?}");
        for (i, seen) in b.views[1..].iter().enumerate() {
            assert_eq!(*seen, TickEvents::default(), "{v:?} silent tick {i}");
        }
        // the server answers: its events are seen once, by the next tick
        e.note_inbound(at(41));
        chat(&mut e, "two");
        e.tick(&mut b, at(41));
        e.tick(&mut b, at(42));
        assert_eq!(b.ticks, 3, "{v:?}");
        let said = said(&b);
        assert_eq!(said[0], ["one"], "{v:?}");
        assert_eq!(said[11], ["two"], "{v:?}");
        assert_eq!(said.concat(), ["one", "two"], "{v:?}");
    }
}

/// Once the behaviour finished, `after_tick` still runs but sees no events: the last batch is
/// seen by the tick it finished in only, what comes later by nobody.
#[test]
fn a_finished_behaviour_does_not_repeat_the_events() {
    #[derive(Default)]
    struct Seen {
        ticks: u32,
        views: Vec<TickEvents>,
    }
    impl Behavior for Seen {
        fn tick(&mut self, _: &mut TickContext<'_>) {
            self.ticks += 1;
        }
        fn running(&self) -> bool {
            self.ticks < 2
        }
        fn after_tick(&mut self, view: &TickView<'_>) {
            self.views.push(view.events().clone());
        }
    }
    for v in [
        GameVersion::V1_8_9,
        GameVersion::V1_16_5,
        GameVersion::V26_1,
    ] {
        let mut e = engine(v);
        join(&mut e);
        let chat = |e: &mut Engine<Box<dyn Sim>>, text: &str| {
            e.handle(Inbound::Chat(ChatMessage {
                rendered: None,
                json: format!(r#"{{"text":"{text}"}}"#).into(),
                position: ChatPosition::System,
                sender: None,
            }));
        };
        let t0 = Instant::now();
        e.note_inbound(t0);
        let mut b = Seen::default();
        chat(&mut e, "one");
        e.tick(&mut b, t0);
        chat(&mut e, "two");
        e.tick(&mut b, t0);
        for _ in 0..5 {
            chat(&mut e, "nobody");
            e.tick(&mut b, t0);
        }
        assert_eq!((b.ticks, b.views.len()), (2, 7), "{v:?}");
        let said = |k: usize| -> Vec<String> {
            let chat = b.views[k].chat.iter();
            chat.map(ChatMessage::plain).collect()
        };
        assert_eq!((said(0), said(1)), (vec!["one".into()], vec!["two".into()]));
        for (i, seen) in b.views[2..].iter().enumerate() {
            assert_eq!(*seen, TickEvents::default(), "{v:?} tick {i} after the end");
        }
    }
}

/// `Client::silent_budget`: once the server is silent and the player moved the budget, the
/// movement keys stay released (the behaviour still runs) until the server answers again;
/// off, the player runs on until the full hold.
#[test]
fn silent_budget_releases_the_movement_keys() {
    let run = |budget: Option<f64>| -> (f64, bool, bool, u32) {
        let mut o = opts(GameVersion::V1_8_9);
        o.silent_budget_sq = budget.map(|b| b * b);
        let mut e = Engine::new(o, Box::new(crate::sim::Sim18::new()) as Box<dyn Sim>);
        join(&mut e);
        let t0 = Instant::now();
        let at = |i: u64| t0 + Duration::from_millis(50 * i);
        let mut ticks = 0;
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            ticks += 1;
            ctx.set_controls(Controls {
                forward: true,
                sprint: true,
                ..Controls::default()
            });
        });
        for i in 0..10 {
            e.note_inbound(at(i));
            e.tick(&mut b, at(i));
        }
        let anchor = e.core.pose.pos;
        // 1 s of silence: below the 1.5 s hold
        for i in 10..30 {
            e.tick(&mut b, at(i));
        }
        let p = e.core.pose.pos;
        let moved = ((p.x - anchor.x).powi(2) + (p.z - anchor.z).powi(2)).sqrt();
        let held = e.core.controls.forward;
        e.note_inbound(at(30));
        e.tick(&mut b, at(30));
        let back = e.core.controls.forward;
        let _ = b;
        (moved, held, back, ticks)
    };
    let (moved, held, back, ticks) = run(Some(1.0));
    assert!(moved < 1.0 + 1.2, "{moved}");
    assert!(!held && back);
    // the behaviour ran on every tick
    assert_eq!(ticks, 31);
    let (moved, held, ..) = run(None);
    assert!(moved > 3.0 && held, "{moved}");
}

#[test]
fn keepalive_answered_transactions_left_to_the_inventory() {
    let mut e = engine(GameVersion::V1_8_9);
    join(&mut e);
    e.handle(Inbound::KeepAlive(42));
    // The engine never answers confirms: the inventory does (exactly once), see the
    // fake-server test.
    e.handle(Inbound::Transaction {
        window_id: 0,
        action: -5,
        accepted: false,
    });
    assert_eq!(std::mem::take(e.outbound()), [Outbound::KeepAlive(42)]);
}

/// 1.8.9 `DownloadingTerrainScreen`: from a join or a dimension-change respawn until the first
/// position, a keep-alive with id 0 on every 20th tick; nothing on a same-dimension respawn,
/// nothing on 1.12.2.
#[test]
fn terrain_screen_keep_alives() {
    const NONE: [usize; 0] = [];
    fn run(e: &mut Engine<Box<dyn Sim>>, ticks: usize) -> Vec<usize> {
        let mut b = Script(|_: &mut TickContext<'_>| {});
        let mut at = Vec::new();
        for i in 1..=ticks {
            e.note_inbound(Instant::now());
            e.tick(&mut b, Instant::now());
            let out = std::mem::take(e.outbound());
            for o in out {
                if let Outbound::KeepAlive(id) = o {
                    assert_eq!(id, 0);
                    at.push(i);
                }
            }
        }
        at
    }
    let teleport = || {
        Inbound::Teleport(Teleport {
            x: 8.5,
            y: 64.0,
            z: 8.5,
            flags: 0,
            ..Default::default()
        })
    };
    let respawn = |dimension: &str| Inbound::Respawn {
        dimension: dimension.into(),
        game_mode: GameMode::Survival,
        keep: 0,
    };
    let joined = || JoinGame {
        entity_id: 7,
        game_mode: GameMode::Survival,
        dimension: "0".into(),
        hardcore: false,
        dimension_nbt: None,
        respawn_screen: true,
    };

    let mut e = engine(GameVersion::V1_8_9);
    e.handle(Inbound::JoinGame(joined()));
    e.outbound().clear();
    assert_eq!(run(&mut e, 45), [20, 40]);
    e.handle(teleport());
    e.outbound().clear();
    assert_eq!(run(&mut e, 45), NONE);
    // Same dimension: no new world, no screen.
    e.handle(respawn("0"));
    assert_eq!(run(&mut e, 25), NONE);
    e.handle(teleport());
    e.outbound().clear();
    // A dimension change opens it again, counting from 0.
    e.handle(respawn("-1"));
    assert_eq!(run(&mut e, 30), [20]);
    e.handle(teleport());
    e.outbound().clear();
    assert_eq!(run(&mut e, 30), NONE);

    let mut e = engine(GameVersion::V1_12_2);
    e.handle(Inbound::JoinGame(joined()));
    e.outbound().clear();
    assert_eq!(run(&mut e, 45), NONE);

    // Switched off (`Client::terrain_screen_keep_alive(false)`): never sent.
    let mut e = engine(GameVersion::V1_8_9);
    e.core.opts.terrain_screen_keep_alive = false;
    e.handle(Inbound::JoinGame(joined()));
    e.outbound().clear();
    assert_eq!(run(&mut e, 45), NONE);
    e.handle(teleport());
    e.handle(respawn("-1"));
    e.outbound().clear();
    assert_eq!(run(&mut e, 45), NONE);
}

#[test]
fn panicking_behaviour_does_not_stop_the_tick() {
    let mut e = engine(GameVersion::V1_8_9);
    join(&mut e);
    let t0 = Instant::now();
    let mut b = Script(|ctx: &mut TickContext<'_>| {
        if ctx.tick() == 2 {
            panic!("boom");
        }
    });
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    for _ in 0..5 {
        e.tick(&mut b, t0);
    }
    std::panic::set_hook(hook);
    assert!(e.state.failed);
    assert_eq!(names(e.outbound()).len(), 5);
}

#[test]
fn chat_events_reach_the_behaviour_once() {
    let mut e = engine(GameVersion::V1_16_5);
    join(&mut e);
    e.handle(Inbound::Chat(ChatMessage {
        rendered: None,
        json: r#"{"text":"hi"}"#.into(),
        position: ChatPosition::System,
        sender: None,
    }));
    let mut seen = Vec::new();
    let mut b = Script(|ctx: &mut TickContext<'_>| {
        seen.extend(ctx.events().chat.iter().map(ChatMessage::plain));
    });
    let t0 = Instant::now();
    e.tick(&mut b, t0);
    e.tick(&mut b, t0);
    let _ = b;
    assert_eq!(seen, ["hi"]);
}

/// Joining already dead (health 0, no death event): with the immediate-respawn rule the
/// tick asks to respawn (vanilla's screen check) until the respawn arrives; with the
/// death screen nothing is sent, the behaviour sees `died` and may call `respawn`.
#[test]
fn joining_dead_respawns_like_vanilla() {
    let mut versions = vec![
        (GameVersion::V1_8_9, false),
        (GameVersion::V1_12_2, false),
        (GameVersion::V1_16_5, true),
        (GameVersion::V26_1, true),
    ];
    #[cfg(feature = "v26_2")]
    versions.push((GameVersion::V26_2, true));
    #[cfg(feature = "v26_3")]
    versions.push((GameVersion::V26_3, true));
    #[cfg(feature = "v26_4")]
    versions.push((GameVersion::V26_4, true));
    for (v, rule) in versions {
        for immediate in [false, true] {
            let mut e = engine(v);
            join(&mut e);
            if rule {
                e.handle(Inbound::GameState {
                    reason: 11,
                    value: if immediate { 1.0 } else { 0.0 },
                });
            }
            e.handle(Inbound::Health(crate::common::Health {
                health: 0.0,
                food: 20,
                saturation: 5.0,
                ..crate::common::Health::default()
            }));
            let t0 = Instant::now();
            e.note_inbound(t0);
            let mut died = false;
            let mut b = Script(|ctx: &mut TickContext<'_>| died |= ctx.events().died);
            let mut respawns = 0;
            for _ in 0..3 {
                e.tick(&mut b, t0);
                respawns += e
                    .outbound()
                    .iter()
                    .filter(|o| matches!(o, Outbound::Respawn))
                    .count();
                e.outbound().clear();
            }
            let _ = b;
            assert!(died, "{v:?}");
            let want = if rule && immediate { 3 } else { 0 };
            assert_eq!(respawns, want, "{v:?} immediate {immediate}");
        }
    }
}

#[test]
fn immediate_respawn_1_16() {
    let mut e = engine(GameVersion::V1_16_5);
    join(&mut e);
    e.handle(Inbound::GameState {
        reason: 11,
        value: 1.0,
    });
    e.handle(Inbound::Death(crate::common::Death {
        entity_id: 7,
        killer_id: None,
        message: crate::common::ChatMessage::from_text(
            "Steve died".into(),
            ChatPosition::System,
            None,
        ),
    }));
    assert_eq!(e.outbound().as_slice(), [Outbound::Respawn]);
}

/// Left button on the floor: START, swings, FINISH, all before the tick's movement
/// packet; the broken block is predicted air and the player falls into the hole.
#[test]
fn dig_with_the_left_button() {
    let mut e = engine(GameVersion::V1_8_9);
    join(&mut e);
    let t0 = Instant::now();
    e.note_inbound(t0);
    let mut b = Script(|ctx: &mut TickContext<'_>| {
        ctx.set_aim(90.0, 89.5);
        let down = ctx.target().is_some_and(|t| {
            t.pos == ghast_protocol::BlockPos::new(8, 63, 8) && t.face == crate::Face::Up
        });
        ctx.set_buttons(Buttons {
            left: down,
            right: false,
        });
    });
    let mut ticks = Vec::new();
    for _ in 0..200 {
        e.tick(&mut b, t0);
        let n = names(e.outbound());
        assert_eq!(n.iter().filter(|x| x.starts_with('C')).count(), 1, "{n:?}");
        assert!(n.last().unwrap().starts_with('C'), "movement last: {n:?}");
        ticks.push(n);
    }
    let flat: Vec<&str> = ticks.iter().flatten().copied().collect();
    assert_eq!(
        flat.iter().filter(|x| **x == "block_dig").count(),
        2,
        "start + finish"
    );
    assert!(e.core.hands.broken == 1);
    // Stone by hand: not harvestable, 1 / 1.5 / 100 per tick -> 151 damage ticks.
    let start = ticks.iter().position(|t| t.contains(&"block_dig")).unwrap();
    let finish = ticks
        .iter()
        .rposition(|t| t.contains(&"block_dig"))
        .unwrap();
    assert_eq!(finish - start, 150);
    assert!(e.sim.block_query(8, 63, 8).unwrap().air);
    assert!(
        e.core.pose.pos.y < 64.0,
        "falls into the hole: {:?}",
        e.core.pose.pos
    );
}

/// `TickContext::hit_delay`: 5 right after a block broke under the held button, counted down
/// by the held ticks on a block, the next start once it is 0 (six ticks after the finish).
#[test]
fn hit_delay_after_a_held_finish() {
    let mut e = engine(GameVersion::V1_8_9);
    join(&mut e);
    let t0 = Instant::now();
    e.note_inbound(t0);
    let seen = std::cell::RefCell::new(Vec::new());
    let mut b = Script(|ctx: &mut TickContext<'_>| {
        // The floor block east of the feet, then the next one east (the crosshair moves on
        // to it in the same tick the first is gone).
        let first = ctx.world().block_query(9, 63, 8).is_some_and(|b| !b.air);
        ctx.set_aim(-90.0, if first { 58.3 } else { 39.0 });
        seen.borrow_mut().push(ctx.hit_delay());
        ctx.set_buttons(Buttons {
            left: true,
            right: false,
        });
    });
    let mut digs = Vec::new();
    for t in 0..400 {
        e.tick(&mut b, t0);
        for n in names(e.outbound()) {
            if n == "block_dig" {
                digs.push(t);
            }
        }
    }
    // The first block's start (an abort and a new start while the turn reaches it), its
    // finish 150 ticks later, the next block's start, its finish.
    let i = digs.iter().position(|&t| t > 100).expect("a finish");
    assert!(digs.len() > i + 1, "{digs:?}");
    let (finish, next) = (digs[i], digs[i + 1]);
    // (Ticks the behaviour did not run in, if any, come first.)
    let seen = seen.into_inner();
    let lag = 400 - seen.len();
    let five = seen.iter().position(|&d| d == 5);
    assert_eq!(five, Some(finish + 1 - lag), "{digs:?} lag {lag}");
    assert_eq!(next - finish, 6, "{digs:?}");
}

/// `TickView::outbound` lists the tick's packets (the left button's dig start among them,
/// ahead of the movement packet); `prediction_sequence` is what the wire reports, and the
/// modern wire counts the predicting packets.
#[test]
fn outbound_visible_to_the_behaviour() {
    use crate::version::ClientVersion;
    struct Watch {
        seen: Vec<Vec<Outbound>>,
        seq: Vec<Option<i32>>,
    }
    impl Behavior for Watch {
        fn tick(&mut self, ctx: &mut TickContext<'_>) {
            self.seq.push(ctx.prediction_sequence());
            ctx.set_aim(90.0, 89.5);
            let down = ctx.target().is_some_and(|t| t.face == crate::Face::Up);
            ctx.set_buttons(Buttons {
                left: down,
                right: false,
            });
        }
        fn after_tick(&mut self, view: &TickView<'_>) {
            self.seen.push(view.outbound().to_vec());
            assert_eq!(view.prediction_sequence(), *self.seq.last().unwrap());
        }
    }
    let mut e = engine(GameVersion::V1_8_9);
    join(&mut e);
    let t0 = Instant::now();
    e.note_inbound(t0);
    let mut b = Watch {
        seen: Vec::new(),
        seq: Vec::new(),
    };
    for t in 0..20 {
        e.note_sequence(Some(t));
        e.tick(&mut b, t0);
        assert_eq!(*e.outbound(), *b.seen.last().unwrap());
        e.outbound().clear();
    }
    assert_eq!(b.seq.last(), Some(&Some(19)));
    let dig = b
        .seen
        .iter()
        .find(|o| o.iter().any(|p| matches!(p, Outbound::Dig { .. })))
        .expect("a dig start");
    assert!(matches!(
        dig.iter()
            .find(|p| matches!(p, Outbound::Dig { .. }))
            .unwrap(),
        Outbound::Dig {
            status: crate::common::DigStatus::Start,
            face: crate::Face::Up,
            ..
        }
    ));
    assert!(matches!(dig.last(), Some(Outbound::Move(_))));
    // 26.1's wire: start and finish take a new number, abort does not.
    let mut wire = crate::version::Wire26_1::default();
    let mut enc = ghast_protocol::FrameEncoder::new();
    let dig = |status| Outbound::Dig {
        status,
        pos: ghast_protocol::BlockPos::new(1, 2, 3),
        face: crate::Face::Up,
    };
    use crate::common::DigStatus;
    assert_eq!(crate::version::V26_1::prediction_sequence(&wire), Some(0));
    for (s, want) in [
        (DigStatus::Start, 1),
        (DigStatus::Abort, 1),
        (DigStatus::Start, 2),
        (DigStatus::Finish, 3),
    ] {
        crate::version::V26_1::write_play(&mut enc, &dig(s), &mut wire).unwrap();
        assert_eq!(
            crate::version::V26_1::prediction_sequence(&wire),
            Some(want)
        );
    }
    assert_eq!(crate::version::V1_8::prediction_sequence(&()), None);
}

/// `dig_speed` is the left button's per-tick progress; `item_facts` the hands' facts.
#[test]
fn dig_speed_and_item_facts() {
    // 1.16.5 facts by name (its test chunk is empty).
    let mut e = engine(GameVersion::V1_16_5);
    join(&mut e);
    let t0 = Instant::now();
    e.note_inbound(t0);
    let mut b = Script(|ctx: &mut TickContext<'_>| {
        let id = |n: &str| i32::from(ghast_data::v1_16_5::Item::from_name(n).unwrap().id());
        let bread = ctx.item_facts(&ghast_inventory::Stack::new(id("bread"), 3, 0));
        assert!(bread.is_some_and(|f| f.food && f.usable && !f.places_block && f.count == 3));
        let dirt = ctx.item_facts(&ghast_inventory::Stack::new(id("dirt"), 1, 0));
        assert!(dirt.is_some_and(|f| f.places_block && !f.food));
    });
    e.tick(&mut b, t0);

    let mut e = engine(GameVersion::V1_8_9);
    join(&mut e);
    e.note_inbound(t0);
    let got = std::cell::Cell::new(None);
    let mut b = Script(|ctx: &mut TickContext<'_>| {
        let stone = ghast_protocol::BlockPos::new(8, 63, 8);
        let pick = ghast_inventory::Stack::new(278, 1, 0);
        let facts = ctx.item_facts(&pick).unwrap();
        assert!(!facts.places_block && !facts.food);
        got.set(Some((
            ctx.dig_speed(stone, None),
            ctx.dig_speed(stone, Some(&pick)),
            ctx.dig_speed(ghast_protocol::BlockPos::new(8, 64, 8), None),
            ctx.dig_speed(ghast_protocol::BlockPos::new(500, 63, 8), None),
        )));
        // By state: the same numbers on the ground (stone = 1 << 4, air = 0).
        if ctx.pose().on_ground {
            assert_eq!(
                ctx.dig_speed_of_state(1 << 4, None),
                ctx.dig_speed(stone, None)
            );
            assert_eq!(
                ctx.dig_speed_of_state(1 << 4, Some(&pick)),
                ctx.dig_speed(stone, Some(&pick))
            );
            assert_eq!(ctx.dig_speed_of_state(0, Some(&pick)), Some(0.0));
            // Bedrock: unbreakable; an id past the last block: none.
            assert_eq!(ctx.dig_speed_of_state(7 << 4, Some(&pick)), Some(0.0));
            assert_eq!(ctx.dig_speed_of_state(4095 << 4, None), None);
            let snap = ctx.dig_snapshot().expect("snapshot");
            let facts = ctx.item_facts(&pick);
            for r in (0..(4096u32 << 4)).step_by(5) {
                assert_eq!(snap.speed(r, None), ctx.dig_speed_of_state(r, None), "{r}");
                assert_eq!(
                    snap.speed(r, facts.as_ref()),
                    ctx.dig_speed_of_state(r, Some(&pick)),
                    "{r}"
                );
            }
        }
    });
    // Land first (in the air the progress is ÷5).
    for _ in 0..40 {
        e.tick(&mut b, t0);
    }
    assert!(e.core.pose.on_ground, "{:?}", e.core.pose);
    let (hand, pick, air, unloaded) = got.get().expect("ticked");
    // Stone by hand: not harvestable, 1 / 1.5 / 100 per tick (the 150 ticks of
    // `dig_with_the_left_button`).
    assert_eq!(hand, Some(1.0 / 1.5 / 100.0));
    // Diamond pickaxe: speed 8, harvestable: 8 / 1.5 / 30.
    assert_eq!(pick, Some(8.0 / 1.5 / 30.0));
    assert_eq!(air, Some(0.0));
    assert_eq!(unloaded, None);

    // 26.4 by state: on the ground whatever the pose (the jar's destroy progress).
    #[cfg(feature = "v26_4")]
    {
        use ghast_data::v26_4::{BlockState, Item};
        let mut e = engine(GameVersion::V26_4);
        join(&mut e);
        e.note_inbound(t0);
        let ran = std::cell::Cell::new(false);
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            let raw = |s: &str| u32::from(BlockState::parse(s).unwrap().id());
            let pick = Item::from_name("diamond_pickaxe").unwrap().id();
            let pick = ghast_inventory::Stack::new(i32::from(pick), 1, 0);
            let stone = raw("stone");
            assert_eq!(ctx.dig_speed_of_state(stone, None), Some(1.0 / 1.5 / 100.0));
            assert_eq!(
                ctx.dig_speed_of_state(stone, Some(&pick)),
                Some(8.0 / 1.5 / 30.0)
            );
            assert_eq!(ctx.dig_speed_of_state(raw("bedrock"), None), Some(0.0));
            assert_eq!(ctx.dig_speed_of_state(u32::from(u16::MAX), None), None);
            // The snapshot answers alike, for every state.
            let snap = ctx.dig_snapshot().expect("snapshot");
            let facts = ctx.item_facts(&pick);
            for r in (0..30_000u32).step_by(7) {
                assert_eq!(snap.speed(r, None), ctx.dig_speed_of_state(r, None), "{r}");
                assert_eq!(
                    snap.speed(r, facts.as_ref()),
                    ctx.dig_speed_of_state(r, Some(&pick)),
                    "{r}"
                );
            }
            assert_eq!(ctx.dig_snapshot(), Some(snap));
            ran.set(true);
        });
        e.tick(&mut b, t0);
        assert!(ran.get());
    }
}

/// `place` is refused unless the sent look is on the face; then C08 + C0A before the
/// movement packet.
#[test]
fn place_needs_the_sent_look() {
    let mut e = engine(GameVersion::V1_8_9);
    join(&mut e);
    let t0 = Instant::now();
    e.note_inbound(t0);
    let floor = ghast_protocol::BlockPos::new(8, 63, 8);
    let mut results = Vec::new();
    let mut b = Script(|ctx: &mut TickContext<'_>| {
        ctx.set_aim(90.0, 89.5);
        results.push(ctx.place(floor, crate::Face::Up, Vec3::new(8.5, 64.0, 8.5)));
    });
    // Torches in the selected hotbar slot (window 0 slot 36): a full block would go into
    // the player's own box, which the 1.8 client does not even send.
    e.core
        .inv
        .on_set_slot(0, 36, Some(ghast_inventory::Stack::new(50, 64, 0)));
    let mut placed_tick = None;
    for i in 0..20 {
        e.tick(&mut b, t0);
        let n = names(e.outbound());
        if n.contains(&"block_place") {
            assert_eq!(n[..2], ["block_place", "swing"], "{n:?}");
            placed_tick.get_or_insert(i);
        }
    }
    let _ = b;
    let first = results.iter().position(|r| *r).unwrap();
    assert!(first > 3, "refused while still turning");
    assert_eq!(placed_tick, Some(first));
    assert_eq!(e.core.inv.held().map(|s| s.id()), Some(50));
}

#[test]
fn sneak_action_order() {
    let mut e = engine(GameVersion::V1_8_9);
    join(&mut e);
    let mut b = Script(|ctx: &mut TickContext<'_>| {
        ctx.set_controls(Controls {
            sneak: true,
            ..Controls::default()
        });
    });
    e.tick(&mut b, Instant::now());
    let out = std::mem::take(e.outbound());
    assert_eq!(
        out[0],
        Outbound::EntityAction {
            entity_id: 7,
            action: EntityAction::StartSneaking
        }
    );
    assert!(matches!(out[1], Outbound::Move(_)));
}

/// Block changes reach the behaviour once, in arrival order, only when asked for.
#[test]
fn block_updates_per_version() {
    use ghast_protocol::BlockPos;
    for &v in GameVersion::ALL.iter().filter(|v| v.enabled()) {
        let mut e = engine(v);
        join(&mut e);
        e.sim.collect_block_updates(true);
        let t0 = Instant::now();
        e.note_inbound(t0);
        let raws = match v.instance() {
            GameVersion::V1_8_9 => {
                use ghast_protocol::v1_8::play::clientbound as cb;
                vec![
                    RawPacket::from_packet(&cb::BlockChange {
                        location: BlockPos::new(3, 63, 4),
                        r#type: 59 << 4 | 7,
                    })
                    .unwrap(),
                    RawPacket::from_packet(&cb::MultiBlockChange {
                        chunk_x: 0,
                        chunk_z: 0,
                        records: vec![cb::MultiBlockChangeRecords {
                            horizontal_pos: 5 << 4 | 6,
                            y: 62,
                            block_id: 60 << 4 | 7,
                        }],
                    })
                    .unwrap(),
                ]
            }
            GameVersion::V1_12_2 => {
                use ghast_protocol::v1_12_2::play::clientbound as cb;
                vec![
                    RawPacket::from_packet(&cb::BlockChange {
                        location: BlockPos::new(3, 63, 4),
                        r#type: 59 << 4 | 7,
                    })
                    .unwrap(),
                    RawPacket::from_packet(&cb::MultiBlockChange {
                        chunk_x: 0,
                        chunk_z: 0,
                        records: vec![cb::MultiBlockChangeRecords {
                            horizontal_pos: 5 << 4 | 6,
                            y: 62,
                            block_id: 60 << 4 | 7,
                        }],
                    })
                    .unwrap(),
                ]
            }
            GameVersion::V26_1 => {
                use ghast_protocol::v26_1::play::clientbound as cb;
                // Section y = -1 (20-bit two's complement), local x 5 z 6 y 14.
                let local = (5 << 8 | 6 << 4 | 14) as i64;
                vec![
                    RawPacket::from_packet(&cb::BlockChange {
                        location: BlockPos::new(3, 63, 4),
                        r#type: 1,
                    })
                    .unwrap(),
                    RawPacket::from_packet(&cb::MultiBlockChange {
                        chunk_coordinates: cb::MultiBlockChangeChunkCoordinates {
                            x: 0,
                            z: 0,
                            y: -1,
                        },
                        records: vec![9 << 12 | local],
                    })
                    .unwrap(),
                ]
            }
            #[cfg(feature = "v26_2")]
            GameVersion::V26_2 => {
                use ghast_protocol::v26_2::play::clientbound as cb;
                // Section y = -1 (20-bit two's complement), local x 5 z 6 y 14.
                let local = (5 << 8 | 6 << 4 | 14) as i64;
                vec![
                    RawPacket::from_packet(&cb::BlockChange {
                        location: BlockPos::new(3, 63, 4),
                        r#type: 1,
                    })
                    .unwrap(),
                    RawPacket::from_packet(&cb::MultiBlockChange {
                        chunk_coordinates: cb::MultiBlockChangeChunkCoordinates {
                            x: 0,
                            z: 0,
                            y: -1,
                        },
                        records: vec![9 << 12 | local],
                    })
                    .unwrap(),
                ]
            }
            #[cfg(feature = "v26_3")]
            GameVersion::V26_3 => {
                use ghast_protocol::v26_3::play::clientbound as cb;
                // Section y = -1 (20-bit two's complement), local x 5 z 6 y 14.
                let local = (5 << 8 | 6 << 4 | 14) as i64;
                vec![
                    RawPacket::from_packet(&cb::BlockChange {
                        location: BlockPos::new(3, 63, 4),
                        r#type: 1,
                    })
                    .unwrap(),
                    RawPacket::from_packet(&cb::MultiBlockChange {
                        chunk_coordinates: cb::MultiBlockChangeChunkCoordinates {
                            x: 0,
                            z: 0,
                            y: -1,
                        },
                        records: vec![9 << 12 | local],
                    })
                    .unwrap(),
                ]
            }
            #[cfg(feature = "v26_4")]
            GameVersion::V26_4 => {
                use ghast_protocol::v26_4::play::clientbound as cb;
                // Section y = -1 (20-bit two's complement), local x 5 z 6 y 14.
                let local = (5 << 8 | 6 << 4 | 14) as i64;
                vec![
                    RawPacket::from_packet(&cb::BlockChange {
                        location: BlockPos::new(3, 63, 4),
                        r#type: 1,
                    })
                    .unwrap(),
                    RawPacket::from_packet(&cb::MultiBlockChange {
                        chunk_coordinates: cb::MultiBlockChangeChunkCoordinates {
                            x: 0,
                            z: 0,
                            y: -1,
                        },
                        records: vec![9 << 12 | local],
                    })
                    .unwrap(),
                ]
            }
            _ => {
                use ghast_protocol::v1_16_5::play::clientbound as cb;
                // Section y = -1 (20-bit two's complement), local x 5 z 6 y 14.
                let local = (5 << 8 | 6 << 4 | 14) as i64;
                vec![
                    RawPacket::from_packet(&cb::BlockChange {
                        location: BlockPos::new(3, 63, 4),
                        r#type: 1,
                    })
                    .unwrap(),
                    RawPacket::from_packet(&cb::MultiBlockChange {
                        chunk_coordinates: cb::MultiBlockChangeChunkCoordinates {
                            x: 0,
                            z: 0,
                            y: 0xF_FFFF,
                        },
                        not_trust_edges: false,
                        records: vec![9 << 12 | local],
                    })
                    .unwrap(),
                ]
            }
        };
        for raw in &raws {
            e.sim.world_packet(raw).unwrap();
        }
        let mut seen = Vec::new();
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            seen.push(ctx.events().block_updates.clone());
        });
        e.tick(&mut b, t0);
        e.tick(&mut b, t0);
        let _ = b;
        let want = match v.instance() {
            GameVersion::V1_8_9 | GameVersion::V1_12_2 => vec![
                (BlockPos::new(3, 63, 4), 59 << 4 | 7),
                (BlockPos::new(5, 62, 6), 60 << 4 | 7),
            ],
            _ => vec![(BlockPos::new(3, 63, 4), 1), (BlockPos::new(5, -2, 6), 9)],
        };
        assert_eq!(seen, [want, Vec::new()], "{v:?}");

        // Not collected when not asked for.
        e.sim.collect_block_updates(false);
        e.sim.world_packet(&raws[0]).unwrap();
        let mut n = usize::MAX;
        let mut b = Script(|ctx: &mut TickContext<'_>| n = ctx.events().block_updates.len());
        e.tick(&mut b, t0);
        let _ = b;
        assert_eq!(n, 0);
    }
}

/// `set_flying` sends the abilities packet before the move, only when allowed and changed.
#[test]
fn set_flying_needs_may_fly() {
    for &v in GameVersion::ALL.iter().filter(|v| v.enabled()) {
        let mut e = engine(v);
        join(&mut e);
        let t0 = Instant::now();
        e.note_inbound(t0);
        // In the air (flight ends on landing, like vanilla).
        e.handle(Inbound::Teleport(Teleport {
            x: 8.5,
            y: 70.0,
            z: 8.5,
            yaw: 90.0,
            pitch: 0.0,
            flags: 0,
            teleport_id: Some(2),
            ..Default::default()
        }));
        e.outbound().clear();
        let mut b = Script(|ctx: &mut TickContext<'_>| ctx.set_flying(true));
        e.tick(&mut b, t0);
        assert!(!names(e.outbound()).contains(&"abilities"), "{v:?}");
        assert!(!e.core.pose.flying);
        e.handle(Inbound::Abilities(Abilities {
            flags: 4,
            ..Abilities::default()
        }));
        e.tick(&mut b, t0);
        let out = std::mem::take(e.outbound());
        assert_eq!(
            out[0],
            Outbound::Abilities {
                flags: 6,
                flying_speed: 0.05,
                walking_speed: 0.1
            },
            "{v:?}"
        );
        assert!(matches!(out[1], Outbound::Move(_)), "{out:?}");
        assert!(e.core.pose.flying && e.core.sent.flying);
        // Already flying: nothing more.
        e.tick(&mut b, t0);
        assert!(!names(e.outbound()).contains(&"abilities"));
        let _ = b;
    }
}

/// 1.12.2 runs the vanilla-exact physics: the player is added to its chunk on the first
/// tick (nothing sent), then walks on the stone floor and sends its moves; standing still
/// sends no idle on-ground packets (1.9+).
#[test]
fn v1_12_2_walks_with_physics() {
    let mut e = engine(GameVersion::V1_12_2);
    join(&mut e);
    let t0 = Instant::now();
    e.note_inbound(t0);
    let mut idle = Script(|_: &mut TickContext<'_>| {});
    e.tick(&mut idle, t0);
    assert!(
        !names(e.outbound())
            .iter()
            .any(|n| matches!(*n, "C04" | "C06"))
    );
    for _ in 0..5 {
        e.tick(&mut idle, t0);
    }
    e.outbound().clear();
    let start = e.core.pose.pos;
    assert!(e.core.pose.on_ground, "{:?}", e.core.pose);
    let mut walk = Script(|ctx: &mut TickContext<'_>| {
        ctx.set_controls(crate::common::Controls {
            forward: true,
            ..Default::default()
        });
    });
    for _ in 0..10 {
        e.tick(&mut walk, t0);
    }
    let _ = walk;
    let moved = names(e.outbound());
    assert!(
        moved.iter().any(|n| matches!(*n, "C04" | "C06")),
        "{moved:?}"
    );
    // Yaw 90 faces -X.
    assert!(e.core.pose.pos.x < start.x - 0.5, "{:?}", e.core.pose.pos);
    assert_eq!(e.core.pose.pos.y, 64.0);
    let mut stop = Script(|ctx: &mut TickContext<'_>| {
        ctx.set_controls(crate::common::Controls::default());
    });
    for _ in 0..30 {
        e.tick(&mut stop, t0);
    }
    e.outbound().clear();
    for _ in 0..5 {
        e.tick(&mut stop, t0);
    }
    let _ = (idle, stop);
    // No idle on-ground packets; at most the position refresh every 20 ticks.
    let still = names(e.outbound());
    assert!(still.len() <= 1 && !still.contains(&"C03"), "{still:?}");
}

/// A behaviour that reports `running() == false` is not ticked again.
#[test]
fn finished_behaviour_is_not_ticked() {
    struct Three(std::rc::Rc<std::cell::Cell<u32>>);
    impl Behavior for Three {
        fn tick(&mut self, _ctx: &mut TickContext<'_>) {
            self.0.set(self.0.get() + 1);
        }
        fn running(&self) -> bool {
            self.0.get() < 3
        }
    }
    let ticks = std::rc::Rc::new(std::cell::Cell::new(0));
    let mut e = engine(GameVersion::V1_8_9);
    join(&mut e);
    let t0 = Instant::now();
    e.note_inbound(t0);
    let mut b: Box<dyn Behavior> = Box::new(Three(ticks.clone()));
    for _ in 0..10 {
        e.tick(&mut b, t0);
        // The player keeps sending its movement packet.
        let out = std::mem::take(e.outbound());
        assert!(
            out.iter().any(|o| matches!(o, Outbound::Move(_))),
            "{out:?}"
        );
    }
    assert_eq!(
        ticks.get(),
        3,
        "not ticked after running() == false (through the Box)"
    );
}

/// A turn that would take the crosshair off a block placed this tick waits one tick.
#[test]
fn turn_held_on_a_place_tick() {
    let mut e = engine(GameVersion::V1_8_9);
    join(&mut e);
    let t0 = Instant::now();
    e.note_inbound(t0);
    e.core
        .inv
        .on_set_slot(0, 36, Some(ghast_inventory::Stack::new(50, 64, 0)));
    let floor = ghast_protocol::BlockPos::new(8, 63, 8);
    let mut tick = 0;
    let mut placed_at = None;
    let mut pitches = Vec::new();
    let mut b = Script(|ctx: &mut TickContext<'_>| {
        tick += 1;
        if placed_at.is_none() {
            ctx.set_aim(90.0, 89.5);
            if ctx.place(floor, crate::Face::Up, Vec3::new(8.5, 64.0, 8.5)) {
                placed_at = Some(tick);
                // Look up on the same tick: held back.
                ctx.set_aim(90.0, -60.0);
            }
        } else {
            ctx.set_aim(90.0, -60.0);
        }
        pitches.push(ctx.pose().pitch);
    });
    for _ in 0..30 {
        e.tick(&mut b, t0);
        e.outbound().clear();
    }
    let _ = b;
    let p = placed_at.expect("placed");
    assert_eq!(e.core.held_turns, 1);
    // Pose at the start of the tick after the place: still the place look.
    assert_eq!(pitches[p], pitches[p - 1], "{pitches:?}");
    assert!(pitches[p + 1] < pitches[p], "{pitches:?}");
}

/// `click` returns the ticket its confirm carries.
#[test]
fn click_ticket_matches_the_confirm() {
    let mut e = engine(GameVersion::V1_8_9);
    join(&mut e);
    let t0 = Instant::now();
    e.note_inbound(t0);
    e.core
        .inv
        .on_set_slot(0, 36, Some(ghast_inventory::Stack::new(50, 64, 0)));
    let mut ticket = None;
    let mut n = 0;
    let mut b = Script(|ctx: &mut TickContext<'_>| {
        n += 1;
        if n == 1 {
            ctx.open_inventory().unwrap();
        } else if ticket.is_none() {
            ticket = ctx
                .click(ghast_inventory::Click::Pickup {
                    slot: 36,
                    right: false,
                })
                .ok();
        }
    });
    for _ in 0..3 {
        e.tick(&mut b, t0);
    }
    let _ = b;
    let t = ticket.expect("click sent");
    assert_eq!(t.window_id, 0);
    assert!(t.matches(&ghast_inventory::ClickResult::new(
        0,
        t.action,
        ghast_inventory::ClickOutcome::Accepted,
    )));
}

/// 1.8 planting uses the seed at once (vanilla `SeedItem.use` on the client), seeds on
/// stone keep the stack; a torch on stone goes on at once too (the 1.8.9 right-click
/// rules, `ghast_data::v1_8::place`).
#[test]
fn planting_uses_the_seed_at_once() {
    use ghast_protocol::v1_8::play::clientbound as cb;
    for (soil, item, used) in [
        (60 << 4 | 7, 295, true),
        (1 << 4, 295, false),
        (1 << 4, 50, true),
    ] {
        let mut e = engine(GameVersion::V1_8_9);
        join(&mut e);
        let t0 = Instant::now();
        e.note_inbound(t0);
        let floor = ghast_protocol::BlockPos::new(8, 63, 8);
        let raw = RawPacket::from_packet(&cb::BlockChange {
            location: floor,
            r#type: soil,
        })
        .unwrap();
        e.sim.world_packet(&raw).unwrap();
        e.core
            .inv
            .on_set_slot(0, 36, Some(ghast_inventory::Stack::new(item, 64, 0)));
        let mut done = false;
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            ctx.set_aim(90.0, 89.5);
            if !done {
                done = ctx.place(floor, crate::Face::Up, Vec3::new(8.5, 64.0, 8.5));
            }
        });
        let mut sent = None;
        for _ in 0..20 {
            e.tick(&mut b, t0);
            for o in e.outbound().drain(..) {
                if let Outbound::Place { held, .. } = o {
                    sent = held.map(|h| h.count());
                }
            }
        }
        let _ = b;
        assert_eq!(sent, Some(64), "the packet carries the stack before use");
        let left = e.core.inv.held().map(|s| s.count());
        assert_eq!(
            left,
            Some(if used { 63 } else { 64 }),
            "soil {soil} item {item}"
        );
    }
}

/// `planned_look` is the look the movement step then uses: a plain turn, a turn held on a
/// place tick, no aim; and it leaves the rotation's budget alone.
#[test]
fn planned_look_is_the_next_look() {
    let mut e = engine(GameVersion::V1_8_9);
    join(&mut e);
    let t0 = Instant::now();
    e.note_inbound(t0);
    e.core
        .inv
        .on_set_slot(0, 36, Some(ghast_inventory::Stack::new(50, 64, 0)));
    let floor = ghast_protocol::BlockPos::new(8, 63, 8);
    let mut n = 0;
    let mut placed = false;
    let mut plans: Vec<(f32, f32)> = Vec::new();
    let mut b = Script(|ctx: &mut TickContext<'_>| {
        n += 1;
        if n % 5 == 0 {
            // No aim this tick: the current look.
        } else if !placed {
            ctx.set_aim(90.0, 89.5);
            if ctx.place(floor, crate::Face::Up, Vec3::new(8.5, 64.0, 8.5)) {
                placed = true;
                ctx.set_aim(90.0, -60.0);
            }
        } else {
            ctx.set_aim(150.0, -60.0);
        }
        // Asking twice changes nothing.
        let p = ctx.planned_look();
        assert_eq!(p, ctx.planned_look());
        plans.push(p);
    });
    let mut looks = Vec::new();
    for _ in 0..40 {
        e.tick(&mut b, t0);
        e.outbound().clear();
        looks.push((e.core.pose.yaw, e.core.pose.pitch));
    }
    let _ = b;
    assert!(placed);
    assert_eq!(e.core.test_held_turns(), 1);
    assert_eq!(plans, looks);
}

/// A teleport event keeps the sent pose from before the overwrite, the raw values and the
/// resolved pose.
#[test]
fn teleport_event_has_the_sent_pose_before() {
    for &v in GameVersion::ALL.iter().filter(|v| v.enabled()) {
        let mut e = engine(v);
        join(&mut e);
        let t0 = Instant::now();
        e.note_inbound(t0);
        let mut seen = Vec::new();
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            seen.extend(ctx.events().teleports.iter().copied());
        });
        e.tick(&mut b, t0);
        let sent = e.core.sent;
        // Relative yaw +30, absolute position.
        let tp = Teleport {
            x: 10.5,
            y: 64.0,
            z: 8.5,
            yaw: 30.0,
            pitch: 0.0,
            flags: crate::common::teleport_flags::YAW,
            teleport_id: Some(9),
            relative: crate::common::teleport_flags::YAW as u32,
            ..Default::default()
        };
        e.handle(Inbound::Teleport(tp));
        e.tick(&mut b, t0);
        e.tick(&mut b, t0);
        let _ = b;
        // The spawn position first (join), then ours, each once.
        assert_eq!(seen.len(), 2, "{v:?}");
        let ev = seen[1];
        assert_eq!(ev.teleport, tp);
        assert_eq!(ev.sent_before, sent);
        assert_eq!(ev.after.pos, Vec3::new(10.5, 64.0, 8.5));
        assert_eq!(ev.after.yaw, sent.yaw + 30.0, "{v:?}");
    }
}

/// A container the server opened and the behaviour closed (`close_window`) no longer
/// holds the mouse: the left button digs again (both versions). While it is open the
/// buttons are up.
#[test]
fn closed_window_frees_the_buttons() {
    for &v in GameVersion::ALL.iter().filter(|v| v.enabled()) {
        let mut e = engine(v);
        join(&mut e);
        let t0 = Instant::now();
        e.note_inbound(t0);
        if v.instance() == GameVersion::V1_16_5 {
            // The 1.16 test chunk is all air: put a stone floor under the player.
            use ghast_protocol::v1_16_5::play::clientbound as cb;
            let raw = RawPacket::from_packet(&cb::BlockChange {
                location: ghast_protocol::BlockPos::new(8, 63, 8),
                r#type: 1,
            })
            .unwrap();
            e.sim.world_packet(&raw).unwrap();
        }
        e.core.inv.on_open_window(
            5,
            Some(ghast_inventory::WindowKind::Chest { rows: 3 }),
            "Vault".into(),
        );
        e.handle(Inbound::OpenWindow(5));
        // Something on the cursor: vanilla's client-side close drops it (the server
        // throws it out), so the client forgets it too.
        e.core
            .inv
            .on_set_slot(-1, -1, Some(ghast_inventory::Stack::new(1, 3, 0)));
        let mut n = 0;
        let mut closed_at = None;
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            n += 1;
            ctx.set_aim(90.0, 89.5);
            ctx.set_buttons(Buttons {
                left: true,
                right: false,
            });
            if n == 15 {
                assert!(ctx.inventory().cursor().is_some());
                ctx.close_window().unwrap();
                assert_eq!(ctx.open_window(), None);
                let inv = ctx.inventory();
                assert!(!inv.gui_open() && inv.window().is_none() && inv.cursor().is_none());
                closed_at = Some(n);
            }
        });
        let mut first_dig = None;
        for i in 1..=30 {
            e.tick(&mut b, t0);
            let out = std::mem::take(e.outbound());
            if first_dig.is_none()
                && out.iter().any(|o| {
                    matches!(
                        o,
                        Outbound::Dig {
                            status: crate::common::DigStatus::Start,
                            ..
                        }
                    )
                })
            {
                first_dig = Some(i);
            }
        }
        let _ = b;
        assert_eq!(closed_at, Some(15));
        let d = first_dig.unwrap_or_else(|| panic!("{v:?}: no dig after the close"));
        // The hands run after the behaviour: the closing tick already digs.
        assert!(d >= 15, "{v:?}: dug at tick {d} with the window open");
    }
}

/// `swings` counts every arm swing: the behaviour's, an action's and the held button's.
#[test]
fn swings_count_every_arm_swing() {
    let mut e = engine(GameVersion::V1_8_9);
    join(&mut e);
    let t0 = Instant::now();
    e.note_inbound(t0);
    let mut n = 0;
    let mut seen = Vec::new();
    let mut b = Script(|ctx: &mut TickContext<'_>| {
        n += 1;
        ctx.set_aim(90.0, 89.5);
        if n == 1 {
            ctx.swing();
            ctx.swing();
        }
        if n == 20 {
            // Hold the left button on the stone floor: a swing every tick while digging.
            ctx.set_buttons(Buttons {
                left: true,
                right: false,
            });
        }
        seen.push(ctx.swings());
    });
    let mut sent = 0u64;
    for _ in 0..30 {
        e.tick(&mut b, t0);
        sent += count_swings(&std::mem::take(e.outbound()));
    }
    let _ = b;
    assert_eq!(seen[0], 2, "this tick's own swings count at once");
    assert!(sent > 10, "the held button swings: {sent}");
    // The last reading misses only the hands' swing of the last tick.
    assert_eq!(*seen.last().unwrap() + 1, sent);
    assert_eq!(e.core.swings, sent);
}

/// `WorldView::column` gives the stored column; light and biomes only when configured.
#[test]
fn column_view_and_world_config() {
    for config in [
        None,
        Some(
            ghast_world::WorldConfig::default()
                .with_biomes(true)
                .with_light(true),
        ),
    ] {
        let sim = crate::sim::Sim18::with(&crate::sim::SimOptions {
            world: config,
            ..crate::sim::SimOptions::default()
        });
        let mut e = Engine::new(opts(GameVersion::V1_8_9), Box::new(sim) as Box<dyn Sim>);
        join(&mut e);
        let w: &dyn WorldView = &e.sim;
        let col = w.column(0, 0).expect("loaded");
        assert_eq!(u32::from(col.raw(8, 63, 8)), w.raw_block(8, 63, 8).unwrap());
        assert_eq!(col.raw(8, 63, 8), 1 << 4);
        assert!(w.column(5, 5).is_none());
        let light = col.sky_light(8, 63, 8);
        assert_eq!(light.is_some(), config.is_some(), "{config:?}");
        let biomes = !matches!(col.biomes(), ghast_world::Biomes::None);
        assert_eq!(biomes, config.is_some(), "{config:?}");
        // The typed reads agree with the column.
        assert_eq!(w.sky_light(8, 63, 8), light);
        assert_eq!(w.block_light(8, 63, 8), col.block_light(8, 63, 8));
        let biome = w.biome_at(8, 63, 8);
        assert_eq!(biome.is_some(), config.is_some());
        if let (Some(id), ghast_world::Biomes::Legacy(b)) = (biome, col.biomes()) {
            assert_eq!(id, u16::from(b[8 << 4 | 8]));
        }
        assert_eq!(w.biome_name(1), Some("plains"));
        assert_eq!(w.biome_at(5 * 16, 63, 5 * 16), None, "not loaded");
        assert_eq!(w.sky_light(5 * 16, 63, 5 * 16), None);
        // Every version keeps the border.
        let border = w.border().expect("kept");
        assert_eq!(border.center(), (0.0, 0.0));
    }
}

/// `after_tick` runs after the movement step with the sent pose, also once the behaviour
/// finished; a panic there stops the behaviour only.
#[test]
fn after_tick_sees_the_sent_pose() {
    struct Obs {
        n: u32,
        views: Vec<(u64, Pose, u64)>,
    }
    impl Behavior for Obs {
        fn tick(&mut self, ctx: &mut TickContext<'_>) {
            self.n += 1;
            ctx.set_aim(150.0, 10.0);
            ctx.set_controls(Controls {
                forward: true,
                ..Controls::default()
            });
        }
        fn running(&self) -> bool {
            self.n < 5
        }
        fn after_tick(&mut self, view: &TickView<'_>) {
            self.views.push((view.tick(), *view.sent(), view.swings()));
            assert!(view.world().is_column_loaded(0, 0));
            assert_eq!(view.version(), GameVersion::V1_8_9);
        }
    }
    let mut e = engine(GameVersion::V1_8_9);
    join(&mut e);
    let t0 = Instant::now();
    e.note_inbound(t0);
    let mut b = Obs {
        n: 0,
        views: Vec::new(),
    };
    let mut sent = Vec::new();
    for _ in 0..10 {
        e.tick(&mut b, t0);
        e.outbound().clear();
        sent.push(e.core.sent);
    }
    assert_eq!(b.n, 5);
    assert_eq!(b.views.len(), 10, "also after the behaviour finished");
    for (i, (_, p, _)) in b.views.iter().enumerate() {
        assert_eq!(*p, sent[i]);
    }
    assert_ne!(
        b.views[0].1.yaw, b.views[4].1.yaw,
        "the view follows the turn"
    );
}

/// With block entities on, a 1.8 sign update reaches the column (and the packet passes the
/// filter); off by default.
#[test]
fn block_entities_follow_the_world_config() {
    use ghast_protocol::v1_8::play::clientbound as cb;
    for on in [false, true] {
        let sim = crate::sim::Sim18::with(&crate::sim::SimOptions {
            world: on.then(|| ghast_world::WorldConfig::default().with_block_entities(true)),
            ..crate::sim::SimOptions::default()
        });
        assert_eq!(sim.world_packet_ids().contains(&cb::id::UPDATE_SIGN), on);
        let mut e = Engine::new(opts(GameVersion::V1_8_9), Box::new(sim) as Box<dyn Sim>);
        join(&mut e);
        let raw = RawPacket::from_packet(&cb::UpdateSign {
            location: ghast_protocol::BlockPos::new(3, 64, 4),
            text1: "\"Hello\"".into(),
            text2: "\"\"".into(),
            text3: "\"\"".into(),
            text4: "\"\"".into(),
        })
        .unwrap();
        e.sim.world_packet(&raw).unwrap();
        let w: &dyn WorldView = &e.sim;
        let be = w.column(0, 0).unwrap().block_entity(3, 64, 4);
        assert_eq!(be.is_some(), on, "{be:?}");
        assert_eq!(w.block_entity_at(3, 64, 4), be);
    }
}
