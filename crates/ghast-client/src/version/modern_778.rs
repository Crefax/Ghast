//! The wire deltas of protocol 778 (26.4), mounted by its row as `delta`.
//!
//! The login (`ClientHandshakePacketListenerImpl`): the X25519 `key` exchange,
//! `setup_compression` that only records the threshold, and `apply_options` / `login_finished`
//! whose connection options the client switches on around its answer
//! (`applyConnectionOptions`: inbound, the answer in the old framing, outbound); see
//! `ghast_protocol::login`. The command argument types are a registry of their own (the
//! brigadier types became `minecraft:` ones), and the explosion packet carries no knockback any
//! more (`add_entity_motion` before it does).

use bytes::Bytes;
use ghast_protocol::login::ConnectionOptions;
use ghast_protocol::{DecodeError, EncodeError, FrameEncoder, RawPacket};

use super::proto::login;
use crate::common::{ConnectionSwitch, LoginInbound, Vec3};

/// The properties a `transfer` carries (`ClientCommonPacketListenerImpl.handleTransfer`: the
/// next connection's `ServerAddress` gets `QueryProperties.fromMap(packet.properties())`);
/// `None` for none.
fn transfer_properties(
    properties: &[super::proto::types::QueryProperty],
) -> Option<ghast_protocol::login::HostProperties> {
    (!properties.is_empty()).then(|| {
        ghast_protocol::login::HostProperties::from_pairs(
            properties
                .iter()
                .map(|q| (q.key.to_string(), q.value.to_string())),
        )
    })
}

/// [`transfer_properties`] of the play state's `transfer`.
#[inline]
pub(super) fn play_transfer_properties(
    p: &super::proto::play::clientbound::Transfer,
) -> Option<ghast_protocol::login::HostProperties> {
    transfer_properties(&p.properties)
}

/// [`transfer_properties`] of the configuration state's `transfer`.
#[inline]
pub(super) fn config_transfer_properties(
    p: &super::proto::configuration::clientbound::Transfer,
) -> Option<ghast_protocol::login::HostProperties> {
    transfer_properties(&p.properties)
}

/// `commands` in the configuration state (26.4 made it a common packet; a vanilla server sends
/// it in play only, the client accepts it in both).
pub(super) const CONFIG_DECLARE_COMMANDS: Option<i32> =
    Some(super::proto::configuration::clientbound::id::DECLARE_COMMANDS);

/// `add_entity_motion` (26.4): an impulse added to an entity's motion
/// (`handleAddEntityMotion`: `lerpMotion(getDeltaMovement().add(impulse))`; explosions push
/// the player and the vehicle it controls with it).
pub(super) const ADD_ENTITY_MOTION: Option<i32> =
    Some(super::proto::play::clientbound::id::ADD_ENTITY_MOTION);

/// Decodes [`ADD_ENTITY_MOTION`]: the entity and the impulse.
pub(super) fn decode_add_motion(raw: &RawPacket) -> Result<(i32, Vec3), DecodeError> {
    let p: super::proto::play::clientbound::AddEntityMotion = raw.decode_as()?;
    let [x, y, z] = p.impulse.to_vec3();
    Ok((p.entity_id, Vec3::new(x, y, z)))
}

/// 26.4 explosions push the player with `add_entity_motion`, not with the explosion packet.
#[inline]
pub(super) fn explosion_knockback(p: &super::proto::play::clientbound::Explosion) -> Option<Vec3> {
    let _ = p;
    None
}

/// How an argument node's text is read, by its type (`ArgumentTypes` registry of 26.4;
/// `StringArgumentType`'s three kinds are `word`, `quoted_string` and `greedy_string` now).
pub(super) fn reader_for(
    a: &super::proto::types::CommandNodeExtraNodeDataCase2,
) -> crate::version::commands::Reader {
    use super::proto::types::CommandNodeExtraNodeDataCase2Parser as P;
    use super::proto::types::CommandNodeExtraNodeDataCase2Properties as Props;
    use crate::version::commands::Reader;
    match a.parser {
        P::MINECRAFT_BOOL | P::MINECRAFT_QUOTED_STRING => Reader::StringToken,
        P::MINECRAFT_FLOAT | P::MINECRAFT_DOUBLE | P::MINECRAFT_INTEGER | P::MINECRAFT_LONG => {
            Reader::Number
        }
        P::MINECRAFT_WORD => Reader::Word,
        P::MINECRAFT_GREEDY_STRING => Reader::Greedy,
        P::MINECRAFT_ENTITY => match &a.properties {
            // EntityArgument's flags: 1 single result, 2 players only.
            Props::Entity(f) => Reader::Entity {
                single: f.single_result == 1,
                players: f.players_only == 1,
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

fn switch(o: ConnectionOptions) -> ConnectionSwitch {
    ConnectionSwitch::new(
        o.contains(ConnectionOptions::ENCRYPTION),
        o.contains(ConnectionOptions::COMPRESSION),
    )
}

/// Decodes a login-state packet; `Ok(None)` for packets the client ignores.
pub(super) fn decode_login(raw: &RawPacket) -> Result<Option<LoginInbound>, DecodeError> {
    use login::clientbound as lc;
    Ok(Some(match raw.id {
        lc::id::DISCONNECT => LoginInbound::Disconnect(raw.decode_as::<lc::Disconnect>()?.reason),
        lc::id::KEY => {
            let p: lc::Key = raw.decode_as()?;
            LoginInbound::KeyExchange {
                salt: p.salt,
                server_id: p.server_id,
                server_key: p.server_key,
                should_authenticate: p.should_authenticate,
            }
        }
        lc::id::SUCCESS => {
            let p: lc::Success = raw.decode_as()?;
            LoginInbound::Finished {
                uuid: p.uuid,
                username: p.username,
                switch: switch(p.options),
            }
        }
        lc::id::SETUP_COMPRESSION => {
            LoginInbound::SetupCompression(raw.decode_as::<lc::SetupCompression>()?.threshold)
        }
        lc::id::APPLY_OPTIONS => {
            LoginInbound::ApplyOptions(switch(raw.decode_as::<lc::ApplyOptions>()?.options))
        }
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

/// No RSA encryption response on 26.4 (never called: the server sends `key` instead).
pub(super) fn write_encryption_response(
    enc: &mut FrameEncoder,
    shared_secret: &[u8],
    verify_token: &[u8],
) -> Result<(), EncodeError> {
    let _ = (enc, shared_secret, verify_token);
    Ok(())
}

/// `ServerboundKeyPacket(clientKey, signature)`.
pub(super) fn write_key_response(
    enc: &mut FrameEncoder,
    client_key: &[u8],
    signature: &[u8],
) -> Result<(), EncodeError> {
    enc.write_packet(&login::serverbound::Key {
        client_key: Bytes::copy_from_slice(client_key),
        signature: Bytes::copy_from_slice(signature),
    })
}

/// `ServerboundOptionsAppliedPacket.INSTANCE`.
pub(super) fn write_options_applied(enc: &mut FrameEncoder) -> Result<(), EncodeError> {
    enc.write_packet(&login::serverbound::OptionsApplied {})
}

/// `ModListPayload.createClient()`: the `minecraft:mod_list` payload of an unmodded client, an
/// empty map (one var-int 0), sent after the brand when the configuration starts.
pub(super) fn write_mod_list(enc: &mut FrameEncoder) -> Result<(), EncodeError> {
    enc.write_packet(&super::proto::configuration::serverbound::CustomPayload {
        channel: ghast_protocol::types::ByteString::from_static("minecraft:mod_list"),
        data: Bytes::from_static(&[0]),
    })
}

/// One `net_crypto.jsonl.gz` case of 26.4 or 26.4.1 through the client's login path: the
/// server's `key` packet decodes to the exchange's fields, the answer the client writes from
/// them (with the case's client key pair) is byte-identical to the real client's `key` packet,
/// and the keys and IVs both directions switch to are the real ones. The protocol number that
/// goes into the keys is the one of the version of this row the case was made with.
#[cfg(test)]
pub(super) fn login_crypto_case(c: &serde_json::Value, at: &str) {
    use super::Marker;
    use super::imp::chat_golden::{b64, frames, hex};
    use crate::version::{ClientVersion, GameVersion};
    use ghast_auth::key_exchange::{ClientKeyPair, ServerKey, respond_with_key_pair};

    let s = |k: &str| c[k].as_str().unwrap();
    let version = GameVersion::ALL
        .iter()
        .find(|v| {
            v.instance() == super::GAME && c["protocol"].as_i64() == Some(v.protocol().into())
        })
        .unwrap_or_else(|| panic!("{at}: protocol {} is not of this row", c["protocol"]));
    // Java's PKCS#8 X25519 private key: a 16-byte header, then the 32 scalar bytes.
    let pkcs8 = b64(&c["client_private_pkcs8"]);
    let scalar: [u8; 32] = pkcs8[pkcs8.len() - 32..].try_into().unwrap();
    let client = ClientKeyPair::from_secret_bytes(scalar);
    let raw = RawPacket::new(
        login::clientbound::id::KEY,
        Bytes::from(hex(s("clientbound_key_body"))),
    );
    let Some(LoginInbound::KeyExchange {
        salt,
        server_id,
        server_key,
        should_authenticate,
    }) = Marker::decode_login(&raw).unwrap()
    else {
        panic!("{at}: not a key exchange");
    };
    assert_eq!(salt, c["salt"].as_i64().unwrap(), "{at}");
    assert_eq!(&*server_id, s("server_name"), "{at}");
    assert_eq!(&server_key[..], &b64(&c["server_public_x509"])[..], "{at}");
    assert_eq!(
        Some(should_authenticate),
        c["should_authenticate"].as_bool(),
        "{at}"
    );
    let server = ServerKey {
        salt,
        server_id: &server_id,
        server_key: &server_key,
        should_authenticate,
    };
    let r = respond_with_key_pair(&server, s("client_name"), version.protocol(), &client).unwrap();
    assert_eq!(r.join_digest(), s("session_digest"), "{at}");
    assert_eq!(r.inbound().key.to_vec(), hex(s("key_a_to_b")), "{at}");
    assert_eq!(r.outbound().key.to_vec(), hex(s("key_b_to_a")), "{at}");
    assert_eq!(
        r.inbound().iv.to_vec(),
        hex(s("iv_server_to_client")),
        "{at}"
    );
    assert_eq!(
        r.outbound().iv.to_vec(),
        hex(s("iv_client_to_server")),
        "{at}"
    );
    let mut enc = FrameEncoder::new();
    Marker::write_key_response(&mut enc, r.client_key(), r.signature()).unwrap();
    let f = frames(&mut enc);
    assert_eq!(f.len(), 1, "{at}");
    assert_eq!(f[0].0, login::serverbound::id::KEY, "{at}");
    assert_eq!(f[0].1, hex(s("serverbound_key_body")), "{at}");
}
