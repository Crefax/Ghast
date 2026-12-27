/** Plays the keyframe animations of shared/entity-data.ts on a rig's joints. */
import type { Channel, Clip, Keyframe } from '../../shared/entity-data.js';
import type { Joint, Rig } from './rig.js';

type Axis = 0 | 1 | 2;

/** The value of one axis of a channel `t` seconds after the start. */
export function sample(frames: readonly Keyframe[], t: number, axis: Axis): number {
  const n = frames.length;
  let next = 0;
  while (next < n && frames[next].t < t) next++;
  const i = Math.max(0, next - 1), j = Math.min(n - 1, i + 1), a = frames[i], b = frames[j];
  if (i === j) return a.v[axis];
  const k = Math.max(0, Math.min(1, (t - a.t) / (b.t - a.t)));
  if (b.smooth) {
    // through the points of the four around
    const p0 = frames[Math.max(0, i - 1)].v[axis], p1 = a.v[axis], p2 = b.v[axis], p3 = frames[Math.min(n - 1, j + 1)].v[axis];
    return 0.5 * (2 * p1 + (p2 - p0) * k + (2 * p0 - 5 * p1 + 4 * p2 - p3) * k * k + (3 * p1 - p0 - 3 * p2 + p3) * k * k * k);
  }
  return a.v[axis] + ((b.pre ?? b.v)[axis] - a.v[axis]) * k;
}

export interface Player {
  /** Adds the clip at a time (seconds from its start), so strong. */
  at(seconds: number, weight?: number): void;
  /** Adds a clip that goes with the walk: `fast` times its speed, the strength `strong` times the walk's. */
  walk(pos: number, speed: number, fast: number, strong: number): void;
  /** Adds a clip that began at an age (NaN: it does not run). */
  since(began: number, age: number): void;
}

export const NOTHING: Player = { at() {}, walk() {}, since() {} };

export function player(clip: Clip, rig: Rig): Player {
  const tracks: Array<{ joint: Joint; of: Channel['of']; frames: Keyframe[] }> = [];
  for (const [name, channels] of Object.entries(clip.parts)) {
    const joint = rig.find(name) ?? (name === 'root' ? rig.root : undefined);
    if (joint) for (const c of channels) tracks.push({ joint, of: c.of, frames: c.frames });
  }
  function at(seconds: number, weight = 1): void {
    const t = clip.loop ? seconds % clip.length : seconds;
    for (const { joint: j, of, frames } of tracks) {
      const x = sample(frames, t, 0) * weight, y = sample(frames, t, 1) * weight, z = sample(frames, t, 2) * weight;
      if (of === 'rot') { j.rx += x; j.ry += y; j.rz += z; }
      else if (of === 'at') { j.x += x; j.y += y; j.z += z; }
      else { j.sx += x; j.sy += y; j.sz += z; }
    }
  }
  // the game counts whole milliseconds, 50 a tick
  const seconds = (ticks: number): number => Math.trunc(ticks * 50) / 1000;
  return {
    at,
    walk: (pos, speed, fast, strong) => at(seconds(pos * fast), Math.min(speed * strong, 1)),
    since: (began, age) => { if (began === began) at(seconds(Math.max(0, age - began))); },
  };
}
