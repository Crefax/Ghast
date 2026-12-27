/** What stands at the top of the screen: boss bars in the middle, effect icons on the right. */
import { Memo, below, type Box, type Panel, type View } from '../gui.js';
import type { Painter } from '../raster.js';
import type { Line } from '../text.js';
import { animatedKey } from './messages.js';

interface Bar { title: Line | undefined; width: number; color: string; notches: number }

export class BossBarList implements Panel {
  readonly name = 'bossbars';
  private readonly bars = new Memo<Bar[]>();

  private get(v: View): Bar[] {
    const all = v.state.bossBars?.bars;
    if (!all || !v.switches.on('bossbars')) return [];
    return this.bars.get(`${v.state.seen.bossBars},${v.fonts.version},${v.h}`, () => {
      // from the first at 12, a third of the screen may be filled; 1.8.9 has only one
      const most = v.version < 9 ? 1 : Math.max(1, Math.ceil((Math.floor(v.h / 3) - 12) / 19));
      return Object.values(all).sort((a, b) => a.at - b.at).slice(0, most).map(b => ({
        title: v.fonts.single(b.title),
        width: b.progress > 0 ? Math.floor(Math.min(1, b.progress) * 181) + 1 : 0,
        color: b.color ?? 'pink', notches: b.notches ?? 0,
      }));
    });
  }

  box(v: View): Box | null {
    const bars = this.get(v);
    if (!bars.length) return null;
    const w = Math.min(v.w, Math.max(182, ...bars.map(b => (b.title?.width ?? 0) + 2))), h = bars.length * 19 + 1, x = Math.floor(v.w / 2) - Math.ceil(w / 2);
    return { x, y: 2 + below(v, x, 2, w, h), w: w + 1, h };
  }
  key(v: View): string { const b = this.get(v); return b.length ? `${v.state.seen.bossBars}${animatedKey(b.flatMap(i => i.title ?? []), v)}` : ''; }

  draw(p: Painter, v: View): void {
    const cx = Math.floor(v.w / 2), top = this.box(v)!.y + 10;
    this.get(v).forEach((b, i) => {
      const y = top + i * 19, x = cx - 91;
      for (const [part, width] of [['background', 182], ['progress', b.width]] as const) {
        v.sprites.part(p, `boss_bar/${b.color}_${part}`, 182, 5, x, y, 0, 0, width, 5);
        if (b.notches) v.sprites.part(p, `boss_bar/notched_${b.notches}_${part}`, 182, 5, x, y, 0, 0, width, 5);
      }
      if (b.title) v.fonts.draw(p, b.title.runs, cx - Math.floor(b.title.width / 2), y - 9);
    });
  }
}

/** Effects the game counts as good; they have the upper row. */
export const GOOD: ReadonlySet<string> = new Set([
  'speed', 'haste', 'strength', 'instant_health', 'jump_boost', 'regeneration', 'resistance', 'fire_resistance', 'water_breathing',
  'invisibility', 'night_vision', 'health_boost', 'absorption', 'saturation', 'luck', 'slow_falling', 'conduit_power', 'dolphins_grace',
  'hero_of_the_village', 'breath_of_the_nautilus',
]);

export interface ShownEffect { id: string; amp: number; ambient: boolean; good: boolean; /** Ticks left, Infinity: it does not end. */ left: number }

/** The bot's effects in the game's order: the ones of a beacon first, then by the time they have left. */
export function effectList(v: View): ShownEffect[] {
  return Object.entries(v.state.effects?.effects ?? {}).filter(([, e]) => !e.hidden).map(([name, e]) => {
    const id = name.replace(/^minecraft:/, '');
    return { id, amp: e.amp ?? 0, ambient: !!e.ambient, good: GOOD.has(id), left: e.until === undefined ? Infinity : Math.max(0, e.until - v.tick) };
  }).sort((a, b) => Number(b.ambient) - Number(a.ambient) || (a.left === b.left ? 0 : b.left - a.left));
}

/** `1:05`, `1:02:03`; `**:**` where an old version does not count. */
export function timeLeft(ticks: number, v: Pick<View, 'version'>): string {
  if (ticks === Infinity || (v.version < 19 && ticks > 32767)) return v.version < 19 ? '**:**' : '\u221e';
  const s = Math.floor(ticks / 20), two = (n: number) => String(n).padStart(2, '0'), h = Math.floor(s / 3600);
  if (v.version < 19) return `${Math.floor(s / 60)}:${two(s % 60)}`;
  return h ? `${two(h)}:${two(Math.floor(s / 60) % 60)}:${two(s % 60)}` : `${two(Math.floor(s / 60))}:${two(s % 60)}`;
}

/** The same in at most four letters: at the smallest scale a letter of half the size cannot be read. */
export function shortTime(ticks: number, v: Pick<View, 'version'>): string {
  const s = Math.floor(ticks / 20);
  return ticks === Infinity ? timeLeft(ticks, v) : s < 600 ? `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}` : s < 5940 ? `${Math.floor(s / 60)}m` : `${Math.floor(s / 3600)}h`;
}

/** The icon grows faint and strong again in its last ten seconds. */
function strength(left: number): number {
  if (left > 200) return 1;
  const used = 10 - Math.floor(left / 20);
  const a = Math.max(0, Math.min(0.5, (left / 50) * 0.5)) + Math.cos((left * Math.PI) / 5) * Math.max(0, Math.min(0.25, (used / 10) * 0.25));
  return Math.max(0, Math.min(1, a));
}

export class EffectIcons implements Panel {
  readonly name = 'effects';

  /** Where the icons are: from the right edge, good ones in the upper row. The times need a row of their own. */
  private get(v: View): Array<ShownEffect & { x: number; y: number }> {
    if (!v.switches.on('effects')) return [];
    let good = 0, bad = 0;
    const step = Math.max(26, this.high(v) + 1);
    return effectList(v).map(e => (e.good ? { ...e, x: 25 * ++good, y: 0 } : { ...e, x: 25 * ++bad, y: step }));
  }

  /** One icon with its time. */
  private high(v: View): number { return !v.switches.on('times') ? 24 : v.scale < 2 ? 34 : 31; }

  box(v: View): Box | null {
    const all = this.get(v);
    if (!all.length) return null;
    const w = Math.min(v.w, Math.max(...all.map(e => e.x))), h = Math.max(...all.map(e => e.y)) + this.high(v);
    return { x: v.w - w, y: 1 + below(v, v.w - w, 1, w, h), w, h };
  }

  key(v: View): string {
    const all = this.get(v);
    if (!all.length) return '';
    const times = v.switches.on('times');
    return all.map(e => `${e.id},${e.ambient},${times && e.left < Infinity ? Math.floor(e.left / 20) : ''}${!e.ambient && e.left <= 200 ? `~${e.left}` : ''}`).join(';');
  }

  draw(p: Painter, v: View): void {
    const top = this.box(v)!.y;
    for (const e of this.get(v)) {
      const x = v.w - e.x, y = top + e.y;
      v.sprites.draw(p, e.ambient ? 'hud/effect_background_ambient' : 'hud/effect_background', x, y);
      const alpha = Math.round(255 * (e.ambient ? 1 : strength(e.left)));
      v.sprites.draw(p, `mob_effect/${e.id}`, x + 3, y + 3, 18, 18, ((alpha << 24) | 0xffffff) >>> 0);
      if (!v.switches.on('times')) continue;
      // under the icon, in half the size where that can be read
      const small = v.scale >= 2, text = small ? timeLeft(e.left, v) : shortTime(e.left, v);
      v.fonts.draw(p.at(x + 12, y + 25, small ? 0.5 : 1), text, -Math.floor(v.fonts.width(text) / 2), 0);
    }
  }
}
