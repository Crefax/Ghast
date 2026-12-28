//! [`Viewer`] as a ghast-ext plugin (feature `plugin`, experimental).

use std::borrow::Cow;
use std::sync::Arc;

use ghast_client::{GameVersion, Interests, TickView};
use ghast_ext::{Bot, Error, Plugin};

use crate::Viewer;

/// The viewer as a plugin of a [`ghast_ext::Ext`] bot: install a clone with
/// [`ghast_ext::Ext::plugin`] instead of wrapping the behaviour with [`Viewer::watch`]. It
/// feeds the viewer the same way (read-only, after each tick's movement step; the packet
/// groups and raw packets it asks for change while a page watches), takes no control, and
/// tells the page when the session ends. Other code finds it with `bot.get::<Viewer>()`.
///
/// It also shows where the bot walks with `goto` and its kin ([`Viewer::show_walks`]), unless
/// [`ViewerConfig::walks`](crate::ViewerConfig::walks) is off.
///
/// As with [`Viewer::watch`], build the client with
/// `Client::world_config(viewer.world_config())` for biomes and block entities.
///
/// ```no_run
/// use ghast_client::{Account, Client, GameVersion};
/// use ghast_ext::Ext;
/// use ghast_viewer::{Viewer, ViewerConfig};
///
/// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
/// let viewer = Viewer::new(ViewerConfig::new("Bot").port(8080));
/// println!("open http://{}/", viewer.start().await?);
/// let mut bot = Ext::new(|bot| async move {
///     bot.wait_ticks(20 * 60).await;
///     Ok(())
/// })
/// .plugin(viewer.clone());
/// let client = Client::new("127.0.0.1:25565".parse()?, GameVersion::V1_8_9, Account::offline("Bot")?)
///     .world_config(viewer.world_config());
/// client.run(&mut bot).await?;
/// # Ok(())
/// # }
/// ```
impl Plugin for Viewer {
    fn name(&self) -> &str {
        "viewer"
    }

    fn interests(&self) -> Interests {
        self.feed_interests()
    }

    fn raw_packets(&self, version: GameVersion) -> Cow<'static, [i32]> {
        Cow::Borrowed(self.feed_raw_packets(version))
    }

    /// (Over at once: a task that stays would keep an `Ext` with `WhenDone::Stay` running.)
    async fn run(self: Arc<Self>, bot: Bot) -> Result<(), Error> {
        if self.config().walks {
            self.show_walks(&bot);
        }
        Ok(())
    }

    fn after_tick(&self, view: &TickView<'_>) {
        self.feed_tick(view);
    }

    fn stop(&self, reason: &str) {
        self.feed_session_ended(reason);
    }
}
