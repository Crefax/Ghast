# ghast-auth

Authentication and connection setup for the [ghast](https://github.com/Crefax/Ghast)
Minecraft: Java Edition client library — everything that happens before the game protocol
takes over a socket:

- **Offline identities**: `offline::offline_uuid` derives the UUID vanilla and Bukkit / Paper
  servers assign to an offline player.
- **SOCKS5** (RFC 1928 / RFC 1929): username / password authentication, remote DNS only
  (`socks5h://`), and a `connect::Connector` that opens the game connection directly or
  through a proxy under a `connect::ProxyPolicy` (for example "proxy required except for
  local addresses").
- **SRV records** (`srv`): `Connector::connect_server` follows `_minecraft._tcp` records like
  the real client (port 25565 only, first record of the answer, typed address on any failure).
  Direct routes ask the system's name servers through a small built-in DNS client (UDP, TCP
  when truncated; `/etc/resolv.conf` on Unix, explicit servers elsewhere). Proxied routes never
  query local DNS: they skip SRV unless you opt in with your own `ResolveSrv` or a
  DNS-over-HTTPS resolver that goes through the proxy (feature `dns-over-https`).
- **Login encryption**: shared secret, RSA PKCS#1 v1.5 with the server's key, the
  session-server hash.
- **26.4 key exchange** (`key_exchange`, protocol 778+): X25519 agreement, per-direction
  AES keys and IVs, the integrity signature and the session-server join digest, as the vanilla
  26.4 client derives them.
- **Microsoft accounts** (feature `microsoft`, off by default): OAuth device-code flow, Xbox
  Live, XSTS, Minecraft services, a token cache, and the session-server `join` call. These
  requests do not use the `Connector`'s proxy: build the client with
  `MicrosoftAuth::with_proxy` to send them through the same SOCKS5 proxy, otherwise they show
  the machine's own address.

```rust,no_run
use ghast_auth::connect::{Connector, ProxyPolicy, TargetAddr};
use ghast_auth::socks5::Socks5Proxy;

# async fn run() -> Result<(), Box<dyn std::error::Error>> {
let proxy: Socks5Proxy = "socks5h://user:secret@proxy.example:1080".parse()?;
let connector = Connector::new()
    .with_proxy(proxy)
    .with_policy(ProxyPolicy::RequireProxyExceptLocal);
let target: TargetAddr = "mc.example.net:25565".parse()?;
let stream = connector.connect(&target).await?; // tokio TcpStream, ready for the handshake
# drop(stream); Ok(()) }
```

Examples: `cargo run -p ghast-auth --example offline_socks5`, `cargo run -p ghast-auth
--features microsoft --example microsoft_device_code`.

Secrets (`SecretString`: proxy passwords, tokens) are never printed by `Debug` / `Display`, and
a proxy URL that does not parse is not repeated in the error.

Licensed under MIT OR Apache-2.0.
