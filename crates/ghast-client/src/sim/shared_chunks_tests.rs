//! `Client::shared_chunks` on 1.8.9, 1.12.2 and 1.16.5: the option reaches the world, with and
//! without a world configuration, and stays through dimension changes.

use ghast_protocol::RawPacket;
use ghast_world::{SharedChunks, WorldConfig};

use super::{Sim, SimOptions, test_chunks};

/// Two bots on one store; `there` and `back` are respawns into another dimension and back.
fn check<S: Sim>(with: fn(&SimOptions) -> S, chunk: RawPacket, there: RawPacket, back: RawPacket) {
    let cache = SharedChunks::new();
    for world in [None, Some(WorldConfig::default().with_block_entities(true))] {
        let opts = SimOptions {
            world,
            shared_chunks: Some(cache.clone()),
            ..SimOptions::default()
        };
        let mut bots = [with(&opts), with(&opts)];
        for _ in 0..2 {
            for bot in &mut bots {
                bot.world_packet(&chunk).unwrap();
                assert!(bot.is_column_loaded(0, 0));
            }
            assert_eq!(cache.sections(), 1, "one copy for both");
            for bot in &mut bots {
                bot.world_packet(&there).unwrap();
                bot.world_packet(&back).unwrap();
                assert!(!bot.is_column_loaded(0, 0));
            }
            assert_eq!(cache.sections(), 0, "freed with the last world");
        }
    }
}

#[cfg(feature = "v1_8")]
#[test]
fn v1_8_shares() {
    use ghast_protocol::v1_8::play::clientbound::Respawn;
    let [there, back] = [-1, 0].map(|dimension| {
        RawPacket::from_packet(&Respawn {
            dimension,
            difficulty: 0,
            gamemode: 0,
            level_type: "default".into(),
        })
        .unwrap()
    });
    check(super::Sim18::with, test_chunks::v1_8(0, 0), there, back);
}

#[cfg(feature = "v1_12_2")]
#[test]
fn v1_12_2_shares() {
    use ghast_protocol::v1_12_2::play::clientbound::Respawn;
    let [there, back] = [-1, 0].map(|dimension| {
        RawPacket::from_packet(&Respawn {
            dimension,
            difficulty: 0,
            gamemode: 0,
            level_type: "default".into(),
        })
        .unwrap()
    });
    check(super::Sim12::with, test_chunks::v1_12_2(0, 0), there, back);
}

#[cfg(feature = "v1_16_5")]
#[test]
fn v1_16_5_shares() {
    use ghast_protocol::nbt::RawNbt;
    use ghast_protocol::v1_16_5::play::clientbound::Respawn;
    let [there, back] = ["minecraft:the_nether", "minecraft:overworld"].map(|name| {
        RawPacket::from_packet(&Respawn {
            dimension: RawNbt::END,
            world_name: name.into(),
            hashed_seed: 0,
            gamemode: 0,
            previous_gamemode: 0,
            is_debug: false,
            is_flat: false,
            copy_metadata: false,
        })
        .unwrap()
    });
    let chunk = test_chunks::v1_16_5_ground(0, 0);
    check(super::Sim16::with, chunk, there, back);
}
