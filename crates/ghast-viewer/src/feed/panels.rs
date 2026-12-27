//! The bot's own numbers and items: hotbar, armour, vitals, weather, time.

use ghast_inventory::Stack;

use super::{BotView, Feed, now_ms};
use crate::entities::leather_color_nbt;
use crate::protocol::{Looks, NO_COLOR, SELF, Writer, s, write_looks};

impl Feed {
    pub(super) fn inventory(&mut self, v: &dyn BotView, force: bool) {
        let mut m = Writer::with_capacity(64);
        let at = m.begin(s::INVENTORY);
        m.u8(v.held_slot());
        for k in 0..9 {
            match v.hotbar(k).filter(|s| s.id() > 0 && s.count() > 0) {
                Some(st) => {
                    let (id, meta) = self.page_item(st);
                    m.u16(id).u16(meta).u8(st.count().clamp(0, 255) as u8)
                }
                None => m.u16(0).u16(0).u8(0),
            };
        }
        m.end(at);
        let m = m.into_vec();
        if force || self.last_inv.as_ref() != Some(&m) {
            self.reliable.bytes(&m);
            self.last_inv = Some(m);
        }
        if let Some(m) = self.map {
            let names = |id| v.enchantment_name(id);
            let text = |s: Option<&Stack>| {
                s.filter(|s| s.id() > 0 && s.count() > 0)
                    .map_or(serde_json::Value::Null, |s| (m.stack_text)(s, &names))
            };
            let j = serde_json::json!({
                "hotbar": (0..9).map(|k| text(v.hotbar(k))).collect::<Vec<_>>(),
                "armour": (0..4).map(|a| text(v.armor(a))).collect::<Vec<_>>(),
            });
            let mut m = Writer::with_capacity(256);
            m.json(s::ITEMS, &j);
            let m = m.into_vec();
            if force || self.last_items.as_ref() != Some(&m) {
                self.reliable.bytes(&m);
                self.last_items = Some(m);
            }
        }
    }

    pub(super) fn self_looks(&mut self, v: &dyn BotView, force: bool) {
        let mut armour = Vec::new();
        for slot in 1..=4u8 {
            if let Some(st) = v.armor(4 - usize::from(slot)).filter(|s| s.id() > 0) {
                let color = st.nbt().map_or(NO_COLOR, leather_color_nbt);
                let (id, meta) = self.page_item(st);
                armour.push((slot, id, meta, color));
            }
        }
        let mut m = Writer::with_capacity(64);
        write_looks(
            &mut m,
            SELF,
            &Looks {
                flags: 0,
                armour,
                pose: None,
            },
        );
        let m = m.into_vec();
        if force || self.last_self_looks.as_ref() != Some(&m) {
            self.reliable.bytes(&m);
            self.last_self_looks = Some(m);
        }
    }

    pub(super) fn vitals(&mut self, v: &dyn BotView, force: bool) {
        let h = v.health();
        let mut m = Writer::with_capacity(32);
        let at = m.begin(s::VITALS);
        m.f32(h.health)
            .u8(h.food.clamp(0, 255) as u8)
            .f32(h.saturation)
            .u8(self.xp.0.clamp(0, 255) as u8)
            .f32(self.xp.1);
        m.end(at);
        let m = m.into_vec();
        if force || self.last_vitals.as_ref() != Some(&m) {
            self.reliable.bytes(&m);
            self.last_vitals = Some(m);
        }
    }

    pub(super) fn weather(&mut self, force: bool) {
        let rain = if self.rain_level > 0.0 {
            self.rain_level
        } else if self.raining {
            1.0
        } else {
            0.0
        }
        .clamp(0.0, 1.0);
        let thunder = if rain > 0.0 {
            self.thunder_level.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let key = format!("{rain:.2},{thunder:.2}");
        if !force && key == self.last_weather_key {
            return;
        }
        self.last_weather_key = key;
        let mut m = Writer::with_capacity(16);
        let at = m.begin(s::WEATHER);
        m.f32(rain).f32(thunder);
        m.end(at);
        let m = m.into_vec();
        self.reliable.bytes(&m);
        self.last_weather = Some(m);
    }

    /// The time of a version whose packets the feed does not read itself.
    pub(super) fn world_clock(&mut self, v: &dyn BotView) {
        if self.map.is_none() && !self.rev2 {
            return;
        }
        let Some(t) = v.world_time() else { return };
        // (revision 2: with the days, for the moon)
        let day = if self.rev2 {
            t.day_time
        } else {
            t.time_of_day()
        };
        let tod = page_time(day, t.day_rate);
        self.time = Some((now_ms(), t.age as f64, tod));
    }

    pub(super) fn time_message(&mut self) {
        let Some((at_ms, age, tod)) = self.time else {
            return;
        };
        let mut m = Writer::with_capacity(32);
        let at = m.begin(s::TIME);
        m.f64(at_ms).f64(age).f64(tod);
        m.end(at);
        let m = m.into_vec();
        self.reliable.bytes(&m);
        self.time_msg = Some(m);
    }
}

/// The time of day as the page (and 1.8's packet) has it: negative while the day stands still,
/// noon in a dimension without a day.
pub(super) fn page_time(day: Option<i64>, rate: f32) -> f64 {
    match day {
        Some(day) if rate != 0.0 => day as f64,
        day => -(day.unwrap_or(6000).max(1) as f64),
    }
}
