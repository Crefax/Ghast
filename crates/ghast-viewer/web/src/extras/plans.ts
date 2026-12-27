/**
 * Lines, boxes and marks that the bot's program wants to show in the world, for example the path it is going to walk. They
 * come in layers with a name each; a layer replaces the one of its name, null takes it away. No GL, no DOM.
 */
import { readPatch, mergePatch } from '../shared/protocol2.js';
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

/** Of one layer at most: what comes from outside must not stop the page. */
const POINTS = 4096, BOXES = 512, MARKS = 256;
const OWN = [0x4ad9c5, 0xb58cff, 0xff9d5c, 0x8fd14f];
const numbers = (v: unknown, most: number): number[] => (Array.isArray(v) && v.length <= most * 3 && v.every(n => typeof n === 'number' && Number.isFinite(n)) ? v as number[] : []);
const darker = (c: number): number => (c >> 1) & 0x7f7f7f;

export interface PlanMark { x: number; y: number; z: number; text: string; color: number }

export class Plans {
  private layers: Record<string, Layer> = {};
  version = 0;

  clear(): void { this.layers = {}; this.version++; }

  handle(r: Reader): void {
    const s = mergePatch<{ layers?: Record<string, Layer> }>({ layers: this.layers }, readPatch(r), ['layers']);
    this.layers = s?.layers ?? {};
    this.version++;
  }

  get names(): string[] { return Object.entries(this.layers).map(([name, l]) => (typeof l.label === 'string' ? l.label : name)); }

  /** All of it as lines; `below`: the world's y of page y 0. Returns the marks with a text. */
  lines(set: LineSet, below: number, near: { x: number; y: number; z: number }): PlanMark[] {
    const out: PlanMark[] = [];
    set.begin(near.x, near.y, near.z);
    Object.values(this.layers).forEach((l, i) => {
      if (typeof l !== 'object' || l === null) return;
      const color = typeof l.color === 'number' ? l.color & 0xffffff : OWN[i % OWN.length], line = numbers(l.line, POINTS), boxes = numbers(l.boxes, BOXES * 2), done = Number(l.done ?? 0);
      for (let p = 3; p + 2 < line.length; p += 3) {
        const c = p / 3 < done ? darker(color) : color;
        set.add(line[p - 3], line[p - 2] - below + 0.1, line[p - 1], line[p], line[p + 1] - below + 0.1, line[p + 2], c);
      }
      for (let b = 0; b + 5 < boxes.length; b += 6) set.box(boxes[b], boxes[b + 1] - below, boxes[b + 2], boxes[b + 3], boxes[b + 4] - below, boxes[b + 5], color);
      for (const m of (Array.isArray(l.marks) ? l.marks : []).slice(0, MARKS)) {
        const [x, y, z] = numbers(m?.at, 1);
        if (z === undefined) continue;
        // a pole one sees from afar
        set.add(x, y - below, z, x, y - below + 2, z, color);
        if (typeof m.text === 'string' && m.text) out.push({ x, y: y - below + 2.2, z, text: m.text.slice(0, 80), color });
      }
    });
    return out;
  }
}
