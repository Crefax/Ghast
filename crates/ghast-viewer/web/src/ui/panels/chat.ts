/** The chat: the last lines fading over the picture, or open, with all it kept and a scroll bar. */
import type { ChatLine } from '../../shared/protocol2.js';
import type { Box, Panel, View } from '../gui.js';
import { withAlpha, type Painter } from '../raster.js';
import { LINE, type Line } from '../text.js';

/** Pixels a line may be wide; the background is 4 wider on both sides. */
const WIDTH = 320;
const CLOSED_LINES = 10, OPEN_LINES = 20;
/** Broken lines kept, as many as the game keeps. */
const KEPT_LINES = 100;
/** A line is shown for so many ticks; it fades in the last tenth of them. */
const STAYS = 200;

/** How strong a line is `age` ticks after it came. One that is to come much later is of a session before this one. */
export function lineAlpha(age: number): number {
  if (age < -STAYS) return 0;
  const t =Math.max(0, Math.min(1, (1 - age / STAYS) * 10));
  return t * t;
}

interface Shown { line: Line; from: ChatLine }

const NOTHING: ChatLine = { at: 0, text: { text: 'No messages yet', color: 'gray', italic: true } };

export class ChatPanel implements Panel {
  readonly name = 'chat';
  /** Lines it is scrolled up by, while it is open. */
  private scrolled = 0;
  /** Lines came while it was scrolled up. */
  private missed = false;
  private wasOpen = false;
  private broken = new WeakMap<ChatLine, Line[]>();
  private brokenFor = '';
  private lines: Shown[] = [];
  private linesFor = '';

  /** All lines, the newest first, broken to the width. */
  private all(v: View): Shown[] {
    const style = `${v.fonts.version},${this.width(v)}`, key = `${v.state.seen.chat},${style}`;
    if (key === this.linesFor) return this.lines;
    if (style !== this.brokenFor) { this.broken = new WeakMap(); this.brokenFor = style; }
    const newest = this.lines[0]?.from, out: Shown[] = [];
    let fresh = 0, seen = false;
    for (let i = v.state.chat.length - 1; i >= 0 && out.length < KEPT_LINES; i--) {
      const from = v.state.chat[i];
      let lines = this.broken.get(from);
      if (!lines) { lines = v.fonts.layout(from.text, { maxWidth: this.width(v), maxLines: KEPT_LINES }); this.broken.set(from, lines); }
      seen ||= from === newest;
      if (!seen) fresh += lines.length;
      for (let k = lines.length - 1; k >= 0; k--) out.push({ line: lines[k], from });
    }
    this.lines = out.slice(0, KEPT_LINES);
    this.linesFor = key;
    // what is being read stays where it is
    if (this.scrolled > 0 && seen && fresh) { this.missed = true; this.scroll(fresh, v); }
    return this.lines;
  }

  private width(v: View): number { return Math.min(WIDTH, Math.max(40, Math.floor(v.w) - 12)); }

  /** The bottom edge of the lowest line. */
  private base(v: View): number { return v.bottom - (v.version < 9 ? 28 : 40); }
  /** Where the text begins. */
  private left(v: View): number { return v.version < 14 ? 2 : 4; }

  /** Scrolls the open chat up by so many lines. */
  scroll(lines: number, v: View): void {
    this.scrolled = Math.max(0, Math.min(this.all(v).length - this.page(v), this.scrolled + lines));
    if (this.scrolled === 0) this.missed = false;
  }
  page(v: View): number { return v.open.chat ? Math.max(1, Math.min(OPEN_LINES, Math.floor((this.base(v) - 4) / LINE))) : CLOSED_LINES; }

  /** The visible lines, the lowest first, each with how strong it is. */
  private visible(v: View): Array<Shown & { row: number; alpha: number }> {
    if (!v.switches.on('chat') && !v.open.chat) return [];
    if (this.wasOpen !== v.open.chat) { this.wasOpen = v.open.chat; this.scrolled = 0; this.missed = false; }
    const all = this.all(v), out: Array<Shown & { row: number; alpha: number }> = [];
    // (opened with nothing in it, it would look as if the key did nothing)
    if (!all.length && v.open.chat) return v.fonts.layout(NOTHING.text, { maxWidth: this.width(v), maxLines: 1 }).map(line => ({ line, from: NOTHING, row: 0, alpha: 1 }));
    for (let row = 0; row < this.page(v); row++) {
      const s = all[row + this.scrolled];
      if (!s) break;
      const alpha = v.open.chat ? 1 : lineAlpha(v.tick - s.from.at);
      if (alpha > 0.004) out.push({ ...s, row, alpha });
    }
    return out;
  }

  box(v: View): Box | null {
    const rows = this.visible(v);
    if (!rows.length) return null;
    const high = (rows[rows.length - 1].row + 1) * LINE;
    return { x: 0, y: this.base(v) - high, w: this.width(v) + 12, h: high };
  }

  key(v: View): string {
    const rows = this.visible(v);
    if (!rows.length) return '';
    return `${v.state.seen.chat},${v.open.chat},${this.scrolled},${this.missed}${rows.some(r => r.line.animated) ? `~${v.tick}` : ''},${rows.map(r => (r.alpha < 1 ? r.alpha.toFixed(3) : '1')).join()}`;
  }

  draw(p: Painter, v: View): void {
    const base = this.base(v), rows = this.visible(v), left = this.left(v), width = this.width(v);
    for (const { row, alpha } of rows) p.fill(left - (v.version < 9 ? 0 : 4), base - (row + 1) * LINE, left + width + (v.version < 14 ? 4 : 8), base - row * LINE, withAlpha(0, alpha / 2));
    for (const { row, alpha, line } of rows) {
      // a line that goes on is one space further in (since 1.13)
      v.fonts.draw(p, line.runs, left + (line.wrapped && v.version >= 13 ? v.fonts.width(' ') : 0), base - row * LINE - 8, { color: withAlpha(0xffffff, alpha) });
    }
    const total = this.all(v).length;
    if (!v.open.chat || total <= rows.length) return;
    const high = rows.length * LINE, bar = Math.max(1, Math.floor((high * high) / (total * LINE))), y = base - Math.floor((this.scrolled * high) / total), x = left + width + 4;
    const alpha = this.scrolled > 0 ? 170 / 255 : 96 / 255;
    p.fill(x, y - bar, x + 2, y, withAlpha(this.missed ? 0xcc3333 : 0x3333aa, alpha));
    p.fill(x + 1, y - bar, x + 2, y, withAlpha(0xcccccc, alpha));
  }

  /** The open chat's lines with their places, for the text that can be selected. */
  text(v: View): Array<{ text: string; x: number; y: number; w: number }> {
    if (!v.open.chat) return [];
    return this.visible(v).reverse().map(({ line, row }) => ({
      text: line.runs.map(r => (r.inline ? '' : r.text)).join(''), x: this.left(v) + (line.wrapped && v.version >= 13 ? v.fonts.width(' ') : 0),
      y: this.base(v) - row * LINE - 9, w: line.width,
    }));
  }
}
