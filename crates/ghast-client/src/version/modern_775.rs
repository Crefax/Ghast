//! The wire of protocols 775 – 777 (26.1 – 26.3) that 26.4 changed, mounted by those rows as
//! `delta`: the RSA encryption request and response, `login_compression` switching compression
//! on for everything after it, `login_finished` without connection options, the brigadier
//! command argument types and the explosion packet's player knockback.

use bytes::Bytes;
use ghast_protocol::{DecodeError, EncodeError, FrameEncoder, RawPacket};

use super::proto::login;
use crate::common::{LoginInbound, Vec3};

/// No transfer properties before 26.4.
#[inline]
pub(super) fn play_transfer_properties(
    p: &super::proto::play::clientbound::Transfer,
) -> Option<ghast_protocol::login::HostProperties> {
    let _ = p;
    None
}

/// No transfer properties before 26.4.
#[inline]
pub(super) fn config_transfer_properties(
    p: &super::proto::configuration::clientbound::Transfer,
) -> Option<ghast_protocol::login::HostProperties> {
    let _ = p;
    None
}

/// No command tree in the configuration state before 26.4.
pub(super) const CONFIG_DECLARE_COMMANDS: Option<i32> = None;

/// No `add_entity_motion` before 26.4.
pub(super) const ADD_ENTITY_MOTION: Option<i32> = None;

/// Never called (no [`ADD_ENTITY_MOTION`] packet).
pub(super) fn decode_add_motion(raw: &RawPacket) -> Result<(i32, Vec3), DecodeError> {
    let _ = raw;
    Err(DecodeError::UnknownPacketId(raw.id))
}

/// The player knockback an explosion packet carries.
#[inline]
pub(super) fn explosion_knockback(p: &super::proto::play::clientbound::Explosion) -> Option<Vec3> {
    p.player_knockback
        .as_ref()
        .map(|k| Vec3::new(k.x, k.y, k.z))
}

/// How an argument node's text is read, by its parser (`ArgumentTypeInfos` registry).
pub(super) fn reader_for(
    a: &super::proto::types::CommandNodeExtraNodeDataCase2,
) -> crate::version::commands::Reader {
    use super::proto::types::CommandNodeExtraNodeDataCase2Parser as P;
    use super::proto::types::CommandNodeExtraNodeDataCase2Properties as Props;
    use crate::version::commands::Reader;
    match a.parser {
        P::BRIGADIER_BOOL => Reader::StringToken,
        P::BRIGADIER_FLOAT | P::BRIGADIER_DOUBLE | P::BRIGADIER_INTEGER | P::BRIGADIER_LONG => {
            Reader::Number
        }
        P::BRIGADIER_STRING => match &a.properties {
            Props::BrigadierString(s) if s.0 == 0 => Reader::Word,
            Props::BrigadierString(s) if s.0 == 2 => Reader::Greedy,
            _ => Reader::StringToken,
        },
        P::MINECRAFT_ENTITY => match &a.properties {
            Props::Entity(f) => Reader::Entity {
                single: f.only_allow_entities == 1,
                players: f.only_allow_players == 1,
            },
            _ => Reader::Entity {
                single: false,
                players: false,
            },
        },
        P::MINECRAFT_GAME_PROFILE => Reader::GameProfile,
        P::MINECRAFT_SCORE_HOLDER => Reader::ScoreHolder,
        P::MINECRAFT_MESSAGE => Reader::Message,
        P::MINECRAFT_VEC3 | P::MINECRAFT_BLOCK_POS => Reader::Coords(3),
        P::MINECRAFT_VEC2 | P::MINECRAFT_COLUMN_POS | P::MINECRAFT_ROTATION => Reader::Coords(2),
        P::MINECRAFT_ANGLE => Reader::Coords(1),
        P::MINECRAFT_TIME => Reader::Time,
        _ => Reader::Balanced,
    }
}

/// Decodes a login-state packet; `Ok(None)` for packets the client ignores.
pub(super) fn decode_login(raw: &RawPacket) -> Result<Option<LoginInbound>, DecodeError> {
    use login::clientbound as lc;
    Ok(Some(match raw.id {
        lc::id::DISCONNECT => {
            // The login disconnect is still a JSON string.
            LoginInbound::Disconnect(raw.decode_as::<lc::Disconnect>()?.reason)
        }
        lc::id::ENCRYPTION_BEGIN => {
            let p: lc::EncryptionBegin = raw.decode_as()?;
            if p.should_authenticate {
                LoginInbound::EncryptionRequest {
                    server_id: p.server_id,
                    public_key: p.public_key,
                    verify_token: p.verify_token,
                }
            } else {
                LoginInbound::EncryptionRequestUnauthenticated {
                    server_id: p.server_id,
                    public_key: p.public_key,
                    verify_token: p.verify_token,
                }
            }
        }
        lc::id::SUCCESS => {
            let p: lc::Success = raw.decode_as()?;
            LoginInbound::Success {
                uuid: Some(p.uuid),
                username: p.username,
            }
        }
        lc::id::COMPRESS => LoginInbound::Compress(raw.decode_as::<lc::Compress>()?.threshold),
        lc::id::LOGIN_PLUGIN_REQUEST => {
            let p: lc::LoginPluginRequest = raw.decode_as()?;
            LoginInbound::PluginRequest {
                message_id: p.message_id,
                channel: p.channel,
                data: p.data,
            }
        }
        lc::id::COOKIE_REQUEST => {
            LoginInbound::CookieRequest(raw.decode_as::<lc::CookieRequest>()?.cookie)
        }
        _ => return Ok(None),
    }))
}

/// `ServerboundKeyPacket` (the RSA-encrypted shared secret and verify token).
pub(super) fn write_encryption_response(
    enc: &mut FrameEncoder,
    shared_secret: &[u8],
    verify_token: &[u8],
) -> Result<(), EncodeError> {
    enc.write_packet(&login::serverbound::EncryptionBegin {
        shared_secret: Bytes::copy_from_slice(shared_secret),
        verify_token: Bytes::copy_from_slice(verify_token),
    })
}

/// No X25519 key packet before 26.4 (never called).
pub(super) fn write_key_response(
    enc: &mut FrameEncoder,
    client_key: &[u8],
    signature: &[u8],
) -> Result<(), EncodeError> {
    let _ = (enc, client_key, signature);
    Ok(())
}

/// No `options_applied` before 26.4 (never called).
pub(super) fn write_options_applied(enc: &mut FrameEncoder) -> Result<(), EncodeError> {
    let _ = enc;
    Ok(())
}

/// The configuration start sends no `minecraft:mod_list` before 26.4.
pub(super) fn write_mod_list(enc: &mut FrameEncoder) -> Result<(), EncodeError> {
    let _ = enc;
    Ok(())
}

/// One `net_crypto.jsonl.gz` case of 26.1 – 26.3: the session hash, the `hello` packet (with
/// `shouldAuthenticate`), the key packet layout (both ways: the real client's packet decrypts
/// to its secret and challenge, ours to ours) and the AES/CFB8 streams of both directions.
#[cfg(test)]
pub(super) fn login_crypto_case(c: &serde_json::Value, at: &str) {
    use super::Marker;
    use super::imp::chat_golden::{b64, frames, hex};
    use crate::version::ClientVersion;
    use ghast_protocol::crypto::{Cfb8Decryptor, Cfb8Encryptor};
    use rsa::pkcs8::DecodePrivateKey;
    use rsa::{Pkcs1v15Encrypt, RsaPrivateKey};

    let der = b64(&c["server_public_der"]);
    let private = RsaPrivateKey::from_pkcs8_der(&b64(&c["server_private_pkcs8"])).unwrap();
    let secret: [u8; 16] = hex(c["shared_secret"].as_str().unwrap())
        .try_into()
        .unwrap();
    let challenge = hex(c["challenge"].as_str().unwrap());
    let server_id = c["server_id"].as_str().unwrap();
    assert_eq!(
        ghast_auth::crypto::server_hash(server_id, &secret, &der),
        c["server_hash"].as_str().unwrap(),
        "{at}"
    );
    // The hello packet as the client decodes it.
    let raw = RawPacket::new(
        login::clientbound::id::ENCRYPTION_BEGIN,
        Bytes::from(hex(c["hello_body"].as_str().unwrap())),
    );
    let (id, key, token) = match Marker::decode_login(&raw).unwrap().unwrap() {
        LoginInbound::EncryptionRequest {
            server_id,
            public_key,
            verify_token,
        } => {
            assert!(c["should_authenticate"].as_bool().unwrap(), "{at}");
            (server_id, public_key, verify_token)
        }
        LoginInbound::EncryptionRequestUnauthenticated {
            server_id,
            public_key,
            verify_token,
        } => {
            assert!(!c["should_authenticate"].as_bool().unwrap(), "{at}");
            (server_id, public_key, verify_token)
        }
        other => panic!("{at}: {other:?}"),
    };
    assert_eq!(
        (&*id, &key[..], &token[..]),
        (server_id, &der[..], &challenge[..]),
        "{at}"
    );
    // The real client's key packet: RSA PKCS#1 v1.5 of the secret and the challenge.
    let real: login::serverbound::EncryptionBegin = RawPacket::new(
        login::serverbound::id::ENCRYPTION_BEGIN,
        Bytes::from(hex(c["key_body"].as_str().unwrap())),
    )
    .decode_as()
    .unwrap();
    let dec = |b: &[u8]| private.decrypt(Pkcs1v15Encrypt, b).unwrap();
    assert_eq!(dec(&real.shared_secret), secret, "{at}");
    assert_eq!(dec(&real.verify_token), challenge, "{at}");
    // Ours, written by the client's login path, decrypts with the server key the same way.
    let ours =
        ghast_auth::crypto::respond_with_rng(&mut rand_core::OsRng, server_id, &der, &challenge)
            .unwrap();
    let mut enc = FrameEncoder::new();
    Marker::write_encryption_response(
        &mut enc,
        &ours.encrypted_shared_secret,
        &ours.encrypted_verify_token,
    )
    .unwrap();
    let f = frames(&mut enc);
    let back: login::serverbound::EncryptionBegin =
        RawPacket::new(f[0].0, Bytes::from(f[0].1.clone()))
            .decode_as()
            .unwrap();
    assert_eq!(
        dec(&back.shared_secret),
        ours.shared_secret.as_bytes(),
        "{at}"
    );
    assert_eq!(dec(&back.verify_token), challenge, "{at}");
    // AES/CFB8, one stream per direction.
    let mut e = Cfb8Encryptor::new(&secret);
    for pair in c["encrypt"].as_array().unwrap() {
        let mut buf = hex(pair[0].as_str().unwrap());
        e.encrypt(&mut buf);
        assert_eq!(buf, hex(pair[1].as_str().unwrap()), "{at} encrypt");
    }
    let mut d = Cfb8Decryptor::new(&secret);
    for pair in c["decrypt"].as_array().unwrap() {
        let mut buf = hex(pair[0].as_str().unwrap());
        d.decrypt(&mut buf);
        assert_eq!(buf, hex(pair[1].as_str().unwrap()), "{at} decrypt");
    }
}
