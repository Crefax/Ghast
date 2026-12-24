//! Client side of the login key exchange of protocol 778+ (Minecraft 26.4).
//!
//! 26.4 replaced the RSA Encryption Request of every earlier version (see [`crate::crypto`])
//! with an X25519 key agreement. This module derives everything the client needs from the
//! server's `key` packet; the protocol layer (`ghast-protocol`) carries the packets and switches
//! the framing.
//!
//! # What vanilla does
//!
//! The server sends `key` (vanilla `ClientboundKeyPacket`): a 64-bit `salt`, its `server_id`
//! (the name `"server"` on a vanilla server), its X25519 public key as an X.509
//! `SubjectPublicKeyInfo` (44 bytes) and `should_authenticate`. The client
//! (`ClientHandshakePacketListenerImpl.handleKey`, `SessionKeyExchange`, `SessionKeys`):
//!
//! 1. makes a fresh X25519 key pair and agrees on a 32-byte shared secret with the server key;
//! 2. derives four keys with HKDF-SHA256: the extract step uses the shared secret as input key
//!    material and `salt` (8 bytes, big-endian) followed by a fixed 24-byte constant as salt;
//!    the expand step gives the AES-128 key server → client (info
//!    `"a_to_b;a=<server_id>;b=<player>;protocol=<protocol>"`), the AES-128 key client → server
//!    (`"b_to_a;..."`), a 32-byte authentication key (`"authenticate;a=<server_id>;b=<player>"`)
//!    and a 32-byte integrity key (`"verify;a=<server_id>;b=<player>"`). Side "a" is the server,
//!    side "b" the client; `<player>` is the name the client sent in its hello packet;
//! 3. computes the *signature*, HMAC-SHA256 with the integrity key over: the protocol number
//!    (4 bytes, big-endian), `salt` (8 bytes), `1` when `should_authenticate` else `2`, the
//!    server id, the server key, the player name and the client key, each two separated by a
//!    `+` byte (`0x2b`);
//! 4. when `should_authenticate` (online mode), posts the *join digest* to the session server's
//!    `join` endpoint as its `serverId`: the first 25 bytes of HMAC-SHA256 with the
//!    authentication key over `server key + client key`, in upper-case base32hex without
//!    padding (40 characters). The server's `hasJoined` call uses the same digest;
//! 5. answers with `key` (vanilla `ServerboundKeyPacket`): its own public key (X.509, 44 bytes)
//!    and the 32-byte signature. The server checks the signature and fails the login on a
//!    mismatch;
//! 6. keys AES-128-CFB8 with **separate keys and IVs per direction**: both IVs come from
//!    `java.util.Random` seeded with `Arrays.hashCode(signature)`; the first 16 random bytes are
//!    the server → client IV, the next 16 the client → server IV
//!    (`StreamCryptoUtils.IVGenerator`).
//!
//! When encryption takes effect is the protocol layer's business (`apply_options` /
//! `options_applied`); see `ghast_protocol::login`.
//!
//! [`respond_to_key_packet`] does steps 1 to 3 and 6 and gives the join digest for step 4:
//!
//! ```
//! # fn demo(salt: i64, server_id: &str, server_key: &[u8], auth: bool)
//! #     -> Result<(), ghast_auth::crypto::CryptoError> {
//! use ghast_auth::key_exchange::{ServerKey, respond_to_key_packet};
//!
//! let server = ServerKey { salt, server_id, server_key, should_authenticate: auth };
//! let response = respond_to_key_packet(&server, "Steve", 778)?;
//! if server.should_authenticate {
//!     // session server `join` with response.join_digest()
//! }
//! // send `key` with response.client_key() and response.signature();
//! // later key the ciphers with response.inbound() / response.outbound()
//! # Ok(()) }
//! ```

use std::fmt;

use hkdf::Hkdf;
use hmac::{Hmac, KeyInit, Mac};
use rand_core::{CryptoRngCore, OsRng};
use sha2::Sha256;
use x25519_dalek::{PublicKey, StaticSecret};

use crate::crypto::CryptoError;

/// The X.509 `SubjectPublicKeyInfo` prefix of an X25519 key (algorithm OID 1.3.101.110, no
/// parameters, a 33-byte bit string with no unused bits); the 32 key bytes follow.
const X25519_SPKI_PREFIX: [u8; 12] = [
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x6e, 0x03, 0x21, 0x00,
];

/// Length of an X25519 public key in its X.509 form (the wire form of both `key` packets).
pub const PUBLIC_KEY_DER_LEN: usize = 44;

/// Length of the `key` packet's signature (HMAC-SHA256).
pub const SIGNATURE_LEN: usize = 32;

/// The fixed part of the HKDF salt (vanilla `SessionKeyExchange.SALT`: three longs, big-endian).
const HKDF_SALT: [u8; 24] = {
    let a = 3_195_254_534_265_565_831_i64.to_be_bytes();
    let b = 8_302_438_179_253_405_948_i64.to_be_bytes();
    let c = 6_794_457_759_077_931_664_i64.to_be_bytes();
    let mut out = [0u8; 24];
    let mut i = 0;
    while i < 8 {
        out[i] = a[i];
        out[8 + i] = b[i];
        out[16 + i] = c[i];
        i += 1;
    }
    out
};

/// Separator between the parts of a digest (vanilla `SessionKeys.DIGEST_SEPARATOR`, `'+'`).
const SEP: u8 = 0x2b;

/// The fields of the server's `key` packet.
#[derive(Debug, Clone, Copy)]
pub struct ServerKey<'a> {
    /// The salt (vanilla `ClientboundKeyPacket.salt`).
    pub salt: i64,
    /// The server's name in the key exchange (`"server"` on a vanilla server).
    pub server_id: &'a str,
    /// The server's X25519 public key, X.509 `SubjectPublicKeyInfo` (44 bytes).
    pub server_key: &'a [u8],
    /// Online mode: the client must post the join digest to the session server.
    pub should_authenticate: bool,
}

/// An AES-128-CFB8 key and IV for one direction. `Debug` does not print the bytes.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct StreamKey {
    /// The AES-128 key.
    pub key: [u8; 16],
    /// The CFB8 initial vector.
    pub iv: [u8; 16],
}

impl fmt::Debug for StreamKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StreamKey([redacted])")
    }
}

/// A client X25519 key pair. `Debug` does not print the secret.
#[derive(Clone)]
pub struct ClientKeyPair {
    secret: StaticSecret,
    public: PublicKey,
}

impl ClientKeyPair {
    /// A fresh key pair from the operating system's CSPRNG (what vanilla does per login).
    pub fn generate() -> Self {
        Self::generate_with(&mut OsRng)
    }

    /// A fresh key pair from the given cryptographically secure RNG.
    pub fn generate_with(rng: &mut impl CryptoRngCore) -> Self {
        let mut bytes = [0u8; 32];
        rng.fill_bytes(&mut bytes);
        Self::from_secret_bytes(bytes)
    }

    /// A key pair from fixed secret scalar bytes (tests and replays; clamped as RFC 7748 says).
    pub fn from_secret_bytes(bytes: [u8; 32]) -> Self {
        let secret = StaticSecret::from(bytes);
        let public = PublicKey::from(&secret);
        ClientKeyPair { secret, public }
    }

    /// The public key in its X.509 wire form (44 bytes).
    pub fn public_key_der(&self) -> [u8; PUBLIC_KEY_DER_LEN] {
        spki(self.public.as_bytes())
    }
}

impl fmt::Debug for ClientKeyPair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ClientKeyPair([redacted])")
    }
}

/// What the client answers the server's `key` packet with, and the keys of the encrypted
/// connection.
#[derive(Clone)]
pub struct KeyResponse {
    client_key: [u8; PUBLIC_KEY_DER_LEN],
    signature: [u8; SIGNATURE_LEN],
    join_digest: String,
    inbound: StreamKey,
    outbound: StreamKey,
}

impl KeyResponse {
    /// The client's public key, X.509 (the serverbound `key` packet's `client_key`).
    pub fn client_key(&self) -> &[u8; PUBLIC_KEY_DER_LEN] {
        &self.client_key
    }

    /// The integrity signature (the serverbound `key` packet's `signature`).
    pub fn signature(&self) -> &[u8; SIGNATURE_LEN] {
        &self.signature
    }

    /// The `serverId` for the session server's `join` call when the server asked for
    /// authentication (40 upper-case base32hex characters).
    pub fn join_digest(&self) -> &str {
        &self.join_digest
    }

    /// Key and IV that decrypt what the server sends.
    pub fn inbound(&self) -> &StreamKey {
        &self.inbound
    }

    /// Key and IV that encrypt what the client sends.
    pub fn outbound(&self) -> &StreamKey {
        &self.outbound
    }
}

impl fmt::Debug for KeyResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeyResponse")
            .field("join_digest", &self.join_digest)
            .finish_non_exhaustive()
    }
}

/// Answers the server's `key` packet with a fresh key pair. `player_name` is the name the client
/// sent in its hello packet, `protocol` the protocol number of the connection (778 for 26.4).
///
/// # Errors
/// The server key is not an X25519 X.509 key, or it gives a non-contributory shared secret (a
/// low-order point; vanilla's key agreement refuses those too).
pub fn respond_to_key_packet(
    server: &ServerKey<'_>,
    player_name: &str,
    protocol: i32,
) -> Result<KeyResponse, CryptoError> {
    respond_with_key_pair(server, player_name, protocol, &ClientKeyPair::generate())
}

/// [`respond_to_key_packet`] with a given client key pair (tests and replays).
///
/// # Errors
/// As [`respond_to_key_packet`].
pub fn respond_with_key_pair(
    server: &ServerKey<'_>,
    player_name: &str,
    protocol: i32,
    client: &ClientKeyPair,
) -> Result<KeyResponse, CryptoError> {
    let server_point = parse_spki(server.server_key)?;
    let shared = client.secret.diffie_hellman(&PublicKey::from(server_point));
    if !shared.was_contributory() {
        return Err(CryptoError::InvalidPublicKey(
            "X25519 key of small order (no shared secret)".into(),
        ));
    }
    let server_der = spki(&server_point);
    let client_der = client.public_key_der();

    let mut salt = [0u8; 32];
    salt[..8].copy_from_slice(&server.salt.to_be_bytes());
    salt[8..].copy_from_slice(&HKDF_SALT);
    let hk = Hkdf::<Sha256>::new(Some(&salt), shared.as_bytes());
    let names = format!("a={};b={}", server.server_id, player_name);
    let connection = format!("{names};protocol={protocol}");
    let expand = |info: String, out: &mut [u8]| {
        hk.expand(info.as_bytes(), out)
            .expect("HKDF-SHA256 output of at most 32 bytes");
    };
    let mut a_to_b = [0u8; 16];
    let mut b_to_a = [0u8; 16];
    let mut auth_key = [0u8; 32];
    let mut integrity_key = [0u8; 32];
    expand(format!("a_to_b;{connection}"), &mut a_to_b);
    expand(format!("b_to_a;{connection}"), &mut b_to_a);
    expand(format!("authenticate;{names}"), &mut auth_key);
    expand(format!("verify;{names}"), &mut integrity_key);

    let mut mac = hmac(&integrity_key);
    mac.update(&protocol.to_be_bytes());
    mac.update(&[SEP]);
    mac.update(&server.salt.to_be_bytes());
    mac.update(&[SEP]);
    mac.update(&[if server.should_authenticate { 1 } else { 2 }]);
    mac.update(&[SEP]);
    mac.update(server.server_id.as_bytes());
    mac.update(&[SEP]);
    mac.update(&server_der);
    mac.update(&[SEP]);
    mac.update(player_name.as_bytes());
    mac.update(&[SEP]);
    mac.update(&client_der);
    let signature: [u8; SIGNATURE_LEN] = mac.finalize().into_bytes().into();

    let mut mac = hmac(&auth_key);
    mac.update(&server_der);
    mac.update(&[SEP]);
    mac.update(&client_der);
    let auth: [u8; 32] = mac.finalize().into_bytes().into();
    let join_digest = base32hex(&auth[..25]);

    let (iv_server_to_client, iv_client_to_server) = stream_ivs(&signature);
    Ok(KeyResponse {
        client_key: client_der,
        signature,
        join_digest,
        inbound: StreamKey {
            key: a_to_b,
            iv: iv_server_to_client,
        },
        outbound: StreamKey {
            key: b_to_a,
            iv: iv_client_to_server,
        },
    })
}

fn hmac(key: &[u8; 32]) -> Hmac<Sha256> {
    <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("HMAC takes any key length")
}

/// The X.509 form of raw X25519 key bytes.
fn spki(key: &[u8; 32]) -> [u8; PUBLIC_KEY_DER_LEN] {
    let mut out = [0u8; PUBLIC_KEY_DER_LEN];
    out[..12].copy_from_slice(&X25519_SPKI_PREFIX);
    out[12..].copy_from_slice(key);
    out
}

/// The raw key bytes of an X25519 X.509 key (only the canonical 44-byte DER form, the one Java
/// writes).
fn parse_spki(der: &[u8]) -> Result<[u8; 32], CryptoError> {
    match der.split_first_chunk::<12>() {
        Some((prefix, key)) if *prefix == X25519_SPKI_PREFIX && key.len() == 32 => {
            Ok(key.try_into().expect("32 bytes"))
        }
        _ => Err(CryptoError::InvalidPublicKey(format!(
            "not an X.509 X25519 public key ({} bytes)",
            der.len()
        ))),
    }
}

/// The two CFB8 IVs (server → client, client → server) vanilla derives from the signature:
/// `java.util.Random(Arrays.hashCode(signature))`, 16 + 16 bytes of `nextBytes`.
fn stream_ivs(signature: &[u8; SIGNATURE_LEN]) -> ([u8; 16], [u8; 16]) {
    let hash = signature.iter().fold(1i32, |h, &b| {
        h.wrapping_mul(31).wrapping_add(i32::from(b as i8))
    });
    let mut rng = JavaRandom::new(i64::from(hash));
    let mut a = [0u8; 16];
    let mut b = [0u8; 16];
    rng.next_bytes(&mut a);
    rng.next_bytes(&mut b);
    (a, b)
}

/// `java.util.Random`: the 48-bit linear congruential generator.
struct JavaRandom(u64);

impl JavaRandom {
    const MULTIPLIER: u64 = 0x5_DEEC_E66D;
    const MASK: u64 = (1 << 48) - 1;

    fn new(seed: i64) -> Self {
        JavaRandom((seed as u64 ^ Self::MULTIPLIER) & Self::MASK)
    }

    fn next_int(&mut self) -> i32 {
        self.0 = (self.0.wrapping_mul(Self::MULTIPLIER).wrapping_add(0xB)) & Self::MASK;
        (self.0 >> 16) as i32
    }

    /// `Random.nextBytes`: each `nextInt` fills up to four bytes, low byte first.
    fn next_bytes(&mut self, out: &mut [u8]) {
        for chunk in out.chunks_mut(4) {
            let mut rnd = self.next_int();
            for b in chunk {
                *b = rnd as u8;
                rnd >>= 8;
            }
        }
    }
}

/// Upper-case base32hex (RFC 4648 section 7) without padding; `bytes.len()` is a multiple of 5
/// here (25).
fn base32hex(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHIJKLMNOPQRSTUV";
    let mut out = String::with_capacity(bytes.len().div_ceil(5) * 8);
    let mut acc: u64 = 0;
    let mut bits = 0;
    for &b in bytes {
        acc = (acc << 8) | u64::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(ALPHABET[((acc >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(ALPHABET[((acc << (5 - bits)) & 31) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    fn scalar(start: u8) -> [u8; 32] {
        std::array::from_fn(|i| start.wrapping_add((i as u8).wrapping_mul(7)))
    }

    /// Known answers from the vanilla 26.4 classes (`SessionKeyExchange`, `SessionKeys`,
    /// `StreamCryptoUtils`, run on the JDK with the same fixed X25519 scalars): server scalar
    /// `01 08 0f ..`, client scalar `64 6b 72 ..` (byte i = start + 7 i).
    #[test]
    fn matches_vanilla_26_4() {
        struct Case {
            player: &'static str,
            salt: i64,
            auth: bool,
            signature: &'static str,
            join: &'static str,
            a_to_b: &'static str,
            b_to_a: &'static str,
            iv_s2c: &'static str,
            iv_c2s: &'static str,
        }
        let cases = [
            Case {
                player: "Ghast_Bot",
                salt: -81_985_529_216_486_895,
                auth: true,
                signature: "56c75db2fb357f9fd8ce764beb08f21aa9f785b5c55dc6f8427d6dfd2a5b9b0b",
                join: "KCTT0222JCK7MD2C05LIU7OGEQD75U62HI8MED70",
                a_to_b: "56f2083b4439ffecf3950ac66497d460",
                b_to_a: "f8add00773a1aa335e319dc27d67de12",
                iv_s2c: "60066395d57ad7c9d5bc2fa65c46689e",
                iv_c2s: "d43e224ba786de9b75b343856a0fa175",
            },
            Case {
                player: "Steve",
                salt: 42,
                auth: false,
                signature: "3a4d8cee5794184fe88d420643fcd5841ed75edcd1c8a1b4357ddeb7b8512049",
                join: "PEJ4CU4PVVN2I6V6VTODQLL9MRDI8CA5ASISO391",
                a_to_b: "7864e5de69fd2a4e26a1021004394e4e",
                b_to_a: "18ce77a3d8918d059f3fda25bb46564e",
                iv_s2c: "026daf84566c7f1f471b34d11c643bec",
                iv_c2s: "5ab08aa90b7503b487bc4b55cf245ffe",
            },
        ];
        let server_pub = hex(
            "302a300506032b656e032100c8feca81be196cdf2cadeabf13c4903d7632dce4955aa68b6e5d9adef54e2616",
        );
        let client = ClientKeyPair::from_secret_bytes(scalar(100));
        assert_eq!(
            client.public_key_der().to_vec(),
            hex(
                "302a300506032b656e032100a2ce93c64b85e78a62d23d888e41770269b04dc5565edd1db54030ae3781ef6e"
            )
        );
        // The server's key pair gives the server key above.
        assert_eq!(
            ClientKeyPair::from_secret_bytes(scalar(1))
                .public_key_der()
                .to_vec(),
            server_pub
        );
        for c in cases {
            let server = ServerKey {
                salt: c.salt,
                server_id: "server",
                server_key: &server_pub,
                should_authenticate: c.auth,
            };
            let r = respond_with_key_pair(&server, c.player, 778, &client).unwrap();
            assert_eq!(r.signature().to_vec(), hex(c.signature), "{}", c.player);
            assert_eq!(r.join_digest(), c.join);
            assert_eq!(r.inbound().key.to_vec(), hex(c.a_to_b));
            assert_eq!(r.outbound().key.to_vec(), hex(c.b_to_a));
            assert_eq!(r.inbound().iv.to_vec(), hex(c.iv_s2c));
            assert_eq!(r.outbound().iv.to_vec(), hex(c.iv_c2s));
            assert_eq!(r.client_key(), &client.public_key_der());
            // What AES-128-CFB8 makes of these keys and IVs is checked in ghast-protocol's
            // `crypto` tests (the same two cases).
        }
    }

    #[test]
    fn rejects_foreign_keys() {
        let client = ClientKeyPair::from_secret_bytes(scalar(100));
        let mut rsa_like = vec![0x30, 0x81, 0x9f];
        rsa_like.extend_from_slice(&[0; 100]);
        // An all-zero key is a small-order point: no shared secret.
        let zero = spki(&[0; 32]);
        for key in [&rsa_like[..], &zero[..], &zero[..43], &[][..]] {
            let server = ServerKey {
                salt: 0,
                server_id: "server",
                server_key: key,
                should_authenticate: false,
            };
            assert!(respond_with_key_pair(&server, "Steve", 778, &client).is_err());
        }
    }

    #[test]
    fn java_random_and_base32hex() {
        // new java.util.Random(42).nextInt() == -1170105035; nextBytes fills low byte first.
        let mut r = JavaRandom::new(42);
        assert_eq!(r.next_int(), -1_170_105_035);
        let mut r = JavaRandom::new(42);
        let mut b = [0u8; 5];
        r.next_bytes(&mut b);
        assert_eq!(&b[..4], &(-1_170_105_035_i32).to_le_bytes());
        // RFC 4648 test vectors (upper case, padding dropped).
        assert_eq!(base32hex(b"fooba"), "CPNMUOJ1");
        assert_eq!(base32hex(b"f"), "CO");
        assert_eq!(base32hex(b""), "");
    }
}
