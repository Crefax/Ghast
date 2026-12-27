/** Places of the free camera on the keys 1 to 9, kept per browser, for every bot and dimension on their own. No DOM. */
import type { View } from '../camera.js';
import type { Store } from '../ui/choices.js';

const KEY = 'viewer-places';
/** Bots and dimensions that are remembered; the oldest go. */
const MOST = 40;

type Kept = Record<string, Record<string, number[]>>;

export class Places {
  constructor(private readonly store: Store) {}

  private read(): Kept {
    try { const k: unknown = JSON.parse(this.store.get(KEY) ?? '{}'); return typeof k === 'object' && k !== null && !Array.isArray(k) ? k as Kept : {}; } catch { return {}; }
  }

  /** `world`: which bot and dimension it is in. Heights are the world's. */
  get(world: string, n: number): View | null {
    const v = this.read()[world]?.[n];
    return Array.isArray(v) && v.length === 5 && v.every(Number.isFinite) ? { x: v[0], y: v[1], z: v[2], yaw: v[3], pitch: v[4] } : null;
  }

  set(world: string, n: number, v: View): void {
    const { [world]: old = {}, ...rest } = this.read();
    const all: Kept = Object.fromEntries(Object.entries(rest).slice(-(MOST - 1)));
    all[world] = { ...old, [n]: [v.x, v.y, v.z, v.yaw, v.pitch].map(c => +c.toFixed(3)) };
    this.store.set(KEY, JSON.stringify(all));
  }
}
