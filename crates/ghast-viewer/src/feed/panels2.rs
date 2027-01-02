//! The bot's panels in revision 2: its numbers, items, the window it has open, effects, the tab
//! list, teams, scores, boss bars, titles and chat. Each is told when it changed, and what changed
//! of it: the library's counters say whether to look, so a panel costs a comparison while nothing
//! happens to it.

use std::collections::{HashMap, HashSet, VecDeque};

use ghast_client::common::ActiveEffect;
use ghast_client::cooldown::{CooldownKey, ItemCooldowns};
use ghast_client::hud::{BossBarColor, BossBarStyle, Hud, Text};
use ghast_client::scoreboard::{BELOW_NAME, LIST, NumberStyle, Objective, Score, Scoreboard};
use ghast_client::teams::{Team, Teams};
use ghast_entity::{Entities, EntityType, PlayerInfo};
use ghast_inventory::{Inventory, Stack, TradeOffer, Version as Inv, WindowKind};
use ghast_protocol::chat::Component;
use serde_json::{Map, Value, json};

use super::beings::Reader;
use super::entities::People;
use super::{BotView, Feed};
use crate::ChatLog;
use crate::items2::effect_name;
use crate::limits::{self, Budget};
use crate::protocol::Writer;
use crate::protocol2::{self as p2, CHAT_LINES, Panel, channel};
use crate::version::Version;

/// What the page was told of the panels, and what that was made of.
pub(super) struct Panels {
    status: Option<p2::Status>,
    inventory: Slots,
    window: Slots,
    /// Of the window: its number, its trades and properties.
    open: Option<(i32, WindowKind)>,
    offers: Vec<TradeOffer>,
    props: Vec<(i16, i16)>,
    effects: Panel,
    effects_seen: Vec<ActiveEffect>,
    cooldowns: Panel,
    tab: Panel,
    teams: Panel,
    scores: Panel,
    bars: Panel,
    title: Option<Value>,
    actionbar: Option<Value>,
    /// The chat's last lines, and whether the page has them.
    pub(super) chat: VecDeque<Value>,
    chat_told: bool,
    /// The counters of what the panels were last made of.
    seen: Seen,
    /// When a boss bar came: they are shown in that order.
    bars_at: HashMap<u128, f64>,
    /// The players of the tab list the page has.
    listed: Vec<Box<str>>,
    /// Counts up when somebody comes or goes: teams and scores are told for who is there.
    pub(super) crowd: u64,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct Seen {
    hud: Option<u64>,
    header: Option<u64>,
    players: Option<(u64, usize)>,
    /// Tick the tab list was last told at.
    tab_at: u64,
    teams: Option<(u64, u64)>,
    scores: Option<(u64, u64, u64)>,
}

/// Slots of a container with what is in them.
struct Slots {
    panel: Panel,
    seen: Vec<Option<Stack>>,
    held: Option<u8>,
    cursor: Option<Stack>,
}

impl Slots {
    fn new(ty: u8) -> Self {
        Slots {
            panel: Panel::new(ty),
            seen: Vec::new(),
            held: None,
            cursor: None,
        }
    }

    /// The slots that are not what they were (`all`: every one with something in it), as rows.
    fn changes(
        &mut self,
        reader: &mut Reader<'_>,
        n: usize,
        all: bool,
        slot: impl Fn(usize) -> Option<Stack>,
        same: impl Fn(usize, &Option<Stack>) -> bool,
    ) -> Map<String, Value> {
        let mut rows = Map::new();
        if all {
            self.seen.clear();
        }
        self.seen.resize(n, None);
        for (i, had) in self.seen.iter_mut().enumerate() {
            if !all && same(i, had) {
                continue;
            }
            let now = slot(i);
            let row = reader.items(|items| items.slot(now.as_ref()));
            // (an empty slot is new to nobody)
            if !(all && row.is_null()) {
                rows.insert(i.to_string(), row);
            }
            *had = now;
        }
        rows
    }
}

impl Panels {
    pub(super) fn new() -> Self {
        Panels {
            status: None,
            inventory: Slots::new(p2::s::INVENTORY2),
            window: Slots::new(p2::s::WINDOW),
            open: None,
            offers: Vec::new(),
            props: Vec::new(),
            effects: Panel::new(p2::s::EFFECTS),
            effects_seen: Vec::new(),
            cooldowns: Panel::new(p2::s::COOLDOWNS),
            tab: Panel::new(p2::s::TABLIST),
            teams: Panel::new(p2::s::TEAMS),
            scores: Panel::new(p2::s::SCORES),
            bars: Panel::new(p2::s::BOSSBARS),
            title: None,
            actionbar: None,
            chat: VecDeque::new(),
            chat_told: false,
            seen: Seen::default(),
            bars_at: HashMap::new(),
            listed: Vec::new(),
            crowd: 0,
        }
    }

    /// The next tick tells everything of these channels again.
    pub(super) fn forget(&mut self, channels: u32) {
        let old = std::mem::replace(self, Panels::new());
        self.chat = old.chat;
        self.crowd = old.crowd + 1;
        if channels & channel::HUD == 0 {
            self.status = old.status;
            self.inventory = old.inventory;
            self.window = old.window;
            self.open = old.open;
            self.offers = old.offers;
            self.props = old.props;
            self.effects = old.effects;
            self.effects_seen = old.effects_seen;
            self.cooldowns = old.cooldowns;
        }
        if channels & channel::SOCIAL == 0 {
            self.tab = old.tab;
            self.teams = old.teams;
            self.scores = old.scores;
            self.bars = old.bars;
            self.title = old.title;
            self.actionbar = old.actionbar;
            self.chat_told = old.chat_told;
            self.seen = old.seen;
            self.bars_at = old.bars_at;
            self.listed = old.listed;
        }
    }

    /// Everything the page was told of a channel.
    pub(super) fn snapshot(&self, channels: u32, w: &mut Writer) {
        if channels & channel::HUD != 0 {
            if let Some(s) = &self.status {
                s.write(w);
            }
            for p in [
                &self.inventory.panel,
                &self.window.panel,
                &self.effects,
                &self.cooldowns,
            ] {
                p.snapshot(w);
            }
        }
        if channels & channel::SOCIAL != 0 {
            for p in [&self.tab, &self.teams, &self.scores, &self.bars] {
                p.snapshot(w);
            }
            for (ty, last) in [
                (p2::s::TITLE, &self.title),
                (p2::s::ACTIONBAR, &self.actionbar),
            ] {
                if let Some(v) = last {
                    w.json(ty, v);
                }
            }
            if self.chat_told {
                w.json(p2::s::CHAT, &json!({"clear": true, "lines": self.chat}));
            }
        }
    }

    /// New lines of the chat, kept also while no page is there to read them.
    pub(super) fn hear(&mut self, v: &dyn BotView) -> Vec<Value> {
        let mut fresh = Vec::new();
        for m in v.chat() {
            if matches!(m.position, ghast_client::common::ChatPosition::ActionBar) {
                continue;
            }
            let text = limits::text(m.component().to_value(), limits::LONG);
            if text != "" {
                fresh.push(json!({"text": text, "at": v.tick()}));
            }
        }
        fresh.drain(..fresh.len().saturating_sub(limits::CHAT));
        self.chat.extend(fresh.iter().cloned());
        let over = self.chat.len().saturating_sub(CHAT_LINES);
        self.chat.drain(..over);
        fresh
    }
}

/// The colours of teams by their number.
const COLOURS: [&str; 16] = [
    "black",
    "dark_blue",
    "dark_green",
    "dark_aqua",
    "dark_red",
    "dark_purple",
    "gold",
    "gray",
    "dark_gray",
    "blue",
    "green",
    "aqua",
    "red",
    "light_purple",
    "yellow",
    "white",
];

fn text(c: &Component, chars: usize) -> Value {
    limits::text(c.to_value(), chars)
}

fn hud_text(t: &Text) -> Value {
    text(t.component(), limits::SHORT)
}

impl Feed {
    /// The panels of the channels somebody wants.
    pub(super) fn panels(&mut self, v: &dyn BotView) {
        let Some(version) = self.version else { return };
        if self.wanted & channel::HUD != 0 {
            let mut reader = Reader {
                version,
                me: self.self_id,
                view: v,
                skins: &self.skins,
                proxy: self.skin_proxy.as_ref(),
                waits: &mut self.item_waits,
            };
            let w = &mut self.hud;
            if let Some(status) = v.status().filter(|s| Some(*s) != self.panels.status) {
                status.write(w);
                self.panels.status = Some(status);
            }
            if let Some(inv) = v.inventory() {
                self.panels.inventory(w, &mut reader, inv, self.items_again);
                let opened = v.window_opened();
                (self.panels).window(w, &mut reader, inv, opened, self.items_again);
            }
            self.panels.effects(w, v, version.items);
            if let Some(c) = v.cooldowns() {
                self.panels.cooldowns(w, c, v.tick(), version.items);
            }
        }
        if self.wanted & channel::SOCIAL != 0 {
            self.social_panels(v, version);
        } else if self.cfg.chat != ChatLog::Off {
            self.panels.hear(v);
        }
    }

    fn social_panels(&mut self, v: &dyn BotView, version: &Version) {
        let w = &mut self.social;
        let p = &mut self.panels;
        if self.cfg.chat != ChatLog::Off {
            let fresh = p.hear(v);
            if !p.chat_told {
                w.json(p2::s::CHAT, &json!({"clear": true, "lines": p.chat}));
                p.chat_told = true;
            } else if !fresh.is_empty() {
                w.json(p2::s::CHAT, &json!({ "lines": fresh }));
            }
        }
        let hud = v.hud();
        let revision = hud.map(Hud::revision);
        if p.seen.hud != revision || p.title.is_none() {
            p.seen.hud = revision;
            p.titles(w, hud, v.tick(), version.items != Inv::V1_8);
        }
        if version.items == Inv::V1_8 && (self.ticks.is_multiple_of(5) || p.bars.told().is_none()) {
            p.old_boss(w, v);
        }
        self.tab_list(v);
        let p = &mut self.panels;
        let w = &mut self.social;
        let people = &self.people;
        let teams = v.teams();
        let revision = (teams.map_or(0, Teams::revision), p.crowd);
        // (servers that animate names change them on every tick)
        if (self.ticks.is_multiple_of(5) || p.teams.told().is_none())
            && p.seen.teams != Some(revision)
        {
            p.seen.teams = Some(revision);
            let state = teams.map_or_else(|| json!({}), |t| p.teams_state(t, v, people));
            p.teams.set(w, state);
        }
        let board = v.scoreboard();
        let revision = (
            board.map_or(0, Scoreboard::revision),
            teams.map_or(0, Teams::revision),
            p.crowd,
        );
        if (self.ticks.is_multiple_of(2) || p.scores.told().is_none())
            && p.seen.scores != Some(revision)
        {
            p.seen.scores = Some(revision);
            let me = self.cfg.account.as_str();
            let plain = version.legacy;
            let state = |b| p.scores_state(b, teams, me, plain, v, people);
            let state = board.map_or_else(|| json!({}), state);
            p.scores.set(w, state);
        }
    }

    /// The tab list: at most once a second, at once when somebody comes or leaves.
    fn tab_list(&mut self, v: &dyn BotView) {
        let Some(ents) = v.entities() else {
            if self.panels.tab.told().is_none() {
                self.panels.tab.set(&mut self.social, json!({}));
            }
            return;
        };
        let players = (ents.players_revision(), ents.tab_len());
        let header = v.hud().map(Hud::revision);
        let p = &self.panels;
        let due = p.seen.tab_at + 20 <= self.ticks;
        let came = p.seen.players.is_none_or(|(_, n)| n != players.1);
        let changed = p.seen.players != Some(players) || p.seen.header != header;
        let told = p.tab.told().is_some();
        // (a face that came waits for the next time)
        if told && !came && !(due && (changed || self.tab_again)) {
            return;
        }
        self.tab_again = false;
        let list = shown_players(ents, v.teams());
        let mut rows = Map::new();
        let mut budget = Budget::new();
        for &(uuid, info) in &list {
            let skin = self.face(uuid, info);
            let row = player_row(info, skin);
            if !budget.fits(&row) {
                break;
            }
            rows.insert(uuid::hyphenated(uuid), row);
        }
        let mut state = json!({ "players": rows });
        let hud = v.hud();
        for (key, t) in [
            ("header", hud.and_then(Hud::header)),
            ("footer", hud.and_then(Hud::footer)),
        ] {
            if let Some(t) = t {
                state[key] = text(t.component(), limits::LONG);
            }
        }
        let p = &mut self.panels;
        let names: Vec<Box<str>> = list.iter().map(|(_, i)| i.name.clone()).collect();
        if p.listed != names {
            p.listed = names;
            p.crowd += 1;
        }
        p.seen.players = Some(players);
        p.seen.header = header;
        p.seen.tab_at = self.ticks;
        p.tab.set(&mut self.social, state);
    }

    /// The served path of the skin in the tab list.
    fn face(&mut self, uuid: u128, info: &PlayerInfo) -> Option<String> {
        let raw = info.textures.as_deref()?;
        let known = (self.people.get(&uuid)).filter(|p| p.raw.as_deref() == Some(raw));
        let url = match known {
            Some(p) => p.textures.skin.clone(),
            None => crate::skins::parse_textures(raw)?.skin,
        }?;
        let path = self.skins.ready(&url);
        if path.is_none() && (self.skins).load_via(&url, false, self.skin_proxy.as_ref()) {
            self.tab_waits.insert(url);
        }
        path
    }
}

mod uuid {
    /// `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx`
    pub(super) fn hyphenated(id: u128) -> String {
        let h = format!("{id:032x}");
        format!(
            "{}-{}-{}-{}-{}",
            &h[..8],
            &h[8..12],
            &h[12..16],
            &h[16..20],
            &h[20..]
        )
    }
}

/// The players the tab list shows, in the game's order, at most [`limits::PLAYERS`].
fn shown_players<'a>(ents: &'a Entities, teams: Option<&Teams>) -> Vec<(u128, &'a PlayerInfo)> {
    let mut list: Vec<(u128, &PlayerInfo)> = (ents.players())
        .filter(|(_, i)| i.listed)
        .map(|(u, i)| (u.as_u128(), i))
        .collect();
    if list.len() > limits::PLAYERS {
        // (sorting a list of thousands once a second: by what decides, then the names)
        list.sort_by_cached_key(|(_, i)| {
            let team = teams.and_then(|t| t.team_of(&i.name));
            (
                -i64::from(i.list_order),
                i.game_mode == 3,
                team.map_or("", |t| &t.name),
                i.name.to_lowercase(),
            )
        });
        list.truncate(limits::PLAYERS);
    }
    list
}

fn player_row(info: &PlayerInfo, skin: Option<String>) -> Value {
    let mut row = json!({"name": limits::name(&info.name)});
    if let Some(d) = info.display_name_component() {
        row["display"] = text(&d, limits::SHORT);
    }
    let bars = match info.ping {
        i32::MIN..0 => 0,
        0..150 => 5,
        150..300 => 4,
        300..600 => 3,
        600..1000 => 2,
        _ => 1,
    };
    if bars > 0 {
        row["bars"] = bars.into();
    }
    if info.game_mode != 0 {
        row["mode"] = info.game_mode.into();
    }
    if info.list_order != 0 {
        row["order"] = info.list_order.into();
    }
    if let Some(skin) = skin {
        row["skin"] = skin.into();
    }
    if !info.show_hat {
        row["hatless"] = true.into();
    }
    row
}

impl Panels {
    fn inventory(&mut self, w: &mut Writer, reader: &mut Reader<'_>, inv: &Inventory, again: bool) {
        let s = &mut self.inventory;
        let all = again || s.panel.told().is_none();
        let n = if inv.version() == Inv::V1_8 { 45 } else { 46 };
        let rows = s.changes(
            reader,
            n,
            all,
            |i| inv.window0_slot(i).cloned(),
            |i, had| inv.window0_slot(i) == had.as_ref(),
        );
        let held = (s.held != Some(inv.selected())).then(|| inv.selected());
        let cursor = (s.cursor.as_ref() != inv.cursor() || all)
            .then(|| reader.items(|items| items.slot(inv.cursor())));
        if all {
            let mut state = json!({"held": inv.selected(), "slots": rows});
            if let Some(c) = cursor.filter(|c| !c.is_null()) {
                state["cursor"] = c;
            }
            s.panel.set(w, state);
        } else if !rows.is_empty() || held.is_some() || cursor.is_some() {
            let mut patch = Map::new();
            if !rows.is_empty() {
                patch.insert("slots".into(), rows.into());
            }
            if let Some(h) = held {
                patch.insert("held".into(), h.into());
            }
            if let Some(c) = cursor {
                patch.insert("cursor".into(), c);
            }
            s.panel.change(w, patch.into());
        } else {
            return;
        }
        s.held = Some(inv.selected());
        s.cursor = inv.cursor().cloned();
    }

    fn window(
        &mut self,
        w: &mut Writer,
        reader: &mut Reader<'_>,
        inv: &Inventory,
        opened: bool,
        again: bool,
    ) {
        let s = &mut self.window;
        let Some(win) = inv.window() else {
            if self.open.take().is_some() || s.panel.told().is_none() {
                s.panel.set(w, Value::Null);
                s.seen.clear();
            }
            return;
        };
        let id = (win.id(), win.kind());
        let all = opened || again || self.open != Some(id) || s.panel.told().is_none();
        let n = inv.slot_count().min(limits::SLOTS);
        let rows = s.changes(
            reader,
            n,
            all,
            |i| inv.slot(i).cloned(),
            |i, had| inv.slot(i) == had.as_ref(),
        );
        let offers = inv.trade_offers().unwrap_or_default();
        let offers = &offers[..offers.len().min(limits::OFFERS)];
        let props = win.properties();
        let props = &props[..props.len().min(limits::PROPERTIES)];
        let new_offers = (all || offers != self.offers).then(|| {
            let list = |items: &mut crate::items2::Items<'_>| -> Vec<Value> {
                offers.iter().map(|o| items.offer(o)).collect()
            };
            reader.items(list)
        });
        let new_props = (all || props != self.props).then(|| {
            let entry = |&(k, v): &(i16, i16)| (k.to_string(), Value::from(v));
            props.iter().map(entry).collect::<Map<_, _>>()
        });
        if all {
            let mut state = json!({
                "id": win.id(),
                "kind": format!("minecraft:{}", window_name(win, inv.version())),
                "title": text(&win.title_component(), limits::SHORT),
                "size": n,
                "slots": rows,
                "props": new_props,
            });
            if let Some(o) = new_offers.filter(|o| !o.is_empty()) {
                state["offers"] = o.into();
            }
            s.panel.set(w, state);
        } else if !rows.is_empty() || new_offers.is_some() || new_props.is_some() {
            let mut patch = Map::new();
            if !rows.is_empty() {
                patch.insert("slots".into(), rows.into());
            }
            if let Some(o) = new_offers {
                patch.insert("offers".into(), o.into());
            }
            if let Some(p) = new_props {
                patch.insert("props".into(), p.into());
            }
            s.panel.change(w, patch.into());
        } else {
            return;
        }
        self.open = Some(id);
        self.offers = offers.to_vec();
        self.props = props.to_vec();
    }

    fn effects(&mut self, w: &mut Writer, v: &dyn BotView, version: Inv) {
        let now = v.effects();
        if now == self.effects_seen && self.effects.told().is_some() {
            return;
        }
        self.effects_seen = now.to_vec();
        let mut rows = Map::new();
        for e in now.iter().take(limits::EFFECTS) {
            let id = effect_name(e.id);
            let mut row = json!({});
            if e.amplifier != 0 {
                row["amp"] = e.amplifier.into();
            }
            // (up to 1.16.5 a packet can say no more than 32767 ticks, and the client takes just
            // that for an effect that does not end)
            let old = matches!(version, Inv::V1_8 | Inv::V1_12 | Inv::V1_16_5);
            if !e.is_infinite() && !(old && e.duration == 32767) {
                let until = e.received_tick.saturating_add_signed(i64::from(e.duration));
                row["until"] = until.into();
            }
            // (1.8 says neither; 1.12 has no flag for the icon but the particles')
            let (ambient, icon) = match version {
                Inv::V1_8 => (false, true),
                Inv::V1_12 => (e.flags & 1 != 0, e.flags & 2 != 0),
                _ => (e.flags & 1 != 0, e.flags & 4 != 0),
            };
            if ambient {
                row["ambient"] = true.into();
            }
            if !icon {
                row["hidden"] = true.into();
            }
            rows.insert(id, row);
        }
        self.effects.set(w, json!({ "effects": rows }));
    }

    fn cooldowns(&mut self, w: &mut Writer, c: &ItemCooldowns, now: u64, version: Inv) {
        let none = |told: &Value| told["items"].as_object().is_none_or(Map::is_empty);
        if c.is_empty() && self.cooldowns.told().is_some_and(none) {
            return;
        }
        let mut rows = Map::new();
        for c in c.iter().take(limits::EFFECTS) {
            let key = match &c.key {
                CooldownKey::Item(id) => match Stack::new(*id, 1, 0).item_name(version) {
                    Some(n) => format!("minecraft:{n}"),
                    None => format!("#{id}"),
                },
                CooldownKey::Group(g) => limits::name(g).to_string(),
                #[allow(unreachable_patterns)]
                _ => continue,
            };
            let until = now.saturating_add_signed(i64::from(c.ticks_left));
            let from = until.saturating_sub(u64::from(c.duration.max(0).unsigned_abs()));
            rows.insert(key, json!({"from": from, "until": until}));
        }
        self.cooldowns.set(w, json!({ "items": rows }));
    }

    /// Title and action bar, and the boss bars where the server sends them (not 1.8.9).
    fn titles(&mut self, w: &mut Writer, hud: Option<&Hud>, now: u64, bars_too: bool) {
        let bars = hud.map_or(&[][..], Hud::boss_bars);
        let mut rows = Map::new();
        let mut at = HashMap::new();
        for (i, b) in bars.iter().take(limits::BARS).enumerate() {
            let id = b.id.as_u128();
            let came = (self.bars_at.get(&id).copied()).unwrap_or(now as f64 + i as f64 / 100.0);
            at.insert(id, came);
            let mut row = json!({
                "title": hud_text(&b.title),
                "progress": limits::finite(b.progress, 0.0).clamp(0.0, 1.0),
                "color": bar_colour(b.color),
                "at": came,
            });
            let notches = match b.style {
                BossBarStyle::Notched6 => 6,
                BossBarStyle::Notched10 => 10,
                BossBarStyle::Notched12 => 12,
                BossBarStyle::Notched20 => 20,
                _ => 0,
            };
            if notches > 0 {
                row["notches"] = notches.into();
            }
            if b.darken_screen {
                row["darken"] = true.into();
            }
            if b.create_fog {
                row["fog"] = true.into();
            }
            rows.insert(uuid::hyphenated(id), row);
        }
        self.bars_at = at;
        if bars_too {
            self.bars.set(w, json!({ "bars": rows }));
        }

        let title = hud.and_then(|h| Some((h, h.title()?)));
        let title = title.map_or(Value::Null, |(h, t)| {
            let times = h.title_times();
            let [fade_in, stay, fade_out] =
                [times.fade_in, times.stay, times.fade_out].map(|t| i64::from(t.max(0)));
            let gone = fade_in + stay + fade_out - i64::from(h.title_ticks());
            let mut j = json!({
                "title": hud_text(t),
                "at": now.saturating_add_signed(-gone.max(0)),
                "fadeIn": fade_in,
                "stay": stay,
                "fadeOut": fade_out,
            });
            if let Some(s) = h.subtitle() {
                j["subtitle"] = hud_text(s);
            }
            j
        });
        let bar = hud.and_then(|h| Some((h, h.action_bar()?)));
        let bar = bar.map_or(Value::Null, |(h, t)| {
            let gone = 60 - i64::from(h.action_bar_ticks());
            json!({"text": hud_text(t), "at": now.saturating_add_signed(-gone.max(0))})
        });
        for (ty, last, now) in [
            (p2::s::TITLE, &mut self.title, title),
            (p2::s::ACTIONBAR, &mut self.actionbar, bar),
        ] {
            if last.as_ref() != Some(&now) {
                w.json(ty, &now);
                *last = Some(now);
            }
        }
    }

    /// 1.8.9: the bar of the wither or dragon in view, the one drawn last.
    fn old_boss(&mut self, w: &mut Writer, v: &dyn BotView) {
        let boss = v
            .entities()
            .into_iter()
            .flat_map(Entities::iter)
            .filter_map(|e| {
                let (max, key) = match e.entity_type() {
                    EntityType::LegacyMob(63) => (200.0, "entity.EnderDragon.name"),
                    EntityType::LegacyMob(64) => (300.0, "entity.WitherBoss.name"),
                    _ => return None,
                };
                let title = match e.custom_name_text().filter(|n| !n.is_empty()) {
                    Some(n) => limits::text(n.into(), limits::SHORT),
                    None => json!({ "translate": key }),
                };
                let progress = limits::finite(e.health()? / max, 0.0).clamp(0.0, 1.0);
                Some(json!({"title": title, "progress": progress, "color": "pink", "at": 0}))
            });
        let mut rows = Map::new();
        if let Some(row) = boss.last() {
            rows.insert("boss".into(), row);
        }
        self.bars.set(w, json!({ "bars": rows }));
    }

    /// Everybody whose name can be on the screen: the listed players, and the entities around.
    pub(super) fn around<'a>(
        &'a self,
        v: &'a dyn BotView,
        people: &'a People,
    ) -> impl Iterator<Item = String> + 'a {
        let ents = v.entities();
        let near = ents.into_iter().flat_map(Entities::iter).map(move |e| {
            let listed = ents.and_then(|all| all.player_name(e.id()));
            // (one that is not in the list any more)
            let person = || people.get(&e.uuid().as_u128()).filter(|_| e.is_player());
            match listed.or_else(|| person().map(|p| &*p.name)) {
                Some(name) => name.to_string(),
                None => e.uuid().to_string(),
            }
        });
        self.listed.iter().map(|n| n.to_string()).chain(near)
    }

    /// The teams of whoever is on the screen: a big server has thousands more.
    fn teams_state(&self, teams: &Teams, v: &dyn BotView, people: &People) -> Value {
        let (mut rows, mut members) = (Map::new(), Map::new());
        if teams.is_empty() {
            return json!({"teams": rows, "members": members});
        }
        let mut budget = Budget::new();
        let mut left_out = HashSet::new();
        for name in self.around(v, people) {
            let Some(team) = teams.team_of(&name) else {
                continue;
            };
            let key = limits::name(&team.name);
            if members.len() >= limits::TEAMS || left_out.contains(key) {
                continue;
            }
            if !rows.contains_key(key) {
                let row = team_row(team);
                if !budget.fits(&row) {
                    left_out.insert(key.to_string());
                    continue;
                }
                rows.insert(key.into(), row);
            }
            members.insert(limits::name(&name).into(), key.into());
        }
        json!({"teams": rows, "members": members})
    }

    fn scores_state(
        &self,
        board: &Scoreboard,
        teams: Option<&Teams>,
        me: &str,
        plain: bool,
        v: &dyn BotView,
        people: &People,
    ) -> Value {
        let mut state = Map::new();
        let colour = teams.and_then(|t| t.team_of(me)).and_then(|t| t.color);
        let shown = board.sidebar(colour);
        if let Some((o, lines)) = shown {
            let lines: Vec<Value> = (lines.iter().take(limits::LINES))
                .map(|(owner, s)| {
                    let team = teams.and_then(|t| t.team_of(owner));
                    let mut line = json!({"text": line_text(owner, s, team, plain)});
                    if let Some(n) = number(o, s) {
                        // (a bare number in the list's red)
                        line["score"] = match n {
                            Value::Number(n) => n.to_string().into(),
                            n => n,
                        };
                    }
                    line
                })
                .collect();
            let title = text(&o.display_name_component(), limits::SHORT);
            state.insert("sidebar".into(), json!({"title": title, "lines": lines}));
        }
        let mut table = |slot: u8, key: &str| -> Option<&Objective> {
            let o = board.displayed(slot)?;
            let mut budget = Budget::new();
            let mut rows = Map::new();
            for name in self.around(v, people) {
                let row = (o.score(&name)).map(|s| number(o, s).unwrap_or_else(|| "".into()));
                if let Some(row) = row.filter(|r| rows.len() < limits::SCORES && budget.fits(r)) {
                    rows.insert(limits::name(&name).into(), row);
                }
            }
            state.insert(key.into(), rows.into());
            Some(o)
        };
        let hearts = table(LIST, "list").is_some_and(|o| o.hearts);
        let below = table(BELOW_NAME, "below").map(Objective::display_name_component);
        if hearts {
            state.insert("listHearts".into(), true.into());
        }
        if let Some(t) = below {
            state.insert("belowTitle".into(), text(&t, limits::SHORT));
        }
        state.into()
    }
}

fn team_row(t: &Team) -> Value {
    let mut row = json!({});
    for (key, c) in [
        ("prefix", t.prefix_component()),
        ("suffix", t.suffix_component()),
    ] {
        let c = text(&c, limits::SHORT);
        if c != "" {
            row[key] = c;
        }
    }
    if let Some(c) = t.color.and_then(|c| COLOURS.get(usize::from(c))) {
        row["color"] = (*c).into();
    }
    if t.name_tag_visibility != "always" {
        row["nametag"] = t.name_tag_visibility.into();
    }
    if t.see_friendly_invisibles {
        row["seeInvisible"] = true.into();
    }
    row
}

/// A line of the sidebar: whose score it is, as its team writes it. `plain`: to 1.12.2, strings
/// with formatting codes behind each other.
fn line_text(owner: &str, s: &Score, team: Option<&Team>, plain: bool) -> Value {
    let owner = s
        .display_name_component()
        .map_or_else(|| Value::from(owner), |c| c.to_value());
    let Some(team) = team else {
        return limits::text(owner, limits::SHORT);
    };
    if plain {
        let line = format!(
            "{}{}{}",
            team.prefix,
            owner.as_str().unwrap_or_default(),
            team.suffix
        );
        return limits::text(line.into(), limits::SHORT);
    }
    let parts = [
        team.prefix_component().to_value(),
        owner,
        team.suffix_component().to_value(),
    ];
    let mut line = json!({"text": "", "extra": parts});
    if let Some(c) = team.color.and_then(|c| COLOURS.get(usize::from(c))) {
        line["color"] = (*c).into();
    }
    limits::text(line, limits::SHORT)
}

/// A score as it is drawn: a number, or a text of its own; `None`: nothing.
fn number(o: &Objective, s: &Score) -> Option<Value> {
    match s.number_style().or_else(|| o.number_style()) {
        None => Some(s.value.into()),
        Some(NumberStyle::Blank) => None,
        Some(NumberStyle::Fixed(c)) => Some(text(&c, limits::SHORT)),
        Some(NumberStyle::Styled(c)) => {
            let mut style = c.to_value();
            if !style.is_object() {
                style = json!({});
            }
            style["text"] = s.value.to_string().into();
            Some(limits::text(style, limits::SHORT))
        }
        #[allow(unreachable_patterns)]
        _ => Some(s.value.into()),
    }
}

fn bar_colour(c: BossBarColor) -> &'static str {
    match c {
        BossBarColor::Pink => "pink",
        BossBarColor::Blue => "blue",
        BossBarColor::Red => "red",
        BossBarColor::Green => "green",
        BossBarColor::Yellow => "yellow",
        BossBarColor::White => "white",
        _ => "purple",
    }
}

/// A window's type by its name in 26.x.
fn window_name(w: &ghast_inventory::Window, version: Inv) -> String {
    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    if let Some(name) =
        (w.menu_modern()).and_then(|m| ghast_inventory::modern::menu_name(version, m))
    {
        return name.into();
    }
    let _ = version;
    match w.kind() {
        WindowKind::Chest { rows } => return format!("generic_9x{rows}"),
        WindowKind::Generic3x3 => "generic_3x3",
        WindowKind::Hopper => "hopper",
        WindowKind::ShulkerBox => "shulker_box",
        WindowKind::Crafting => "crafting",
        WindowKind::Furnace => "furnace",
        WindowKind::BrewingStand => "brewing_stand",
        WindowKind::Enchanting => "enchantment",
        WindowKind::Anvil => "anvil",
        WindowKind::Beacon => "beacon",
        WindowKind::Merchant => "merchant",
        WindowKind::Horse { .. } => "horse",
        WindowKind::Grindstone => "grindstone",
        WindowKind::Lectern => "lectern",
        WindowKind::Loom => "loom",
        WindowKind::Smithing => "smithing",
        WindowKind::Cartography => "cartography_table",
        WindowKind::Stonecutter => "stonecutter",
        WindowKind::Crafter => "crafter_3x3",
        _ => "unknown",
    }
    .into()
}
