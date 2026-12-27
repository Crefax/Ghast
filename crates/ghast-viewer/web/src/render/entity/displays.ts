/** Display entities: their transformation, and how it goes from one to the next in the ticks the server gives it. */
import type { Being } from './being.js';
import { rotateQ, scale, translate } from './m34.js';
import type { Mat34 } from './rig.js';

type V3 = readonly [number, number, number];
type Q = readonly [x: number, y: number, z: number, w: number];
export interface Stand { move: V3; size: V3; left: Q; right: Q; radius: number; strength: number }

const list = <T extends readonly number[]>(v: unknown, or: T): T => (Array.isArray(v) && v.length === or.length && v.every((x) => typeof x === 'number' && Number.isFinite(x)) ? v as unknown as T : or);
const num = (v: unknown, or: number): number => (typeof v === 'number' && Number.isFinite(v) ? v : or);

export function standOf({ meta }: Pick<Being, 'meta'>): Stand {
  return {
    move: list<V3>(meta.translation, [0, 0, 0]), size: list<V3>(meta.scale, [1, 1, 1]), left: list<Q>(meta.left_rotation, [0, 0, 0, 1]), right: list<Q>(meta.right_rotation, [0, 0, 0, 1]),
    radius: num(meta.shadow_radius, 0), strength: num(meta.shadow_strength, 1),
  };
}

const mix = (k: number, a: number, b: number): number => a + (b - a) * k;
const mix3 = (k: number, a: V3, b: V3): V3 => [mix(k, a[0], b[0]), mix(k, a[1], b[1]), mix(k, a[2], b[2])];
/** Between two turns, the short way. */
export function slerp(k: number, a: Q, b: Q): Q {
  let dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
  const sign = dot < 0 ? -1 : 1;
  dot *= sign;
  let p = 1 - k, q = k;
  if (dot < 0.9995) { const angle = Math.acos(dot), s = Math.sin(angle); p = Math.sin(p * angle) / s; q = Math.sin(q * angle) / s; }
  q *= sign;
  const o = [a[0] * p + b[0] * q, a[1] * p + b[1] * q, a[2] * p + b[2] * q, a[3] * p + b[3] * q], l = Math.hypot(...o) || 1;
  return [o[0] / l, o[1] / l, o[2] / l, o[3] / l];
}
export function between(k: number, a: Stand, b: Stand): Stand {
  if (k <= 0) return a;
  if (k >= 1) return b;
  return { move: mix3(k, a.move, b.move), size: mix3(k, a.size, b.size), left: slerp(k, a.left, b.left), right: slerp(k, a.right, b.right), radius: mix(k, a.radius, b.radius), strength: mix(k, a.strength, b.strength) };
}

interface Way { changes: number; from: Stand; to: Stand; start: number; ticks: number }

export class Displays {
  private readonly ways = new WeakMap<Being, Way>();

  /** Its state at a moment between two ticks. */
  at(b: Being, pt: number): Stand {
    let w = this.ways.get(b);
    if (!w) { const s = standOf(b); this.ways.set(b, w = { changes: b.changes, from: s, to: s, start: 0, ticks: 0 }); }
    if (w.changes !== b.changes) {
      w.changes = b.changes;
      const to = standOf(b);
      if (JSON.stringify(to) !== JSON.stringify(w.to)) {
        w.from = this.now(b, w, pt); w.to = to;
        w.start = b.ticks + num(b.meta.transformation_interpolation_start_delta_ticks, 0); w.ticks = num(b.meta.transformation_interpolation_duration, 0);
      }
    }
    return this.now(b, w, pt);
  }
  private now(b: Being, w: Way, pt: number): Stand { return w.ticks <= 0 ? w.to : between((b.ticks + pt - w.start) / w.ticks, w.from, w.to); }

  static apply(m: Mat34, s: Stand): Mat34 {
    translate(m, ...s.move); rotateQ(m, ...s.left); scale(m, ...s.size);
    return rotateQ(m, ...s.right);
  }
}
