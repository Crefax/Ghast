//! The engine's share of the server resource packs ([`crate::packs`]): offers and removals
//! from the inbound packets, the answers as outbound packets, the events for the behaviour,
//! and the tick that drives delayed answers (deterministic: the clock is the tick count).

use super::*;
use crate::packs::{MAX_PENDING_PACKS, PackKey, ResourcePackOffer, ServerPacks};

impl Core {
    /// An offer (26.x `add_resource_pack`, 1.8 – 1.16 `resource_pack_send`).
    pub(super) fn pack_offer(&mut self, offer: ResourcePackOffer) {
        let setup = &self.opts.packs;
        self.packs
            .get_or_insert_with(|| ServerPacks::new(setup))
            .offer(offer);
        self.flush_packs();
    }

    /// A removal (26.x `remove_resource_pack`; `None`: all). With no pack ever offered it is a
    /// no-op, like in vanilla: nothing is allocated and no event is kept.
    pub(super) fn pack_pop(&mut self, id: Option<uuid::Uuid>) {
        let Some(p) = self.packs.as_deref_mut() else {
            return;
        };
        p.pop(id);
        self.flush_packs();
    }

    /// Moves the manager's answers to the outbound packets and its events to the pending
    /// events.
    pub(super) fn flush_packs(&mut self) {
        let Core {
            packs,
            out,
            pending,
            ..
        } = self;
        let Some(p) = packs.as_deref_mut() else {
            return;
        };
        let legacy = p.setup().legacy_answer;
        for (_, key, status) in p.answers.drain(..) {
            match key {
                PackKey::Id(id) => out.push(Outbound::ResourcePackStatus {
                    id,
                    result: status.wire(),
                }),
                PackKey::Legacy(hash) => {
                    if let Some(raw) = legacy.and_then(|f| f(&hash, status.wire())) {
                        out.push(Outbound::Raw(raw));
                    }
                }
            }
        }
        if !p.events.is_empty() || p.events_dropped > 0 {
            let more = pending.more();
            more.packs_dropped += std::mem::take(&mut p.events_dropped);
            for e in p.events.drain(..) {
                if more.packs.len() < MAX_PENDING_PACKS {
                    more.packs.push(e);
                } else {
                    more.packs_dropped += 1;
                }
            }
        }
    }
}

/// The tick's share: the manager's clock moves only while a timer waits (the plain tick tests
/// one `Option`).
#[inline]
pub(super) fn pack_tick(c: &mut Core) {
    if let Some(p) = c.packs.as_deref_mut()
        && p.next_due().is_some()
    {
        p.advance(1);
        c.flush_packs();
    }
}

impl<S: Sim> Engine<S> {
    /// A 1.8 – 1.16 offer the connection decoded.
    pub(crate) fn pack_offer(&mut self, offer: ResourcePackOffer) {
        self.core.pack_offer(offer);
    }

    /// The session's pack manager (`None` until a pack was offered), for the configuration
    /// state and the downloads.
    pub(crate) fn packs_mut(&mut self) -> &mut Option<Box<ServerPacks>> {
        &mut self.core.packs
    }

    /// The manager slot with the session's pack setup (for a reconfiguration).
    pub(crate) fn pack_slot(
        &mut self,
    ) -> (&mut Option<Box<ServerPacks>>, &crate::packs::PackSetup) {
        (&mut self.core.packs, &self.core.opts.packs)
    }

    /// See [`Core::flush_packs`] (after the configuration state or a download).
    pub(crate) fn flush_packs(&mut self) {
        self.core.flush_packs();
    }
}
