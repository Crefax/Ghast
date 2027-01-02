//! Packets the client answers or takes note of by itself (`Engine::handle`): pings, chunk batches,
//! cookies, the server's turn, resource packs through the engine, the chat session's announcement,
//! windows, dialogs, and the packets that are somebody else's to handle; and the limits of the
//! event lists that wait for the behaviour.

use super::tests::{Script, engine, join, opts};
use super::*;
use crate::common::{ChatPosition, Death};
use crate::packs::{PackConfig, PackFacts, PackSetup, PackTiming, ResourcePackOffer};
use crate::packs::{PackStatus, ResourcePackEvent, ResourcePackPolicy};
use uuid::Uuid;

/// Every version of the engine tests.
pub(super) fn all_versions() -> Vec<GameVersion> {
    #[allow(unused_mut)]
    let mut v = vec![
        GameVersion::V1_8_9,
        GameVersion::V1_12_2,
        GameVersion::V1_16_5,
        GameVersion::V26_1,
    ];
    #[cfg(feature = "v26_2")]
    v.push(GameVersion::V26_2);
    #[cfg(feature = "v26_3")]
    v.push(GameVersion::V26_3);
    #[cfg(feature = "v26_4")]
    v.push(GameVersion::V26_4);
    v
}

pub(super) fn modern_versions() -> Vec<GameVersion> {
    let mut v = all_versions();
    v.retain(|v| v.caps().configuration_state);
    v
}

/// In the world, on the ground and past the level-load gate, nothing left to send.
pub(super) fn settled(mut e: Engine<Box<dyn Sim>>) -> Engine<Box<dyn Sim>> {
    join(&mut e);
    if e.core.opts.caps.version == GameVersion::V1_16_5 {
        // (`join` loads empty columns there)
        for (x, z) in (-1..=1).flat_map(|x| (-1..=1).map(move |z| (x, z))) {
            let ground = crate::sim::test_chunks::v1_16_5_ground(x, z);
            e.sim.world_packet(&ground).unwrap();
        }
    }
    for _ in 0..3 {
        run(&mut e, |_| {});
    }
    e
}

/// One tick of `f` as the behaviour; what it and the tick sent.
pub(super) fn run(
    e: &mut Engine<Box<dyn Sim>>,
    f: impl FnMut(&mut TickContext<'_>),
) -> Vec<Outbound> {
    let now = Instant::now();
    e.note_inbound(now);
    e.tick(&mut Script(f), now);
    std::mem::take(e.outbound())
}

/// What a packet makes the client send at once.
fn answer(e: &mut Engine<Box<dyn Sim>>, p: Inbound) -> Vec<Outbound> {
    e.outbound().clear();
    e.handle(p);
    std::mem::take(e.outbound())
}

/// `ClientCommonPacketListener`: a ping is answered with its id, a cookie request with "no value"
/// (the wire layer fills in a stored one), each at once.
#[test]
fn pings_and_cookie_requests_are_answered() {
    for v in all_versions() {
        let mut e = settled(engine(v));
        for id in [0, -5, i32::MAX] {
            assert_eq!(answer(&mut e, Inbound::Ping(id)), [Outbound::Pong(id)]);
        }
        let key = ghast_protocol::types::ByteString::from_static("a:b");
        assert_eq!(
            answer(&mut e, Inbound::CookieRequest(key.clone())),
            [Outbound::CookieResponse { key, value: None }],
            "{v:?}"
        );
    }
}

/// `onEntityAnimation` / `handleAnimate` up to 26.2: the server's swing of our own arm goes back as
/// our swing packet; other entities' swings and the other animations do not. 26.3 has no swing
/// animation (its 0 is the wake-up).
#[test]
fn the_servers_swing_of_our_arm_is_sent_back() {
    use crate::version::ClientVersion;
    let packet = |id: u8, action: u8| {
        ghast_protocol::RawPacket::new(0, bytes::Bytes::copy_from_slice(&[id, action]))
    };
    for v in all_versions() {
        let mut e = settled(engine(v));
        let sends = v.caps().sends_swing;
        let wake = if sends { 2 } else { 0 };
        let mut sent = |id: u8, action: u8| {
            let p = crate::version::animation(&packet(id, action), wake).unwrap();
            p.map_or(vec![], |p| answer(&mut e, p))
        };
        let one = |on: bool, o: Outbound| if on { vec![o] } else { vec![] };
        assert_eq!(sent(7, 0), one(sends, Outbound::Swing), "{v:?}");
        let off = sends && v.caps().combat_1_9;
        assert_eq!(sent(7, 3), one(off, Outbound::SwingOffHand), "{v:?}");
        for (id, action) in [(8, 0), (8, 3), (7, 1), (7, 2), (7, 4), (7, 5)] {
            assert_eq!(sent(id, action), [], "{v:?}: {id} {action}");
        }
        // before the join there is no player to swing
        let mut e = engine(v);
        let p = Inbound::ArmSwing {
            entity_id: 0,
            off_hand: false,
        };
        assert_eq!(answer(&mut e, p), [], "{v:?}");
    }
    let passes = [
        crate::version::V1_8::play_filter(Interests::NONE)
            .contains(ghast_protocol::v1_8::play::clientbound::id::ANIMATION),
        crate::version::V1_12_2::play_filter(Interests::NONE)
            .contains(ghast_protocol::v1_12_2::play::clientbound::id::ANIMATION),
        crate::version::V1_16_5::play_filter(Interests::NONE)
            .contains(ghast_protocol::v1_16_5::play::clientbound::id::ANIMATION),
        crate::version::V26_1::play_filter(Interests::NONE)
            .contains(ghast_protocol::v26_1::play::clientbound::id::ANIMATION),
    ];
    assert_eq!(passes, [true; 4]);
}

/// `ChunkBatchSizeCalculator`: 7 ms worth of chunks a tick. The time per chunk of the batch
/// (between its start and its end) is averaged with the 2 ms it starts from.
#[test]
fn chunk_batches_are_measured_and_answered() {
    for v in modern_versions() {
        let mut e = settled(engine(v));
        let at = |e: &mut Engine<Box<dyn Sim>>, ms: u64| {
            let t = e.core.origin + Duration::from_millis(ms);
            e.note_inbound(t);
        };
        at(&mut e, 100);
        assert_eq!(answer(&mut e, Inbound::ChunkBatchStart), []);
        at(&mut e, 110);
        // 10 chunks in 10 ms: (2 + 1) / 2 = 1.5 ms a chunk
        assert_eq!(
            answer(&mut e, Inbound::ChunkBatchFinished(10)),
            [Outbound::ChunkBatchReceived(
                (7_000_000.0f64 / 1_500_000.0) as f32
            )],
            "{v:?}"
        );
        // an empty batch changes nothing
        assert_eq!(
            answer(&mut e, Inbound::ChunkBatchFinished(0)),
            [Outbound::ChunkBatchReceived(
                (7_000_000.0f64 / 1_500_000.0) as f32
            )],
            "{v:?}"
        );
    }
}

/// `ClientPacketListener.handleRotatePlayer`: the look is set or added to, the pitch kept within
/// 90 degrees, and answered at once; the server then has it, so the next tick sends no look.
#[test]
fn the_servers_turn_is_answered_with_a_look() {
    let turn = |yaw, pitch, relative_yaw, relative_pitch| Inbound::Rotate {
        yaw,
        pitch,
        relative_yaw,
        relative_pitch,
    };
    for v in modern_versions() {
        let mut e = settled(engine(v));
        for (p, yaw, pitch) in [
            (turn(30.0, 10.0, false, false), 30.0, 10.0),
            (turn(15.0, -20.0, true, true), 45.0, -10.0),
            (turn(5.0, 70.0, true, false), 50.0, 70.0),
            (turn(-7.0, 60.0, false, true), -7.0, 90.0),
            (turn(1.0, -100.0, false, false), 1.0, -90.0),
        ] {
            assert_eq!(
                answer(&mut e, p),
                [Outbound::LookAnswer { yaw, pitch }],
                "{v:?}"
            );
            let (pose, sent) = (e.core.pose, e.core.sent);
            assert_eq!((pose.yaw, pose.pitch), (yaw, pitch), "{v:?}");
            assert_eq!((sent.yaw, sent.pitch), (yaw, pitch), "{v:?}");
        }
        // an aim starts from the new look
        run(&mut e, |ctx| ctx.set_aim(3.0, -88.0));
        let pose = e.core.pose;
        assert!((pose.yaw - 3.0).abs() < 1.0, "{v:?}: {pose:?}");
        assert!((pose.pitch + 88.0).abs() < 1.0, "{v:?}: {pose:?}");
    }
}

/// `handleLookAt` naming an entity while the client tracks none: the packet's own point counts.
/// The pick's head yaw (1.8.9) turns with the look.
#[test]
fn a_look_at_an_unknown_entity_takes_the_point() {
    for v in all_versions() {
        let mut e = settled(engine(v));
        let p = e.core.pose.pos;
        let head = e.core.head_yaw.is_some();
        let out = answer(
            &mut e,
            Inbound::FaceAt {
                from_eyes: false,
                target: [p.x, p.y, p.z + 5.0],
                entity: Some((99, true)),
            },
        );
        assert_eq!(out, [], "{v:?}: no answer of its own");
        assert_eq!((e.core.pose.yaw, e.core.pose.pitch), (0.0, 0.0), "{v:?}");
        assert_eq!(e.core.head_yaw, head.then_some(0.0), "{v:?}");
        assert_ne!(e.core.sent.yaw, 0.0, "{v:?}: the next movement tells it");
    }
}

/// The packets the connection or the inventory handles leave the engine as it is.
#[test]
fn packets_of_others_change_nothing() {
    let s = ghast_protocol::types::ByteString::from_static;
    for v in all_versions() {
        let mut e = settled(engine(v));
        let before = (e.core.pose, e.core.sent, e.core.joined, e.core.open_window);
        for p in [
            Inbound::Transaction {
                window_id: 0,
                action: 1,
                accepted: false,
            },
            Inbound::StoreCookie {
                key: s("a:b"),
                value: bytes::Bytes::from_static(b"x"),
            },
            Inbound::Transfer {
                host: "example.invalid".into(),
                port: 1,
            },
            Inbound::Disconnect(s("{}")),
            Inbound::SetCompression(256),
            Inbound::UseBed {
                entity_id: 8,
                bed: ghast_protocol::BlockPos::new(1, 2, 3),
            },
            Inbound::WakeUp(8),
            Inbound::HeldSlot(9),
            Inbound::HeldSlot(-1),
            Inbound::GameState {
                reason: 99,
                value: 1.0,
            },
        ] {
            let what = format!("{v:?} {p:?}");
            assert_eq!(answer(&mut e, p), [], "{what}");
            let now = (e.core.pose, e.core.sent, e.core.joined, e.core.open_window);
            assert_eq!(now, before, "{what}");
            assert_eq!(
                (e.core.slot.held, e.core.screens.sleeping),
                (0, None),
                "{what}"
            );
        }
    }
}

/// The window id the server opened, until it closes it.
#[test]
fn the_open_window_id_is_kept_until_closed() {
    for v in all_versions() {
        let mut e = settled(engine(v));
        e.handle(Inbound::OpenWindow(5));
        assert_eq!(e.core.open_window, 5, "{v:?}");
        e.handle(Inbound::CloseWindow(5));
        assert_eq!(e.core.open_window, 0, "{v:?}");
    }
}

/// `ClientPacketListener.tick`: the finished key pair is announced once, as the tick's first
/// packet, and not before the join.
#[test]
fn a_chat_session_is_announced_once_after_the_join() {
    let count = |out: &[Outbound]| {
        out.iter()
            .filter(|o| **o == Outbound::ChatSessionUpdate)
            .count()
    };
    for v in modern_versions() {
        let mut e = engine(v);
        e.request_chat_session();
        assert_eq!(count(&run(&mut e, |_| {})), 0, "{v:?}: not joined");
        join(&mut e);
        // (in front of the level-load gate's packet too)
        let out = run(&mut e, |ctx| ctx.swing());
        assert_eq!(out.first(), Some(&Outbound::ChatSessionUpdate), "{v:?}");
        assert_eq!(count(&out), 1, "{v:?}");
        assert_eq!(count(&run(&mut e, |_| {})), 0, "{v:?}: once");
    }
}

/// Dialogs: the events of a tick are seen by the behaviour's next tick only, a close is an event
/// only while a dialog is open, and at most [`MAX_PENDING_DIALOGS`] wait.
#[test]
fn dialog_events_are_seen_once() {
    use crate::dialog::DialogEvent;
    for v in modern_versions() {
        let mut e = settled(engine(v));
        let dialog = Arc::new(crate::dialog::decode_reference(0, None));
        let shown = DialogEvent::Shown(dialog.clone());
        let mut seen = Vec::new();
        e.handle(Inbound::ClearDialog);
        run(&mut e, |ctx| seen = ctx.dialog_events().to_vec());
        assert_eq!(seen, [], "{v:?}: nothing was open");

        e.handle(Inbound::ShowDialog(dialog.clone()));
        run(&mut e, |ctx| {
            seen = ctx.dialog_events().to_vec();
            assert!(ctx.dialog().is_some());
        });
        assert_eq!(seen, std::slice::from_ref(&shown), "{v:?}");
        run(&mut e, |ctx| {
            seen = ctx.dialog_events().to_vec();
            assert!(ctx.dialog().is_some());
        });
        assert_eq!(seen, [], "{v:?}: seen once");

        e.handle(Inbound::ClearDialog);
        e.handle(Inbound::ClearDialog);
        run(&mut e, |ctx| {
            seen = ctx.dialog_events().to_vec();
            assert!(ctx.dialog().is_none());
        });
        assert_eq!(seen, [DialogEvent::Cleared], "{v:?}");

        for _ in 0..MAX_PENDING_DIALOGS + 3 {
            e.handle(Inbound::ShowDialog(dialog.clone()));
        }
        e.handle(Inbound::ClearDialog);
        assert!(
            e.core.screens.dialog.is_none(),
            "{v:?}: closed all the same"
        );
        run(&mut e, |ctx| seen = ctx.dialog_events().to_vec());
        assert_eq!(seen, vec![shown; MAX_PENDING_DIALOGS], "{v:?}");
    }
}

fn pack_engine(v: GameVersion, timing: PackTiming) -> Engine<Box<dyn Sim>> {
    let legacy_answer = match v {
        GameVersion::V1_8_9 => <crate::version::V1_8 as crate::version::ClientVersion>::PACK_ANSWER,
        GameVersion::V1_12_2 => {
            <crate::version::V1_12_2 as crate::version::ClientVersion>::PACK_ANSWER
        }
        GameVersion::V1_16_5 => {
            <crate::version::V1_16_5 as crate::version::ClientVersion>::PACK_ANSWER
        }
        _ => None,
    };
    let mut o = opts(v);
    // (the rest is the download setting, a field only with `resource-pack-download`)
    #[allow(clippy::needless_update)]
    let config = PackConfig {
        policy: ResourcePackPolicy::AcceptAll,
        timing,
        ..PackConfig::default()
    };
    o.packs = PackSetup {
        config: Arc::new(config),
        facts: PackFacts::of(v),
        legacy_answer,
    };
    settled(Engine::new(o, engine(v).sim))
}

fn offer(id: Option<u128>) -> ResourcePackOffer {
    ResourcePackOffer {
        id: id.map(Uuid::from_u128),
        url: "https://example.invalid/p.zip".into(),
        hash: String::new(),
        required: id.map(|_| true),
        prompt: None,
        valid_url: true,
    }
}

/// The pack answers of a tick (26.x): (pack, status).
fn pack_answers(out: &[Outbound]) -> Vec<(u128, i32)> {
    out.iter()
        .filter_map(|o| match o {
            Outbound::ResourcePackStatus { id, result } => Some((id.as_u128(), *result)),
            _ => None,
        })
        .collect()
}

/// 26.x packs through the engine. Without a delay the answers go out while the packet is handled;
/// with one they go out on the ticks the timing names, before that tick's other packets. The
/// events reach the behaviour's next tick, a removal is one of them.
#[test]
fn packs_are_answered_at_once_or_on_their_ticks() {
    let (loaded, accepted, downloaded) = (
        PackStatus::Loaded.wire(),
        PackStatus::Accepted.wire(),
        PackStatus::Downloaded.wire(),
    );
    for v in modern_versions() {
        let mut e = pack_engine(v, PackTiming::new());
        // nothing was offered: removing it does nothing
        assert_eq!(answer(&mut e, Inbound::ResourcePackPop(None)), []);
        assert!(e.packs_mut().is_none(), "{v:?}");
        let out = answer(&mut e, Inbound::ResourcePackPush(Box::new(offer(Some(1)))));
        assert_eq!(
            pack_answers(&out),
            [(1, accepted), (1, downloaded), (1, loaded)],
            "{v:?}"
        );
        let mut events = Vec::new();
        run(&mut e, |ctx| {
            events = ctx.events().resource_packs().to_vec();
        });
        assert!(
            matches!(events[0], ResourcePackEvent::Offered { offer: 0, .. }),
            "{v:?}"
        );
        assert_eq!(events.len(), 4, "{v:?}: {events:?}");
        e.handle(Inbound::ResourcePackPop(Some(Uuid::from_u128(1))));
        run(&mut e, |ctx| {
            events = ctx.events().resource_packs().to_vec();
        });
        assert_eq!(
            events,
            [ResourcePackEvent::Removed(Some(Uuid::from_u128(1)))],
            "{v:?}"
        );

        let timing = PackTiming::new().answer(2..=2).download(3..=3).load(1..=1);
        let mut e = pack_engine(v, timing);
        let out = answer(&mut e, Inbound::ResourcePackPush(Box::new(offer(Some(2)))));
        assert_eq!(out, [], "{v:?}");
        let mut at = Vec::new();
        for t in 1..10 {
            let out = run(&mut e, |ctx| ctx.swing());
            for (i, (id, status)) in pack_answers(&out).into_iter().enumerate() {
                assert!(
                    matches!(out[i], Outbound::ResourcePackStatus { .. }),
                    "{v:?}: before the behaviour's packets"
                );
                at.push((t, id, status));
            }
        }
        assert_eq!(
            at,
            [(2, 2, accepted), (5, 2, downloaded), (6, 2, loaded)],
            "{v:?}"
        );
    }
}

/// 1.8 – 1.16.5: the connection decodes the offer; accepted and loaded go out as the version's
/// own status packets.
#[test]
fn legacy_packs_are_answered_with_two_statuses() {
    for v in [
        GameVersion::V1_8_9,
        GameVersion::V1_12_2,
        GameVersion::V1_16_5,
    ] {
        let mut e = pack_engine(v, PackTiming::new().load(2..=2));
        e.pack_offer(offer(None));
        let first = std::mem::take(e.outbound());
        assert!(matches!(first[..], [Outbound::Raw(_)]), "{v:?}: {first:?}");
        let raws = |out: &[Outbound]| out.iter().filter(|o| matches!(o, Outbound::Raw(_))).count();
        let late: Vec<usize> = (0..4).map(|_| raws(&run(&mut e, |_| {}))).collect();
        assert_eq!(late, [0, 1, 0, 0], "{v:?}");
    }
}

/// Events nobody has read yet are bounded: a server that floods a client whose behaviour is on
/// hold costs no more than these lists.
#[test]
fn waiting_events_are_bounded() {
    for v in all_versions() {
        let mut e = settled(engine(v));
        e.track_hud(true, true);
        let extra = 5;
        for _ in 0..MAX_PENDING_CHAT + extra {
            e.handle(Inbound::Chat(ChatMessage::from_text(
                "x".into(),
                ChatPosition::System,
                None,
            )));
        }
        for i in 0..MAX_PENDING_HUD + extra {
            let text = crate::hud::Text::from_text(i.to_string());
            e.handle(Inbound::ActionBar(text));
        }
        for _ in 0..MAX_PENDING_KNOCKBACK + extra {
            e.handle(Inbound::Velocity {
                entity_id: 7,
                motion: Vec3::new(0.0, 0.1, 0.0),
            });
        }
        for _ in 0..MAX_PENDING_TABS + extra {
            let r = crate::hud::TabCompleteResponse::new(None, None, Vec::new());
            e.handle(Inbound::TabComplete(r));
        }
        for _ in 0..MAX_PENDING_TELEPORTS + extra {
            e.handle(Inbound::Teleport(crate::common::Teleport {
                x: 8.5,
                y: 64.0,
                z: 8.5,
                ..Default::default()
            }));
        }
        for i in 0..MAX_PENDING_RAW + extra {
            e.push_raw(RawInbound {
                id: i as i32,
                body: bytes::Bytes::new(),
                at: e.core.origin,
            });
        }
        // (every editor replaces the one before it: two events each)
        for _ in 0..MAX_PENDING_SIGNS {
            e.handle(Inbound::OpenSign(crate::sign::SignEditor {
                pos: ghast_protocol::BlockPos::new(9, 64, 9),
                front: true,
            }));
        }
        let mut checked = false;
        run(&mut e, |ctx| {
            let ev = ctx.events();
            assert_eq!((ev.chat.len(), ev.chat_dropped), (MAX_PENDING_CHAT, extra));
            assert_eq!((ev.hud().len(), ev.hud_dropped()), (MAX_PENDING_HUD, extra));
            assert_eq!(ev.knockback().len(), MAX_PENDING_KNOCKBACK);
            assert_eq!(ev.tab_completions().len(), MAX_PENDING_TABS);
            assert_eq!(ev.teleports.len(), MAX_PENDING_TELEPORTS);
            assert_eq!((ev.raw.len(), ev.raw_dropped), (MAX_PENDING_RAW, extra));
            assert_eq!(ev.signs().len(), MAX_PENDING_SIGNS);
            checked = true;
        });
        assert!(checked, "{v:?}");
    }
}

/// A death with the immediate-respawn rule (1.15+) asks to respawn when it is ours; every death
/// message is an event.
#[test]
fn a_death_message_respawns_only_us_and_only_without_the_screen() {
    let death = |id| {
        Inbound::Death(Death {
            entity_id: id,
            killer_id: None,
            message: ChatMessage::from_text("died".into(), ChatPosition::System, None),
        })
    };
    for v in all_versions() {
        let mut e = settled(engine(v));
        assert_eq!(answer(&mut e, death(7)), [], "{v:?}: the screen is on");
        e.handle(Inbound::GameState {
            reason: 11,
            value: 1.0,
        });
        // the rule exists from 1.15 on; before it the game state means nothing
        let rule = v.caps().immediate_respawn_rule;
        assert_eq!(e.core.respawn_screen, !rule, "{v:?}");
        assert_eq!(answer(&mut e, death(8)), [], "{v:?}: another player");
        let want: &[Outbound] = if rule { &[Outbound::Respawn] } else { &[] };
        assert_eq!(answer(&mut e, death(7)), want, "{v:?}");
        let mut seen = 0;
        run(&mut e, |ctx| seen = ctx.events().deaths().len());
        assert_eq!(seen, 3, "{v:?}");
    }
}

/// The End's exit portal ("game won", reason 4): the server took the player out of every world
/// and brings it back on a respawn command only. Each event is answered with exactly one, at once
/// (credits seen before: value 0; the credits skipped: value 1), alive and with no call of the
/// behaviour's, which sees the respawn like any other.
#[test]
fn the_ends_exit_portal_asks_to_respawn_once() {
    let respawns = |out: &[Outbound]| out.iter().filter(|o| **o == Outbound::Respawn).count();
    for v in all_versions() {
        for value in [0.0, 1.0] {
            let mut e = settled(engine(v));
            let won = || Inbound::GameState { reason: 4, value };
            assert_eq!(answer(&mut e, won()), [Outbound::Respawn], "{v:?}");
            // until the respawn arrives: nothing more, and the behaviour need not (can not) ask
            for _ in 0..30 {
                let out = run(&mut e, |ctx| {
                    assert!(!ctx.is_dead() && !ctx.events().died, "{v:?}");
                    assert!(!ctx.respawn(), "{v:?}");
                });
                assert_eq!(respawns(&out), 0, "{v:?}");
            }
            e.handle(Inbound::Respawn {
                dimension: "elsewhere".into(),
                game_mode: GameMode::Survival,
                keep: 0,
            });
            assert!(e.core.pending.respawned && !e.core.dead, "{v:?}");
            // the next trip is answered again
            assert_eq!(answer(&mut e, won()), [Outbound::Respawn], "{v:?}");
        }
    }
}
