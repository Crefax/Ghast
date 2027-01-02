//! [`TickContext`]'s screens: the inventory and window clicks, the special menus (anvil, loom,
//! mount, buttons, trades), opening and closing the inventory, the server's dialogs and the
//! sign editor.

use super::*;

impl TickContext<'_> {
    /// The inventory: player slots, cursor, the open window, the pending click.
    #[must_use]
    pub fn inventory(&self) -> &ghast_inventory::Inventory {
        &self.core.inv
    }

    /// Clicks in the open screen (`window_click`, written now). Refused (nothing sent) while
    /// the player is dead ([`ClickRefused::Dead`]), while the player is turning (the look changed in the last movement step or an aim is set for
    /// this tick: clicks only while still) or when the inventory refuses it (one click in
    /// flight, same-tick packet order, unpredictable result, …). The result arrives in
    /// [`TickEvents::inventory`] on a later tick.
    pub fn click(&mut self, click: ghast_inventory::Click) -> Result<ClickTicket, ClickRefused> {
        self.still()?;
        let o = self
            .core
            .inv
            .click(click)
            .map_err(ClickRefused::Inventory)?;
        // the screen's own packets of this click (1.16.5 anvil rename_item) go first
        for s in self.core.inv.take_screen_packets() {
            self.core.out.push(Outbound::Inventory(s));
        }
        let ticket = match &o {
            ghast_inventory::Outgoing::Click(p) => ClickTicket {
                window_id: i32::from(p.window_id),
                action: p.action,
            },
            // 26.x: no confirm exists; the inventory reports the click under ghast's own
            // action number once it settled (or the server corrected it).
            ghast_inventory::Outgoing::ContainerClick(p) => ClickTicket {
                window_id: p.window_id,
                action: p.action,
            },
            // the 26.x creative screen's packets: applied at once, no result will follow
            _ => ClickTicket {
                window_id: -1,
                action: -1,
            },
        };
        self.core.out.push(Outbound::Inventory(o));
        Ok(ticket)
    }

    /// Whether [`TickContext::click`] would refuse right now for a reason other than the click
    /// itself, without sending or changing anything: [`ClickRefused::Dead`],
    /// [`ClickRefused::Turning`] (the look changed in the last movement step, or an aim is set
    /// for this tick — check after this tick's `set_aim`), or the inventory's own reason
    /// ([`ghast_inventory::Inventory::can_click`]: a click in flight, a resync, a click or open
    /// earlier in this tick, no screen open).
    pub fn can_click(&self) -> Result<(), ClickRefused> {
        self.still()?;
        self.core.inv.can_click().map_err(ClickRefused::Inventory)
    }

    /// Clicks and opening the inventory need a living player that is not turning.
    pub(super) fn still(&self) -> Result<(), ClickRefused> {
        if self.core.dead {
            return Err(ClickRefused::Dead);
        }
        if self.core.turned || self.core.aimed {
            return Err(ClickRefused::Turning);
        }
        Ok(())
    }

    /// Renames the item in the open anvil (26.1 `rename_item`, written now; nothing is sent
    /// when the name did not change or the input slot is empty). An empty name removes a
    /// custom name.
    pub fn anvil_rename(&mut self, name: &str) -> Result<(), ClickRefused> {
        if let Some(o) = self
            .core
            .inv
            .anvil_rename(name)
            .map_err(ClickRefused::Inventory)?
        {
            self.core.out.push(Outbound::Inventory(o));
        }
        Ok(())
    }

    /// Selects a banner pattern in the open loom (26.1 `container_button_click`, written now;
    /// nothing is sent for a pattern the loom does not offer).
    pub fn select_loom_pattern(&mut self, index: i32) -> Result<(), ClickRefused> {
        #[cfg(ghast_modern)]
        if let Some(o) = self
            .core
            .inv
            .select_loom_pattern_modern(index)
            .map_err(ClickRefused::Inventory)?
        {
            self.core.out.push(Outbound::Inventory(o));
        }
        #[cfg(not(ghast_modern))]
        let _ = index;
        Ok(())
    }

    /// 1.8 – 1.16.5: what the open mount screen's saddle and armor slots take, read off the
    /// mount entity (see [`ghast_inventory::Inventory::set_mount_rules`]); until then clicks that
    /// need them (a saddle, horse armor or carpet into those slots) are refused. Nothing is sent.
    pub fn set_mount_rules(&mut self, rules: Option<ghast_inventory::MountRules>) {
        self.core.inv.set_mount_rules(rules);
    }

    /// Presses a menu button the way its screen does (`enchant_item` / 26.x
    /// `container_button_click`, written now when the menu takes it; nothing is sent when the
    /// client's own check refuses it): an enchanting table option (every version; refused
    /// without its cost, item, lapis or levels, as the real client does), a stonecutter recipe,
    /// a loom pattern, a lectern page / take book (1.16.5 and 26.x). The stonecutter and the
    /// loom update their result like the client. See
    /// [`ghast_inventory::Inventory::click_button`].
    pub fn click_button(&mut self, index: i32) -> Result<(), ClickRefused> {
        if let Some(o) = self
            .core
            .inv
            .click_button(index)
            .map_err(ClickRefused::Inventory)?
        {
            self.core.out.push(Outbound::Inventory(o));
        }
        Ok(())
    }

    /// 26.x recipe book: places recipe `display_id` (the server's id from `recipe_book_add`;
    /// `make_all`: shift held) into the open player inventory (not the creative screen),
    /// crafting table or furnace (`place_recipe`, written now). The server fills the grid
    /// and sends the slots: wait for them before the next click. Refused like
    /// [`TickContext::click`] while dead or turning, and on the legacy versions
    /// ([`ghast_inventory::ClickError::NoScreen`]). See
    /// [`ghast_inventory::Inventory::place_recipe_modern`].
    pub fn place_recipe(&mut self, display_id: i32, make_all: bool) -> Result<(), ClickRefused> {
        self.still()?;
        #[cfg(ghast_modern)]
        {
            let o = self
                .core
                .inv
                .place_recipe_modern(display_id, make_all)
                .map_err(ClickRefused::Inventory)?;
            let ghast_inventory::Outgoing::PlaceRecipe {
                window_id,
                display_id,
                make_all,
            } = o
            else {
                return Ok(());
            };
            // written as its own typed packet (the version's shared inventory encoder links
            // only the packets the screens send every session)
            macro_rules! place {
                ($v:ident) => {
                    self.send_packet(&ghast_protocol::$v::play::serverbound::CraftRecipeRequest {
                        window_id,
                        recipe_id: display_id,
                        make_all,
                    })
                };
            }
            let r = match self.version().instance() {
                #[cfg(feature = "v26_1")]
                GameVersion::V26_1 => place!(v26_1),
                #[cfg(feature = "v26_2")]
                GameVersion::V26_2 => place!(v26_2),
                #[cfg(feature = "v26_3")]
                GameVersion::V26_3 => place!(v26_3),
                #[cfg(feature = "v26_4")]
                GameVersion::V26_4 => place!(v26_4),
                _ => Ok(()),
            };
            debug_assert!(r.is_ok(), "{r:?}");
            Ok(())
        }
        #[cfg(not(ghast_modern))]
        {
            let _ = (display_id, make_all);
            Err(ClickRefused::Inventory(
                ghast_inventory::ClickError::NoScreen,
            ))
        }
    }

    /// Selects a trade in the open villager screen (1.8 / 1.12 `MC|TrSel`, 1.16.5 / 26.1
    /// `select_trade`, written now; the output is looked up again for that offer and, from
    /// 1.16.5 on, the payment slots are refilled like the real screen).
    pub fn select_trade(&mut self, index: i32) -> Result<(), ClickRefused> {
        let o = self
            .core
            .inv
            .select_trade(index)
            .map_err(ClickRefused::Inventory)?;
        self.core.out.push(Outbound::Inventory(o));
        Ok(())
    }

    /// Opens the player inventory GUI (1.8: the "open inventory" client command; 1.16: nothing
    /// is sent). Window 0 clicks need it open. Refused like [`TickContext::click`] while the
    /// player is dead or turning (a screen opened mid-turn would refuse every click until the
    /// player is still anyway).
    pub fn open_inventory(&mut self) -> Result<(), ClickRefused> {
        self.still()?;
        // The keys held from now are released by the new screen (1.16.5 passes later presses).
        self.core.screens.held_keys = None;
        if let Some(o) = self
            .core
            .inv
            .open_inventory()
            .map_err(ClickRefused::Inventory)?
        {
            self.core.out.push(Outbound::Inventory(o));
        }
        // 1.8 – 1.16.5 creative mode: the creative screen's listener broadcasts right after
        let echo = self.core.inv.take_creative_echo_legacy();
        if !echo.is_empty() {
            self.core
                .out
                .push(Outbound::Inventory(ghast_inventory::Outgoing::Creative(
                    echo,
                )));
        }
        Ok(())
    }

    /// Closes the open GUI (`close_window` with its id; 0 for the player inventory).
    pub fn close_window(&mut self) -> Result<(), ClickRefused> {
        let o = self.core.inv.close().map_err(ClickRefused::Inventory)?;
        self.core.out.push(Outbound::Inventory(o));
        // Vanilla closeHandledScreen: the container ends on the client too.
        self.core.open_window = 0;
        Ok(())
    }

    /// The sign editor the server has open now (`open_sign_entity`; see [`crate::sign`]).
    /// While it is open the movement keys are released and the mouse buttons are up.
    #[must_use]
    pub fn sign_editor(&self) -> Option<crate::sign::SignEditor> {
        self.core.screens.sign.map(|s| s.editor)
    }

    /// Types up to four lines into the open sign editor and presses Done: the lines go
    /// through the vanilla screen's character filter ([`crate::sign::vanilla_line`]; missing
    /// lines are empty) and `update_sign` is written now, in call order with the other
    /// actions, before this tick's movement packet. The editor closes.
    ///
    /// ```no_run
    /// # fn f(ctx: &mut ghast_client::TickContext<'_>) {
    /// if ctx.sign_editor().is_some() {
    ///     let _ = ctx.write_sign(&["Hello", "from", "ghast"]);
    /// }
    /// # }
    /// ```
    ///
    /// # Errors
    /// [`crate::sign::SignError::NotOpen`] without an open editor,
    /// [`crate::sign::SignError::TooManyLines`] for more than four lines (nothing is sent).
    pub fn write_sign(&mut self, lines: &[&str]) -> Result<(), crate::sign::SignError> {
        let l = crate::sign::lines(lines)?;
        let s = self
            .core
            .screens
            .sign
            .take()
            .ok_or(crate::sign::SignError::NotOpen)?;
        self.core.update_rare();
        self.core.out.push(Outbound::UpdateSign {
            pos: s.editor.pos,
            front: s.editor.front,
            lines: l,
        });
        Ok(())
    }

    /// Closes the open sign editor without typing (Done or Escape): vanilla sends the text the
    /// screen started with; ghast sends four empty lines (see [`crate::sign`]: it does not
    /// keep sign text), written now.
    ///
    /// # Errors
    /// [`crate::sign::SignError::NotOpen`] without an open editor.
    pub fn close_sign(&mut self) -> Result<(), crate::sign::SignError> {
        self.write_sign(&[])
    }

    /// The bed the player sleeps in (its head block), `None` when awake. While asleep the
    /// sleep screen is open: the movement keys and mouse buttons do nothing, the look does not
    /// turn (1.16.5+ also levels the pitch to 0), and the player lies on the bed
    /// (`TickEvents::sleep` reports falling asleep and waking up).
    #[must_use]
    pub fn sleeping(&self) -> Option<ghast_protocol::BlockPos> {
        self.core.screens.sleeping
    }

    /// The sleep timer (`sleepTimer` / `sleepCounter`): ticks asleep, at most 100 (the server
    /// skips the night once every player has slept 100 ticks).
    #[must_use]
    pub fn sleep_ticks(&self) -> u8 {
        if self.core.screens.sleeping.is_some() {
            self.core.screens.sleep_ticks
        } else {
            0
        }
    }

    /// Presses the sleep screen's "Leave Bed" button: `entity_action` `STOP_SLEEPING`, written
    /// now (the server wakes the player up and moves it next to the bed; the client stays
    /// asleep until then). `false` (nothing sent) when not asleep.
    pub fn leave_bed(&mut self) -> bool {
        let c = &mut *self.core;
        if c.screens.sleeping.is_none() {
            return false;
        }
        c.out.push(Outbound::EntityAction {
            entity_id: c.entity_id,
            action: crate::common::EntityAction::LeaveBed,
        });
        true
    }

    /// Edits the book and quill in the main hand (or the off hand) as the vanilla book screen
    /// does when the pages are typed and Done is pressed (`title: None`), or Sign, the title
    /// and Finalize (`title: Some`): the pages and title go through the screen's filter and
    /// limits, the version's packet is written now (in call order, before this tick's
    /// movement packet) and the held stack changes as vanilla's does. See [`crate::book`].
    /// Vanilla opens the screen with a right click (the item use goes out first): anticheats
    /// such as Grim flag an edit without that use, and Paper kicks edits less than 20 ticks
    /// apart (`ghast_ext::Bot::edit_book` does the right click).
    ///
    /// ```no_run
    /// # fn f(ctx: &mut ghast_client::TickContext<'_>) {
    /// let _ = ctx.edit_book(false, &["Page one", "Page two"], Some("My book"));
    /// # }
    /// ```
    ///
    /// # Errors
    /// [`crate::book::BookError`]: no book and quill in that hand, too many pages, a blank
    /// title, the off hand on 1.8.9. Nothing is sent then.
    pub fn edit_book(
        &mut self,
        off_hand: bool,
        pages: &[&str],
        title: Option<&str>,
    ) -> Result<(), crate::book::BookError> {
        use crate::book::{BookEdit, BookError, BookRules};
        let c = &mut *self.core;
        let rules = c.opts.caps.book;
        if off_hand && rules == BookRules::Legacy18 {
            return Err(BookError::OffHand);
        }
        let (writable, written) =
            crate::book::book_items(c.opts.caps.data).ok_or(BookError::NoBook)?;
        let held = if off_hand {
            c.inv.offhand()
        } else {
            c.inv.held()
        }
        .filter(|s| s.id() == writable)
        .ok_or(BookError::NoBook)?
        .clone();
        let (pages, title) = crate::book::prepare(rules, pages, title)?;
        let slot = match c.opts.caps.version {
            // BookUpdateC2SPacket names the hand up to 1.16.3
            GameVersion::V1_16_2 | GameVersion::V1_16_3 => i32::from(off_hand),
            _ if off_hand => 40,
            _ => i32::from(c.inv.selected()),
        };
        let (stack, after) = match rules {
            BookRules::Pages => {
                // Done updates the held book's content; Sign leaves it to the server
                #[cfg(ghast_modern)]
                let after = if title.is_none() {
                    crate::book::modern_stack(&held, &pages, c.opts.caps.data)
                } else {
                    None
                };
                #[cfg(not(ghast_modern))]
                let after = None;
                (None, after)
            }
            _ => {
                let s = crate::book::nbt_stack(
                    rules,
                    &held,
                    &pages,
                    title.as_deref(),
                    &c.opts.name,
                    written,
                );
                (Some(s.clone()), Some(s))
            }
        };
        if let Some(s) = after {
            c.inv.set_hand(off_hand, Some(s));
        }
        c.out.push(Outbound::EditBook(Box::new(BookEdit {
            slot,
            pages,
            title,
            stack,
        })));
        Ok(())
    }

    /// The dialog the server has open now (26.1+, only with [`Interests::DIALOGS`]; see
    /// [`crate::dialog`]). While it is open the movement keys are released and the mouse buttons
    /// are up.
    #[must_use]
    pub fn dialog(&self) -> Option<&crate::dialog::Dialog> {
        self.core.screens.dialog.as_deref()
    }

    /// Dialogs the server showed and closed since the behaviour's previous tick, in arrival
    /// order (26.1+, only with [`Interests::DIALOGS`]; [`TickContext::dialog`] is the one open
    /// now). Like [`TickContext::events`], kept while the behaviour is on hold.
    #[must_use]
    pub fn dialog_events(&self) -> &[crate::dialog::DialogEvent] {
        &self.core.screens.dialogs
    }

    /// Answers the open dialog the way vanilla does for that button (or Escape): the packets
    /// vanilla sends are written now, in call order with the other actions (`chat_command`
    /// for a command that needs no confirmation, `custom_click_action` for a custom action;
    /// client-only actions send nothing), and the dialog closes, stays or is replaced as its
    /// `after_action` and the action say.
    pub fn answer_dialog(
        &mut self,
        answer: &crate::dialog::DialogAnswer,
    ) -> Result<crate::dialog::DialogOutcome, crate::dialog::DialogRefused> {
        use crate::dialog::{CommandCheck, DialogOutcome, DialogRefused, DialogSent, Effect, Next};
        let d = self
            .core
            .screens
            .dialog
            .clone()
            .ok_or(DialogRefused::NoDialog)?;
        let (effect, mut next) = crate::dialog::resolve(&d, answer)?;
        let sent = match effect {
            Effect::Nothing => DialogSent::Nothing,
            Effect::Custom { id, payload } => {
                self.core.out.push(Outbound::CustomClickAction {
                    id: id.clone(),
                    payload: crate::dialog::payload_nbt(payload.as_ref()),
                });
                DialogSent::Custom(id)
            }
            Effect::Command(command) => match ((self.commands)(&command), answer.confirms()) {
                (CommandCheck::NoIssues, _)
                | (CommandCheck::ParseErrors | CommandCheck::PermissionsRequired, true) => {
                    self.core.out.push(Outbound::DialogCommand(command.clone()));
                    DialogSent::Command(command)
                }
                (CommandCheck::SignatureRequired, true) => {
                    // "Suggest command": the player sends it from the chat line.
                    self.core.out.push(Outbound::Chat(format!("/{command}")));
                    DialogSent::Command(command)
                }
                (check, _) => {
                    // The confirmation screen returns to the dialog when cancelled.
                    next = Next::Stay;
                    DialogSent::CommandHeld { command, check }
                }
            },
        };
        let (open, waiting) = match next {
            Next::Stay => (Some(d.clone()), false),
            Next::Closed => (None, false),
            Next::Waiting => (None, true),
            Next::Open(n) => (Some(n), false),
        };
        if let Some(n) = &open
            && !Arc::ptr_eq(n, &d)
        {
            self.core
                .screens
                .dialogs_pending
                .push(crate::dialog::DialogEvent::Shown(n.clone()));
        }
        self.core.screens.dialog = open.clone();
        self.core.update_rare();
        Ok(DialogOutcome {
            sent,
            open,
            waiting,
        })
    }
}
