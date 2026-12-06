//! The helpers on every game version against an in-process fake server (`fake`): real login
//! (26.x: a captured vanilla login and configuration), real ticks, real packets. Each
//! scenario runs once per enabled version; `helpers.rs` covers the 1.8.9 details (tab
//! completion, titles, the executor, `goto`) once.
#![cfg(any(
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3"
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
    use ghast_client::GameVersion::{V26_1, V26_2, V26_3};
    matches!(P::GAME, V26_1 | V26_2 | V26_3)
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
            async fn inventory_swap_and_toss() {
                super::inventory_swap_and_toss::<P>().await;
            }
            #[tokio::test]
            async fn containers() {
                super::containers::<P>().await;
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
        }
    };
}

version!(v1_8, "v1_8", crate::fake::legacy::P18);
version!(v1_12_2, "v1_12_2", crate::fake::legacy::P112);
version!(v1_16_5, "v1_16_5", crate::fake::legacy::P116);
version!(v26_1, "v26_1", crate::fake::modern::P261);
version!(v26_2, "v26_2", crate::fake::modern::P262);
version!(v26_3, "v26_3", crate::fake::modern::P263);
