//! Authentication and connection setup for the ghast Minecraft Java Edition client library.
//!
//! This crate covers everything that happens *before* the game protocol takes over a socket:
//!
//! * [`offline`]: offline-mode identities. [`offline::offline_uuid`] derives the same UUID that
//!   vanilla and Bukkit/Paper servers assign to an offline player.
//! * [`socks5`] and [`connect`]: an RFC 1928 / RFC 1929 SOCKS5 client (username/password auth,
//!   **remote DNS only**) and a [`connect::Connector`] that opens the game TCP connection, either
//!   directly or through a proxy, under a configurable [`connect::ProxyPolicy`].
//! * [`srv`]: `_minecraft._tcp` SRV records, followed like the real client
//!   ([`connect::Connector::connect_server`]): a small built-in DNS client for direct routes,
//!   opt-in lookups for proxied ones (own resolver, or DNS-over-HTTPS through the proxy with the
//!   cargo feature `dns-over-https`). No local DNS query for a proxied target, ever.
//! * [`crypto`]: the client side of the login Encryption Request: a fresh shared secret, RSA
//!   PKCS#1 v1.5 encryption with the server's key and the session-server hash.
//! * [`key_exchange`]: the X25519 login key exchange that replaced it in protocol 778
//!   (Minecraft 26.4): per-direction AES keys and IVs, the integrity signature and the join
//!   digest, bit-identical to the vanilla client.
//! * [`chat`]: signed chat: the profile key pair and the message signature chain of a chat
//!   session (SHA256withRSA, bit-identical to the vanilla client).
//! * `microsoft` (cargo feature `microsoft`, off by default): Microsoft account login through the
//!   OAuth device-code flow, Xbox Live, XSTS and Minecraft services, a token cache, and the
//!   session-server `join` call used by online-mode servers.
//!
//! # Example: offline identity over a SOCKS5 proxy
//!
//! ```no_run
//! use ghast_auth::connect::{Connector, ProxyPolicy, TargetAddr};
//! use ghast_auth::offline::OfflineProfile;
//! use ghast_auth::socks5::Socks5Proxy;
//!
//! # async fn run() -> Result<(), Box<dyn std::error::Error>> {
//! let profile = OfflineProfile::new("Steve")?;
//! println!("{} has offline UUID {}", profile.name(), profile.uuid());
//!
//! let proxy: Socks5Proxy = "socks5h://user:secret@proxy.example:1080".parse()?;
//! let connector = Connector::new()
//!     .with_proxy(proxy)
//!     .with_policy(ProxyPolicy::RequireProxyExceptLocal);
//!
//! // The domain name is sent to the proxy as-is; it is never resolved locally.
//! let target: TargetAddr = "mc.example.net:25565".parse()?;
//! let stream = connector.connect(&target).await?;
//! // `stream` is a `tokio::net::TcpStream` with TCP_NODELAY set, ready for the handshake packet.
//! # drop(stream);
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs, rust_2018_idioms, unreachable_pub, unnameable_types)]

pub mod chat;
pub mod connect;
pub mod crypto;
pub mod key_exchange;
pub mod offline;
pub mod socks5;
pub mod srv;

#[cfg(feature = "microsoft")]
pub mod microsoft;

mod secret;

pub use secret::SecretString;

/// The README's Rust code blocks, checked by `cargo test --doc`.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;
