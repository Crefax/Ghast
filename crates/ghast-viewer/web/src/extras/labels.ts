/// <reference lib="dom" />
/** The texts of marks in the world (plans.ts), as elements over the picture and under the HUD: those nearest to the camera. */
import type { Frame } from '../render/frame.js';
import { el } from '../ui/dom.js';
import type { PlanMark } from './plans.js';

/** Labels at the same time: more cannot be read, and each is moved in every picture. */
const SHOWN = 40;
/** Which ones are the nearest is looked at so often, ms. */
const EVERY = 250;

interface Label { box: HTMLElement; mark: PlanMark | null; x: number; y: number }

export class Labels {
  readonly box = el('div', { id: 'labels' });
  private marks: readonly PlanMark[] = [];
  /** The nearest last: it lies over the others. */
  private readonly pool: Label[] = [];
  private at = -Infinity;
  private width = 0; private height = 0;

  set(marks: readonly PlanMark[]): void { this.marks = marks; this.at = -Infinity; }

  private choose(f: Frame): void {
    const { cam } = f, far = (m: PlanMark): number => (m.x - cam.x) ** 2 + (m.y - cam.y) ** 2 + (m.z - cam.z) ** 2;
    this.at = f.now;
    // (measured here and not in every picture)
    this.width = this.box.clientWidth; this.height = this.box.clientHeight;
    const near = this.marks.length > SHOWN ? this.marks.map(m => ({ m, d: far(m) })).sort((a, b) => a.d - b.d).slice(0, SHOWN).map(o => o.m) : [...this.marks].sort((a, b) => far(a) - far(b));
    near.reverse();
    while (this.pool.length < near.length) { const box = el('span', { hidden: true }); this.box.append(box); this.pool.push({ box, mark: null, x: NaN, y: NaN }); }
    while (this.pool.length > near.length) this.pool.pop()!.box.remove();
    near.forEach((m, i) => {
      const l = this.pool[i];
      if (l.mark === m) return;
      l.mark = m;
      if (l.box.textContent !== m.text) l.box.textContent = m.text;
      l.box.style.borderColor = `#${m.color.toString(16).padStart(6, '0')}`;
    });
  }

  /** Once per picture. */
  update(f: Frame, hidden: boolean): void {
    if (this.box.hidden !== hidden) this.box.hidden = hidden;
    if (hidden || (!this.marks.length && !this.pool.length)) return;
    if (f.now - this.at >= EVERY) this.choose(f);
    const { viewProj: m, cam } = f;
    for (const l of this.pool) {
      const p = l.mark!, x = p.x - cam.x, y = p.y - cam.y, z = p.z - cam.z, d = m[3] * x + m[7] * y + m[11] * z + m[15];
      const px = (m[0] * x + m[4] * y + m[8] * z + m[12]) / d, py = (m[1] * x + m[5] * y + m[9] * z + m[13]) / d, out = d <= 0.1 || Math.abs(px) > 1.2 || Math.abs(py) > 1.2;
      if (l.box.hidden !== out) l.box.hidden = out;
      if (out) continue;
      const X = Math.round((px * 0.5 + 0.5) * this.width), Y = Math.round((0.5 - py * 0.5) * this.height);
      if (X !== l.x || Y !== l.y) { l.x = X; l.y = Y; l.box.style.transform = `translate(${X}px, ${Y}px) translate(-50%, -100%)`; }
    }
  }

  clear(): void { this.set([]); this.pool.length = 0; this.box.replaceChildren(); }
}
