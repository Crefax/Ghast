//! The pack manager against the vanilla client's state machine (`ServerPackManager`,
//! `DownloadedPackSource`, 26.3 decompile; `onResourcePackSend` 1.8 – 1.16): the statuses per
//! offer and the clock tick at which each goes out.

use super::*;

fn setup(v: GameVersion, policy: ResourcePackPolicy, timing: PackTiming) -> Box<ServerPacks> {
    // The rest is the download setting, a field only with `resource-pack-download`.
    #[allow(clippy::needless_update)]
    let config = PackConfig {
        policy,
        timing,
        ..PackConfig::default()
    };
    ServerPacks::new(&PackSetup {
        config: Arc::new(config),
        facts: PackFacts::of(v),
        legacy_answer: None,
    })
}

fn offer(id: u128, required: bool, url: &str) -> ResourcePackOffer {
    ResourcePackOffer {
        id: Some(Uuid::from_u128(id)),
        url: url.to_owned(),
        hash: String::new(),
        required: Some(required),
        prompt: None,
        valid_url: modern_url_valid(url),
    }
}

fn legacy(url: &str, hash: &str) -> ResourcePackOffer {
    ResourcePackOffer {
        id: None,
        url: url.to_owned(),
        hash: hash.to_owned(),
        required: None,
        prompt: None,
        valid_url: !url.starts_with("level://"),
    }
}

const URL: &str = "https://example.invalid/pack.zip";

/// The answers since the last call: (offer, wire status).
fn take(p: &mut ServerPacks) -> Vec<(u32, i32)> {
    p.answers.drain(..).map(|(o, _, s)| (o, s.wire())).collect()
}

/// Runs the clock tick by tick: (tick, offer, wire status) of every answer.
fn timeline(p: &mut ServerPacks, ticks: u64) -> Vec<(u64, u32, i32)> {
    let mut out: Vec<_> = take(p).into_iter().map(|(o, s)| (0, o, s)).collect();
    for t in 1..=ticks {
        if p.next_due().is_some() {
            p.advance(1);
        }
        out.extend(take(p).into_iter().map(|(o, s)| (t, o, s)));
    }
    out
}

#[test]
fn default_policy_answers_like_today() {
    let mut p = setup(
        GameVersion::V26_1,
        ResourcePackPolicy::default(),
        PackTiming::new(),
    );
    p.offer(offer(1, true, URL));
    assert_eq!(take(&mut p), [(0, 3), (0, 4), (0, 0)]);
    p.offer(offer(2, false, URL));
    assert_eq!(take(&mut p), [(1, 1)]);
    // `parseResourcePackUrl`: not http / https → invalid URL, whatever the policy.
    p.offer(offer(3, true, "ftp://example.invalid/p.zip"));
    assert_eq!(take(&mut p), [(2, 5)]);
    assert_eq!(p.next_due(), None);
    // Every step is an event, in order.
    let sent: Vec<_> = p
        .events
        .iter()
        .filter_map(|e| match e {
            ResourcePackEvent::Sent { offer, status, .. } => Some((*offer, status.wire())),
            _ => None,
        })
        .collect();
    assert_eq!(sent, [(0, 3), (0, 4), (0, 0), (1, 1), (2, 5)]);
    assert!(matches!(
        p.events[0],
        ResourcePackEvent::Offered {
            offer: 0,
            decision: Some(PackDecision::Accept),
            ..
        }
    ));
    assert!(matches!(
        p.events.last(),
        Some(ResourcePackEvent::Sent {
            status: PackStatus::InvalidUrl,
            ..
        })
    ));
}

#[test]
fn policies_decide() {
    let cases = [
        (ResourcePackPolicy::DeclineAll, [1, 1]),
        (ResourcePackPolicy::AcceptRequired, [0, 1]),
        (ResourcePackPolicy::AcceptAll, [0, 0]),
        (
            ResourcePackPolicy::custom(|o| {
                if o.id == Some(Uuid::from_u128(2)) {
                    PackDecision::Accept
                } else {
                    PackDecision::Decline
                }
            }),
            [1, 0],
        ),
    ];
    for (policy, want) in cases {
        let mut p = setup(GameVersion::V26_4, policy.clone(), PackTiming::new());
        p.offer(offer(1, true, URL));
        p.offer(offer(2, false, URL));
        let last: Vec<i32> = [0, 1].map(|o| take_last(&mut p, o)).into_iter().collect();
        assert_eq!(last, want, "{policy:?}");
    }
}

/// The final status of `offer` among the answers so far (does not drain).
fn take_last(p: &mut ServerPacks, offer: u32) -> i32 {
    p.answers
        .iter()
        .rev()
        .find(|a| a.0 == offer)
        .map(|a| a.2.wire())
        .unwrap()
}

#[test]
fn legacy_statuses() {
    for v in [
        GameVersion::V1_8_9,
        GameVersion::V1_12_2,
        GameVersion::V1_16_5,
    ] {
        let mut p = setup(v, ResourcePackPolicy::default(), PackTiming::new());
        p.offer(legacy(URL, "abc"));
        // No "downloaded" status before 1.20.3.
        assert_eq!(take(&mut p), [(0, 3), (0, 0)], "{v:?}");
        p.offer(legacy("level://world/resources.zip", ""));
        assert_eq!(take(&mut p), [(1, 2)], "{v:?}");
        let mut p = setup(v, ResourcePackPolicy::DeclineAll, PackTiming::new());
        p.offer(legacy(URL, ""));
        assert_eq!(take(&mut p), [(0, 1)], "{v:?}");
    }
}

#[test]
fn delays_follow_the_vanilla_steps() {
    let timing = PackTiming::new().answer(2..=2).download(3..=3).load(5..=5);
    let mut p = setup(GameVersion::V26_1, ResourcePackPolicy::AcceptAll, timing);
    p.offer(offer(1, true, URL));
    assert_eq!(p.next_due(), Some(2));
    assert_eq!(
        timeline(&mut p, 20),
        [(2, 0, 3), (5, 0, 4), (10, 0, 0)],
        "accepted after the prompt, downloaded, loaded after the reload"
    );
    assert_eq!(p.next_due(), None);
    // A delayed "no" is sent when its time comes (the prompt's answer).
    let mut p = setup(GameVersion::V26_1, ResourcePackPolicy::DeclineAll, timing);
    p.offer(offer(1, true, URL));
    assert_eq!(timeline(&mut p, 5), [(2, 0, 1)]);
    // Legacy: accepted, then loaded (no downloaded status).
    let mut p = setup(GameVersion::V1_8_9, ResourcePackPolicy::AcceptAll, timing);
    p.offer(legacy(URL, ""));
    assert_eq!(timeline(&mut p, 20), [(2, 0, 3), (10, 0, 0)]);
}

#[test]
fn packs_offered_together_share_the_download_and_the_reload() {
    let timing = PackTiming::new().download(4..=4).load(6..=6);
    let mut p = setup(GameVersion::V26_2, ResourcePackPolicy::AcceptAll, timing);
    p.offer(offer(1, true, URL));
    p.offer(offer(2, false, URL));
    // Each push starts its own batch (vanilla updates after every push); the queue runs them
    // one after another, so the second ends 4 ticks after the first. The reload waits for
    // every download.
    assert_eq!(
        timeline(&mut p, 30),
        [
            (0, 0, 3),
            (0, 1, 3),
            (4, 0, 4),
            (8, 1, 4),
            (14, 0, 0),
            (14, 1, 0)
        ]
    );
}

#[test]
fn a_pack_offered_while_another_loads_waits_for_the_reload() {
    let timing = PackTiming::new().load(10..=10);
    let mut p = setup(GameVersion::V26_3, ResourcePackPolicy::AcceptAll, timing);
    p.offer(offer(1, true, URL));
    for _ in 0..3 {
        p.advance(1);
    }
    p.offer(offer(2, true, URL));
    // `triggerReloadIfNeeded` returns while a reload is pending: the second pack is loaded by
    // the next reload, which keeps the first and (vanilla's `onSuccess` over every pack it
    // loads) reports it loaded once more.
    assert_eq!(
        timeline(&mut p, 30),
        [
            (0, 0, 3),
            (0, 0, 4),
            (0, 1, 3),
            (0, 1, 4),
            (7, 0, 0),
            (17, 0, 0),
            (17, 1, 0)
        ]
    );
}

#[test]
fn removed_and_replaced_packs_get_no_final_answer() {
    let timing = PackTiming::new().download(5..=5).load(5..=5);
    // Removed while downloading: nothing more is sent.
    let mut p = setup(GameVersion::V26_1, ResourcePackPolicy::AcceptAll, timing);
    p.offer(offer(1, true, URL));
    p.advance(2);
    p.pop(Some(Uuid::from_u128(1)));
    assert_eq!(timeline(&mut p, 20), [(0, 0, 3)]);
    assert!(
        p.events
            .contains(&ResourcePackEvent::Removed(Some(Uuid::from_u128(1))))
    );
    // Replaced by a push with the same id: the old one goes silently, the new one loads.
    let mut p = setup(GameVersion::V26_1, ResourcePackPolicy::AcceptAll, timing);
    p.offer(offer(1, true, URL));
    p.advance(1);
    p.offer(offer(1, true, URL));
    assert_eq!(
        timeline(&mut p, 30),
        // The queue still runs the old pack's batch (due at clock 5) first.
        [(0, 0, 3), (0, 1, 3), (9, 1, 4), (14, 1, 0)]
    );
    // Remove all after loading: no answer, the manager settles.
    p.pop(None);
    assert_eq!(timeline(&mut p, 30), []);
    assert!(p.packs.is_empty());
}

/// A server that floods required packs: the first [`MAX_PACKS`] are kept (each reload reports
/// every kept pack loaded again, like vanilla's `onSuccess`), the rest are declined at once and
/// not kept; the events stop at [`MAX_PENDING_PACKS`] and count the rest.
#[test]
fn a_pack_flood_is_capped() {
    let mut p = setup(
        GameVersion::V26_1,
        ResourcePackPolicy::default(),
        PackTiming::new(),
    );
    let n = 2000u32;
    for i in 0..n {
        p.offer(offer(u128::from(i) + 1, true, URL));
    }
    let answers = take(&mut p);
    let cap = MAX_PACKS as u32;
    // Kept pack k (0-based): accepted, downloaded, then k + 1 "loaded" (its own reload and
    // each later one).
    let want_len = (0..cap).map(|k| 2 + k as usize + 1).sum::<usize>() + (n - cap) as usize;
    assert_eq!(answers.len(), want_len);
    for o in cap..n {
        assert_eq!(
            answers.iter().filter(|a| a.0 == o).collect::<Vec<_>>(),
            [&(o, 1)],
            "offer {o}"
        );
    }
    assert_eq!(p.packs.len(), MAX_PACKS);
    assert!(p.packs.iter().all(|p| !p.reload_load && !p.reload_unload));
    assert_eq!(p.events.len(), MAX_PENDING_PACKS);
    assert_eq!(p.events_dropped, n as usize + want_len - MAX_PENDING_PACKS);
    assert!(p.events.iter().any(|e| matches!(
        e,
        ResourcePackEvent::Offered {
            decision: Some(PackDecision::Accept),
            ..
        }
    )));
    // A replacement (same id) takes its predecessor's place, so it is not over the cap.
    p.offer(offer(1, true, URL));
    let last = take(&mut p);
    assert!(last.contains(&(n, 3)) && last.contains(&(n, 0)), "{last:?}");
    // Removing every pack frees the slots.
    p.pop(None);
    take(&mut p);
    assert!(p.packs.is_empty());
    p.offer(offer(9999, true, URL));
    assert_eq!(take(&mut p), [(n + 1, 3), (n + 1, 4), (n + 1, 0)]);
}

#[test]
fn legacy_new_pack_cancels_the_loading_one() {
    let timing = PackTiming::new().download(5..=5);
    let mut p = setup(GameVersion::V1_16_5, ResourcePackPolicy::AcceptAll, timing);
    p.offer(legacy(URL, "a"));
    p.advance(2);
    p.offer(legacy(URL, "b"));
    // `clear()` cancels the first download: its callback answers "failed download" after the
    // new pack's "accepted".
    assert_eq!(
        timeline(&mut p, 20),
        [(0, 0, 3), (0, 1, 3), (0, 0, 2), (5, 1, 0)]
    );
    // A loaded pack is replaced silently.
    p.offer(legacy(URL, "c"));
    assert_eq!(timeline(&mut p, 20), [(0, 2, 3), (5, 2, 0)]);
}

#[test]
fn jitter_stays_in_its_range() {
    let timing = PackTiming::new().answer(3..=7);
    let mut p = setup(GameVersion::V26_1, ResourcePackPolicy::AcceptAll, timing);
    let mut seen = std::collections::BTreeSet::new();
    for i in 0..64 {
        let at = p.clock();
        p.offer(offer(i, true, URL));
        let due = p.next_due().unwrap() - at;
        assert!((3..=7).contains(&due), "{due}");
        seen.insert(due);
        while p.next_due().is_some() {
            p.advance(1);
        }
        take(&mut p);
    }
    assert!(seen.len() > 2, "{seen:?}");
    // A reversed range is the same range.
    #[allow(clippy::reversed_empty_ranges)]
    let reversed = 9..=4;
    assert_eq!(PackTiming::new().load(reversed).load_ticks(), 4..=9);
}

#[test]
fn modern_url_check() {
    for (url, ok) in [
        ("https://example.invalid/p.zip", true),
        ("http://example.invalid:8080/p.zip?x#y", true),
        ("HTTPS://example.invalid/p.zip", true),
        ("http://[::1]:80/p.zip", true),
        ("http://example.invalid:/p.zip", true),
        ("http:p.zip", true),
        ("ftp://example.invalid/p.zip", false),
        ("level://world/resources.zip", false),
        ("example.invalid/p.zip", false),
        ("http://example.invalid:80a/p.zip", false),
        ("http://[::1/p.zip", false),
        ("http://example.invalid:99999999999/p.zip", false),
    ] {
        assert_eq!(modern_url_valid(url), ok, "{url}");
    }
}

#[test]
fn announced_hashes() {
    let lower = "0123456789abcdef0123456789abcdef01234567";
    let upper = lower.to_uppercase();
    assert!(sha1_hex(lower, false).is_some());
    assert!(sha1_hex(&upper, true).is_some());
    // 1.8.9's pattern is lower case only.
    assert!(sha1_hex(&upper, false).is_none());
    assert!(sha1_hex("abc", true).is_none());
    assert_eq!(&*truncate_hash(&format!("{lower}ff")), lower);
}
