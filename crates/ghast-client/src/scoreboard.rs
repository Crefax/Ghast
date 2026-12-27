//! The client scoreboard's objectives, scores and display slots on every version
//! (`Interests::SCOREBOARD`), as the vanilla client keeps them from the scoreboard packets
//! (`scoreboard_objective`, `scoreboard_score`, `display_scoreboard` / 26.x
//! `set_display_objective`, and 26.x `reset_score`). The teams are in [`crate::teams`].
//!
//! ```
//! let board = ghast_client::scoreboard::Scoreboard::default();
//! assert!(board.sidebar(None).is_none());
//! ```

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use bytes::Bytes;
use ghast_protocol::chat::Component;
use ghast_protocol::codec::Reader;
use ghast_protocol::nbt::AnonNbt;

use crate::common::Revision;

/// The field formats of a version's scoreboard packets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // one variant per version row; single-version builds use one
pub(crate) enum Layout {
    /// 1.8 – 1.12.2: display names and the render type as strings, display slot as a byte.
    V1_8,
    /// 1.13 – 1.16.5: display names as chat JSON, the render type as a VarInt.
    V1_16,
    /// 26.x: display names as NBT components, number formats, `reset_score`, the display slot
    /// as a VarInt.
    V26,
}

/// Which scoreboard packet a [`ScoreboardPacket`] holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // `Reset` exists on 26.x only
pub(crate) enum Kind {
    /// `scoreboard_objective`: add, remove or update an objective.
    Objective,
    /// `scoreboard_score`: set (legacy: also remove) a score.
    Score,
    /// 26.x `reset_score`.
    Reset,
    /// `display_scoreboard` / `set_display_objective`.
    Display,
}

/// The body of one scoreboard packet ([`crate::common::Inbound::Scoreboard`]): parsed by the
/// engine only when the behaviour asks for [`crate::Interests::SCOREBOARD`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScoreboardPacket {
    body: Bytes,
    kind: Kind,
    layout: Layout,
}

impl ScoreboardPacket {
    pub(crate) fn new(body: Bytes, kind: Kind, layout: Layout) -> Self {
        ScoreboardPacket { body, kind, layout }
    }

    /// The raw packet body.
    #[must_use]
    pub fn body(&self) -> &Bytes {
        &self.body
    }
}

/// The decoders' constructor: the packet's body (a cheap `Bytes` clone), parsed later.
#[allow(dead_code)] // the no-version build decodes nothing
pub(crate) fn inbound(
    raw: &ghast_protocol::RawPacket,
    kind: Kind,
    layout: Layout,
) -> crate::common::Inbound {
    crate::common::Inbound::Scoreboard(ScoreboardPacket::new(raw.body.clone(), kind, layout))
}

/// The display slot of the tab list.
pub const LIST: u8 = 0;
/// The display slot of the sidebar (for players without a team colour or without an objective
/// in their colour's slot).
pub const SIDEBAR: u8 = 1;
/// The display slot below the name tags.
pub const BELOW_NAME: u8 = 2;
/// The first of the 16 team-colour sidebar slots: `SIDEBAR_TEAM + colour` (0 black … 15
/// white, the colour of [`crate::teams::Team::color`]).
pub const SIDEBAR_TEAM: u8 = 3;
/// Number of display slots.
const SLOTS: usize = 19;

/// How a number is drawn (26.x `NumberFormat`; `#[non_exhaustive]`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum NumberFormat {
    /// Not drawn.
    Blank,
    /// The number in a style (colour, bold …; the style itself is not kept).
    Styled,
    /// This text instead of the number (plain text).
    Fixed(String),
}

/// How a number is drawn, as the server sent it (26.x `NumberFormat`): [`NumberFormat`] with the
/// style and the text's own look ([`Objective::number_style`], [`Score::number_style`]).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum NumberStyle {
    /// Not drawn.
    Blank,
    /// The number in this style: a component without a text (`{"color":"red","bold":true}` with
    /// [`Component::to_json`]).
    Styled(Component),
    /// This text instead of the number.
    Fixed(Component),
}

/// One scoreboard objective with its scores (`#[non_exhaustive]`: read-only, fields may be
/// added).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Objective {
    /// The objective's name (its key).
    pub name: Box<str>,
    /// Display name as plain text (1.8 / 1.12 the string as sent, with any `§` codes).
    pub display_name: String,
    /// Drawn as hearts instead of numbers (render type `hearts`).
    pub hearts: bool,
    /// 26.x: how its numbers are drawn (`None`: as numbers, or a score's own format).
    pub number_format: Option<NumberFormat>,
    scores: HashMap<Box<str>, Score>,
    /// 1.13+: the values as the packet had them, in `layout` (one copy, read by
    /// [`Objective::display_name_component`] and [`Objective::number_style`]). Empty on 1.8 –
    /// 1.12.2, where the display name is the string itself.
    sent: Box<[u8]>,
    layout: Layout,
}

impl Objective {
    /// The display name as the server sent it, with its colours and fonts
    /// ([`Component::to_json`] reads it as JSON on every version). Made on each call: read it
    /// when [`Scoreboard::revision`] changed.
    #[must_use]
    pub fn display_name_component(&self) -> Component {
        let sent = Bytes::copy_from_slice(&self.sent);
        let r = &mut Reader::new(&sent);
        let c = match self.layout {
            Layout::V1_8 => None,
            Layout::V1_16 => r.read_string().ok().map(Component::from_json),
            Layout::V26 => AnonNbt::read(r).ok().map(Component::from_nbt),
        };
        c.unwrap_or_else(|| Component::from_text(&*self.display_name))
    }

    /// 26.x: how its numbers are drawn, with the style (`None`: as numbers in the place's own
    /// colour, or a score's own style).
    #[must_use]
    pub fn number_style(&self) -> Option<NumberStyle> {
        self.number_format.as_ref()?;
        let sent = Bytes::copy_from_slice(&self.sent);
        let r = &mut Reader::new(&sent);
        AnonNbt::read(r).ok()?;
        r.read_varint().ok()?;
        optional_style(r)
    }

    /// The score of an owner (a player's name, an entity's UUID string or any fake name).
    #[must_use]
    pub fn score(&self, owner: &str) -> Option<&Score> {
        self.scores.get(owner)
    }

    /// Every score as `(owner, score)`, in no particular order.
    pub fn scores(&self) -> impl Iterator<Item = (&str, &Score)> {
        self.scores.iter().map(|(k, v)| (&**k, v))
    }
}

/// One score (`#[non_exhaustive]`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Score {
    /// The value.
    pub value: i32,
    /// 26.x: the text shown instead of the owner's name (plain text).
    pub display_name: Option<String>,
    /// 26.x: this score's number format (over the objective's).
    pub number_format: Option<NumberFormat>,
    /// 26.x, with a display name or number format: both as the packet had them.
    sent: Option<Box<[u8]>>,
}

/// A 26.x score's display name and number format as sent when it has neither.
const PLAIN_SCORE: &[u8] = &[0, 0];

impl Score {
    fn new(value: i32) -> Self {
        Score {
            value,
            display_name: None,
            number_format: None,
            sent: None,
        }
    }

    /// 26.x: the text shown instead of the owner's name, as the server sent it
    /// ([`Component::to_json`]). Made on each call.
    #[must_use]
    pub fn display_name_component(&self) -> Option<Component> {
        self.display_name.as_ref()?;
        let sent = Bytes::copy_from_slice(self.sent.as_ref()?);
        let r = &mut Reader::new(&sent);
        r.read_bool().ok()?;
        Some(Component::from_nbt(AnonNbt::read(r).ok()?))
    }

    /// 26.x: how this score's number is drawn, with the style (over the objective's).
    #[must_use]
    pub fn number_style(&self) -> Option<NumberStyle> {
        self.number_format.as_ref()?;
        let sent = Bytes::copy_from_slice(self.sent.as_ref()?);
        let r = &mut Reader::new(&sent);
        if r.read_bool().ok()? {
            AnonNbt::read(r).ok()?;
        }
        optional_style(r)
    }
}

/// The client scoreboard: objectives with their scores, and the display slots.
#[derive(Debug, Clone, Default)]
pub struct Scoreboard {
    objectives: HashMap<Box<str>, Objective>,
    display: [Option<Box<str>>; SLOTS],
    /// 1.8 – 1.16.5 sidebar cut (see [`Scoreboard::sidebar`]); set from the packets' layout,
    /// which is a per-version constant.
    legacy_cut: bool,
    revision: Revision,
}

impl Scoreboard {
    /// A number that is another one after every change of the scoreboard (and after a join, on
    /// 26.x a reconfiguration, which starts with an empty one): equal to the last one read means
    /// nothing changed. Good for that comparison only.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision.get()
    }

    /// The objective with this name.
    #[must_use]
    pub fn objective(&self, name: &str) -> Option<&Objective> {
        self.objectives.get(name)
    }

    /// Every objective, in no particular order.
    pub fn objectives(&self) -> impl Iterator<Item = &Objective> {
        self.objectives.values()
    }

    /// The objective shown in a display slot ([`LIST`], [`SIDEBAR`], [`BELOW_NAME`],
    /// [`SIDEBAR_TEAM`]` + colour`), if any.
    #[must_use]
    pub fn displayed(&self, slot: u8) -> Option<&Objective> {
        self.objectives
            .get(self.display.get(usize::from(slot))?.as_deref()?)
    }

    /// The score of `owner` in `objective`.
    #[must_use]
    pub fn score(&self, owner: &str, objective: &str) -> Option<&Score> {
        self.objectives.get(objective)?.scores.get(owner)
    }

    /// The sidebar as the vanilla client draws it for a player whose team has `team_color`
    /// ([`crate::teams::Team::color`]; `None` without a team or colour): the objective of the
    /// colour's slot, else of [`SIDEBAR`], top line first (value descending, then owner
    /// ascending ignoring case, on every version), owners starting with `#` hidden. `None`
    /// when no objective is shown.
    ///
    /// The line limit follows the version's client: 26.x shows the first 15 visible lines.
    /// 1.8 – 1.16.5 show every visible line when there are at most 15; with more, they drop
    /// as many of the lowest lines as the objective has scores (hidden ones included) beyond
    /// 15, so `15 - hidden` lines remain (none with 15 or more hidden scores).
    #[must_use]
    pub fn sidebar(&self, team_color: Option<u8>) -> Option<(&Objective, Vec<(&str, &Score)>)> {
        let team = team_color
            .filter(|&c| c < 16)
            .and_then(|c| self.displayed(SIDEBAR_TEAM + c));
        let o = team.or_else(|| self.displayed(SIDEBAR))?;
        let mut lines: Vec<(&str, &Score)> =
            o.scores().filter(|(k, _)| !k.starts_with('#')).collect();
        lines.sort_by(|a, b| {
            b.1.value
                .cmp(&a.1.value)
                .then_with(|| case_insensitive(a.0, b.0))
        });
        let keep = if self.legacy_cut && lines.len() > 15 {
            let hidden = o.scores.len() - lines.len();
            15usize.saturating_sub(hidden)
        } else {
            15
        };
        lines.truncate(keep);
        Some((o, lines))
    }

    /// Applies one scoreboard packet; `false` for a body that does not parse (nothing is
    /// changed then) or one that names an unknown objective (vanilla ignores it).
    pub(crate) fn apply(&mut self, p: &ScoreboardPacket) -> bool {
        self.legacy_cut = p.layout != Layout::V26;
        let mut r = Reader::new(&p.body);
        match p.kind {
            Kind::Objective => self.objective_packet(&mut r, p),
            Kind::Score => self.score_packet(&mut r, p),
            Kind::Reset => self.reset_packet(&mut r),
            Kind::Display => self.display_packet(&mut r, p.layout),
        }
        .is_some()
    }

    fn objective_packet(&mut self, r: &mut Reader<'_>, p: &ScoreboardPacket) -> Option<()> {
        let layout = p.layout;
        let name: Box<str> = (&*r.read_string().ok()?).into();
        let action = r.read_i8().ok()?;
        let start = r.position();
        // The same update again: nothing changes.
        if action == 2
            && let Some(o) = self.objectives.get(&name)
            && o.layout == layout
            && !o.sent.is_empty()
            && *o.sent == p.body[start..]
        {
            return Some(());
        }
        // ADD / UPDATE: display name, render type (and the 26.x number format).
        let info = if action == 0 || action == 2 {
            Some(match layout {
                Layout::V1_8 => {
                    let display = r.read_string().ok()?.to_string();
                    let hearts = &*r.read_string().ok()? == "hearts";
                    (display, hearts, None)
                }
                Layout::V1_16 => {
                    let display = crate::common::chat_to_plain(&r.read_string().ok()?);
                    (display, r.read_varint().ok()? == 1, None)
                }
                Layout::V26 => {
                    let display = text_nbt(r)?;
                    let hearts = r.read_varint().ok()? == 1;
                    (display, hearts, optional_format(r)?)
                }
            })
        } else {
            None
        };
        let sent: &[u8] = match layout {
            Layout::V1_8 => &[],
            Layout::V1_16 | Layout::V26 => &p.body[start..r.position()],
        };
        match action {
            // addObjective: only when it does not exist yet.
            0 => {
                let (display_name, hearts, number_format) = info?;
                if let Entry::Vacant(e) = self.objectives.entry(name.clone()) {
                    e.insert(Objective {
                        name,
                        display_name,
                        hearts,
                        number_format,
                        scores: HashMap::new(),
                        sent: sent.into(),
                        layout,
                    });
                    self.revision.bump();
                }
            }
            // removeObjective: its scores go, and so do the display slots showing it.
            1 => {
                self.objectives.remove(&name)?;
                self.revision.bump();
                for s in &mut self.display {
                    if s.as_deref() == Some(&*name) {
                        *s = None;
                    }
                }
            }
            2 => {
                let (display_name, hearts, number_format) = info?;
                let o = self.objectives.get_mut(&name)?;
                o.display_name = display_name;
                o.hearts = hearts;
                o.number_format = number_format;
                o.sent = sent.into();
                o.layout = layout;
                self.revision.bump();
            }
            _ => return None,
        }
        Some(())
    }

    fn score_packet(&mut self, r: &mut Reader<'_>, p: &ScoreboardPacket) -> Option<()> {
        let layout = p.layout;
        let owner: Box<str> = (&*r.read_string().ok()?).into();
        if layout == Layout::V26 {
            let objective = r.read_string().ok()?;
            let value = r.read_varint().ok()?;
            let start = r.position();
            // The same score again: nothing changes.
            if let Some(s) = self.score(&owner, &objective)
                && s.value == value
                && s.sent.as_deref().unwrap_or(PLAIN_SCORE) == &p.body[start..]
            {
                return Some(());
            }
            let display_name = if r.read_bool().ok()? {
                Some(text_nbt(r)?)
            } else {
                None
            };
            let number_format = optional_format(r)?;
            let sent = &p.body[start..r.position()];
            let o = self.objectives.get_mut(&*objective)?;
            o.scores.insert(
                owner,
                Score {
                    value,
                    display_name,
                    number_format,
                    sent: (sent != PLAIN_SCORE).then(|| sent.into()),
                },
            );
            self.revision.bump();
            return Some(());
        }
        let action = r.read_varint().ok()?;
        let objective = r.read_string().ok()?;
        if action == 1 {
            // REMOVE. 1.8 – 1.12.2: from every objective when the name is empty, else from the
            // named one (an unknown name: nothing). 1.13 – 1.16.5 look the name up without a
            // check, so an empty or unknown name removes the owner from every objective.
            let named = match layout {
                Layout::V1_16 => self.objectives.contains_key(&*objective),
                _ => !objective.is_empty(),
            };
            self.reset(&owner, named.then_some(&*objective));
            return Some(());
        }
        let value = r.read_varint().ok()?;
        let o = self.objectives.get_mut(&*objective)?;
        match o.scores.entry(owner) {
            Entry::Occupied(e) if e.get().value == value => return Some(()),
            Entry::Occupied(mut e) => e.get_mut().value = value,
            Entry::Vacant(e) => {
                e.insert(Score::new(value));
            }
        }
        self.revision.bump();
        Some(())
    }

    fn reset_packet(&mut self, r: &mut Reader<'_>) -> Option<()> {
        let owner = r.read_string().ok()?;
        let objective = if r.read_bool().ok()? {
            Some(r.read_string().ok()?)
        } else {
            None
        };
        self.reset(&owner, objective.as_deref());
        Some(())
    }

    /// `resetSinglePlayerScore` / `resetPlayerScore`: one objective, or every one with `None`.
    fn reset(&mut self, owner: &str, objective: Option<&str>) {
        let mut removed = false;
        match objective {
            Some(name) => {
                if let Some(o) = self.objectives.get_mut(name) {
                    removed = o.scores.remove(owner).is_some();
                }
            }
            None => {
                for o in self.objectives.values_mut() {
                    removed |= o.scores.remove(owner).is_some();
                }
            }
        }
        if removed {
            self.revision.bump();
        }
    }

    fn display_packet(&mut self, r: &mut Reader<'_>, layout: Layout) -> Option<()> {
        let slot = if layout == Layout::V26 {
            r.read_varint().ok()?
        } else {
            i32::from(r.read_i8().ok()?)
        };
        let name = r.read_string().ok()?;
        let slot = self.display.get_mut(usize::try_from(slot).ok()?)?;
        // An unknown (or empty) name clears the slot.
        let shown = self.objectives.contains_key(&*name).then_some(&*name);
        if slot.as_deref() != shown {
            *slot = shown.map(Into::into);
            self.revision.bump();
        }
        Some(())
    }
}

/// Java's `String.CASE_INSENSITIVE_ORDER` (per character: upper case, then lower case).
fn case_insensitive(a: &str, b: &str) -> std::cmp::Ordering {
    let fold = |c: char| {
        let u = c.to_uppercase().next().unwrap_or(c);
        u.to_lowercase().next().unwrap_or(u)
    };
    a.chars().map(fold).cmp(b.chars().map(fold))
}

fn text_nbt(r: &mut Reader<'_>) -> Option<String> {
    Some(ghast_protocol::chat::nbt_to_plain_text(
        &AnonNbt::read(r).ok()?,
    ))
}

/// A 26.x `Optional<NumberFormat>`: `Some(None)` when absent, `None` when it does not parse.
fn optional_format(r: &mut Reader<'_>) -> Option<Option<NumberFormat>> {
    if !r.read_bool().ok()? {
        return Some(None);
    }
    Some(Some(match r.read_varint().ok()? {
        0 => NumberFormat::Blank,
        1 => {
            AnonNbt::read(r).ok()?;
            NumberFormat::Styled
        }
        2 => NumberFormat::Fixed(text_nbt(r)?),
        _ => return None,
    }))
}

/// [`optional_format`] with its style or text (of values that parsed before).
fn optional_style(r: &mut Reader<'_>) -> Option<NumberStyle> {
    if !r.read_bool().ok()? {
        return None;
    }
    let kind = r.read_varint().ok()?;
    let text = |r: &mut Reader<'_>| Some(Component::from_nbt(AnonNbt::read(r).ok()?));
    Some(match kind {
        0 => NumberStyle::Blank,
        1 => NumberStyle::Styled(text(r)?),
        _ => NumberStyle::Fixed(text(r)?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::{BufMut, BytesMut};
    use ghast_protocol::McWrite;

    fn nbt_text(b: &mut BytesMut, s: &str) {
        let tag = ghast_protocol::nbt::Tag::String(s.into());
        b.put_slice(
            ghast_protocol::nbt::AnonNbt::from_tag(&tag)
                .unwrap()
                .as_bytes(),
        );
    }

    /// An objective packet (add / update with a display name, or remove).
    fn objective(
        layout: Layout,
        name: &str,
        action: i8,
        display: &str,
        hearts: bool,
    ) -> ScoreboardPacket {
        let mut b = BytesMut::new();
        b.put_string(name).unwrap();
        b.put_i8(action);
        if action != 1 {
            match layout {
                Layout::V1_8 => {
                    b.put_string(display).unwrap();
                    b.put_string(if hearts { "hearts" } else { "integer" })
                        .unwrap();
                }
                Layout::V1_16 => {
                    b.put_string(&format!("{{\"text\":\"{display}\"}}"))
                        .unwrap();
                    b.put_varint(i32::from(hearts));
                }
                Layout::V26 => {
                    nbt_text(&mut b, display);
                    b.put_varint(i32::from(hearts));
                    b.put_bool(false);
                }
            }
        }
        ScoreboardPacket::new(b.freeze(), Kind::Objective, layout)
    }

    fn score(layout: Layout, owner: &str, objective: &str, value: i32) -> ScoreboardPacket {
        let mut b = BytesMut::new();
        b.put_string(owner).unwrap();
        if layout == Layout::V26 {
            b.put_string(objective).unwrap();
            b.put_varint(value);
            b.put_bool(false);
            b.put_bool(false);
        } else {
            b.put_varint(0);
            b.put_string(objective).unwrap();
            b.put_varint(value);
        }
        ScoreboardPacket::new(b.freeze(), Kind::Score, layout)
    }

    /// Legacy `scoreboard_score` REMOVE or 26.x `reset_score`.
    fn reset(layout: Layout, owner: &str, objective: Option<&str>) -> ScoreboardPacket {
        let mut b = BytesMut::new();
        b.put_string(owner).unwrap();
        if layout == Layout::V26 {
            b.put_bool(objective.is_some());
            if let Some(o) = objective {
                b.put_string(o).unwrap();
            }
            return ScoreboardPacket::new(b.freeze(), Kind::Reset, layout);
        }
        b.put_varint(1);
        b.put_string(objective.unwrap_or("")).unwrap();
        ScoreboardPacket::new(b.freeze(), Kind::Score, layout)
    }

    fn display(layout: Layout, slot: u8, name: &str) -> ScoreboardPacket {
        let mut b = BytesMut::new();
        if layout == Layout::V26 {
            b.put_varint(i32::from(slot));
        } else {
            b.put_u8(slot);
        }
        b.put_string(name).unwrap();
        ScoreboardPacket::new(b.freeze(), Kind::Display, layout)
    }

    /// Objectives, scores, display slots, resets and removal on every layout.
    #[test]
    fn scoreboard_follows_the_packets() {
        for layout in [Layout::V1_8, Layout::V1_16, Layout::V26] {
            let mut s = Scoreboard::default();
            assert!(s.apply(&objective(layout, "kills", 0, "Kills", false)));
            assert!(s.apply(&objective(layout, "hp", 0, "HP", true)));
            // A second add keeps the first.
            assert!(s.apply(&objective(layout, "kills", 0, "Other", true)));
            let k = s.objective("kills").unwrap();
            assert_eq!(
                (k.display_name.as_str(), k.hearts),
                ("Kills", false),
                "{layout:?}"
            );
            assert!(s.objective("hp").unwrap().hearts);
            for (owner, v) in [
                ("bob", 3),
                ("Alice", 7),
                ("al", 3),
                ("#hidden", 99),
                ("zed", 1),
            ] {
                assert!(s.apply(&score(layout, owner, "kills", v)));
                assert!(s.apply(&score(layout, owner, "hp", 20)));
            }
            // Unknown objective: ignored.
            assert!(!s.apply(&score(layout, "bob", "nope", 1)));
            assert!(s.apply(&score(layout, "zed", "kills", 2)));
            assert_eq!(s.score("zed", "kills").unwrap().value, 2);
            assert!(s.sidebar(None).is_none());
            assert!(s.apply(&display(layout, SIDEBAR, "kills")));
            assert!(s.apply(&display(layout, SIDEBAR_TEAM + 12, "hp")));
            assert!(s.apply(&display(layout, BELOW_NAME, "missing")));
            assert!(s.displayed(BELOW_NAME).is_none());
            let (o, lines) = s.sidebar(None).unwrap();
            assert_eq!(&*o.name, "kills");
            let order: Vec<(&str, i32)> = lines.iter().map(|(n, s)| (*n, s.value)).collect();
            assert_eq!(
                order,
                [("Alice", 7), ("al", 3), ("bob", 3), ("zed", 2)],
                "{layout:?}"
            );
            assert_eq!(&*s.sidebar(Some(12)).unwrap().0.name, "hp");
            assert_eq!(&*s.sidebar(Some(4)).unwrap().0.name, "kills");
            // Update, then resets: one objective, then every one.
            assert!(s.apply(&objective(layout, "kills", 2, "Frags", false)));
            assert_eq!(s.objective("kills").unwrap().display_name, "Frags");
            assert!(s.apply(&reset(layout, "bob", Some("kills"))));
            assert!(s.score("bob", "kills").is_none());
            assert!(s.score("bob", "hp").is_some());
            assert!(s.apply(&reset(layout, "al", None)));
            assert!(s.score("al", "kills").is_none() && s.score("al", "hp").is_none());
            // Removing an objective clears its slot; a malformed body changes nothing.
            assert!(s.apply(&objective(layout, "hp", 1, "", false)));
            assert!(s.objective("hp").is_none());
            assert!(s.displayed(SIDEBAR_TEAM + 12).is_none());
            assert_eq!(&*s.sidebar(Some(12)).unwrap().0.name, "kills");
            let p = score(layout, "new", "kills", 5);
            let cut = ScoreboardPacket::new(p.body.slice(..p.body.len() - 1), Kind::Score, layout);
            assert!(!s.apply(&cut));
            assert!(s.score("new", "kills").is_none());
            // An empty name clears a slot.
            assert!(s.apply(&display(layout, SIDEBAR, "")));
            assert!(s.sidebar(None).is_none());
        }
    }

    /// The sidebar's line limit per version (1.8.9 / 1.12.2 share `V1_8`, 1.16.5 is `V1_16`):
    /// the legacy clients skip `all scores - 15` of the lowest visible lines once more than 15
    /// are visible; 26.x shows the first 15 visible ones.
    #[test]
    fn sidebar_line_limit_per_version() {
        for layout in [Layout::V1_8, Layout::V1_16, Layout::V26] {
            let legacy = layout != Layout::V26;
            // (visible, hidden) -> lines shown.
            for (visible, hidden, legacy_lines, modern_lines) in [
                (15, 5, 15, 15),
                (16, 0, 15, 15),
                (16, 2, 13, 15),
                (20, 3, 12, 15),
                (16, 15, 0, 15),
                (16, 20, 0, 15),
            ] {
                let mut s = Scoreboard::default();
                assert!(s.apply(&objective(layout, "o", 0, "O", false)));
                assert!(s.apply(&display(layout, SIDEBAR, "o")));
                for i in 0..visible {
                    assert!(s.apply(&score(layout, &format!("p{i:02}"), "o", i)));
                }
                for i in 0..hidden {
                    assert!(s.apply(&score(layout, &format!("#h{i:02}"), "o", 100 + i)));
                }
                let lines = s.sidebar(None).unwrap().1;
                let want = if legacy { legacy_lines } else { modern_lines };
                assert_eq!(lines.len(), want, "{layout:?} {visible}+{hidden}");
                // The highest scores stay, top line first.
                for (n, (owner, sc)) in lines.iter().enumerate() {
                    let v = visible - 1 - i32::try_from(n).unwrap();
                    assert_eq!((*owner, sc.value), (&*format!("p{v:02}"), v));
                }
            }
        }
    }

    /// A legacy remove naming an unknown objective: 1.8.9 / 1.12.2 ignore it, 1.16.5 removes
    /// the owner from every objective (as it does for an empty name). 26.x `reset_score` with
    /// an unknown objective changes nothing.
    #[test]
    fn remove_with_an_unknown_objective_per_version() {
        for (layout, unknown_removes) in [
            (Layout::V1_8, false),
            (Layout::V1_16, true),
            (Layout::V26, false),
        ] {
            let mut s = Scoreboard::default();
            for o in ["a", "b"] {
                assert!(s.apply(&objective(layout, o, 0, o, false)));
                for owner in ["x", "y"] {
                    assert!(s.apply(&score(layout, owner, o, 1)));
                }
            }
            assert!(s.apply(&reset(layout, "x", Some("zzz"))));
            for o in ["a", "b"] {
                let kept = s.score("x", o).is_some();
                assert_eq!(kept, !unknown_removes, "{layout:?} {o}");
                assert!(s.score("y", o).is_some(), "{layout:?} {o}");
            }
            // A known name: that objective only; no name (legacy: empty): every one.
            assert!(s.apply(&reset(layout, "y", Some("a"))));
            assert!(s.score("y", "a").is_none() && s.score("y", "b").is_some());
            assert!(s.apply(&score(layout, "y", "a", 2)));
            assert!(s.apply(&reset(layout, "y", None)));
            assert!(s.score("y", "a").is_none() && s.score("y", "b").is_none());
        }
    }

    /// 26.x number formats and score display names.
    #[test]
    fn modern_number_formats() {
        let mut s = Scoreboard::default();
        let mut b = BytesMut::new();
        b.put_string("o").unwrap();
        b.put_i8(0);
        nbt_text(&mut b, "O");
        b.put_varint(0);
        b.put_bool(true);
        b.put_varint(2);
        nbt_text(&mut b, "-");
        assert!(s.apply(&ScoreboardPacket::new(
            b.freeze(),
            Kind::Objective,
            Layout::V26
        )));
        assert_eq!(
            s.objective("o").unwrap().number_format,
            Some(NumberFormat::Fixed("-".into()))
        );
        let mut b = BytesMut::new();
        b.put_string("p").unwrap();
        b.put_string("o").unwrap();
        b.put_varint(4);
        b.put_bool(true);
        nbt_text(&mut b, "Player");
        b.put_bool(true);
        b.put_varint(0);
        assert!(s.apply(&ScoreboardPacket::new(b.freeze(), Kind::Score, Layout::V26)));
        let sc = s.score("p", "o").unwrap();
        assert_eq!(sc.display_name.as_deref(), Some("Player"));
        assert_eq!(sc.number_format, Some(NumberFormat::Blank));
        assert_eq!(sc.value, 4);
        assert_eq!(sc.number_style(), Some(NumberStyle::Blank));
        assert_eq!(sc.display_name_component().unwrap().to_json(), "\"Player\"");
        let Some(NumberStyle::Fixed(t)) = s.objective("o").unwrap().number_style() else {
            panic!()
        };
        assert_eq!(t.to_json(), "\"-\"");
    }

    /// Display names and number styles keep their look; what repeats changes no revision, what
    /// changes does.
    #[test]
    fn components_and_revision() {
        use ghast_protocol::nbt::{Compound, Tag};
        let style = |text: Option<&str>, color: &str| {
            let t = |s: &str| Tag::String(s.into());
            let text = text.map(|s| ("text".to_owned(), t(s)));
            let color = ("color".to_owned(), t(color));
            AnonNbt::from_tag(&Tag::Compound(Compound(
                text.into_iter().chain([color]).collect(),
            )))
            .unwrap()
        };
        let head = |name: &str, action: i8| {
            let mut b = BytesMut::new();
            b.put_string(name).unwrap();
            b.put_i8(action);
            b
        };
        let modern = |action: i8, text: &str, number: &str| {
            let mut b = head("o", action);
            style(Some(text), "gold").write(&mut b);
            b.put_slice(&[0, 1, 1]);
            style(None, number).write(&mut b);
            ScoreboardPacket::new(b.freeze(), Kind::Objective, Layout::V26)
        };
        let mut s = Scoreboard::default();
        let mut last = s.revision();
        let mut changed = |s: &Scoreboard| std::mem::replace(&mut last, s.revision()) != last;
        assert!(s.apply(&modern(0, "T", "red")));
        assert!(changed(&s));
        let o = s.objective("o").unwrap();
        assert_eq!(
            o.display_name_component().to_json(),
            r#"{"text":"T","color":"gold"}"#
        );
        let Some(NumberStyle::Styled(c)) = o.number_style() else {
            panic!()
        };
        assert_eq!(c.to_json(), r#"{"color":"red"}"#);
        assert!(s.apply(&modern(2, "T", "red")) && !changed(&s));
        assert!(s.apply(&modern(2, "T", "blue")) && changed(&s));
        // A score with a name and a style of its own.
        let own = |color: &str| {
            let mut b = BytesMut::new();
            b.put_string("p").unwrap();
            b.put_string("o").unwrap();
            b.put_varint(4);
            b.put_bool(true);
            style(Some("P"), color).write(&mut b);
            b.put_slice(&[1, 1]);
            style(None, "green").write(&mut b);
            ScoreboardPacket::new(b.freeze(), Kind::Score, Layout::V26)
        };
        assert!(s.apply(&own("red")) && changed(&s));
        assert!(s.apply(&own("red")) && !changed(&s));
        assert!(s.apply(&own("aqua")) && changed(&s));
        let sc = s.score("p", "o").unwrap();
        assert_eq!(
            sc.display_name_component().unwrap().to_value()["color"],
            "aqua"
        );
        assert!(matches!(sc.number_style(), Some(NumberStyle::Styled(_))));

        // 1.16.5 has JSON, 1.8 strings.
        let mut b = head("j", 0);
        b.put_string(r#"{"text":"J","bold":true}"#).unwrap();
        b.put_varint(0);
        let p = ScoreboardPacket::new(b.freeze(), Kind::Objective, Layout::V1_16);
        assert!(s.apply(&p) && changed(&s));
        assert_eq!(
            s.objective("j").unwrap().display_name_component().to_json(),
            r#"{"text":"J","bold":true}"#
        );
        assert!(s.apply(&objective(Layout::V1_8, "l", 0, "§cL", false)));
        let l = s.objective("l").unwrap();
        assert_eq!(l.display_name_component().to_json(), "\"§cL\"");
        assert!(l.number_style().is_none());
        assert!(changed(&s));

        for layout in [Layout::V1_8, Layout::V1_16, Layout::V26] {
            assert!(s.apply(&score(layout, "x", "l", 1)) && changed(&s));
            assert!(s.apply(&score(layout, "x", "l", 1)) && !changed(&s));
            assert!(s.apply(&score(layout, "x", "l", 2)) && changed(&s));
            assert!(s.apply(&display(layout, SIDEBAR, "l")) && changed(&s));
            assert!(s.apply(&display(layout, SIDEBAR, "l")) && !changed(&s));
            assert!(s.apply(&display(layout, SIDEBAR, "")) && changed(&s));
            assert!(s.apply(&reset(layout, "x", Some("l"))) && changed(&s));
            assert!(s.apply(&reset(layout, "x", Some("l"))) && !changed(&s));
        }
    }
}
