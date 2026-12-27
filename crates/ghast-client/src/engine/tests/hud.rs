//! The HUD (`Interests::HUD`) and tab completion on every version, from real packet bodies:
//! each packet is encoded with the version's generated codec, decoded by the version's wire
//! layer and applied by the engine; the countdown runs through engine ticks. The expected
//! values are the vanilla clients' rules, read in each version's client jar (see
//! `crate::hud`).

use super::tests::{Script, engine, join, names};
use super::*;
use crate::hud::{BossBarColor, BossBarStyle, HudEvent, Text, TitlePhase, TitleTimes};
use crate::version::ClientVersion;
use ghast_protocol::RawPacket;
use ghast_protocol::nbt::{AnonNbt, Tag};
use ghast_protocol::types::ByteString;

/// Every version the client engine runs.
const VERSIONS: &[GameVersion] = &[
    GameVersion::V1_8_9,
    GameVersion::V1_12_2,
    GameVersion::V1_16_5,
    GameVersion::V26_1,
    GameVersion::V26_2,
    #[cfg(feature = "v26_3")]
    GameVersion::V26_3,
    #[cfg(feature = "v26_4")]
    GameVersion::V26_4,
];

fn modern(v: GameVersion) -> bool {
    v.caps().configuration_state
}

/// A HUD packet to build.
#[derive(Debug, Clone)]
enum W {
    Title(&'static str),
    Subtitle(&'static str),
    Times(i32, i32, i32),
    /// 1.8 – 1.16.5 `clear` / 26.x `clear_titles` without reset.
    Clear,
    /// 1.8 – 1.16.5 `reset` / 26.x `clear_titles` with reset.
    Reset,
    /// 1.12 / 1.16.5 `title` action bar, 26.x `set_action_bar_text`.
    ActionBar(&'static str),
    /// Chat position 2 (1.8 – 1.16.5), an overlay system message (26.x).
    ChatOverlay(&'static str),
    /// A plain system chat message.
    ChatSystem(&'static str),
    Header(&'static str, &'static str),
    BossAdd(u128, &'static str, f32, i32, i32, u8),
    BossRemove(u128),
    BossProgress(u128, f32),
    BossTitle(u128, &'static str),
    BossStyle(u128, i32, i32),
    BossFlags(u128, u8),
    /// A tab-completion answer: transaction id (1.13+), start, length, matches.
    TabReply(i32, i32, i32, &'static [&'static str]),
}

/// A text, or a whole component when it starts with `{`.
fn json(s: &str) -> ByteString {
    if s.starts_with('{') {
        return s.into();
    }
    ByteString::from(format!("{{\"text\":\"{s}\"}}"))
}

/// The same as NBT (of components with strings, switches, objects and lists of one kind).
fn nbt(s: &str) -> AnonNbt {
    use ghast_protocol::nbt::{Compound, List};
    use serde_json::Value;
    fn tag(v: &Value) -> Tag {
        match v {
            Value::Bool(b) => Tag::Byte(i8::from(*b)),
            Value::String(s) => Tag::String(s.clone()),
            Value::Array(a) => {
                let items: Vec<Tag> = a.iter().map(tag).collect();
                Tag::List(List {
                    elem_type: items[0].type_id(),
                    items,
                })
            }
            Value::Object(o) => Tag::Compound(Compound(
                o.iter().map(|(k, v)| (k.clone(), tag(v))).collect(),
            )),
            other => panic!("{other}"),
        }
    }
    let t = if s.starts_with('{') {
        tag(&serde_json::from_str(s).unwrap())
    } else {
        Tag::String(s.into())
    };
    AnonNbt::from_tag(&t).unwrap()
}

fn raw<P: ghast_protocol::Packet>(p: &P) -> Option<RawPacket> {
    Some(RawPacket::from_packet(p).unwrap())
}

/// 1.8 `title` body.
fn packet_1_8(w: &W) -> Option<RawPacket> {
    use ghast_protocol::v1_8::play::clientbound as cb;
    let title = |action, text: Option<&str>, t: Option<(i32, i32, i32)>| {
        raw(&cb::Title {
            action,
            text: text.map(json),
            fade_in: t.map(|t| t.0),
            stay: t.map(|t| t.1),
            fade_out: t.map(|t| t.2),
        })
    };
    match w {
        W::Title(s) => title(0, Some(s), None),
        W::Subtitle(s) => title(1, Some(s), None),
        W::Times(a, b, c) => title(2, None, Some((*a, *b, *c))),
        W::Clear => title(3, None, None),
        W::Reset => title(4, None, None),
        W::ChatOverlay(s) => raw(&cb::Chat {
            message: json(s),
            position: 2,
        }),
        W::ChatSystem(s) => raw(&cb::Chat {
            message: json(s),
            position: 1,
        }),
        W::Header(h, f) => raw(&cb::PlayerlistHeader {
            header: json(h),
            footer: json(f),
        }),
        W::TabReply(_, _, _, m) => raw(&cb::TabComplete {
            matches: m.iter().map(|s| ByteString::from(*s)).collect(),
        }),
        _ => None,
    }
}

/// 1.12.2 and 1.16.5: the same `title` and `boss_bar` layouts.
macro_rules! legacy_9 {
    ($m:ident, $w:expr, $chat:expr, $tab:expr) => {{
        use ghast_protocol::$m::play::clientbound as cb;
        let title = |action, text: Option<&str>, t: Option<(i32, i32, i32)>| {
            raw(&cb::Title {
                action,
                text: text.map(json),
                fade_in: t.map(|t| t.0),
                stay: t.map(|t| t.1),
                fade_out: t.map(|t| t.2),
            })
        };
        let boss = |id: u128, action, title: Option<&str>, health, color, div, flags| {
            raw(&cb::BossBar {
                entity_uuid: uuid::Uuid::from_u128(id),
                action,
                title: title.map(json),
                health,
                color,
                dividers: div,
                flags,
            })
        };
        match $w {
            W::Title(s) => title(0, Some(s), None),
            W::Subtitle(s) => title(1, Some(s), None),
            W::ActionBar(s) => title(2, Some(s), None),
            W::Times(a, b, c) => title(3, None, Some((*a, *b, *c))),
            W::Clear => title(4, None, None),
            W::Reset => title(5, None, None),
            W::ChatOverlay(s) => $chat(json(s), 2),
            W::ChatSystem(s) => $chat(json(s), 1),
            W::Header(h, f) => raw(&cb::PlayerlistHeader {
                header: json(h),
                footer: json(f),
            }),
            W::BossAdd(id, t, p, c, d, f) => {
                boss(*id, 0, Some(*t), Some(*p), Some(*c), Some(*d), Some(*f))
            }
            W::BossRemove(id) => boss(*id, 1, None, None, None, None, None),
            W::BossProgress(id, p) => boss(*id, 2, None, Some(*p), None, None, None),
            W::BossTitle(id, t) => boss(*id, 3, Some(*t), None, None, None, None),
            W::BossStyle(id, c, d) => boss(*id, 4, None, None, Some(*c), Some(*d), None),
            W::BossFlags(id, f) => boss(*id, 5, None, None, None, None, Some(*f)),
            W::TabReply(t, s, l, m) => $tab(*t, *s, *l, m),
        }
    }};
}

fn packet_1_12(w: &W) -> Option<RawPacket> {
    legacy_9!(
        v1_12_2,
        w,
        |message, position| raw(&cb::Chat { message, position }),
        |_, _, _, m: &&[&str]| raw(&cb::TabComplete {
            matches: m.iter().map(|s| ByteString::from(*s)).collect(),
        })
    )
}

fn packet_1_16(w: &W) -> Option<RawPacket> {
    legacy_9!(
        v1_16_5,
        w,
        |message, position| raw(&cb::Chat {
            message,
            position,
            sender: uuid::Uuid::nil(),
        }),
        |transaction_id, start, length, m: &&[&str]| raw(&cb::TabComplete {
            transaction_id,
            start,
            length,
            matches: m
                .iter()
                .map(
                    |s| ghast_protocol::defs::p754::play::clientbound::TabCompleteMatches {
                        r#match: ByteString::from(*s),
                        tooltip: Some(json("tip")),
                    }
                )
                .collect(),
        })
    )
}

macro_rules! modern_packet {
    ($m:ident, $w:expr) => {{
        use ghast_protocol::$m::play::clientbound as cb;
        let boss = |id: u128, action, title: Option<&str>, health, color, div, flags| {
            raw(&cb::BossBar {
                entity_uuid: uuid::Uuid::from_u128(id),
                action,
                title: title.map(nbt),
                health,
                color,
                dividers: div,
                flags,
            })
        };
        match $w {
            W::Title(s) => raw(&cb::SetTitleText { text: nbt(s) }),
            W::Subtitle(s) => raw(&cb::SetTitleSubtitle { text: nbt(s) }),
            W::Times(a, b, c) => raw(&cb::SetTitleTime {
                fade_in: *a,
                stay: *b,
                fade_out: *c,
            }),
            W::Clear => raw(&cb::ClearTitles { reset: false }),
            W::Reset => raw(&cb::ClearTitles { reset: true }),
            W::ActionBar(s) => raw(&cb::ActionBar { text: nbt(s) }),
            W::ChatOverlay(s) => raw(&cb::SystemChat {
                content: nbt(s),
                is_action_bar: true,
            }),
            W::ChatSystem(s) => raw(&cb::SystemChat {
                content: nbt(s),
                is_action_bar: false,
            }),
            W::Header(h, f) => raw(&cb::PlayerlistHeader {
                header: nbt(h),
                footer: nbt(f),
            }),
            W::BossAdd(id, t, p, c, d, f) => {
                boss(*id, 0, Some(*t), Some(*p), Some(*c), Some(*d), Some(*f))
            }
            W::BossRemove(id) => boss(*id, 1, None, None, None, None, None),
            W::BossProgress(id, p) => boss(*id, 2, None, Some(*p), None, None, None),
            W::BossTitle(id, t) => boss(*id, 3, Some(*t), None, None, None, None),
            W::BossStyle(id, c, d) => boss(*id, 4, None, None, Some(*c), Some(*d), None),
            W::BossFlags(id, f) => boss(*id, 5, None, None, None, None, Some(*f)),
            W::TabReply(t, s, l, m) => raw(&cb::TabComplete {
                transaction_id: *t,
                start: *s,
                length: *l,
                matches: m
                    .iter()
                    .map(
                        |s| ghast_protocol::defs::p775::play::clientbound::TabCompleteMatches {
                            r#match: ByteString::from(*s),
                            tooltip: Some(nbt("tip")),
                        },
                    )
                    .collect(),
            }),
        }
    }};
}

/// The packet for `w` on version `v` (`None` where the version has none).
fn packet(v: GameVersion, w: &W) -> Option<RawPacket> {
    match v {
        GameVersion::V1_8_9 => packet_1_8(w),
        GameVersion::V1_12_2 => packet_1_12(w),
        GameVersion::V1_16_5 => packet_1_16(w),
        GameVersion::V26_1 => modern_packet!(v26_1, w),
        #[cfg(feature = "v26_3")]
        GameVersion::V26_3 => modern_packet!(v26_3, w),
        #[cfg(feature = "v26_4")]
        GameVersion::V26_4 => modern_packet!(v26_4, w),
        _ => modern_packet!(v26_2, w),
    }
}

/// Whether the version's HUD filter lets `raw` through (with `interests`).
fn passes(v: GameVersion, raw: &RawPacket, interests: Interests) -> bool {
    let f = match v {
        GameVersion::V1_8_9 => crate::version::V1_8::play_filter(interests),
        GameVersion::V1_12_2 => crate::version::V1_12_2::play_filter(interests),
        GameVersion::V1_16_5 => crate::version::V1_16_5::play_filter(interests),
        GameVersion::V26_1 => crate::version::V26_1::play_filter(interests),
        #[cfg(feature = "v26_3")]
        GameVersion::V26_3 => crate::version::V26_3::play_filter(interests),
        #[cfg(feature = "v26_4")]
        GameVersion::V26_4 => crate::version::V26_4::play_filter(interests),
        _ => crate::version::V26_2::play_filter(interests),
    };
    f.contains(raw.id)
}

/// Decodes `raw` with the version's wire layer and hands it to the engine.
fn feed_raw(e: &mut Engine<Box<dyn Sim>>, raw: &RawPacket) {
    let v = e.core.opts.caps.version;
    let p = match v {
        GameVersion::V1_8_9 => crate::version::V1_8::decode_play(raw, &mut ()),
        GameVersion::V1_12_2 => {
            crate::version::V1_12_2::decode_play(raw, &mut crate::version::Wire1_12::default())
        }
        GameVersion::V1_16_5 => crate::version::V1_16_5::decode_play(raw, &mut ()),
        GameVersion::V26_1 => {
            crate::version::V26_1::decode_play(raw, &mut crate::version::Wire26_1::default())
        }
        #[cfg(feature = "v26_3")]
        GameVersion::V26_3 => {
            crate::version::V26_3::decode_play(raw, &mut crate::version::Wire26_3::default())
        }
        #[cfg(feature = "v26_4")]
        GameVersion::V26_4 => {
            crate::version::V26_4::decode_play(raw, &mut crate::version::Wire26_4::default())
        }
        _ => crate::version::V26_2::decode_play(raw, &mut crate::version::Wire26_2::default()),
    }
    .unwrap();
    if let Some(p) = p {
        e.handle(p);
    }
}

/// Feeds `w` (it must exist on `v` and pass the HUD filter).
fn feed(e: &mut Engine<Box<dyn Sim>>, w: W) {
    let v = e.core.opts.caps.version;
    let raw = packet(v, &w).unwrap_or_else(|| panic!("{v:?}: no packet for {w:?}"));
    assert!(passes(v, &raw, Interests::HUD), "{v:?}: {w:?} filtered");
    feed_raw(e, &raw);
}

/// One behaviour tick; returns its HUD events, tab answers and chat texts.
fn tick(
    e: &mut Engine<Box<dyn Sim>>,
) -> (
    Vec<HudEvent>,
    Vec<crate::hud::TabCompletion>,
    Vec<String>,
    Option<crate::hud::Hud>,
) {
    let mut out = (Vec::new(), Vec::new(), Vec::new(), None);
    e.note_inbound(Instant::now());
    e.tick(
        &mut Script(|ctx: &mut TickContext<'_>| {
            out.0 = ctx.events().hud().to_vec();
            out.1 = ctx.events().tab_completions().to_vec();
            out.2 = ctx.events().chat.iter().map(|m| m.plain()).collect();
            out.3 = ctx.hud().cloned();
        }),
        Instant::now(),
    );
    out
}

fn hud_engine(v: GameVersion) -> Engine<Box<dyn Sim>> {
    let mut e = engine(v);
    join(&mut e);
    e.note_inbound(Instant::now());
    e.track_hud(true, false);
    e
}

fn t(s: &str) -> String {
    s.to_owned()
}

fn text(x: Option<&Text>) -> Option<String> {
    x.map(Text::plain)
}

/// Title, subtitle and their countdown through engine ticks: the subtitle waits for a title,
/// the default times give 100 ticks, the title shows on the tick it arrived minus one (the
/// HUD ticks after the packets), times restart a title that shows.
#[test]
fn title_countdown_on_every_version() {
    for &v in VERSIONS {
        let mut e = hud_engine(v);
        feed(&mut e, W::Subtitle("small"));
        let (ev, _, _, h) = tick(&mut e);
        assert!(
            matches!(&ev[..], [HudEvent::Subtitle(x)] if x.plain() == "small"),
            "{v:?}"
        );
        let h = h.unwrap();
        assert!(h.title().is_none() && h.subtitle().is_none(), "{v:?}");
        assert_eq!(text(h.subtitle_text()), Some(t("small")), "{v:?}");

        feed(&mut e, W::Title("Big"));
        let (ev, _, _, h) = tick(&mut e);
        assert!(
            matches!(&ev[..], [HudEvent::Title(x)] if x.plain() == "Big"),
            "{v:?} {ev:?}"
        );
        let h = h.unwrap();
        assert_eq!(text(h.title()), Some(t("Big")), "{v:?}");
        assert_eq!(text(h.subtitle()), Some(t("small")), "{v:?}");
        assert_eq!(h.title_ticks(), 99, "{v:?}");
        assert_eq!(h.title_phase(), Some(TitlePhase::FadeIn), "{v:?}");

        // 30 ticks later the times change: the title restarts with them.
        for _ in 0..30 {
            tick(&mut e);
        }
        feed(&mut e, W::Times(5, 10, 5));
        let (ev, _, _, h) = tick(&mut e);
        assert_eq!(
            ev,
            vec![HudEvent::TitleTimes(TitleTimes::new(5, 10, 5))],
            "{v:?}"
        );
        assert_eq!(h.unwrap().title_ticks(), 19, "{v:?}");
        for _ in 0..18 {
            assert!(tick(&mut e).0.is_empty(), "{v:?}");
        }
        let (ev, _, _, h) = tick(&mut e);
        assert_eq!(ev, vec![HudEvent::TitleEnded], "{v:?}");
        let h = h.unwrap();
        assert!(h.title().is_none() && h.title_text().is_none(), "{v:?}");
        assert!(h.subtitle_text().is_none(), "{v:?}");
        // the times stay for the next title
        feed(&mut e, W::Title("Again"));
        assert_eq!(tick(&mut e).3.unwrap().title_ticks(), 19, "{v:?}");
    }
}

/// Every text of the HUD and a system message keep the component the server sent, readable as the
/// same JSON on every version, beside the plain text; the revision follows each change.
#[test]
fn components_on_every_version() {
    const A: &str = concat!(
        r#"{"bold":true,"color":"red","extra":[{"italic":false,"text":"b"},"#,
        r#"{"translate":"key.jump"}],"text":"a"}"#
    );
    const B: &str = r#"{"color":"blue","text":"a"}"#;
    const C: &str = r#"{"color":"gold","text":"a"}"#;
    let want = |s: &str| serde_json::from_str::<serde_json::Value>(s).unwrap();
    let read = |t: Option<&Text>| t.expect("shown").component().to_value();
    for &v in VERSIONS {
        let mut e = hud_engine(v);
        let mut last = tick(&mut e).3.unwrap().revision();
        let mut after = |e: &mut Engine<Box<dyn Sim>>, w: W| {
            feed(e, w);
            let h = tick(e).3.unwrap();
            let changed = std::mem::replace(&mut last, h.revision()) != h.revision();
            (h, changed)
        };
        assert!(after(&mut e, W::Subtitle(B)).1, "{v:?}");
        let (h, changed) = after(&mut e, W::Title(A));
        assert!(changed);
        assert_eq!(read(h.title()), want(A), "{v:?}");
        assert_eq!(read(h.subtitle()), want(B), "{v:?}");
        assert_eq!(h.title().unwrap().plain(), "abkey.jump", "{v:?}");
        // The countdown is no change.
        let h = tick(&mut e).3.unwrap();
        assert_eq!(h.revision(), tick(&mut e).3.unwrap().revision(), "{v:?}");
        let (h, changed) = after(&mut e, W::ChatOverlay(A));
        assert!(changed);
        assert_eq!(read(h.action_bar()), want(A), "{v:?}");
        if v != GameVersion::V1_8_9 {
            let h = after(&mut e, W::ActionBar(B)).0;
            assert_eq!(read(h.action_bar()), want(B), "{v:?}");
            let h = after(&mut e, W::BossAdd(1, A, 0.5, 2, 0, 0)).0;
            assert_eq!(h.boss_bars()[0].title.component().to_value(), want(A));
            let (h, changed) = after(&mut e, W::BossTitle(1, B));
            assert!(changed);
            assert_eq!(h.boss_bars()[0].title.component().to_value(), want(B));
        }
        let (h, changed) = after(&mut e, W::Header(A, B));
        assert!(changed);
        assert_eq!(read(h.header()), want(A), "{v:?}");
        assert_eq!(read(h.footer()), want(B), "{v:?}");
        assert!(!after(&mut e, W::Header(A, B)).1, "{v:?}: the same again");
        // Another colour of the same words is a change.
        assert!(after(&mut e, W::Header(A, C)).1, "{v:?}");

        let mut got = None;
        e.core.chat_events = true;
        feed_raw(&mut e, &packet(v, &W::ChatSystem(A)).unwrap());
        e.note_inbound(Instant::now());
        e.tick(
            &mut Script(|ctx: &mut TickContext<'_>| {
                got = ctx.events().chat.first().map(|m| m.component().to_value());
            }),
            Instant::now(),
        );
        assert_eq!(got, Some(want(A)), "{v:?}");
    }
}

/// `clear` and `reset` per version.
#[test]
fn clear_and_reset_per_version() {
    for &v in VERSIONS {
        let mut e = hud_engine(v);
        feed(&mut e, W::Times(2, 3, 4));
        feed(&mut e, W::Subtitle("s"));
        feed(&mut e, W::Title("T"));
        feed(&mut e, W::Clear);
        let (_, _, _, h) = tick(&mut e);
        let h = h.unwrap();
        assert!(h.title().is_none(), "{v:?}");
        if modern(v) {
            // clear_titles keeps the times
            assert_eq!(h.title_times(), TitleTimes::new(2, 3, 4), "{v:?}");
            assert!(h.title_text().is_none(), "{v:?}");
        } else {
            // setTitles(null, null, 0, 0, 0): the times are 0 and the next title does not show
            assert_eq!(h.title_times(), TitleTimes::new(0, 0, 0), "{v:?}");
            assert_eq!(text(h.title_text()), Some(t("T")), "{v:?}");
            feed(&mut e, W::Title("Hidden"));
            assert!(tick(&mut e).3.unwrap().title().is_none(), "{v:?}");
            feed(&mut e, W::Times(2, 3, 4));
        }

        feed(&mut e, W::Subtitle("s2"));
        feed(&mut e, W::Title("T2"));
        tick(&mut e);
        feed(&mut e, W::Reset);
        let (ev, _, _, h) = tick(&mut e);
        let h = h.unwrap();
        assert_eq!(h.title_times(), TitleTimes::DEFAULT, "{v:?}");
        if matches!(v, GameVersion::V1_8_9 | GameVersion::V1_12_2) {
            // an empty title with the old times (9), the subtitle stays on screen
            assert_eq!(h.title_ticks(), 8, "{v:?}");
            assert_eq!(text(h.title()), Some(String::new()), "{v:?}");
            assert_eq!(text(h.subtitle()), Some(t("s2")), "{v:?}");
            assert!(matches!(
                &ev[..],
                [HudEvent::Title(_), HudEvent::TitleTimes(_)]
            ));
        } else {
            assert!(
                h.title_text().is_none() && h.subtitle_text().is_none(),
                "{v:?}"
            );
            assert_eq!(
                ev,
                vec![HudEvent::TitlesCleared { reset_times: true }],
                "{v:?}"
            );
        }
        // 1.8 – 1.16.5: times all negative clear; 26.x keeps everything (and restarts).
        feed(&mut e, W::Title("N"));
        tick(&mut e);
        feed(&mut e, W::Times(-1, -1, -1));
        let h = tick(&mut e).3.unwrap();
        if modern(v) {
            assert_eq!(h.title_ticks(), 99, "{v:?}");
        } else {
            assert!(h.title().is_none() && h.title_text().is_none(), "{v:?}");
        }
    }
}

/// The action bar: the title action (1.12 / 1.16.5), `set_action_bar_text` (26.x) and chat at
/// the action bar position (every version) show for 60 ticks; the chat one is not reported
/// as chat without `Interests::CHAT`, and only the action bar position goes to the HUD.
#[test]
fn action_bar_on_every_version() {
    for &v in VERSIONS {
        let mut e = hud_engine(v);
        if v != GameVersion::V1_8_9 {
            feed(&mut e, W::ActionBar("via title"));
            let (ev, _, _, h) = tick(&mut e);
            assert!(matches!(&ev[..], [HudEvent::ActionBar(x)] if x.plain() == "via title"));
            assert_eq!(h.unwrap().action_bar_ticks(), 59, "{v:?}");
        }
        feed(&mut e, W::ChatOverlay("hp 20"));
        feed(&mut e, W::ChatSystem("hello"));
        let (ev, _, chat, h) = tick(&mut e);
        assert_eq!(ev.len(), 1, "{v:?} {ev:?}");
        assert!(chat.is_empty(), "{v:?}: chat without the interest");
        let h = h.unwrap();
        assert_eq!(text(h.action_bar()), Some(t("hp 20")), "{v:?}");
        for _ in 0..58 {
            tick(&mut e);
        }
        let (ev, _, _, h) = tick(&mut e);
        assert_eq!(ev, vec![HudEvent::ActionBarEnded], "{v:?}");
        assert!(h.unwrap().action_bar().is_none(), "{v:?}");
        // with the chat interest both are chat too
        e.track_hud(true, true);
        feed(&mut e, W::ChatOverlay("x"));
        feed(&mut e, W::ChatSystem("y"));
        assert_eq!(tick(&mut e).2, vec![t("x"), t("y")], "{v:?}");
    }
}

/// Header and footer: 1.8 keeps an empty one, 1.12 / 1.16.5 / 26.x drop it (the oracle's
/// `hud.jsonl.gz` has the real clients doing so).
#[test]
fn tab_list_header_footer() {
    for &v in VERSIONS {
        let mut e = hud_engine(v);
        feed(&mut e, W::Header("Welcome", ""));
        let (ev, _, _, h) = tick(&mut e);
        assert_eq!(ev, vec![HudEvent::TabList], "{v:?}");
        let h = h.unwrap();
        assert_eq!(text(h.header()), Some(t("Welcome")), "{v:?}");
        assert_eq!(h.footer().is_some(), v == GameVersion::V1_8_9, "{v:?}");
    }
}

/// Boss bars (1.9+): add, every update, the fog flag rules, remove; 1.8 has none.
#[test]
fn boss_bars_per_version() {
    for &v in VERSIONS {
        assert_eq!(v.caps().boss_bars, v != GameVersion::V1_8_9, "{v:?}");
        if v == GameVersion::V1_8_9 {
            assert!(packet(v, &W::BossRemove(1)).is_none());
            continue;
        }
        let id = uuid::Uuid::from_u128(1);
        let mut e = hud_engine(v);
        // flags 2: music (1.12 reads fog from it too), then 4: fog only
        feed(&mut e, W::BossAdd(1, "Dragon", 0.5, 2, 1, 2));
        feed(&mut e, W::BossAdd(2, "Wither", 1.0, 5, 0, 4));
        let (ev, _, _, h) = tick(&mut e);
        assert_eq!(ev.len(), 2, "{v:?}");
        let h = h.unwrap();
        let b = &h.boss_bars()[0];
        assert_eq!((b.id, b.title.plain(), b.progress), (id, t("Dragon"), 0.5));
        assert_eq!(
            (b.color, b.style),
            (BossBarColor::Red, BossBarStyle::Notched6)
        );
        assert!(b.play_music && !b.darken_screen, "{v:?}");
        assert_eq!(b.create_fog, v == GameVersion::V1_12_2, "{v:?}");
        assert_eq!(
            h.boss_bars()[1].create_fog,
            v != GameVersion::V1_12_2,
            "{v:?}"
        );

        feed(&mut e, W::BossProgress(1, 0.25));
        feed(&mut e, W::BossTitle(1, "Dragon II"));
        feed(&mut e, W::BossStyle(1, 6, 4));
        // properties 1: darken; the fog flag is kept on 1.12 / 1.16.5, updated on 26.x
        feed(&mut e, W::BossFlags(2, 1));
        let (ev, _, _, h) = tick(&mut e);
        assert_eq!(ev.len(), 4, "{v:?}");
        let h = h.unwrap();
        let b = h.boss_bar(id).unwrap();
        assert_eq!((b.title.plain(), b.progress), (t("Dragon II"), 0.25));
        assert_eq!(
            (b.color, b.style),
            (BossBarColor::White, BossBarStyle::Notched20)
        );
        let w = &h.boss_bars()[1];
        assert!(w.darken_screen && !w.play_music, "{v:?}");
        assert_eq!(
            w.create_fog,
            !modern(v) && v != GameVersion::V1_12_2,
            "{v:?}"
        );

        // a re-add keeps the place, an update of an unknown bar is ignored, remove
        feed(&mut e, W::BossAdd(1, "Re", 1.0, 0, 0, 0));
        feed(&mut e, W::BossProgress(9, 0.0));
        feed(&mut e, W::BossRemove(2));
        let (ev, _, _, h) = tick(&mut e);
        assert_eq!(ev.len(), 2, "{v:?}");
        let h = h.unwrap();
        assert_eq!(h.boss_bars().len(), 1, "{v:?}");
        assert_eq!(h.boss_bars()[0].title.plain(), "Re", "{v:?}");
    }
}

/// Without the interest the HUD packets do not pass the filter and nothing is kept; the
/// tab-completion answer always passes.
#[test]
fn hud_only_with_interest() {
    for &v in VERSIONS {
        for w in [W::Title("a"), W::Header("h", "f"), W::Times(1, 1, 1)] {
            let raw = packet(v, &w).unwrap();
            assert!(!passes(v, &raw, Interests::NONE), "{v:?} {w:?}");
        }
        if v != GameVersion::V1_8_9 {
            let raw = packet(v, &W::BossRemove(1)).unwrap();
            assert!(!passes(v, &raw, Interests::NONE), "{v:?}");
        }
        let raw = packet(v, &W::TabReply(0, 1, 2, &["/time"])).unwrap();
        assert!(passes(v, &raw, Interests::NONE), "{v:?}");
        let mut e = engine(v);
        join(&mut e);
        e.note_inbound(Instant::now());
        // decoded anyway (a raw packet subscription): ignored without the interest
        feed_raw(&mut e, &packet(v, &W::Title("x")).unwrap());
        assert!(e.core.hud.is_none());
        assert!(tick(&mut e).0.is_empty());
        e.track_hud(true, true);
        e.track_hud(false, true);
        assert!(e.core.hud.is_none());
    }
}

/// The request goes out in the tick's packets with the vanilla transaction id; the answer is
/// matched to it (1.13+ by id, 1.8 / 1.12 in order with the last word as the range).
#[test]
fn tab_complete_on_every_version() {
    for &v in VERSIONS {
        let mut e = engine(v);
        join(&mut e);
        let mut asked = (0, 0);
        e.note_inbound(Instant::now());
        e.tick(
            &mut Script(|ctx: &mut TickContext<'_>| {
                asked.0 = ctx.tab_complete("/ti");
                asked.1 = ctx.tab_complete("/tp Al");
            }),
            Instant::now(),
        );
        assert_eq!(asked, (0, 1), "{v:?}");
        let out = e.outbound();
        let reqs: Vec<_> = out
            .iter()
            .filter_map(|o| match o {
                Outbound::TabComplete { id, text, .. } => Some((*id, text.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(reqs, vec![(0, t("/ti")), (1, t("/tp Al"))], "{v:?}");
        assert!(names(out).contains(&"tab_complete"));
        // the answers, in reverse order on 1.13+
        let (a, b) = if modern(v) || v == GameVersion::V1_16_5 {
            (
                W::TabReply(1, 4, 2, &["Alex"]),
                W::TabReply(0, 1, 2, &["time", "title"]),
            )
        } else {
            (
                W::TabReply(0, 0, 0, &["/time", "/title"]),
                W::TabReply(0, 0, 0, &["Alex"]),
            )
        };
        feed_raw(&mut e, &packet(v, &a).unwrap());
        feed_raw(&mut e, &packet(v, &b).unwrap());
        let (_, tabs, _, _) = tick(&mut e);
        assert_eq!(tabs.len(), 2, "{v:?}");
        let by = |r: u32| tabs.iter().find(|x| x.request == Some(r)).unwrap();
        let ti = by(0);
        let has_tips = v == GameVersion::V1_16_5 || modern(v);
        // 1.13+: the server's range; 1.8 / 1.12: the last word (here the whole line)
        let range = if has_tips { (1, 2) } else { (0, 3) };
        assert_eq!((ti.start, ti.length), range, "{v:?}");
        let tp = by(1);
        assert_eq!((tp.start, tp.length), (4, 2), "{v:?}");
        assert_eq!(tp.matches[0].text, "Alex", "{v:?}");
        let tip = tp.matches[0].tooltip.as_ref().map(Text::plain);
        assert_eq!(tip, has_tips.then(|| t("tip")), "{v:?}");
        if !has_tips {
            // the legacy range is the last word of the request
            assert_eq!(ti.transaction_id, None);
        }
    }
}

/// The request's wire bytes on every version.
#[test]
fn tab_complete_wire() {
    use ghast_protocol::frame::{FrameDecoder, FrameEncoder};
    fn bodies<V: ClientVersion>(o: &Outbound) -> RawPacket
    where
        V::Wire: Default,
    {
        let mut enc = FrameEncoder::new();
        V::write_play(&mut enc, o, &mut V::Wire::default()).unwrap();
        let mut dec = FrameDecoder::new();
        dec.push(&enc.take());
        dec.next_packet().unwrap().unwrap()
    }
    let o = Outbound::TabComplete {
        id: 3,
        text: t("/ti"),
        assume_command: true,
        block: Some(ghast_protocol::BlockPos::new(1, 2, 3)),
    };
    let p = bodies::<crate::version::V1_8>(&o);
    let s: ghast_protocol::v1_8::play::serverbound::TabComplete = p.decode_as().unwrap();
    assert_eq!(
        (&*s.text, s.block),
        ("/ti", Some(ghast_protocol::BlockPos::new(1, 2, 3)))
    );
    let p = bodies::<crate::version::V1_12_2>(&o);
    let s: ghast_protocol::v1_12_2::play::serverbound::TabComplete = p.decode_as().unwrap();
    assert!(s.assume_command && s.looked_at_block.is_some());
    let p = bodies::<crate::version::V1_16_5>(&o);
    let s: ghast_protocol::v1_16_5::play::serverbound::TabComplete = p.decode_as().unwrap();
    assert_eq!((s.transaction_id, &*s.text), (3, "/ti"));
    let p = bodies::<crate::version::V26_1>(&o);
    let s: ghast_protocol::v26_1::play::serverbound::TabComplete = p.decode_as().unwrap();
    assert_eq!((s.transaction_id, &*s.text), (3, "/ti"));
    #[cfg(feature = "v26_3")]
    {
        let p = bodies::<crate::version::V26_3>(&o);
        assert_eq!(
            p.id,
            ghast_protocol::v26_3::play::serverbound::id::TAB_COMPLETE
        );
    }
    #[cfg(feature = "v26_4")]
    {
        let p = bodies::<crate::version::V26_4>(&o);
        assert_eq!(
            p.id,
            ghast_protocol::v26_4::play::serverbound::id::TAB_COMPLETE
        );
    }
}

/// 26.x: the start of a reconfiguration resets the HUD but keeps the action bar.
#[test]
fn reconfiguration_resets_the_hud() {
    for v in VERSIONS.iter().copied().filter(|v| modern(*v)) {
        let mut e = hud_engine(v);
        feed(&mut e, W::BossAdd(1, "b", 1.0, 0, 0, 0));
        feed(&mut e, W::Header("h", "f"));
        feed(&mut e, W::Times(1, 1, 1));
        feed(&mut e, W::Title("t"));
        feed(&mut e, W::ActionBar("a"));
        tick(&mut e);
        e.handle(Inbound::StartConfiguration);
        let h = e.core.hud.as_deref().unwrap();
        assert!(h.boss_bars().is_empty() && h.header().is_none() && h.title().is_none());
        assert_eq!(h.title_times(), TitleTimes::DEFAULT);
        assert!(h.action_bar().is_some());
    }
}

/// What another login finds of the teams, the scoreboard and the HUD, as in the clients: up to
/// 1.16.5 the scoreboard is the world's and gone with it; on 26.x it is the play listener's, so a
/// login alone keeps it, a reconfiguration empties it at once, and what the server sends between
/// that and the login stays. The HUD outlives a login on every version. (The player list and the
/// teams of the physics: `sim::modern::tests::what_a_new_play_listener_forgets`.)
#[test]
fn what_another_login_keeps() {
    let team = super::tests_self::team_packet;
    let score = |v, s: &[S]| s.iter().map(|s| score_packet(v, s)).collect::<Vec<_>>();
    for &v in VERSIONS {
        let mut e = hud_engine(v);
        e.track_teams(true);
        e.track_scoreboard(true);
        let fill = |e: &mut Engine<Box<dyn Sim>>| {
            feed_raw(e, &team(v));
            let kills = [
                S::Objective("kills", 0, "Kills", false),
                S::Score("Alice", "kills", 5),
                S::Display(crate::scoreboard::SIDEBAR, "kills"),
            ];
            for raw in score(v, &kills) {
                feed_raw(e, &raw);
            }
            feed(e, W::Header("h", "f"));
            feed(e, W::Title("t"));
        };
        // (the team's member, the score, the sidebar), (header, title)
        let has = |e: &Engine<Box<dyn Sim>>| {
            let (t, s) = (e.core.teams.as_deref(), e.core.scoreboard.as_deref());
            let (t, s, h) = (t.unwrap(), s.unwrap(), e.core.hud.as_deref().unwrap());
            (
                [
                    t.team_of("Alice").is_some(),
                    s.score("Alice", "kills").is_some(),
                    s.sidebar(None).is_some(),
                ],
                [h.header().is_some(), h.title().is_some()],
            )
        };
        let revisions = |e: &Engine<Box<dyn Sim>>| {
            let (t, s) = (e.core.teams.as_deref(), e.core.scoreboard.as_deref());
            [t.unwrap().revision(), s.unwrap().revision()]
        };
        fill(&mut e);
        assert_eq!(has(&e), ([true; 3], [true; 2]), "{v:?}");
        let before = revisions(&e);
        join(&mut e);
        assert_eq!(has(&e), ([modern(v); 3], [true; 2]), "{v:?}: a login");
        assert_eq!(revisions(&e) == before, modern(v), "{v:?}");
        if !modern(v) {
            continue;
        }
        e.handle(Inbound::StartConfiguration);
        assert_eq!(has(&e), ([false; 3], [false; 2]), "{v:?}: configuration");
        let [t, s] = revisions(&e);
        assert!(t != before[0] && s != before[1], "{v:?}");
        // The new listener's first packets, before its login.
        fill(&mut e);
        join(&mut e);
        assert_eq!(has(&e), ([true; 3], [true; 2]), "{v:?}: after it");
        e.handle(Inbound::StartConfiguration);
        join(&mut e);
        assert_eq!(has(&e), ([false; 3], [false; 2]), "{v:?}: again");
    }
}

// ---- the oracle golden (`tests/golden/<version>/hud.jsonl.gz`) ----------------------------------

/// The clientbound packet id of a golden packet kind on `v`.
fn golden_packet_id(v: GameVersion, kind: &str) -> i32 {
    macro_rules! legacy {
        ($m:ident, $boss:expr) => {{
            use ghast_protocol::$m::play::clientbound::id;
            match kind {
                "title" => id::TITLE,
                "chat" => id::CHAT,
                "playerlist_header" => id::PLAYERLIST_HEADER,
                "boss_bar" => $boss,
                _ => panic!("{v:?}: golden packet {kind}"),
            }
        }};
    }
    macro_rules! modern {
        ($m:ident) => {{
            use ghast_protocol::$m::play::clientbound::id;
            match kind {
                "set_title_text" => id::SET_TITLE_TEXT,
                "set_title_subtitle" => id::SET_TITLE_SUBTITLE,
                "set_title_time" => id::SET_TITLE_TIME,
                "clear_titles" => id::CLEAR_TITLES,
                "action_bar" => id::ACTION_BAR,
                "system_chat" => id::SYSTEM_CHAT,
                "playerlist_header" => id::PLAYERLIST_HEADER,
                "boss_bar" => id::BOSS_BAR,
                _ => panic!("{v:?}: golden packet {kind}"),
            }
        }};
    }
    match v {
        GameVersion::V1_8_9 => legacy!(v1_8, panic!("1.8.9 has no boss bars")),
        GameVersion::V1_12_2 => {
            legacy!(
                v1_12_2,
                ghast_protocol::v1_12_2::play::clientbound::id::BOSS_BAR
            )
        }
        GameVersion::V1_16_5 => {
            legacy!(
                v1_16_5,
                ghast_protocol::v1_16_5::play::clientbound::id::BOSS_BAR
            )
        }
        GameVersion::V26_1 => modern!(v26_1),
        #[cfg(feature = "v26_3")]
        GameVersion::V26_3 => modern!(v26_3),
        #[cfg(feature = "v26_4")]
        GameVersion::V26_4 => modern!(v26_4),
        _ => modern!(v26_2),
    }
}

fn hex_bytes(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

/// The HUD state of a tick as the golden has it (texts plain; the action bar's text only
/// while it shows, as the client keeps the last one).
fn golden_state(h: &crate::hud::Hud) -> serde_json::Value {
    let s = |t: Option<&Text>| t.map(Text::plain).unwrap_or_default();
    let o = |t: Option<&Text>| t.map(Text::plain);
    let times = h.title_times();
    let bars: Vec<serde_json::Value> = h
        .boss_bars()
        .iter()
        .map(|b| {
            serde_json::json!([
                b.id.to_string(),
                b.title.plain(),
                b.progress.to_bits(),
                format!("{:?}", b.color),
                format!("{:?}", b.style),
                u8::from(b.darken_screen)
                    | u8::from(b.play_music) << 1
                    | u8::from(b.create_fog) << 2
            ])
        })
        .collect();
    serde_json::json!({
        "title": s(h.title_text()),
        "subtitle": s(h.subtitle_text()),
        "title_ticks": h.title_ticks(),
        "times": [times.fade_in, times.stay, times.fade_out],
        "bar": s(h.action_bar()),
        "bar_ticks": h.action_bar_ticks(),
        "header": o(h.header()),
        "footer": o(h.footer()),
        "bosses": bars,
    })
}

/// The golden's state in the form of [`golden_state`].
fn golden_expected(g: &serde_json::Value) -> serde_json::Value {
    let mut g = g.clone();
    if g["bar_ticks"].as_i64() == Some(0) {
        g["bar"] = serde_json::json!("");
    }
    let bosses: Vec<serde_json::Value> = g["bosses"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|b| {
                    let color = BossBarColor::from_wire(b["color"].as_i64().unwrap() as i32);
                    let style = BossBarStyle::from_wire(b["style"].as_i64().unwrap() as i32);
                    let progress = u32::from_str_radix(b["progress"][1].as_str().unwrap(), 16);
                    serde_json::json!([
                        b["id"],
                        b["name"],
                        progress.unwrap(),
                        format!("{:?}", color.unwrap()),
                        format!("{:?}", style.unwrap()),
                        b["flags"]
                    ])
                })
                .collect()
        })
        .unwrap_or_default();
    g["bosses"] = serde_json::json!(bosses);
    g
}

/// Replays `tests/golden/<version>/hud.jsonl.gz` through the engine: each tick's packet bytes
/// (decoded by the version's wire layer, through the HUD filter), one engine tick, then the HUD
/// as the behaviour sees it against the real client's. Returns (cases, ticks, diffs).
fn replay_hud_golden(v: GameVersion) -> (usize, usize, Vec<String>) {
    use std::io::BufRead;
    let path = format!(
        "{}/../../tests/golden/{}/hud.jsonl.gz",
        env!("CARGO_MANIFEST_DIR"),
        v.name()
    );
    let f = std::fs::File::open(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let (mut cases, mut ticks, mut diffs) = (0, 0, Vec::new());
    let mut e = None;
    let mut name = String::new();
    for l in std::io::BufReader::new(flate2::read::GzDecoder::new(f)).lines() {
        let g: serde_json::Value = serde_json::from_str(&l.unwrap()).unwrap();
        if g["type"] == "case" {
            name = g["name"].as_str().unwrap().to_owned();
            e = Some(hud_engine(v));
            cases += 1;
            continue;
        }
        let e = e.as_mut().unwrap();
        for p in g["packets"].as_array().unwrap() {
            let raw = RawPacket {
                id: golden_packet_id(v, p["p"].as_str().unwrap()),
                body: bytes::Bytes::from(hex_bytes(p["hex"].as_str().unwrap())),
            };
            assert!(passes(v, &raw, Interests::HUD), "{v:?}: {p} filtered");
            feed_raw(e, &raw);
        }
        let h = tick(e).3.expect("the HUD is tracked");
        ticks += 1;
        let (ours, want) = (golden_state(&h), golden_expected(&g["hud"]));
        if ours != want && diffs.len() < 20 {
            diffs.push(format!("{v:?} {name} t{}: ours {ours} want {want}", g["t"]));
        }
    }
    (cases, ticks, diffs)
}

fn check_hud_golden(v: GameVersion) {
    let (cases, ticks, diffs) = replay_hud_golden(v);
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
    assert!(
        cases >= 6 && ticks > 1000,
        "{v:?}: {cases} cases, {ticks} ticks"
    );
    println!("{v:?}: {cases} cases, {ticks} ticks, 0 diffs");
}

/// The HUD golden of the real 1.8.9 client: 0 diffs.
#[test]
fn hud_matches_the_oracle_1_8_9() {
    check_hud_golden(GameVersion::V1_8_9);
}

/// The HUD golden of the real 1.12.2 client: 0 diffs.
#[test]
fn hud_matches_the_oracle_1_12_2() {
    check_hud_golden(GameVersion::V1_12_2);
}

/// The HUD golden of the real 1.16.5 client: 0 diffs.
#[test]
fn hud_matches_the_oracle_1_16_5() {
    check_hud_golden(GameVersion::V1_16_5);
}

/// The HUD golden of the real 26.1 client: 0 diffs.
#[test]
fn hud_matches_the_oracle_26_1() {
    check_hud_golden(GameVersion::V26_1);
}

/// The HUD golden of the real 26.2 client: 0 diffs.
#[test]
fn hud_matches_the_oracle_26_2() {
    check_hud_golden(GameVersion::V26_2);
}

/// The HUD golden of the real 26.3 client: 0 diffs.
#[cfg(feature = "v26_3")]
#[test]
fn hud_matches_the_oracle_26_3() {
    check_hud_golden(GameVersion::V26_3);
}

/// The HUD golden of the real 26.4 client: 0 diffs.
#[cfg(feature = "v26_4")]
#[test]
fn hud_matches_the_oracle_26_4() {
    check_hud_golden(GameVersion::V26_4);
}

/// 1.8: command feedback as a 1.8 server sends it (`CommandHandler` failure: a red
/// `ChatComponentTranslation` with its arguments, serialised by Gson with its HTML escapes; a
/// success; a plain system line; player chat; the action bar) reaches the behaviour as chat,
/// with `Interests::CHAT` alone and with the HUD too (the action bar then only as HUD).
#[test]
fn legacy_command_feedback_reaches_chat() {
    // `blockdata 2 4 0 {}` on an unchanged sign: commands.blockdata.failed with the NBT
    let nbt = r#"{x:2,Text4:\"{\\\"extra\\\":[\\\"line \\u003c4\\u003e\\\"],\\\"text\\\":\\\"\\\"}\",y:4,Text3:\"\\\"\\\"\",z:0,id:\"Sign\"}"#;
    let failed =
        format!(r#"{{"translate":"commands.blockdata.failed","with":["{nbt}"],"color":"red"}}"#);
    let lines: [(String, i8); 5] = [
        (failed, 1),
        (
            r#"{"translate":"commands.testfor.success","with":["GhastBot9"]}"#.to_owned(),
            1,
        ),
        (r#"{"text":"Hello","color":"red"}"#.to_owned(), 1),
        (
            r#"{"translate":"chat.type.text","with":[{"text":"Bob"},"hi <3"]}"#.to_owned(),
            0,
        ),
        (r#"{"text":"over the hotbar"}"#.to_owned(), 2),
    ];
    for hud in [false, true] {
        let mut e = engine(GameVersion::V1_8_9);
        join(&mut e);
        e.note_inbound(Instant::now());
        let interests = if hud {
            e.track_hud(true, true);
            Interests::CHAT | Interests::HUD
        } else {
            Interests::CHAT
        };
        for (json, position) in &lines {
            let raw = RawPacket::from_packet(&ghast_protocol::v1_8::play::clientbound::Chat {
                message: ByteString::from(json.clone()),
                position: *position,
            })
            .unwrap();
            assert!(passes(GameVersion::V1_8_9, &raw, interests));
            feed_raw(&mut e, &raw);
        }
        let (_, _, chat, h) = tick(&mut e);
        assert_eq!(chat.len(), 5, "hud {hud}: {chat:?}");
        // the argument as the server's console prints it (the sign's stored JSON keeps its own
        // `<` escapes)
        let want = r#"commands.blockdata.failed {x:2,Text4:"{\"extra\":[\"line LT4GT\"],\"text\":\"\"}",y:4,Text3:"\"\"",z:0,id:"Sign"}"#
            .replace("LT", &format!("\\u{:04x}", 0x3c))
            .replace("GT", &format!("\\u{:04x}", 0x3e));
        assert_eq!(chat[0], want);
        assert_eq!(chat[3], "chat.type.text Bob hi <3");
        assert_eq!(chat[1], "commands.testfor.success GhastBot9");
        assert_eq!(chat[2], "Hello");
        assert_eq!(chat[4], "over the hotbar");
        if hud {
            assert_eq!(text(h.unwrap().action_bar()), Some(t("over the hotbar")));
        }
    }
}

/// A scoreboard packet to build.
#[derive(Debug, Clone, Copy)]
enum S {
    /// Add (0), remove (1) or update (2) an objective with a display name and hearts.
    Objective(&'static str, i8, &'static str, bool),
    /// owner, objective, value.
    Score(&'static str, &'static str, i32),
    /// owner, objective (`None`: every one): legacy score REMOVE, 26.x `reset_score`.
    Reset(&'static str, Option<&'static str>),
    /// slot, objective.
    Display(u8, &'static str),
}

/// 1.8 / 1.12.2 / 1.16.5 bodies (the score and display packets share 1.8's layout).
macro_rules! legacy_score_packet {
    ($v:ident, $s:expr, $display:expr, $kind:expr) => {{
        use ghast_protocol::$v::play::clientbound as cb;
        match *$s {
            S::Objective(n, action, d, hearts) => raw(&cb::ScoreboardObjective {
                name: ByteString::from(n),
                action,
                display_text: (action != 1).then(|| $display(d)),
                r#type: (action != 1).then(|| $kind(hearts)),
            }),
            S::Score(owner, o, value) => raw(&cb::ScoreboardScore {
                item_name: ByteString::from(owner),
                action: 0,
                score_name: ByteString::from(o),
                value: Some(value),
            }),
            S::Reset(owner, o) => raw(&cb::ScoreboardScore {
                item_name: ByteString::from(owner),
                action: 1,
                score_name: ByteString::from(o.unwrap_or("")),
                value: None,
            }),
            S::Display(slot, n) => raw(&cb::ScoreboardDisplayObjective {
                position: slot as i8,
                name: ByteString::from(n),
            }),
        }
    }};
}

macro_rules! modern_score_packet {
    ($v:ident, $s:expr) => {{
        use ghast_protocol::$v::play::clientbound as cb;
        match *$s {
            S::Objective(n, action, d, hearts) => raw(&cb::ScoreboardObjective {
                name: ByteString::from(n),
                action,
                display_text: (action != 1).then(|| nbt(d)),
                r#type: (action != 1).then_some(i32::from(hearts)),
                number_format: (action != 1).then_some(None),
                styling: (action != 1).then_some(None),
            }),
            S::Score(owner, o, value) => raw(&cb::ScoreboardScore {
                item_name: ByteString::from(owner),
                score_name: ByteString::from(o),
                value,
                display_name: None,
                number_format: None,
                styling: None,
            }),
            S::Reset(owner, o) => raw(&cb::ResetScore {
                entity_name: ByteString::from(owner),
                objective_name: o.map(ByteString::from),
            }),
            S::Display(slot, n) => raw(&cb::ScoreboardDisplayObjective {
                position: i32::from(slot),
                name: ByteString::from(n),
            }),
        }
    }};
}

fn score_packet(v: GameVersion, s: &S) -> RawPacket {
    let s8 = |d: &str| ByteString::from(d);
    let kind8 = |h: bool| ByteString::from(if h { "hearts" } else { "integer" });
    match v {
        GameVersion::V1_8_9 => legacy_score_packet!(v1_8, s, s8, kind8),
        GameVersion::V1_12_2 => legacy_score_packet!(v1_12_2, s, s8, kind8),
        GameVersion::V1_16_5 => legacy_score_packet!(v1_16_5, s, json, i32::from),
        GameVersion::V26_1 => modern_score_packet!(v26_1, s),
        #[cfg(feature = "v26_3")]
        GameVersion::V26_3 => modern_score_packet!(v26_3, s),
        #[cfg(feature = "v26_4")]
        GameVersion::V26_4 => modern_score_packet!(v26_4, s),
        _ => modern_score_packet!(v26_2, s),
    }
    .unwrap()
}

/// The scoreboard (`Interests::SCOREBOARD`) from real packet bodies on every version: the
/// filter, the decoders, the engine's store, the sidebar order, resets, removal and a join.
#[test]
fn scoreboard_on_every_version() {
    use crate::scoreboard::{SIDEBAR, SIDEBAR_TEAM};
    for &v in VERSIONS {
        let script = [
            S::Objective("kills", 0, "Kills", false),
            S::Objective("hp", 0, "HP", true),
            S::Score("Alice", "kills", 5),
            S::Score("Bob", "kills", 7),
            S::Score("#fake", "kills", 9),
            S::Score("Bob", "hp", 20),
            S::Display(SIDEBAR, "kills"),
            S::Display(SIDEBAR_TEAM + 4, "hp"),
        ];
        let mut e = engine(v);
        join(&mut e);
        e.note_inbound(Instant::now());
        for s in &script {
            let raw = score_packet(v, s);
            assert!(!passes(v, &raw, Interests::NONE), "{v:?} {s:?}");
            assert!(passes(v, &raw, Interests::SCOREBOARD), "{v:?} {s:?}");
            // without the store a decoded packet is ignored
            feed_raw(&mut e, &raw);
        }
        assert!(e.core.scoreboard.is_none());
        e.track_scoreboard(true);
        for s in &script {
            feed_raw(&mut e, &score_packet(v, s));
        }
        let read = |e: &mut Engine<Box<dyn Sim>>, color: Option<u8>| {
            let mut out = None;
            e.note_inbound(Instant::now());
            e.tick(
                &mut Script(|ctx: &mut TickContext<'_>| {
                    out = ctx.scoreboard().map(|b| {
                        b.sidebar(color).map(|(o, lines)| {
                            let lines: Vec<(String, i32)> = lines
                                .iter()
                                .map(|(n, s)| ((*n).to_owned(), s.value))
                                .collect();
                            (o.display_name.clone(), o.hearts, lines)
                        })
                    });
                }),
                Instant::now(),
            );
            out.expect("tracked")
        };
        let (name, hearts, lines) = read(&mut e, None).expect("shown");
        assert_eq!((name.as_str(), hearts), ("Kills", false), "{v:?}");
        assert_eq!(lines, [(t("Bob"), 7), (t("Alice"), 5)], "{v:?}");
        let (name, hearts, _) = read(&mut e, Some(4)).unwrap();
        assert_eq!((name.as_str(), hearts), ("HP", true), "{v:?}");
        // A reset of one objective, then of every one; then the objective goes.
        feed_raw(&mut e, &score_packet(v, &S::Reset("Bob", Some("kills"))));
        let b = e.core.scoreboard.as_deref().unwrap();
        assert!(b.score("Bob", "kills").is_none() && b.score("Bob", "hp").is_some());
        feed_raw(&mut e, &score_packet(v, &S::Reset("Bob", None)));
        assert!(
            e.core
                .scoreboard
                .as_deref()
                .unwrap()
                .score("Bob", "hp")
                .is_none()
        );
        feed_raw(&mut e, &score_packet(v, &S::Objective("hp", 1, "", false)));
        assert_eq!(read(&mut e, Some(4)).unwrap().0, "Kills", "{v:?}");
        // A new level has an empty scoreboard (26.x: a new play listener).
        if modern(v) {
            e.handle(Inbound::StartConfiguration);
        }
        join(&mut e);
        assert!(read(&mut e, None).is_none(), "{v:?}");
        e.track_scoreboard(false);
        assert!(e.core.scoreboard.is_none());
    }
}

/// A system message made of one `translate` component, on every version: `plain` writes the
/// key and arguments, `plain_with` renders a caller's table, `translation` gives key and args.
#[test]
fn system_messages_translate_through_a_table() {
    use ghast_protocol::nbt::{Compound, List, tag};
    let json =
        r#"{"translate":"commands.list.players","with":["2","20",{"text":"A, B"}],"extra":["."]}"#;
    let s = |v: &str| Tag::String(v.into());
    let component = AnonNbt::from_tag(&Tag::Compound(Compound(vec![
        ("translate".into(), s("commands.list.players")),
        (
            "with".into(),
            Tag::List(List {
                elem_type: tag::STRING,
                items: vec![s("2"), s("20"), s("A, B")],
            }),
        ),
        (
            "extra".into(),
            Tag::List(List {
                elem_type: tag::STRING,
                items: vec![s(".")],
            }),
        ),
    ])))
    .unwrap();
    let table: std::collections::HashMap<&str, &str> = [(
        "commands.list.players",
        "There are %s of a max of %s players online: %s",
    )]
    .into_iter()
    .collect();
    for &v in VERSIONS {
        let raw = match v {
            GameVersion::V1_8_9 => raw(&ghast_protocol::v1_8::play::clientbound::Chat {
                message: ByteString::from(json),
                position: 1,
            }),
            GameVersion::V1_12_2 => raw(&ghast_protocol::v1_12_2::play::clientbound::Chat {
                message: ByteString::from(json),
                position: 1,
            }),
            GameVersion::V1_16_5 => raw(&ghast_protocol::v1_16_5::play::clientbound::Chat {
                message: ByteString::from(json),
                position: 1,
                sender: uuid::Uuid::nil(),
            }),
            _ => packet(v, &W::ChatSystem("x")).map(|r| {
                // The same packet with the translate component as its content.
                let mut b = bytes::BytesMut::new();
                b.extend_from_slice(component.as_bytes());
                b.extend_from_slice(&[0]);
                RawPacket::new(r.id, b.freeze())
            }),
        }
        .unwrap();
        let mut e = engine(v);
        join(&mut e);
        feed_raw(&mut e, &raw);
        let mut msgs = Vec::new();
        e.note_inbound(Instant::now());
        e.tick(
            &mut Script(|ctx: &mut TickContext<'_>| msgs = ctx.events().chat.clone()),
            Instant::now(),
        );
        assert_eq!(msgs.len(), 1, "{v:?}");
        let m = &msgs[0];
        assert_eq!(m.plain(), "commands.list.players 2 20 A, B.", "{v:?}");
        assert_eq!(
            m.plain_with(&table),
            "There are 2 of a max of 20 players online: A, B.",
            "{v:?}"
        );
        let t = m.translation().expect("a translate component");
        assert_eq!(t.key, "commands.list.players", "{v:?}");
        assert_eq!(t.args, ["2", "20", "A, B"], "{v:?}");
    }
}
