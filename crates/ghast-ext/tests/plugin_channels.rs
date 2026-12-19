//! `Bot::send_plugin_message` on every game version against the in-process fake server
//! (`fake`): a valid message goes out as one `custom_payload` in the tick, a channel or a
//! payload the server would refuse fails with `Error::PluginChannel` and sends nothing.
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
use ghast_client::GameVersion;
use ghast_client::plugin_channel::PluginError;
use ghast_ext::{Error, Ext};

async fn send_plugin_message<P: Proto>() {
    let mut ext = Ext::new(|bot| async move {
        bot.next_tick().await;
        bot.send_plugin_message("ex:hello", b"hi".to_vec()).await?;
        // Over 20 characters (1.8 – 1.12.2) and not a namespaced id (1.13+).
        let bad = bot
            .send_plugin_message("Not Valid On Any Version", Vec::new())
            .await;
        assert!(
            matches!(
                bad,
                Err(Error::PluginChannel(
                    PluginError::InvalidChannel(_) | PluginError::ChannelTooLong(_)
                ))
            ),
            "{bad:?}"
        );
        let big = vec![0u8; ghast_client::plugin_channel::MAX_SERVERBOUND_PAYLOAD + 1];
        let big = bot.send_plugin_message("ex:hello", big).await;
        assert!(
            matches!(big, Err(Error::PluginChannel(PluginError::TooLarge(_)))),
            "{big:?}"
        );
        bot.wait_ticks(2).await;
        Ok(())
    });
    let (_, log) = fake::run::<P>(Setup::flat(), &mut ext, 30).await;
    assert!(matches!(ext.result(), Some(Ok(()))), "{:?}", ext.result());
    let payloads = log
        .packets
        .iter()
        .filter(|n| **n == "custom_payload")
        .count();
    // 1.8 – 1.16.5 send their brand in play too; 26.x in the configuration state.
    let brand = usize::from(!matches!(
        P::GAME,
        GameVersion::V26_1 | GameVersion::V26_2 | GameVersion::V26_3 | GameVersion::V26_4
    ));
    assert_eq!(payloads, brand + 1, "{:?}", log.packets);
}

macro_rules! version {
    ($m:ident, $feature:literal, $p:ty) => {
        #[cfg(feature = $feature)]
        mod $m {
            #[tokio::test]
            async fn send_plugin_message() {
                super::send_plugin_message::<$p>().await;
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
