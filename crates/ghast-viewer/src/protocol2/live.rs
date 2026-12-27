//! Revision 2's messages about entities, the bot and the panels: two fixed layouts (`SPAWN2`,
//! `STATUS`), json for the rest. The panel messages are *patches* ([`diff`], [`merge`]): they carry
//! what changed, so a panel costs nothing while it stands still and a slot costs a slot.

use serde_json::{Map, Value};

use super::s;
use crate::protocol::{Reader, Truncated, Writer};

/// `SPAWN2`: an entity appears (again under the same id: it replaces the old one).
#[derive(Debug, Clone, PartialEq)]
pub struct Spawn {
    pub id: u32,
    /// [`crate::protocol::kind`].
    pub kind: u8,
    /// `minecraft:zombie`; 1.8.9: the entity list name (`PigZombie`), `player`, `XPOrb`, `Painting`.
    pub ty: String,
    pub uuid: u128,
    pub pos: [f64; 3],
    /// Yaw, pitch, head yaw in the page's radians.
    pub rot: [f32; 3],
    /// Width and height.
    pub size: [f32; 2],
    /// The spawn packet's data: a falling block's state, a hanging entity's side, an orb's value …
    pub data: i32,
}

impl Spawn {
    pub fn write(&self, w: &mut Writer) {
        let at = w.begin(s::SPAWN2);
        w.u32(self.id).u8(self.kind).str(&self.ty);
        w.bytes(&self.uuid.to_be_bytes());
        self.pos.iter().for_each(|&v| {
            w.f64(v);
        });
        self.rot.iter().chain(&self.size).for_each(|&v| {
            w.f32(v);
        });
        w.i32(self.data);
        w.end(at);
    }

    pub fn read(r: &mut Reader<'_>) -> Result<Self, Truncated> {
        Ok(Spawn {
            id: r.u32()?,
            kind: r.u8()?,
            ty: r.str()?,
            uuid: u128::from_be_bytes(r.take(16)?.try_into().map_err(|_| Truncated)?),
            pos: [r.f64()?, r.f64()?, r.f64()?],
            rot: [r.f32()?, r.f32()?, r.f32()?],
            size: [r.f32()?, r.f32()?],
            data: r.i32()?,
        })
    }
}

/// `STATUS`: the numbers of the bot's HUD.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Status {
    pub health: f32,
    pub max_health: f32,
    pub absorption: f32,
    pub food: u8,
    pub saturation: f32,
    pub xp_level: i32,
    /// 0..=1.
    pub xp_progress: f32,
    /// Armour points.
    pub armour: u8,
    /// Ticks of air left (negative while drowning) and at most.
    pub air: i16,
    pub max_air: i16,
    /// Ticks spent in powder snow (140: frozen).
    pub frozen: u16,
    /// 0 survival, 1 creative, 2 adventure, 3 spectator.
    pub game_mode: u8,
    /// The hearts of a hardcore world.
    pub hardcore: bool,
    /// Health and maximum of the living vehicle, 0 without one.
    pub vehicle: [f32; 2],
    /// The jump bar 0..=1, negative without one.
    pub jump: f32,
}

impl Status {
    pub fn write(&self, w: &mut Writer) {
        let at = w.begin(s::STATUS);
        w.f32(self.health).f32(self.max_health).f32(self.absorption);
        w.u8(self.food).f32(self.saturation);
        w.i32(self.xp_level).f32(self.xp_progress).u8(self.armour);
        w.u16(self.air as u16).u16(self.max_air as u16);
        w.u16(self.frozen).u8(self.game_mode);
        w.u8(u8::from(self.hardcore));
        w.f32(self.vehicle[0]).f32(self.vehicle[1]).f32(self.jump);
        w.end(at);
    }

    pub fn read(r: &mut Reader<'_>) -> Result<Self, Truncated> {
        Ok(Status {
            health: r.f32()?,
            max_health: r.f32()?,
            absorption: r.f32()?,
            food: r.u8()?,
            saturation: r.f32()?,
            xp_level: r.i32()?,
            xp_progress: r.f32()?,
            armour: r.u8()?,
            air: r.u16()? as i16,
            max_air: r.u16()? as i16,
            frozen: r.u16()?,
            game_mode: r.u8()?,
            hardcore: r.u8()? != 0,
            vehicle: [r.f32()?, r.f32()?],
            jump: r.f32()?,
        })
    }
}

/// `META` or `EQUIP2`: an entity id, then json.
pub fn write_entity_json(w: &mut Writer, ty: u8, id: u32, value: &Value) {
    let at = w.begin(ty);
    w.u32(id).bytes(value.to_string().as_bytes());
    w.end(at);
}

/// The payload of a `META` or `EQUIP2`.
pub fn read_entity_json(r: &mut Reader<'_>) -> Result<(u32, Value), Truncated> {
    let id = r.u32()?;
    Ok((id, serde_json::from_slice(r.rest()).map_err(|_| Truncated)?))
}

/// The patch messages with one state for the page (`META` has one per entity).
pub const PATCHES: [u8; 8] = [
    s::INVENTORY2,
    s::WINDOW,
    s::EFFECTS,
    s::TABLIST,
    s::TEAMS,
    s::SCORES,
    s::BOSSBARS,
    s::COOLDOWNS,
];

/// The fields of a patch message that are tables (key → value, `null`: the entry is gone); its
/// other fields are single values (`null`: gone). `None`: `ty` is not a patch.
#[must_use]
pub fn tables(ty: u8) -> Option<&'static [&'static str]> {
    Some(match ty {
        s::INVENTORY2 => &["slots"],
        s::WINDOW => &["slots", "props"],
        s::EFFECTS => &["effects"],
        s::TABLIST => &["players"],
        s::TEAMS => &["teams", "members"],
        s::SCORES => &["list", "below"],
        s::BOSSBARS => &["bars"],
        s::COOLDOWNS => &["items"],
        // (not one of [`PATCHES`]: a `RESET` empties it)
        s::DRAW => &["layers"],
        // (an entity's fields; the id goes before it)
        s::META => &[],
        _ => return None,
    })
}

/// The patch that turns `old` into `new` (objects of single values and `tables`), `None` when they
/// are the same. `new` = `null` (a closed window) is its own patch.
#[must_use]
pub fn diff(old: &Value, new: &Value, tables: &[&str]) -> Option<Value> {
    let (Value::Object(a), Value::Object(b)) = (old, new) else {
        return (old != new).then(|| snapshot(new));
    };
    let empty = Map::new();
    let mut out = Map::new();
    for (k, v) in b {
        if a.get(k) == Some(v) {
            continue;
        }
        let v = match v {
            Value::Object(rows) if tables.contains(&k.as_str()) => {
                let had = a.get(k).and_then(Value::as_object).unwrap_or(&empty);
                let changed = rows.iter().filter(|(k, v)| had.get(*k) != Some(v));
                let gone = had.keys().filter(|k| !rows.contains_key(*k));
                let mut patch: Map<String, Value> =
                    changed.map(|(k, v)| (k.clone(), v.clone())).collect();
                patch.extend(gone.map(|k| (k.clone(), Value::Null)));
                Value::Object(patch)
            }
            v => v.clone(),
        };
        out.insert(k.clone(), v);
    }
    for (k, v) in a.iter().filter(|(k, _)| !b.contains_key(*k)) {
        let gone = match v {
            Value::Object(rows) if tables.contains(&k.as_str()) => {
                rows.keys().map(|k| (k.clone(), Value::Null)).collect()
            }
            _ => Value::Null,
        };
        out.insert(k.clone(), gone);
    }
    (!out.is_empty()).then_some(Value::Object(out))
}

/// The patch that sets `state` whatever the page had: with `clear`.
#[must_use]
pub fn snapshot(state: &Value) -> Value {
    let mut v = state.clone();
    if let Value::Object(o) = &mut v {
        o.insert("clear".into(), true.into());
    }
    v
}

/// Applies a patch, as the page does.
pub fn merge(state: &mut Value, patch: Value, tables: &[&str]) {
    let Value::Object(mut patch) = patch else {
        *state = patch;
        return;
    };
    let clear = patch.remove("clear") == Some(Value::Bool(true));
    if clear || !state.is_object() {
        *state = Value::Object(Map::new());
    }
    let Value::Object(state) = state else { return };
    for (k, v) in patch {
        match v {
            Value::Null => {
                state.remove(&k);
            }
            Value::Object(rows) if tables.contains(&k.as_str()) => {
                let table = state.entry(k).or_insert_with(|| Map::new().into());
                if !table.is_object() {
                    *table = Map::new().into();
                }
                let Value::Object(table) = table else {
                    continue;
                };
                for (k, v) in rows {
                    if v.is_null() {
                        table.remove(&k);
                    } else {
                        table.insert(k, v);
                    }
                }
            }
            v => {
                state.insert(k, v);
            }
        }
    }
}

/// Makes `first` the patch that does what `first` and then `second` do.
pub fn compose(first: &mut Value, second: Value, tables: &[&str]) {
    let Value::Object(mut second) = second else {
        *first = second;
        return;
    };
    if second.get("clear") == Some(&Value::Bool(true)) {
        *first = Value::Object(second);
        return;
    }
    let Value::Object(first) = first else {
        // on nothing: the same as after a `clear`
        second.insert("clear".into(), true.into());
        *first = Value::Object(second);
        return;
    };
    for (k, v) in second {
        match (first.get_mut(&k), v) {
            (Some(Value::Object(had)), Value::Object(rows)) if tables.contains(&k.as_str()) => {
                had.extend(rows);
            }
            (_, v) => {
                first.insert(k, v);
            }
        }
    }
}

/// A panel as the page was told: writes a patch when it changed, the whole of it for a new page.
#[derive(Debug, Clone)]
pub struct Panel {
    ty: u8,
    tables: &'static [&'static str],
    sent: Option<Value>,
}

impl Panel {
    /// Nothing told yet. `ty`: a patch message (see [`tables`]).
    #[must_use]
    pub fn new(ty: u8) -> Self {
        Panel {
            ty,
            tables: tables(ty).unwrap_or_default(),
            sent: None,
        }
    }

    /// The panel is `now`. Build it only when its source changed: comparing is not free.
    pub fn set(&mut self, w: &mut Writer, now: Value) {
        let patch = match &self.sent {
            Some(old) => diff(old, &now, self.tables),
            None => Some(snapshot(&now)),
        };
        if let Some(p) = patch {
            w.json(self.ty, &p);
            self.sent = Some(now);
        }
    }

    /// The panel changes by `patch`, made without the rest of it.
    pub fn change(&mut self, w: &mut Writer, patch: Value) {
        let first = self.sent.is_none();
        let state = self.sent.get_or_insert_with(|| Map::new().into());
        merge(state, patch.clone(), self.tables);
        if first {
            w.json(self.ty, &snapshot(state));
        } else {
            w.json(self.ty, &patch);
        }
    }

    /// The state the page was told, `None` before the first message.
    #[must_use]
    pub fn told(&self) -> Option<&Value> {
        self.sent.as_ref()
    }

    /// For a page that connects.
    pub fn snapshot(&self, w: &mut Writer) {
        if let Some(now) = &self.sent {
            w.json(self.ty, &snapshot(now));
        }
    }

    /// The next [`Panel::set`] sends everything (a new session).
    pub fn forget(&mut self) {
        self.sent = None;
    }
}

/// The lines a page keeps of the chat.
pub const CHAT_LINES: usize = 100;

/// Applies a `CHAT` as the page does: its `lines` go behind the kept ones, or replace them with
/// `clear`.
pub fn merge_chat(kept: &mut Vec<Value>, message: Value) {
    let Value::Object(mut m) = message else {
        return;
    };
    if m.remove("clear") == Some(Value::Bool(true)) {
        kept.clear();
    }
    if let Some(Value::Array(lines)) = m.remove("lines") {
        kept.extend(lines);
        kept.drain(..kept.len().saturating_sub(CHAT_LINES));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_patch_leads_from_one_state_to_the_other() {
        let t = tables(s::WINDOW).unwrap();
        let states = [
            json!({"id": 1, "title": "Chest", "slots": {"0": {"id": "a", "name": "x"}, "3": {"id": "b"}}}),
            // an item loses a field: it is replaced, not merged
            json!({"id": 1, "title": "Chest", "slots": {"0": {"id": "a"}, "3": {"id": "b"}}}),
            json!({"id": 1, "title": {"text": "Chest"}, "slots": {"5": {"id": "a"}}, "props": {"0": 7}}),
            Value::Null,
            json!({"id": 2, "slots": {}}),
            json!({"id": 2, "slots": {}, "title": ""}),
            // a table that is gone altogether is an empty one
            json!({"id": 2, "props": {"1": 1}}),
        ];
        for from in &states {
            for to in &states {
                let mut page = from.clone();
                match diff(from, to, t) {
                    None => assert_eq!(from, to),
                    Some(p) => merge(&mut page, p, t),
                }
                let mut want = to.clone();
                if let (Value::Object(w), Value::Object(p)) = (&mut want, &page) {
                    for k in t {
                        if p.get(*k) == Some(&json!({})) {
                            w.entry(*k).or_insert_with(|| json!({}));
                        }
                    }
                }
                assert_eq!(page, want, "{from} -> {to}");
                merge(&mut page, snapshot(to), t);
                assert_eq!(&page, to);
            }
        }
        let one = diff(&states[0], &states[1], t).unwrap();
        assert_eq!(one, json!({"slots": {"0": {"id": "a"}}}), "only the slot");

        // two patches in one
        for (a, b, c) in states
            .iter()
            .flat_map(|a| states.iter().map(move |b| (a, b)))
            .flat_map(|(a, b)| states.iter().map(move |c| (a, b, c)))
        {
            let (Some(first), Some(second)) = (diff(a, b, t), diff(b, c, t)) else {
                continue;
            };
            let (mut one_by_one, mut at_once) = (a.clone(), a.clone());
            merge(&mut one_by_one, first.clone(), t);
            merge(&mut one_by_one, second.clone(), t);
            let mut both = first;
            compose(&mut both, second, t);
            merge(&mut at_once, both, t);
            assert_eq!(at_once, one_by_one, "{a} -> {b} -> {c}");
        }
    }

    #[test]
    fn a_panel_speaks_only_of_changes() {
        let mut p = Panel::new(s::INVENTORY2);
        let mut w = Writer::default();
        p.snapshot(&mut w);
        assert!(w.is_empty(), "nothing known");
        p.set(&mut w, json!({"held": 0, "slots": {"36": {"id": "x"}}}));
        p.set(&mut w, json!({"held": 0, "slots": {"36": {"id": "x"}}}));
        p.set(&mut w, json!({"held": 1, "slots": {"36": {"id": "x"}}}));
        p.snapshot(&mut w);
        let sent: Vec<Value> = crate::protocol::messages(w.as_slice())
            .map(|m| serde_json::from_slice(m.unwrap().body).unwrap())
            .collect();
        assert_eq!(
            sent,
            [
                json!({"clear": true, "held": 0, "slots": {"36": {"id": "x"}}}),
                json!({"held": 1}),
                json!({"clear": true, "held": 1, "slots": {"36": {"id": "x"}}}),
            ]
        );
    }

    #[test]
    fn the_chat_keeps_its_last_lines() {
        let mut kept = Vec::new();
        for i in 0..150 {
            merge_chat(&mut kept, json!({"lines": [{"text": i}]}));
        }
        assert_eq!((kept.len(), &kept[0]["text"]), (100, &json!(50)));
        merge_chat(&mut kept, json!({"clear": true, "lines": [{"text": "a"}]}));
        assert_eq!(kept.len(), 1);
    }
}
