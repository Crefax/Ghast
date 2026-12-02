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
#[cfg(not(feature = "v26_3"))]
const VERSIONS: [GameVersion; 5] = [
    GameVersion::V1_8_9,
    GameVersion::V1_12_2,
    GameVersion::V1_16_5,
    GameVersion::V26_1,
    GameVersion::V26_2,
];
/// With 26.3.
#[cfg(feature = "v26_3")]
const VERSIONS: [GameVersion; 6] = [
    GameVersion::V1_8_9,
    GameVersion::V1_12_2,
    GameVersion::V1_16_5,
    GameVersion::V26_1,
    GameVersion::V26_2,
    GameVersion::V26_3,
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

fn json(s: &str) -> ByteString {
    ByteString::from(format!("{{\"text\":\"{s}\"}}"))
}

fn nbt(s: &str) -> AnonNbt {
    AnonNbt::from_tag(&Tag::String(s.into())).unwrap()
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
    for v in VERSIONS {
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

/// `clear` and `reset` per version.
#[test]
fn clear_and_reset_per_version() {
    for v in VERSIONS {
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
    for v in VERSIONS {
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

/// Header and footer: 1.8 / 1.12 keep an empty one, 1.16.5 / 26.x drop it.
#[test]
fn tab_list_header_footer() {
    for v in VERSIONS {
        let mut e = hud_engine(v);
        feed(&mut e, W::Header("Welcome", ""));
        let (ev, _, _, h) = tick(&mut e);
        assert_eq!(ev, vec![HudEvent::TabList], "{v:?}");
        let h = h.unwrap();
        assert_eq!(text(h.header()), Some(t("Welcome")), "{v:?}");
        let legacy = matches!(v, GameVersion::V1_8_9 | GameVersion::V1_12_2);
        assert_eq!(h.footer().is_some(), legacy, "{v:?}");
    }
}

/// Boss bars (1.9+): add, every update, the fog flag rules, remove; 1.8 has none.
#[test]
fn boss_bars_per_version() {
    for v in VERSIONS {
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
    for v in VERSIONS {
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
    for v in VERSIONS {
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
}

/// 26.x: the start of a reconfiguration resets the HUD but keeps the action bar.
#[test]
fn reconfiguration_resets_the_hud() {
    for v in VERSIONS.into_iter().filter(|v| modern(*v)) {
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
