//! The login of protocol 778+ (Minecraft 26.4): when encryption and compression take effect,
//! and the properties a client may append to the handshake host.
//!
//! # The 26.4 login
//!
//! 26.4 changed the login state: the server switches encryption and compression on explicitly
//! and the client acknowledges each switch before the new framing is used in its direction.
//! The packets are in `v26_4::login`; the key exchange itself is `ghast-auth`'s
//! `key_exchange`. What vanilla does (`ServerLoginPacketListenerImpl`,
//! `ClientHandshakePacketListenerImpl`, `Connection`):
//!
//! 1. Client: handshake (`intention`, host properties allowed, see [`HostProperties`]) and
//!    `login_start` (name and profile id), plain.
//! 2. Online mode only (offline servers skip to 5):
//!    - server: `key` (salt, server id, X25519 key, `should_authenticate`), plain;
//!    - client: derives the keys, posts the join digest to the session server when
//!      `should_authenticate`, then sends `key` (its X25519 key and the 32-byte signature),
//!      plain;
//!    - server: checks the signature and the session server, then sends `apply_options` with
//!      `ConnectionOptions::ENCRYPTION` (bit 0), plain.
//! 3. Client, on `apply_options`: switches **inbound** decryption on at once (server → client
//!    key and IV), sends `options_applied` **plain**, then switches **outbound** encryption on
//!    (client → server key and IV). With the protocol crate: decode `apply_options`, call
//!    [`FrameDecoder::enable_encryption_with_iv`](crate::FrameDecoder::enable_encryption_with_iv),
//!    write `options_applied`, then call
//!    [`FrameEncoder::enable_encryption_with_iv`](crate::FrameEncoder::enable_encryption_with_iv)
//!    (the encoder encrypts when a packet is written, so the order of the calls is the order on
//!    the wire).
//! 4. Server, on `options_applied`: encrypts and decrypts from then on.
//! 5. Server (both modes): `setup_compression` with the threshold when compression is on
//!    (it only announces the threshold; nothing changes yet), then `login_finished` (vanilla's
//!    name; `success` here) with the profile, a session id and the options to switch on:
//!    `ConnectionOptions::COMPRESSION` (bit 1) when a threshold was sent. Both still uncompressed
//!    (encrypted in online mode).
//! 6. Client, on `login_finished`: switches **inbound** decompression on at once, sends
//!    `login_acknowledged` **uncompressed**, then switches **outbound** compression on; the
//!    configuration state starts. The flags are handled exactly like `apply_options`'
//!    (`applyConnectionOptions`: inbound, answer, outbound), so a server could also switch
//!    encryption on here. A compression flag without an earlier `setup_compression` uses
//!    threshold 0 (vanilla's `pendingCompressionThreshold` starts at 0).
//!
//! The flags type is `ConnectionOptions` (re-exported here with the `v26_4` feature).
//! 7. Server, on `login_acknowledged`: compresses from then on and starts the configuration
//!    state. The client sends `minecraft:brand`, an empty `minecraft:mod_list` custom payload
//!    and its client information first.
//!
//! Up to 26.3 the server's `login_compression` switched compression on for everything after
//! it, and the RSA encryption response switched both directions at once; none of that exists
//! in 26.4.
//!
//! # Handshake host properties
//!
//! A 26.4 client may append properties to the host of its `intention` packet:
//! `host?key=value&key2=value2` (vanilla `ServerConnectionDetails`, `QueryProperties`; the whole
//! host string is at most [`MAX_INTENTION_HOST_LEN`] characters). Keys and values are
//! form-URL-encoded (`URLEncoder` / `URLDecoder` with UTF-8); a key without `=` has an empty
//! value. Keys starting with `_` are reserved: [`KEY_ID`] carries a connection id (a server
//! address `id@host` becomes `host?_id=id`; a server with a non-empty `allowed-connection-ids`
//! refuses other ids), [`KEY_ORIGIN_ADDRESS`] the address the player typed when an SRV record
//! sent the client elsewhere. A `transfer` packet carries properties the client appends to the
//! intention host of the next connection.

use std::fmt::Write as _;

/// Longest host string of the 26.4 `intention` packet (`ClientIntentionPacket`: 1024
/// characters, was 255).
pub const MAX_INTENTION_HOST_LEN: usize = 1024;

/// Reserved property: the connection id (`<id>@<host>` in a server address).
pub const KEY_ID: &str = "_id";

/// Reserved property: the original `host:port` when an SRV record redirected the client.
pub const KEY_ORIGIN_ADDRESS: &str = "_o";

/// The flags of `login_finished` (`success`) and `apply_options`
/// (vanilla `ConnectionOptionsPacket`): the generated type of protocol 778.
#[cfg(feature = "v26_4")]
pub use crate::defs::p778::types::ConnectionOptions;

/// The properties of a 26.4 handshake host (vanilla `QueryProperties`), in order.
///
/// Parsing keeps the last value of a repeated key (at the position of its first occurrence).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostProperties {
    entries: Vec<(String, String)>,
}

impl HostProperties {
    /// No properties.
    pub fn new() -> Self {
        Self::default()
    }

    /// Properties from `(key, value)` pairs (for example the `properties` of a `transfer`
    /// packet); a repeated key keeps its last value.
    pub fn from_pairs<K: Into<String>, V: Into<String>>(
        pairs: impl IntoIterator<Item = (K, V)>,
    ) -> Self {
        let mut p = Self::new();
        for (k, v) in pairs {
            p.insert(k, v);
        }
        p
    }

    /// Parses the query part (after `?`, without it): `k=v&k2&k3=v3`.
    pub fn parse(query: &str) -> Self {
        let mut p = Self::new();
        if query.is_empty() {
            return p;
        }
        for part in query.split('&') {
            let (k, v) = part.split_once('=').unwrap_or((part, ""));
            p.insert(form_decode(k), form_decode(v));
        }
        p
    }

    /// Whether there are no properties.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The value of `key`.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// Sets `key` (replacing its value in place if present).
    pub fn insert(&mut self, key: impl Into<String>, value: impl Into<String>) {
        let (key, value) = (key.into(), value.into());
        match self.entries.iter_mut().find(|(k, _)| *k == key) {
            Some(e) => e.1 = value,
            None => self.entries.push((key, value)),
        }
    }

    /// Removes `key`; returns its value.
    pub fn remove(&mut self, key: &str) -> Option<String> {
        let i = self.entries.iter().position(|(k, _)| k == key)?;
        Some(self.entries.remove(i).1)
    }

    /// The entries in order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// The query string vanilla writes (`QueryProperties.asString`): entries joined by `&`,
    /// `key=value` with both form-URL-encoded, a bare key for an empty value.
    pub fn to_query(&self) -> String {
        let mut s = String::new();
        for (i, (k, v)) in self.entries.iter().enumerate() {
            if i > 0 {
                s.push('&');
            }
            form_encode(k, &mut s);
            if !v.is_empty() {
                s.push('=');
                form_encode(v, &mut s);
            }
        }
        s
    }

    /// The host string of the `intention` packet: `host` alone without properties, else
    /// `host?query` (vanilla `ServerConnectionDetails.hostForIntentPacket`). Check the length
    /// against [`MAX_INTENTION_HOST_LEN`] before sending.
    pub fn host_for_intention(&self, host: &str) -> String {
        if self.is_empty() {
            host.to_string()
        } else {
            format!("{host}?{}", self.to_query())
        }
    }

    /// Splits an `intention` host into the plain host and its properties (vanilla
    /// `ServerConnectionDetails.fromIntentPacket`: everything after the first `?`).
    pub fn split_intention_host(host: &str) -> (&str, HostProperties) {
        match host.split_once('?') {
            Some((h, q)) => (h, HostProperties::parse(q)),
            None => (host, HostProperties::new()),
        }
    }
}

/// `URLEncoder.encode(s, UTF_8)`: `a-z A-Z 0-9 . - * _` stay, a space becomes `+`, every
/// other UTF-8 byte `%XX` (upper-case hex).
fn form_encode(s: &str, out: &mut String) {
    for b in s.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-' | b'*' | b'_' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => {
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
}

/// `URLDecoder.decode(s, UTF_8)`: `+` is a space, `%XX` a byte; invalid UTF-8 becomes U+FFFD.
/// A malformed escape is kept as written (vanilla throws and fails the connection).
fn form_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => match (hex_digit(b[i + 1]), hex_digit(b[i + 2])) {
                (Some(h), Some(l)) => {
                    out.push(h << 4 | l);
                    i += 3;
                    continue;
                }
                _ => out.push(b'%'),
            },
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_digit(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_round_trip_like_vanilla() {
        let mut p = HostProperties::new();
        p.insert(KEY_ID, "lobby 1");
        p.insert("flag", "");
        p.insert("name", "a&b=c/ü");
        let q = p.to_query();
        assert_eq!(q, "_id=lobby+1&flag&name=a%26b%3Dc%2F%C3%BC");
        assert_eq!(HostProperties::parse(&q), p);
        assert_eq!(
            p.host_for_intention("mc.example.net"),
            format!("mc.example.net?{q}")
        );
        let (host, back) = HostProperties::split_intention_host("mc.example.net?_id=x&_o=a%3A1");
        assert_eq!(host, "mc.example.net");
        assert_eq!(back.get(KEY_ID), Some("x"));
        assert_eq!(back.get(KEY_ORIGIN_ADDRESS), Some("a:1"));
        assert_eq!(HostProperties::new().host_for_intention("h"), "h");
    }

    #[test]
    fn repeated_keys_keep_the_last_value() {
        let p = HostProperties::parse("a=1&b=2&a=3");
        assert_eq!(p.iter().collect::<Vec<_>>(), vec![("a", "3"), ("b", "2")]);
        let p = HostProperties::from_pairs([("x", "1"), ("x", "2")]);
        assert_eq!(p.get("x"), Some("2"));
    }

    #[test]
    fn malformed_escapes_never_panic() {
        for q in ["%", "%4", "a=%zz", "%%%", "=", "&&", "a=%C3"] {
            let _ = HostProperties::parse(q);
        }
        assert_eq!(HostProperties::parse("a=%4").get("a"), Some("%4"));
        assert_eq!(HostProperties::parse("a=%41").get("a"), Some("A"));
    }
}
