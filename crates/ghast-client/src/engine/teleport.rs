//! The server moves or turns the player: teleports (with what they most likely were), its
//! rotation packet and "face this point".

use super::*;
use crate::sim::sane_motion;

/// [`sane_motion`] of the motion a teleport sets (26.x; an axis relative with bits 5 – 7).
fn sane_delta(sim: &(impl Sim + ?Sized), t: &crate::common::Teleport) -> bool {
    let v = sim.velocity_now();
    let axis = |bit: u32, now: f64, d: f64| {
        if t.relative & (1 << bit) != 0 {
            now + d
        } else {
            d
        }
    };
    sane_motion([
        axis(5, v.x, t.delta.x),
        axis(6, v.y, t.delta.y),
        axis(7, v.z, t.delta.z),
    ])
}

/// Sent positions kept for [`TeleportKind::Correction`] with
/// [`crate::Client::correction_history`] on (a setback goes back to the server's last accepted
/// position, which may be several packets old under lag).
pub(super) const SENT_RING: u8 = 16;

/// The last [`SENT_RING`] positions handed to [`SentRing::record`].
#[derive(Debug, Clone)]
pub(super) struct SentRing {
    /// NaN, which matches no teleport target, before it is written.
    ring: [Vec3; SENT_RING as usize],
    /// The count written (the next slot is `at % SENT_RING`).
    at: u8,
}

impl SentRing {
    pub(super) fn new() -> Self {
        SentRing {
            ring: [Vec3::new(f64::NAN, f64::NAN, f64::NAN); SENT_RING as usize],
            at: 0,
        }
    }

    /// `pos` (a position the client sent) into the ring, unless it is the last one there already
    /// (bit for bit: a player standing still is one entry).
    #[inline]
    pub(super) fn record(&mut self, pos: Vec3) {
        let last = self.ring[usize::from(self.at.wrapping_sub(1) % SENT_RING)];
        if pos.x.to_bits() == last.x.to_bits()
            && pos.y.to_bits() == last.y.to_bits()
            && pos.z.to_bits() == last.z.to_bits()
        {
            return;
        }
        self.ring[usize::from(self.at % SENT_RING)] = pos;
        self.at = self.at.wrapping_add(1);
    }

    /// Whether `same` is true for one of the positions.
    fn holds(&self, same: impl Fn(Vec3) -> bool) -> bool {
        self.ring.iter().any(|p| same(*p))
    }
}

/// What a teleport most likely was ([`TeleportKind`]), from what the client knows before
/// applying it.
fn teleport_kind(c: &Core, sim: &(impl Sim + ?Sized), t: &crate::common::Teleport) -> TeleportKind {
    if c.respawned_unplaced {
        return TeleportKind::Respawn;
    }
    if !c.teleported_once {
        return TeleportKind::Spawn;
    }
    if sim.vehicle().is_some() {
        return TeleportKind::Dismount;
    }
    // x, y, z absolute and exactly a position we sent: where a movement check puts a player
    // back (the server's last accepted position is one the client sent, maybe several
    // packets ago under lag).
    let same = |p: Vec3| {
        t.x.to_bits() == p.x.to_bits()
            && t.y.to_bits() == p.y.to_bits()
            && t.z.to_bits() == p.z.to_bits()
    };
    // With the history on, the ring holds the positions sent before `c.sent.pos`.
    if t.relative & 0b111 == 0
        && (same(c.sent.pos) || (c.armed & super::armed::HISTORY != 0 && c.sent_ring.holds(same)))
    {
        return TeleportKind::Correction;
    }
    TeleportKind::Other
}

/// `position`: the pose the server sets, answered at once.
pub(super) fn teleport(
    c: &mut Core,
    sim: &mut (impl Sim + ?Sized),
    mut t: crate::common::Teleport,
) {
    if t.delta != Vec3::default() && !sane_delta(sim, &t) {
        // The position counts; the motion stays as it is (`setDeltaMovement` drops one
        // that is not finite): relative axes with nothing added, not turned.
        t.delta = Vec3::default();
        t.relative = t.relative & !(1 << 8) | 0b1110_0000;
    }
    if c.teleported_once {
        log::debug!(
            "[{}] t{} teleport {:?} {:?} {:?} yaw {:?} pitch {:?} flags {}; we had sent \
             {:?} {:?} {:?} yaw {:?} pitch {:?} ground {}",
            c.opts.name,
            c.tick,
            t.x,
            t.y,
            t.z,
            t.yaw,
            t.pitch,
            t.flags,
            c.sent.pos.x,
            c.sent.pos.y,
            c.sent.pos.z,
            c.sent.yaw,
            c.sent.pitch,
            c.sent.on_ground
        );
    }
    let (sent_before, pose_before) = (c.sent, c.pose);
    let kind = teleport_kind(c, &*sim, &t);
    c.respawned_unplaced = false;
    sim.teleport(&mut c.pose, &t);
    sim.teleport_sequence(c.sequence);
    if c.pending.teleports.len() < MAX_PENDING_TELEPORTS {
        c.pending.teleports.push(TeleportEvent {
            teleport: t,
            sent_before,
            pose_before,
            after: c.pose,
            kind,
        });
    }
    if c.opts.caps.teleport_confirm_pose {
        // 26.3 handleMovePlayer: one accept_teleportation with the pose the player
        // took (the server runs it through its movement checks), and
        // `gameMode.stopDestroyBlock()`.
        c.out.push(Outbound::TeleportConfirmPose {
            id: t.teleport_id.unwrap_or(0),
            pos: c.pose.pos,
            yaw: c.pose.yaw,
            pitch: c.pose.pitch,
        });
        c.hands.stop_destroy_block(&mut c.out);
    } else {
        if let Some(id) = t.teleport_id {
            c.out.push(Outbound::TeleportConfirm(id));
        }
        c.out.push(Outbound::Move(MovePacket::PositionLook {
            horizontal_collision: false,
            pos: c.pose.pos,
            yaw: c.pose.yaw,
            pitch: c.pose.pitch,
            on_ground: false,
        }));
    }
    // The server now has this pose; vanilla's lastReported* are not touched. The
    // history keeps the position sent before it.
    if c.armed & super::armed::HISTORY != 0 {
        c.sent_ring.record(c.sent.pos);
    }
    c.sent = Pose {
        on_ground: false,
        ..c.pose
    };
    if !c.teleported_once {
        log::debug!(
            "[{}] t{} spawn position {:.3} {:.3} {:.3}",
            c.opts.name,
            c.tick,
            c.pose.pos.x,
            c.pose.pos.y,
            c.pose.pos.z
        );
    }
    c.teleported_once = true;
    // 1.8.9: the first position closes the terrain screen.
    c.screens.terrain = None;
    c.pending.teleported = true;
}

/// `player_rotation` (1.21.2+): yaw and pitch, each with whether it is added to ours.
pub(super) fn rotate(
    c: &mut Core,
    (yaw, relative_yaw): (f32, bool),
    (pitch, relative_pitch): (f32, bool),
) {
    // ClientPacketListener.handleRotatePlayer: set (or add), answer with a look.
    let yaw = if relative_yaw { c.pose.yaw + yaw } else { yaw };
    let pitch = if relative_pitch {
        c.pose.pitch + pitch
    } else {
        pitch
    };
    c.pose.yaw = yaw;
    c.pose.pitch = pitch.clamp(-90.0, 90.0);
    c.rotation.reset(c.pose.yaw, c.pose.pitch);
    c.out.push(Outbound::LookAnswer {
        yaw: c.pose.yaw,
        pitch: c.pose.pitch,
    });
    c.sent.yaw = c.pose.yaw;
    c.sent.pitch = c.pose.pitch;
}

/// `face_player` / `player_look_at` (1.13+): the look goes to `target`, or to the entity (its
/// id, and whether to its eyes) when the client knows it.
pub(super) fn face_at(
    c: &mut Core,
    sim: &(impl Sim + ?Sized),
    from_eyes: bool,
    target: [f64; 3],
    entity: Option<(i32, bool)>,
) {
    // ClientPacketListener.handleLookAt: the entity's anchor when the client knows
    // the entity, else the packet's point; then LocalPlayer.lookAt. No answer: the
    // next movement packet carries the turn (`sent` stays).
    let [tx, ty, tz] = entity
        .and_then(|(id, eyes)| {
            let e = sim.entities()?.get(id)?;
            let [x, y, z] = e.drawn_position();
            let lift = if eyes {
                e.dimensions().map_or(0.0, |d| f64::from(d.eye_height))
            } else {
                0.0
            };
            Some([x, y + lift, z])
        })
        .unwrap_or(target);
    let mut from_y = c.pose.pos.y;
    if from_eyes {
        from_y += pick_eye_height(sim, c.opts.caps, c.pose.sneaking);
    }
    let (yaw, pitch) = ghast_physics::rotation::look_at(
        tx - c.pose.pos.x,
        ty - from_y,
        tz - c.pose.pos.z,
        c.opts.caps.look_at_float_horizontal,
    );
    c.pose.yaw = yaw;
    c.pose.pitch = pitch;
    if c.head_yaw.is_some() {
        c.head_yaw = Some(yaw);
    }
    c.rotation.reset(yaw, pitch);
}
