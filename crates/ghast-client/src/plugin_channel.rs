//! Plugin channels: the custom payloads (`custom_payload`) servers, proxies and their plugins
//! exchange with a client, and the login plugin requests (1.13+) they send before the play
//! state.
//!
//! The vanilla client reads only its server brand from them and drops every other payload
//! (26.x `ClientCommonPacketListenerImpl.handleCustomPayload` reads a `DiscardedPayload`;
//! 1.8 – 1.16.5 `ClientPlayNetworkHandler.onCustomPayload` handles a few `MC|` channels); it
//! answers every login plugin request with "not understood" (`onQueryRequest` /
//! `handleCustomQuery`) and registers no channel. That stays the default: nothing on these
//! channels is read and nothing new is sent unless the client is told to.
//!
//! - **Receive**: [`Client::plugin_channels`] lists the channels to read. Only payloads on
//!   those channels are copied out (the channel name is compared on the packet body before
//!   anything is decoded); every other payload is skipped as before. They arrive as
//!   [`PluginMessage`]s in [`crate::TickEvents::plugin_messages`].
//! - **Send**: [`crate::TickContext::send_plugin_message`], written in call order with the
//!   tick's other actions.
//! - **Configuration state** (26.x): [`Client::on_configuration_payload`] answers listed
//!   payloads before play starts (no behaviour tick runs there); the same messages are queued
//!   as events for the first tick.
//! - **Login** (1.16.5, 26.x): [`Client::on_login_plugin_request`] answers login plugin
//!   requests with data ("understood") instead of "not understood".
//! - **Registration**: [`Client::register_plugin_channels`] announces the listed channels with
//!   `minecraft:register` (`REGISTER` on 1.8 – 1.12.2) the way modded and Bukkit-facing
//!   clients do, and keeps the channels the server registers
//!   ([`crate::TickContext::server_channels`]).
//!
//! Channel names: 1.8 – 1.12.2 use plain strings of at most 20 characters (`MC|Brand`,
//! `BungeeCord`); 1.13+ use namespaced ids (`minecraft:brand`, `bungeecord:main`), and a name
//! without a namespace means `minecraft:` (vanilla `Identifier` parsing).
//!
//! Answering a server's handshake channel:
//!
//! ```no_run
//! use ghast_client::{Account, Behavior, Client, GameVersion, TickContext};
//!
//! struct Handshake;
//! impl Behavior for Handshake {
//!     fn tick(&mut self, ctx: &mut TickContext<'_>) {
//!         let hellos = ctx.events().plugin_messages().iter().filter(|m| m.channel == "example:hello").count();
//!         for _ in 0..hellos {
//!             ctx.send_plugin_message("example:hello", b"ghast".to_vec()).expect("valid channel");
//!         }
//!     }
//! }
//!
//! # async fn run() -> Result<(), Box<dyn std::error::Error>> {
//! let client = Client::new("localhost:25565".parse()?, GameVersion::V26_1, Account::offline("Steve")?)
//!     .plugin_channels(["example:hello"])
//!     .register_plugin_channels(true);
//! client.run(&mut Handshake).await?;
//! # Ok(())
//! # }
//! ```

use std::fmt;
use std::sync::Arc;

use bytes::Bytes;

use crate::client::Client;
use crate::version::GameVersion;

/// The largest serverbound payload vanilla accepts (`CustomPayloadC2SPacket.read`,
/// `ServerboundCustomPayloadPacket.MAX_PAYLOAD_SIZE`): 32767 bytes on every version.
pub const MAX_SERVERBOUND_PAYLOAD: usize = 32767;

/// The largest login plugin answer a vanilla server reads (`LoginQueryResponseC2SPacket.read`,
/// 1.16.5; the same limit on 26.x): 1048576 bytes.
pub const MAX_LOGIN_ANSWER: usize = 1_048_576;

/// The longest channel name 1.8 – 1.12.2 servers read (`readString(20)`), in UTF-16 units.
pub const MAX_LEGACY_CHANNEL: usize = 20;

/// Most plugin messages kept between two behaviour ticks (and in the 26.x configuration
/// state until the first tick).
pub(crate) const MAX_PENDING_PLUGIN_MESSAGES: usize = 256;

/// The wanted payloads of the 26.x configuration state, kept for the first tick: at most
/// [`MAX_PENDING_PLUGIN_MESSAGES`], the rest counted.
#[derive(Debug, Default)]
pub(crate) struct ConfigPayloads {
    pub(crate) list: Vec<PluginMessage>,
    pub(crate) dropped: usize,
}

impl ConfigPayloads {
    /// Keeps `m`, or counts it as dropped when the list is full.
    pub(crate) fn push(&mut self, m: PluginMessage) {
        if self.list.len() < MAX_PENDING_PLUGIN_MESSAGES {
            self.list.push(m);
        } else {
            self.dropped += 1;
        }
    }
}

/// One custom payload: its channel and its bytes (everything after the channel name).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PluginMessage {
    /// The channel as on the wire (`minecraft:register`, `BungeeCord`, …).
    pub channel: String,
    /// The payload, undecoded.
    pub data: Bytes,
}

impl PluginMessage {
    /// A message on `channel`.
    pub fn new(channel: impl Into<String>, data: impl Into<Bytes>) -> Self {
        PluginMessage {
            channel: channel.into(),
            data: data.into(),
        }
    }

    /// The payload read as a channel list: the body of a `minecraft:register` /
    /// `minecraft:unregister` (`REGISTER` / `UNREGISTER`) message, names separated by NUL
    /// bytes (empty names and names that are not UTF-8 are skipped).
    pub fn channel_list(&self) -> impl Iterator<Item = &str> {
        self.data
            .split(|&b| b == 0)
            .filter(|n| !n.is_empty())
            .filter_map(|n| std::str::from_utf8(n).ok())
    }
}

/// A channel name or payload the server would refuse.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PluginError {
    /// 1.8 – 1.12.2: the name is longer than 20 characters (the server's `readString(20)`
    /// fails and it drops the connection).
    #[error("channel `{0}` is longer than 20 characters")]
    ChannelTooLong(String),
    /// 1.13+: the name is not a valid namespaced id (`[a-z0-9_.-]` namespace,
    /// `[a-z0-9_.-/]` path).
    #[error("channel `{0}` is not a valid namespaced id")]
    InvalidChannel(String),
    /// The payload is larger than the server reads ([`MAX_SERVERBOUND_PAYLOAD`] bytes).
    #[error("payload of {0} bytes is larger than 32767 bytes")]
    TooLarge(usize),
}

/// Whether `version` names channels with namespaced ids (1.13+, protocol 393).
#[inline]
fn namespaced(version: GameVersion) -> bool {
    version.protocol() >= 393
}

/// The channel name `name` as `version` writes it on the wire: 1.13+ adds the `minecraft:`
/// namespace to a bare name (vanilla `Identifier` parsing) and checks the id's characters;
/// 1.8 – 1.12.2 check the 20-character limit.
pub fn channel_name(version: GameVersion, name: &str) -> Result<String, PluginError> {
    if !namespaced(version) {
        return if name.encode_utf16().count() > MAX_LEGACY_CHANNEL {
            Err(PluginError::ChannelTooLong(name.to_owned()))
        } else {
            Ok(name.to_owned())
        };
    }
    let (namespace, path) = match name.split_once(':') {
        Some(("", path)) => ("minecraft", path),
        Some((ns, path)) => (ns, path),
        None => ("minecraft", name),
    };
    let ns_ok = namespace
        .bytes()
        .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-'));
    let path_ok = path
        .bytes()
        .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'/'));
    if ns_ok && path_ok {
        Ok(format!("{namespace}:{path}"))
    } else {
        Err(PluginError::InvalidChannel(name.to_owned()))
    }
}

/// The channel that registers channels on `version`: `minecraft:register` (1.13+) or
/// `REGISTER`.
#[must_use]
pub const fn register_channel(version: GameVersion) -> &'static str {
    if version.protocol() >= 393 {
        "minecraft:register"
    } else {
        "REGISTER"
    }
}

/// The channel that unregisters channels on `version`: `minecraft:unregister` (1.13+) or
/// `UNREGISTER`.
#[must_use]
pub const fn unregister_channel(version: GameVersion) -> &'static str {
    if version.protocol() >= 393 {
        "minecraft:unregister"
    } else {
        "UNREGISTER"
    }
}

/// The channel of the client and server brand on `version`: `minecraft:brand` (1.13+) or
/// `MC|Brand`.
#[must_use]
pub const fn brand_channel(version: GameVersion) -> &'static str {
    if version.protocol() >= 393 {
        "minecraft:brand"
    } else {
        "MC|Brand"
    }
}

/// The body of a register / unregister message: the names separated by NUL bytes.
#[must_use]
pub fn encode_channel_list<'a>(names: impl IntoIterator<Item = &'a str>) -> Bytes {
    let mut out = Vec::new();
    for (i, n) in names.into_iter().enumerate() {
        if i > 0 {
            out.push(0);
        }
        out.extend_from_slice(n.as_bytes());
    }
    out.into()
}

/// The configuration-state answer closure of [`Client::on_configuration_payload`].
type ConfigResponder = dyn Fn(&PluginMessage) -> Vec<PluginMessage> + Send + Sync;
/// The login plugin request closure of [`Client::on_login_plugin_request`].
type LoginResponder = dyn Fn(&str, &[u8]) -> Option<Vec<u8>> + Send + Sync;

/// What a [`Client`] does with plugin channels (shared by its sessions).
#[derive(Clone, Default)]
pub(crate) struct Plugins {
    /// The channels to read, as on the wire.
    listen: Vec<String>,
    /// Announce `listen` and keep the server's registered channels.
    register: bool,
    config: Option<Arc<ConfigResponder>>,
    login: Option<Arc<LoginResponder>>,
}

impl fmt::Debug for Plugins {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Plugins")
            .field("listen", &self.listen)
            .field("register", &self.register)
            .field("config", &self.config.is_some())
            .field("login", &self.login.is_some())
            .finish()
    }
}

/// The channel name at the start of a `custom_payload` body (a VarInt-prefixed string) and
/// where the payload starts, read without decoding or allocating.
#[inline]
pub(crate) fn split_channel(body: &[u8]) -> Option<(&[u8], usize)> {
    let mut len = 0usize;
    for (k, &b) in body.iter().take(3).enumerate() {
        len |= usize::from(b & 0x7f) << (7 * k);
        if b & 0x80 == 0 {
            let start = k + 1;
            return body.get(start..start + len).map(|c| (c, start + len));
        }
    }
    None
}

impl Plugins {
    /// Payload packets are read in the play / configuration state at all.
    #[inline]
    pub(crate) fn reads_payloads(&self) -> bool {
        !self.listen.is_empty() || self.register
    }

    /// The channel is listed.
    #[inline]
    fn listens(&self, channel: &[u8]) -> bool {
        self.listen.iter().any(|c| c.as_bytes() == channel)
    }

    /// The channel is the server's (un)registration on `version` and registration is on.
    #[inline]
    fn registration(&self, version: GameVersion, channel: &[u8]) -> bool {
        self.register
            && (channel == register_channel(version).as_bytes()
                || channel == unregister_channel(version).as_bytes())
    }

    /// A `custom_payload` body as a message when its channel is listed or is a registration
    /// the client keeps; `None` (nothing decoded or copied) for the rest.
    pub(crate) fn wanted(&self, version: GameVersion, body: &Bytes) -> Option<PluginMessage> {
        let (channel, start) = split_channel(body)?;
        if !(self.listens(channel) || self.registration(version, channel)) {
            return None;
        }
        Some(PluginMessage {
            channel: String::from_utf8_lossy(channel).into_owned(),
            data: body.slice(start..),
        })
    }

    /// The message is on a listed channel (delivered as an event).
    pub(crate) fn delivers(&self, m: &PluginMessage) -> bool {
        self.listens(m.channel.as_bytes())
    }

    /// The configuration-state answers to a listed message (valid ones; others are dropped
    /// with a warning).
    pub(crate) fn configuration_answers(
        &self,
        version: GameVersion,
        m: &PluginMessage,
    ) -> Vec<PluginMessage> {
        let Some(f) = self.config.as_ref().filter(|_| self.delivers(m)) else {
            return Vec::new();
        };
        f(m).into_iter()
            .filter_map(|a| match checked(version, &a.channel, a.data.clone()) {
                Ok(a) => Some(a),
                Err(e) => {
                    log::warn!("configuration payload answer dropped: {e}");
                    None
                }
            })
            .collect()
    }

    /// The answer to a login plugin request: `Some(data)` "understood", `None` "not
    /// understood" (vanilla's answer, also for an answer over [`MAX_LOGIN_ANSWER`]).
    pub(crate) fn login_answer(&self, channel: &str, data: &[u8]) -> Option<Bytes> {
        let answer = self.login.as_ref()?(channel, data)?;
        if answer.len() > MAX_LOGIN_ANSWER {
            log::warn!(
                "login plugin answer on {channel} has {} bytes (over {MAX_LOGIN_ANSWER}): answered \"not understood\"",
                answer.len()
            );
            return None;
        }
        Some(answer.into())
    }

    /// The register message announcing the listed channels, when registration is on and
    /// something is listed. The register / unregister channels themselves are left out
    /// (listed only to read the server's registrations): no client registers them, and
    /// Bukkit refuses them as reserved for its own plugins (`StandardMessenger`) yet keeps
    /// them when a client announces them. The brand channel is left out too (listed only to
    /// read the server's brand): every client has it and none registers it.
    pub(crate) fn announcement(&self, version: GameVersion) -> Option<PluginMessage> {
        if !self.register {
            return None;
        }
        let (reg, unreg) = (register_channel(version), unregister_channel(version));
        let brand = brand_channel(version);
        let mut names = self
            .listen
            .iter()
            .map(String::as_str)
            .filter(|&c| c != reg && c != unreg && c != brand)
            .peekable();
        names.peek()?;
        Some(PluginMessage::new(reg, encode_channel_list(names)))
    }
}

/// `channel` and `data` checked for `version` ([`channel_name`] and the size limit).
pub(crate) fn checked(
    version: GameVersion,
    channel: &str,
    data: Bytes,
) -> Result<PluginMessage, PluginError> {
    if data.len() > MAX_SERVERBOUND_PAYLOAD {
        return Err(PluginError::TooLarge(data.len()));
    }
    Ok(PluginMessage {
        channel: channel_name(version, channel)?,
        data,
    })
}

/// Most channels kept of the server's registrations (Bukkit's limit per player); names past
/// it are ignored until some are unregistered.
pub(crate) const MAX_SERVER_CHANNELS: usize = 128;

/// The channels the server registered (`minecraft:register` / `REGISTER` minus
/// `unregister`), in the order they first came, at most [`MAX_SERVER_CHANNELS`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ServerChannels {
    pub(crate) names: Vec<String>,
    /// The same names, for lookups.
    set: std::collections::HashSet<String>,
    /// The client's own channels were announced in this session's play state.
    pub(crate) announced: bool,
}

impl ServerChannels {
    /// Applies a registration message on `version`.
    pub(crate) fn apply(&mut self, version: GameVersion, m: &PluginMessage) {
        if m.channel == register_channel(version) {
            for n in m.channel_list() {
                if self.names.len() >= MAX_SERVER_CHANNELS {
                    break;
                }
                if !self.set.contains(n) {
                    self.set.insert(n.to_owned());
                    self.names.push(n.to_owned());
                }
            }
        } else if m.channel == unregister_channel(version) {
            let mut removed = false;
            for n in m.channel_list() {
                removed |= self.set.remove(n);
                if self.set.is_empty() {
                    break;
                }
            }
            if removed {
                let set = &self.set;
                self.names.retain(|c| set.contains(c));
            }
        }
    }
}

impl Client {
    fn plugins_mut(&mut self) -> &mut Plugins {
        Arc::make_mut(self.plugins.get_or_insert_with(Arc::default))
    }

    /// Reads the payloads on these channels ([`crate::plugin_channel`]): they arrive in
    /// [`crate::TickEvents::plugin_messages`] (and, in the 26.x configuration state, at
    /// [`Client::on_configuration_payload`]). Payloads on other channels stay unread (skipped
    /// before decoding, as without this call). A name this version cannot carry is left out
    /// with a warning (see [`channel_name`]); 1.13+ names without a namespace get
    /// `minecraft:`. Replaces an earlier list; default: none.
    #[must_use]
    pub fn plugin_channels<I, S>(mut self, channels: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let version = self.version();
        let listen = channels
            .into_iter()
            .filter_map(|c| match channel_name(version, c.as_ref()) {
                Ok(c) => Some(c),
                Err(e) => {
                    log::warn!("plugin channel left out: {e}");
                    None
                }
            })
            .collect();
        self.plugins_mut().listen = listen;
        self
    }

    /// Announces the channels of [`Client::plugin_channels`] to the server with a
    /// `minecraft:register` message (`REGISTER` on 1.8 – 1.12.2) after the first join game
    /// (26.x: also at the start of the first configuration state, after the client
    /// information), once per session each, as modded and Bukkit-facing
    /// clients do, and keeps the channels the server registers and unregisters
    /// ([`crate::TickContext::server_channels`]). A listed register / unregister or brand
    /// channel is read but not announced. Vanilla registers nothing. Default: off.
    #[must_use]
    pub fn register_plugin_channels(mut self, on: bool) -> Self {
        self.plugins_mut().register = on;
        self
    }

    /// Answers payloads on the listed channels ([`Client::plugin_channels`]) in the 26.x
    /// configuration state, where no behaviour tick runs yet: `f` gets each message and
    /// returns the messages to send at once (none: no answer). Answers whose channel or size
    /// the server would refuse are dropped with a warning. The messages are also queued as
    /// events for the first tick. Not called on 1.8 – 1.16.5 (no configuration state).
    #[must_use]
    pub fn on_configuration_payload<F>(mut self, f: F) -> Self
    where
        F: Fn(&PluginMessage) -> Vec<PluginMessage> + Send + Sync + 'static,
    {
        self.plugins_mut().config = Some(Arc::new(f));
        self
    }

    /// Answers login plugin requests (1.13+: 1.16.5 and 26.x; `login_plugin_request` /
    /// `custom_query`): `f` gets the channel and the request's data and returns
    /// `Some(answer)` ("understood", with the answer as data) or `None` (vanilla's "not
    /// understood", also the answer without this call). Answers over [`MAX_LOGIN_ANSWER`]
    /// bytes are sent as "not understood".
    #[must_use]
    pub fn on_login_plugin_request<F>(mut self, f: F) -> Self
    where
        F: Fn(&str, &[u8]) -> Option<Vec<u8>> + Send + Sync + 'static,
    {
        self.plugins_mut().login = Some(Arc::new(f));
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_names_follow_the_version() {
        let legacy = GameVersion::V1_8_9;
        assert_eq!(channel_name(legacy, "BungeeCord").unwrap(), "BungeeCord");
        assert_eq!(channel_name(legacy, "MC|Brand").unwrap(), "MC|Brand");
        assert!(matches!(
            channel_name(legacy, "abcdefghijklmnopqrstu"),
            Err(PluginError::ChannelTooLong(_))
        ));
        let modern = GameVersion::V26_1;
        assert_eq!(
            channel_name(modern, "register").unwrap(),
            "minecraft:register"
        );
        assert_eq!(channel_name(modern, ":brand").unwrap(), "minecraft:brand");
        assert_eq!(
            channel_name(modern, "bungeecord:main").unwrap(),
            "bungeecord:main"
        );
        assert_eq!(channel_name(modern, "a.b-c:d/e_f").unwrap(), "a.b-c:d/e_f");
        for bad in ["BungeeCord", "a:b:c", "ns:Path", "ns/x:y", "a b"] {
            assert!(
                matches!(
                    channel_name(modern, bad),
                    Err(PluginError::InvalidChannel(_))
                ),
                "{bad}"
            );
        }
        assert_eq!(register_channel(legacy), "REGISTER");
        assert_eq!(register_channel(GameVersion::V1_16_5), "minecraft:register");
        assert_eq!(unregister_channel(GameVersion::V1_12_2), "UNREGISTER");
    }

    #[test]
    fn channel_lists_are_nul_separated() {
        assert_eq!(&encode_channel_list(["a:b", "c:d"])[..], b"a:b\0c:d");
        assert_eq!(&encode_channel_list(["x"])[..], b"x");
        assert!(encode_channel_list([]).is_empty());
        // Bukkit writes a NUL after every name; both forms read the same.
        let m = PluginMessage::new("REGISTER", &b"one\0two\0\0three\0"[..]);
        assert_eq!(
            m.channel_list().collect::<Vec<_>>(),
            ["one", "two", "three"]
        );
        let mut s = ServerChannels::default();
        s.apply(GameVersion::V1_8_9, &m);
        s.apply(
            GameVersion::V1_8_9,
            &PluginMessage::new("REGISTER", &b"two\0four"[..]),
        );
        s.apply(
            GameVersion::V1_8_9,
            &PluginMessage::new("UNREGISTER", &b"one"[..]),
        );
        assert_eq!(s.names, ["two", "three", "four"]);
    }

    /// A server that registers channels without end: the list stops at 128 names (later
    /// ones ignored), an unregistration frees room, and a huge payload costs one pass.
    #[test]
    fn server_channels_are_capped() {
        let v = GameVersion::V26_1;
        let names: Vec<String> = (0..100_000).map(|i| format!("p:c{i}")).collect();
        let big = encode_channel_list(names.iter().map(String::as_str));
        let mut s = ServerChannels::default();
        for _ in 0..3 {
            s.apply(v, &PluginMessage::new("minecraft:register", big.clone()));
        }
        assert_eq!(s.names.len(), MAX_SERVER_CHANNELS);
        assert_eq!(s.names[..], names[..MAX_SERVER_CHANNELS]);
        s.apply(
            v,
            &PluginMessage::new("minecraft:unregister", &b"p:c0\0p:c5\0nope"[..]),
        );
        assert_eq!(s.names.len(), MAX_SERVER_CHANNELS - 2);
        s.apply(
            v,
            &PluginMessage::new("minecraft:register", &b"late:a\0late:b\0late:c"[..]),
        );
        assert_eq!(s.names.len(), MAX_SERVER_CHANNELS);
        assert_eq!(s.names[MAX_SERVER_CHANNELS - 2..], ["late:a", "late:b"]);
        assert_eq!(s.set.len(), s.names.len());
        // The same on 1.8 (`REGISTER`).
        let mut s = ServerChannels::default();
        s.apply(GameVersion::V1_8_9, &PluginMessage::new("REGISTER", big));
        assert_eq!(s.names.len(), MAX_SERVER_CHANNELS);
    }

    /// The configuration state keeps 256 payloads for the first tick and counts the rest.
    #[test]
    fn configuration_payloads_are_capped() {
        let mut q = ConfigPayloads::default();
        for i in 0..1000u32 {
            q.push(PluginMessage::new("a:b", i.to_be_bytes().to_vec()));
        }
        assert_eq!(q.list.len(), MAX_PENDING_PLUGIN_MESSAGES);
        assert_eq!(q.dropped, 1000 - MAX_PENDING_PLUGIN_MESSAGES);
        assert_eq!(&q.list[255].data[..], &255u32.to_be_bytes());
    }

    #[test]
    fn only_listed_channels_are_copied() {
        let p = Plugins {
            listen: vec!["a:b".to_owned()],
            ..Plugins::default()
        };
        let body = |ch: &str, data: &[u8]| {
            let mut v = vec![u8::try_from(ch.len()).unwrap()];
            v.extend_from_slice(ch.as_bytes());
            v.extend_from_slice(data);
            Bytes::from(v)
        };
        let m = p.wanted(GameVersion::V26_1, &body("a:b", b"xyz")).unwrap();
        assert_eq!(m.channel, "a:b");
        assert_eq!(&m.data[..], b"xyz");
        assert!(p.wanted(GameVersion::V26_1, &body("a:c", b"xyz")).is_none());
        assert!(
            p.wanted(GameVersion::V26_1, &body("minecraft:register", b"q"))
                .is_none()
        );
        let r = Plugins {
            register: true,
            ..p.clone()
        };
        assert!(
            r.wanted(GameVersion::V26_1, &body("minecraft:register", b"q"))
                .is_some()
        );
        assert!(!r.delivers(&PluginMessage::new("minecraft:register", Bytes::new())));
        assert!(
            p.wanted(GameVersion::V26_1, &Bytes::from_static(&[0x80]))
                .is_none()
        );
        assert!(
            p.wanted(GameVersion::V26_1, &Bytes::from_static(&[5, b'a']))
                .is_none()
        );
        assert_eq!(
            r.announcement(GameVersion::V1_8_9).unwrap(),
            PluginMessage::new("REGISTER", &b"a:b"[..])
        );
        assert!(p.announcement(GameVersion::V1_8_9).is_none());
        // The registration channels are read when listed but never announced.
        let reg = Plugins {
            listen: vec![
                "minecraft:register".into(),
                "a:b".into(),
                "minecraft:unregister".into(),
                "minecraft:brand".into(),
            ],
            register: true,
            ..Plugins::default()
        };
        assert_eq!(
            reg.announcement(GameVersion::V26_1).unwrap(),
            PluginMessage::new("minecraft:register", &b"a:b"[..])
        );
        let only = Plugins {
            listen: vec!["REGISTER".into(), "UNREGISTER".into(), "MC|Brand".into()],
            register: true,
            ..Plugins::default()
        };
        assert!(only.announcement(GameVersion::V1_8_9).is_none());
    }

    /// Without plugin channels the payload packets stay out of the play filter: they are
    /// skipped before decoding as before (the client adds the id only when something is
    /// listed or registration is on).
    #[test]
    fn payloads_stay_out_of_the_default_filter() {
        use crate::interest::Interests;
        use crate::version::ClientVersion;
        #[allow(dead_code)]
        fn check<V: ClientVersion>() {
            assert!(!V::play_filter(Interests::NONE).contains(V::PLAY_PAYLOAD_ID));
            assert!(!V::play_filter(Interests::CHAT).contains(V::PLAY_PAYLOAD_ID));
        }
        #[cfg(feature = "v1_8")]
        check::<crate::version::V1_8>();
        #[cfg(feature = "v1_12_2")]
        check::<crate::version::V1_12_2>();
        #[cfg(feature = "v1_16_5")]
        check::<crate::version::V1_16_5>();
        #[cfg(feature = "v26_1")]
        check::<crate::version::V26_1>();
        #[cfg(feature = "v26_4")]
        check::<crate::version::V26_4>();
    }

    #[test]
    fn sends_are_checked() {
        let big = Bytes::from(vec![0u8; MAX_SERVERBOUND_PAYLOAD + 1]);
        assert_eq!(
            checked(GameVersion::V1_16_5, "a:b", big),
            Err(PluginError::TooLarge(MAX_SERVERBOUND_PAYLOAD + 1))
        );
        let ok = Bytes::from(vec![0u8; MAX_SERVERBOUND_PAYLOAD]);
        assert_eq!(
            checked(GameVersion::V1_16_5, "b", ok).unwrap().channel,
            "minecraft:b"
        );
    }
}
