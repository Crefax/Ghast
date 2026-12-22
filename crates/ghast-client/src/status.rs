//! Server list ping: the status a server shows in the multiplayer screen, without logging in.
//!
//! [`status`] opens a connection through a [`Connector`] (so the same SOCKS5 proxy, remote DNS
//! and [`Timeouts`](crate::connect::Timeouts) as a session apply), sends the handshake with
//! next state 1 (status) and the status request, reads the JSON answer, then measures the
//! latency with a ping / pong. The exchange is the same in every protocol version from 1.7 on,
//! so it works without any version feature and against servers of versions this library cannot
//! join.
//!
//! What a real client does (26.x `ServerStatusPinger.pingServer`): handshake + status request
//! in one go, the status response, then `ServerboundPingRequestPacket` with the current time;
//! the latency is the time until the pong, and the client closes the connection. A server
//! that closes the connection after the status response is still a success there (the status
//! is shown, the latency stays unknown); [`ServerStatus::latency`] is `None` in that case.
//!
//! Like the session's connect, the server's `_minecraft._tcp` SRV record is followed through the
//! connector ([`Connector::connect_server`]: direct routes by default, proxied routes only when
//! the connector opted in). The handshake then carries what the real client of
//! [`StatusOptions::protocol`]'s version sends: the record's target up to 1.16.5, the typed
//! address from 1.17 to 26.3, and the record's target with the `_o` property from 26.4 on (see
//! [`ghast_auth::connect`]'s "SRV records" section).
//!
//! # Which version to join with
//!
//! [`ServerStatus::game_version`] maps the answered protocol number to a [`GameVersion`]. What
//! the number means depends on what answers:
//!
//! - A vanilla (or Paper, Spigot, …) server answers with its own protocol number, whatever the
//!   handshake carried. That number is the version to join with.
//! - A proxy (Velocity, BungeeCord) or a server with ViaVersion supports a *range* of versions
//!   and answers with the pinging client's number if it is in that range, otherwise with one of
//!   its own (often its newest). The status does not tell the range. When the answer equals the
//!   number that was sent ([`ServerStatus::echoes_request`]), the server only said "this one
//!   works", not that it is its native version; when it differs, the sent number is most likely
//!   outside the range.
//!
//! So the honest procedure is: ping with the version you would like to use
//! ([`StatusOptions::protocol`]); if the answer echoes it, join with it; otherwise use
//! [`ServerStatus::game_version`] if it is `Some` and [enabled](GameVersion::enabled), and
//! treat `None` as "not a version this library speaks" (custom texts such as a maintenance
//! notice often come with protocol `-1`). A proxy may still refuse a version at login that
//! the status accepted; only a login proves it.
//!
//! ```no_run
//! use ghast_client::connect::{Connector, TargetAddr};
//! use ghast_client::status;
//!
//! # async fn run() -> Result<(), Box<dyn std::error::Error>> {
//! let address: TargetAddr = "localhost:25565".parse()?;
//! let s = status::status(&address, &Connector::new()).await?;
//! println!("{} ({:?}), {:?}", s.description, s.version_name, s.latency);
//! if let Some(players) = &s.players {
//!     println!("{} / {} players", players.online, players.max);
//! }
//! println!("join with: {:?}", s.game_version());
//! # Ok(())
//! # }
//! ```

use std::fmt;
use std::time::Duration;

use bytes::{BufMut, BytesMut};
use ghast_auth::connect::{ConnectError, Connector, TargetAddr};
use ghast_protocol::{
    DecodeError, EncodeError, FrameError, FramedReader, FramedWriter, McWrite, RawPacket, Reader,
    chat,
};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::time::Instant;
use uuid::Uuid;

use crate::GameVersion;

/// The default overall time limit of [`status`]: connecting (the connector's own time-outs
/// still apply to each step) plus the whole exchange.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

/// Handshake intent "status" (`ClientIntent.STATUS`).
const INTENT_STATUS: i32 = 1;
/// Status state packet ids, the same in every version since 1.7: the status request and
/// response are 0x00, ping and pong 0x01.
const ID_STATUS: i32 = 0x00;
const ID_PING: i32 = 0x01;

/// A JSON number (or a numeric string, which some proxies send) as an `i32`. A macro so the
/// JSON value type of `ghast_protocol::chat::parse` need not be named (no direct dependency).
macro_rules! int {
    ($v:expr) => {{
        let v = $v;
        if let Some(i) = v.as_i64() {
            i32::try_from(i).ok()
        } else if let Some(f) = v.as_f64() {
            (f.fract() == 0.0 && f >= f64::from(i32::MIN) && f <= f64::from(i32::MAX))
                .then_some(f as i32)
        } else {
            v.as_str().and_then(|s| s.trim().parse().ok())
        }
    }};
}

/// Options of [`status_with`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct StatusOptions {
    /// The protocol number the handshake carries. A real client sends its own; servers answer
    /// any number, but proxies use it to pick the version they report (see the
    /// [module docs](self)). Default: the newest version this library knows
    /// ([`GameVersion::ALL`]'s last entry).
    pub protocol: i32,
    /// Overall time limit, from the start of the connect to the status response (and, if
    /// [`StatusOptions::ping`] is on, the pong). Default [`DEFAULT_TIMEOUT`]. When it runs out
    /// after the status response arrived, the status is returned without a latency.
    pub timeout: Duration,
    /// Measure the latency with a ping / pong after the status response (default `true`).
    pub ping: bool,
}

impl Default for StatusOptions {
    fn default() -> Self {
        Self {
            protocol: GameVersion::ALL[GameVersion::ALL.len() - 1].protocol(),
            timeout: DEFAULT_TIMEOUT,
            ping: true,
        }
    }
}

impl StatusOptions {
    /// Sets the protocol number of the handshake.
    #[must_use]
    pub fn with_protocol(mut self, protocol: i32) -> Self {
        self.protocol = protocol;
        self
    }

    /// Sets the handshake's protocol number to `version`'s.
    #[must_use]
    pub fn with_version(self, version: GameVersion) -> Self {
        self.with_protocol(version.protocol())
    }

    /// Sets the overall time limit.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Turns the latency measurement on or off.
    #[must_use]
    pub fn with_ping(mut self, ping: bool) -> Self {
        self.ping = ping;
        self
    }
}

/// Errors from [`status`].
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StatusError {
    /// Connecting failed (proxy policy, DNS, TCP, SOCKS5).
    #[error(transparent)]
    Connect(#[from] ConnectError),
    /// The overall time limit ([`StatusOptions::timeout`]) ran out before the status response.
    #[error("server status timed out")]
    Timeout,
    /// The server closed the connection before the status response.
    #[error("the server closed the connection before answering the status request")]
    Closed,
    /// Reading or framing failed (socket error, malformed frame).
    #[error(transparent)]
    Frame(#[from] FrameError),
    /// A packet could not be encoded (a host name too long for the handshake).
    #[error(transparent)]
    Encode(#[from] EncodeError),
    /// The server sent a packet other than the status response.
    #[error("unexpected packet 0x{0:02x} in the status state")]
    UnexpectedPacket(i32),
    /// The status response's body is not a string.
    #[error("malformed status response: {0}")]
    Malformed(#[from] DecodeError),
    /// The status response is not a JSON object.
    #[error("the status response is not a JSON object")]
    InvalidJson {
        /// The text the server sent.
        json: String,
    },
}

/// One entry of [`StatusPlayers::sample`] (the names in the player count's tooltip).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SamplePlayer {
    /// The name as sent. Servers that hide their players send
    /// `Anonymous Player` with the nil UUID; some put arbitrary text lines here.
    pub name: String,
    /// The UUID, if present and well formed.
    pub id: Option<Uuid>,
}

/// The `players` object of a status.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct StatusPlayers {
    /// Players online.
    pub online: i32,
    /// Player limit.
    pub max: i32,
    /// A sample of the players online (servers send at most a dozen, often none).
    pub sample: Vec<SamplePlayer>,
}

/// What a server answered to a status request (see [`status`]).
///
/// Parsing is tolerant like the real client's (`ServerStatus.CODEC` reads every field with
/// `lenientOptionalFieldOf`): a field that is missing or of the wrong type is `None` (or empty)
/// instead of an error. Fields the library does not know (for example mod lists of modded
/// servers) are in [`ServerStatus::raw_json`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ServerStatus {
    /// `version.name`: the version text (vanilla `"1.8.9"`, `"26.1"`; proxies often send
    /// something like `"Velocity 3.4.0"` or a range, some servers a free text).
    pub version_name: Option<String>,
    /// `version.protocol`: the protocol number the server answered with (see the
    /// [module docs](self) for what it means behind a proxy).
    pub protocol: Option<i32>,
    /// `players`, if present with both `online` and `max` (as the real client requires).
    pub players: Option<StatusPlayers>,
    /// The description (MOTD) as a chat component in JSON: an object or array as sent, or a
    /// JSON string literal when the server sent a bare string; `""` when it is missing.
    pub description_json: String,
    /// The description as plain text, without legacy `§` formatting codes (like
    /// [`ChatMessage::plain`](crate::ChatMessage::plain)). [`ServerStatus::description_text`]
    /// keeps the codes.
    pub description: String,
    /// `favicon`: the raw data URL (`data:image/png;base64,…`) as sent, not validated.
    pub favicon: Option<String>,
    /// `enforcesSecureChat` (1.19.1+ servers), if present.
    pub enforces_secure_chat: Option<bool>,
    /// `preventsChatReports` (sent by some server plugins and mods), if present.
    pub prevents_chat_reports: Option<bool>,
    /// The time from the ping request to the pong, if it was measured
    /// ([`StatusOptions::ping`]) and the server answered.
    pub latency: Option<Duration>,
    /// The protocol number the handshake carried (`None` for a status built with
    /// [`ServerStatus::parse`]).
    pub requested_protocol: Option<i32>,
    /// The whole JSON text as the server sent it.
    pub raw_json: String,
}

impl ServerStatus {
    /// Parses a status response's JSON text. `Err` only when it is not a JSON object; every
    /// field is optional (see the type's docs).
    pub fn parse(json: &str) -> Result<ServerStatus, StatusError> {
        let invalid = || StatusError::InvalidJson {
            json: json.to_owned(),
        };
        // ghast-protocol's JSON parser (feature `chat-json`, always on here).
        let root = chat::parse(json).map_err(|_| invalid())?;
        let Some(obj) = root.as_object() else {
            return Err(invalid());
        };

        let version = obj.get("version").and_then(|v| v.as_object());
        let version_name = version
            .and_then(|v| v.get("name"))
            .and_then(|n| n.as_str())
            .map(str::to_owned);
        let protocol = version
            .and_then(|v| v.get("protocol"))
            .and_then(|n| int!(n));

        let players = obj
            .get("players")
            .and_then(|p| p.as_object())
            .and_then(|p| {
                let online = p.get("online").and_then(|n| int!(n))?;
                let max = p.get("max").and_then(|n| int!(n))?;
                let sample = p
                    .get("sample")
                    .and_then(|s| s.as_array())
                    .map(|entries| {
                        entries
                            .iter()
                            .filter_map(|e| {
                                let name = e.get("name")?.as_str()?.to_owned();
                                let id = e
                                    .get("id")
                                    .and_then(|i| i.as_str())
                                    .and_then(|i| Uuid::parse_str(i).ok());
                                Some(SamplePlayer { name, id })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                Some(StatusPlayers {
                    online,
                    max,
                    sample,
                })
            });

        let description_json = match obj.get("description") {
            Some(d) if !d.is_null() => d.to_string(),
            _ => String::from("\"\""),
        };
        let description = chat::strip_formatting(&chat::to_plain_text(&description_json));

        Ok(ServerStatus {
            version_name,
            protocol,
            players,
            description,
            description_json,
            favicon: obj
                .get("favicon")
                .and_then(|f| f.as_str())
                .map(str::to_owned),
            enforces_secure_chat: obj.get("enforcesSecureChat").and_then(|b| b.as_bool()),
            prevents_chat_reports: obj.get("preventsChatReports").and_then(|b| b.as_bool()),
            latency: None,
            requested_protocol: None,
            raw_json: json.to_owned(),
        })
    }

    /// The description as plain text with legacy `§` formatting codes kept.
    #[must_use]
    pub fn description_text(&self) -> String {
        chat::to_plain_text(&self.description_json)
    }

    /// The [`GameVersion`] of the answered protocol number ([`GameVersion::from_protocol`]),
    /// `None` when the number is missing or not one this library knows. Check
    /// [`GameVersion::enabled`] before connecting, and see the [module docs](self) for what
    /// the number means behind a proxy.
    #[must_use]
    pub fn game_version(&self) -> Option<GameVersion> {
        self.protocol.and_then(GameVersion::from_protocol)
    }

    /// Whether the server answered with the protocol number the handshake carried. Behind a
    /// multi-version proxy that means "this version is accepted", not "this is the server's
    /// own version".
    #[must_use]
    pub fn echoes_request(&self) -> bool {
        self.protocol.is_some() && self.protocol == self.requested_protocol
    }
}

impl fmt::Display for ServerStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.description.trim())?;
        if let Some(name) = &self.version_name {
            write!(f, " [{name}")?;
            if let Some(p) = self.protocol {
                write!(f, ", protocol {p}")?;
            }
            f.write_str("]")?;
        }
        if let Some(p) = &self.players {
            write!(f, " {}/{}", p.online, p.max)?;
        }
        if let Some(l) = self.latency {
            write!(f, " {} ms", l.as_millis())?;
        }
        Ok(())
    }
}

/// Asks `address` for its status with the default [`StatusOptions`] (see the
/// [module docs](self)).
pub async fn status(
    address: &TargetAddr,
    connector: &Connector,
) -> Result<ServerStatus, StatusError> {
    status_with(address, connector, &StatusOptions::default()).await
}

/// Asks `address` for its status (see the [module docs](self)).
///
/// The connection goes through `connector` exactly like a session's: its proxy, routing policy,
/// resolver, SRV lookup and time-outs. The handshake carries [`StatusOptions::protocol`] and
/// the host and port that version's real client sends (see the [module docs](self)).
pub async fn status_with(
    address: &TargetAddr,
    connector: &Connector,
    options: &StatusOptions,
) -> Result<ServerStatus, StatusError> {
    let deadline = crate::client::deadline(options.timeout);
    let first = async {
        let conn = connector.connect_server(address).await?;
        let (host, port) = crate::srv::status_address(address, &conn.address, options.protocol);
        let mut stream = conn.stream;
        let (rd, wr) = stream.split();
        let mut rd = FramedReader::new(rd);
        let mut wr = FramedWriter::new(wr);
        let json = request(&mut rd, &mut wr, &host, port, options.protocol).await?;
        let mut status = ServerStatus::parse(&json)?;
        status.requested_protocol = Some(options.protocol);
        if options.ping {
            // The status is in: a missing pong (time-out, closed connection, odd answer) only
            // leaves the latency unknown, as in the real client.
            status.latency = tokio::time::timeout_at(deadline, ping(&mut rd, &mut wr))
                .await
                .ok()
                .flatten();
        }
        Ok(status)
    };
    // The pong wait has its own (remaining) budget inside, so this only fires before the
    // status response.
    match tokio::time::timeout_at(deadline, first).await {
        Ok(r) => r,
        Err(_) => Err(StatusError::Timeout),
    }
}

/// Sends the handshake and the status request; returns the response's JSON text.
async fn request<R, W>(
    rd: &mut FramedReader<R>,
    wr: &mut FramedWriter<W>,
    host: &str,
    port: u16,
    protocol: i32,
) -> Result<String, StatusError>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut body = BytesMut::with_capacity(host.len() + 16);
    body.put_varint(protocol);
    body.put_string(host)?;
    body.put_u16(port);
    body.put_varint(INTENT_STATUS);
    wr.queue_raw(&RawPacket::new(0x00, body.freeze()))?;
    wr.queue_raw(&RawPacket::new(ID_STATUS, bytes::Bytes::new()))?;
    wr.flush().await.map_err(FrameError::Io)?;

    let Some(packet) = rd.read_packet().await? else {
        return Err(StatusError::Closed);
    };
    if packet.id != ID_STATUS {
        return Err(StatusError::UnexpectedPacket(packet.id));
    }
    let json = Reader::new(&packet.body).read_string()?;
    Ok(json.to_string())
}

/// Ping / pong; the round trip time, `None` if the server did not answer with a pong.
async fn ping<R, W>(rd: &mut FramedReader<R>, wr: &mut FramedWriter<W>) -> Option<Duration>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    // Vanilla sends a millisecond clock (`Util.getMillis()`); the server echoes whatever it
    // gets, and the latency is measured locally either way.
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0));
    let mut body = BytesMut::with_capacity(8);
    body.put_i64(stamp);
    wr.queue_raw(&RawPacket::new(ID_PING, body.freeze())).ok()?;
    let start = Instant::now();
    wr.flush().await.ok()?;
    match rd.read_packet().await {
        Ok(Some(p)) if p.id == ID_PING => Some(start.elapsed()),
        _ => None,
    }
}
