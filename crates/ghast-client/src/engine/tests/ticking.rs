//! The server's tick rate on 26.x (`ticking_state` / `ticking_step`, the `/tick` command),
//! decoded by the version's wire layer: the state the behaviour reads, the change event, and
//! the game time standing still while the game is frozen with no steps left
//! (`TickRateManager.tick` before `ClientLevel.tickTime`).

use super::tests::{Script, engine, join};
use super::*;
use crate::common::TickRate;
use crate::version::ClientVersion;
use bytes::BufMut;
use ghast_protocol::RawPacket;
use ghast_protocol::codec::McWrite;

/// Every 26.x version compiled in.
fn versions() -> Vec<GameVersion> {
    #[allow(unused_mut)]
    let mut v = vec![GameVersion::V26_1];
    #[cfg(feature = "v26_2")]
    v.push(GameVersion::V26_2);
    #[cfg(feature = "v26_3")]
    v.push(GameVersion::V26_3);
    #[cfg(feature = "v26_4")]
    v.push(GameVersion::V26_4);
    v
}

fn decode(v: GameVersion, raw: &RawPacket) -> Inbound {
    macro_rules! run {
        ($m:ident) => {{
            let f = crate::version::$m::play_filter(Interests::default());
            assert!(f.contains(raw.id), "{v:?}: 0x{:02x} filtered out", raw.id);
            crate::version::$m::decode_play(raw, &mut Default::default())
        }};
    }
    let p = match v {
        GameVersion::V26_1 => run!(V26_1),
        #[cfg(feature = "v26_2")]
        GameVersion::V26_2 => run!(V26_2),
        #[cfg(feature = "v26_3")]
        GameVersion::V26_3 => run!(V26_3),
        #[cfg(feature = "v26_4")]
        GameVersion::V26_4 => run!(V26_4),
        _ => unreachable!("{v:?}"),
    };
    p.unwrap().expect("decoded")
}

fn state(v: GameVersion, rate: f32, frozen: bool) -> RawPacket {
    let mut b = bytes::BytesMut::new();
    b.put_f32(rate);
    b.put_u8(u8::from(frozen));
    RawPacket::new(modern_cb_id!(v, SET_TICKING_STATE), b.freeze())
}

fn step(v: GameVersion, steps: i32) -> RawPacket {
    let mut b = bytes::BytesMut::new();
    b.put_varint(steps);
    RawPacket::new(modern_cb_id!(v, STEP_TICK), b.freeze())
}

/// `update_time` with game time `age` and no clocks.
fn time(v: GameVersion, age: i64) -> RawPacket {
    let mut b = bytes::BytesMut::new();
    b.put_i64(age);
    b.put_varint(0);
    RawPacket::new(modern_cb_id!(v, UPDATE_TIME), b.freeze())
}

#[test]
fn freeze_and_step_hold_the_game_time() {
    for v in versions() {
        let mut e = engine(v);
        join(&mut e);
        let t0 = Instant::now();
        // One tick: the behaviour's view of the state, the event and the game time.
        let tick = |e: &mut Engine<Box<dyn Sim>>| {
            let mut seen = None;
            e.note_inbound(t0);
            let mut b = Script(|ctx: &mut TickContext<'_>| {
                seen = Some((
                    ctx.tick_rate(),
                    ctx.events().tick_rate_changed(),
                    ctx.world_time().map(|t| t.age),
                ));
            });
            e.tick(&mut b, t0);
            seen.expect("behaviour ticked")
        };
        let (r, changed, _) = tick(&mut e);
        assert_eq!(r, TickRate::default(), "{v:?}");
        assert!(!changed);
        e.handle(decode(v, &time(v, 1000)));
        assert_eq!(tick(&mut e).2, Some(1001), "{v:?}");
        // /tick freeze: the game time stands still.
        e.handle(decode(v, &state(v, 20.0, true)));
        let (r, changed, age) = tick(&mut e);
        assert!(r.frozen && changed && r.rate == 20.0, "{v:?} {r:?}");
        assert_eq!(age, Some(1001), "{v:?}");
        let (_, changed, age) = tick(&mut e);
        assert!(!changed);
        assert_eq!(age, Some(1001), "{v:?}");
        // /tick step 2: two ticks run, then it stands still again.
        e.handle(decode(v, &step(v, 2)));
        let ages: Vec<_> = (0..4).map(|_| tick(&mut e).2).collect();
        assert_eq!(
            ages,
            [Some(1002), Some(1003), Some(1003), Some(1003)],
            "{v:?}"
        );
        assert_eq!(e.core.time.tick_rate().frozen_steps, 0);
        // /tick rate 5 and unfreeze: the rate is kept, the time runs (ghast keeps 50 ms ticks).
        e.handle(decode(v, &state(v, 5.0, false)));
        let (r, changed, age) = tick(&mut e);
        assert!(!r.frozen && changed && r.rate == 5.0, "{v:?}");
        assert_eq!(r.millis_per_tick(), 200.0);
        assert_eq!(age, Some(1004), "{v:?}");
        // TickRateManager.setTickRate: at least 1.
        e.handle(decode(v, &state(v, 0.25, false)));
        assert_eq!(tick(&mut e).0.rate, 1.0);
    }
}
