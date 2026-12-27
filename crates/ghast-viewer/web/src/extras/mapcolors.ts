/**
 * The map's pixels: one per block, the colour of the topmost block with the biome's tint, lighter where the ground rises
 * to the south and darker where it falls, so that hills are seen. No DOM.
 */
import type { WorldInfo } from '../shared/protocol2.js';
import type { BlockBook } from './blocks.js';

/** What the page keeps of a column's ground (world/link.ts `Heights`). */
export interface Ground { top: ArrayLike<number>; biomes: ArrayLike<number> }

/** Where nothing is. */
export const NOTHING = 0x10131a;

/** How light a block is by how much higher it is than the one north of it. */
export const shade = (rise: number): number => (rise === 0 ? 0.88 : rise > 0 ? Math.min(1.08, 0.94 + rise * 0.035) : Math.max(0.52, 0.8 + rise * 0.05));

/** The places a column's colours are asked for: the block under every top, x, y, z in turn. */
export function tops(cx: number, cz: number, ground: Ground): Int32Array {
  const at = new Int32Array(768);
  for (let i = 0; i < 256; i++) { at[i * 3] = cx * 16 + (i & 15); at[i * 3 + 1] = ground.top[i] - 1; at[i * 3 + 2] = cz * 16 + (i >> 4); }
  return at;
}

/** Rows of blocks under a point that are asked for where the world has a roof. */
export const SLICE = 24;
/** The same under a roof: `SLICE` blocks down from `from`, by column. */
export function slices(cx: number, cz: number, from: number): Int32Array {
  const at = new Int32Array(256 * SLICE * 3);
  for (let i = 0; i < 256; i++) for (let k = 0; k < SLICE; k++) { const o = (i * SLICE + k) * 3; at[o] = cx * 16 + (i & 15); at[o + 1] = from - k; at[o + 2] = cz * 16 + (i >> 4); }
  return at;
}
/** Of the states of {@link slices}: the first block under open space, by column (rock up to the top: that rock), and the height over it. */
export function floors(states: ArrayLike<number>, from: number): { states: Uint32Array; top: Int32Array } {
  const out = { states: new Uint32Array(256), top: new Int32Array(256).fill(from - SLICE) };
  for (let i = 0; i < 256; i++) {
    let open = false;
    for (let k = 0; k < SLICE; k++) {
      const s = states[i * SLICE + k];
      if (!s) { open = true; continue; }
      if (!open) { if (!out.states[i]) { out.states[i] = s; out.top[i] = from - k + 1; } continue; }
      out.states[i] = s; out.top[i] = from - k + 1;
      break;
    }
  }
  return out;
}

/** RGBA of a column's 16 × 16 blocks. `north`: the heights of the column north of it, when they are known. */
export function columnPixels(cx: number, cz: number, ground: Ground, north: Pick<Ground, 'top'> | undefined, states: ArrayLike<number>, book: Pick<BlockBook, 'mapColor'>, world: WorldInfo | null, out = new Uint8ClampedArray(1024)): Uint8ClampedArray<ArrayBuffer> {
  for (let i = 0; i < 256; i++) {
    const { top } = ground, before = i >= 16 ? top[i - 16] : north ? north.top[i + 240] : top[i];
    const c = states[i] ? book.mapColor(states[i], world, ground.biomes[i], cx * 16 + (i & 15), cz * 16 + (i >> 4)) : NOTHING, k = states[i] ? shade(top[i] - before) : 1;
    out[i * 4] = (c >> 16) * k; out[i * 4 + 1] = (c >> 8 & 255) * k; out[i * 4 + 2] = (c & 255) * k; out[i * 4 + 3] = 255;
  }
  return out as Uint8ClampedArray<ArrayBuffer>;
}

/**
 * Which column is drawn next: one that is new or whose ground changed, the nearest first; when there is none, the one
 * drawn the longest time ago (a block can change its kind and not the ground's height).
 */
export class MapQueue {
  private readonly drawn = new Map<string, { ground: Ground; at: number }>();

  clear(): void { this.drawn.clear(); }

  next(columns: ReadonlyMap<string, Ground>, cx: number, cz: number, reach: number, now: number, again: number): string | null {
    forget(this.drawn, columns);
    let best: string | null = null, near = Infinity, old: string | null = null, oldest = now - again;
    for (const [key, ground] of columns) {
      const comma = key.indexOf(','), d = Math.max(Math.abs(Number(key.slice(0, comma)) - cx), Math.abs(Number(key.slice(comma + 1)) - cz));
      if (d > reach) continue;
      const had = this.drawn.get(key);
      if (had?.ground === ground) { if (had.at < oldest) { oldest = had.at; old = key; } } else if (d < near) { near = d; best = key; }
    }
    return best ?? old;
  }

  done(key: string, ground: Ground, now: number): void { this.drawn.set(key, { ground, at: now }); }
  /** Columns it keeps in mind. */
  get size(): number { return this.drawn.size; }
}

/** Lets go what is kept of columns that are gone, once that may be more than half. */
export function forget(kept: Map<string, unknown>, columns: ReadonlyMap<string, unknown>): void {
  if (kept.size > columns.size) for (const key of kept.keys()) if (!columns.has(key)) kept.delete(key);
}
