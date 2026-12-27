/** Lines of text that come and go: the held item's name, the action bar, title and subtitle. */
import { Memo, countsAnew, type Box, type Panel, type View } from '../gui.js';
import { itemKey, itemName } from '../itemname.js';
import type { Painter } from '../raster.js';
import { GAME_MODE } from '../state.js';
import type { Line } from '../text.js';

/** The player list is open and there is one. */
export const playersShown = (v: View): boolean => v.open.players && v.switches.on('players') && !!v.state.tabList;

const clamp01 = (n: number): number => Math.max(0, Math.min(1, n));
/** Letters that change every tick. */
export const animatedKey = (lines: readonly Line[], v: View): string => (lines.some(l => l.animated) ? `~${v.tick}` : '');

/** The name of the held item over the hotbar, for two seconds after it changed. */
export class HeldName implements Panel {
  readonly name = 'itemname';
  private shown = '';
  /** Ticks it stays. */
  private left = 0;
  private lastTick = -1;
  private readonly line = new Memo<Line | undefined>();

  tick(v: View): void {
    const passed = this.lastTick < 0 ? 1 : countsAnew(v.tick, this.lastTick) ? Infinity : Math.max(0, v.tick - this.lastTick), it = v.state.held, key = it ? itemKey(it) : '';
    this.lastTick = v.tick;
    if (!key) this.left = 0;
    else if (key !== this.shown) this.left = 40;
    else if (this.left > 0) this.left = Math.max(0, this.left - passed);
    this.shown = key;
  }

  private get(v: View): Line | undefined {
    const it = v.state.held;
    if (!it || this.left <= 0 || !v.switches.on('itemname') || v.state.status?.gameMode === GAME_MODE.SPECTATOR) return undefined;
    return this.line.get(`${this.shown},${v.fonts.version},${v.icons.version}`, () => v.fonts.wrap(itemName(v, it), Infinity, 1)[0]);
  }

  box(v: View): Box | null {
    const l = this.get(v), mode = v.state.status?.gameMode ?? 0;
    if (!l) return null;
    const lower = mode === GAME_MODE.CREATIVE ? 14 : 0;
    return { x: Math.floor((v.w - l.width) / 2) - 1, y: v.bottom - 60 + lower, w: l.width + 3, h: 12 };
  }
  key(v: View): string { const l = this.get(v); return l ? `${this.shown}${animatedKey([l], v)}` : ''; }
  draw(p: Painter, v: View): void { const b = this.box(v)!; v.fonts.draw(p, this.get(v)!.runs, b.x + 1, b.y + 1); }
  opacity(): number { return clamp01((this.left * 25.6) / 255); }
}

const ACTION_BAR_TICKS = 60;

export class ActionBarLine implements Panel {
  readonly name = 'actionbar';
  private readonly line = new Memo<Line | undefined>();

  private get(v: View): Line | undefined {
    const a = v.state.actionBar;
    if (!a || !v.switches.on('actionbar') || v.tick < a.at - 2 || v.tick - a.at >= ACTION_BAR_TICKS) return undefined;
    return this.line.get(`${v.state.seen.actionBar},${v.fonts.version}`, () => v.fonts.single(a.text));
  }

  box(v: View): Box | null {
    const l = this.get(v);
    return l ? { x: Math.floor(v.w / 2) - Math.floor(l.width / 2) - 1, y: v.bottom - 74, w: l.width + 3, h: 14 } : null;
  }
  key(v: View): string { const l = this.get(v); return l ? `${v.state.seen.actionBar}${animatedKey([l], v)}` : ''; }
  draw(p: Painter, v: View): void { const b = this.box(v)!; v.fonts.draw(p, this.get(v)!.runs, b.x + 1, b.y + 2); }
  opacity(v: View): number { return clamp01((ACTION_BAR_TICKS - (v.tick - (v.state.actionBar?.at ?? 0))) / 20); }
}

export class Titles implements Panel {
  readonly name = 'titles';
  private readonly lines = new Memo<Array<Line | undefined>>();

  private get(v: View): Array<Line | undefined> | null {
    const t = v.state.title;
    // (behind the open player list it could not be read, and neither could the list)
    if (!t || t.title === undefined || !v.switches.on('titles') || playersShown(v)) return null;
    const age = v.tick - t.at;
    if (age < -2 || age >= t.fadeIn + t.stay + t.fadeOut) return null;
    return this.lines.get(`${v.state.seen.title},${v.fonts.version}`, () => [t.title, t.subtitle].map(s => v.fonts.single(s)));
  }

  box(v: View): Box | null {
    const l = this.get(v);
    if (!l || !(l[0] || l[1])) return null;
    const half = Math.min(Math.ceil(v.w / 2), Math.max((l[0]?.width ?? 0) * 2, l[1]?.width ?? 0) + 8);
    // the title from 40 over the middle on, the subtitle to 30 under it
    return { x: Math.floor(v.w / 2) - half, y: Math.floor(v.h / 2) - 52, w: half * 2, h: 88 };
  }
  key(v: View): string { const l = this.get(v); return l ? `${v.state.seen.title}${animatedKey(l.filter(i => i !== undefined), v)}` : ''; }

  draw(p: Painter, v: View): void {
    const [title, sub] = this.get(v)!, cx = Math.floor(v.w / 2), cy = Math.floor(v.h / 2);
    if (title) v.fonts.draw(p.at(cx, cy, 4), title.runs, -Math.floor(title.width / 2), -10);
    if (sub) v.fonts.draw(p.at(cx, cy, 2), sub.runs, -Math.floor(sub.width / 2), 5);
  }

  opacity(v: View): number {
    const t = v.state.title;
    if (!t) return 0;
    const age = v.tick - t.at, out = t.fadeIn + t.stay + t.fadeOut - age;
    if (age < t.fadeIn) return clamp01(age / t.fadeIn);
    return out <= t.fadeOut ? clamp01(out / t.fadeOut) : 1;
  }
}
