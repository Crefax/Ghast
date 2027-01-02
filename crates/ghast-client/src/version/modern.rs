//! The wire layer of the modern protocols (26.1+), written once and mounted per version by
//! `version/v26_x.rs` (the parent module, `super`), which supplies the protocol module
//! (`proto`), the marker type (`Marker`), the version's tables and its true deltas. Login with
//! the profile id, the configuration state, and the play packets of the modern client
//! (`player_input`, `tick_end`, `player_loaded`, sequenced block actions, chat with message
//! acknowledgements and signing).

use std::collections::HashMap;

use super::proto::{configuration, handshaking, login, play};
use bytes::{Bytes, BytesMut};
use ghast_protocol::chat::{nbt_to_json, nbt_to_plain_text};
use ghast_protocol::nbt::AnonNbt;
use ghast_protocol::types::{ByteString, LpVec3};
use ghast_protocol::{DecodeError, EncodeError, FrameEncoder, McWrite, PacketFilter, RawPacket};

use super::{Marker, inv};
use crate::common::{
    Abilities, AttributeUpdate, ChatMessage, ChatPosition, ConfigInbound, ConfigOutbound,
    EntityAction, GameMode, Health, Inbound, JoinGame, KnownPack, LoginInbound, MovePacket,
    Outbound, Pose, Teleport, Vec3,
};
use crate::interest::Interests;

/// The scoreboard packets' layout (every 26.x version).
const SCORE: crate::scoreboard::Layout = crate::scoreboard::Layout::V26;
/// The row's map colours and icon types.
const MAP_PALETTE: ghast_data::map::MapPalette = crate::maps::modern_palette(super::GAME);
use crate::version::chat_types::{ChatType, Decoration};
use crate::version::{ClientVersion, GameVersion, teleport_target, truncate_utf16};

use play::clientbound as cb;
use play::serverbound as sb;

/// Messages kept for acknowledgement (`LastSeenMessagesTracker(20)`).
const LAST_SEEN: usize = 20;
/// The client acknowledges once this many messages are pending (`markMessageAsProcessed`).
const ACK_AFTER: i32 = 64;

/// Per-connection wire state of a modern protocol (opaque).
#[derive(Debug, Default)]
pub struct Wire {
    /// `BlockStatePredictionHandler.currentSequenceNr` of the current level.
    sequence: i32,
    /// The look of the last movement packet (`use_item` carries the player's rotation).
    last_look: (f32, f32),
    /// The rotation the current batch's movement packet sends, if it sends one: the player's
    /// rotation at key-handling time (vanilla turns the mouse before the tick), which `use_item`
    /// carries; Grim checks it against the tick's rotation.
    tick_look: Option<(f32, f32)>,
    /// The current dimension (a respawn into another one starts a new level).
    dimension: String,
    /// Received signed messages not yet acknowledged.
    seen: LastSeen,
    /// Next expected `player_chat` global index.
    next_chat_index: i32,
    /// The `minecraft:chat_type` registry in order.
    chat_types: Vec<ChatType>,
    /// Cookies the server stored.
    cookies: HashMap<ByteString, Bytes>,
    /// Salt generator state.
    salt: u64,
    /// Registry names the inventory needs for hashed click stacks.
    hash_registries: inv::HashRegistries,
    /// This configuration's registry and tag bodies for the inventory (handed over at its end).
    inv_config: Vec<(bool, Bytes)>,
    /// The bytes of registries and tags this configuration has kept ([`MAX_CONFIGURATION`]).
    config_kept: usize,
    /// The last `declare_commands` packet as one compressed frame (a vanilla tree is ~35 KB
    /// raw, a few KB compressed); inflated and parsed only when a command is sent.
    /// One copy per process for every client that received the same tree.
    commands_raw: Option<Bytes>,
    /// The tree parsed from `commands_raw`.
    commands: Option<crate::version::commands::CommandTree>,
    /// The chat session (online mode with profile keys): signs chat and command arguments.
    chat: Option<ChatSession>,
    /// Our entity id (entity events 24–28 set the permission level).
    entity_id: i32,
    /// The player's permission level (`LocalPlayer.permissions`; selectors need 2).
    op_level: u8,
    /// The play login's `onlineMode` (26.2+; `None`: the version decides by encryption).
    online_mode: Option<bool>,
    /// The `minecraft:dialog` registry of the last configuration (play `show_dialog` by id).
    dialogs: Option<std::sync::Arc<crate::dialog::DialogRegistry>>,
    /// 26.4: the last `transfer`'s properties (the next handshake's host carries them).
    transfer_properties: Option<ghast_protocol::login::HostProperties>,
}

/// Most bytes of registries and tags kept in one configuration state, which a server may never
/// finish. (Everything a vanilla server sends with no known packs is about 1 MB.)
const MAX_CONFIGURATION: usize = 64 << 20;

impl Wire {
    /// Counts a configuration packet that is kept until the state ends.
    fn keep_configuration(&mut self, raw: &RawPacket) -> Result<(), DecodeError> {
        // (and what holds it)
        self.config_kept += raw.body.len() + 64;
        if self.config_kept > MAX_CONFIGURATION {
            return Err(DecodeError::LengthTooLarge {
                len: self.config_kept,
                limit: MAX_CONFIGURATION,
            });
        }
        Ok(())
    }
}

/// `LocalChatSession` + its message encoder.
struct ChatSession {
    keys: std::sync::Arc<ghast_auth::chat::ProfileKeys>,
    chain: ghast_auth::chat::SignedMessageChain,
}

impl std::fmt::Debug for ChatSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatSession")
            .field("session", &self.chain.session_id())
            .finish_non_exhaustive()
    }
}

/// `UUID.randomUUID`.
fn random_uuid() -> uuid::Uuid {
    let mut b = [0u8; 16];
    ghast_auth::crypto::random_bytes(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    uuid::Uuid::from_bytes(b)
}

/// `LastSeenMessagesTracker`: a ring of the last 20 signed messages seen.
#[derive(Debug, Default)]
struct LastSeen {
    entries: [Option<Bytes>; LAST_SEEN],
    tail: usize,
    offset: i32,
    last: Option<Bytes>,
    /// An acknowledgement is due (`offset > 64` after a new message).
    ack_due: bool,
}

impl LastSeen {
    /// `addPending(signature, wasShown)`: a message not shown (vanilla: blocked sender,
    /// failed validation, hidden chat) takes a slot without a signature.
    fn add(&mut self, sig: Bytes, shown: bool) {
        if self.last.as_ref() == Some(&sig) {
            return;
        }
        // A copy: the signature is a view into the chat packet's receive buffer, which a kept
        // slice would keep alive (up to 20 of them).
        let sig = Bytes::copy_from_slice(&sig);
        self.last = Some(sig.clone());
        self.entries[self.tail] = shown.then_some(sig);
        self.tail = (self.tail + 1) % LAST_SEEN;
        self.offset += 1;
        if self.offset > ACK_AFTER {
            self.ack_due = true;
        }
    }

    /// `generateAndApplyUpdate`: offset, the acknowledged bit set (20 bits, 3 bytes) and the
    /// checksum of the acknowledged signatures.
    #[cfg(test)]
    fn update(&mut self) -> (i32, [u8; 3], u8) {
        self.update_with(|_| {})
    }

    /// [`LastSeen::update`], passing every acknowledged signature in order to `seen` (they
    /// are the signed body's last-seen list).
    fn update_with(&mut self, mut seen: impl FnMut(&Bytes)) -> (i32, [u8; 3], u8) {
        let offset = std::mem::take(&mut self.offset);
        self.ack_due = false;
        let mut bits = [0u8; 3];
        let mut checksum: i32 = 1;
        for i in 0..LAST_SEEN {
            if let Some(sig) = &self.entries[(self.tail + i) % LAST_SEEN] {
                bits[i / 8] |= 1 << (i % 8);
                checksum = checksum.wrapping_mul(31).wrapping_add(java_array_hash(sig));
                seen(sig);
            }
        }
        let b = checksum as u8;
        (offset, bits, if b == 0 { 1 } else { b })
    }
}

/// `Arrays.hashCode(byte[])`.
fn java_array_hash(b: &[u8]) -> i32 {
    b.iter().fold(1i32, |h, &x| {
        h.wrapping_mul(31).wrapping_add(i32::from(x as i8))
    })
}

impl Wire {
    /// Test hook: the look of the last movement packet.
    #[cfg(all(
        test,
        feature = "v1_8",
        feature = "v1_12_2",
        feature = "v1_16_5",
        feature = "v26_1"
    ))]
    pub(crate) fn set_last_look(&mut self, yaw: f32, pitch: f32) {
        self.last_look = (yaw, pitch);
    }

    /// The next prediction sequence number (`startPredicting`).
    fn next_sequence(&mut self) -> i32 {
        self.sequence = self.sequence.wrapping_add(1);
        self.sequence
    }

    fn next_salt(&mut self) -> i64 {
        if self.salt == 0 {
            let t = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos() as u64);
            self.salt = t ^ (std::ptr::from_ref(self) as u64).rotate_left(32) | 1;
        }
        // xorshift64*
        let mut x = self.salt;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.salt = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D) as i64
    }

    /// Signs `content` with the chat session, if any (`signedMessageEncoder.pack`).
    fn sign(&mut self, content: &str, timestamp: i64, salt: i64, seen: &[Bytes]) -> Option<Bytes> {
        let s = self.chat.as_mut()?;
        match s.chain.sign(
            &s.keys,
            content,
            timestamp,
            salt,
            seen.iter().map(|b| &b[..]),
        ) {
            Ok(sig) => sig.map(Bytes::from),
            Err(e) => {
                log::warn!("chat signing failed: {e}");
                None
            }
        }
    }

    /// `sendChat`: a chat message (signed when there is a chat session).
    fn write_chat(&mut self, enc: &mut FrameEncoder, text: &str) -> Result<(), EncodeError> {
        let salt = self.next_salt();
        self.write_chat_at(enc, text, now_millis(), salt)
    }

    fn write_chat_at(
        &mut self,
        enc: &mut FrameEncoder,
        text: &str,
        timestamp: i64,
        salt: i64,
    ) -> Result<(), EncodeError> {
        let message = truncate_utf16(text, Marker::CHAT_LIMIT);
        let mut seen = Vec::new();
        let signing = self.chat.is_some();
        let (offset, bits, checksum) = self.seen.update_with(|s| {
            if signing {
                seen.push(s.clone());
            }
        });
        let signature = self.sign(message, timestamp, salt, &seen);
        enc.write_packet(&sb::ChatMessage {
            message: ByteString::from(message),
            timestamp,
            salt,
            signature,
            offset,
            acknowledged: Bytes::copy_from_slice(&bits),
            checksum,
        })
    }

    /// `sendCommand`: `chat_command_signed` when the server's command tree gives the line
    /// signable (`minecraft:message`) arguments, else `chat_command`.
    fn write_command(&mut self, enc: &mut FrameEncoder, command: &str) -> Result<(), EncodeError> {
        let salt = self.next_salt();
        self.write_command_at(enc, command, now_millis(), salt)
    }

    fn write_command_at(
        &mut self,
        enc: &mut FrameEncoder,
        command: &str,
        timestamp: i64,
        salt: i64,
    ) -> Result<(), EncodeError> {
        self.parse_commands();
        let signable = self
            .commands
            .as_ref()
            .map(|t| t.signable_arguments(command, self.op_level >= 2))
            .unwrap_or_default();
        if signable.is_empty() {
            return enc.write_packet(&sb::ChatCommand {
                command: ByteString::from(command),
            });
        }
        let mut seen = Vec::new();
        let signing = self.chat.is_some();
        let (offset, bits, checksum) = self.seen.update_with(|s| {
            if signing {
                seen.push(s.clone());
            }
        });
        let mut argument_signatures = Vec::new();
        for (name, value) in signable {
            if let Some(signature) = self.sign(value, timestamp, salt, &seen) {
                argument_signatures.push(sb::ChatCommandSignedArgumentSignatures {
                    argument_name: ByteString::from(&*name),
                    signature,
                });
            }
        }
        enc.write_packet(&sb::ChatCommandSigned {
            command: ByteString::from(command),
            timestamp,
            salt,
            argument_signatures,
            message_count: offset,
            acknowledged: Bytes::copy_from_slice(&bits),
            checksum,
        })
    }

    /// Parses the kept `declare_commands` packet into the tree, once it is needed.
    fn parse_commands(&mut self) {
        if self.commands.is_none()
            && let Some(raw) = self.commands_raw.as_deref().and_then(inflate)
        {
            match raw.decode_as::<cb::DeclareCommands>() {
                Ok(p) => self.commands = command_tree(&p),
                Err(e) => log::warn!("bad declare_commands packet: {e}"),
            }
            if self.commands.is_some() {
                self.commands_raw = None;
            }
        }
    }

    /// `verifyCommand` of a dialog command (no tree: nothing parses).
    fn check_command(&mut self, command: &str) -> crate::dialog::CommandCheck {
        self.parse_commands();
        self.commands
            .as_ref()
            .map_or(crate::dialog::CommandCheck::ParseErrors, |t| {
                t.check(command, self.op_level)
            })
    }

    fn new_level(&mut self, dimension: &str) {
        self.sequence = 0;
        dimension.clone_into(&mut self.dimension);
    }
}

/// `Instant.now()` in milliseconds.
fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Plain text of a network chat component.
fn plain(nbt: &AnonNbt) -> String {
    nbt_to_plain_text(nbt)
}

/// An `add_resource_pack` offer (configuration and play), with the client's URL check
/// (`ClientCommonPacketListenerImpl.parseResourcePackUrl`).
#[cold]
fn pack_offer(
    id: uuid::Uuid,
    url: &str,
    hash: &str,
    required: bool,
    prompt: Option<&AnonNbt>,
) -> crate::packs::ResourcePackOffer {
    crate::packs::ResourcePackOffer {
        id: Some(id),
        url: url.to_owned(),
        hash: hash.to_owned(),
        required: Some(required),
        prompt: prompt.map(plain),
        valid_url: crate::packs::modern_url_valid(url),
    }
}

/// The vanilla en_us pattern of a chat type, with `%1` the sender and `%2` the content (and
/// `%3` the target where the type has one).
fn chat_pattern(chat_type: &str) -> &'static str {
    match chat_type.strip_prefix("minecraft:").unwrap_or(chat_type) {
        "say_command" => "[%1] %2",
        "emote_command" => "* %1 %2",
        "msg_command_incoming" => "%1 whispers to you: %2",
        "msg_command_outgoing" => "You whisper to %3: %2",
        "team_msg_command_incoming" => "%3 <%1> %2",
        "team_msg_command_outgoing" => "%3 -> <%1> %2",
        _ => "<%1> %2",
    }
}

fn render_chat(pattern: &str, sender: &str, content: &str, target: &str) -> String {
    let mut out = String::with_capacity(pattern.len() + sender.len() + content.len());
    let mut it = pattern.chars().peekable();
    while let Some(c) = it.next() {
        if c == '%' {
            match it.peek() {
                Some('1') => out.push_str(sender),
                Some('2') => out.push_str(content),
                Some('3') => out.push_str(target),
                _ => {
                    out.push(c);
                    continue;
                }
            }
            it.next();
        } else {
            out.push(c);
        }
    }
    out
}

/// A player's chat message: its plain text, and the component its chat type makes of the parts.
fn player_chat(
    chat_type: &ghast_protocol::types::Holder<cb::ChatTypes>,
    known: &[ChatType],
    name: &AnonNbt,
    content: &AnonNbt,
    target: Option<&AnonNbt>,
    sender: Option<uuid::Uuid>,
) -> Inbound {
    use ghast_protocol::types::Holder;
    let inline = |t: &cb::ChatTypes| {
        let parameters: Vec<i32> = t.chat.parameters.iter().map(|p| p.0).collect();
        let style = match t.chat.style.parse() {
            Ok(Some(ghast_protocol::nbt::Tag::Compound(c))) => c,
            _ => Default::default(),
        };
        Decoration::new(&t.chat.translation_key, &parameters, style)
    };
    let registered = chat_type
        .id()
        .and_then(|i| usize::try_from(i).ok())
        .and_then(|i| known.get(i));
    let made;
    let (kind, decoration) = match registered {
        Some(t) => (t.name.as_str(), t.decoration()),
        None => {
            let own = match chat_type {
                Holder::Inline(t) => inline(t),
                Holder::Id(_) => None,
            };
            made = own.unwrap_or_else(|| Decoration::vanilla("minecraft:chat"));
            ("minecraft:chat", &made)
        }
    };
    let text = render_chat(
        chat_pattern(kind),
        &plain(name),
        &plain(content),
        &target.map(plain).unwrap_or_default(),
    );
    Inbound::Chat(match decoration.decorate(name, content, target) {
        Some(made) => ChatMessage::decorated(text, made, sender),
        None => ChatMessage::from_text(text, ChatPosition::Chat, sender),
    })
}

/// The attributes movement, digging and the crosshair read, by `minecraft:attribute` registry
/// name (the protocol's own id → name table, so every version's numbering is its own). Others
/// are not passed on.
const MOVEMENT_ATTRIBUTES: &[&str] = &[
    "block_break_speed",
    "block_interaction_range",
    "entity_interaction_range",
    "gravity",
    "jump_strength",
    "mining_efficiency",
    "movement_efficiency",
    "movement_speed",
    // The attack strength (1.9+ cooldown) of the client's attack.
    "attack_speed",
    // The client's attack knockback (`LivingEntity.getKnockback`; not synced by vanilla
    // servers: their players keep 0).
    "attack_knockback",
    "safe_fall_distance",
    "scale",
    "sneaking_speed",
    "step_height",
    "submerged_mining_speed",
    "water_movement_efficiency",
    // 26.2+ (`Entity.restituteMovementAfterCollisions` and the movement modifiers).
    "bounciness",
    "friction_modifier",
    "air_drag_modifier",
];

/// [`attribute_name`] of a key (the table test).
#[cfg(test)]
pub(super) fn attribute_name_of(
    k: cb::EntityUpdateAttributesPropertiesKey,
) -> Option<&'static str> {
    attribute_name(k.name())
}

/// The registry name of an attribute key (minecraft-data labels some `generic.` / `player.`),
/// when movement reads it.
fn attribute_name(label: Option<&'static str>) -> Option<&'static str> {
    known_attribute(label, MOVEMENT_ATTRIBUTES)
}

/// The attributes only the player's own HUD reads: passed on for our own entity.
const HUD_ATTRIBUTES: &[&str] = &["max_health", "armor"];

fn known_attribute(label: Option<&'static str>, known: &[&'static str]) -> Option<&'static str> {
    let label = label?;
    let name = label.rsplit_once('.').map_or(label, |(_, n)| n);
    known.iter().copied().find(|&n| n == name)
}

/// The handshake with the protocol number of `version`: this row's or a release it serves
/// (26.4.1 by 26.4's).
fn write_intention(
    enc: &mut FrameEncoder,
    version: GameVersion,
    host: &str,
    port: u16,
    next_state: i32,
) -> Result<(), EncodeError> {
    debug_assert!(version.instance() == super::GAME);
    enc.write_packet(&handshaking::serverbound::SetProtocol {
        protocol_version: version.protocol(),
        server_host: ByteString::from(host),
        server_port: port,
        next_state,
    })
}

impl ClientVersion for Marker {
    const GAME: GameVersion = super::GAME;
    const CHAT_LIMIT: usize = super::GAME.caps().chat_limit;
    const PLAY_PAYLOAD_ID: i32 = cb::id::CUSTOM_PAYLOAD;
    const CONFIG_PAYLOAD_ID: i32 = configuration::clientbound::id::CUSTOM_PAYLOAD;
    type Wire = Wire;

    fn write_handshake(enc: &mut FrameEncoder, host: &str, port: u16) -> Result<(), EncodeError> {
        write_intention(enc, super::GAME, host, port, 2)
    }

    fn write_handshake_for(
        enc: &mut FrameEncoder,
        version: GameVersion,
        host: &str,
        port: u16,
    ) -> Result<(), EncodeError> {
        write_intention(enc, version, host, port, 2)
    }

    fn write_login_start(
        enc: &mut FrameEncoder,
        username: &str,
        uuid: uuid::Uuid,
    ) -> Result<(), EncodeError> {
        enc.write_packet(&login::serverbound::LoginStart {
            username: ByteString::from(username),
            player_uuid: uuid,
        })
    }

    fn write_encryption_response(
        enc: &mut FrameEncoder,
        shared_secret: &[u8],
        verify_token: &[u8],
    ) -> Result<(), EncodeError> {
        super::delta::write_encryption_response(enc, shared_secret, verify_token)
    }

    fn write_key_response(
        enc: &mut FrameEncoder,
        client_key: &[u8],
        signature: &[u8],
    ) -> Result<(), EncodeError> {
        super::delta::write_key_response(enc, client_key, signature)
    }

    fn write_options_applied(enc: &mut FrameEncoder) -> Result<(), EncodeError> {
        super::delta::write_options_applied(enc)
    }

    fn write_mod_list(enc: &mut FrameEncoder) -> Result<(), EncodeError> {
        super::delta::write_mod_list(enc)
    }

    fn write_plugin_response(enc: &mut FrameEncoder, message_id: i32) -> Result<(), EncodeError> {
        Self::write_plugin_answer(enc, message_id, None)
    }

    fn write_plugin_answer(
        enc: &mut FrameEncoder,
        message_id: i32,
        data: Option<Bytes>,
    ) -> Result<(), EncodeError> {
        enc.write_packet(&login::serverbound::LoginPluginResponse { message_id, data })
    }

    fn decode_login(raw: &RawPacket) -> Result<Option<LoginInbound>, DecodeError> {
        super::delta::decode_login(raw)
    }

    fn prepare_play(out: &[Outbound], wire: &mut Wire) {
        wire.tick_look = out.iter().find_map(|o| match *o {
            Outbound::Move(MovePacket::Look { yaw, pitch, .. })
            | Outbound::Move(MovePacket::PositionLook { yaw, pitch, .. }) => Some((yaw, pitch)),
            _ => None,
        });
    }

    fn write_transfer_handshake(
        enc: &mut FrameEncoder,
        host: &str,
        port: u16,
    ) -> Result<(), EncodeError> {
        Self::write_transfer_handshake_for(enc, super::GAME, host, port)
    }

    fn write_transfer_handshake_for(
        enc: &mut FrameEncoder,
        version: GameVersion,
        host: &str,
        port: u16,
    ) -> Result<(), EncodeError> {
        // ClientIntent.TRANSFER.
        write_intention(enc, version, host, port, 3)
    }

    fn take_cookies(wire: &mut Wire) -> Vec<(ByteString, Bytes)> {
        std::mem::take(&mut wire.cookies).into_iter().collect()
    }

    fn take_transfer_properties(wire: &mut Wire) -> Option<ghast_protocol::login::HostProperties> {
        wire.transfer_properties.take()
    }

    fn put_cookies(wire: &mut Wire, cookies: Vec<(ByteString, Bytes)>) {
        wire.cookies.extend(cookies);
    }

    fn write_login_cookie_response_from(
        enc: &mut FrameEncoder,
        key: &str,
        wire: &mut Wire,
    ) -> Result<(), EncodeError> {
        enc.write_packet(&login::serverbound::CookieResponse {
            key: ByteString::from(key),
            value: wire.cookies.get(key).cloned(),
        })
    }

    fn write_login_cookie_response(enc: &mut FrameEncoder, key: &str) -> Result<(), EncodeError> {
        // A fresh connection has no cookies (they come with a transfer).
        enc.write_packet(&login::serverbound::CookieResponse {
            key: ByteString::from(key),
            value: None,
        })
    }

    fn write_login_acknowledged(enc: &mut FrameEncoder) -> Result<(), EncodeError> {
        enc.write_packet(&login::serverbound::LoginAcknowledged {})
    }

    fn decode_configuration(
        raw: &RawPacket,
        wire: &mut Wire,
    ) -> Result<Option<ConfigInbound>, DecodeError> {
        use configuration::clientbound as cc;
        Ok(Some(match raw.id {
            cc::id::KEEP_ALIVE => {
                ConfigInbound::KeepAlive(raw.decode_as::<cc::KeepAlive>()?.keep_alive_id)
            }
            cc::id::PING => ConfigInbound::Ping(raw.decode_as::<cc::Ping>()?.id),
            cc::id::FINISH_CONFIGURATION => {
                wire.config_kept = 0;
                ConfigInbound::Finish
            }
            cc::id::DISCONNECT => {
                ConfigInbound::Disconnect(nbt_to_json(&raw.decode_as::<cc::Disconnect>()?.reason))
            }
            cc::id::SELECT_KNOWN_PACKS => {
                let p: cc::SelectKnownPacks = raw.decode_as()?;
                ConfigInbound::SelectKnownPacks(
                    p.packs
                        .into_iter()
                        .map(|k| KnownPack {
                            namespace: k.namespace,
                            id: k.id,
                            version: k.version,
                        })
                        .collect(),
                )
            }
            cc::id::REGISTRY_DATA => {
                wire.keep_configuration(raw)?;
                ConfigInbound::RegistryData(raw.clone())
            }
            cc::id::ADD_RESOURCE_PACK => {
                let p: cc::AddResourcePack = raw.decode_as()?;
                ConfigInbound::ResourcePackPush(Box::new(pack_offer(
                    p.uuid,
                    &p.url,
                    &p.hash,
                    p.forced,
                    p.prompt_message.as_ref(),
                )))
            }
            cc::id::REMOVE_RESOURCE_PACK => {
                ConfigInbound::ResourcePackPop(raw.decode_as::<cc::RemoveResourcePack>()?.uuid)
            }
            cc::id::COOKIE_REQUEST => {
                ConfigInbound::CookieRequest(raw.decode_as::<cc::CookieRequest>()?.cookie)
            }
            cc::id::STORE_COOKIE => {
                let p: cc::StoreCookie = raw.decode_as()?;
                wire.cookies.insert(p.key, p.value);
                return Ok(None);
            }
            cc::id::CODE_OF_CONDUCT => ConfigInbound::CodeOfConduct(
                raw.decode_as::<cc::CodeOfConduct>()?.contents.to_string(),
            ),
            cc::id::TAGS => {
                wire.keep_configuration(raw)?;
                wire.inv_config
                    .push((true, Bytes::copy_from_slice(&raw.body)));
                return Ok(None);
            }
            cc::id::TRANSFER => {
                let p: cc::Transfer = raw.decode_as()?;
                wire.transfer_properties = super::delta::config_transfer_properties(&p);
                ConfigInbound::Transfer(format!("{}:{}", p.host, p.port))
            }
            // The configuration codec sends the dialog inline.
            cc::id::SHOW_DIALOG => ConfigInbound::ShowDialog(Box::new(crate::dialog::decode(
                &raw.decode_as::<cc::ShowDialog>()?.dialog,
                wire.dialogs.as_ref(),
            ))),
            cc::id::CLEAR_DIALOG => ConfigInbound::ClearDialog,
            // 26.4: the command tree may come in the configuration state too (kept raw, like in
            // play; the play state goes on with it).
            id if Some(id) == super::delta::CONFIG_DECLARE_COMMANDS => {
                wire.commands_raw = Some(ghast_protocol::intern::bytes(&deflate(raw)));
                wire.commands = None;
                return Ok(None);
            }
            id => {
                use ghast_protocol::PacketSet;
                log::debug!(
                    "configuration packet {} (0x{id:02x}, {} B) not handled",
                    cc::ClientboundConfigurationPacket::name_of(id).unwrap_or("?"),
                    raw.body.len()
                );
                return Ok(None);
            }
        }))
    }

    fn write_configuration(
        enc: &mut FrameEncoder,
        out: &ConfigOutbound,
        wire: &mut Wire,
    ) -> Result<(), EncodeError> {
        use configuration::serverbound as cs;
        match out {
            ConfigOutbound::KeepAlive(id) => {
                enc.write_packet(&cs::KeepAlive { keep_alive_id: *id })
            }
            ConfigOutbound::Pong(id) => enc.write_packet(&cs::Pong { id: *id }),
            ConfigOutbound::Finish => enc.write_packet(&cs::FinishConfiguration {}),
            ConfigOutbound::SelectKnownPacks(packs) => enc.write_packet(&cs::SelectKnownPacks {
                packs: packs
                    .iter()
                    .map(|k| cs::SelectKnownPacksPacks {
                        namespace: k.namespace.clone(),
                        id: k.id.clone(),
                        version: k.version.clone(),
                    })
                    .collect(),
            }),
            ConfigOutbound::ResourcePackStatus { id, result } => {
                enc.write_packet(&cs::ResourcePackReceive {
                    uuid: *id,
                    result: *result,
                })
            }
            ConfigOutbound::CookieResponse { key } => enc.write_packet(&cs::CookieResponse {
                key: key.clone(),
                value: wire.cookies.get(key).cloned(),
            }),
            ConfigOutbound::AcceptCodeOfConduct => enc.write_packet(&cs::AcceptCodeOfConduct {}),
            ConfigOutbound::Brand(brand) => {
                let mut data = BytesMut::with_capacity(brand.len() + 1);
                data.put_string(brand)?;
                enc.write_packet(&cs::CustomPayload {
                    channel: ByteString::from_static("minecraft:brand"),
                    data: data.freeze(),
                })
            }
            ConfigOutbound::PluginMessage(m) => enc.write_packet(&cs::CustomPayload {
                channel: ByteString::from(m.channel.as_str()),
                data: m.data.clone(),
            }),
            ConfigOutbound::Settings(s) => enc.write_packet(&cs::Settings {
                locale: ByteString::from(s.locale.to_ascii_lowercase()),
                view_distance: s.view_distance,
                chat_flags: i32::from(s.chat_mode),
                chat_colors: s.chat_colors,
                skin_parts: s.skin_parts,
                main_hand: s.main_hand,
                enable_text_filtering: false,
                enable_server_listing: true,
                particle_status: cs::SettingsParticleStatus::ALL,
            }),
            ConfigOutbound::CustomClickAction { id, payload } => {
                enc.write_packet(&cs::CustomClickAction {
                    id: ByteString::from(id.as_str()),
                    nbt: payload.clone(),
                })
            }
        }
    }

    fn feed_inventory_config(inv: &mut ghast_inventory::Inventory, wire: &mut Wire) {
        // The inventory holds the process's shared copy of the names (`configure_inventory`
        // ran just before); the wire layer's click packets use the same one.
        wire.hash_registries = inv.registries_modern().clone();
        for (tags, body) in wire.inv_config.drain(..) {
            if tags {
                super::inv_on_update_tags(inv, body);
            } else {
                super::inv_on_registry_data(inv, body);
            }
        }
    }

    fn mount_screen_entity(raw: &RawPacket) -> Option<i32> {
        if raw.id != cb::id::OPEN_HORSE_WINDOW {
            return None;
        }
        raw.decode_as::<cb::OpenHorseWindow>()
            .ok()
            .map(|p| p.entity_id)
    }

    fn open_mount_screen(
        inv: &mut ghast_inventory::Inventory,
        raw: &RawPacket,
        mount: Option<(i32, bool, bool)>,
    ) -> Result<(), DecodeError> {
        let p: cb::OpenHorseWindow = raw.decode_as()?;
        match mount {
            Some((ty, saddle, body)) => {
                super::inv_on_mount_screen(inv, p.window_id, p.nb_slots, ty, saddle, body);
                Ok(())
            }
            // An entity the client does not know (spawned before it could see it): the
            // generic screen.
            None => super::inv_apply_raw(inv, raw),
        }
    }

    fn note_registry(raw: &RawPacket, wire: &mut Wire) {
        let Ok(p) = raw.decode_as::<configuration::clientbound::RegistryData>() else {
            return;
        };
        // The inventory keeps only the enchantment registry (the anvil's rules). A copy: the
        // frame buffer the body points into is not kept alive.
        if &*p.id == "minecraft:enchantment" {
            wire.inv_config
                .push((false, Bytes::copy_from_slice(&raw.body)));
        }
        if &*p.id == "minecraft:chat_type" {
            let entry = |(key, data)| ChatType::new(key, data);
            wire.chat_types = (p.entries.iter())
                .map(|e| entry((&*e.key, e.value.as_ref())))
                .collect();
        }
        // Dialogs shown by registry id in play (entries of known packs come without data).
        if &*p.id == "minecraft:dialog" {
            wire.dialogs = Some(std::sync::Arc::new(crate::dialog::DialogRegistry::new(
                p.entries
                    .iter()
                    .map(|e| (e.key.to_string(), e.value.clone())),
            )));
        }
        // Every data-driven registry's names (click hashes of components that name entries).
        wire.hash_registries
            .add(&p.id, p.entries.iter().map(|e| &*e.key));
        // The goat horns' cooldowns: each instrument's `use_duration` sent with its data.
        if &*p.id == "minecraft:instrument" {
            wire.hash_registries
                .set_instrument_seconds(p.entries.iter().map(|e| {
                    let tag = e.value.as_ref()?.parse().ok()??;
                    match tag.as_compound()?.get("use_duration")? {
                        ghast_protocol::nbt::Tag::Float(f) => Some(*f),
                        _ => None,
                    }
                }));
        }
    }

    fn write_configuration_acknowledged(enc: &mut FrameEncoder) -> Result<(), EncodeError> {
        enc.write_packet(&sb::ConfigurationAcknowledged {})
    }

    fn write_configuration_start_replies(
        enc: &mut FrameEncoder,
        wire: &mut Wire,
    ) -> Result<(), EncodeError> {
        // handleConfigurationStart → sendChatAcknowledgement: the offset, if any.
        wire.seen.ack_due = false;
        let count = std::mem::take(&mut wire.seen.offset);
        if count > 0 {
            enc.write_packet(&sb::MessageAcknowledgement { count })?;
        }
        Ok(())
    }

    fn check_command(wire: &mut Wire, command: &str) -> crate::dialog::CommandCheck {
        wire.check_command(command)
    }

    fn prediction_sequence(wire: &Wire) -> Option<i32> {
        Some(wire.sequence)
    }

    fn wire_reply(wire: &mut Wire) -> Result<Option<RawPacket>, EncodeError> {
        if !std::mem::take(&mut wire.seen.ack_due) {
            return Ok(None);
        }
        let count = std::mem::take(&mut wire.seen.offset);
        RawPacket::from_packet(&sb::MessageAcknowledgement { count }).map(Some)
    }

    fn play_filter(interests: Interests) -> PacketFilter {
        let mut f = PacketFilter::none()
            .with(cb::id::KEEP_ALIVE)
            .with(cb::id::PING)
            .with(cb::id::LOGIN)
            .with(cb::id::UPDATE_HEALTH)
            .with(cb::id::UPDATE_TIME)
            .with(cb::id::RESPAWN)
            .with(cb::id::POSITION)
            .with(cb::id::PLAYER_ROTATION)
            .with(cb::id::FACE_PLAYER)
            .with(cb::id::SET_TICKING_STATE)
            .with(cb::id::STEP_TICK)
            .with(cb::id::HELD_ITEM_SLOT)
            .with(cb::id::GAME_STATE_CHANGE)
            .with(cb::id::CAMERA)
            .with(cb::id::OPEN_WINDOW)
            .with(cb::id::OPEN_HORSE_WINDOW)
            .with(cb::id::CLOSE_WINDOW)
            .with(cb::id::WINDOW_ITEMS)
            .with(cb::id::SET_SLOT)
            .with(cb::id::SET_CURSOR_ITEM)
            .with(cb::id::SET_PLAYER_INVENTORY)
            .with(cb::id::CRAFT_PROGRESS_BAR)
            .with(cb::id::ABILITIES)
            .with(cb::id::KICK_DISCONNECT)
            .with(cb::id::DEATH_COMBAT_EVENT)
            .with(cb::id::SPAWN_POSITION)
            .with(cb::id::DAMAGE_EVENT)
            .with(cb::id::ENTITY_STATUS)
            // Item cooldowns (right clicks with a cooling item do nothing on the client).
            .with(cb::id::SET_COOLDOWN)
            .with(cb::id::ENTITY_UPDATE_ATTRIBUTES)
            .with(cb::id::ENTITY_EFFECT)
            .with(cb::id::REMOVE_ENTITY_EFFECT)
            .with(cb::id::ENTITY_VELOCITY)
            .with(cb::id::EXPLOSION)
            .with(cb::id::START_CONFIGURATION)
            .with(cb::id::ADD_RESOURCE_PACK)
            .with(cb::id::REMOVE_RESOURCE_PACK)
            .with(cb::id::COOKIE_REQUEST)
            .with(cb::id::STORE_COOKIE)
            // Signed player messages must be acknowledged even when nobody reads chat.
            .with(cb::id::PLAYER_CHAT)
            // The command tree decides which commands are signed (kept raw until used).
            .with(cb::id::DECLARE_COMMANDS)
            .with(cb::id::TRANSFER);
        // 26.4: explosions push the player with add_entity_motion.
        if let Some(id) = super::delta::ADD_ENTITY_MOTION {
            f.insert(id);
        }
        // 26.1 / 26.2: the server's swing of our own arm, which the client sends back (26.3 has
        // no swing animation).
        if super::SWING_PACKET_ID.is_some() {
            f.insert(cb::id::ANIMATION);
        }
        for &id in super::world::PACKET_IDS {
            f.insert(id);
        }
        // Everything the inventory reads (recipes for the furnace / smithing / stonecutter
        // slots, abilities for creative clicks, experience for the anvil and enchanting).
        for &id in super::inventory_packet_ids() {
            f.insert(id);
        }
        if interests.contains(Interests::TEAMS) {
            f.insert(cb::id::TEAMS);
        }
        if interests.contains(Interests::SCOREBOARD) {
            f.insert(cb::id::SCOREBOARD_OBJECTIVE);
            f.insert(cb::id::SCOREBOARD_SCORE);
            f.insert(cb::id::RESET_SCORE);
            f.insert(cb::id::SCOREBOARD_DISPLAY_OBJECTIVE);
        }
        if interests.contains(Interests::MAPS) {
            f.insert(cb::id::MAP);
        }
        if interests.contains(Interests::CHAT) {
            f.insert(cb::id::SYSTEM_CHAT);
            f.insert(cb::id::PROFILELESS_CHAT);
        }
        if interests.contains(Interests::DIALOGS) {
            f.insert(cb::id::SHOW_DIALOG);
            f.insert(cb::id::CLEAR_DIALOG);
        }
        // Tab-completion answers only follow our own requests.
        f.insert(cb::id::TAB_COMPLETE);
        // The sign editor opens after our own sign placement or click (rare).
        f.insert(cb::id::OPEN_SIGN_ENTITY);
        if interests.contains(Interests::HUD) {
            f.insert(cb::id::BOSS_BAR);
            f.insert(cb::id::SET_TITLE_TEXT);
            f.insert(cb::id::SET_TITLE_SUBTITLE);
            f.insert(cb::id::SET_TITLE_TIME);
            f.insert(cb::id::CLEAR_TITLES);
            f.insert(cb::id::ACTION_BAR);
            f.insert(cb::id::PLAYERLIST_HEADER);
            // overlay system messages show on the action bar
            f.insert(cb::id::SYSTEM_CHAT);
        }
        f
    }

    fn decode_play(raw: &RawPacket, wire: &mut Wire) -> Result<Option<Inbound>, DecodeError> {
        Ok(Some(match raw.id {
            cb::id::KEEP_ALIVE => {
                Inbound::KeepAlive(raw.decode_as::<cb::KeepAlive>()?.keep_alive_id)
            }
            cb::id::PING => Inbound::Ping(raw.decode_as::<cb::Ping>()?.id),
            // (26.3+: passes the filter only while we sleep, and for an entity tracker)
            cb::id::ANIMATION => return crate::version::animation(raw, super::WAKE_UP_ANIMATION),
            cb::id::CAMERA => return crate::version::set_camera(raw),
            cb::id::LOGIN => {
                let p: cb::Login = raw.decode_as()?;
                let w = &p.world_state;
                wire.new_level(&w.name);
                wire.next_chat_index = 0;
                wire.seen = LastSeen::default();
                // handleLogin: no chat session until the key pair is set again; a new
                // LocalPlayer (permission level 0 until the server's entity event).
                wire.chat = None;
                wire.entity_id = p.entity_id;
                wire.op_level = 0;
                wire.online_mode = super::login_online_mode(&p);
                Inbound::JoinGame(JoinGame {
                    entity_id: p.entity_id,
                    game_mode: GameMode::from_wire(w.gamemode.0 as u8),
                    dimension: w.name.to_string(),
                    hardcore: p.is_hardcore,
                    dimension_nbt: None,
                    respawn_screen: p.enable_respawn_screen,
                })
            }
            cb::id::RESPAWN => {
                let p: cb::Respawn = raw.decode_as()?;
                let w = &p.world_state;
                if *w.name != *wire.dimension {
                    wire.new_level(&w.name);
                }
                Inbound::Respawn {
                    dimension: w.name.to_string(),
                    game_mode: GameMode::from_wire(w.gamemode.0 as u8),
                    keep: p.copy_metadata,
                }
            }
            cb::id::SYSTEM_CHAT => {
                let p: cb::SystemChat = raw.decode_as()?;
                Inbound::Chat(ChatMessage::from_component(
                    &p.content,
                    if p.is_action_bar {
                        ChatPosition::ActionBar
                    } else {
                        ChatPosition::System
                    },
                    None,
                ))
            }
            cb::id::PLAYER_CHAT => {
                let p: cb::PlayerChat = raw.decode_as()?;
                if p.global_index != wire.next_chat_index {
                    log::warn!(
                        "player chat index {} (expected {}): vanilla disconnects here",
                        p.global_index,
                        wire.next_chat_index
                    );
                }
                wire.next_chat_index = p.global_index.wrapping_add(1);
                if let Some(sig) = p.signature.clone() {
                    wire.seen.add(sig, true);
                }
                let content = match p.unsigned_chat_content {
                    Some(c) => c,
                    None => {
                        let text = ghast_protocol::nbt::Tag::String(p.plain_message.to_string());
                        AnonNbt::from_tag(&text).unwrap_or(AnonNbt::END)
                    }
                };
                player_chat(
                    &p.r#type,
                    &wire.chat_types,
                    &p.network_name,
                    &content,
                    p.network_target_name.as_ref(),
                    Some(p.sender_uuid),
                )
            }
            cb::id::PROFILELESS_CHAT => {
                let p: cb::ProfilelessChat = raw.decode_as()?;
                player_chat(
                    &p.r#type,
                    &wire.chat_types,
                    &p.name,
                    &p.message,
                    p.target.as_ref(),
                    None,
                )
            }
            cb::id::UPDATE_HEALTH => {
                let p: cb::UpdateHealth = raw.decode_as()?;
                Inbound::Health(Health {
                    health: p.health,
                    food: p.food,
                    saturation: p.food_saturation,
                    ..Health::default()
                })
            }
            cb::id::POSITION => {
                let p: cb::Position = raw.decode_as()?;
                Inbound::Teleport(Teleport {
                    x: p.x,
                    y: p.y,
                    z: p.z,
                    yaw: p.yaw,
                    pitch: p.pitch,
                    flags: (p.flags.0 & 0x1f) as i8,
                    teleport_id: Some(p.teleport_id),
                    relative: p.flags.0,
                    delta: Vec3::new(p.dx, p.dy, p.dz),
                })
            }
            cb::id::PLAYER_ROTATION => {
                let p: cb::PlayerRotation = raw.decode_as()?;
                Inbound::Rotate {
                    yaw: p.yaw,
                    pitch: p.pitch,
                    relative_yaw: p.relative_yaw,
                    relative_pitch: p.relative_pitch,
                }
            }
            cb::id::FACE_PLAYER => {
                let p: cb::FacePlayer = raw.decode_as()?;
                Inbound::FaceAt {
                    from_eyes: p.feet_eyes == 1,
                    target: [p.x, p.y, p.z],
                    entity: p
                        .entity_id
                        .filter(|_| p.is_entity)
                        .map(|id| (id, p.entity_feet_eyes == Some(1))),
                }
            }
            cb::id::SET_TICKING_STATE => {
                let p: cb::SetTickingState = raw.decode_as()?;
                Inbound::TickingState {
                    rate: p.tick_rate,
                    frozen: p.is_frozen,
                }
            }
            cb::id::STEP_TICK => Inbound::TickingStep(raw.decode_as::<cb::StepTick>()?.tick_steps),
            cb::id::UPDATE_TIME => {
                Inbound::Time(crate::common::TimeUpdate::decode_modern(&raw.body)?)
            }
            cb::id::HELD_ITEM_SLOT => {
                Inbound::HeldSlot(raw.decode_as::<cb::HeldItemSlot>()?.slot as i8)
            }
            cb::id::GAME_STATE_CHANGE => {
                let p: cb::GameStateChange = raw.decode_as()?;
                Inbound::GameState {
                    reason: p.reason.0,
                    value: p.game_mode,
                }
            }
            cb::id::OPEN_WINDOW => {
                Inbound::OpenWindow(raw.decode_as::<cb::OpenWindow>()?.window_id)
            }
            cb::id::CLOSE_WINDOW => {
                Inbound::CloseWindow(raw.decode_as::<cb::CloseWindow>()?.window_id)
            }
            cb::id::ABILITIES => {
                let p: cb::Abilities = raw.decode_as()?;
                Inbound::Abilities(Abilities {
                    flags: p.flags,
                    flying_speed: p.flying_speed,
                    walking_speed: p.walking_speed,
                })
            }
            cb::id::KICK_DISCONNECT => {
                let p: cb::KickDisconnect = raw.decode_as()?;
                Inbound::Disconnect(ByteString::from(nbt_to_json(&p.reason)))
            }
            cb::id::ENTITY_VELOCITY => {
                let p: cb::EntityVelocity = raw.decode_as()?;
                let [x, y, z] = p.velocity.to_vec3();
                Inbound::Velocity {
                    entity_id: p.entity_id,
                    motion: Vec3::new(x, y, z),
                }
            }
            cb::id::EXPLOSION => {
                let p: cb::Explosion = raw.decode_as()?;
                let Some(k) = super::delta::explosion_knockback(&p) else {
                    return Ok(None);
                };
                Inbound::ExplosionPush(k)
            }
            cb::id::ENTITY_UPDATE_ATTRIBUTES => {
                let p: cb::EntityUpdateAttributes = raw.decode_as()?;
                let own = p.entity_id == wire.entity_id;
                let attributes: Vec<AttributeUpdate> = p
                    .properties
                    .iter()
                    .filter_map(|a| {
                        let label = a.key.name();
                        let shown = || {
                            own.then(|| known_attribute(label, HUD_ATTRIBUTES))
                                .flatten()
                        };
                        Some(AttributeUpdate {
                            name: attribute_name(label).or_else(shown)?,
                            base: a.value,
                            modifiers: a
                                .modifiers
                                .iter()
                                .map(|m| (m.uuid.clone(), m.amount, m.operation))
                                .collect(),
                        })
                    })
                    .collect();
                if attributes.is_empty() {
                    return Ok(None);
                }
                Inbound::Attributes {
                    entity_id: p.entity_id,
                    attributes,
                }
            }
            cb::id::EXPERIENCE => {
                let p: cb::Experience = raw.decode_as()?;
                Inbound::Experience(crate::common::Experience::new(
                    p.level,
                    p.experience_bar,
                    p.total_experience,
                ))
            }
            cb::id::ENTITY_EFFECT => {
                let p: cb::EntityEffect = raw.decode_as()?;
                // Registry ids are 0-based; the core uses the classic 1-based effect numbers.
                Inbound::EffectApplied(crate::common::StatusEffect {
                    entity_id: p.entity_id,
                    id: p.effect_id.saturating_add(1),
                    amplifier: p.amplifier.clamp(0, 255) as i16,
                    duration: p.duration,
                    flags: p.flags,
                })
            }
            cb::id::REMOVE_ENTITY_EFFECT => {
                let p: cb::RemoveEntityEffect = raw.decode_as()?;
                Inbound::EffectRemoved {
                    entity_id: p.entity_id,
                    id: p.effect_id.saturating_add(1),
                }
            }
            cb::id::ENTITY_STATUS => {
                let p: cb::EntityStatus = raw.decode_as()?;
                if p.entity_id == wire.entity_id && (24..=28).contains(&p.entity_status) {
                    wire.op_level = (p.entity_status - 24) as u8;
                }
                Inbound::EntityStatus {
                    entity_id: p.entity_id,
                    status: p.entity_status,
                }
            }
            cb::id::SET_COOLDOWN => {
                let p: cb::SetCooldown = raw.decode_as()?;
                Inbound::ItemCooldown {
                    key: crate::cooldown::CooldownKey::Group(crate::cooldown::identifier(
                        &p.cooldown_group,
                    )),
                    ticks: p.cooldown_ticks,
                }
            }
            cb::id::DEATH_COMBAT_EVENT => {
                let p: cb::DeathCombatEvent = raw.decode_as()?;
                Inbound::Death(crate::common::Death {
                    entity_id: p.player_id,
                    // 1.20+: the packet has no killer.
                    killer_id: None,
                    message: ChatMessage::from_component(&p.message, ChatPosition::System, None),
                })
            }
            cb::id::SPAWN_POSITION => {
                let p: cb::SpawnPosition = raw.decode_as()?;
                Inbound::SpawnPoint(crate::common::SpawnPoint {
                    pos: p.global_pos.location,
                    yaw: p.yaw,
                    pitch: p.pitch,
                    dimension: Some(p.global_pos.dimension_name.to_string()),
                })
            }
            cb::id::DAMAGE_EVENT => {
                let p: cb::DamageEvent = raw.decode_as()?;
                // The cause and direct ids are written + 1 (0: none); the generated reader
                // keeps the wire value.
                let opt = |v: i32| (v > 0).then(|| v - 1);
                Inbound::Damage(crate::common::Hurt::from_damage(
                    p.entity_id,
                    p.source_type_id,
                    opt(p.source_cause_id),
                    opt(p.source_direct_id),
                ))
            }
            cb::id::CHUNK_BATCH_START => Inbound::ChunkBatchStart,
            cb::id::CHUNK_BATCH_FINISHED => {
                Inbound::ChunkBatchFinished(raw.decode_as::<cb::ChunkBatchFinished>()?.batch_size)
            }
            cb::id::START_CONFIGURATION => Inbound::StartConfiguration,
            cb::id::ADD_RESOURCE_PACK => {
                let p: cb::AddResourcePack = raw.decode_as()?;
                Inbound::ResourcePackPush(Box::new(pack_offer(
                    p.uuid,
                    &p.url,
                    &p.hash,
                    p.forced,
                    p.prompt_message.as_ref(),
                )))
            }
            cb::id::REMOVE_RESOURCE_PACK => {
                Inbound::ResourcePackPop(raw.decode_as::<cb::RemoveResourcePack>()?.uuid)
            }
            cb::id::COOKIE_REQUEST => {
                Inbound::CookieRequest(raw.decode_as::<cb::CookieRequest>()?.cookie)
            }
            cb::id::STORE_COOKIE => {
                let p: cb::StoreCookie = raw.decode_as()?;
                wire.cookies.insert(p.key, p.value);
                return Ok(None);
            }
            cb::id::TRANSFER => {
                let p: cb::Transfer = raw.decode_as()?;
                wire.transfer_properties = super::delta::play_transfer_properties(&p);
                Inbound::Transfer {
                    host: p.host.to_string(),
                    port: u16::try_from(p.port).unwrap_or(25565),
                }
            }
            cb::id::SHOW_DIALOG => {
                use ghast_protocol::types::Holder;
                let reg = wire.dialogs.as_ref();
                Inbound::ShowDialog(std::sync::Arc::new(
                    match raw.decode_as::<cb::ShowDialog>()?.dialog {
                        Holder::Inline(n) => crate::dialog::decode(&n, reg),
                        Holder::Id(id) => crate::dialog::decode_reference(id, reg),
                    },
                ))
            }
            cb::id::CLEAR_DIALOG => Inbound::ClearDialog,
            cb::id::DECLARE_COMMANDS => {
                // Kept raw: parsed only when a command is sent.
                wire.commands_raw = Some(ghast_protocol::intern::bytes(&deflate(raw)));
                wire.commands = None;
                return Ok(None);
            }
            cb::id::BOSS_BAR => {
                use crate::hud::{BossBar, BossBarColor, BossBarOp, BossBarStyle, Text};
                let p: cb::BossBar = raw.decode_as()?;
                let id = p.entity_uuid;
                let style = || {
                    Some((
                        BossBarColor::from_wire(p.color?)?,
                        BossBarStyle::from_wire(p.dividers?)?,
                    ))
                };
                let text = || {
                    p.title
                        .clone()
                        .map_or_else(|| Text::from_text(""), Text::from_nbt)
                };
                let f = p.flags.unwrap_or(0);
                Inbound::BossBar(match p.action {
                    0 => {
                        let Some((color, style)) = style() else {
                            return Ok(None);
                        };
                        let mut bar =
                            BossBar::new(id, text(), p.health.unwrap_or(0.0), color, style);
                        bar.darken_screen = f & 1 != 0;
                        bar.play_music = f & 2 != 0;
                        bar.create_fog = f & 4 != 0;
                        BossBarOp::Add(bar)
                    }
                    1 => BossBarOp::Remove(id),
                    2 => BossBarOp::Progress(id, p.health.unwrap_or(0.0)),
                    3 => BossBarOp::Title(id, text()),
                    4 => {
                        let Some((color, style)) = style() else {
                            return Ok(None);
                        };
                        BossBarOp::Style { id, color, style }
                    }
                    5 => BossBarOp::Flags {
                        id,
                        darken_screen: f & 1 != 0,
                        play_music: f & 2 != 0,
                        create_fog: Some(f & 4 != 0),
                    },
                    _ => return Ok(None),
                })
            }
            cb::id::SET_TITLE_TEXT => Inbound::Title(crate::hud::TitleOp::Title(
                crate::hud::Text::from_nbt(raw.decode_as::<cb::SetTitleText>()?.text),
            )),
            cb::id::SET_TITLE_SUBTITLE => Inbound::Title(crate::hud::TitleOp::Subtitle(
                crate::hud::Text::from_nbt(raw.decode_as::<cb::SetTitleSubtitle>()?.text),
            )),
            cb::id::SET_TITLE_TIME => {
                let p: cb::SetTitleTime = raw.decode_as()?;
                Inbound::Title(crate::hud::TitleOp::Times(crate::hud::TitleTimes::new(
                    p.fade_in, p.stay, p.fade_out,
                )))
            }
            cb::id::CLEAR_TITLES => Inbound::Title(if raw.decode_as::<cb::ClearTitles>()?.reset {
                crate::hud::TitleOp::Reset
            } else {
                crate::hud::TitleOp::Clear
            }),
            cb::id::ACTION_BAR => Inbound::ActionBar(crate::hud::Text::from_nbt(
                raw.decode_as::<cb::ActionBar>()?.text,
            )),
            // handleTabListCustomisation: an empty text (`getString`) is no header.
            cb::id::PLAYERLIST_HEADER => {
                let p: cb::PlayerlistHeader = raw.decode_as()?;
                let part =
                    |n: AnonNbt| Some(crate::hud::Text::from_nbt(n)).filter(|t| !t.is_empty());
                Inbound::TabList {
                    header: part(p.header),
                    footer: part(p.footer),
                }
            }
            cb::id::OPEN_SIGN_ENTITY => Inbound::OpenSign(super::decode_open_sign(raw)?),
            cb::id::TAB_COMPLETE => {
                let p: cb::TabComplete = raw.decode_as()?;
                Inbound::TabComplete(crate::hud::TabCompleteResponse::new(
                    Some(p.transaction_id),
                    Some((p.start, p.length)),
                    p.matches
                        .iter()
                        .map(|m| {
                            crate::hud::Suggestion::new(
                                m.r#match.to_string(),
                                m.tooltip.clone().map(crate::hud::Text::from_nbt),
                            )
                        })
                        .collect(),
                ))
            }
            cb::id::TEAMS => Inbound::Teams(crate::teams::TeamsPacket::new(
                raw.body.clone(),
                super::TEAMS_LAYOUT,
            )),
            cb::id::SCOREBOARD_OBJECTIVE => {
                crate::scoreboard::inbound(raw, crate::scoreboard::Kind::Objective, SCORE)
            }
            cb::id::SCOREBOARD_SCORE => {
                crate::scoreboard::inbound(raw, crate::scoreboard::Kind::Score, SCORE)
            }
            cb::id::RESET_SCORE => {
                crate::scoreboard::inbound(raw, crate::scoreboard::Kind::Reset, SCORE)
            }
            cb::id::SCOREBOARD_DISPLAY_OBJECTIVE => {
                crate::scoreboard::inbound(raw, crate::scoreboard::Kind::Display, SCORE)
            }
            cb::id::MAP => crate::maps::inbound(raw, crate::maps::Layout::V26, MAP_PALETTE),
            // 26.4 add_entity_motion: an impulse on the entity's motion.
            id if Some(id) == super::delta::ADD_ENTITY_MOTION => {
                let (entity_id, impulse) = super::delta::decode_add_motion(raw)?;
                Inbound::AddVelocity { entity_id, impulse }
            }
            _ => return Ok(None),
        }))
    }

    #[inline]
    fn online_mode(wire: &Wire, encrypted: bool) -> bool {
        wire.online_mode.unwrap_or(encrypted)
    }

    fn begin_chat_session(
        wire: &mut Wire,
        keys: &std::sync::Arc<ghast_auth::chat::ProfileKeys>,
        profile_id: uuid::Uuid,
    ) -> bool {
        // setKeyPair: a new session unless the same key pair is already in use.
        if wire
            .chat
            .as_ref()
            .is_some_and(|s| std::sync::Arc::ptr_eq(&s.keys, keys))
        {
            return false;
        }
        wire.chat = Some(ChatSession {
            keys: keys.clone(),
            chain: ghast_auth::chat::SignedMessageChain::new(profile_id, random_uuid()),
        });
        true
    }

    const INVENTORY: ghast_inventory::Version = super::INVENTORY;

    fn inventory_packet(
        inv: &mut ghast_inventory::Inventory,
        raw: &RawPacket,
    ) -> Result<Option<ghast_inventory::Outgoing>, DecodeError> {
        // Slots keep their components as bytes (structural skip); no confirms since 1.17.
        if (raw.id == cb::id::LOGIN
            || raw.id == cb::id::RESPAWN
            || super::inventory_packet_ids().contains(&raw.id))
            // The mount screen needs the entity (ClientVersion::open_mount_screen).
            && raw.id != cb::id::OPEN_HORSE_WINDOW
        {
            // handleRespawn: a container still open is closed with its packet before the new
            // player exists (`hasContainerOpen`: not the player's own inventory).
            if raw.id == cb::id::RESPAWN {
                let open = inv.window().map(|w| w.id());
                super::inv_apply_raw(inv, raw)?;
                return Ok(open.map(|id| ghast_inventory::Outgoing::CloseWindow(id as u8)));
            }
            super::inv_apply_raw(inv, raw)?;
            // CreativeInventoryListener.slotChanged → handleCreativeModeItemAdd: the open creative
            // screen answers each window 0 slot the server sets, while the packet is handled.
            let echo = super::inv_take_creative_echo(inv);
            if !echo.is_empty() {
                return Ok(Some(ghast_inventory::Outgoing::Creative(echo)));
            }
        }
        Ok(None)
    }

    fn configure_inventory(inv: &mut ghast_inventory::Inventory, wire: &Wire) {
        super::inv_set_registries(inv, wire.hash_registries.clone());
    }

    fn write_play(
        enc: &mut FrameEncoder,
        out: &Outbound,
        wire: &mut Wire,
    ) -> Result<(), EncodeError> {
        let flags = |on_ground: bool, horizontal_collision: bool| {
            let mut f = sb::MovementFlags(0);
            if on_ground {
                f = f.with(sb::MovementFlags::ON_GROUND);
            }
            if horizontal_collision {
                f = f.with(sb::MovementFlags::HAS_HORIZONTAL_COLLISION);
            }
            f
        };
        match out {
            Outbound::KeepAlive(id) => enc.write_packet(&sb::KeepAlive { keep_alive_id: *id }),
            Outbound::TeleportConfirm(teleport_id) => {
                super::write_teleport_confirm(enc, *teleport_id, None)
            }
            Outbound::TeleportConfirmPose {
                id,
                pos,
                yaw,
                pitch,
            } => super::write_teleport_confirm(enc, *id, Some((*pos, *yaw, *pitch))),
            Outbound::Move(m) => match *m {
                MovePacket::Flying {
                    on_ground,
                    horizontal_collision,
                } => enc.write_packet(&sb::Flying {
                    flags: flags(on_ground, horizontal_collision),
                }),
                MovePacket::Position {
                    pos,
                    on_ground,
                    horizontal_collision,
                } => enc.write_packet(&sb::Position {
                    x: pos.x,
                    y: pos.y,
                    z: pos.z,
                    flags: flags(on_ground, horizontal_collision),
                }),
                MovePacket::Look {
                    yaw,
                    pitch,
                    on_ground,
                    horizontal_collision,
                } => {
                    wire.last_look = (yaw, pitch);
                    enc.write_packet(&sb::Look {
                        yaw,
                        pitch,
                        flags: flags(on_ground, horizontal_collision),
                    })
                }
                MovePacket::PositionLook {
                    pos,
                    yaw,
                    pitch,
                    on_ground,
                    horizontal_collision,
                } => {
                    wire.last_look = (yaw, pitch);
                    enc.write_packet(&sb::PositionLook {
                        x: pos.x,
                        y: pos.y,
                        z: pos.z,
                        yaw,
                        pitch,
                        flags: flags(on_ground, horizontal_collision),
                    })
                }
            },
            Outbound::VehicleMove {
                pos,
                yaw,
                pitch,
                on_ground,
            } => enc.write_packet(&sb::VehicleMove {
                x: pos.x,
                y: pos.y,
                z: pos.z,
                yaw: *yaw,
                pitch: *pitch,
                on_ground: *on_ground,
            }),
            Outbound::SteerBoat { left, right } => enc.write_packet(&sb::SteerBoat {
                left_paddle: *left,
                right_paddle: *right,
            }),
            // 1.9 - 1.21.1 only (26.x sends player_input).
            Outbound::SteerVehicle { .. } => Ok(()),
            Outbound::LookAnswer { yaw, pitch } => {
                wire.last_look = (*yaw, *pitch);
                enc.write_packet(&sb::Look {
                    yaw: *yaw,
                    pitch: *pitch,
                    flags: flags(false, false),
                })
            }
            Outbound::EntityAction { entity_id, action } => {
                let action_id = match action {
                    EntityAction::StartSprinting => sb::EntityActionActionId::START_SPRINTING,
                    EntityAction::StopSprinting => sb::EntityActionActionId::STOP_SPRINTING,
                    EntityAction::StartFallFlying => sb::EntityActionActionId::START_FALL_FLYING,
                    EntityAction::StopRidingJump => sb::EntityActionActionId::STOP_RIDING_JUMP,
                    EntityAction::LeaveBed => sb::EntityActionActionId::STOP_SLEEPING,
                    // Sneaking is part of `player_input` since 1.21.2.
                    _ => return Ok(()),
                };
                enc.write_packet(&sb::EntityAction {
                    entity_id: *entity_id,
                    action_id,
                    jump_boost: 0,
                })
            }
            Outbound::RidingJump {
                entity_id,
                strength,
            } => enc.write_packet(&sb::EntityAction {
                entity_id: *entity_id,
                action_id: sb::EntityActionActionId::START_RIDING_JUMP,
                jump_boost: *strength,
            }),
            Outbound::PlayerInput(c) => {
                let mut i = sb::PlayerInputInputs(0);
                for (on, bit) in [
                    (c.forward, sb::PlayerInputInputs::FORWARD),
                    (c.back, sb::PlayerInputInputs::BACKWARD),
                    (c.left, sb::PlayerInputInputs::LEFT),
                    (c.right, sb::PlayerInputInputs::RIGHT),
                    (c.jump, sb::PlayerInputInputs::JUMP),
                    (c.sneak, sb::PlayerInputInputs::SHIFT),
                    (c.sprint, sb::PlayerInputInputs::SPRINT),
                ] {
                    if on {
                        i = sb::PlayerInputInputs(i.0 | bit.0);
                    }
                }
                enc.write_packet(&sb::PlayerInput { inputs: i })
            }
            Outbound::TickEnd => enc.write_packet(&sb::TickEnd {}),
            Outbound::PlayerLoaded => enc.write_packet(&sb::PlayerLoaded {}),
            Outbound::ChunkBatchReceived(chunks_per_tick) => {
                enc.write_packet(&sb::ChunkBatchReceived {
                    chunks_per_tick: *chunks_per_tick,
                })
            }
            Outbound::Pong(id) => enc.write_packet(&sb::Pong { id: *id }),
            Outbound::Raw(p) => enc.write_raw(p),
            Outbound::CustomClickAction { id, payload } => {
                enc.write_packet(&sb::CustomClickAction {
                    id: ByteString::from(id.as_str()),
                    nbt: payload.clone(),
                })
            }
            // sendUnattendedCommand: always the unsigned packet.
            Outbound::DialogCommand(command) => enc.write_packet(&sb::ChatCommand {
                command: ByteString::from(command.as_str()),
            }),
            Outbound::Chat(text) => match text.strip_prefix('/') {
                Some(command) => wire.write_command(enc, command),
                None => wire.write_chat(enc, text),
            },
            Outbound::ChatSessionUpdate => match &wire.chat {
                Some(s) => enc.write_packet(&sb::ChatSessionUpdate {
                    session_uuid: s.chain.session_id(),
                    expire_time: s.keys.expires_at_millis(),
                    public_key: Bytes::copy_from_slice(s.keys.public_key_der()),
                    signature: Bytes::copy_from_slice(s.keys.key_signature()),
                }),
                None => Ok(()),
            },
            Outbound::TabComplete { id, text, .. } => enc.write_packet(&sb::TabComplete {
                transaction_id: *id,
                text: ByteString::from(text.as_str()),
            }),
            Outbound::EditBook(b) => enc.write_packet(&sb::EditBook {
                // ServerboundEditBookPacket(slot, pages, title)
                hand: b.slot,
                pages: b
                    .pages
                    .iter()
                    .map(|p| ByteString::from(p.as_str()))
                    .collect(),
                title: b.title.as_deref().map(ByteString::from),
            }),
            Outbound::UpdateSign { pos, front, lines } => {
                super::write_update_sign(enc, *pos, *front, lines)
            }
            Outbound::Respawn => enc.write_packet(&sb::ClientCommand {
                action_id: sb::ClientCommandActionId::PERFORM_RESPAWN,
            }),
            Outbound::Abilities { flags, .. } => enc.write_packet(&sb::Abilities { flags: *flags }),
            Outbound::HeldSlot(slot) => enc.write_packet(&sb::HeldItemSlot { slot_id: *slot }),
            Outbound::Swing => super::write_swing(enc, false),
            Outbound::SwingOffHand => super::write_swing(enc, true),
            Outbound::Punch => super::write_punch(enc),
            Outbound::Spectate(entity) => super::write_spectate(enc, *entity),
            Outbound::Dig { status, pos, face } => {
                use crate::common::DigStatus;
                // Start and finish are predictions (a new sequence); abort and release are not.
                let sequence = match status {
                    DigStatus::Start | DigStatus::Finish => wire.next_sequence(),
                    _ => 0,
                };
                enc.write_packet(&sb::BlockDig {
                    status: super::dig_status_id(*status),
                    location: *pos,
                    face: face.id(),
                    sequence,
                })
            }
            Outbound::Place {
                pos,
                face,
                cursor,
                off_hand,
                ..
            }
            | Outbound::PlaceInside {
                pos,
                face,
                cursor,
                off_hand,
                ..
            } => {
                let sequence = wire.next_sequence();
                enc.write_packet(&sb::BlockPlace {
                    hand: sb::BlockPlaceHand(i32::from(*off_hand)),
                    location: *pos,
                    direction: i32::from(face.id()),
                    cursor_x: cursor.x as f32,
                    cursor_y: cursor.y as f32,
                    cursor_z: cursor.z as f32,
                    inside_block: matches!(out, Outbound::PlaceInside { .. }),
                    world_border_hit: false,
                    sequence,
                })
            }
            Outbound::UseItem { off_hand, .. } => {
                let sequence = wire.next_sequence();
                let (yaw, pitch) = wire.tick_look.unwrap_or(wire.last_look);
                enc.write_packet(&sb::UseItem {
                    hand: sb::UseItemHand(i32::from(*off_hand)),
                    sequence,
                    rotation: super::proto::types::Vec2f { x: yaw, y: pitch },
                })
            }
            Outbound::UseEntity {
                target,
                action,
                off_hand,
                sneaking,
            } => match action {
                crate::common::EntityUse::Attack => {
                    enc.write_packet(&sb::Attack { entity_id: *target })
                }
                crate::common::EntityUse::InteractAt(v) => enc.write_packet(&sb::UseEntity {
                    target: *target,
                    hand: sb::UseEntityHand(i32::from(*off_hand)),
                    location: LpVec3::from_vec3([v.x, v.y, v.z]),
                    sneaking: *sneaking,
                }),
                // 26.1 has one interaction packet, sent with its hit location (`InteractAt`).
                _ => Ok(()),
            },
            Outbound::Settings(s) => enc.write_packet(&sb::Settings {
                locale: ByteString::from(s.locale.to_ascii_lowercase()),
                view_distance: s.view_distance,
                chat_flags: i32::from(s.chat_mode),
                chat_colors: s.chat_colors,
                skin_parts: s.skin_parts,
                main_hand: s.main_hand,
                enable_text_filtering: false,
                enable_server_listing: true,
                particle_status: sb::SettingsParticleStatus::ALL,
            }),
            Outbound::Brand(brand) => {
                let mut data = BytesMut::with_capacity(brand.len() + 1);
                data.put_string(brand)?;
                enc.write_packet(&sb::CustomPayload {
                    channel: ByteString::from_static("minecraft:brand"),
                    data: data.freeze(),
                })
            }
            Outbound::PluginMessage(m) => enc.write_packet(&sb::CustomPayload {
                channel: ByteString::from(m.channel.as_str()),
                data: m.data.clone(),
            }),
            Outbound::ResourcePackStatus { id, result } => {
                enc.write_packet(&sb::ResourcePackReceive {
                    uuid: *id,
                    result: *result,
                })
            }
            Outbound::CookieResponse { key, value } => enc.write_packet(&sb::CookieResponse {
                key: key.clone(),
                value: value.clone().or_else(|| wire.cookies.get(key).cloned()),
            }),
            // Only the window packets' encoders (write_set would link every packet's).
            Outbound::Inventory(o) => match super::inv_packet(o, &wire.hash_registries) {
                Some(sb::ServerboundPlayPacket::WindowClick(p)) => {
                    // Every stack the click drops swings the arm first (ServerboundSwingPacket
                    // from LocalPlayer.drop / the slot's throw), then the click goes out.
                    if let ghast_inventory::Outgoing::ContainerClick(c) = o {
                        for _ in 0..c.swings {
                            super::write_swing(enc, false)?;
                        }
                    }
                    enc.write_packet(&p)
                }
                Some(sb::ServerboundPlayPacket::CloseWindow(p)) => enc.write_packet(&p),
                Some(sb::ServerboundPlayPacket::NameItem(p)) => enc.write_packet(&p),
                Some(sb::ServerboundPlayPacket::EnchantItem(p)) => enc.write_packet(&p),
                Some(sb::ServerboundPlayPacket::SelectTrade(p)) => enc.write_packet(&p),
                None => match o {
                    // The creative screen: swings and set_creative_mode_slot, in order.
                    ghast_inventory::Outgoing::Creative(list) => {
                        for c in list {
                            match super::inv_creative_packet(c) {
                                Some(sb::ServerboundPlayPacket::SetCreativeSlot(p)) => {
                                    enc.write_packet(&p)?;
                                }
                                // the swing (26.1, 26.2; 26.3 has none)
                                Some(_) => super::write_swing(enc, false)?,
                                None => {}
                            }
                        }
                        Ok(())
                    }
                    _ => Ok(()),
                },
                _ => Ok(()),
            },
            // No transactions since 1.17.
            Outbound::Transaction { .. } => Ok(()),
        }
    }

    fn apply_teleport(pose: &mut Pose, t: &Teleport) {
        // The physics applies 26.1 teleports (relative deltas included); this keeps the
        // position / rotation rules for callers without a world.
        let (yaw, pitch) = teleport_target(pose, t);
        pose.yaw = yaw;
        pose.pitch = pitch.clamp(-90.0, 90.0);
    }
}

impl crate::version::HasSim for Marker {
    type Sim = super::Sim;
    fn new_sim(opts: &crate::sim::SimOptions) -> Self::Sim {
        super::Sim::with(opts)
    }
}

#[cfg(test)]
#[path = "modern_chat_golden.rs"]
pub(super) mod chat_golden;

/// The version-free command tree from this protocol's `declare_commands` packet.
fn command_tree(p: &cb::DeclareCommands) -> Option<crate::version::commands::CommandTree> {
    use super::proto::types::CommandNodeExtraNodeData;
    use crate::version::commands::{CommandTree, Node, Reader};
    let n = p.nodes.len();
    let index = |i: i32| u32::try_from(i).ok().filter(|&i| (i as usize) < n);
    let mut nodes = Vec::with_capacity(n);
    for node in &p.nodes {
        let (name, reader): (Box<str>, Reader) = match &node.extra_node_data {
            CommandNodeExtraNodeData::Case1(l) => ((&*l.name).into(), Reader::Balanced),
            CommandNodeExtraNodeData::Case2(a) => ((&*a.name).into(), super::delta::reader_for(a)),
            _ => ("".into(), Reader::Balanced),
        };
        nodes.push(Node {
            kind: node.flags.command_node_type,
            name,
            reader,
            children: node.children.iter().filter_map(|&c| index(c)).collect(),
            redirect: node.redirect_node.and_then(index),
            executable: node.flags.has_command != 0,
            restricted: node.flags.allows_restricted != 0,
        });
    }
    Some(CommandTree::new(nodes, index(p.root_index)?))
}

/// A packet kept for later as one compressed frame (the protocol's own deflate).
fn deflate(raw: &RawPacket) -> Box<[u8]> {
    let mut enc = FrameEncoder::new();
    enc.set_compression(0);
    match enc.write_raw(raw) {
        Ok(()) => enc.pending().into(),
        Err(_) => Box::default(),
    }
}

/// The packet [`deflate`] kept (`None` when corrupt: the tree then stays unknown).
fn inflate(z: &[u8]) -> Option<RawPacket> {
    let mut dec = ghast_protocol::FrameDecoder::new();
    dec.set_compression(0);
    dec.push(z);
    dec.next_packet().ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_seen_checksum_and_bits() {
        let mut t = LastSeen::default();
        // Nothing seen: checksum 1, no bits.
        assert_eq!(t.update(), (0, [0; 3], 1));
        t.add(Bytes::from_static(&[1, 2, 3]), true);
        t.add(Bytes::from_static(&[1, 2, 3]), true); // the same message again is ignored
        t.add(Bytes::from_static(&[200]), true);
        let (offset, bits, checksum) = t.update();
        assert_eq!(offset, 2);
        // The ring starts at the tail: the two entries are the last two slots.
        assert_eq!(bits, [0, 0, 0b1100]);
        let h1 = java_array_hash(&[1, 2, 3]);
        let h2 = java_array_hash(&[200]);
        // checksum = 1; then 31 * checksum + hash per entry, oldest first.
        let c = 31i32.wrapping_add(h1).wrapping_mul(31).wrapping_add(h2);
        assert_eq!(checksum, if c as u8 == 0 { 1 } else { c as u8 });
        // Arrays.hashCode([1,2,3]) = 30817.
        assert_eq!(h1, 30817);
    }

    /// The creative screen: a drop click writes its swing and set_creative_mode_slot packets;
    /// a slot the server sets while the screen is open is echoed back at once.
    #[test]
    fn creative_screen_packets_and_echo() {
        use ghast_inventory::{Click, Inventory, Outgoing, Stack};
        let mut inv = Inventory::new(super::super::INVENTORY).unwrap();
        super::super::inv_set_creative(&mut inv, true);
        let stone = inv::item_id("stone").unwrap();
        let mut w0 = vec![None; 46];
        w0[36] = Some(Stack::new(stone, 64, 0));
        super::super::inv_on_window_items(&mut inv, 0, 1, w0, None);
        inv.tick();
        let open = inv.open_inventory().unwrap();
        assert!(matches!(open, Some(Outgoing::Creative(_))));
        inv.tick();
        let o = inv
            .click(Click::Drop {
                slot: 36,
                all: false,
            })
            .unwrap();
        let mut enc = FrameEncoder::new();
        let mut wire = Wire::default();
        Marker::write_play(&mut enc, &Outbound::Inventory(o), &mut wire).unwrap();
        let ids = frame_ids(&mut enc);
        // the swing first (26.3: no swing packet)
        let slots = match super::super::SWING_PACKET_ID {
            Some(swing) => {
                assert_eq!(ids[0], swing);
                &ids[1..]
            }
            None => &ids[..],
        };
        assert!(
            slots.iter().all(|&i| i == sb::id::SET_CREATIVE_SLOT),
            "{ids:?}"
        );
        assert!(!slots.is_empty());
        // The server sets window 0 slot 37 (5 stone): the screen echoes it.
        let mut body = vec![0x00, 0x02, 0x00, 37, 0x05];
        let mut id = stone as u32;
        loop {
            let b = (id & 0x7f) as u8;
            id >>= 7;
            if id == 0 {
                body.push(b);
                break;
            }
            body.push(b | 0x80);
        }
        body.extend_from_slice(&[0, 0]);
        let raw = RawPacket::new(cb::id::SET_SLOT, Bytes::from(body));
        let echo = Marker::inventory_packet(&mut inv, &raw).unwrap();
        let Some(Outgoing::Creative(list)) = echo else {
            panic!("no echo: {echo:?}");
        };
        // The Q drop did not broadcast (CreativeModeInventoryScreen.slotClicked THROW), so the
        // set_slot's broadcast re-sends slot 36 before the server's slot 37, like vanilla.
        let slots: Vec<(i16, i32)> = list
            .iter()
            .map(|c| match c {
                ghast_inventory::CreativePacket::SetSlot { slot, item } => {
                    (*slot, item.as_ref().map_or(0, |s| s.count()))
                }
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(slots, vec![(36, 63), (37, 5)]);
        let n = list.len();
        Marker::write_play(
            &mut enc,
            &Outbound::Inventory(Outgoing::Creative(list)),
            &mut wire,
        )
        .unwrap();
        assert_eq!(frame_ids(&mut enc), vec![sb::id::SET_CREATIVE_SLOT; n]);
    }

    /// Packet ids of the frames written (no compression).
    fn frame_ids(enc: &mut FrameEncoder) -> Vec<i32> {
        let out = enc.out_mut().split().freeze();
        let mut v = Vec::new();
        let mut r = &out[..];
        while !r.is_empty() {
            let (len, rest) = (usize::from(r[0]), &r[1..]);
            assert!(r[0] < 0x80, "long frame");
            v.push(i32::from(rest[0]));
            r = &rest[len..];
        }
        v
    }

    /// The menu registry id of a window kind.
    fn menu_of(kind: ghast_inventory::WindowKind) -> i32 {
        (0..64)
            .find(|&m| inv::window_kind(m) == Some(kind))
            .unwrap()
    }

    /// An anvil rename and a trade selection are written as `rename_item` / `select_trade`.
    #[test]
    fn anvil_rename_and_trade_packets() {
        use ghast_inventory::{Inventory, Stack, WindowKind};
        let mut wire = Wire::default();
        let mut enc = FrameEncoder::new();
        let mut inv = Inventory::new(super::super::INVENTORY).unwrap();
        super::super::inv_on_open_screen(
            &mut inv,
            3,
            menu_of(WindowKind::Anvil),
            ByteString::from_static("Anvil"),
        );
        let sword = inv::item_id("iron_sword").unwrap();
        inv.on_set_slot(3, 0, Some(Stack::new(sword, 1, 0)));
        inv.tick();
        let o = super::super::inv_anvil_rename(&mut inv, "Blade")
            .unwrap()
            .expect("a rename");
        Marker::write_play(&mut enc, &Outbound::Inventory(o), &mut wire).unwrap();
        assert_eq!(frame_ids(&mut enc), vec![sb::id::NAME_ITEM]);
        // The same name again sends nothing.
        assert!(
            super::super::inv_anvil_rename(&mut inv, "Blade")
                .unwrap()
                .is_none()
        );
        let mut inv = Inventory::new(super::super::INVENTORY).unwrap();
        super::super::inv_on_open_screen(
            &mut inv,
            4,
            menu_of(WindowKind::Merchant),
            ByteString::from_static("Villager"),
        );
        inv.tick();
        let o = super::super::inv_select_trade(&mut inv, 1).unwrap();
        Marker::write_play(&mut enc, &Outbound::Inventory(o), &mut wire).unwrap();
        assert_eq!(frame_ids(&mut enc), vec![sb::id::SELECT_TRADE]);
    }

    /// A mount screen opens with what the client knows about the entity: a tamed adult horse
    /// (saddle + body), a baby horse (body only), a llama (both), an unknown entity (the
    /// generic screen).
    #[test]
    fn mount_screen_reads_the_entity() {
        use super::super::proto::types::{
            EntityMetadataEntry, EntityMetadataEntryType as T, EntityMetadataEntryValue as V,
        };
        use crate::sim::Sim;
        use ghast_inventory::{Inventory, WindowKind};
        fn body<P: ghast_protocol::Packet + ghast_protocol::Encode>(p: &P) -> Bytes {
            let mut enc = FrameEncoder::new();
            enc.write_packet(p).unwrap();
            let out = enc.out_mut().split().freeze();
            // one-byte length and id here
            Bytes::copy_from_slice(&out[2..])
        }
        let mut sim = super::super::Sim::test_overworld();
        let ty = |name: &str| i32::from(super::super::data::entity_by_name(name).unwrap().id);
        let spawn = |id: i32, ty: i32| {
            RawPacket::new(
                cb::id::SPAWN_ENTITY,
                body(&cb::SpawnEntity {
                    entity_id: id,
                    object_uuid: uuid::Uuid::from_u64_pair(1, id as u64),
                    r#type: ty,
                    x: 0.5,
                    y: 4.0,
                    z: 0.5,
                    velocity: LpVec3::ZERO,
                    pitch: 0,
                    yaw: 0,
                    head_pitch: 0,
                    object_data: 0,
                }),
            )
        };
        let meta = |id: i32, key: u8, ty: T, value: V| {
            RawPacket::new(
                cb::id::ENTITY_METADATA,
                body(&cb::EntityMetadata {
                    entity_id: id,
                    metadata: vec![EntityMetadataEntry {
                        key,
                        r#type: ty,
                        value,
                    }],
                }),
            )
        };
        let (horse, llama, nautilus) = (ty("horse"), ty("llama"), ty("nautilus"));
        sim.world_packet(&spawn(50, horse)).unwrap();
        assert_eq!(sim.mount_info(50), Some((horse, false, true)));
        sim.world_packet(&meta(50, 18, T::BYTE, V::Byte(2)))
            .unwrap(); // tamed
        assert_eq!(sim.mount_info(50), Some((horse, true, true)));
        sim.world_packet(&meta(50, 16, T::BOOLEAN, V::Boolean(true)))
            .unwrap(); // baby
        assert_eq!(sim.mount_info(50), Some((horse, false, true)));
        sim.world_packet(&spawn(51, llama)).unwrap();
        assert_eq!(sim.mount_info(51), Some((llama, true, true)));
        sim.world_packet(&spawn(52, nautilus)).unwrap(); // not tame
        assert_eq!(sim.mount_info(52), Some((nautilus, false, false)));
        let destroy = RawPacket::new(
            cb::id::ENTITY_DESTROY,
            body(&cb::EntityDestroy {
                entity_ids: vec![51],
            }),
        );
        sim.world_packet(&destroy).unwrap();
        assert_eq!(sim.mount_info(51), None);
        // The screen packet: window 5, 3 columns, entity 50.
        let open = RawPacket::new(
            cb::id::OPEN_HORSE_WINDOW,
            body(&cb::OpenHorseWindow {
                window_id: 5,
                nb_slots: 3,
                entity_id: 50,
            }),
        );
        assert_eq!(Marker::mount_screen_entity(&open), Some(50));
        let mut inv = Inventory::new(super::super::INVENTORY).unwrap();
        Marker::open_mount_screen(&mut inv, &open, sim.mount_info(50)).unwrap();
        let w = inv.window().expect("mount screen");
        assert_eq!(w.id(), 5);
        assert!(
            matches!(w.kind(), WindowKind::Horse { .. }),
            "{:?}",
            w.kind()
        );
    }

    /// A server that sends registries and tags without an end is cut off; a finished configuration
    /// starts the count again.
    #[test]
    fn a_configuration_without_an_end_is_cut_off() {
        use configuration::clientbound as cc;
        let big = Bytes::from(vec![0; 4 << 20]);
        let packets = [cc::id::REGISTRY_DATA, cc::id::TAGS];
        let mut wire = Wire::default();
        for round in 0..2 {
            let mut kept = 0;
            let end = loop {
                let raw = RawPacket::new(packets[kept % 2], big.clone());
                match Marker::decode_configuration(&raw, &mut wire) {
                    Ok(_) => kept += 1,
                    Err(e) => break e,
                }
                assert!(kept < 20);
            };
            assert_eq!(kept, 15, "round {round}");
            assert!(matches!(end, DecodeError::LengthTooLarge { .. }), "{end}");
            wire.inv_config.clear();
            let finish = RawPacket::new(cc::id::FINISH_CONFIGURATION, Bytes::new());
            Marker::decode_configuration(&finish, &mut wire).unwrap();
        }
    }

    /// A respawn packet into the overworld (nothing kept).
    fn respawn_raw() -> RawPacket {
        use bytes::BufMut;
        use ghast_protocol::codec::McWrite;
        let p = Marker::GAME.protocol();
        let mut b = BytesMut::new();
        b.put_varint(0);
        b.put_string("minecraft:overworld").unwrap();
        // 26.4 dropped the hashed seed and the debug flag, 26.3 made the game modes VarInts.
        if p < 778 {
            b.put_i64(0);
        }
        if p < 777 {
            b.put_slice(&[0, 0xff]);
        } else {
            b.put_varint(0);
            b.put_varint(-1);
        }
        if p < 778 {
            b.put_u8(0);
        }
        b.put_slice(&[0, 0, 0, 63, 0]);
        RawPacket::new(cb::id::RESPAWN, b.freeze())
    }

    /// `handleRespawn` closes the container that is open with its packet; the player's own
    /// inventory and no screen at all send nothing.
    #[test]
    fn a_respawn_closes_the_open_container() {
        use ghast_inventory::{Inventory, Outgoing, WindowKind};
        let respawn = |inv: &mut Inventory| {
            let out = Marker::inventory_packet(inv, &respawn_raw()).unwrap();
            assert!(!inv.gui_open());
            out
        };
        let mut inv = Inventory::new(super::super::INVENTORY).unwrap();
        assert!(respawn(&mut inv).is_none());
        inv.open_inventory().unwrap();
        assert!(respawn(&mut inv).is_none());
        super::super::inv_on_open_screen(
            &mut inv,
            9,
            menu_of(WindowKind::Anvil),
            ByteString::from_static("Anvil"),
        );
        assert!(matches!(respawn(&mut inv), Some(Outgoing::CloseWindow(9))));
        assert!(respawn(&mut inv).is_none());
    }

    /// The play filter passes every packet the inventory reads.
    #[test]
    fn filter_passes_the_inventory_packets() {
        let f = Marker::play_filter(Interests::NONE);
        for &id in super::super::inventory_packet_ids() {
            assert!(f.contains(id), "0x{id:02x}");
        }
    }

    /// A click that drops a stack (Q over a filled slot) sends its swings before the click.
    #[test]
    fn dropping_click_swings_first() {
        use ghast_inventory::{Click, Inventory, Stack};
        let mut inv = Inventory::new(super::super::INVENTORY).unwrap();
        let dirt = inv::item_id("dirt").unwrap();
        inv.on_set_slot(0, 36, Some(Stack::new(dirt, 5, 0)));
        let _ = inv.open_inventory().unwrap();
        // Clicks wait for the tick after the screen opened / the slot changed.
        for _ in 0..3 {
            inv.tick();
        }
        let o = inv
            .click(Click::Drop {
                slot: 36,
                all: false,
            })
            .unwrap();
        let swings = match &o {
            ghast_inventory::Outgoing::ContainerClick(c) => c.swings,
            other => panic!("{other:?}"),
        };
        // 26.3: no swing (the inventory counts none)
        assert_eq!(
            usize::from(swings),
            usize::from(super::super::SWING_PACKET_ID.is_some())
        );
        let mut enc = FrameEncoder::new();
        let mut wire = Wire::default();
        Marker::write_play(&mut enc, &Outbound::Inventory(o), &mut wire).unwrap();
        let out = enc.out_mut().split().freeze();
        // frame 1: arm_animation (len 2: id, hand 0); frame 2: the window click (26.3: the
        // click alone).
        match super::super::SWING_PACKET_ID {
            Some(swing) => {
                assert_eq!(&out[..3], &[2, swing as u8, 0]);
                assert_eq!(out[4], sb::id::WINDOW_CLICK as u8);
            }
            None => assert_eq!(out[1], sb::id::WINDOW_CLICK as u8),
        }
    }

    /// A login says `ClientIntent.LOGIN` (2), a transfer reconnects with
    /// `ClientIntent.TRANSFER` (3), both with the number of the session's version: this row's or
    /// a release it serves.
    #[test]
    fn handshakes_have_the_versions_number_and_the_intent() {
        let host = b"example.org";
        let want = |protocol: i32, next_state: u8| {
            // length, id 0, protocol (varint), host, port, next state.
            let mut want = vec![0x00];
            let mut v = BytesMut::new();
            v.put_varint(protocol);
            want.extend_from_slice(&v);
            want.push(host.len() as u8);
            want.extend_from_slice(host);
            want.extend_from_slice(&25566u16.to_be_bytes());
            want.push(next_state);
            want.insert(0, want.len() as u8);
            want
        };
        let mut enc = FrameEncoder::new();
        let own = <Marker as ghast_protocol::Version>::PROTOCOL;
        Marker::write_handshake(&mut enc, "example.org", 25566).unwrap();
        assert_eq!(enc.take()[..], want(own, 2));
        Marker::write_transfer_handshake(&mut enc, "example.org", 25566).unwrap();
        assert_eq!(enc.take()[..], want(own, 3));
        let served = |v: &&GameVersion| v.instance() == super::super::GAME;
        for &v in GameVersion::ALL.iter().filter(served) {
            Marker::write_handshake_for(&mut enc, v, "example.org", 25566).unwrap();
            assert_eq!(enc.take()[..], want(v.protocol(), 2), "{v}");
            Marker::write_transfer_handshake_for(&mut enc, v, "example.org", 25566).unwrap();
            assert_eq!(enc.take()[..], want(v.protocol(), 3), "{v}");
        }
    }

    /// The attributes the HUD shows come through for our own entity only.
    #[test]
    fn hud_attributes_of_our_own_entity() {
        let mut wire = Wire {
            entity_id: 7,
            ..Wire::default()
        };
        // Every attribute id of the version (26.1 has 35, 26.2 40).
        let mut b = BytesMut::new();
        for id in 0..35 {
            b.put_varint(id);
            b.extend_from_slice(&30.0f64.to_be_bytes());
            b.put_varint(0);
        }
        let mut shown = |entity: i32| {
            let mut head = BytesMut::new();
            head.put_varint(entity);
            head.put_varint(35);
            head.extend_from_slice(&b);
            let raw = RawPacket::new(cb::id::ENTITY_UPDATE_ATTRIBUTES, head.freeze());
            match Marker::decode_play(&raw, &mut wire).unwrap() {
                Some(Inbound::Attributes { attributes, .. }) => attributes
                    .iter()
                    .filter(|a| HUD_ATTRIBUTES.contains(&a.name))
                    .count(),
                other => panic!("{other:?}"),
            }
        };
        assert_eq!((shown(7), shown(8)), (2, 0));
    }

    /// Player chat has the component its chat type makes of the parts: of the server's registry (by
    /// vanilla's data where an entry came without), or sent with the message.
    #[test]
    fn player_chat_components() {
        use ghast_protocol::nbt::Tag;
        use ghast_protocol::types::Holder;
        let text = |s: &str| AnonNbt::from_tag(&Tag::String(s.into())).unwrap();
        let registry = configuration::clientbound::RegistryData {
            id: "minecraft:chat_type".into(),
            entries: ["minecraft:chat", "minecraft:emote_command"]
                .map(|k| {
                    ghast_protocol::defs::p775::configuration::clientbound::RegistryDataEntries {
                        key: k.into(),
                        value: None,
                    }
                })
                .into(),
        };
        let mut wire = Wire::default();
        Marker::note_registry(&RawPacket::from_packet(&registry).unwrap(), &mut wire);
        let mut say = |r#type, message| {
            let p = cb::ProfilelessChat {
                message,
                r#type,
                name: text("Ann"),
                target: None,
            };
            let raw = RawPacket::from_packet(&p).unwrap();
            match Marker::decode_play(&raw, &mut wire).unwrap() {
                Some(Inbound::Chat(m)) => m,
                other => panic!("{other:?}"),
            }
        };
        // A message at the limit of nesting is none inside another component: the text is left.
        let deep = (0..ghast_protocol::nbt::MAX_DEPTH).fold(Tag::String("x".into()), |t, _| {
            Tag::Compound(ghast_protocol::nbt::Compound(vec![("a".into(), t)]))
        });
        let m = say(Holder::Id(0), AnonNbt::from_tag(&deep).unwrap());
        assert_eq!(m.component().to_value(), serde_json::json!(m.text()));
        let mut chat = |r#type| say(r#type, text("hi"));
        let m = chat(Holder::Id(0));
        assert_eq!(
            (m.plain().as_str(), m.position),
            ("<Ann> hi", ChatPosition::Chat)
        );
        assert_eq!(
            m.component().to_json(),
            r#"{"translate":"chat.type.text","with":["Ann","hi"]}"#
        );
        // The parts are not a system message's translation.
        assert_eq!(m.translation(), None);
        let m = chat(Holder::Id(1));
        assert_eq!(m.plain(), "* Ann hi");
        assert_eq!(m.component().to_value()["translate"], "chat.type.emote");
        let part = |key: &str, parameters: &[i32]| cb::ChatType {
            translation_key: key.into(),
            parameters: (parameters.iter())
                .map(|&p| cb::ChatTypeParameterType(p))
                .collect(),
            style: AnonNbt::from_tag(&Tag::Compound(Default::default())).unwrap(),
        };
        let m = chat(Holder::Inline(cb::ChatTypes {
            chat: part("%s", &[2]),
            narration: part("n", &[]),
        }));
        assert_eq!(
            m.component().to_json(),
            r#"{"translate":"%s","with":["hi"]}"#
        );
        // The server chooses how many arguments there are and how long each is. Too many: the usual
        // line; too much together: the text.
        let long = "x".repeat(60_000);
        let mut many = |n: usize| {
            let own = Holder::Inline(cb::ChatTypes {
                chat: part("%s", &vec![2; n]),
                narration: part("n", &[]),
            });
            let m = say(own, text(&long));
            assert_eq!(m.text(), format!("<Ann> {long}"));
            m.component().to_value()
        };
        let usual = serde_json::json!({"translate": "chat.type.text", "with": ["Ann", &long]});
        assert_eq!(many(1000), usual);
        assert_eq!(many(16), serde_json::json!(format!("<Ann> {long}")));
    }

    #[test]
    fn chat_rendering() {
        assert_eq!(
            render_chat(chat_pattern("minecraft:chat"), "Steve", "hi", ""),
            "<Steve> hi"
        );
        assert_eq!(
            render_chat(chat_pattern("minecraft:say_command"), "Server", "%2 x", ""),
            "[Server] %2 x"
        );
    }
}
