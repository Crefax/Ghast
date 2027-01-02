//! The helpers on every game version against an in-process fake server (`fake`): real login
//! (26.x: a captured vanilla login and configuration), real ticks, real packets. Each
//! scenario runs once per enabled version (`goto` and planning with the `pathfinder`
//! feature); `helpers.rs` keeps the older 1.8.9-only copies with a few 1.8 details.
#![cfg(any(
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]

mod fake;

use fake::{Proto, Setup};
use ghast_client::inventory::WindowKind;
use ghast_client::{BlockPos, Face, Interests, SessionEnd, Vec3};
use ghast_ext::{Error, Event, Ext};

/// The main task finished without an error.
fn ok(ext: &Ext) {
    match ext.result() {
        Some(Ok(())) => {}
        other => panic!("main task: {other:?}"),
    }
}

/// A 26.x version.
fn modern<P: Proto>() -> bool {
    use ghast_client::GameVersion::{V26_1, V26_2, V26_3, V26_4};
    matches!(P::GAME, V26_1 | V26_2 | V26_3 | V26_4)
}

fn is_move(name: &str) -> bool {
    matches!(name, "flying" | "position" | "look" | "position_look")
}

async fn look<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.look(90.0, 30.0).await?;
        let s = bot.sent();
        assert!(
            (s.yaw - 90.0).abs() <= 0.15 && (s.pitch - 30.0).abs() <= 0.15,
            "{s:?}"
        );
        bot.look_at(Vec3::new(10.5, 63.0, 8.5)).await?;
        assert!((bot.sent().yaw + 90.0).abs() < 1.0, "{:?}", bot.sent());
        let pos = BlockPos::new(8, 64, 10);
        let hit = bot.look_at_block(pos, Some(Face::North)).await?;
        assert_eq!((hit.pos, hit.face), (pos, Face::North));
        assert_eq!(
            bot.look_at_block(pos, Some(Face::South)).await,
            Err(Error::OutOfReach(pos))
        );
        Ok(())
    });
    let setup = Setup::flat().block([8, 64, 10], "dirt");
    let (end, log) = fake::run::<P>(setup, &mut ext, 20).await;
    ok(&ext);
    assert!(matches!(end, SessionEnd::Quit(_)), "{end:?}");
    assert!(
        (log.look.0 - 90.0).rem_euclid(360.0) > 0.0,
        "{:?}",
        log.look
    );
}

async fn chat_and_commands<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        let mut events = bot.events();
        bot.chat("hello");
        let m = bot.wait_for_chat(|m| m.plain().contains("hello")).await?;
        assert_eq!(m.plain(), "<Helper> hello");
        let r = bot
            .command("/ping", |m| m.plain().starts_with("pong"), 40)
            .await?;
        assert_eq!(r.plain(), "pong ping");
        assert_eq!(
            bot.command("/silence", |m| m.plain() == "never", 10).await,
            Err(Error::Timeout)
        );
        let mut chats = 0;
        while let Some(ev) = events.try_next() {
            chats += usize::from(matches!(ev, Event::Chat(_)));
        }
        assert!(chats >= 2, "{chats}");
        bot.chat("/tp");
        let Event::Teleport(t) = bot.wait_for(|e| matches!(e, Event::Teleport(_))).await? else {
            unreachable!()
        };
        assert!((t.after.pos.x - 11.5).abs() < 1e-9, "{t:?}");
        Ok(())
    });
    let (_, log) = fake::run::<P>(Setup::flat(), &mut ext, 30).await;
    ok(&ext);
    assert_eq!(log.chats[..4], ["hello", "/ping", "/silence", "/tp"]);
}

async fn dig<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        let pos = BlockPos::new(8, 64, 10);
        bot.dig(pos).await?;
        let b = bot.block_at(pos).await?.expect("loaded");
        assert!(b.is_air(), "{}", b.name());
        assert_eq!(bot.dig(pos).await, Err(Error::NothingToDig(pos)));
        let bedrock = BlockPos::new(9, 64, 10);
        assert_eq!(bot.dig(bedrock).await, Err(Error::Unbreakable(bedrock)));
        let far = BlockPos::new(200, 64, 0);
        assert_eq!(bot.dig(far).await, Err(Error::NotLoaded(far)));
        Ok(())
    });
    let setup = Setup::flat()
        .block([8, 64, 10], "dirt")
        .block([9, 64, 10], "bedrock");
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    let pos = BlockPos::new(8, 64, 10);
    assert_eq!(log.digs.first(), Some(&(0, pos)));
    assert!(log.digs.contains(&(2, pos)), "{:?}", log.digs);
    assert_eq!(log.blocks[&[8, 64, 10]], "air");
    assert!(log.bad_sequences.is_empty(), "{:?}", log.bad_sequences);
    // Tick order: the dig start and its swing go out before that tick's movement packet.
    // (1.8 sends a movement packet every tick, 26.x ends each tick with `tick_end`; 1.12.2 and
    // 1.16.5 send nothing for a still player, so only the swing is checked there.)
    let swing = |n: &str| n == "arm_animation" || n == "punch";
    let i = log.packets.iter().position(|n| *n == "block_dig").unwrap();
    let tail = &log.packets[i..log.packets.len().min(i + 6)];
    assert!(swing(log.packets[i + 1]), "{tail:?}");
    let next = log.packets[i + 1..].iter().find(|n| !swing(n)).copied();
    if P::GAME == ghast_client::GameVersion::V1_8_9 {
        assert!(next.is_some_and(is_move), "{tail:?}");
    } else if modern::<P>() {
        assert_eq!(next, Some("tick_end"), "{tail:?}");
    }
}

async fn place_and_equip<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        assert_eq!(bot.equip("cobblestone").await?, 2);
        bot.place(BlockPos::new(9, 63, 10), Face::Up).await?;
        let b = bot.block_at(BlockPos::new(9, 64, 10)).await?.unwrap();
        assert_eq!(b.name(), "cobblestone");
        let air = BlockPos::new(9, 66, 10);
        assert_eq!(bot.place(air, Face::Up).await, Err(Error::NoSupport(air)));
        assert_eq!(
            bot.place(BlockPos::new(9, 63, 10), Face::Up).await,
            Err(Error::Occupied(BlockPos::new(9, 64, 10)))
        );
        assert_eq!(
            bot.equip("diamond_sword").await,
            Err(Error::NoSuchItem("diamond_sword".into()))
        );
        Ok(())
    });
    let setup = Setup::flat().item(38, "cobblestone", 64);
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    assert_eq!(log.held.first(), Some(&2));
    assert_eq!(log.places, vec![(BlockPos::new(9, 63, 10), 1)]);
    assert_eq!(log.blocks[&[9, 64, 10]], "cobblestone");
    assert!(log.bad_sequences.is_empty(), "{:?}", log.bad_sequences);
}

/// A slab placed on a slab of its kind merges into the clicked block (the target above stays
/// air): `place` reports it as placed.
async fn place_merging_in_place<P: Proto>() {
    use ghast_client::GameVersion::{V1_8_9, V1_12_2};
    let slab = if matches!(P::GAME, V1_8_9 | V1_12_2) {
        "wooden_slab"
    } else {
        "oak_slab"
    };
    let mut ext = Ext::new(move |bot| async move {
        bot.equip(slab).await?;
        bot.place(BlockPos::new(9, 64, 10), Face::Up).await?;
        let b = bot.block_at(BlockPos::new(9, 64, 10)).await?.unwrap();
        assert_eq!(b.name(), "stone");
        assert!(
            bot.block_at(BlockPos::new(9, 65, 10))
                .await?
                .unwrap()
                .is_air()
        );
        Ok(())
    });
    let setup = Setup::flat().block([9, 64, 10], slab).item(38, slab, 64);
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    assert_eq!(log.places, vec![(BlockPos::new(9, 64, 10), 1)]);
}

async fn inventory_swap_and_toss<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        assert_eq!(bot.count("bread").await?, 5);
        assert_eq!(bot.find_item("bread").await?.map(|(k, _)| k), Some(4));
        assert_eq!(bot.equip("diamond_pickaxe").await?, 0);
        let held = bot.held_item().await?.expect("held");
        assert_eq!(
            ghast_ext::item_name(bot.version(), held.id()),
            "diamond_pickaxe"
        );
        assert_eq!(bot.toss("bread").await?, 5);
        assert_eq!(bot.count("bread").await?, 0);
        Ok(())
    });
    let setup = Setup::flat()
        .item(20, "diamond_pickaxe", 1)
        .item(40, "bread", 5);
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    // Number-key swap of window slot 20 with hotbar 0, then the drop click of slot 40.
    assert_eq!(log.clicks[0], (0, 20, 0, 2), "{:?}", log.clicks);
    assert_eq!(log.clicks[1], (0, 40, 1, 4), "{:?}", log.clicks);
}

async fn containers<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        let pos = bot.find_block("chest", 6.0).await?.expect("chest");
        assert_eq!(pos, BlockPos::new(10, 64, 8));
        let c = bot.open_container(pos).await?;
        assert_eq!((c.kind, c.slots), (WindowKind::Chest { rows: 3 }, 27));
        assert_eq!(bot.container_items().await?.len(), 1);
        assert_eq!(bot.withdraw("bread", None).await?, 10);
        assert_eq!(bot.count("bread").await?, 10);
        assert_eq!(bot.deposit("cobblestone", Some(1)).await?, 64);
        assert_eq!(bot.count("cobblestone").await?, 0);
        bot.close_window().await?;
        assert_eq!(bot.container_items().await, Err(Error::NoWindow));
        // air (a block that never arrives): not "out of reach"
        let air = BlockPos::new(10, 65, 8);
        assert_eq!(bot.open_container(air).await, Err(Error::NoBlock(air)));
        Ok(())
    });
    let mut setup = Setup::flat()
        .block([10, 64, 8], "chest")
        .item(36, "cobblestone", 64);
    setup.chest = Some(([10, 64, 8], vec![(0, "bread", 10)]));
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    // Shift clicks in window 1: the chest's slot 0, then the hotbar's cobblestone (54).
    assert_eq!(log.clicks, vec![(1, 0, 0, 1), (1, 54, 0, 1)]);
}

/// A stack that finds no room does not hold back another item that has a part stack to go onto;
/// stacks without one are not clicked.
async fn transfer_past_a_stack_without_room<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(3).await;
        let any = || |_: &ghast_client::inventory::Stack| true;
        bot.open_container(BlockPos::new(10, 64, 8)).await?;
        assert_eq!(bot.deposit(any(), None).await?, 4);
        bot.close_window().await?;
        bot.open_container(BlockPos::new(10, 64, 8)).await?;
        // (the server sends what it had: the player's inventory is full but for the cobblestone)
        assert_eq!(bot.withdraw(any(), None).await?, 54);
        Ok(())
    });
    let mut setup = Setup::flat()
        .block([10, 64, 8], "chest")
        .item(9, "dirt", 64)
        .item(10, "bread", 64)
        .item(11, "cobblestone", 10);
    for k in 12..45 {
        setup = setup.item(k, "stone", 64);
    }
    let mut chest = vec![(0, "dirt", 64), (1, "cobblestone", 60)];
    chest.extend((2..27).map(|k| (k, "dirt", 64)));
    setup.chest = Some(([10, 64, 8], chest));
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    let slots: Vec<i16> = log.clicks.iter().map(|c| c.1).collect();
    assert_eq!(slots, [27, 29, 0, 1]);
}

/// Slots that are empty but take none of it (a saddle's, a furnace's) are no room: one click finds
/// that out, not one per stack, also where a refused shift-click moves the stack within the
/// player's inventory. And a part stack is filled.
async fn deposit_into_a_menu_without_room<P: Proto>() {
    use fake::Menu;
    // what the menu holds, the item, how many of it go in with how many clicks
    type Case = (
        Menu,
        Vec<(usize, &'static str, i8)>,
        &'static str,
        i32,
        usize,
    );
    let full = |n: std::ops::Range<usize>, first: i8| -> Vec<(usize, &'static str, i8)> {
        n.clone()
            .map(|k| (k, "dirt", if k == n.start { first } else { 64 }))
            .collect()
    };
    let cases: Vec<Case> = vec![
        (Menu::Mount, full(2..17, 64), "dirt", 0, 1),
        (Menu::Mount, full(2..17, 60), "dirt", 4, 2),
        (Menu::Furnace, vec![], "dirt", 0, 1),
        (Menu::Chest, full(0..27, 64), "dirt", 0, 1),
        (Menu::Chest, full(0..27, 60), "dirt", 4, 2),
    ];
    for (menu, holds, item, moved, clicks) in cases {
        // (these menus' rules on 1.16.5 read the server's recipes and tags: this one sends none)
        if menu != Menu::Chest && P::GAME == ghast_client::GameVersion::V1_16_5 {
            continue;
        }
        let mut ext = Ext::new(move |bot| async move {
            bot.wait_ticks(3).await;
            let c = bot.open_container(BlockPos::new(10, 64, 8)).await?;
            assert_eq!(c.slots, menu.slots(), "{menu:?}");
            assert_eq!(bot.deposit(item, None).await?, moved, "{menu:?}");
            Ok(())
        })
        .interests(Interests::ENTITIES);
        let mut setup =
            Setup::flat()
                .block([10, 64, 8], "chest")
                .mob(77, "horse", [12.5, 64.0, 12.5], 10);
        for k in 9..29 {
            setup = setup.item(k, "dirt", 64);
        }
        setup.menu = menu;
        setup.chest = Some(([10, 64, 8], holds));
        let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
        ok(&ext);
        assert_eq!(log.clicks.len(), clicks, "{menu:?}: {:?}", log.clicks);
    }
}

/// An item the menu does not take is left behind, whatever comes after it goes in: one click for
/// it, one for every stack that moves.
async fn deposit_past_an_item_the_menu_refuses<P: Proto>() {
    use fake::Menu;
    use ghast_client::GameVersion::{V1_8_9, V1_12_2, V1_16_5};
    let box_name = if P::GAME == V1_12_2 {
        "white_shulker_box"
    } else {
        "shulker_box"
    };
    let mut boxes = vec![(9, box_name, 1)];
    for k in 10..20 {
        boxes.push((k, "dirt", 64));
        boxes.push((k + 10, "stone", 64));
    }
    let mut fuel: Vec<(usize, &'static str, i8)> = (9..14).map(|k| (k, "dirt", 64)).collect();
    fuel.extend([(14, "coal", 40), (15, "dirt", 64), (16, "coal", 20)]);
    // the menu, the player's items, how many move with how many clicks, and is it there
    let cases = [
        (Menu::Shulker, boxes, 1280, 21, P::GAME != V1_8_9),
        // (1.16.5's rules read the server's recipes: this one sends none)
        (Menu::Furnace, fuel, 60, 3, P::GAME != V1_16_5),
    ];
    for (menu, items, moved, clicks, there) in cases {
        if !there {
            continue;
        }
        let mut ext = Ext::new(move |bot| async move {
            bot.wait_ticks(3).await;
            bot.open_container(BlockPos::new(10, 64, 8)).await?;
            let any = |_: &ghast_client::inventory::Stack| true;
            assert_eq!(bot.deposit(any, None).await?, moved, "{menu:?}");
            Ok(())
        });
        let mut setup = Setup::flat().block([10, 64, 8], "chest");
        for (slot, name, count) in items {
            setup = setup.item(slot, name, count);
        }
        setup.menu = menu;
        setup.chest = Some(([10, 64, 8], vec![]));
        let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
        ok(&ext);
        assert_eq!(log.clicks.len(), clicks, "{menu:?}: {:?}", log.clicks);
    }
}

async fn find_and_walk<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        let found = bot.find_blocks("dirt", 16.0, 10).await?;
        assert_eq!(
            found,
            vec![BlockPos::new(8, 64, 12), BlockPos::new(14, 64, 14)]
        );
        assert_eq!(bot.find_block("diamond_ore", 16.0).await?, None);
        bot.walk_straight_to(Vec3::new(4.5, 64.0, 4.5), 0.4).await?;
        let p = bot.pose().pos;
        assert!((p.x - 4.5).hypot(p.z - 4.5) < 0.6, "{p:?}");
        let orbs = bot.find_entities(|_| true, 16.0).await?;
        assert_eq!(orbs.len(), 1, "{orbs:?}");
        assert_eq!(orbs[0].id, 77);
        assert!(bot.entity(77).await?.is_some());
        assert_eq!(bot.entity(78).await?, None);
        Ok(())
    })
    .interests(Interests::CHAT | Interests::ENTITIES);
    let mut setup = Setup::flat()
        .block([8, 64, 12], "dirt")
        .block([14, 64, 14], "dirt")
        .block([14, 65, 14], "stone");
    setup.orbs.push((77, [10.5, 64.0, 8.5]));
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    assert!(
        (log.pos[0] - 4.5).hypot(log.pos[2] - 4.5) < 0.6,
        "{:?}",
        log.pos
    );
}

async fn pickup_event<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(2).await;
        assert!(bot.entity(77).await?.is_some());
        let mut events = bot.events();
        bot.next_tick().await;
        bot.chat("/pickup");
        let Event::PickedUp(p) = bot.wait_for(|e| matches!(e, Event::PickedUp(_))).await? else {
            unreachable!()
        };
        // 26.x: the collect does not remove an orb, the server's removal follows
        assert!(p.by_self && p.removed != modern::<P>(), "{p:?}");
        assert_eq!(p.collected, 77);
        assert_eq!(p.class, ghast_client::entity::EntityClass::ExperienceOrb);
        bot.next_tick().await;
        let mut gone = false;
        while let Some(e) = events.try_next() {
            gone |= matches!(e, Event::EntityGone(77));
        }
        assert!(gone);
        assert_eq!(bot.entity(77).await?, None);
        Ok(())
    })
    .interests(Interests::ENTITIES | Interests::ENTITY_EVENTS);
    let mut setup = Setup::flat();
    setup.orbs.push((77, [10.5, 64.0, 8.5]));
    fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
}

/// A fresh `events()` subscription (no other subscriber) sees an entity that spawns in its
/// first published tick: the subscription starts from the entities that existed when it was
/// made, not from the ones of its first tick.
async fn spawn_event_right_after_subscribing<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(3).await;
        let mut events = bot.events();
        bot.chat("/spawn");
        bot.wait_ticks(10).await;
        assert!(bot.entity(88).await?.is_some());
        let mut spawned = 0;
        while let Some(e) = events.try_next() {
            match e {
                Event::EntitySpawned(info) if info.id == 88 => spawned += 1,
                Event::EntitySpawned(info) => panic!("old entity {info:?} reported"),
                _ => {}
            }
        }
        assert_eq!(spawned, 1);
        Ok(())
    })
    .interests(Interests::ENTITIES);
    let mut setup = Setup::flat();
    setup.orbs.push((77, [10.5, 64.0, 8.5]));
    fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
}

/// `Ext::raw_packet_ids`: the chat packet is copied raw and reaches the subscribers as
/// `Event::Raw` (and is still decoded as chat).
async fn raw_packets_reach_the_tasks<P: Proto>() {
    let chat_id = P::chat("x").id;
    let mut ext = Ext::new(move |bot| async move {
        let mut events = bot.events();
        bot.next_tick().await;
        bot.chat("/ping");
        let ev = bot
            .wait_for(|e| matches!(e, Event::Raw(r) if r.id == chat_id))
            .await?;
        let Event::Raw(r) = ev else { unreachable!() };
        assert!(!r.body.is_empty());
        bot.next_tick().await;
        let mut chat = false;
        while let Some(e) = events.try_next() {
            chat |= matches!(e, Event::Chat(m) if m.plain().contains("pong ping"));
        }
        assert!(chat);
        Ok(())
    })
    .raw_packet_ids(move |_| vec![chat_id]);
    fake::run::<P>(Setup::flat(), &mut ext, 30).await;
    ok(&ext);
}

async fn attack_until_dead<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(5).await;
        let mut last_hit = 0u64;
        let mut saw_dying = false;
        while let Some(e) = bot.entity(77).await? {
            saw_dying |= !e.alive;
            if bot.tick() - last_hit >= 13 {
                match bot.attack(77).await {
                    Ok(()) => last_hit = bot.tick(),
                    Err(Error::NoSuchEntity(_)) => bot.next_tick().await,
                    Err(e) => return Err(e),
                }
            } else {
                bot.next_tick().await;
            }
        }
        assert!(saw_dying, "the body stays listed while it dies");
        Ok(())
    })
    .interests(Interests::ENTITIES);
    let setup = Setup::flat().mob(77, "zombie", [8.5, 64.0, 10.5], 2);
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    assert_eq!(log.attacks, vec![(77, false), (77, false)]);
}

async fn interact_mount_and_dismount<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(5).await;
        assert_eq!(bot.vehicle().await?, None);
        let r = bot.mount(77).await?;
        assert_eq!(r.entity_id, 77);
        assert_eq!(bot.vehicle().await?.expect("riding").entity_id, 77);
        bot.dismount().await?;
        assert_eq!(bot.vehicle().await?, None);
        // a plain interact (the zombie carries nothing)
        bot.interact(78).await?;
        assert_eq!(bot.interact(79).await, Err(Error::NoSuchEntity(79)));
        Ok(())
    })
    .interests(Interests::ENTITIES);
    let setup = Setup::flat().mob(77, "pig", [8.5, 64.0, 10.0], 10).mob(
        78,
        "zombie",
        [10.0, 64.0, 8.5],
        10,
    );
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    assert_eq!(log.rides, vec![77, -1]);
    assert!(log.interacts.contains(&78), "{:?}", log.interacts);
}

async fn cooldown<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.equip("ender_pearl").await?;
        assert!(bot.held_cooldown().is_none());
        bot.chat("/cooldown");
        let has = bot
            .timeout(20, bot.wait_until(|ctx| ctx.held_cooldown().is_some()))
            .await;
        if P::cooldown("ender_pearl", 1).is_none() {
            // 1.8 has no item cooldowns
            assert_eq!(has, Err(Error::Timeout));
            return Ok(());
        }
        has??;
        let t = bot.tick();
        bot.wait_cooldown().await?;
        assert!(bot.tick() - t >= 15, "{}", bot.tick() - t);
        assert!(bot.held_cooldown().is_none());
        Ok(())
    });
    let setup = Setup::flat().item(37, "ender_pearl", 16);
    fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
}

/// Another entity's arm swing reaches the tick's entity events (`ghast_entity::Event::Swing`;
/// `ghast_ext::Event` has no swing of its own).
async fn swing_event<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(3).await;
        bot.chat("/swing");
        let swung = bot.wait_until(|ctx| {
            ctx.events().entities().iter().any(|e| {
                matches!(
                    e,
                    ghast_client::entity::Event::Swing {
                        id: 77,
                        off_hand: false
                    }
                )
            })
        });
        bot.timeout(40, swung).await??;
        Ok(())
    })
    .interests(Interests::ENTITIES | Interests::ENTITY_EVENTS);
    let setup = Setup::flat().mob(77, "zombie", [8.5, 64.0, 12.5], 10);
    fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
}

/// `cast` waits for the server's bobber, `reel_in` for its removal; a second cast while one
/// is out is refused.
async fn fishing_cast_and_reel<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        assert_eq!(bot.reel_in().await, Err(Error::NoBobber));
        bot.equip("fishing_rod").await?;
        let b = bot.cast().await?;
        assert_eq!(b.id, fake::BOBBER);
        assert_eq!(bot.cast().await, Err(Error::AlreadyCast));
        // at once: the cast's button release and the reel-in's press are separate ticks
        bot.reel_in().await?;
        assert_eq!(bot.bobber().await?, None);
        Ok(())
    })
    .interests(Interests::ENTITIES);
    let setup = Setup::flat().item(36, "fishing_rod", 1);
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    assert_eq!(log.uses, 2);
}

fn is_chat(name: &str) -> bool {
    matches!(name, "chat" | "chat_message" | "chat_command")
}

/// The serverbound packets after the chat line `mark` up to the next chat line (the tests
/// send `/mark ...` commands to cut the packet log into steps).
fn after_mark(log: &fake::Log, mark: &str) -> Vec<&'static str> {
    let k = log
        .chats
        .iter()
        .filter(|c| !c.starts_with("tab "))
        .position(|c| c == mark)
        .unwrap_or_else(|| panic!("no {mark} in {:?}", log.chats));
    let mut chats = log
        .packets
        .iter()
        .enumerate()
        .filter(|(_, n)| is_chat(n))
        .map(|(i, _)| i);
    let start = chats.nth(k).expect("the mark's packet") + 1;
    let end = chats.next().unwrap_or(log.packets.len());
    log.packets[start..end].to_vec()
}

/// Arm swings (`arm_animation`; 26.3 calls it `punch`).
fn swings(packets: &[&str]) -> usize {
    packets
        .iter()
        .filter(|n| matches!(**n, "arm_animation" | "punch"))
        .count()
}

/// Fire-and-forget hands: `select_slot`, `swing`, `left_click` (a miss into the sky),
/// `activate_block` and an item use with `activate_item` / `deactivate_item`.
async fn hands<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(3).await;
        bot.select_slot(4);
        bot.next_tick().await;
        assert_eq!(bot.held_slot(), 4);
        bot.chat("/mark swing");
        bot.swing();
        bot.wait_ticks(2).await;
        bot.chat("/mark block");
        bot.activate_block(BlockPos::new(8, 64, 10)).await?;
        bot.wait_ticks(2).await;
        bot.look(0.0, -90.0).await?;
        bot.chat("/mark left");
        bot.left_click();
        bot.wait_ticks(2).await;
        bot.select_slot(0);
        bot.next_tick().await;
        bot.chat("/mark use");
        bot.activate_item();
        bot.next_tick().await;
        bot.deactivate_item();
        bot.wait_ticks(2).await;
        let buttons = bot.with(|ctx| ctx.buttons()).await?;
        assert_eq!(buttons, ghast_client::Buttons::default());
        bot.chat("/mark end");
        Ok(())
    });
    let setup = Setup::flat()
        .block([8, 64, 10], "dirt")
        .item(36, "fishing_rod", 1);
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    assert_eq!(log.held, vec![4, 0]);
    let swing = after_mark(&log, "/mark swing");
    assert_eq!(swings(&swing), 1, "{swing:?}");
    let block = after_mark(&log, "/mark block");
    assert!(
        log.places
            .iter()
            .any(|(p, _)| *p == BlockPos::new(8, 64, 10)),
        "{:?} {block:?}",
        log.places
    );
    let left = after_mark(&log, "/mark left");
    assert_eq!(swings(&left), 1, "{left:?}");
    assert!(log.digs.is_empty(), "{:?}", log.digs);
    let used = after_mark(&log, "/mark use");
    assert_eq!(log.uses, 1, "{used:?}");
}

/// Item uses (1.8: `block_place` into the air; 1.9+: `use_item`).
fn uses(packets: &[&str]) -> usize {
    packets
        .iter()
        .filter(|n| matches!(**n, "block_place" | "use_item"))
        .count()
}

/// `activate_item` / `deactivate_item` are clicks like vanilla's mouse: a press and a release
/// between two ticks is one click, and a release followed by a press is a new click (vanilla
/// counts the key's presses between ticks; the client only sees the button's state per tick).
async fn item_use_clicks<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(3).await;
        bot.look(0.0, -90.0).await?;
        bot.chat("/mark same tick");
        bot.activate_item();
        bot.deactivate_item();
        bot.wait_ticks(8).await;
        bot.chat("/mark release and press");
        bot.activate_item();
        bot.next_tick().await;
        bot.deactivate_item();
        bot.activate_item();
        bot.next_tick().await;
        bot.deactivate_item();
        bot.wait_ticks(8).await;
        let buttons = bot.with(|ctx| ctx.buttons()).await?;
        assert_eq!(buttons, ghast_client::Buttons::default());
        bot.chat("/mark end");
        Ok(())
    });
    let setup = Setup::flat().item(36, "stick", 1);
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    let same = after_mark(&log, "/mark same tick");
    let again = after_mark(&log, "/mark release and press");
    assert_eq!((uses(&same), uses(&again)), (1, 2), "{same:?} {again:?}");
}

/// Window helpers one click at a time: `click` (no screen, then a pickup and its put-back in
/// the inventory screen), `swap_to_hotbar`, `drop_slot`, then `equip_for_block` brings the
/// pickaxe from the main inventory and `dig_with` digs with what is held.
async fn inventory_clicks_and_tools<P: Proto>() {
    use ghast_client::inventory::{Click, ClickError};
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(3).await;
        let pickup = Click::Pickup {
            slot: 40,
            right: false,
        };
        assert_eq!(
            bot.click(pickup).await,
            Err(Error::Click(ClickError::NoScreen))
        );
        bot.with(|ctx| ctx.open_inventory()).await?.expect("screen");
        bot.next_tick().await;
        bot.click(pickup).await?;
        bot.click(pickup).await?;
        bot.close_window().await?;
        assert_eq!(bot.count("bread").await?, 5);
        // dirt: main index 9 -> hotbar 1, then one of it dropped
        bot.swap_to_hotbar(9, 1).await?;
        let h1 = bot
            .with(|ctx| ctx.inventory().hotbar(1).map(|s| s.count()))
            .await?;
        assert_eq!(h1, Some(64));
        bot.drop_slot(1, false).await?;
        assert_eq!(bot.count("dirt").await?, 63);
        let pos = BlockPos::new(8, 64, 10);
        assert_eq!(bot.equip_for_block(pos).await?, 0);
        let held = bot.held_item().await?.expect("held");
        assert_eq!(
            ghast_ext::item_name(bot.version(), held.id()),
            "diamond_pickaxe"
        );
        let opts = ghast_ext::DigOptions::default()
            .best_tool(false)
            .face(Face::Up);
        bot.dig_with(pos, opts).await?;
        assert!(bot.block_at(pos).await?.expect("loaded").is_air());
        // the pickaxe is already held: nothing to bring
        assert_eq!(bot.equip_for_block(BlockPos::new(9, 63, 10)).await?, 0);
        Ok(())
    });
    let setup = Setup::flat()
        .block([8, 64, 10], "stone")
        .item(9, "dirt", 64)
        .item(20, "diamond_pickaxe", 1)
        .item(40, "bread", 5);
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    assert_eq!(
        log.clicks,
        vec![
            (0, 40, 0, 0),
            (0, 40, 0, 0),
            (0, 9, 1, 2),
            (0, 37, 0, 4),
            (0, 20, 0, 2)
        ]
    );
    let pos = BlockPos::new(8, 64, 10);
    assert_eq!(log.digs.first(), Some(&(0, pos)));
    assert_eq!(log.blocks[&[8, 64, 10]], "air");
}

/// `nearest_entity`, `player` (no other player here: `None`) and `predict_throw`.
async fn entities_and_throws<P: Proto>() {
    use ghast_client::throw::Throw;
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(3).await;
        let z = bot.nearest_entity(|_| true, 16.0).await?.expect("zombie");
        assert_eq!(z.id, 77);
        // (1.8 names are minecraft-data's: "Pig")
        let pig = bot
            .nearest_entity(|e| e.name.eq_ignore_ascii_case("pig"), 16.0)
            .await?;
        assert_eq!(pig.map(|e| e.id), Some(78));
        assert_eq!(bot.nearest_entity(|_| true, 1.0).await?, None);
        assert_eq!(bot.player("Helper").await?, None);
        assert_eq!(bot.player("Nobody").await?, None);
        // looking down at the floor: a snowball lands on top of the stone at y 63
        bot.look(0.0, 60.0).await?;
        let p = bot
            .predict_throw(Throw::Snowball, 100)
            .await?
            .expect("snowballs exist everywhere");
        let hit = p.hit.expect("a hit");
        assert_eq!((hit.block.y, hit.face), (63, Face::Up), "{hit:?}");
        assert!(hit.block.z > 8, "{hit:?}");
        assert!(
            bot.predict_throw(Throw::Bow { ticks_held: 0 }, 100)
                .await?
                .is_none(),
            "an undrawn bow shoots nothing"
        );
        Ok(())
    })
    .interests(Interests::ENTITIES);
    let setup = Setup::flat().mob(77, "zombie", [8.5, 64.0, 10.5], 10).mob(
        78,
        "pig",
        [12.5, 64.0, 8.5],
        10,
    );
    fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
}

/// Death: `respawn` asks once the health is 0, the server's respawn makes the player alive
/// again; `disconnect` ends the session with its reason.
async fn respawn_and_disconnect<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(3).await;
        bot.respawn(); // alive: nothing is sent
        bot.chat("/die");
        bot.timeout(40, bot.wait_until(|ctx| ctx.is_dead()))
            .await??;
        assert!(bot.is_dead());
        bot.respawn();
        bot.timeout(40, bot.wait_until(|ctx| !ctx.is_dead()))
            .await??;
        bot.timeout(40, bot.wait_until(|ctx| ctx.health().health > 0.0))
            .await??;
        bot.disconnect("bye");
        bot.next_tick().await;
        Ok(())
    });
    let (end, log) = fake::run::<P>(Setup::flat(), &mut ext, 30).await;
    assert!(
        matches!(end, SessionEnd::Quit(ref r) if r == "bye"),
        "{end:?}"
    );
    assert_eq!(log.respawns, 1);
}

/// `Ext::auto_respawn`: the executor asks for the respawn by itself.
async fn auto_respawn<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(3).await;
        let mut events = bot.events();
        bot.chat("/die");
        bot.timeout(60, bot.wait_for(|e| matches!(e, Event::Died)))
            .await??;
        bot.timeout(40, bot.wait_until(|ctx| !ctx.is_dead()))
            .await??;
        let mut died = 0;
        while let Some(e) = events.try_next() {
            died += usize::from(matches!(e, Event::Died));
        }
        assert_eq!(died, 1);
        Ok(())
    })
    .auto_respawn(true);
    let (_, log) = fake::run::<P>(Setup::flat(), &mut ext, 30).await;
    ok(&ext);
    assert_eq!(log.respawns, 1);
}

/// `tab_complete` waits for the server's answer to its own request; a title shows with the
/// HUD interest, counts down and arrives as events.
async fn tab_complete_and_title<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        let c = bot.tab_complete("/ti").await?;
        let m: Vec<_> = c.matches.iter().map(|m| m.text.as_str()).collect();
        if c.transaction_id.is_some() {
            // 1.13+: the server's range, the words without the `/`
            assert_eq!(m, ["time", "title"]);
            assert_eq!((c.start, c.length), (1, 2));
        } else {
            // the legacy chat screen replaces the last word: here the whole line
            assert_eq!(m, ["/time", "/title"]);
            assert_eq!((c.start, c.length), (0, 3));
        }
        let mut ev = bot.events();
        bot.chat("/title");
        bot.wait_for(|e| matches!(e, Event::Hud(ghast_client::hud::HudEvent::Title(_))))
            .await?;
        let hud = bot.hud().await?.expect("HUD interest");
        assert_eq!(hud.title().map(|t| t.plain()), Some("Hello".to_owned()));
        assert_eq!(hud.subtitle().map(|t| t.plain()), Some("sub".to_owned()));
        assert!(hud.title_ticks() <= 30 && hud.title_ticks() > 20);
        let mut seen = Vec::new();
        while let Some(e) = ev.try_next() {
            seen.push(e);
        }
        assert!(seen.iter().any(|e| matches!(e, Event::Hud(_))), "{seen:?}");
        bot.wait_for(|e| matches!(e, Event::Hud(ghast_client::hud::HudEvent::TitleEnded)))
            .await?;
        assert!(bot.hud().await?.unwrap().title().is_none());
        Ok(())
    })
    .interests(Interests::CHAT | Interests::HUD);
    let (end, log) = fake::run::<P>(Setup::flat(), &mut ext, 20).await;
    ok(&ext);
    assert!(matches!(end, SessionEnd::Quit(_)), "{end:?}");
    assert!(log.chats.contains(&"tab /ti".to_owned()), "{:?}", log.chats);
}

/// The executor: ticks, `with` in one tick, timeouts, spawned tasks, aborts, panics and the
/// order of `act` requests; `WhenDone::Disconnect` ends the session.
async fn executor_ticks_timeouts_and_tasks<P: Proto>() {
    use std::sync::{Arc, Mutex};
    let order = Arc::new(Mutex::new(Vec::new()));
    let o = order.clone();
    let mut ext = Ext::new(move |bot| {
        let o = o.clone();
        async move {
            let t = bot.tick();
            bot.wait_ticks(10).await;
            assert!(bot.tick() >= t + 10);
            let a = bot.with(|ctx| ctx.tick()).await?;
            let b = bot.with(|ctx| ctx.tick()).await?;
            assert_eq!(a, b);
            assert_eq!(
                bot.timeout(5, bot.wait_ticks(100)).await,
                Err(Error::Timeout)
            );
            assert_eq!(bot.timeout(100, async { 7 }).await, Ok(7));
            assert_eq!(bot.spawn(async { 3 }).await, Ok(3));
            let b2 = bot.clone();
            let forever = bot.spawn(async move {
                loop {
                    b2.next_tick().await;
                }
            });
            bot.wait_ticks(3).await;
            assert!(!forever.is_finished());
            forever.abort();
            assert_eq!(forever.await, Err(Error::Cancelled));
            let r = bot.spawn(async { panic!("boom") }).await;
            assert!(
                matches!(&r, Err(Error::Panicked(m)) if m == "boom"),
                "{r:?}"
            );
            for i in 0..3 {
                let o = o.clone();
                bot.act(move |_| o.lock().unwrap().push(i));
            }
            bot.next_tick().await;
            assert_eq!(bot.version(), P::GAME);
            assert_eq!(bot.entity_id(), fake::PLAYER);
            Ok(())
        }
    })
    .when_done(ghast_ext::WhenDone::Disconnect);
    let (end, _) = fake::run::<P>(Setup::flat(), &mut ext, 30).await;
    ok(&ext);
    assert!(
        matches!(end, SessionEnd::Quit(ref r) if r == "done"),
        "{end:?}"
    );
    assert_eq!(*order.lock().unwrap(), vec![0, 1, 2]);
}

/// A teleport fails a running walk with `Error::Teleported` and its keys are released.
async fn teleports_interrupt_running_helpers<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        let walker = {
            let b = bot.clone();
            bot.spawn(async move { b.walk_straight_to(Vec3::new(20.5, 64.0, 8.5), 0.3).await })
        };
        bot.wait_ticks(5).await;
        bot.chat("/tp");
        assert_eq!(walker.await?, Err(Error::Teleported));
        bot.wait_ticks(2).await;
        let c = bot.with(|ctx| ctx.controls()).await?;
        assert_eq!(c, ghast_client::Controls::NONE);
        Ok(())
    });
    fake::run::<P>(Setup::flat(), &mut ext, 30).await;
    ok(&ext);
}

/// A wall at x = 12 (z 0..=14, two high) between the player and the goal.
#[cfg(feature = "pathfinder")]
fn walled() -> Setup {
    let mut setup = Setup::flat();
    for z in 0..=14 {
        for y in 64..=65 {
            setup.blocks.insert([12, y, z], "stone");
        }
    }
    setup
}

/// `goto` walks a planned path around the wall; a goal inside it has no path.
#[cfg(feature = "pathfinder")]
async fn goto_walks_a_planned_path_around_a_wall<P: Proto>() {
    use ghast_ext::pathfinder::Goal;
    let mut ext = Ext::new(|bot| async move {
        // (on top of the two-high wall: no path; first, as 1.16.5 and 26.x walk a few ticks
        // toward it before they give up)
        assert_eq!(bot.goto(Goal::Block([12, 66, 8])).await, Err(Error::NoPath));
        bot.goto(Goal::Block([16, 64, 8])).await?;
        let p = bot.pose().pos;
        assert_eq!((p.x.floor() as i32, p.z.floor() as i32), (16, 8), "{p:?}");
        // 1.9+ sends a position below 0.03 blocks of movement only every 20 ticks
        bot.wait_ticks(21).await;
        Ok(())
    });
    let (_, log) = fake::run::<P>(walled(), &mut ext, 40).await;
    ok(&ext);
    assert_eq!(
        (log.pos[0].floor() as i32, log.pos[2].floor() as i32),
        (16, 8),
        "{:?}",
        log.pos
    );
}

/// A respawn without a death (a dimension change) during `goto` fails it with
/// `Error::Teleported`, a death with `Error::Died` (neither is `Stuck`), also with teleport
/// interrupts off (then only the follower sees the respawn); keys released.
#[cfg(feature = "pathfinder")]
async fn goto_fails_on_a_respawn_or_death<P: Proto>() {
    use ghast_ext::pathfinder::Goal;
    let mut ext = Ext::new(|bot| async move {
        let walker = {
            let b = bot.clone();
            bot.spawn(async move { b.goto(Goal::Block([28, 64, 20])).await })
        };
        bot.wait_ticks(8).await;
        bot.chat("/respawn");
        assert_eq!(walker.await?, Err(Error::Teleported));
        // (the respawn's world and position arrive over the next ticks)
        bot.wait_ticks(10).await;
        let walker = {
            let b = bot.clone();
            bot.spawn(async move { b.goto(Goal::Block([28, 64, 20])).await })
        };
        bot.wait_ticks(8).await;
        bot.chat("/die");
        assert_eq!(walker.await?, Err(Error::Died));
        bot.wait_ticks(2).await;
        let c = bot.with(|ctx| ctx.controls()).await?;
        assert_eq!(c, ghast_client::Controls::NONE);
        Ok(())
    })
    .interrupt_on_teleport(false);
    fake::run::<P>(walled(), &mut ext, 30).await;
    ok(&ext);
}

/// A plan spread over ticks: the player stands still (keys released, no turning) while the
/// follower plans; on 1.8 (a movement packet every tick) the packets keep coming meanwhile.
#[cfg(feature = "pathfinder")]
async fn planning_over_several_ticks_holds_still<P: Proto>() {
    use ghast_ext::pathfinder::{
        Budget, Config, FollowConfig, FollowStatus, Follower, Goal, Pathfinder,
    };
    use std::sync::{Arc, Mutex};
    let ticks = Arc::new(Mutex::new(0u64));
    let t = ticks.clone();
    let mut ext = Ext::new(move |bot| {
        let t = t.clone();
        async move {
            bot.wait_ticks(5).await;
            let cfg = FollowConfig::default()
                .with_budget(Budget::nodes(15))
                .with_walk_while_planning(false);
            let mut f = Follower::new(Pathfinder::new(Config::default()), cfg);
            f.goto(Goal::Block([16, 64, 8]));
            let p0 = bot.pose();
            let mut planning = 0u32;
            loop {
                let (ff, status, still) = bot
                    .with(move |ctx| {
                        let mut f = f;
                        let s = f.tick(ctx);
                        let still = f
                            .is_planning()
                            .then(|| (*ctx.pose(), ctx.controls(), ctx.planned_look()));
                        (f, s, still)
                    })
                    .await?;
                f = ff;
                if let Some((pose, controls, look)) = still {
                    planning += 1;
                    assert_eq!(pose.pos, p0.pos);
                    assert_eq!(controls, ghast_client::Controls::NONE);
                    assert_eq!(look, (p0.yaw, p0.pitch));
                }
                match status {
                    FollowStatus::Arrived => break,
                    FollowStatus::Failed(e) => panic!("{e}"),
                    _ => {}
                }
                bot.next_tick().await;
            }
            assert!(planning >= 3, "planned in {planning} ticks");
            assert_eq!(f.plan_ticks(), planning + 1);
            let p = bot.pose().pos;
            assert_eq!((p.x.floor() as i32, p.z.floor() as i32), (16, 8), "{p:?}");
            *t.lock().unwrap() = bot.tick();
            Ok(())
        }
    });
    let (_, log) = fake::run::<P>(walled(), &mut ext, 40).await;
    ok(&ext);
    if P::GAME == ghast_client::GameVersion::V1_8_9 {
        let end = *ticks.lock().unwrap();
        let moves = log.packets.iter().filter(|n| is_move(n)).count() as u64;
        assert!(moves >= end, "{moves} movement packets for {end} ticks");
    }
}

/// Riding: `mount`, a second `mount` of the same pig, `boost` (refused while the crosshair is
/// on the pig), `ride_jump` (no jump bar on a pig), `dismount`, and the refusals once off.
async fn mount_boost_and_dismount_a_pig<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(5).await;
        assert_eq!(bot.vehicle().await?, None);
        let r = bot.mount(77).await?;
        // the stick in hand steers on 1.12.2 / 1.16.5; 26.x needs a saddle too (the fake pig
        // has none), 1.8 pigs are moved by the server
        use ghast_client::GameVersion::{V1_12_2, V1_16_5};
        let steers = matches!(P::GAME, V1_12_2 | V1_16_5);
        assert_eq!((r.entity_id, r.controlled), (77, steers));
        assert!(r.name.eq_ignore_ascii_case("pig"), "{r:?}");
        let again = bot.vehicle().await?.expect("riding");
        assert_eq!((again.entity_id, again.seat), (77, Some(0)));
        assert_eq!(bot.mount(77).await?.entity_id, 77);
        bot.look(0.0, 89.0).await?;
        assert_eq!(bot.boost().await, Err(Error::CannotUse));
        bot.look(0.0, -30.0).await?;
        bot.chat("/mark boost");
        bot.boost().await?;
        bot.chat("/mark jump");
        assert_eq!(bot.ride_jump(0.5).await?, 0.5);
        bot.dismount().await?;
        assert_eq!(bot.vehicle().await?, None);
        assert_eq!(bot.dismount().await, Ok(()));
        assert_eq!(bot.boost().await, Err(Error::NotRiding));
        assert_eq!(bot.ride_jump(1.0).await, Err(Error::NotRiding));
        Ok(())
    })
    .interests(Interests::ENTITIES);
    let setup =
        Setup::flat()
            .item(36, "carrot_on_a_stick", 1)
            .mob(77, "pig", [8.5, 64.0, 10.0], 10);
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    assert_eq!(log.rides, vec![77, -1]);
    // the boost is one item use; the jump sends none
    let boost = after_mark(&log, "/mark boost");
    assert_eq!(uses(&boost), 1, "{boost:?}");
    let jump = after_mark(&log, "/mark jump");
    assert_eq!(uses(&jump), 0, "{jump:?}");
}

/// `mount` refuses entities out of reach, types that carry no player and unknown ids.
async fn mount_refuses_far_and_unrideable_entities<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(5).await;
        assert_eq!(bot.mount(77).await, Err(Error::EntityOutOfReach(77)));
        assert_eq!(bot.mount(78).await, Err(Error::NotRideable(78)));
        assert_eq!(bot.mount(79).await, Err(Error::NoSuchEntity(79)));
        Ok(())
    })
    .interests(Interests::ENTITIES);
    let setup =
        Setup::flat()
            .mob(77, "pig", [8.5, 64.0, 16.5], 10)
            .mob(78, "zombie", [8.5, 64.0, 10.5], 2);
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    assert!(log.rides.is_empty());
}

/// `consume`: refused with a full food bar (the use never starts), then eats once hungry and
/// returns when the server ends the use (entity status 9; the fake server after 32 ticks of
/// wall time), the button released.
async fn consume<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.equip("bread").await?;
        bot.look(0.0, -90.0).await?;
        bot.chat("/full");
        bot.timeout(40, bot.wait_until(|ctx| ctx.health().food == 20))
            .await??;
        assert_eq!(bot.consume().await, Err(Error::NotHungry));
        bot.chat("/hungry");
        bot.timeout(40, bot.wait_until(|ctx| ctx.health().food < 20))
            .await??;
        // (By the clock: a busy machine gives the bot fewer ticks in the server's 1.6 s.)
        let (t, start) = (bot.tick(), std::time::Instant::now());
        bot.consume().await?;
        let (took, time) = (bot.tick() - t, start.elapsed());
        assert!(time >= std::time::Duration::from_millis(1600), "{time:?}");
        assert!(took <= 45, "{took} ticks");
        let (using, buttons) = bot.with(|ctx| (ctx.using_item(), ctx.buttons())).await?;
        assert!(!using);
        assert_eq!(buttons, ghast_client::Buttons::default());
        Ok(())
    });
    let setup = Setup::flat().item(36, "bread", 5);
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    let eat = after_mark(&log, "/hungry");
    assert_eq!(uses(&eat), 1, "{eat:?}");
}

/// `consume` from a task the [`Ext`] executor does not poll (a tokio task): each of its reads
/// runs a tick after the tick it waited for, so none sees the finish's tick; the session's
/// count of finished uses still tells the meal was eaten.
async fn consume_read_a_tick_late<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.equip("bread").await?;
        bot.look(0.0, -90.0).await?;
        bot.chat("/hungry");
        bot.timeout(40, bot.wait_until(|ctx| ctx.health().food < 20))
            .await??;
        let b = bot.clone();
        let eat = tokio::spawn(async move { b.consume().await });
        let r = bot
            .timeout(80, async {
                while !eat.is_finished() {
                    bot.next_tick().await;
                }
            })
            .await;
        assert!(r.is_ok(), "consume did not end");
        assert_eq!(eat.await.unwrap(), Ok(()));
        let (using, buttons) = bot.with(|ctx| (ctx.using_item(), ctx.buttons())).await?;
        assert!(!using);
        assert_eq!(buttons, ghast_client::Buttons::default());
        Ok(())
    });
    let setup = Setup::flat().item(36, "bread", 5);
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    let eat = after_mark(&log, "/hungry");
    // The late release lets the held button start a second use in the finish's tick (it is
    // released a tick later, nothing more is eaten).
    assert!((1..=2).contains(&uses(&eat)), "{eat:?}");
}

/// `consume` cut short: another task selects an empty hotbar slot while the bread is being
/// eaten; the use ends without the server's finish, so `consume` fails with
/// `UseInterrupted` (it returned Ok before 0.7.1) and releases the button.
async fn consume_interrupted<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.equip("bread").await?;
        bot.look(0.0, -90.0).await?;
        bot.chat("/hungry");
        bot.timeout(40, bot.wait_until(|ctx| ctx.health().food < 20))
            .await??;
        let other = bot.clone();
        let switch = bot.spawn(async move {
            other.wait_until(|ctx| ctx.using_item()).await?;
            other.wait_ticks(5).await;
            other.with(|ctx| ctx.select_slot(1)).await
        });
        let t = bot.tick();
        assert_eq!(bot.consume().await, Err(Error::UseInterrupted));
        let took = bot.tick() - t;
        assert!(took < 20, "{took} ticks");
        switch.await??;
        let (using, buttons) = bot.with(|ctx| (ctx.using_item(), ctx.buttons())).await?;
        assert!(!using);
        assert_eq!(buttons, ghast_client::Buttons::default());
        Ok(())
    });
    let setup = Setup::flat().item(36, "bread", 5);
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    let eat = after_mark(&log, "/hungry");
    assert_eq!(uses(&eat), 1, "{eat:?}");
}

/// The sign editor: nothing open (the answers are refused, a wait times out); a placed sign
/// opens it (the server places, then opens), `write_sign` answers with the lines; a second
/// sign is closed untyped with `close_sign` (four empty lines go out).
async fn sign_editor<P: Proto>() {
    use ghast_client::sign::SignError;
    let (item, _) = P::sign_names();
    let mut ext = Ext::new(move |bot| async move {
        assert_eq!(bot.sign_editor().await?, None);
        assert_eq!(
            bot.write_sign(&["x"]).await,
            Err(Error::Sign(SignError::NotOpen))
        );
        assert_eq!(bot.close_sign().await, Err(Error::Sign(SignError::NotOpen)));
        assert_eq!(bot.wait_sign_editor(5).await, Err(Error::Timeout));
        bot.equip(item).await?;
        bot.place(BlockPos::new(9, 63, 10), Face::Up).await?;
        let ed = bot.wait_sign_editor(40).await?;
        assert_eq!(ed.pos, BlockPos::new(9, 64, 10));
        assert!(ed.front);
        assert_eq!(bot.sign_editor().await?, Some(ed));
        assert_eq!(
            bot.write_sign(&["1", "2", "3", "4", "5"]).await,
            Err(Error::Sign(SignError::TooManyLines))
        );
        bot.write_sign(&["Hello", "world"]).await?;
        assert_eq!(bot.sign_editor().await?, None);
        bot.place(BlockPos::new(10, 63, 10), Face::Up).await?;
        let ed = bot.wait_sign_editor(40).await?;
        assert_eq!(ed.pos, BlockPos::new(10, 64, 10));
        bot.close_sign().await?;
        assert_eq!(bot.sign_editor().await?, None);
        bot.next_tick().await;
        Ok(())
    });
    let setup = Setup::flat().item(36, item, 2);
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    // 1.8 sends each line as a JSON text
    let line = |l: &str| {
        if P::GAME == ghast_client::GameVersion::V1_8_9 {
            format!("\"{l}\"")
        } else {
            l.to_owned()
        }
    };
    assert_eq!(
        log.signs,
        vec![
            (
                BlockPos::new(9, 64, 10),
                ["Hello", "world", "", ""].map(line)
            ),
            (BlockPos::new(10, 64, 10), ["", "", "", ""].map(line)),
        ]
    );
    assert_eq!(log.blocks[&[9, 64, 10]], P::sign_names().1);
}

/// `edit_book`: refused without a book and quill in the hand; with one, a right click (the
/// item use) and the pages with Done, then a second opening signed with a title.
async fn edit_book<P: Proto>() {
    use ghast_client::book::BookError;
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(3).await;
        bot.select_slot(1);
        bot.next_tick().await;
        assert_eq!(
            bot.edit_book(false, &["x"], None).await,
            Err(Error::Book(BookError::NoBook))
        );
        bot.equip("writable_book").await?;
        bot.look(0.0, -90.0).await?;
        bot.chat("/mark edit");
        bot.edit_book(false, &["page one"], None).await?;
        bot.wait_ticks(2).await;
        bot.chat("/mark sign");
        bot.edit_book(false, &["page two"], Some("Title")).await?;
        bot.wait_ticks(2).await;
        bot.chat("/mark end");
        Ok(())
    });
    let setup = Setup::flat().item(36, "writable_book", 1);
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    let has = |body: &[u8], s: &str| body.windows(s.len()).any(|w| w == s.as_bytes());
    assert_eq!(log.books.len(), 2, "{:?}", log.packets);
    let (signed, body) = &log.books[0];
    assert!(!signed && has(body, "page one"), "{:?}", log.books[0]);
    let (signed, body) = &log.books[1];
    assert!(
        *signed && has(body, "page two") && has(body, "Title"),
        "{:?}",
        log.books[1]
    );
    // each opening is one item use before the edit
    for mark in ["/mark edit", "/mark sign"] {
        let step = after_mark(&log, mark);
        assert_eq!(uses(&step), 1, "{step:?}");
    }
}

/// Beds: awake (`leave_bed` refused), `sleep_in` right-clicks the bed and returns the bed the
/// server put the player in, `leave_bed` sends the Leave Bed action and waits for the wake-up;
/// a right click on something that is no bed times out with `NotAsleep`.
async fn sleep_and_leave_bed<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(3).await;
        assert_eq!(bot.sleeping().await?, None);
        assert_eq!(bot.leave_bed().await, Err(Error::NotAsleep));
        let bed = BlockPos::new(10, 64, 8);
        assert_eq!(bot.sleep_in(bed).await?, bed);
        assert_eq!(bot.sleeping().await?, Some(bed));
        bot.wait_ticks(5).await;
        assert_eq!(bot.sleeping().await?, Some(bed));
        bot.leave_bed().await?;
        assert_eq!(bot.sleeping().await?, None);
        assert_eq!(
            bot.sleep_in(BlockPos::new(8, 64, 10)).await,
            Err(Error::NotAsleep)
        );
        Ok(())
    });
    let setup = Setup::flat()
        .block([10, 64, 8], P::bed_block())
        .block([8, 64, 10], "dirt");
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    let bed = BlockPos::new(10, 64, 8);
    assert_eq!(log.sleeps, vec![Some(bed), None]);
}

/// The bite: `wait_for_bite` without a bobber, then a cast the server bites (1.8 / 1.12: the
/// splash sound at the bobber; after: the bobber's biting flag), a bite still on returns at
/// once; `fish` casts again after a bobber the server removed without a bite and reels in the
/// next bite; `fish` with nothing biting times out and reels the bobber in.
async fn bite_and_fish<P: Proto>() {
    use fake::Catch;
    let mut ext = Ext::new(|bot| async move {
        assert_eq!(bot.wait_for_bite(5).await, Err(Error::NoBobber));
        bot.equip("fishing_rod").await?;
        bot.cast().await?;
        assert!(!bot.bobber().await?.expect("cast").biting);
        bot.wait_for_bite(100).await?;
        assert!(bot.bobber().await?.expect("bitten").biting);
        bot.wait_for_bite(1).await?;
        bot.reel_in().await?;
        bot.fish(300).await?;
        assert_eq!(bot.bobber().await?, None);
        assert_eq!(bot.fish(30).await, Err(Error::Timeout));
        assert_eq!(bot.bobber().await?, None);
        Ok(())
    })
    .interests(Interests::ENTITIES);
    let mut setup = Setup::flat().item(36, "fishing_rod", 1);
    setup.catches = vec![Catch::Bite(600), Catch::Lost(300), Catch::Bite(400)];
    let (_, log) = fake::run::<P>(setup, &mut ext, 40).await;
    ok(&ext);
    // the first bite, the bite after the lost bobber, the timed out cast
    assert_eq!(log.reeled, vec![true, true, false]);
    assert_eq!(log.uses, 7);
}

/// `dash` on a tame saddled horse (26.x: a saddled camel): refused on foot, then a full jump
/// bar sends the riding jump with boost 100. 26.x: a second dash during the camel's 55-tick
/// cooldown charges nothing and sends nothing.
async fn dash<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(5).await;
        assert_eq!(bot.dash().await, Err(Error::NotRiding));
        let r = bot.mount(77).await?;
        // 1.8.9 living mounts are moved by the server; the riding jump still goes out
        let steers = P::GAME != ghast_client::GameVersion::V1_8_9;
        assert_eq!(r.controlled, steers, "{r:?}");
        bot.wait_ticks(2).await;
        assert_eq!(bot.dash().await?, 1.0);
        if modern::<P>() {
            bot.wait_ticks(3).await;
            bot.dash().await?;
        }
        bot.wait_ticks(3).await;
        Ok(())
    })
    .interests(Interests::ENTITIES);
    let kind = if modern::<P>() { "camel" } else { "horse" };
    let setup = Setup::flat().mob(77, kind, [8.5, 64.0, 10.0], 10);
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    assert_eq!(log.jumps, vec![100], "{:?}", log.packets);
}

/// Points from `a` to `b` (included) `step` blocks apart.
fn line(a: [f64; 3], b: [f64; 3], step: f64) -> Vec<[f64; 3]> {
    let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let n = (len / step).ceil() as usize;
    (1..=n)
        .map(|i| {
            let t = i as f64 / n as f64;
            [a[0] + d[0] * t, a[1] + d[1] * t, a[2] + d[2] * t]
        })
        .collect()
}

/// Waits up to `ticks` until the player is within `range` blocks (horizontally) of `p`.
async fn wait_near(bot: &ghast_ext::Bot, p: [f64; 3], range: f64, ticks: u64) -> bool {
    bot.timeout(
        ticks,
        bot.wait_until(move |ctx| {
            let me = ctx.pose().pos;
            (me.x - p[0]).hypot(me.z - p[2]) <= range
        }),
    )
    .await
    .is_ok_and(|r| r.is_ok())
}

/// `follow_straight` keeps within range of a mob that walks away (the server's entity
/// teleports, 3 blocks a second), runs until cancelled and releases the keys; it ends
/// with `NoSuchEntity` once the mob is gone.
async fn follow_straight_a_walking_mob<P: Proto>() {
    const END: [f64; 3] = [20.5, 64.0, 12.5];
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(5).await;
        let follower = {
            let b = bot.clone();
            bot.spawn(async move { b.follow_straight(77, 2.0).await })
        };
        assert!(wait_near(&bot, [8.5, 64.0, 12.5], 2.5, 60).await, "reached");
        bot.chat("/go");
        // 80 steps of 50 ms: the mob is on its way for 4 s
        bot.wait_ticks(40).await;
        let p = bot.pose().pos;
        assert!(p.x > 11.0, "following: {p:?}");
        assert!(wait_near(&bot, END, 2.5, 120).await, "{:?}", bot.pose().pos);
        assert!(!follower.is_finished());
        follower.abort();
        assert_eq!(follower.await, Err(Error::Cancelled));
        bot.wait_ticks(2).await;
        let c = bot.with(|ctx| ctx.controls()).await?;
        assert_eq!(c, ghast_client::Controls::NONE);
        bot.chat("/vanish");
        let gone = bot.timeout(40, bot.follow_straight(77, 2.0)).await;
        assert_eq!(gone, Ok(Err(Error::NoSuchEntity(77))));
        Ok(())
    })
    .interests(Interests::ENTITIES);
    let mut setup = Setup::flat().mob(77, "zombie", [8.5, 64.0, 12.5], 10);
    setup.route = Some((77, line([8.5, 64.0, 12.5], END, 0.15)));
    let (_, log) = fake::run::<P>(setup, &mut ext, 40).await;
    ok(&ext);
    assert!(
        (log.pos[0] - END[0]).hypot(log.pos[2] - END[2]) <= 3.0,
        "{:?}",
        log.pos
    );
}

/// `follow_path` follows a mob that walks around the end of a wall to its far side (the
/// straight walker would run into the wall), stops when the mob is gone (`NoSuchEntity`);
/// then `goto_with` and a configured follower walk back around the wall.
#[cfg(feature = "pathfinder")]
async fn follow_path_around_a_wall<P: Proto>() {
    use ghast_ext::pathfinder::{Budget, Config, FollowConfig, Follower, Goal, Pathfinder};
    const END: [f64; 3] = [16.5, 64.0, 8.5];
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(5).await;
        let follower = {
            let b = bot.clone();
            bot.spawn(async move { b.follow_path(77, 2.0).await })
        };
        bot.wait_ticks(10).await;
        bot.chat("/go");
        assert!(wait_near(&bot, END, 2.5, 300).await, "{:?}", bot.pose().pos);
        assert!(
            bot.pose().pos.x > 13.0,
            "behind the wall: {:?}",
            bot.pose().pos
        );
        bot.chat("/vanish");
        assert_eq!(
            bot.timeout(40, follower).await,
            Ok(Ok(Err(Error::NoSuchEntity(77))))
        );
        let cfg = FollowConfig::default().with_budget(Budget::nodes(50));
        let f = Follower::new(Pathfinder::new(Config::default()), cfg);
        bot.goto_with(f, Goal::Block([8, 64, 8])).await?;
        let p = bot.pose().pos;
        assert_eq!((p.x.floor() as i32, p.z.floor() as i32), (8, 8), "{p:?}");
        Ok(())
    })
    .interests(Interests::ENTITIES);
    let start = [10.5, 64.0, 16.5];
    let mut setup = walled().mob(77, "zombie", start, 10);
    let corner = [16.5, 64.0, 16.5];
    let mut route = line(start, corner, 0.15);
    route.extend(line(corner, END, 0.15));
    setup.route = Some((77, route));
    fake::run::<P>(setup, &mut ext, 60).await;
    ok(&ext);
}

/// Waits for a task the executor does not poll.
async fn joined<T>(bot: &ghast_ext::Bot, task: tokio::task::JoinHandle<T>) -> T {
    let done = bot.timeout(600, async {
        while !task.is_finished() {
            bot.next_tick().await;
        }
    });
    assert!(done.await.is_ok(), "the task did not end");
    task.await.unwrap()
}

/// Walks from a plain tokio task go as those of the bot's own tasks: over a gap of four blocks
/// without a failed move, on past a teleport that only its tick tells of (interrupts off), and a
/// walk whose caller is cancelled stops.
#[cfg(feature = "pathfinder")]
async fn walks_of_a_plain_task<P: Proto>() {
    use ghast_ext::pathfinder::{Config, FollowConfig, FollowStatus, Follower, Goal, Pathfinder};
    let follower = || Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
    let mut ext = Ext::new(move |bot| async move {
        bot.wait_ticks(5).await;
        for to in [24, 4] {
            let b = bot.clone();
            let goal = Goal::Block([to, 64, 8]);
            let walk = tokio::spawn(async move { b.goto_follower(follower(), goal).await });
            let f = joined(&bot, walk).await?;
            let y = bot.pose().pos.y;
            assert_eq!(f.status(), FollowStatus::Arrived, "{:?} y {y}", f.stats());
            let s = f.stats();
            assert_eq!((s.replans, s.setbacks, s.hazards), (0, 0, 0), "{s:?}");
        }
        let b = bot.clone();
        let goal = Goal::Block([4, 64, 28]);
        let walk = tokio::spawn(async move { b.goto_follower(follower(), goal).await });
        bot.timeout(200, bot.wait_until(|ctx| ctx.pose().pos.z > 16.0))
            .await??;
        bot.chat("/tp");
        let f = joined(&bot, walk).await?;
        assert_eq!(f.status(), FollowStatus::Arrived, "{:?}", f.stats());
        assert_eq!(f.stats().setbacks, 1, "{:?}", f.stats());

        let b = bot.clone();
        let walk = tokio::spawn(async move { b.goto(Goal::Block([4, 64, 0])).await });
        bot.timeout(200, bot.wait_until(|ctx| ctx.pose().pos.z < 24.0))
            .await??;
        walk.abort();
        bot.wait_ticks(4).await;
        let keys = bot.with(|ctx| ctx.controls()).await?;
        assert_eq!(keys, ghast_client::Controls::default());
        assert!(bot.walk().is_none());
        // and its controls are free
        bot.timeout(20, bot.look(0.0, 0.0)).await??;
        Ok(())
    })
    .interrupt_on_teleport(false);
    let mut setup = Setup::flat();
    setup.spawn = [4.5, 64.0, 8.5];
    for x in 13..17 {
        for z in -16..32 {
            setup.blocks.remove(&[x, 63, z]);
        }
    }
    fake::run::<P>(setup, &mut ext, 90).await;
    ok(&ext);
}

/// The session's end ends a plain task's walk with `Disconnected`.
#[cfg(feature = "pathfinder")]
async fn session_end_ends_a_plain_tasks_walk<P: Proto>() {
    use ghast_ext::pathfinder::Goal;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut tx = Some(tx);
    let mut ext = Ext::new(move |bot| {
        let tx = tx.take();
        async move {
            bot.wait_ticks(5).await;
            let b = bot.clone();
            let walk = tokio::spawn(async move { b.goto(Goal::Block([28, 64, 28])).await });
            bot.timeout(200, bot.wait_until(|ctx| ctx.pose().pos.z > 10.0))
                .await??;
            tx.unwrap().send(walk).unwrap();
            Ok(())
        }
    });
    fake::run::<P>(Setup::flat(), &mut ext, 30).await;
    ok(&ext);
    let walk = rx.await.unwrap();
    assert_eq!(walk.await.unwrap(), Err(Error::Disconnected));
}

/// The jump bar fills by the tick: half of it from a plain tokio task is half of it.
async fn ride_jump_of_a_plain_task<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(5).await;
        bot.mount(77).await?;
        let b = bot.clone();
        let jump = tokio::spawn(async move { b.ride_jump(0.5).await });
        assert_eq!(joined(&bot, jump).await, Ok(0.5));
        bot.wait_ticks(3).await;
        Ok(())
    })
    .interests(Interests::ENTITIES);
    let kind = if modern::<P>() { "camel" } else { "horse" };
    let setup = Setup::flat().mob(77, kind, [8.5, 64.0, 10.0], 10);
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    assert_eq!(log.jumps, [50]);
}

/// A meal on the way: begun on the run to a jump over four blocks or in its flight, it waits for
/// the landing (the jump would end in the gap); on plain ground it starts at once.
#[cfg(feature = "pathfinder")]
async fn consume_on_the_way_over_a_gap<P: Proto>() {
    use ghast_ext::pathfinder::{Config, FollowConfig, Follower, Goal, Pathfinder};
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(5).await;
        bot.equip("bread").await?;
        for (to, flying) in [(24, true), (4, false)] {
            bot.chat("/hungry");
            bot.timeout(40, bot.wait_until(|ctx| ctx.health().food < 20))
                .await??;
            let b = bot.clone();
            let walk = bot.spawn(async move {
                let pf = Pathfinder::new(Config::default().with_doors(false));
                let f = Follower::new(pf, FollowConfig::default());
                b.goto_with(f, Goal::Block([to, 64, 8])).await
            });
            // over the gap (x 13 to 17), or the last blocks before it
            bot.timeout(
                200,
                bot.wait_until(move |ctx| {
                    let p = ctx.pose();
                    if flying {
                        p.pos.x > 12.5 && !p.on_ground
                    } else {
                        p.pos.x < 19.0
                    }
                }),
            )
            .await??;
            let b = bot.clone();
            let meal = bot.spawn(async move { b.consume().await });
            let mut lowest = 64.0f64;
            while !walk.is_finished() && lowest > 60.0 {
                lowest = lowest.min(bot.pose().pos.y);
                bot.next_tick().await;
            }
            assert!(lowest > 63.9, "fell to {lowest}, flying {flying}");
            walk.await??;
            meal.await??;
        }
        // no gap near: at once
        bot.chat("/hungry");
        bot.timeout(40, bot.wait_until(|ctx| ctx.health().food < 20))
            .await??;
        let b = bot.clone();
        let walk = bot.spawn(async move { b.goto(Goal::Block([4, 64, 20])).await });
        bot.timeout(40, bot.wait_until(|ctx| ctx.pose().pos.z > 9.5))
            .await??;
        let b = bot.clone();
        let meal = bot.spawn(async move { b.consume().await });
        bot.wait_ticks(3).await;
        assert!(bot.with(|ctx| ctx.using_item()).await?);
        meal.await??;
        walk.await?
    });
    let mut setup = Setup::flat().item(36, "bread", 5);
    setup.spawn = [4.5, 64.0, 8.5];
    for x in 13..17 {
        for z in -16..32 {
            setup.blocks.remove(&[x, 63, z]);
        }
    }
    fake::run::<P>(setup, &mut ext, 60).await;
    ok(&ext);
}

/// `drop_held` (one, then the rest: the drop key's two statuses) and `right_click` (one use
/// into the air; one click on a block).
async fn drop_held_and_right_click<P: Proto>() {
    use ghast_client::hands::PressOutcome;
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(3).await;
        bot.drop_held(false).await?;
        bot.drop_held(true).await?;
        // a screen takes the drop key
        bot.with(|ctx| ctx.open_inventory()).await?.expect("screen");
        bot.next_tick().await;
        assert_eq!(
            bot.drop_held(true).await,
            Err(Error::Click(
                ghast_client::inventory::ClickError::WindowOpen
            ))
        );
        assert_eq!(
            bot.right_click().await,
            Err(Error::Click(
                ghast_client::inventory::ClickError::WindowOpen
            ))
        );
        bot.close_window().await?;
        bot.select_slot(1);
        bot.next_tick().await;
        bot.look(0.0, -90.0).await?;
        bot.chat("/mark air");
        assert!(matches!(bot.right_click().await?, PressOutcome::Item));
        bot.wait_ticks(6).await;
        bot.look_at_block(BlockPos::new(8, 64, 10), None).await?;
        bot.chat("/mark block");
        let o = bot.right_click().await?;
        assert!(
            matches!(o, PressOutcome::Block(h) if h.pos == BlockPos::new(8, 64, 10)),
            "{o:?}"
        );
        bot.wait_ticks(6).await;
        let buttons = bot.with(|ctx| ctx.buttons()).await?;
        assert_eq!(buttons, ghast_client::Buttons::default());
        bot.chat("/mark end");
        Ok(())
    });
    let setup = Setup::flat()
        .block([8, 64, 10], "dirt")
        .item(36, "dirt", 64)
        .item(37, "stick", 1);
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    let drops: Vec<i32> = log.digs.iter().map(|d| d.0).collect();
    assert_eq!(drops, [4, 3], "{:?}", log.digs);
    let air = after_mark(&log, "/mark air");
    assert_eq!(uses(&air), 1, "{air:?}");
    assert!(
        log.places
            .iter()
            .any(|(p, _)| *p == BlockPos::new(8, 64, 10)),
        "{:?}",
        log.places
    );
}

/// `fill_bucket`: the server fills the held bucket; then no empty bucket, and no liquid.
async fn fill_bucket<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(3).await;
        let water = BlockPos::new(8, 63, 10);
        bot.fill_bucket(water).await?;
        let held = bot.held_item().await?.expect("held");
        assert_eq!(
            ghast_ext::item_name(bot.version(), held.id()),
            "water_bucket"
        );
        // (1.8.9 – 1.16.5 predict the drained block, like vanilla's client-side use: the
        // second water block)
        assert_eq!(
            bot.fill_bucket(BlockPos::new(7, 63, 10)).await,
            Err(Error::NoSuchItem("bucket".into()))
        );
        let stone = BlockPos::new(9, 63, 10);
        assert_eq!(bot.fill_bucket(stone).await, Err(Error::NoBlock(stone)));
        Ok(())
    });
    let setup = Setup::flat()
        .block([8, 63, 10], "water")
        .block([7, 63, 10], "water")
        .item(36, "bucket", 1);
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    assert_eq!(log.uses, 1, "{:?}", log.packets);
}

/// `move_items` (exactly 5 of 64 by right clicks, a whole stack by two left clicks) in the
/// inventory screen, then `put_item` into a chest slot, with the refusals.
async fn move_and_put_items<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(3).await;
        bot.with(|ctx| ctx.open_inventory()).await?.expect("screen");
        bot.next_tick().await;
        bot.move_items(9, 10, 5).await?;
        let counts = bot
            .with(|ctx| {
                let inv = ctx.inventory();
                (
                    inv.slot(9).map(|s| s.count()),
                    inv.slot(10).map(|s| s.count()),
                )
            })
            .await?;
        assert_eq!(counts, (Some(59), Some(5)));
        assert_eq!(
            bot.move_items(10, 11, 6).await,
            Err(Error::NotEnough { have: 5, want: 6 })
        );
        // bread does not go onto dirt
        assert_eq!(bot.move_items(40, 10, 1).await, Err(Error::SlotTaken(10)));
        bot.move_items(10, 12, 5).await?;
        bot.close_window().await?;
        assert_eq!(
            bot.move_items(9, 10, 1).await,
            Err(Error::Click(ghast_client::inventory::ClickError::NoScreen))
        );
        let pos = BlockPos::new(10, 64, 8);
        bot.open_container(pos).await?;
        assert_eq!(
            bot.put_item("cobblestone", 5, 100).await,
            Err(Error::NotEnough {
                have: 64,
                want: 100
            })
        );
        assert_eq!(
            bot.put_item("diamond", 5, 1).await,
            Err(Error::NoSuchItem("diamond".into()))
        );
        bot.put_item("cobblestone", 5, 3).await?;
        let c5 = bot
            .with(|ctx| ctx.inventory().slot(5).map(|s| s.count()))
            .await?;
        assert_eq!(c5, Some(3));
        bot.close_window().await?;
        Ok(())
    });
    let mut setup = Setup::flat()
        .block([10, 64, 8], "chest")
        .item(9, "dirt", 64)
        .item(36, "cobblestone", 64)
        .item(40, "bread", 5);
    setup.chest = Some(([10, 64, 8], vec![(0, "bread", 10)]));
    let (_, log) = fake::run::<P>(setup, &mut ext, 40).await;
    ok(&ext);
    let mut want = vec![(0, 9, 0, 0)];
    want.extend([(0, 10, 1, 0); 5]);
    want.extend([(0, 9, 0, 0), (0, 10, 0, 0), (0, 12, 0, 0)]);
    // the chest: the hotbar's cobblestone is window slot 54
    want.push((1, 54, 0, 0));
    want.extend([(1, 5, 1, 0); 3]);
    want.push((1, 54, 0, 0));
    assert_eq!(log.clicks, want);
}

/// `DigOptions::from_inventory` brings the pickaxe from the main inventory before digging.
async fn dig_from_inventory<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(3).await;
        let pos = BlockPos::new(8, 64, 10);
        let opts = ghast_ext::DigOptions::default().from_inventory(true);
        bot.dig_with(pos, opts).await?;
        let held = bot.held_item().await?.expect("held");
        assert_eq!(
            ghast_ext::item_name(bot.version(), held.id()),
            "diamond_pickaxe"
        );
        Ok(())
    });
    let setup = Setup::flat()
        .block([8, 64, 10], "stone")
        .item(20, "diamond_pickaxe", 1);
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    assert_eq!(log.clicks, vec![(0, 20, 0, 2)]);
    assert_eq!(log.blocks[&[8, 64, 10]], "air");
}

/// A player that joins dead: helpers fail with `Died` at once instead of waiting forever.
async fn dead_at_login<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.timeout(40, bot.wait_until(|ctx| ctx.is_dead()))
            .await??;
        assert_eq!(bot.look(90.0, 30.0).await, Err(Error::Died));
        assert_eq!(bot.dig(BlockPos::new(8, 63, 9)).await, Err(Error::Died));
        assert_eq!(bot.right_click().await, Err(Error::Died));
        bot.respawn();
        bot.timeout(40, bot.wait_until(|ctx| !ctx.is_dead()))
            .await??;
        bot.look(90.0, 30.0).await?;
        Ok(())
    });
    let mut setup = Setup::flat();
    setup.dead = true;
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    assert_eq!(log.respawns, 1);
}

/// The server's clock: `server_time` follows the updates only; `wait_server_ticks` waits for
/// the server's ticks, not the client's.
async fn server_time<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.timeout(40, bot.wait_until(|ctx| ctx.server_game_time().is_some()))
            .await??;
        let t0 = bot.server_time().expect("time");
        // (26.x: 1000 with the login, before the first beat.)
        assert!(t0 >= 1000, "{t0}");
        assert!(bot.server_silent_for() < std::time::Duration::from_secs(1));
        // the fake moves its time 5 per 250 ms (5 client ticks): from one beat, 10 server ticks
        // are two beats more, about 10 client ticks (fewer on a busy machine)
        bot.timeout(100, bot.wait_server_ticks(1)).await??;
        let t1 = bot.server_time().expect("time");
        assert!(t1 > t0, "{t0} {t1}");
        let start = bot.tick();
        bot.timeout(100, bot.wait_server_ticks(10)).await??;
        assert!(bot.server_time().expect("time") >= t1 + 10);
        assert!(bot.tick() > start);
        Ok(())
    });
    let mut setup = Setup::flat();
    setup.time = Some(1000);
    fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
}

/// Worlds have game times of their own: `wait_server_ticks` goes on counting in the next one.
async fn server_ticks_across_worlds<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.timeout(40, bot.wait_until(|ctx| ctx.server_game_time().is_some()))
            .await??;
        for (warp, starts_at) in [("/younger", 10), ("/older", 9_000_000)] {
            bot.chat(warp);
            bot.timeout(200, bot.wait_server_ticks(40)).await??;
            let t = bot.server_time().expect("time");
            // up to three beats of 5 ticks passed before the warp or make its first update
            let want = starts_at + 25..starts_at + 200;
            assert!(want.contains(&t), "{warp}: {t}");
        }
        Ok(())
    });
    let mut setup = Setup::flat();
    setup.time = Some(1_000_000);
    fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
}

/// `border`: vanilla's before the server sends one, then the sent one while it moves.
async fn border<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(3).await;
        let b = bot.border().await?.expect("border");
        assert_eq!((b.center(), b.target_size()), ((0.0, 0.0), b.size()));
        assert!(b.size() >= 5.9e7, "{b:?}");
        bot.chat("/border");
        let sent = |ctx: &ghast_client::TickContext<'_>| {
            ctx.world().border().is_some_and(|b| b.target_size() < 50.0)
        };
        bot.timeout(40, bot.wait_until(sent)).await??;
        let b = bot.border().await?.expect("border");
        assert_eq!((b.center(), b.target_size()), ((8.0, -8.0), 40.0));
        bot.wait_ticks(10).await;
        let later = bot.border().await?.expect("border");
        assert!(later.size() < b.size() && later.size() > 40.0, "{later:?}");
        Ok(())
    });
    fake::run::<P>(Setup::flat(), &mut ext, 20).await;
    ok(&ext);
}

/// The contents of a window that come some ticks after it: `open_container` waits for them.
async fn container_contents_come_late<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(3).await;
        bot.open_container(BlockPos::new(10, 64, 8)).await?;
        assert_eq!(bot.withdraw("bread", None).await?, 10);
        bot.close_window().await?;
        Ok(())
    });
    let mut setup = Setup::flat().block([10, 64, 8], "chest");
    setup.chest = Some(([10, 64, 8], vec![(0, "bread", 10)]));
    setup.contents_late = std::time::Duration::from_millis(400);
    fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
}

/// Containers and clicks from a tokio task the executor does not poll: each of its reads runs a
/// tick after the tick it waited for, so it sees no event of that tick, and still waits for
/// nothing that already came.
async fn window_helpers_read_a_tick_late<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(3).await;
        let b = bot.clone();
        let helpers = tokio::spawn(async move {
            let start = b.tick();
            b.open_container(BlockPos::new(10, 64, 8)).await?;
            let opened = b.tick() - start;
            let got = b.withdraw("bread", None).await?;
            let took = b.tick() - start;
            b.close_window().await?;
            Ok::<_, Error>((opened, got, took))
        });
        let r = bot
            .timeout(300, async {
                while !helpers.is_finished() {
                    bot.next_tick().await;
                }
            })
            .await;
        assert!(r.is_ok(), "the helpers did not end");
        let (opened, got, took) = helpers.await.unwrap()?;
        assert_eq!(got, 10);
        assert!(opened <= 30 && took <= 60, "{opened}, {took} ticks");
        Ok(())
    });
    let mut setup = Setup::flat().block([10, 64, 8], "chest");
    setup.chest = Some(([10, 64, 8], vec![(0, "bread", 10)]));
    fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
}

/// Two meals in a row. The server's finish (entity status 9) comes before the living flags that
/// say the same a server tick later: those meet the second use, which the held button then
/// starts again.
async fn consume_twice<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.equip("bread").await?;
        bot.look(0.0, -90.0).await?;
        bot.chat("/hungry");
        bot.timeout(40, bot.wait_until(|ctx| ctx.health().food < 20))
            .await??;
        bot.consume().await?;
        bot.consume().await?;
        let (using, buttons) = bot.with(|ctx| (ctx.using_item(), ctx.buttons())).await?;
        assert!(!using);
        assert_eq!(buttons, ghast_client::Buttons::default());
        Ok(())
    });
    let mut setup = Setup::flat().item(36, "bread", 5);
    setup.late_use_flags = true;
    fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
}

/// A slot that takes nothing (dirt on the head), or fewer than asked (one pumpkin):
/// `SlotTaken`, and the rest is back where it was.
async fn move_items_into_a_slot_that_refuses<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(3).await;
        bot.with(|ctx| ctx.open_inventory()).await?.expect("screen");
        bot.next_tick().await;
        let counts = async |from: usize| {
            bot.with(move |ctx| {
                let inv = ctx.inventory();
                let n = |i| inv.slot(i).map_or(0, |s| s.count());
                (n(from), n(5), inv.cursor().is_some())
            })
            .await
        };
        // the whole stack with one click, and a part of it one by one
        for n in [8, 3] {
            assert_eq!(bot.move_items(36, 5, n).await, Err(Error::SlotTaken(5)));
            assert_eq!(counts(36).await?, (8, 0, false), "{n}");
        }
        assert_eq!(bot.put_item("dirt", 5, 8).await, Err(Error::SlotTaken(5)));
        assert_eq!(counts(36).await?, (8, 0, false));
        assert_eq!(bot.move_items(37, 5, 3).await, Err(Error::SlotTaken(5)));
        assert_eq!(counts(37).await?, (2, 1, false));
        bot.close_window().await?;
        Ok(())
    });
    let new_name = modern::<P>() || P::GAME == ghast_client::GameVersion::V1_16_5;
    let pumpkin = if new_name {
        "carved_pumpkin"
    } else {
        "pumpkin"
    };
    let setup = Setup::flat().item(36, "dirt", 8).item(37, pumpkin, 3);
    fake::run::<P>(setup, &mut ext, 40).await;
    ok(&ext);
}

/// `Client::click_settle_ticks`: 26.x clicks resolve after the given ticks (1 here, 4 by
/// default); older versions wait for the confirm either way.
async fn click_settle_ticks<P: Proto>() {
    use ghast_client::inventory::Click;
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(3).await;
        bot.with(|ctx| ctx.open_inventory()).await?.expect("screen");
        bot.next_tick().await;
        let pickup = Click::Pickup {
            slot: 40,
            right: false,
        };
        let start = bot.tick();
        for _ in 0..4 {
            bot.click(pickup).await?;
        }
        let per_click = (bot.tick() - start) as f64 / 4.0;
        assert!(per_click <= 3.0, "{per_click} ticks per click");
        bot.close_window().await?;
        Ok(())
    });
    let setup = Setup::flat().item(40, "bread", 5);
    let (_, log) = fake::run_with::<P>(setup, &mut ext, 30, |c| c.click_settle_ticks(1)).await;
    ok(&ext);
    assert_eq!(log.clicks.len(), 4);
}

/// `TeleportEvent::kind`: the spawn, a plain teleport, a setback to the last sent position, a
/// setback to an older one (a correction only with `Client::correction_history` on), one
/// while riding, and the position after a respawn.
async fn teleport_kinds<P: Proto>(history: bool) {
    use ghast_client::TeleportKind;
    let mut ext = Ext::new(move |bot| async move {
        let first: Vec<TeleportKind> = bot
            .with(|ctx| ctx.events().teleports.iter().map(|t| t.kind).collect())
            .await?;
        assert_eq!(first, [TeleportKind::Spawn]);
        let mut events = bot.events();
        async fn next(events: &mut ghast_ext::Events) -> TeleportKind {
            loop {
                match events.recv().await {
                    Some(Event::Teleport(t)) => return t.kind,
                    Some(_) => {}
                    None => panic!("session ended"),
                }
            }
        }
        bot.wait_ticks(3).await;
        bot.chat("/tp");
        assert_eq!(next(&mut events).await, TeleportKind::Other);
        bot.wait_ticks(5).await;
        bot.chat("/setback");
        assert_eq!(next(&mut events).await, TeleportKind::Correction);
        // a setback to an older position (a lagging movement check)
        bot.walk_straight_to(ghast_client::Vec3::new(14.5, 64.0, 8.5), 0.3)
            .await?;
        bot.wait_ticks(3).await;
        bot.chat("/setback old");
        let old = if history {
            TeleportKind::Correction
        } else {
            TeleportKind::Other
        };
        assert_eq!(next(&mut events).await, old);
        bot.wait_ticks(5).await;
        bot.mount(77).await?;
        bot.chat("/tp");
        assert_eq!(next(&mut events).await, TeleportKind::Dismount);
        bot.dismount().await?;
        bot.wait_ticks(3).await;
        bot.chat("/die");
        bot.timeout(40, bot.wait_until(|ctx| ctx.is_dead()))
            .await??;
        bot.respawn();
        assert_eq!(next(&mut events).await, TeleportKind::Respawn);
        Ok(())
    })
    .interests(Interests::ENTITIES)
    .interrupt_on_teleport(false);
    let setup = Setup::flat().mob(77, "pig", [13.5, 64.0, 10.5], 10);
    fake::run_with::<P>(setup, &mut ext, 30, |c| c.correction_history(history)).await;
    ok(&ext);
}

/// `find_blocks` searches the whole build height (26.x: y -64 to 319), and a huge distance
/// costs no more than the loaded world.
async fn find_blocks_over_the_build_height<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        let mut want = vec![BlockPos::new(8, 64, 12)];
        if modern::<P>() {
            want.extend([BlockPos::new(8, -10, 8), BlockPos::new(8, 300, 8)]);
        }
        assert_eq!(bot.find_blocks("dirt", 250.0, 10).await?, want);
        assert_eq!(bot.find_blocks("dirt", 1e9, 10).await?, want);
        assert_eq!(bot.find_blocks("dirt", f64::INFINITY, 10).await?, want);
        assert_eq!(bot.find_block("diamond_ore", 1e9).await?, None);
        Ok(())
    });
    let mut setup = Setup::flat().block([8, 64, 12], "dirt");
    if modern::<P>() {
        setup = setup.block([8, -10, 8], "dirt").block([8, 300, 8], "dirt");
    }
    fake::run::<P>(setup, &mut ext, 20).await;
    ok(&ext);
}

/// Redstone ore lights up when it is hit (another id on 1.8 / 1.12, a property after): the dig
/// goes on until the ore is broken.
async fn dig_ore_that_lights_up<P: Proto>() {
    use ghast_client::GameVersion::{V1_8_9, V1_12_2};
    let mut ext = Ext::new(|bot| async move {
        let pos = BlockPos::new(8, 64, 10);
        bot.dig(pos).await?;
        let b = bot.block_at(pos).await?.expect("loaded");
        assert!(b.is_air(), "{}", b.name());
        Ok(())
    });
    let lit = if matches!(P::GAME, V1_8_9 | V1_12_2) {
        "lit_redstone_ore"
    } else {
        "redstone_ore[lit=true]"
    };
    let mut setup = Setup::flat()
        .block([8, 64, 10], "redstone_ore")
        .item(36, "diamond_pickaxe", 1);
    setup.dig_starts.push(([8, 64, 10], lit));
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    assert!(
        log.digs.contains(&(2, BlockPos::new(8, 64, 10))),
        "{:?}",
        log.digs
    );
}

/// Adventure mode: a dig without a tool for the block fails at once and sends nothing; of two
/// tools the one that may dig it is taken, also from the main inventory, not the faster one.
async fn dig_in_adventure_mode<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.timeout(
            40,
            bot.wait_until(|ctx| ctx.game_mode() == ghast_client::GameMode::Adventure),
        )
        .await??;
        let (dirt, stone) = (BlockPos::new(8, 64, 6), BlockPos::new(8, 64, 10));
        let start = bot.tick();
        assert_eq!(bot.dig(dirt).await, Err(Error::DigNotAllowed(dirt)));
        assert_eq!(bot.dig(stone).await, Err(Error::DigNotAllowed(stone)));
        assert!(bot.tick() - start < 10, "{} ticks", bot.tick() - start);
        let opts = ghast_ext::DigOptions::default().from_inventory(true);
        bot.dig_with(stone, opts).await?;
        let held = bot.held_item().await?.expect("held");
        assert_eq!(
            ghast_ext::item_name(bot.version(), held.id()),
            "iron_pickaxe"
        );
        bot.dig(BlockPos::new(8, 65, 10)).await?;
        Ok(())
    });
    let mut setup = Setup::flat()
        .block([8, 64, 6], "dirt")
        .block([8, 64, 10], "stone")
        .block([8, 65, 10], "stone")
        .item(20, "iron_pickaxe{stone}", 1)
        .item(36, "diamond_pickaxe", 1)
        .item(37, "diamond_pickaxe", 1);
    setup.adventure = true;
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    let dug = |z| log.digs.iter().any(|d| d.1.z == z);
    assert!(!dug(6) && dug(10), "{:?}", log.digs);
}

/// A chunk that unloads under the dig is no broken block.
async fn dig_in_a_chunk_that_unloads<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        // another chunk than the player's (which stays loaded)
        let pos = BlockPos::new(8, 64, 16);
        bot.walk_straight_to(Vec3::new(8.5, 64.0, 13.5), 0.4)
            .await?;
        assert_eq!(bot.dig(pos).await, Err(Error::NotLoaded(pos)));
        let buttons = bot.with(|ctx| ctx.buttons()).await?;
        assert_eq!(buttons, ghast_client::Buttons::default());
        Ok(())
    });
    let mut setup = Setup::flat().block([8, 64, 16], "stone");
    setup.unload_on_dig = true;
    fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
}

/// What the server puts in the place of a broken block (water from ice, a mine that refills
/// itself) does not turn the break into a failure, and is not dug.
async fn dig_a_block_that_leaves_another<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        for z in [10, 6] {
            bot.timeout(200, bot.dig(BlockPos::new(8, 64, z))).await??;
        }
        bot.wait_ticks(5).await;
        let b = bot.block_at(BlockPos::new(8, 64, 6)).await?.unwrap();
        assert_eq!(b.name(), "bedrock");
        Ok(())
    });
    let mut setup = Setup::flat()
        .block([8, 64, 10], "ice")
        .block([8, 64, 6], "dirt");
    setup.dig_leaves = vec![([8, 64, 10], "water"), ([8, 64, 6], "bedrock")];
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    let finished = log.digs.iter().filter(|d| d.0 == 2).count();
    assert_eq!(finished, 2, "{:?}", log.digs);
}

/// The position packet a server sends with the seat does not interrupt `mount`.
async fn mount_with_a_teleport<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(5).await;
        assert_eq!(bot.mount(77).await?.entity_id, 77);
        bot.dismount().await
    })
    .interests(Interests::ENTITIES);
    let mut setup = Setup::flat().mob(77, "pig", [8.5, 64.0, 10.0], 10);
    setup.seat_teleports = true;
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    assert_eq!(log.rides, vec![77, -1]);
}

/// `place` waits for the server's answer, not for the client's own prediction of the block:
/// refused is `NotPlaced`, accepted returns as soon as the answer is there.
async fn place_answered_late<P: Proto>(refuse: bool) {
    let mut ext = Ext::new(move |bot| async move {
        let mut events = bot.events();
        bot.wait_ticks(3).await;
        bot.equip("cobblestone").await?;
        let (against, at) = (BlockPos::new(9, 63, 10), BlockPos::new(9, 64, 10));
        bot.look_at_block(against, Some(Face::Up)).await?;
        let start = bot.tick();
        let r = bot.place(against, Face::Up).await;
        let took = bot.tick() - start;
        let name = bot.block_at(at).await?.expect("loaded").name();
        if refuse {
            assert_eq!((r, name), (Err(Error::NotPlaced(at)), "air"));
        } else {
            assert_eq!((r, name), (Ok(()), "cobblestone"));
            // 8 ticks of lag and the round trip
            assert!((7..=14).contains(&took), "{took} ticks");
        }
        // the updates `place` waits for are its own: this session did not ask for them
        bot.next_tick().await;
        while let Some(e) = events.try_next() {
            assert!(!matches!(e, Event::BlockUpdate { .. }), "{e:?}");
        }
        Ok(())
    });
    let mut setup = Setup::flat().item(38, "cobblestone", 64);
    setup.refuse = refuse;
    setup.lag = std::time::Duration::from_millis(400);
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    assert_eq!(log.places.len(), 1, "{:?}", log.places);
}

async fn place_accepted_late<P: Proto>() {
    place_answered_late::<P>(false).await;
}

async fn place_refused_late<P: Proto>() {
    place_answered_late::<P>(true).await;
}

/// The same for `fill_bucket`: the client fills the bucket itself before the server does.
async fn fill_bucket_answered_late<P: Proto>(refuse: bool) {
    let mut ext = Ext::new(move |bot| async move {
        bot.wait_ticks(3).await;
        let r = bot.fill_bucket(BlockPos::new(8, 63, 10)).await;
        let held = bot.held_item().await?.expect("held");
        let name = ghast_ext::item_name(bot.version(), held.id());
        if refuse {
            assert_eq!((r, name), (Err(Error::CannotUse), "bucket"));
        } else {
            assert_eq!((r, name), (Ok(()), "water_bucket"));
        }
        Ok(())
    });
    let mut setup = Setup::flat()
        .block([8, 63, 10], "water")
        .item(36, "bucket", 1);
    setup.refuse = refuse;
    setup.lag = std::time::Duration::from_millis(400);
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    assert_eq!(log.uses, 1, "{:?}", log.packets);
}

async fn fill_bucket_accepted_late<P: Proto>() {
    fill_bucket_answered_late::<P>(false).await;
}

async fn fill_bucket_refused_late<P: Proto>() {
    fill_bucket_answered_late::<P>(true).await;
}

/// Polls `fut` like an executor that is `gap` ticks behind: every time it waits, its next step
/// comes that much later, whatever woke it. It sees none of the ticks between.
async fn behind<F: Future>(bot: &ghast_ext::Bot, gap: u64, fut: F) -> F::Output {
    use std::task::Poll;
    let mut fut = std::pin::pin!(fut);
    let mut wait = bot.wait_ticks(0);
    std::future::poll_fn(|cx| {
        while std::pin::Pin::new(&mut wait).poll(cx).is_ready() {
            if let Poll::Ready(v) = fut.as_mut().poll(cx) {
                return Poll::Ready(v);
            }
            wait = bot.wait_ticks(gap);
        }
        Poll::Pending
    })
    .await
}

/// The server's answer to a placement comes in the tick after the click (no lag here), which a
/// task that runs late does not see.
async fn place_read_late<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(3).await;
        bot.equip("cobblestone").await?;
        for (gap, x) in [(1, 9), (2, 10), (3, 7)] {
            let against = BlockPos::new(x, 63, 10);
            let r = behind(&bot, gap, bot.place(against, Face::Up)).await;
            assert_eq!(r, Ok(()), "{gap} ticks behind");
        }
        Ok(())
    });
    let setup = Setup::flat().item(38, "cobblestone", 64);
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    assert_eq!(log.places.len(), 3, "{:?}", log.places);
}

/// The server answers a filled bucket with the inventory alone, in a tick the task does not see.
async fn fill_bucket_read_late<P: Proto>(gap: u64) {
    let mut ext = Ext::new(move |bot| async move {
        bot.wait_ticks(3).await;
        let water = BlockPos::new(8, 63, 10);
        let r = behind(&bot, gap, bot.fill_bucket(water)).await;
        assert_eq!(r, Ok(()), "{gap} ticks behind");
        Ok(())
    });
    let setup = Setup::flat()
        .block([8, 63, 10], "water")
        .item(36, "bucket", 1);
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    assert_eq!(log.uses, 1, "{:?}", log.packets);
}

async fn fill_bucket_read_a_tick_late<P: Proto>() {
    fill_bucket_read_late::<P>(1).await;
}

async fn fill_bucket_read_three_ticks_late<P: Proto>() {
    fill_bucket_read_late::<P>(3).await;
}

/// A use that starts and is cut between two reads of a late task did start.
async fn consume_interrupted_read_late<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.equip("bread").await?;
        bot.look(0.0, -90.0).await?;
        bot.chat("/hungry");
        bot.timeout(40, bot.wait_until(|ctx| ctx.health().food < 20))
            .await??;
        let other = bot.clone();
        let switch = bot.spawn(async move {
            other.wait_until(|ctx| ctx.using_item()).await?;
            other.with(|ctx| ctx.select_slot(1)).await
        });
        assert_eq!(
            behind(&bot, 4, bot.consume()).await,
            Err(Error::UseInterrupted)
        );
        switch.await?
    });
    let setup = Setup::flat().item(36, "bread", 5);
    fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
}

/// A mine that puts the same block back at once: the block was broken, and is dug once. A left
/// button held on another block before is no break of this one.
async fn dig_a_block_that_comes_back<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        for (gap, z) in [(0, 10), (3, 6)] {
            let pos = BlockPos::new(8, 64, z);
            let dig = bot.timeout(200, bot.dig(pos));
            let r = if gap == 0 {
                dig.await
            } else {
                behind(&bot, gap, dig).await
            };
            assert_eq!(r, Ok(Ok(())), "{gap} ticks behind");
            bot.wait_ticks(5).await;
            assert_eq!(bot.block_at(pos).await?.unwrap().name(), "dirt");
        }
        // the button is down on a block that breaks while the dig of the next one turns to it
        let other = BlockPos::new(10, 64, 8);
        bot.look_at_block(other, None).await?;
        bot.with(|ctx| {
            ctx.set_buttons(ghast_client::Buttons {
                left: true,
                right: false,
            });
        })
        .await?;
        bot.timeout(
            200,
            bot.wait_until(|ctx| ctx.mining().is_some_and(|m| m.1 > 0.9)),
        )
        .await??;
        let last = BlockPos::new(8, 64, 11);
        bot.dig(last).await?;
        assert!(bot.block_at(last).await?.unwrap().is_air());
        Ok(())
    });
    let mut setup = Setup::flat()
        .block([8, 64, 10], "dirt")
        .block([8, 64, 6], "dirt")
        .block([10, 64, 8], "dirt")
        .block([8, 64, 11], "dirt");
    setup.dig_leaves = vec![([8, 64, 10], "dirt"), ([8, 64, 6], "dirt")];
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    for z in [10, 6] {
        let n = log.digs.iter().filter(|d| d.0 == 2 && d.1.z == z).count();
        assert_eq!(n, 1, "{:?}", log.digs);
    }
}

/// `right_click` in a row: every call returns once its own click is out, so what follows does
/// not change what the clicks do.
async fn right_clicks_in_a_row<P: Proto>() {
    use ghast_client::hands::PressOutcome;
    let mut ext = Ext::new(|bot| async move {
        bot.wait_ticks(3).await;
        bot.look(0.0, -90.0).await?;
        bot.chat("/mark clicks");
        for _ in 0..3 {
            assert!(matches!(bot.right_click().await?, PressOutcome::Item));
        }
        bot.chat("/mark after");
        bot.wait_ticks(8).await;
        Ok(())
    });
    let setup = Setup::flat().item(36, "stick", 1);
    let (_, log) = fake::run::<P>(setup, &mut ext, 30).await;
    ok(&ext);
    let clicks = after_mark(&log, "/mark clicks");
    assert_eq!(uses(&clicks), 3, "{clicks:?}");
    let after = after_mark(&log, "/mark after");
    assert_eq!(uses(&after), 0, "{after:?}");
}

macro_rules! version {
    ($m:ident, $feature:literal, $p:ty) => {
        #[cfg(feature = $feature)]
        mod $m {
            type P = $p;

            #[tokio::test]
            async fn look() {
                super::look::<P>().await;
            }
            #[tokio::test]
            async fn chat_and_commands() {
                super::chat_and_commands::<P>().await;
            }
            #[tokio::test]
            async fn dig() {
                super::dig::<P>().await;
            }
            #[tokio::test]
            async fn place_and_equip() {
                super::place_and_equip::<P>().await;
            }
            #[tokio::test]
            async fn place_merging_in_place() {
                super::place_merging_in_place::<P>().await;
            }
            #[tokio::test]
            async fn inventory_swap_and_toss() {
                super::inventory_swap_and_toss::<P>().await;
            }
            #[tokio::test]
            async fn containers() {
                super::containers::<P>().await;
            }
            #[tokio::test]
            async fn transfer_past_a_stack_without_room() {
                super::transfer_past_a_stack_without_room::<P>().await;
            }
            #[tokio::test]
            async fn deposit_into_a_menu_without_room() {
                super::deposit_into_a_menu_without_room::<P>().await;
            }
            #[tokio::test]
            async fn deposit_past_an_item_the_menu_refuses() {
                super::deposit_past_an_item_the_menu_refuses::<P>().await;
            }
            #[tokio::test]
            async fn find_and_walk() {
                super::find_and_walk::<P>().await;
            }
            #[tokio::test]
            async fn pickup_event() {
                super::pickup_event::<P>().await;
            }
            #[tokio::test]
            async fn spawn_event_right_after_subscribing() {
                super::spawn_event_right_after_subscribing::<P>().await;
            }
            #[tokio::test]
            async fn raw_packets_reach_the_tasks() {
                super::raw_packets_reach_the_tasks::<P>().await;
            }
            #[tokio::test]
            async fn attack_until_dead() {
                super::attack_until_dead::<P>().await;
            }
            #[tokio::test]
            async fn interact_mount_and_dismount() {
                super::interact_mount_and_dismount::<P>().await;
            }
            #[tokio::test]
            async fn cooldown() {
                super::cooldown::<P>().await;
            }
            #[tokio::test]
            async fn swing_event() {
                super::swing_event::<P>().await;
            }
            #[tokio::test]
            async fn fishing_cast_and_reel() {
                super::fishing_cast_and_reel::<P>().await;
            }
            #[tokio::test]
            async fn hands() {
                super::hands::<P>().await;
            }
            #[tokio::test]
            async fn tab_complete_and_title() {
                super::tab_complete_and_title::<P>().await;
            }
            #[tokio::test]
            async fn executor_ticks_timeouts_and_tasks() {
                super::executor_ticks_timeouts_and_tasks::<P>().await;
            }
            #[tokio::test]
            async fn teleports_interrupt_running_helpers() {
                super::teleports_interrupt_running_helpers::<P>().await;
            }
            #[cfg(feature = "pathfinder")]
            #[tokio::test]
            async fn goto_walks_a_planned_path_around_a_wall() {
                super::goto_walks_a_planned_path_around_a_wall::<P>().await;
            }
            #[cfg(feature = "pathfinder")]
            #[tokio::test]
            async fn goto_fails_on_a_respawn_or_death() {
                super::goto_fails_on_a_respawn_or_death::<P>().await;
            }
            #[cfg(feature = "pathfinder")]
            #[tokio::test]
            async fn planning_over_several_ticks_holds_still() {
                super::planning_over_several_ticks_holds_still::<P>().await;
            }
            #[tokio::test]
            async fn mount_boost_and_dismount_a_pig() {
                super::mount_boost_and_dismount_a_pig::<P>().await;
            }
            #[tokio::test]
            async fn mount_refuses_far_and_unrideable_entities() {
                super::mount_refuses_far_and_unrideable_entities::<P>().await;
            }
            #[tokio::test]
            async fn consume() {
                super::consume::<P>().await;
            }
            #[tokio::test]
            async fn consume_interrupted() {
                super::consume_interrupted::<P>().await;
            }
            #[tokio::test]
            async fn consume_read_a_tick_late() {
                super::consume_read_a_tick_late::<P>().await;
            }
            #[tokio::test]
            async fn item_use_clicks() {
                super::item_use_clicks::<P>().await;
            }
            #[tokio::test]
            async fn inventory_clicks_and_tools() {
                super::inventory_clicks_and_tools::<P>().await;
            }
            #[tokio::test]
            async fn entities_and_throws() {
                super::entities_and_throws::<P>().await;
            }
            #[tokio::test]
            async fn respawn_and_disconnect() {
                super::respawn_and_disconnect::<P>().await;
            }
            #[tokio::test]
            async fn auto_respawn() {
                super::auto_respawn::<P>().await;
            }
            #[tokio::test]
            async fn sign_editor() {
                super::sign_editor::<P>().await;
            }
            #[tokio::test]
            async fn edit_book() {
                super::edit_book::<P>().await;
            }
            #[tokio::test]
            async fn sleep_and_leave_bed() {
                super::sleep_and_leave_bed::<P>().await;
            }
            #[tokio::test]
            async fn bite_and_fish() {
                super::bite_and_fish::<P>().await;
            }
            #[tokio::test]
            async fn dash() {
                super::dash::<P>().await;
            }
            #[tokio::test]
            async fn drop_held_and_right_click() {
                super::drop_held_and_right_click::<P>().await;
            }
            #[tokio::test]
            async fn fill_bucket() {
                super::fill_bucket::<P>().await;
            }
            #[tokio::test]
            async fn move_and_put_items() {
                super::move_and_put_items::<P>().await;
            }
            #[tokio::test]
            async fn dig_from_inventory() {
                super::dig_from_inventory::<P>().await;
            }
            #[tokio::test]
            async fn dead_at_login() {
                super::dead_at_login::<P>().await;
            }
            #[tokio::test]
            async fn server_time() {
                super::server_time::<P>().await;
            }
            #[tokio::test]
            async fn server_ticks_across_worlds() {
                super::server_ticks_across_worlds::<P>().await;
            }
            #[tokio::test]
            async fn border() {
                super::border::<P>().await;
            }
            #[tokio::test]
            async fn window_helpers_read_a_tick_late() {
                super::window_helpers_read_a_tick_late::<P>().await;
            }
            #[tokio::test]
            async fn consume_twice() {
                super::consume_twice::<P>().await;
            }
            #[tokio::test]
            async fn container_contents_come_late() {
                super::container_contents_come_late::<P>().await;
            }
            #[tokio::test]
            async fn move_items_into_a_slot_that_refuses() {
                super::move_items_into_a_slot_that_refuses::<P>().await;
            }
            #[tokio::test]
            async fn teleport_kinds() {
                super::teleport_kinds::<P>(false).await;
            }
            #[tokio::test]
            async fn teleport_kinds_with_history() {
                super::teleport_kinds::<P>(true).await;
            }
            #[tokio::test]
            async fn click_settle_ticks() {
                super::click_settle_ticks::<P>().await;
            }
            #[tokio::test]
            async fn follow_straight_a_walking_mob() {
                super::follow_straight_a_walking_mob::<P>().await;
            }
            #[cfg(feature = "pathfinder")]
            #[tokio::test]
            async fn follow_path_around_a_wall() {
                super::follow_path_around_a_wall::<P>().await;
            }
            #[tokio::test]
            async fn find_blocks_over_the_build_height() {
                super::find_blocks_over_the_build_height::<P>().await;
            }
            #[tokio::test]
            async fn dig_ore_that_lights_up() {
                super::dig_ore_that_lights_up::<P>().await;
            }
            #[tokio::test]
            async fn dig_in_adventure_mode() {
                super::dig_in_adventure_mode::<P>().await;
            }
            #[tokio::test]
            async fn dig_in_a_chunk_that_unloads() {
                super::dig_in_a_chunk_that_unloads::<P>().await;
            }
            #[tokio::test]
            async fn dig_a_block_that_leaves_another() {
                super::dig_a_block_that_leaves_another::<P>().await;
            }
            #[tokio::test]
            async fn mount_with_a_teleport() {
                super::mount_with_a_teleport::<P>().await;
            }
            #[tokio::test]
            async fn place_accepted_late() {
                super::place_accepted_late::<P>().await;
            }
            #[tokio::test]
            async fn place_refused_late() {
                super::place_refused_late::<P>().await;
            }
            #[tokio::test]
            async fn fill_bucket_accepted_late() {
                super::fill_bucket_accepted_late::<P>().await;
            }
            #[tokio::test]
            async fn fill_bucket_refused_late() {
                super::fill_bucket_refused_late::<P>().await;
            }
            #[cfg(feature = "pathfinder")]
            #[tokio::test]
            async fn walks_of_a_plain_task() {
                super::walks_of_a_plain_task::<P>().await;
            }
            #[cfg(feature = "pathfinder")]
            #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
            async fn walks_of_a_plain_task_on_another_thread() {
                super::walks_of_a_plain_task::<P>().await;
            }
            #[cfg(feature = "pathfinder")]
            #[tokio::test]
            async fn session_end_ends_a_plain_tasks_walk() {
                super::session_end_ends_a_plain_tasks_walk::<P>().await;
            }
            #[tokio::test]
            async fn ride_jump_of_a_plain_task() {
                super::ride_jump_of_a_plain_task::<P>().await;
            }
            #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
            async fn ride_jump_of_a_plain_task_on_another_thread() {
                super::ride_jump_of_a_plain_task::<P>().await;
            }
            #[cfg(feature = "pathfinder")]
            #[tokio::test]
            async fn consume_on_the_way_over_a_gap() {
                super::consume_on_the_way_over_a_gap::<P>().await;
            }
            #[tokio::test]
            async fn place_read_late() {
                super::place_read_late::<P>().await;
            }
            #[tokio::test]
            async fn fill_bucket_read_a_tick_late() {
                super::fill_bucket_read_a_tick_late::<P>().await;
            }
            #[tokio::test]
            async fn fill_bucket_read_three_ticks_late() {
                super::fill_bucket_read_three_ticks_late::<P>().await;
            }
            #[tokio::test]
            async fn consume_interrupted_read_late() {
                super::consume_interrupted_read_late::<P>().await;
            }
            #[tokio::test]
            async fn dig_a_block_that_comes_back() {
                super::dig_a_block_that_comes_back::<P>().await;
            }
            #[tokio::test]
            async fn right_clicks_in_a_row() {
                super::right_clicks_in_a_row::<P>().await;
            }
        }
    };
}

version!(v1_8, "v1_8", crate::fake::legacy::P18);
version!(v1_12_2, "v1_12_2", crate::fake::legacy::P112);
version!(v1_16_5, "v1_16_5", crate::fake::legacy::P116);
version!(v26_1, "v26_1", crate::fake::modern::P261);
version!(v26_2, "v26_2", crate::fake::modern::P262);
version!(v26_3, "v26_3", crate::fake::modern::P263);
version!(v26_4, "v26_4", crate::fake::modern::P264);
