// The shared body of the modern entity tracking replays (`oracle_26_1.rs`, `oracle_26_2.rs`,
// `oracle_26_3.rs`),
// included after the version aliases `ver`, `data_v`, `id` and the items `GOLDEN`,
// `ORDER_RATCHET`, `RIDER_POS_RATCHET`, `login`, `world`, `no_collision`.

fn hex(s: &str) -> Vec<u8> {
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

fn h64(v: &Value) -> u64 {
    u64::from_str_radix(v.as_str().unwrap(), 16).unwrap()
}

fn h32(v: &Value) -> u32 {
    u32::from_str_radix(v.as_str().unwrap(), 16).unwrap()
}

fn packet_id(name: &str) -> i32 {
    match name {
        "add_entity" => id::SPAWN_ENTITY,
        "move_entity_pos" => id::REL_ENTITY_MOVE,
        "move_entity_pos_rot" => id::ENTITY_MOVE_LOOK,
        "move_entity_rot" => id::ENTITY_LOOK,
        "entity_position_sync" => id::SYNC_ENTITY_POSITION,
        "teleport_entity" => id::ENTITY_TELEPORT,
        "rotate_head" => id::ENTITY_HEAD_ROTATION,
        "set_entity_motion" => id::ENTITY_VELOCITY,
        "set_entity_data" => id::ENTITY_METADATA,
        "update_attributes" => id::ENTITY_UPDATE_ATTRIBUTES,
        "remove_entities" => id::ENTITY_DESTROY,
        "take_item_entity" => id::COLLECT,
        "set_passengers" => id::SET_PASSENGERS,
        "set_entity_link" => id::ATTACH_ENTITY,
        "player_info_update" => id::PLAYER_INFO,
        "player_info_remove" => id::PLAYER_REMOVE,
        "forget_level_chunk" => id::UNLOAD_CHUNK,
        "set_time" => id::UPDATE_TIME,
        "level_chunk_with_light" => id::MAP_CHUNK,
        other => panic!("unknown packet {other}"),
    }
}

fn player_uuid(k: u64) -> uuid::Uuid {
    uuid::Uuid::from_u64_pair(0x7072_6f66_696c_6500, k)
}

static ORDER_MISS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static ORDER_SEEN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Entity-ticks of entities that rode in their case (compared, see `check`), and how many of
/// them differ (all, and those while riding).
static RIDER_SEEN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static RIDER_MISS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static RIDER_MISS_RIDING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// `Err` with a message unless `a == b`.
macro_rules! same {
    ($a:expr, $b:expr, $($m:tt)+) => {
        let (a, b) = (&$a, &$b);
        if a != b {
            return Err(format!("{}: ours {a:?} real {b:?}", format!($($m)+)));
        }
    };
}

/// One entity's position, rotation, head / body turn, ground flag, ticking flag, box (and pick
/// radius) against the dump: the number of fields compared, or the first difference.
fn compare(t: &Tracker, e: &Entity, w: &Value, l: &str) -> Result<usize, String> {
    let mut fields = 0;
    let pos = e.position().map(f64::to_bits);
    let wp: Vec<u64> = w["pos"].as_array().unwrap().iter().map(h64).collect();
    same!(pos.to_vec(), wp, "{l}: pos {:?}", e.position());
    let rot = w["rot"].as_array().unwrap();
    same!(e.yaw().to_bits(), h32(&rot[0]), "{l}: yaw {}", e.yaw());
    same!(e.pitch().to_bits(), h32(&rot[1]), "{l}: pitch {}", e.pitch());
    // Head and body turn: exact for living entities except mobs with their own body control
    // (camels are modelled) and players' body (turned from movement).
    let td = ver::entity_type(e).unwrap();
    use data_v::entities::type_flags as tf;
    let camel = matches!(td.name, "camel" | "camel_husk");
    let custom_body = td.flags & tf::MOB != 0 && td.flags & tf::DEFAULT_BODY == 0 && !camel;
    if let Some(h) = w.get("head").filter(|_| !custom_body) {
        same!(e.head_yaw().to_bits(), h32(h), "{l}: head {}", e.head_yaw());
        let body_known = td.flags & tf::MOB != 0 || td.flags_meta.is_some();
        if body_known {
            let b = ver::body_yaw(e);
            same!(b.to_bits(), h32(&w["body"]), "{l}: body {b}");
        }
    }
    same!(e.on_ground(), w["ground"].as_bool().unwrap(), "{l}: on ground");
    same!(t.is_ticking(e), w["ticking"].as_bool().unwrap(), "{l}: ticking");
    let wb: Vec<u64> = w["box"].as_array().unwrap().iter().map(h64).collect();
    // The box dump (`entity_boxes`): every type has its box, and the pick radius is recorded.
    if let Some(r) = w.get("pick_radius") {
        let p = ver::pick_radius(e);
        same!(p.to_bits(), h32(r), "{l}: pick radius {p}");
        same!(e.bounding_box().is_some(), true, "{l}: no box");
        fields += 1;
    }
    match e.bounding_box() {
        Some(b) => {
            same!(b.map(f64::to_bits).to_vec(), wb, "{l}: box {b:?}");
        }
        None => {
            let no_box = ver::entity_type(e).is_none_or(|t| t.flags & tf::NO_BOX != 0);
            same!(no_box, true, "{l}: no box");
        }
    }
    Ok(fields + 9)
}

struct Case {
    tracker: Tracker,
    name: String,
    /// 26.3 dumps: the case's moves carry stepped position paths.
    stepped: bool,
    /// The dump's level ticks its game time (`ClientLevel.tickTime` after each tick) and the
    /// server may set it (`set_time`). Older cases keep the game time at 0: the replay sets it
    /// to 0 before each tick.
    game_time: bool,
    /// `ORACLE_KEEP_GOING`: the first difference (the case is not replayed further).
    failed: Option<String>,
}

/// `ORACLE_KEEP_GOING=1`: a difference ends only its case; the replay lists every failing case
/// (with its first difference) and fails at the end.
fn keep_going() -> bool {
    std::env::var_os("ORACLE_KEEP_GOING").is_some()
}

fn check(t: &Tracker, tick: &Value, label: &str) -> usize {
    let mut fields = 0;
    let want = tick["entities"].as_array().unwrap();
    let mut got: Vec<&Entity> = t.iter().collect();
    got.sort_by_key(|e| e.id());
    let ids: Vec<i32> = got.iter().map(|e| e.id()).collect();
    let want_ids: Vec<i32> = want
        .iter()
        .map(|e| e["id"].as_i64().unwrap() as i32)
        .collect();
    assert_eq!(ids, want_ids, "{label}: entity ids");
    // The box dump has no riders: its tick order must be equal (not counted in the ratchet).
    let boxes = want.iter().any(|w| w.get("pick_radius").is_some());
    if let Some(order) = tick.get("tick_order").and_then(Value::as_array) {
        let want: Vec<i32> = order.iter().map(|v| v.as_i64().unwrap() as i32).collect();
        if boxes {
            assert_eq!(t.tick_order(), want, "{label}: tick order");
        } else if t.tick_order() != want {
            ORDER_MISS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if std::env::var("ORDER_DEBUG").is_ok() {
                eprintln!(
                    "{label}: tick order ours {:?} real {want:?}",
                    t.tick_order()
                );
            }
        }
        if !boxes {
            ORDER_SEEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
    for (e, w) in got.iter().zip(want) {
        let l = format!("{label} entity {} {}", e.id(), w["type"].as_str().unwrap());
        if let Ok(d) = std::env::var("ORACLE_DEBUG")
            && label.starts_with(&format!("case {} ", d.split(':').next().unwrap()))
            && d.split(':').nth(1) == Some(&e.id().to_string())
        {
            eprintln!(
                "{l}: ours pos {:?} yaw {} head {} body {} scale {} box {:?} pass {:?} | {:?}",
                e.position(),
                e.yaw(),
                e.head_yaw(),
                ver::body_yaw(e),
                ver::scale(e),
                e.bounding_box(),
                e.passengers(),
                w.get("body").map(|b| f32::from_bits(h32(b)))
            );
        }
        let ty = w["type"].as_str().unwrap();
        match e.entity_type() {
            EntityType::Player => assert_eq!(ty, "player", "{l}"),
            t => assert_eq!(ver::info(t).unwrap().name, ty, "{l}"),
        }
        let pickable = w["pickable"].as_bool().unwrap() && !w["spectator"].as_bool().unwrap();
        assert_eq!(t.pickable(e), pickable, "{l}: pickable");
        let vehicle = w["vehicle"].as_i64().unwrap();
        assert_eq!(e.vehicle().map_or(-1, i64::from), vehicle, "{l}: vehicle");
        let passengers: Vec<i32> = w["passengers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p.as_i64().unwrap() as i32)
            .collect();
        assert_eq!(e.passengers(), &passengers[..], "{l}: passengers");
        if let Some(c) = w.get("count") {
            assert_eq!(
                i64::from(ver::item_count(e)),
                c.as_i64().unwrap(),
                "{l}: count"
            );
        }
        fields += 4;
        // Entities that rode at some point of the case (the dump's flag is sticky): compared
        // like the others, but a difference is counted (`RIDER_POS_RATCHET`), not fatal, while
        // some boarding rotations are not modelled.
        let rode = w["rode"].as_bool().unwrap();
        match compare(t, e, w, &l) {
            Ok(n) => fields += n,
            Err(m) if rode => {
                RIDER_MISS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if w["vehicle"].as_i64().unwrap() >= 0 {
                    RIDER_MISS_RIDING.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                if std::env::var("RIDER_DEBUG").is_ok() {
                    eprintln!("rider differs: {m}");
                }
            }
            Err(m) => panic!("{m}"),
        }
        if rode {
            RIDER_SEEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
    let tab = tick["tab"].as_array().unwrap();
    let mut known = 0;
    for k in 0..4u64 {
        let info = t.player_info(&player_uuid(k));
        let w = tab.iter().find(|x| x[0].as_u64() == Some(k));
        match (info, w) {
            (None, None) => {}
            (Some(i), Some(w)) => {
                known += 1;
                assert_eq!(&*i.name, w[1].as_str().unwrap(), "{label}: tab name");
                assert_eq!(
                    i64::from(i.game_mode),
                    w[2].as_i64().unwrap(),
                    "{label}: game mode"
                );
                assert_eq!(
                    i64::from(i.ping),
                    w[3].as_i64().unwrap(),
                    "{label}: latency"
                );
                assert_eq!(
                    i.display_name_nbt.is_some(),
                    w[4].as_bool().unwrap(),
                    "{label}: display"
                );
            }
            (a, b) => panic!("{label}: tab entry {k}: tracker {a:?}, client {b:?}"),
        }
    }
    fields + known * 4
}

fn replay(path: &PathBuf) -> (usize, usize, usize) {
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(path).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    let (mut ticks, mut fields, mut packets) = (0, 0, 0);
    let mut cases: Vec<Case> = Vec::new();
    let mut failures: Vec<(String, bool, String)> = Vec::new();
    let w = world();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let v: Value = serde_json::from_str(line).unwrap();
        match v["type"].as_str().unwrap() {
            "case" => {
                assert_eq!(
                    v["scale_attribute"].as_i64().unwrap(),
                    i64::from(ver::SCALE_ATTRIBUTE)
                );
                let player = v["player_id"].as_i64().unwrap() as i32;
                let stepped = v.get("stepped").and_then(Value::as_bool) == Some(true);
                let game_time = v.get("game_time").and_then(Value::as_bool) == Some(true);
                for c in cases.drain(..) {
                    if let Some(f) = c.failed {
                        failures.push((c.name, c.stepped, f));
                    }
                }
                for (name, config) in [
                    ("metadata on", Config::default()),
                    (
                        "metadata off",
                        Config::default().with_metadata(false).with_equipment(false),
                    ),
                ] {
                    let mut t = Tracker::new(config);
                    t.apply(&login(player).raw(id::LOGIN)).unwrap();
                    for r in v["loaded"].as_array().unwrap() {
                        let r: Vec<i32> = r
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|x| x.as_i64().unwrap() as i32)
                            .collect();
                        for x in r[0]..=r[2] {
                            for z in r[1]..=r[3] {
                                t.apply(&W::new().i32(x).i32(z).raw(id::MAP_CHUNK)).unwrap();
                            }
                        }
                    }
                    cases.push(Case {
                        tracker: t,
                        name: format!("case {} ({name})", v["case"]),
                        stepped,
                        game_time,
                        failed: None,
                    });
                }
            }
            "tick" => {
                ticks += 1;
                for c in &mut cases {
                    if c.failed.is_some() {
                        continue;
                    }
                    let mut run = || {
                        let mut n = 0;
                        if !c.game_time {
                            // set_time: game time 0, no clock updates.
                            let body = Bytes::from(W::new().i64(0).varint(0).0);
                            c.tracker.apply_body(id::UPDATE_TIME, &body).unwrap();
                        }
                        for p in v["packets"].as_array().unwrap() {
                            let pid = packet_id(p[0].as_str().unwrap());
                            let body = Bytes::from(hex(p[1].as_str().unwrap()));
                            c.tracker.apply_body(pid, &body).unwrap_or_else(|e| {
                                panic!("{} tick {}: {} {e:?}", c.name, v["tick"], p[0])
                            });
                            n += 1;
                        }
                        let label = format!("{} tick {}", c.name, v["tick"]);
                        let f = check(&c.tracker, &v, &label);
                        c.tracker.tick_with(no_collision(&w));
                        (n, f)
                    };
                    if keep_going() {
                        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
                            Ok((n, f)) => {
                                packets += n;
                                fields += f;
                            }
                            Err(e) => {
                                let msg = e
                                    .downcast_ref::<String>()
                                    .cloned()
                                    .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
                                    .unwrap_or_default();
                                c.failed = Some(msg);
                            }
                        }
                    } else {
                        let (n, f) = run();
                        packets += n;
                        fields += f;
                    }
                }
            }
            other => panic!("unknown line {other}"),
        }
    }
    for c in cases {
        if let Some(f) = c.failed {
            failures.push((c.name, c.stepped, f));
        }
    }
    if !failures.is_empty() {
        let stepped = failures.iter().filter(|f| f.1).count();
        for (name, _, f) in &failures {
            let first = f.lines().take(3).collect::<Vec<_>>().join(" | ");
            eprintln!("FAIL {name}: {first}");
        }
        panic!(
            "{} case runs differ ({} linear, {stepped} stepped)",
            failures.len(),
            failures.len() - stepped
        );
    }
    (ticks, packets, fields)
}

/// The types whose box is not the centred dimensions box (item frames, paintings, leash knots,
/// shulkers, interactions, wind charges), oracle `EntityBoxDump`: positions, boxes and pick
/// radii bit for bit, with metadata tracking on and off.
#[test]
fn entity_boxes_match_the_real_client() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(GOLDEN.replace("entity_tracking", "entity_boxes"));
    let (ticks, packets, fields) = replay(&path);
    eprintln!(
        "{}: {ticks} ticks, {packets} packets, {fields} fields equal",
        path.display()
    );
    assert!(ticks > 100);
}

#[test]
fn entity_tracking_matches_the_real_client() {
    let path = std::env::var_os("ORACLE_TRACKING").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(GOLDEN),
        PathBuf::from,
    );
    if !path.exists() {
        eprintln!("skipped: {} not found", path.display());
        return;
    }
    let (ticks, packets, fields) = replay(&path);
    eprintln!(
        "{}: {ticks} ticks, {packets} packets, {fields} fields equal",
        path.display()
    );
    assert!(ticks > 100);
    let (miss, seen) = (
        ORDER_MISS.load(std::sync::atomic::Ordering::Relaxed),
        ORDER_SEEN.load(std::sync::atomic::Ordering::Relaxed),
    );
    eprintln!(
        "tick order: {} of {seen} ticks equal to the real client's",
        seen - miss
    );
    // Known gap (a ratchet, always the exact count): entities entering together at a column
    // load are ordered by id, vanilla follows its section storage.
    assert_eq!(
        miss, ORDER_RATCHET,
        "tick order: {miss} ticks differ (ratchet {ORDER_RATCHET}: lower it when it falls)"
    );
    let (rmiss, rriding, rseen) = (
        RIDER_MISS.load(std::sync::atomic::Ordering::Relaxed),
        RIDER_MISS_RIDING.load(std::sync::atomic::Ordering::Relaxed),
        RIDER_SEEN.load(std::sync::atomic::Ordering::Relaxed),
    );
    eprintln!(
        "riders: {} of {rseen} entity-ticks equal to the real client's ({rmiss} differ, \
         {rriding} of them while riding)",
        rseen - rmiss
    );
    // Known gap (a ratchet, the exact count): the view rotation a horse-family vehicle gives a
    // new passenger when the vehicle turned in its last tick (`yHeadRotO` / `xRotO` are not
    // kept).
    assert_eq!(
        rmiss, RIDER_POS_RATCHET,
        "riders: {rmiss} entity-ticks differ (ratchet {RIDER_POS_RATCHET}: lower it when it falls)"
    );
}
