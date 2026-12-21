//! The handshake's host and port after an SRV redirect (see `ghast_auth::connect`'s
//! "SRV records" section for the per-version table).

use ghast_auth::connect::TargetAddr;
use ghast_protocol::login::{HostProperties, KEY_ORIGIN_ADDRESS, MAX_INTENTION_HOST_LEN};

/// The newest protocol whose status ping sends the post-SRV address (1.16.5, where
/// `ServerAddress.parseString` itself follows the record). From 1.17 on the ping sends the typed
/// address (`ServerStatusPinger.pingServer` hands `ServerAddress.getHost` / `getPort` of the
/// parsed, unresolved address to the handshake: read in the client of every protocol from 755,
/// 1.17, to 774, 1.21.11, and in 26.1 – 26.3), until 26.4 makes it the login's again.
const LAST_LEGACY_PING_PROTOCOL: i32 = 754;

/// The first protocol with handshake host properties (26.4).
const FIRST_HOST_PROPERTIES_PROTOCOL: i32 = 778;

/// The host string and port of a login or transfer handshake: the address the connection
/// went to (`ConnectScreen`: the resolved `InetSocketAddress`'s host name and port; so from
/// 1.17.1 on, while 1.17 itself, protocol 755 and not a supported login version, sent the typed
/// `ServerAddress`'s host and port). With
/// `properties` (26.4+, `ServerAddress.createConnectionDetails` →
/// `ServerConnectionDetails.remoteConnection`), a redirect adds `_o=<typed host>:<typed port>`
/// at the end in place of a caller's own `_o`; without a redirect a caller's `_o` is dropped and
/// the other properties stay as given. A redirect's `_o` is left out when it would make the
/// host longer than [`MAX_INTENTION_HOST_LEN`] (26.4's `ClientIntentionPacket` limit, where
/// vanilla's encoder would fail the connect).
pub(crate) fn intention_address(
    typed: &TargetAddr,
    server: &TargetAddr,
    properties: Option<&HostProperties>,
) -> (String, u16) {
    let Some(properties) = properties else {
        return (server.host(), server.port());
    };
    let same = typed.host() == server.host() && typed.port() == server.port();
    let has_origin = properties.get(KEY_ORIGIN_ADDRESS).is_some();
    let host = if same && !has_origin {
        properties.host_for_intention(&server.host())
    } else {
        let mut p = properties.clone();
        p.remove(KEY_ORIGIN_ADDRESS);
        let without_origin = p.host_for_intention(&server.host());
        if same {
            without_origin
        } else {
            p.insert(
                KEY_ORIGIN_ADDRESS,
                format!("{}:{}", typed.host(), typed.port()),
            );
            let with_origin = p.host_for_intention(&server.host());
            // Vanilla 26.4 adds `_o` unchecked and then fails to encode a host past the
            // packet's limit; the connection works without `_o` (the host is ASCII here:
            // keys and values are form-encoded, so bytes = Java chars).
            if with_origin.len() > MAX_INTENTION_HOST_LEN {
                without_origin
            } else {
                with_origin
            }
        }
    };
    (host, server.port())
}

/// The host string and port of a status ping's handshake for `protocol`.
pub(crate) fn status_address(
    typed: &TargetAddr,
    server: &TargetAddr,
    protocol: i32,
) -> (String, u16) {
    if protocol >= FIRST_HOST_PROPERTIES_PROTOCOL {
        intention_address(typed, server, Some(&HostProperties::new()))
    } else if protocol > LAST_LEGACY_PING_PROTOCOL {
        (typed.host(), typed.port())
    } else {
        (server.host(), server.port())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(host: &str, port: u16) -> TargetAddr {
        TargetAddr::new(host, port).unwrap()
    }

    #[test]
    fn legacy_and_26_1_logins_send_the_record() {
        let typed = t("play.example", 25565);
        let server = t("node1.example.", 25570);
        assert_eq!(
            intention_address(&typed, &server, None),
            ("node1.example.".to_owned(), 25570)
        );
        assert_eq!(
            intention_address(&typed, &typed, None),
            ("play.example".to_owned(), 25565)
        );
    }

    #[test]
    fn origin_property_of_26_4() {
        let typed = t("play.example", 25565);
        let server = t("node1.example.", 25570);
        let none = HostProperties::new();
        assert_eq!(
            intention_address(&typed, &server, Some(&none)),
            ("node1.example.?_o=play.example%3A25565".to_owned(), 25570)
        );
        // No redirect, no properties: the plain host.
        assert_eq!(
            intention_address(&typed, &typed, Some(&none)),
            ("play.example".to_owned(), 25565)
        );
        // The caller's properties stay in order, `_o` is replaced and goes last.
        let own = HostProperties::from_pairs([("_o", "spoof:1"), ("_id", "abc"), ("k", "v")]);
        assert_eq!(
            intention_address(&typed, &server, Some(&own)),
            (
                "node1.example.?_id=abc&k=v&_o=play.example%3A25565".to_owned(),
                25570
            )
        );
        // Without a redirect a caller's `_o` is dropped.
        assert_eq!(
            intention_address(&typed, &typed, Some(&own)),
            ("play.example?_id=abc&k=v".to_owned(), 25565)
        );
        let id = HostProperties::from_pairs([("_id", "abc")]);
        assert_eq!(
            intention_address(&typed, &typed, Some(&id)),
            ("play.example?_id=abc".to_owned(), 25565)
        );
    }

    #[test]
    fn origin_is_dropped_past_the_26_4_host_limit() {
        // The 26.4 `ClientIntentionPacket` reads and writes at most 1024 characters.
        assert_eq!(MAX_INTENTION_HOST_LEN, 1024);
        let typed = t(&format!("{}.example", "p".repeat(60)), 25565);
        let server = t("node1.example.", 25570);
        // A caller's property that leaves exactly room for `_o`, then one character more.
        let base = "node1.example.?k=".len();
        let origin = format!("&_o={}%3A25565", typed.host()).len();
        for (value_len, has_origin) in [
            (MAX_INTENTION_HOST_LEN - base - origin, true),
            (MAX_INTENTION_HOST_LEN - base - origin + 1, false),
        ] {
            let props = HostProperties::from_pairs([("k", "v".repeat(value_len))]);
            let (host, port) = intention_address(&typed, &server, Some(&props));
            assert_eq!(port, 25570);
            assert!(host.len() <= MAX_INTENTION_HOST_LEN, "{}", host.len());
            assert_eq!(host.contains("&_o="), has_origin, "{value_len}");
            assert!(host.starts_with("node1.example.?k=vvv"));
        }
    }

    #[test]
    fn status_ping_per_protocol() {
        let typed = t("play.example", 25565);
        let server = t("node1.example.", 25570);
        let record = ("node1.example.", 25570);
        let typed_addr = ("play.example", 25565);
        // One row per protocol whose client was read: 755 (1.17) – 774 (1.21.11) in the last
        // release of each protocol number, 775 – 777 in 26.1 – 26.3.
        for (protocol, want) in [
            (47, record),
            (340, record),
            (754, record),
            (755, typed_addr),
            (756, typed_addr),
            (757, typed_addr),
            (758, typed_addr),
            (759, typed_addr),
            (760, typed_addr),
            (761, typed_addr),
            (762, typed_addr),
            (763, typed_addr),
            (764, typed_addr),
            (765, typed_addr),
            (766, typed_addr),
            (767, typed_addr),
            (768, typed_addr),
            (769, typed_addr),
            (770, typed_addr),
            (771, typed_addr),
            (772, typed_addr),
            (773, typed_addr),
            (774, typed_addr),
            (775, typed_addr),
            (776, typed_addr),
            (777, typed_addr),
        ] {
            assert_eq!(
                status_address(&typed, &server, protocol),
                (want.0.to_owned(), want.1),
                "{protocol}"
            );
        }
        assert_eq!(
            status_address(&typed, &server, 778),
            ("node1.example.?_o=play.example%3A25565".to_owned(), 25570)
        );
        assert_eq!(
            status_address(&typed, &typed, 778),
            ("play.example".to_owned(), 25565)
        );
    }
}
