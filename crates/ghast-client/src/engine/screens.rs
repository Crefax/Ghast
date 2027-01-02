//! The screens the engine keeps besides the inventory's windows, the sign editor, the sleep
//! screen, a dialog and 1.8.9's terrain screen: how they open and close, their tick, and what an
//! open screen, sleep or death takes of the buttons and the movement keys.

use super::*;
use crate::dialog::{Dialog, DialogEvent};

/// The open screens. After a change of `sign`, `sleeping` or `dialog`: [`Core::update_rare`].
#[derive(Debug, Default)]
pub(super) struct Screens {
    /// The sign editor open now (`open_sign_entity`).
    pub(super) sign: Option<crate::sign::OpenSign>,
    /// The bed the player sleeps in (`PlayerEntity.isSleeping`).
    pub(super) sleeping: Option<ghast_protocol::BlockPos>,
    /// `PlayerEntity.sleepTimer` / `Player.sleepCounter` (0 – 100 while asleep).
    pub(super) sleep_ticks: u8,
    /// The dialog open now (26.1+ `show_dialog`).
    pub(super) dialog: Option<Arc<Dialog>>,
    /// Dialog events since the behaviour's last tick (kept out of [`TickEvents`]: almost always
    /// empty, they cost nothing per tick this way).
    pub(super) dialogs_pending: Vec<DialogEvent>,
    /// The dialog events of the behaviour's current tick.
    pub(super) dialogs: Vec<DialogEvent>,
    /// The keys held in the first movement step of the own inventory screen opened last
    /// ([`Capabilities::own_inventory_passes_keys`]; still released until let go once).
    pub(super) held_keys: Option<Controls>,
    /// 1.8.9 `DownloadingTerrainScreen`: open from a join or a dimension change until the
    /// first position, with its tick count ([`Capabilities::terrain_screen_keep_alive`]).
    pub(super) terrain: Option<u32>,
}

impl Screens {
    /// The sign editor, the sleep screen or a dialog is open: it takes the buttons.
    #[inline]
    pub(super) fn takes_buttons(&self) -> bool {
        self.sign.is_some() || self.sleeping.is_some() || self.dialog.is_some()
    }

    /// The sign editor or a dialog is open.
    #[inline]
    pub(super) fn sign_or_dialog(&self) -> bool {
        self.sign.is_some() || self.dialog.is_some()
    }

    /// `show_dialog`: it replaces the open one.
    pub(super) fn show_dialog(&mut self, d: Arc<Dialog>) {
        self.dialog = Some(d.clone());
        if self.dialogs_pending.len() < MAX_PENDING_DIALOGS {
            self.dialogs_pending.push(DialogEvent::Shown(d));
        }
    }

    /// `clear_dialog`.
    pub(super) fn clear_dialog(&mut self) {
        if self.dialog.take().is_some() && self.dialogs_pending.len() < MAX_PENDING_DIALOGS {
            self.dialogs_pending.push(DialogEvent::Cleared);
        }
    }

    /// The dialog events since the behaviour's last tick become the ones it sees now.
    #[inline(always)]
    pub(super) fn take_dialog_events(&mut self) {
        if !self.dialogs.is_empty() || !self.dialogs_pending.is_empty() {
            self.dialogs.clear();
            std::mem::swap(&mut self.dialogs, &mut self.dialogs_pending);
        }
    }
}

/// 1.8.9: a new world opens the terrain screen (`onGameJoin`, `onPlayerRespawn`), which sends
/// its keep-alives until the first position.
pub(super) fn open_terrain_screen(c: &mut Core) {
    if c.opts.caps.terrain_screen_keep_alive && c.opts.terrain_screen_keep_alive {
        c.screens.terrain = Some(0);
    }
}

/// `open_sign_entity` (`onSignEditorOpen` / `handleOpenSignEditor` → `openTextEdit`).
#[cold]
#[inline(never)]
pub(super) fn open_sign(c: &mut Core, sim: &(impl Sim + ?Sized), e: crate::sign::SignEditor) {
    use crate::sign::{OpenSign, SignCloseReason, SignEvent, SignRules};
    let rules = c.opts.caps.sign_editor;
    let here = sim.sign_at(e.pos);
    if rules == SignRules::Sided && here != Some(true) {
        // 26.x: no SignBlockEntity there → "Ignoring openTextEdit on an invalid entity"
        log::debug!(
            "[{}] t{} sign editor at {:?} ignored: no sign there",
            c.opts.name,
            c.tick,
            e.pos
        );
        push_sign(c, SignEvent::Ignored(e));
        return;
    }
    if c.screens.sign.is_some() {
        // setScreen(new): the old screen's removed() sends its lines
        close_sign_screen(c, Some(SignCloseReason::Replaced));
    }
    log::debug!(
        "[{}] t{} sign editor at {:?} (front {})",
        c.opts.name,
        c.tick,
        e.pos,
        e.front
    );
    c.screens.clear_dialog();
    c.screens.sign = Some(OpenSign {
        editor: e,
        // 1.16.5: the made-up block entity reads the block there on the first tick
        check_first_tick: rules == SignRules::FirstTickCheck && here != Some(true),
    });
    c.rare = true;
    push_sign(c, SignEvent::Opened(e));
}

/// The server opened or closed a window (`handleOpenScreen`, `handleContainerClose`): there is one
/// screen, so a sign editor (its lines go out) or a dialog open until now is gone.
#[inline]
pub(super) fn server_changed_screen(c: &mut Core) {
    if c.screens.sign_or_dialog() {
        close_sign_screen(c, Some(crate::sign::SignCloseReason::Replaced));
        c.screens.clear_dialog();
        c.update_rare();
    }
}

/// The sign screen goes away (`removed()`): its lines go out (the behaviour's, or four empty
/// ones). `reason`: the client closed it by itself (reported as an event).
pub(super) fn close_sign_screen(c: &mut Core, reason: Option<crate::sign::SignCloseReason>) {
    if let Some(s) = c.screens.sign.take() {
        c.update_rare();
        c.out.push(Outbound::UpdateSign {
            pos: s.editor.pos,
            front: s.editor.front,
            lines: Box::default(),
        });
        if let Some(r) = reason {
            push_sign(c, crate::sign::SignEvent::Closed(s.editor, r));
        }
    }
}

fn push_sign(c: &mut Core, e: crate::sign::SignEvent) {
    let m = c.pending.more();
    if m.signs.len() < MAX_PENDING_SIGNS {
        m.signs.push(e);
    }
}

/// Once per tick while a sign editor is open, the player sleeps or is dead ([`Core::rare`]),
/// or when the sim saw our sleeping position change: the sign screen's tick, then the sleep
/// timer (`sleepTimer++`, at most 100) and the sim's news; and the ticks of a death.
#[cold]
#[inline(never)]
pub(super) fn rare_screens_tick(
    c: &mut Core,
    sim: &(impl Sim + ?Sized),
    change: Option<Option<ghast_protocol::BlockPos>>,
) {
    if c.dead {
        c.death_ticks = c.death_ticks.saturating_add(1);
    }
    if c.screens.sign.is_some() {
        sign_screen_tick(c, sim);
    }
    if change.is_some() || c.screens.sleeping.is_some() {
        sleep_tick(c, change);
    }
}

/// The sign screen's tick (`Screen.tick` after the packets, before the key handling): 1.16.5
/// closes an editor opened where the client had no sign; 26.x closes it when the sign is gone
/// or the player too far (`AbstractSignEditScreen.isValid`).
#[cold]
#[inline(never)]
fn sign_screen_tick(c: &mut Core, sim: &(impl Sim + ?Sized)) {
    use crate::sign::{SignCloseReason, SignRules};
    let Some(s) = c.screens.sign else { return };
    let reason = if s.check_first_tick {
        // 1.16.5 sends the editor before the block (the vanilla client has its own placement
        // prediction there): air may be a sign ghast did not predict, so only another block
        // closes the editor
        let p = s.editor.pos;
        let other =
            sim.sign_at(p) == Some(false) && sim.block_query(p.x, p.y, p.z).is_some_and(|q| !q.air);
        if let Some(o) = &mut c.screens.sign {
            o.check_first_tick = false;
        }
        other.then_some(SignCloseReason::BlockGone)
    } else if c.opts.caps.sign_editor == SignRules::Sided {
        if sim.sign_at(s.editor.pos) != Some(true) {
            Some(SignCloseReason::BlockGone)
        } else {
            // Player.isWithinBlockInteractionRange(pos, 4.0): the block's box to the eyes
            let eye = c.pose.pos.y + pick_eye_height(sim, c.opts.caps, c.pose.sneaking);
            let p = s.editor.pos;
            let d = |v: f64, lo: i32| (f64::from(lo) - v).max(v - f64::from(lo + 1)).max(0.0);
            let (dx, dy, dz) = (d(c.pose.pos.x, p.x), d(eye, p.y), d(c.pose.pos.z, p.z));
            let max = sim.block_interaction_range() + 4.0;
            (dx * dx + dy * dy + dz * dz >= max * max).then_some(SignCloseReason::TooFar)
        }
    } else {
        None
    };
    if reason.is_some() {
        close_sign_screen(c, reason);
    }
}

fn sleep_tick(c: &mut Core, change: Option<Option<ghast_protocol::BlockPos>>) {
    match change {
        Some(Some(bed)) => fell_asleep(c, bed),
        Some(None) => woke_up(c),
        None => {}
    }
    if c.screens.sleeping.is_some() {
        c.screens.sleep_ticks = (c.screens.sleep_ticks + 1).min(100);
        // The sleep screen holds the mouse: the tick's look step takes the held-look path
        // (`tick::held_look`), so the plain tick tests no sleep flag there.
        c.gate_tick = true;
        c.armed |= armed::GATE;
    }
}

/// The player is asleep in `bed` (already put on it).
#[cold]
#[inline(never)]
pub(super) fn fell_asleep(c: &mut Core, bed: ghast_protocol::BlockPos) {
    log::debug!(
        "[{}] t{} asleep in the bed at {:?}",
        c.opts.name,
        c.tick,
        bed
    );
    c.screens.sleeping = Some(bed);
    c.rare = true;
    c.screens.sleep_ticks = 0;
    let m = c.pending.more();
    m.sleep.push(crate::common::SleepEvent::FellAsleep(bed));
}

/// The player woke up.
#[cold]
#[inline(never)]
pub(super) fn woke_up(c: &mut Core) {
    if c.screens.sleeping.take().is_some() {
        c.update_rare();
        log::debug!("[{}] t{} woke up", c.opts.name, c.tick);
        let m = c.pending.more();
        m.sleep.push(crate::common::SleepEvent::WokeUp);
    }
}

/// The key handling's screen state with a sign editor or a dialog open, asleep or dead
/// ([`Core::rare`]): whether a screen is open (these screens count), whether the buttons
/// are taken (a screen or the death screen) and the eye height of the pick.
#[cold]
#[inline(never)]
pub(super) fn rare_keys(c: &Core, sim: &(impl Sim + ?Sized)) -> (bool, bool, f64) {
    let gui = c.inv.gui_open() || c.screens.takes_buttons();
    (
        gui,
        gui || c.dead,
        pick_eye_height(sim, c.opts.caps, c.pose.sneaking),
    )
}

/// The player's tick in a nether portal with a screen open (1.12.2 / 1.16.5 `updateNausea`, 26.x
/// `LocalPlayer.handlePortalTransitionEffect`): every screen that does not pause a singleplayer
/// game closes, a container and the player's inventory with their packet, on 26.x the sign editor
/// with its lines and a dialog that says so. (The sleep and the death screen come back at once.)
#[cold]
#[inline(never)]
pub(super) fn portal_closes_screens(c: &mut Core, sim: &(impl Sim + ?Sized)) {
    if c.dead || !sim.in_nether_portal() {
        return;
    }
    if c.inv.gui_open() {
        log::debug!("[{}] t{} a portal closed the screen", c.opts.name, c.tick);
        let id = c.inv.window().map_or(0, |w| w.id() as u8);
        // (as if the server had closed it: the behaviour sees `closed`)
        c.inv.on_close_window();
        c.open_window = 0;
        let o = ghast_inventory::Outgoing::CloseWindow(id);
        c.out.push(Outbound::Inventory(o));
    }
    if c.opts.caps.sign_editor == crate::sign::SignRules::Sided {
        close_sign_screen(c, Some(crate::sign::SignCloseReason::Portal));
    }
    if c.screens.dialog.as_ref().is_some_and(|d| !d.pause) {
        c.screens.clear_dialog();
        c.update_rare();
    }
}

/// The movement keys of this tick's step: [`Controls::NONE`] while dead (`isMovementBlocked`
/// at health 0; the death screen released the keys) and, unless switched off
/// ([`crate::Client::gui_releases_keys`]), while a screen is open (a window, the player
/// inventory, a dialog: `setScreen` releases every key and the screen takes the keyboard;
/// 1.16.5's own inventory passes the keys pressed while it is open, [`screen_controls`]).
#[inline]
pub(super) fn movement_controls(c: &mut Core) -> Controls {
    if c.rare {
        rare_controls(c)
    } else if c.opts.gui_releases_keys && c.inv.gui_open() {
        screen_controls(c)
    } else {
        c.controls
    }
}

/// [`movement_controls`] with a sign editor or a dialog open, asleep, dead or looking through
/// another entity ([`Core::rare`]).
#[cold]
#[inline(never)]
fn rare_controls(c: &mut Core) -> Controls {
    // asleep: `isImmobile` (and the sleep screen holds the keys)
    if c.dead || c.screens.sleeping.is_some() {
        Controls::NONE
    } else if c.opts.gui_releases_keys && (c.inv.gui_open() || c.screens.sign_or_dialog()) {
        screen_controls(c)
    } else if c.camera.is_some() {
        // `tickNewAi`: the keys do not move a player who looks through another entity; sneaking is
        // how it asks for its own eyes back
        Controls {
            sneak: c.controls.sneak,
            ..Controls::NONE
        }
    } else {
        c.controls
    }
}

/// The keys of a step with a screen open: none, except on the own inventory screen of a
/// version whose screen passes key events ([`Capabilities::own_inventory_passes_keys`]):
/// the keys held when it opened stay released (`KeyBinding.unpressAll`; the screen gets no
/// new press of them) until the behaviour lets go of them once, every key pressed after that
/// applies. Key repeats of a key held through the opening (the OS repeats a held key after
/// its repeat delay) are not modelled: such a key stays released, a possible input.
#[cold]
#[inline(never)]
fn screen_controls(c: &mut Core) -> Controls {
    if !c.opts.caps.own_inventory_passes_keys
        || !c.inv.inventory_open()
        || c.screens.sign_or_dialog()
    {
        return Controls::NONE;
    }
    let keys = c.controls;
    let held = c.screens.held_keys.get_or_insert(keys);
    // A key let go of leaves the held set: its next press passes through.
    let still = |h: bool, k: bool| h && k;
    *held = Controls {
        forward: still(held.forward, keys.forward),
        back: still(held.back, keys.back),
        left: still(held.left, keys.left),
        right: still(held.right, keys.right),
        jump: still(held.jump, keys.jump),
        sneak: still(held.sneak, keys.sneak),
        sprint: still(held.sprint, keys.sprint),
    };
    Controls {
        forward: keys.forward && !held.forward,
        back: keys.back && !held.back,
        left: keys.left && !held.left,
        right: keys.right && !held.right,
        jump: keys.jump && !held.jump,
        sneak: keys.sneak && !held.sneak,
        sprint: keys.sprint && !held.sprint,
    }
}
