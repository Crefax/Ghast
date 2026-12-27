/**
 * Who is around the bot, for the extras: one plain description of players, mobs and things, out of what the entity renderer
 * keeps (render/entity/crowd.ts).
 */
import type { View } from '../camera.js';
import { forward, lerpAngle } from '../math.js';
import { eyes, type Crowd } from '../render/entity/crowd.js';
import { ENTITY_BEHIND } from '../session.js';
import { KIND } from '../shared/protocol.js';

export interface Who {
  id: number;
  player: boolean;
  /** Has a will of its own: players and mobs. */
  alive: boolean;
  /** A player's name, or what it is: `Zombie villager`. */
  name: string;
  /** At its feet, in page coordinates. */
  x: number; y: number; z: number;
  width: number; height: number;
  /** Eye height over its feet; where it looks. */
  eye: number; yaw: number; pitch: number;
}

/** A moment of the picture (render/frame.ts). */
export interface Moment { serverNow: number; delay: number; now: number }

/** `minecraft:zombie_villager`, `zombie_villager` or 1.8's `PigZombie` as words. */
export function plainName(type: string): string {
  const words = type.replace(/^minecraft:/, '').replace(/([a-z])([A-Z])/g, '$1 $2').replace(/_/g, ' ').toLowerCase();
  return words ? words[0].toUpperCase() + words.slice(1) : 'Something';
}

export class People {
  constructor(private readonly crowd: () => Crowd) {}

  *all(): Generator<Who> { for (const id of this.crowd().members.keys()) { const w = this.get(id); if (w) yield w; } }

  /** One of them as it was drawn last. */
  get(id: number): Who | null {
    const b = this.crowd().members.get(id)?.being;
    if (!b) return null;
    const { scale } = b;
    return {
      id, player: b.player, alive: b.kind === KIND.PLAYER || b.kind === KIND.MOB, name: (b.player && b.meta.name) || plainName(b.type), x: b.x, y: b.y, z: b.z,
      width: (b.width || 0.25) * scale, height: (b.height || 0.25) * scale, eye: eyes(b) * scale, yaw: b.headYaw, pitch: b.pitch,
    };
  }

  /**
   * Its eyes at a moment, for a camera that sits in them: the picture's entities are put there only after the camera is. The
   * track gives the same place twice in one picture.
   */
  eyes(id: number, { serverNow, delay, now }: Moment): View | null {
    const w = this.get(id), member = this.crowd().members.get(id);
    if (!w || !member) return null;
    // (who rides sits on its mount: the last picture's place is the best there is)
    const p = member.vehicle ? null : member.track.at(serverNow - delay - ENTITY_BEHIND, now);
    return p ? { x: p.x, y: p.y + w.eye, z: p.z, yaw: p.headYaw, pitch: p.pitch } : { x: w.x, y: w.y + w.eye, z: w.z, yaw: w.yaw, pitch: w.pitch };
  }
}

/** The one nearest to the camera whose box a ray meets within `reach` blocks. `ray`: from the camera, of length one. */
export function pick(who: Iterable<Who>, from: { x: number; y: number; z: number }, ray: readonly number[], reach: number): Who | null {
  let best: Who | null = null, near = reach;
  for (const w of who) {
    // small ones are hard to hit
    const r = Math.max(0.3, w.width / 2 + 0.1), h = Math.max(0.6, w.height + 0.1);
    const lo = [w.x - r - from.x, w.y - 0.1 - from.y, w.z - r - from.z], hi = [w.x + r - from.x, w.y + h - from.y, w.z + r - from.z];
    let t0 = 0, t1 = near;
    for (let a = 0; a < 3 && t0 <= t1; a++) {
      if (Math.abs(ray[a]) < 1e-9) { if (lo[a] > 0 || hi[a] < 0) t1 = -1; continue; }
      const p = lo[a] / ray[a], q = hi[a] / ray[a];
      t0 = Math.max(t0, Math.min(p, q)); t1 = Math.min(t1, Math.max(p, q));
    }
    if (t0 <= t1 && t0 < near) { near = t0; best = w; }
  }
  return best;
}

/** The direction (of length one) from the camera through a point of the picture, `x` and `y` -1..1 with y up. */
export function rayAt(cam: View, fov: number, aspect: number, x: number, y: number): [number, number, number] {
  const [fx, fy, fz] = forward(cam.yaw, cam.pitch), h = Math.tan(fov / 2), rx = Math.cos(cam.yaw), rz = -Math.sin(cam.yaw);
  // up = right × forward
  const ux = -rz * fy, uy = rz * fx - rx * fz, uz = rx * fy, k = x * h * aspect, m = y * h;
  const d = [fx + rx * k + ux * m, fy + uy * m, fz + rz * k + uz * m], l = Math.hypot(...d);
  return [d[0] / l, d[1] / l, d[2] / l];
}

/** Eases a view on its way from one pair of eyes to another. */
export function between(a: View, b: View, k: number): View {
  const mix = (p: number, q: number): number => p + (q - p) * k;
  return { x: mix(a.x, b.x), y: mix(a.y, b.y), z: mix(a.z, b.z), yaw: lerpAngle(a.yaw, b.yaw, k), pitch: mix(a.pitch, b.pitch) };
}
