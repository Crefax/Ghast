/** Slots whose stack has just changed, for the screen to mark: what came in one colour, what went in another. */
import type { Item } from '../../shared/protocol2.js';
import { countsAnew } from '../gui.js';
import { kindOf } from '../itemname.js';
import { withAlpha, type Painter } from '../raster.js';
import type { Fonts } from '../text.js';

/** Ticks a mark stays, and in how many steps it fades: only a new step is a new picture. */
const STAYS = 24, STEPS = 6;
/** More ticks than this at once are a jump (a hidden tab, a recording): what is there then has not just come. */
const JUMP = 40;
/** Blue and orange: nobody takes one for the other. The text is lighter, it stands on the marked slot. */
const MORE = 0x2f7dff, LESS = 0xff9214, MORE_TEXT = 0xb9dcff, LESS_TEXT = 0xffd9a0;

interface Mark { at: number; /** How many came (more than 0) or went. */ by: number }

export class SlotMarks {
  private base = '';
  private seen = '';
  private last = 0;
  private readonly stacks = new Map<number, { kind: string; count: number }>();
  private readonly marks = new Map<number, Mark>();

  /** Nobody looks: nothing is news when somebody does again. */
  clear(): void { this.base = ''; if (this.stacks.size) this.stacks.clear(); if (this.marks.size) this.marks.clear(); }

  /**
   * Once per tick. `base` is another text when other contents are there and not changed ones, `seen` when anything may
   * have changed; only then `slots` is asked.
   */
  tick(tick: number, base: string, seen: string, slots: () => Iterable<readonly [slot: number, it: Item | null]>): void {
    const fresh = base !== this.base || countsAnew(tick, this.last) || tick - this.last > JUMP;
    this.last = tick;
    if (fresh) { this.marks.clear(); this.stacks.clear(); }
    for (const [n, m] of this.marks) if (tick - m.at >= STAYS) this.marks.delete(n);
    if (!fresh && seen === this.seen) return;
    this.base = base; this.seen = seen;
    for (const [n, it] of slots()) {
      const had = this.stacks.get(n), count = it ? Math.max(0, it.count ?? 1) : 0, kind = count ? kindOf(it!) : '';
      if (count) this.stacks.set(n, { kind, count }); else this.stacks.delete(n);
      if (fresh || (had?.kind ?? '') === kind && (had?.count ?? 0) === count) continue;
      // (another kind: all of it is new)
      const same = !had || !count || had.kind === kind, by = same ? count - (had?.count ?? 0) : count, m = this.marks.get(n);
      this.marks.set(n, { at: tick, by: m && same && m.by > 0 === by > 0 ? m.by + by : by });
    }
  }

  private step(m: Mark, tick: number): number { return Math.floor((Math.max(0, tick - m.at) * STEPS) / STAYS); }
  /** Another text whenever the marks look different; '' without any. */
  key(tick: number): string {
    let k = '';
    if (this.marks.size) for (const [n, m] of this.marks) k += `${n}:${m.by}:${this.step(m, tick)} `;
    return k;
  }
  /** What is marked, for the tests. */
  get list(): Array<[slot: number, by: number]> { return [...this.marks].map(([n, m]) => [n, m.by]); }

  private strength(m: Mark, tick: number): number { return Math.max(0, Math.min(1, (STEPS - this.step(m, tick)) / (STEPS - 1))); }

  /** Under the stack: the slot in the mark's colour. (x, y): the first of its 16 × 16 pixels. */
  under(p: Painter, slot: number, tick: number, x: number, y: number): void {
    const m = this.marks.get(slot);
    if (!m) return;
    const color = m.by > 0 ? MORE : LESS, k = this.strength(m, tick);
    p.fill(x, y, x + 16, y + 16, withAlpha(color, 0.55 * k));
    for (const [x0, y0, x1, y1] of [[-1, -1, 17, 0], [-1, 16, 17, 17], [-1, 0, 0, 16], [16, 0, 17, 16]]) p.fill(x + x0, y + y0, x + x1, y + y1, withAlpha(color, k));
  }

  /** Over it: `+16`, where that is hardly wider than a slot. The stack's own number stays free. */
  over(p: Painter, fonts: Fonts, slot: number, tick: number, x: number, y: number): void {
    const m = this.marks.get(slot);
    if (!m) return;
    const text = m.by > 0 ? `+${m.by}` : String(m.by), wide = fonts.width(text);
    if (wide <= 20) fonts.draw(p, text, x + 8 - Math.floor(wide / 2), y - 1, { color: withAlpha(m.by > 0 ? MORE_TEXT : LESS_TEXT, this.strength(m, tick)) });
  }
}
