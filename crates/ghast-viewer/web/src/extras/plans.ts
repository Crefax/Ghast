/**
 * Lines, boxes and marks that the bot's program wants to show in the world, for example the path it is going to walk. They
 * come in layers with a name each; a layer replaces the one of its name, null takes it away. No GL, no DOM.
 *
 * What comes from outside must not stop the page: only what fits is kept, and all of it has limits.
 */
import { readPatch } from '../shared/protocol2.js';
import type { Reader } from '../shared/protocol.js';
import type { LineSet } from './lines.js';

/** The message, JSON: `{clear?, layers?: {name: Layer | null}}`, a patch like those of the panels. */
export const DRAW = 60;

export interface Layer {
  /** For people: what it is. */
  label?: string;
  /** 0xRRGGBB. */
  color?: number;
  /** One line through these points, x, y, z in turn, in world coordinates; so many of them are behind the bot already. */
  line?: number[];
  done?: number;
  /** x0, y0, z0, x1, y1, z1 in turn. */
  boxes?: number[];
  marks?: Array<{ at: [number, number, number]; text?: string }>;
}

/** Bytes of a message that is looked at; the server's largest is smaller. */
const BYTES = 8 << 20;
const LAYERS = 32;
/** Of one layer at most. */
const POINTS = 4096, BOXES = 512, MARKS = 256, TEXT = 80;
/** Lines of all layers together. */
const LINES = 65_536;
/** Farther out there is no world, and a float has no such number. */
const FAR = 4e7;
const OWN = [0x4ad9c5, 0xb58cff, 0xff9d5c, 0x8fd14f];
const numbers = (v: unknown, most: number): number[] => (Array.isArray(v) && v.length <= most * 3 && v.every(n => typeof n === 'number' && Math.abs(n) <= FAR) ? v as number[] : []);
const darker = (c: number): number => (c >> 1) & 0x7f7f7f;

export interface PlanMark { x: number; y: number; z: number; text: string; color: number }

/** A layer with nothing in it that does not belong there. */
interface Clean { label?: string; color?: number; line: number[]; done: number; boxes: number[]; marks: Array<{ at: number[]; text: string }> }

function clean(v: unknown): Clean | null {
  if (typeof v !== 'object' || v === null) return null;
  const l = v as Record<keyof Layer, unknown>, marks: Clean['marks'] = [];
  for (const m of (Array.isArray(l.marks) ? l.marks : []).slice(0, MARKS)) {
    const at = numbers(m?.at, 1);
    if (at.length === 3) marks.push({ at, text: typeof m.text === 'string' ? m.text.slice(0, TEXT) : '' });
  }
  return {
    label: typeof l.label === 'string' ? l.label.slice(0, 128) : undefined, color: typeof l.color === 'number' ? l.color & 0xffffff : undefined,
    line: numbers(l.line, POINTS), done: typeof l.done === 'number' ? l.done : 0, boxes: numbers(l.boxes, BOXES * 2), marks,
  };
}

export class Plans {
  private readonly layers = new Map<string, Clean>();
  version = 0;

  get size(): number { return this.layers.size; }
  clear(): void { this.layers.clear(); this.version++; }

  handle(r: Reader): void {
    if (r.end - r.pos > BYTES) return;
    let patch: ReturnType<typeof readPatch>;
    // (nested too deep for the browser, or no JSON)
    try { patch = readPatch(r); } catch { return; }
    if (typeof patch !== 'object' || patch === null || patch.clear) this.layers.clear();
    const layers = patch?.layers;
    if (typeof layers === 'object' && layers !== null) {
      for (const name of Object.keys(layers)) {
        const l = clean((layers as Record<string, unknown>)[name]);
        if (!l) this.layers.delete(name); else if (this.layers.has(name) || this.layers.size < LAYERS) this.layers.set(name, l);
      }
    }
    this.version++;
  }

  get names(): string[] { return [...this.layers].map(([name, l]) => l.label ?? name); }

  /** All of it as lines; `below`: the world's y of page y 0. Returns the marks with a text. */
  lines(set: LineSet, below: number, near: { x: number; y: number; z: number }): PlanMark[] {
    const out: PlanMark[] = [];
    set.begin(near.x, near.y, near.z);
    let i = 0;
    for (const { color = OWN[i % OWN.length], line, done, boxes, marks } of this.layers.values()) {
      i++;
      for (let p = 3; p + 2 < line.length && set.count < LINES; p += 3) {
        const c = p / 3 < done ? darker(color) : color;
        set.add(line[p - 3], line[p - 2] - below + 0.1, line[p - 1], line[p], line[p + 1] - below + 0.1, line[p + 2], c);
      }
      for (let b = 0; b + 5 < boxes.length && set.count + 12 <= LINES; b += 6) set.box(boxes[b], boxes[b + 1] - below, boxes[b + 2], boxes[b + 3], boxes[b + 4] - below, boxes[b + 5], color);
      for (const { at: [x, y, z], text } of marks) {
        if (set.count >= LINES) break;
        // a pole one sees from afar
        set.add(x, y - below, z, x, y - below + 2, z, color);
        if (text) out.push({ x, y: y - below + 2.2, z, text, color });
      }
    }
    return out;
  }
}
