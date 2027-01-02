//! Protocol 754 (1.16.4 – 1.16.5); also serves 1.16.2 (751) and 1.16.3 (753), which speak
//! the same layout under their own numbers.

use bytes::BytesMut;
use ghast_protocol::types::ByteString;
use ghast_protocol::v1_16_5::{handshaking, login, play};
use ghast_protocol::{DecodeError, EncodeError, FrameEncoder, McWrite, PacketFilter, RawPacket};

use super::{ClientVersion, GameVersion, V1_16_5, teleport_target, truncate_utf16};
use crate::common::{
    Abilities, ChatMessage, ChatPosition, Death, EntityAction, Experience, GameMode, Health,
    Inbound, JoinGame, LoginInbound, MovePacket, Outbound, Pose, SpawnPoint, StatusEffect,
    Teleport, Vec3,
};
use crate::interest::Interests;
use crate::scoreboard as score;

/// The scoreboard packets' layout.
const SCORE: score::Layout = score::Layout::V1_16;

use play::clientbound as cb;
use play::serverbound as sb;

/// `combat_event` event id for "entity dead".
const COMBAT_ENTITY_DEAD: i32 = 2;

impl ClientVersion for V1_16_5 {
    const GAME: GameVersion = GameVersion::V1_16_5;
    const CHAT_LIMIT: usize = 256;
    const PLAY_PAYLOAD_ID: i32 = cb::id::CUSTOM_PAYLOAD;

    fn write_handshake(enc: &mut FrameEncoder, host: &str, port: u16) -> Result<(), EncodeError> {
        enc.write_packet(&handshaking::serverbound::SetProtocol {
            protocol_version: 754,
            server_host: ByteString::from(host),
            server_port: port,
            next_state: 2,
        })
    }

    fn write_handshake_for(
        enc: &mut FrameEncoder,
        version: GameVersion,
        host: &str,
        port: u16,
    ) -> Result<(), EncodeError> {
        // 1.16.2 / 1.16.3 speak this layout under their own numbers (751, 753).
        enc.write_packet(&handshaking::serverbound::SetProtocol {
            protocol_version: version.protocol(),
            server_host: ByteString::from(host),
            server_port: port,
            next_state: 2,
        })
    }

    type Wire = ();

    fn write_login_start(
        enc: &mut FrameEncoder,
        username: &str,
        _uuid: uuid::Uuid,
    ) -> Result<(), EncodeError> {
        enc.write_packet(&login::serverbound::LoginStart {
            username: ByteString::from(username),
        })
    }

    fn write_encryption_response(
        enc: &mut FrameEncoder,
        shared_secret: &[u8],
        verify_token: &[u8],
    ) -> Result<(), EncodeError> {
        enc.write_packet(&login::serverbound::EncryptionBegin {
            shared_secret: bytes::Bytes::copy_from_slice(shared_secret),
            verify_token: bytes::Bytes::copy_from_slice(verify_token),
        })
    }

    fn write_plugin_response(enc: &mut FrameEncoder, message_id: i32) -> Result<(), EncodeError> {
        // Vanilla answers every login plugin request with "not understood" (no data).
        Self::write_plugin_answer(enc, message_id, None)
    }

    fn write_plugin_answer(
        enc: &mut FrameEncoder,
        message_id: i32,
        data: Option<bytes::Bytes>,
    ) -> Result<(), EncodeError> {
        enc.write_packet(&login::serverbound::LoginPluginResponse { message_id, data })
    }

    fn decode_login(raw: &RawPacket) -> Result<Option<LoginInbound>, DecodeError> {
        use login::clientbound as lc;
        Ok(Some(match raw.id {
            lc::id::DISCONNECT => {
                LoginInbound::Disconnect(raw.decode_as::<lc::Disconnect>()?.reason)
            }
            lc::id::ENCRYPTION_BEGIN => {
                let p: lc::EncryptionBegin = raw.decode_as()?;
                LoginInbound::EncryptionRequest {
                    server_id: p.server_id,
                    public_key: p.public_key,
                    verify_token: p.verify_token,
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
            _ => return Ok(None),
        }))
    }

    fn play_filter(interests: Interests) -> PacketFilter {
        let mut f = PacketFilter::none()
            .with(cb::id::KEEP_ALIVE)
            .with(cb::id::LOGIN)
            .with(cb::id::UPDATE_HEALTH)
            .with(cb::id::UPDATE_TIME)
            .with(cb::id::RESPAWN)
            .with(cb::id::POSITION)
            .with(cb::id::FACE_PLAYER)
            .with(cb::id::HELD_ITEM_SLOT)
            .with(cb::id::GAME_STATE_CHANGE)
            .with(cb::id::CAMERA)
            .with(cb::id::OPEN_WINDOW)
            .with(cb::id::OPEN_HORSE_WINDOW)
            .with(cb::id::CLOSE_WINDOW)
            .with(cb::id::TRANSACTION)
            .with(cb::id::WINDOW_ITEMS)
            .with(cb::id::SET_SLOT)
            .with(cb::id::CRAFT_PROGRESS_BAR)
            .with(cb::id::EXPERIENCE)
            .with(cb::id::ABILITIES)
            .with(cb::id::KICK_DISCONNECT)
            .with(cb::id::COMBAT_EVENT)
            .with(cb::id::SPAWN_POSITION)
            .with(cb::id::ENTITY_STATUS)
            // Item cooldowns (right clicks with a cooling item do nothing on the client).
            .with(cb::id::SET_COOLDOWN)
            // Our speed attribute and status effects (physics, dig speed).
            .with(cb::id::ENTITY_UPDATE_ATTRIBUTES)
            .with(cb::id::ENTITY_EFFECT)
            .with(cb::id::REMOVE_ENTITY_EFFECT)
            // Knockback (every entity's velocity passes the id filter; only ours is applied).
            .with(cb::id::ENTITY_VELOCITY)
            // The server's swing of our own arm, which the client sends back (everybody's swings
            // pass the id filter; only ours are applied), and the wake-up.
            .with(cb::id::ANIMATION);
        // The world: chunks, view window, block changes, border (the 1.16 client player does
        // not tick outside a loaded column).
        for &id in ghast_world::v1_16_5::PACKET_IDS {
            f.insert(id);
        }
        // Server resource packs are answered (servers that need one kick a silent client).
        f.insert(cb::id::RESOURCE_PACK_SEND);
        if interests.contains(Interests::TEAMS) {
            f.insert(cb::id::TEAMS);
        }
        if interests.contains(Interests::SCOREBOARD) {
            f.insert(cb::id::SCOREBOARD_OBJECTIVE);
            f.insert(cb::id::SCOREBOARD_SCORE);
            f.insert(cb::id::SCOREBOARD_DISPLAY_OBJECTIVE);
        }
        if interests.contains(Interests::MAPS) {
            f.insert(cb::id::MAP);
        }
        if interests.contains(Interests::CHAT) {
            f.insert(cb::id::CHAT);
        }
        // Tab-completion answers only follow our own requests.
        f.insert(cb::id::TAB_COMPLETE);
        // The sign editor opens after our own sign placement (rare).
        f.insert(cb::id::OPEN_SIGN_ENTITY);
        if interests.contains(Interests::HUD) {
            f.insert(cb::id::BOSS_BAR);
            f.insert(cb::id::TITLE);
            f.insert(cb::id::PLAYERLIST_HEADER);
            // the action bar also arrives as chat (position 2)
            f.insert(cb::id::CHAT);
        }
        // the inventory's recipes (crafting remainders, furnace, smithing, stonecutter) and
        // item tags (beacon payments, fuels, llama carpets follow the server's)
        if interests.contains(Interests::RECIPES) {
            f.insert(cb::id::DECLARE_RECIPES);
            f.insert(cb::id::TAGS);
        }
        f
    }

    fn decode_play(raw: &RawPacket, (): &mut ()) -> Result<Option<Inbound>, DecodeError> {
        Ok(Some(match raw.id {
            cb::id::ANIMATION => return super::animation(raw, 2),
            cb::id::CAMERA => return super::set_camera(raw),
            cb::id::KEEP_ALIVE => {
                Inbound::KeepAlive(raw.decode_as::<cb::KeepAlive>()?.keep_alive_id)
            }
            cb::id::LOGIN => {
                let p: cb::Login = raw.decode_as()?;
                Inbound::JoinGame(JoinGame {
                    entity_id: p.entity_id,
                    game_mode: GameMode::from_wire(p.game_mode),
                    dimension: p.world_name.to_string(),
                    hardcore: p.is_hardcore,
                    dimension_nbt: Some((p.dimension_codec, p.dimension)),
                    respawn_screen: p.enable_respawn_screen,
                })
            }
            cb::id::CHAT => {
                let p: cb::Chat = raw.decode_as()?;
                Inbound::Chat(ChatMessage {
                    rendered: None,
                    json: p.message,
                    position: ChatPosition::from_wire(p.position),
                    sender: (!p.sender.is_nil()).then_some(p.sender),
                })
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
            cb::id::RESPAWN => {
                let p: cb::Respawn = raw.decode_as()?;
                Inbound::Respawn {
                    dimension: p.world_name.to_string(),
                    game_mode: GameMode::from_wire(p.gamemode),
                    // `copyMetadata`: the new player takes all the old one's attributes.
                    keep: u8::from(p.copy_metadata),
                }
            }
            cb::id::FACE_PLAYER => {
                // Read by hand: the generated layout follows minecraft-data, which has the
                // target anchor as a string; `LookAtS2CPacket.read` reads an enum (varint).
                let mut r = ghast_protocol::Reader::new(&raw.body);
                let from_eyes = r.read_varint()? == 1;
                let target = [r.read_f64()?, r.read_f64()?, r.read_f64()?];
                let entity = if r.read_bool()? {
                    Some((r.read_varint()?, r.read_varint()? == 1))
                } else {
                    None
                };
                Inbound::FaceAt {
                    from_eyes,
                    target,
                    entity,
                }
            }
            cb::id::POSITION => {
                let p: cb::Position = raw.decode_as()?;
                Inbound::Teleport(Teleport {
                    x: p.x,
                    y: p.y,
                    z: p.z,
                    yaw: p.yaw,
                    pitch: p.pitch,
                    flags: p.flags,
                    teleport_id: Some(p.teleport_id),
                    relative: u32::from(p.flags as u8),
                    delta: Vec3::default(),
                })
            }
            cb::id::UPDATE_TIME => {
                let p: cb::UpdateTime = raw.decode_as()?;
                Inbound::Time(crate::common::TimeUpdate::legacy(p.age, p.time))
            }
            cb::id::HELD_ITEM_SLOT => Inbound::HeldSlot(raw.decode_as::<cb::HeldItemSlot>()?.slot),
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
            cb::id::OPEN_HORSE_WINDOW => {
                Inbound::OpenWindow(i32::from(raw.decode_as::<cb::OpenHorseWindow>()?.window_id))
            }
            cb::id::CLOSE_WINDOW => {
                Inbound::CloseWindow(i32::from(raw.decode_as::<cb::CloseWindow>()?.window_id))
            }
            cb::id::TRANSACTION => {
                let p: cb::Transaction = raw.decode_as()?;
                Inbound::Transaction {
                    window_id: p.window_id,
                    action: p.action,
                    accepted: p.accepted,
                }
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
                Inbound::Disconnect(raw.decode_as::<cb::KickDisconnect>()?.reason)
            }
            cb::id::ENTITY_VELOCITY => {
                let p: cb::EntityVelocity = raw.decode_as()?;
                Inbound::Velocity {
                    entity_id: p.entity_id,
                    motion: Vec3::new(
                        f64::from(p.velocity.x) / 8000.0,
                        f64::from(p.velocity.y) / 8000.0,
                        f64::from(p.velocity.z) / 8000.0,
                    ),
                }
            }
            cb::id::EXPLOSION => {
                let p: cb::Explosion = raw.decode_as()?;
                Inbound::ExplosionPush(Vec3::new(
                    f64::from(p.player_motion_x),
                    f64::from(p.player_motion_y),
                    f64::from(p.player_motion_z),
                ))
            }
            cb::id::ENTITY_UPDATE_ATTRIBUTES => {
                let p: cb::EntityUpdateAttributes = raw.decode_as()?;
                return Ok(super::legacy_attributes(p.entity_id, |names| {
                    let mut all = p.properties.iter();
                    let a = all.find(|a| names.iter().any(|n| a.key.ends_with(n)))?;
                    let mods = a.modifiers.iter();
                    Some((
                        a.value,
                        mods.map(|m| (m.uuid, m.amount, m.operation)).collect(),
                    ))
                }));
            }
            cb::id::EXPERIENCE => {
                let p: cb::Experience = raw.decode_as()?;
                Inbound::Experience(Experience::new(
                    p.level,
                    p.experience_bar,
                    p.total_experience,
                ))
            }
            cb::id::ENTITY_EFFECT => {
                let p: cb::EntityEffect = raw.decode_as()?;
                Inbound::EffectApplied(StatusEffect {
                    entity_id: p.entity_id,
                    id: i32::from(p.effect_id as u8),
                    amplifier: p.amplifier.into(),
                    duration: p.duration,
                    flags: p.hide_particles as u8,
                })
            }
            cb::id::REMOVE_ENTITY_EFFECT => {
                let p: cb::RemoveEntityEffect = raw.decode_as()?;
                Inbound::EffectRemoved {
                    entity_id: p.entity_id,
                    id: i32::from(p.effect_id as u8),
                }
            }
            cb::id::ENTITY_STATUS => {
                let p: cb::EntityStatus = raw.decode_as()?;
                Inbound::EntityStatus {
                    entity_id: p.entity_id,
                    status: p.entity_status,
                }
            }
            cb::id::SET_COOLDOWN => {
                let p: cb::SetCooldown = raw.decode_as()?;
                Inbound::ItemCooldown {
                    key: crate::cooldown::CooldownKey::Item(p.item_id),
                    ticks: p.cooldown_ticks,
                }
            }
            cb::id::SPAWN_POSITION => Inbound::SpawnPoint(SpawnPoint {
                pos: raw.decode_as::<cb::SpawnPosition>()?.location,
                yaw: 0.0,
                pitch: 0.0,
                dimension: None,
            }),
            cb::id::COMBAT_EVENT => {
                let p: cb::CombatEvent = raw.decode_as()?;
                match (p.event, p.player_id) {
                    (COMBAT_ENTITY_DEAD, Some(entity_id)) => Inbound::Death(Death {
                        entity_id,
                        killer_id: p.entity_id.filter(|&k| k >= 0),
                        message: ChatMessage::from_json(
                            p.message.unwrap_or_default(),
                            ChatPosition::System,
                            None,
                        ),
                    }),
                    _ => return Ok(None),
                }
            }
            cb::id::TITLE => {
                let p: cb::Title = raw.decode_as()?;
                match super::legacy_title(
                    p.action,
                    p.text,
                    (p.fade_in, p.stay, p.fade_out),
                    true,
                    false,
                ) {
                    Some(i) => i,
                    None => return Ok(None),
                }
            }
            cb::id::BOSS_BAR => {
                let p: cb::BossBar = raw.decode_as()?;
                match super::legacy_boss_bar(
                    p.entity_uuid,
                    p.action,
                    p.title,
                    p.health,
                    p.color,
                    p.dividers,
                    p.flags,
                    4,
                ) {
                    Some(i) => i,
                    None => return Ok(None),
                }
            }
            // onPlayerListHeader: an empty text (`getString`) is no header.
            cb::id::PLAYERLIST_HEADER => {
                let p: cb::PlayerlistHeader = raw.decode_as()?;
                let part = |j| Some(crate::hud::Text::from_json(j)).filter(|t| !t.is_empty());
                Inbound::TabList {
                    header: part(p.header),
                    footer: part(p.footer),
                }
            }
            cb::id::OPEN_SIGN_ENTITY => Inbound::OpenSign(crate::sign::SignEditor::new(
                raw.decode_as::<cb::OpenSignEntity>()?.location,
                true,
            )),
            cb::id::TAB_COMPLETE => {
                let p: cb::TabComplete = raw.decode_as()?;
                Inbound::TabComplete(crate::hud::TabCompleteResponse::new(
                    Some(p.transaction_id),
                    Some((p.start, p.length)),
                    p.matches
                        .into_iter()
                        .map(|m| {
                            crate::hud::Suggestion::new(
                                m.r#match.to_string(),
                                m.tooltip.map(crate::hud::Text::from_json),
                            )
                        })
                        .collect(),
                ))
            }
            cb::id::TEAMS => Inbound::Teams(crate::teams::TeamsPacket::new(
                raw.body.clone(),
                crate::teams::Layout::V1_16,
            )),
            cb::id::SCOREBOARD_OBJECTIVE => score::inbound(raw, score::Kind::Objective, SCORE),
            cb::id::SCOREBOARD_SCORE => score::inbound(raw, score::Kind::Score, SCORE),
            cb::id::MAP => {
                crate::maps::inbound(raw, crate::maps::Layout::V1_16, ghast_data::map::V1_16_5)
            }
            cb::id::SCOREBOARD_DISPLAY_OBJECTIVE => {
                score::inbound(raw, score::Kind::Display, SCORE)
            }
            _ => return Ok(None),
        }))
    }

    fn resource_pack(
        raw: &RawPacket,
    ) -> Result<Option<crate::packs::ResourcePackOffer>, DecodeError> {
        if raw.id == cb::id::RESOURCE_PACK_SEND {
            return pack_offer(raw).map(Some);
        }
        Ok(None)
    }

    const PACK_ANSWER: Option<crate::packs::LegacyAnswerFn> = Some(pack_answer);

    const INVENTORY: ghast_inventory::Version = ghast_inventory::Version::V1_16_5;

    /// `open_horse_window`: the entity whose rules the screen reads.
    fn mount_screen_entity(raw: &RawPacket) -> Option<i32> {
        use ghast_protocol::v1_16_5::play::clientbound as cb;
        if raw.id != cb::id::OPEN_HORSE_WINDOW {
            return None;
        }
        raw.decode_as::<cb::OpenHorseWindow>()
            .ok()
            .map(|p| p.entity_id)
    }

    fn inventory_packet_ids(inv: &ghast_inventory::Inventory) -> &'static [i32] {
        // the villager offers (`trade_list`), sent right after the merchant's `open_window`
        if inv.window().map(ghast_inventory::Window::kind)
            == Some(ghast_inventory::WindowKind::Merchant)
        {
            &[cb::id::TRADE_LIST]
        } else {
            &[]
        }
    }

    fn inventory_packet(
        inv: &mut ghast_inventory::Inventory,
        raw: &RawPacket,
    ) -> Result<Option<ghast_inventory::Outgoing>, DecodeError> {
        // Only the window packets are decoded (decode_raw would link every packet's decoder).
        use cb::ClientboundPlayPacket as P;
        let p = match raw.id {
            cb::id::LOGIN => P::Login(raw.decode_as()?),
            cb::id::RESPAWN => P::Respawn(raw.decode_as()?),
            cb::id::OPEN_WINDOW => P::OpenWindow(raw.decode_as()?),
            cb::id::CLOSE_WINDOW => P::CloseWindow(raw.decode_as()?),
            cb::id::WINDOW_ITEMS => P::WindowItems(raw.decode_as()?),
            cb::id::SET_SLOT => P::SetSlot(raw.decode_as()?),
            cb::id::TRANSACTION => P::Transaction(raw.decode_as()?),
            cb::id::HELD_ITEM_SLOT => P::HeldItemSlot(raw.decode_as()?),
            cb::id::CRAFT_PROGRESS_BAR => P::CraftProgressBar(raw.decode_as()?),
            cb::id::OPEN_HORSE_WINDOW => P::OpenHorseWindow(raw.decode_as()?),
            cb::id::TRADE_LIST => P::TradeList(raw.decode_as()?),
            // one copy per process for every bot that got the same recipes (same server)
            cb::id::DECLARE_RECIPES => {
                inv.on_declare_recipes(ghast_inventory::RecipeBook::from_v1_16_5_body(&raw.body)?);
                return Ok(None);
            }
            cb::id::TAGS => P::Tags(raw.decode_as()?),
            // the anvil's level check: the level and creative mode
            cb::id::EXPERIENCE => P::Experience(raw.decode_as()?),
            cb::id::ABILITIES => P::Abilities(raw.decode_as()?),
            _ => return Ok(None),
        };
        Ok(inv.apply_v1_16_5(&p))
    }

    fn write_play(enc: &mut FrameEncoder, out: &Outbound, (): &mut ()) -> Result<(), EncodeError> {
        match out {
            Outbound::Raw(p) => enc.write_raw(p),
            Outbound::KeepAlive(id) => enc.write_packet(&sb::KeepAlive { keep_alive_id: *id }),
            Outbound::TeleportConfirm(teleport_id) => enc.write_packet(&sb::TeleportConfirm {
                teleport_id: *teleport_id,
            }),
            Outbound::Move(m) => match *m {
                MovePacket::Flying { on_ground, .. } => enc.write_packet(&sb::Flying { on_ground }),
                MovePacket::Position { pos, on_ground, .. } => enc.write_packet(&sb::Position {
                    x: pos.x,
                    y: pos.y,
                    z: pos.z,
                    on_ground,
                }),
                MovePacket::Look {
                    yaw,
                    pitch,
                    on_ground,
                    ..
                } => enc.write_packet(&sb::Look {
                    yaw,
                    pitch,
                    on_ground,
                }),
                MovePacket::PositionLook {
                    pos,
                    yaw,
                    pitch,
                    on_ground,
                    ..
                } => enc.write_packet(&sb::PositionLook {
                    x: pos.x,
                    y: pos.y,
                    z: pos.z,
                    yaw,
                    pitch,
                    on_ground,
                }),
            },
            Outbound::EntityAction { entity_id, action } => {
                let action_id = match action {
                    EntityAction::StartSneaking => sb::EntityActionActionId::START_SNEAKING,
                    EntityAction::StopSneaking => sb::EntityActionActionId::STOP_SNEAKING,
                    EntityAction::StartSprinting => sb::EntityActionActionId::START_SPRINTING,
                    EntityAction::StopSprinting => sb::EntityActionActionId::STOP_SPRINTING,
                    EntityAction::StartFallFlying => sb::EntityActionActionId::START_FALL_FLYING,
                    EntityAction::StopRidingJump => sb::EntityActionActionId::STOP_RIDING_JUMP,
                    EntityAction::LeaveBed => sb::EntityActionActionId::STOP_SLEEPING,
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
            Outbound::Chat(text) => enc.write_packet(&sb::Chat {
                message: ByteString::from(truncate_utf16(text, Self::CHAT_LIMIT)),
            }),
            Outbound::TabComplete { id, text, .. } => enc.write_packet(&sb::TabComplete {
                transaction_id: *id,
                text: ByteString::from(text.as_str()),
            }),
            Outbound::EditBook(b) => enc.write_packet(&sb::EditBook {
                // BookUpdateC2SPacket(stack, signing, slot); up to 1.16.3 the third is the hand
                // (`TickContext::edit_book` fills it in)
                new_book: ghast_inventory::to_modern_slot(b.stack.as_ref()),
                signing: b.title.is_some(),
                hand: b.slot,
            }),
            Outbound::UpdateSign { pos, lines, .. } => enc.write_packet(&sb::UpdateSign {
                location: *pos,
                text1: ByteString::from(lines[0].as_str()),
                text2: ByteString::from(lines[1].as_str()),
                text3: ByteString::from(lines[2].as_str()),
                text4: ByteString::from(lines[3].as_str()),
            }),
            Outbound::Respawn => enc.write_packet(&sb::ClientCommand {
                action_id: sb::ClientCommandActionId::PERFORM_RESPAWN,
            }),
            // 26.3 only
            Outbound::TeleportConfirmPose { .. } | Outbound::Punch | Outbound::Spectate(_) => {
                Ok(())
            }
            Outbound::Transaction {
                window_id,
                action,
                accepted,
            } => enc.write_packet(&sb::Transaction {
                window_id: *window_id,
                action: *action,
                accepted: *accepted,
            }),
            // UpdatePlayerAbilitiesC2SPacket.write (1.16): the flying bit alone.
            Outbound::Abilities { flags, .. } => enc.write_packet(&sb::Abilities {
                flags: *flags & 0x02,
            }),
            // Only the window packets' encoders (write_set would link every packet's).
            Outbound::Inventory(o) => match o.to_v1_16_5() {
                Some(sb::ServerboundPlayPacket::WindowClick(p)) => {
                    // the click's drops swing the arm first (`PlayerEntity.dropItem`)
                    if let ghast_inventory::Outgoing::Click(c) = o {
                        for _ in 0..c.swings {
                            enc.write_packet(&sb::ArmAnimation { hand: 0 })?;
                        }
                    }
                    enc.write_packet(&p)
                }
                Some(sb::ServerboundPlayPacket::Transaction(p)) => enc.write_packet(&p),
                Some(sb::ServerboundPlayPacket::CloseWindow(p)) => enc.write_packet(&p),
                Some(sb::ServerboundPlayPacket::SelectTrade(p)) => enc.write_packet(&p),
                // menu buttons (stonecutter, loom, lectern)
                Some(sb::ServerboundPlayPacket::EnchantItem(p)) => enc.write_packet(&p),
                Some(sb::ServerboundPlayPacket::NameItem(p)) => enc.write_packet(&p),
                // a carried stack dropped outside a click
                Some(sb::ServerboundPlayPacket::ArmAnimation(p)) => enc.write_packet(&p),
                // the creative screen: swings and `creative_inventory_action`s, in order
                None => match o {
                    ghast_inventory::Outgoing::Creative(list) => {
                        for c in list {
                            match c.to_v1_16_5() {
                                Some(p) => enc.write_packet(&p)?,
                                None => enc.write_packet(&sb::ArmAnimation { hand: 0 })?,
                            }
                        }
                        Ok(())
                    }
                    _ => Ok(()),
                },
                _ => Ok(()),
            },
            Outbound::UseEntity {
                target,
                action,
                off_hand,
                sneaking,
            } => {
                let (mouse, at) = match action {
                    crate::common::EntityUse::Interact => (0, None),
                    crate::common::EntityUse::Attack => (1, None),
                    crate::common::EntityUse::InteractAt(v) => (2, Some(*v)),
                };
                enc.write_packet(&sb::UseEntity {
                    target: *target,
                    mouse,
                    x: at.map(|v| v.x as f32),
                    y: at.map(|v| v.y as f32),
                    z: at.map(|v| v.z as f32),
                    hand: match action {
                        crate::common::EntityUse::Attack => None,
                        _ => Some(i32::from(*off_hand)),
                    },
                    sneaking: *sneaking,
                })
            }
            Outbound::HeldSlot(slot) => enc.write_packet(&sb::HeldItemSlot { slot_id: *slot }),
            Outbound::Swing => enc.write_packet(&sb::ArmAnimation { hand: 0 }),
            Outbound::Dig { status, pos, face } => enc.write_packet(&sb::BlockDig {
                status: status.id(),
                location: *pos,
                face: face.id(),
            }),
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
            } => enc.write_packet(&sb::BlockPlace {
                hand: i32::from(*off_hand),
                location: *pos,
                direction: i32::from(face.id()),
                cursor_x: cursor.x as f32,
                cursor_y: cursor.y as f32,
                cursor_z: cursor.z as f32,
                inside_block: matches!(out, Outbound::PlaceInside { .. }),
            }),
            Outbound::UseItem { off_hand, .. } => enc.write_packet(&sb::UseItem {
                hand: i32::from(*off_hand),
            }),
            Outbound::SwingOffHand => enc.write_packet(&sb::ArmAnimation { hand: 1 }),
            Outbound::Settings(s) => enc.write_packet(&sb::Settings {
                // 1.13+ locales are lower case (`en_us`).
                locale: ByteString::from(s.locale.to_ascii_lowercase()),
                view_distance: s.view_distance,
                chat_flags: i32::from(s.chat_mode),
                chat_colors: s.chat_colors,
                skin_parts: s.skin_parts,
                main_hand: s.main_hand,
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
            Outbound::VehicleMove {
                pos, yaw, pitch, ..
            } => enc.write_packet(&sb::VehicleMove {
                x: pos.x,
                y: pos.y,
                z: pos.z,
                yaw: *yaw,
                pitch: *pitch,
            }),
            Outbound::SteerBoat { left, right } => enc.write_packet(&sb::SteerBoat {
                left_paddle: *left,
                right_paddle: *right,
            }),
            Outbound::SteerVehicle {
                sideways,
                forward,
                jump,
                sneak,
            } => enc.write_packet(&sb::SteerVehicle {
                sideways: *sideways,
                forward: *forward,
                jump: u8::from(*jump) | (u8::from(*sneak) << 1),
            }),
            // Packets of newer versions: never produced for this one.
            Outbound::PlayerInput(_)
            | Outbound::TickEnd
            | Outbound::PlayerLoaded
            | Outbound::ChatSessionUpdate
            | Outbound::ChunkBatchReceived(_)
            | Outbound::Pong(_)
            | Outbound::ResourcePackStatus { .. }
            | Outbound::CookieResponse { .. }
            | Outbound::LookAnswer { .. }
            | Outbound::CustomClickAction { .. }
            | Outbound::DialogCommand(_) => Ok(()),
        }
    }

    fn apply_teleport(pose: &mut Pose, t: &Teleport) {
        let (yaw, pitch) = teleport_target(pose, t);
        // Entity.updatePositionAndAngles (1.16): x / z clamped to ±3e7, pitch clamped to ±90,
        // both angles `% 360`.
        pose.pos.x = pose.pos.x.clamp(-3.0e7, 3.0e7);
        pose.pos.z = pose.pos.z.clamp(-3.0e7, 3.0e7);
        pose.yaw = yaw % 360.0;
        pose.pitch = pitch.clamp(-90.0, 90.0) % 360.0;
    }
}

/// `onResourcePackSend`: the URL check (`super::pack_url_valid`), then a `level://` pack is a
/// world save's, which a bot does not have.
#[cold]
fn pack_offer(raw: &RawPacket) -> Result<crate::packs::ResourcePackOffer, DecodeError> {
    let p: cb::ResourcePackSend = raw.decode_as()?;
    let loadable = super::pack_url_valid(&p.url) && !p.url.starts_with("level://");
    Ok(super::legacy_pack_offer(&p.url, &p.hash, loadable))
}

/// A status: the status alone (1.10+).
fn pack_answer(_hash: &str, result: i32) -> Option<RawPacket> {
    RawPacket::from_packet(&sb::ResourcePackReceive { result }).ok()
}

impl super::HasSim for V1_16_5 {
    type Sim = crate::sim::Sim16;
    fn new_sim(opts: &crate::sim::SimOptions) -> Self::Sim {
        crate::sim::Sim16::with(opts)
    }
}
