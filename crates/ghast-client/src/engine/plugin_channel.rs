//! The engine's share of the plugin channels ([`crate::plugin_channel`]): received payloads as tick
//! events, the server's registered channels, and the behaviour's sends.

use super::*;
use crate::plugin_channel::{PluginError, PluginMessage, Plugins, ServerChannels};

impl<S: Sim> Engine<S> {
    /// A payload the client's [`Plugins`] wanted (`Plugins::wanted`): a registration updates
    /// the server's channels, a listed channel becomes an event (at most 256 between two
    /// behaviour ticks; later ones are counted as dropped).
    pub(crate) fn plugin_inbound(&mut self, plugins: &Plugins, m: PluginMessage) {
        let c = &mut self.core;
        let version = c.opts.caps.version;
        if m.channel == crate::plugin_channel::register_channel(version)
            || m.channel == crate::plugin_channel::unregister_channel(version)
        {
            c.server_channels
                .get_or_insert_with(Box::default)
                .apply(version, &m);
        }
        if plugins.delivers(&m) {
            let more = c.pending.more();
            if more.plugin.len() < crate::plugin_channel::MAX_PENDING_PLUGIN_MESSAGES {
                more.plugin.push(m);
            } else {
                more.plugin_dropped += 1;
            }
        }
    }

    /// The payloads kept in the configuration state, for the first tick (those dropped there
    /// count in [`TickEvents::plugin_messages_dropped`]).
    pub(crate) fn plugin_configuration(
        &mut self,
        plugins: &Plugins,
        payloads: crate::plugin_channel::ConfigPayloads,
    ) {
        for m in payloads.list {
            self.plugin_inbound(plugins, m);
        }
        if payloads.dropped > 0 {
            self.core.pending.more().plugin_dropped += payloads.dropped;
        }
    }

    /// The first join game of the session: the register message announcing the listed
    /// channels, once ([`crate::Client::register_plugin_channels`]).
    pub(crate) fn plugin_joined(&mut self, plugins: &Plugins) {
        let c = &mut self.core;
        let state = c.server_channels.get_or_insert_with(Box::default);
        if state.announced {
            return;
        }
        state.announced = true;
        if let Some(m) = plugins.announcement(c.opts.caps.version) {
            c.out.push(Outbound::PluginMessage(m));
        }
    }
}

impl TickEvents {
    /// Payloads on the channels of [`crate::Client::plugin_channels`], in arrival order (at
    /// most 256 between two behaviour ticks; the first tick also gets those of the 26.x
    /// configuration state). See [`crate::plugin_channel`].
    #[must_use]
    pub fn plugin_messages(&self) -> &[PluginMessage] {
        &self.more.plugin
    }

    /// Plugin messages dropped because more than 256 piled up between two behaviour ticks.
    #[must_use]
    pub fn plugin_messages_dropped(&self) -> usize {
        self.more.plugin_dropped
    }
}

impl TickContext<'_> {
    /// Sends a plugin message (`custom_payload`) on `channel`, written in call order with the
    /// tick's other actions, before this tick's movement packet. The channel is checked and
    /// written as the server reads it ([`crate::plugin_channel::channel_name`]: 1.13+ adds
    /// `minecraft:` to a bare name); a channel or a payload the server would refuse (over
    /// 32767 bytes) is not sent. The client does not look at the payload: one that registers
    /// channels or changes state the server tracks is the caller's business.
    pub fn send_plugin_message(
        &mut self,
        channel: &str,
        data: impl Into<bytes::Bytes>,
    ) -> Result<(), PluginError> {
        let m = crate::plugin_channel::checked(self.version(), channel, data.into())?;
        self.core.out.push(Outbound::PluginMessage(m));
        Ok(())
    }

    /// The channels the server registered (`minecraft:register` / `REGISTER`, minus the ones it
    /// unregistered), in the order they first came, at most 128 (Bukkit's limit; later names
    /// are ignored until some are unregistered); empty unless
    /// [`crate::Client::register_plugin_channels`] is on.
    #[must_use]
    pub fn server_channels(&self) -> &[String] {
        self.core
            .server_channels
            .as_deref()
            .map_or(&[], |s: &ServerChannels| s.names.as_slice())
    }
}
