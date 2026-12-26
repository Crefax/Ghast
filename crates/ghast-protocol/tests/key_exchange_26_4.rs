//! The login key exchange of 26.4 (protocol 778) and 26.4.1 (779) against the real classes:
//! `tests/golden/<version>/net_crypto.jsonl.gz` (oracle `net-crypto` on that version's jar, 12
//! cases with empty and long names, both `should_authenticate` values). The protocol number is
//! part of the keys, so the two files differ in every case. Per case: `ghast-auth`'s
//! `key_exchange` with the case's X25519 keys gives the vanilla integrity signature, session
//! join digest, stream keys and IVs; both `key` packet bodies decode with the generated v26_4
//! types and re-encode byte-identically (ours carries the same key and signature as the real
//! client's); and the CFB8 streams of both directions (`Cfb8Encryptor::with_iv` /
//! `Cfb8Decryptor::with_iv`, the cipher kept across chunks) match the real client's.
#![cfg(feature = "v26_4")]

use std::io::Read;

use bytes::{Bytes, BytesMut};
use ghast_auth::key_exchange::{ClientKeyPair, ServerKey, respond_with_key_pair};
use ghast_protocol::crypto::{Cfb8Decryptor, Cfb8Encryptor};
use ghast_protocol::v26_4::login;
use ghast_protocol::{Decode, Encode};
use serde_json::Value;

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn b64(s: &str) -> Vec<u8> {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes().filter(|&c| c != b'=') {
        let v = A.iter().position(|&a| a == c).expect("base64") as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

fn decode_exact<T: Decode>(b: &[u8]) -> T {
    ghast_protocol::codec::decode_exact::<T>(&Bytes::copy_from_slice(b)).unwrap()
}

fn encode<T: Encode>(v: &T) -> Vec<u8> {
    let mut w = BytesMut::new();
    v.encode(&mut w).unwrap();
    w.to_vec()
}

#[test]
fn key_exchange_matches_the_real_26_4_classes() {
    replay("26.4", 778);
}

#[test]
fn key_exchange_matches_the_real_26_4_1_classes() {
    replay("26.4.1", 779);
}

fn replay(version: &str, protocol: i32) {
    let path = format!(
        "{}/../../tests/golden/{version}/net_crypto.jsonl.gz",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(path).expect("golden file"))
        .read_to_string(&mut text)
        .unwrap();
    let mut n = 0;
    for line in text.lines() {
        let c: Value = serde_json::from_str(line).unwrap();
        let at = format!("case {}", c["index"]);
        let s = |k: &str| c[k].as_str().unwrap().to_string();
        assert_eq!(c["protocol"].as_i64(), Some(protocol.into()), "{at}");
        let server_der = b64(&s("server_public_x509"));
        // Java's PKCS#8 X25519 private key: a 16-byte header, then the 32 scalar bytes.
        let client_pkcs8 = b64(&s("client_private_pkcs8"));
        let scalar: [u8; 32] = client_pkcs8[client_pkcs8.len() - 32..].try_into().unwrap();
        let client = ClientKeyPair::from_secret_bytes(scalar);
        assert_eq!(
            client.public_key_der().to_vec(),
            b64(&s("client_public_x509")),
            "{at}"
        );

        // The server's key packet as the client decodes it.
        let key: login::clientbound::Key = decode_exact(&hex(&s("clientbound_key_body")));
        assert_eq!(encode(&key), hex(&s("clientbound_key_body")), "{at}");
        assert_eq!(key.salt, c["salt"].as_i64().unwrap(), "{at}");
        assert_eq!(key.server_id.as_ref() as &str, s("server_name"), "{at}");
        assert_eq!(&key.server_key[..], &server_der[..], "{at}");
        assert_eq!(
            Some(key.should_authenticate),
            c["should_authenticate"].as_bool(),
            "{at}"
        );

        let server = ServerKey {
            salt: key.salt,
            server_id: &key.server_id,
            server_key: &key.server_key,
            should_authenticate: key.should_authenticate,
        };
        let r = respond_with_key_pair(&server, &s("client_name"), protocol, &client).unwrap();
        assert_eq!(r.signature().to_vec(), hex(&s("integrity_digest")), "{at}");
        assert_eq!(r.join_digest(), s("session_digest"), "{at}");
        assert_eq!(r.inbound().key.to_vec(), hex(&s("key_a_to_b")), "{at}");
        assert_eq!(r.outbound().key.to_vec(), hex(&s("key_b_to_a")), "{at}");
        assert_eq!(
            r.inbound().iv.to_vec(),
            hex(&s("iv_server_to_client")),
            "{at}"
        );
        assert_eq!(
            r.outbound().iv.to_vec(),
            hex(&s("iv_client_to_server")),
            "{at}"
        );

        // The client's answer: the real client's bytes decode to our key and signature, and
        // ours encode to the same bytes.
        let answer: login::serverbound::Key = decode_exact(&hex(&s("serverbound_key_body")));
        assert_eq!(&answer.client_key[..], &r.client_key()[..], "{at}");
        assert_eq!(&answer.signature[..], &r.signature()[..], "{at}");
        let ours = login::serverbound::Key {
            client_key: Bytes::copy_from_slice(r.client_key()),
            signature: Bytes::copy_from_slice(r.signature()),
        };
        assert_eq!(encode(&ours), hex(&s("serverbound_key_body")), "{at}");

        // Both stream directions, one cipher per direction across the chunks.
        let mut enc = Cfb8Encryptor::with_iv(&r.outbound().key, &r.outbound().iv);
        for pair in c["encrypt"].as_array().unwrap() {
            let mut buf = hex(pair[0].as_str().unwrap());
            enc.encrypt(&mut buf);
            assert_eq!(buf, hex(pair[1].as_str().unwrap()), "{at} encrypt");
        }
        let mut dec = Cfb8Decryptor::with_iv(&r.inbound().key, &r.inbound().iv);
        for pair in c["decrypt"].as_array().unwrap() {
            let mut buf = hex(pair[0].as_str().unwrap());
            dec.decrypt(&mut buf);
            assert_eq!(buf, hex(pair[1].as_str().unwrap()), "{at} decrypt");
        }
        n += 1;
    }
    assert_eq!(n, 12);
}
